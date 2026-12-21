use crate::gui::{DraftProbeOutcome, HubSummary, QaAuditIssue, QaAuditReport, SettingsPatch, WorkerAction, WorkerMsg, WorkspacePipelineStats};
use crate::instance::{self, GameInstance};
use crate::services::{addon_service::{self, AddonManifest}, backup_service, catalog_service::{self, CatalogRecipeSummary}, game_assets, instance_service::{self, RegistryEntry}, launcher_service::{self, CheckStatus, HealthLevel, PreLaunchReport, SafetyCheck}, override_service, package_store::{self, ModPackage}, security, settings_service::{self, LauncherSettings}, updater_service, version_probe::{self, LocalProbeResult}};
use rune::Waker;
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use std::{collections::{HashMap, HashSet}, fmt, fs, io::{BufRead, BufReader}, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, Ordering}, mpsc::Sender, Arc}, thread, time::{SystemTime, UNIX_EPOCH}};

pub fn timestamp_hms() -> String {
    let local = (SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) + 7 * 3600) % 86400;
    format!("{:02}:{:02}:{:02}", local / 3600, (local % 3600) / 60, local % 60)
}

pub fn short_source_label(url: &str) -> String {
    let s = url.trim().trim_start_matches("https://").trim_start_matches("file://");
    let parts: Vec<&str> = s.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 3 && parts[0].contains("githubusercontent") { format!("{}/{}", parts[1], parts[2]) }
    else if s.chars().count() > 36 { format!("...{}", s.chars().rev().take(33).collect::<Vec<_>>().into_iter().rev().collect::<String>()) } else { s.to_string() }
}

/// Returns the instance's nested data folder (`game_dir/<data_dir_name>`) when configured and distinct from `game_dir`.
fn nested_data_dir(cur: &GameInstance, gd: &Path) -> Option<PathBuf> {
    let data_name = cur.data_dir_name.trim();
    if data_name.is_empty() || matches!(data_name, "." | "./") {
        return None;
    }
    let cand = gd.join(data_name);
    (cand.is_dir() && !instance::is_same_dir_path(&cand, gd)).then_some(cand)
}

fn is_path_within_dir(candidate: &Path, root: &Path) -> bool {
    if instance::is_same_dir_path(candidate, root) {
        return true;
    }
    let Ok(c_can) = fs::canonicalize(candidate) else { return false; };
    let Ok(r_can) = fs::canonicalize(root) else { return false; };
    c_can.starts_with(&r_can)
}

/// Single restore-target resolver shared by every restore path: honors `backup_manifest.json`'s `data_dir`
/// (validated strictly within `game_dir`) and generic `data_dir_name` / existing-file matching so backups
/// recorded against a nested data folder always restore into that folder without engine-specific hardcodes.
pub fn resolve_restore_target_dir(cur: &GameInstance, gd: &Path, bdir: &Path) -> Result<PathBuf, String> {
    if let Ok(m) = backup_service::load_manifest(bdir) {
        let recorded_str = m.data_dir.trim();
        let recorded = Path::new(recorded_str);
        if !recorded_str.is_empty() {
            if instance::is_same_dir_path(recorded, gd) {
                return Ok(gd.to_path_buf());
            }
            if recorded.is_dir() && is_path_within_dir(recorded, gd) {
                return Ok(recorded.to_path_buf());
            }
            // Reject tampered manifest paths pointing outside `game_dir` when they exist on disk.
            if recorded.is_absolute() && recorded.exists() && !is_path_within_dir(recorded, gd) {
                return Err(format!(
                    "Blocked unsafe restore target outside game directory: {}",
                    recorded.display()
                ));
            }
        }
        let dd_opt = nested_data_dir(cur, gd);
        let data_name = cur.data_dir_name.trim();
        if !data_name.is_empty() {
            let prefix = format!("{}/", data_name.replace('\\', "/").to_ascii_lowercase());
            if m.files.iter().any(|f| f.relative_path.replace('\\', "/").to_ascii_lowercase().starts_with(&prefix)) {
                return Ok(gd.to_path_buf());
            }
            if let Some(ref dd) = dd_opt {
                if recorded.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(data_name))
                    || m.files.iter().any(|f| {
                        let rel = f.relative_path.replace('\\', "/");
                        backup_service::safe_child_path(dd, &rel).is_ok_and(|p| p.exists())
                            && !backup_service::safe_child_path(gd, &rel).is_ok_and(|p| p.exists())
                    })
                {
                    return Ok(dd.clone());
                }
            }
        }
    }
    if cur.uses_root_override_backup() {
        return Ok(gd.to_path_buf());
    }
    cur.resolve_data_dir(gd)
}

fn resolve_overlay_target(cur: &GameInstance, ov_dir: &Path, gd: &Path) -> Result<(PathBuf, PathBuf), String> {
    let data_name = cur.data_dir_name.trim();
    if !data_name.is_empty() && ov_dir.join(data_name).is_dir() {
        return Ok((ov_dir.to_path_buf(), gd.to_path_buf()));
    }
    if let Some(dd) = nested_data_dir(cur, gd) {
        let matches_dd = fs::read_dir(ov_dir).ok().into_iter().flatten().flatten().any(|e| {
            let name = e.file_name();
            dd.join(&name).exists() && !gd.join(&name).exists()
        });
        if matches_dd {
            return Ok((ov_dir.to_path_buf(), dd));
        }
    }
    Ok((ov_dir.to_path_buf(), gd.to_path_buf()))
}

/// Unified pack patcher shared by ApplyPatch, SwitchLanguagePack, and AutoUpdateOnPlay.
/// Pre-built overlay packs (`override_dir` without `translation_master.json`) always apply via
/// `override_service` even when the instance's default driver is `addon`.
#[allow(clippy::too_many_arguments)]
pub fn apply_selected_pack_patch(
    app_root: &Path,
    cur: &GameInstance,
    settings: &LauncherSettings,
    gd: &Path,
    bdir: &Path,
    sel: Option<&package_store::GamePackOption>,
    force_addon_convert: bool,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<(usize, &'static str), String> {
    let inst_root = instance::resolve_instance_root(app_root, cur);
    let lcode = sel.map(|p| p.lang_code.clone()).unwrap_or_else(|| cur.target_lang.clone());
    // Record the live probed build (never the pack's declared target build) so stale-backup checks stay truthful.
    let (base_tag, stream_tag) = live_version_tags(app_root, cur, gd).unwrap_or_else(|| ("override".into(), "override".into()));
    let max_versions = cur.effective_max_backup_versions(settings.max_backup_versions);
    if let Some(ov_dir) = sel.and_then(|p| p.master_abs.is_none().then_some(p.override_abs.as_ref()).flatten()) {
        if force_addon_convert && cur.is_addon_driver() {
            let addon_sources = settings.effective_addon_sources(app_root);
            let n = crate::services::addon_service::apply_addon_staged_patch(
                app_root, &addon_sources, cur, gd, ov_dir, None, bdir, &lcode, on_progress,
            )?;
            return Ok((n, "converted"));
        }
        let _ = backup_service::rotate_backup_history_versions(bdir, &base_tag, &stream_tag, max_versions);
        let (src_root, tgt_root) = resolve_overlay_target(cur, ov_dir, gd)?;
        let n = override_service::run_override_dir_patch(cur, &src_root, &tgt_root, bdir, &lcode, &base_tag, &stream_tag, on_progress)?;
        return Ok((n, "overlay"));
    }
    if cur.is_addon_driver() {
        let pack_dir = sel
            .and_then(|p| p.override_abs.clone().or_else(|| p.master_abs.as_ref().and_then(|m| m.parent().map(Path::to_path_buf))))
            .unwrap_or_else(|| inst_root.join("pack"));
        let master_p = sel.and_then(|p| p.master_abs.as_deref());
        let addon_sources = settings.effective_addon_sources(app_root);
        let n = crate::services::addon_service::apply_addon_staged_patch(
            app_root, &addon_sources, cur, gd, &pack_dir, master_p, bdir, &lcode, on_progress,
        )?;
        return Ok((n, "staged"));
    }
    if cur.is_file_override() {
        let pack_dir = sel
            .and_then(|p| p.override_abs.clone())
            .or_else(|| sel.map(|p| p.fonts_root.clone()))
            .unwrap_or_else(|| inst_root.join("pack"));
        let n = if sel.is_some_and(|p| p.override_abs.is_some()) {
            let (src_root, tgt_root) = resolve_overlay_target(cur, &pack_dir, gd)?;
            override_service::run_override_dir_patch(cur, &src_root, &tgt_root, bdir, &lcode, &base_tag, &stream_tag, on_progress)?
        } else {
            override_service::run_file_override_patch(cur, &pack_dir, gd, bdir, &lcode, on_progress)?
        };
        return Ok((n, "override"));
    }
    if let Some(ov_dir) = sel.and_then(|p| p.override_abs.as_ref()) {
        let _ = backup_service::rotate_backup_history_versions(bdir, &base_tag, &stream_tag, max_versions);
        let (src_root, tgt_root) = resolve_overlay_target(cur, ov_dir, gd)?;
        let n = override_service::run_override_dir_patch(cur, &src_root, &tgt_root, bdir, &lcode, &base_tag, &stream_tag, on_progress)?;
        return Ok((n, "overlay"));
    }
    Err(format!("Instance '{}' does not have a patcher driver configured (use file_override or addon)", cur.display_name))
}

/// Live `(base, stream)` build tags from the universal version probe (declarative rule, add-on, launcher config, PE metadata).
fn live_version_tags(app_root: &Path, cur: &GameInstance, gd: &Path) -> Option<(String, String)> {
    let probed = version_probe::probe_local_game_version(cur, gd, nested_data_dir(cur, gd).as_deref(), app_root);
    let base = probed.game_version.as_deref().map(str::trim).filter(|v| launcher_service::is_valid_version_tag(v))?;
    let stream = probed.stream_version.as_deref().map(str::trim)
        .filter(|v| launcher_service::is_valid_version_tag(v) && launcher_service::versions_share_scheme(v, base))
        .unwrap_or(base);
    Some((base.to_string(), stream.to_string()))
}

/// Live build tags comparable with the backup manifest. Returns `None` when the live build is unknown or uses a
/// different version scheme than the backup, so restore falls back to the on-disk drift check instead of guessing.
fn inspect_live_versions(app_root: &Path, cur: &GameInstance, gd: &Path, bdir: &Path) -> Option<(String, String)> {
    let backup_base = backup_service::load_manifest(bdir).ok().map(|m| m.raw_base_version).unwrap_or_default();
    let backup_base = backup_base.trim();
    if !backup_base.is_empty() && !launcher_service::is_valid_version_tag(backup_base) {
        return None;
    }
    let (base, stream) = live_version_tags(app_root, cur, gd)?;
    if !backup_base.is_empty() && !launcher_service::versions_share_scheme(&base, backup_base) {
        return None;
    }
    Some((base, stream))
}

fn is_instance_process_running(cur: &GameInstance, gd: Option<&Path>) -> bool {
    let game_exe = cur.resolve_game_exe(gd);
    backup_service::is_process_running_for_path(&cur.tracked_game_exe_name(), game_exe.as_deref()).unwrap_or(false)
        || backup_service::is_process_running_for_path(&cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref()).unwrap_or(false)
}

pub(crate) fn clear_detected_remote_state(inst: &mut GameInstance) -> bool {
    let had_any = inst.detected_remote_version.is_some()
        || inst.detected_remote_build_time.is_some()
        || inst.detected_remote_checked_at.is_some()
        || inst.detected_remote_etag.is_some()
        || inst.detected_remote_last_modified.is_some()
        || inst.detected_remote_backoff_until.is_some()
        || inst.detected_remote_status.is_some();
    if had_any {
        inst.detected_remote_version = None;
        inst.detected_remote_build_time = None;
        inst.detected_remote_checked_at = None;
        inst.detected_remote_etag = None;
        inst.detected_remote_last_modified = None;
        inst.detected_remote_backoff_until = None;
        inst.detected_remote_status = None;
    }
    had_any
}

/// Single probe entry point for background workers: skips while the game or launcher is running (files may be locked).
pub(crate) fn probe_instance_live(app_root: &Path, cur: &GameInstance) -> Option<LocalProbeResult> {
    let gd = cur.saved_game_dir().filter(|p| cur.resolve_data_dir(p).is_ok()).or_else(|| cur.auto_detect_game_dir())?;
    if is_instance_process_running(cur, Some(&gd)) {
        return None;
    }
    Some(version_probe::probe_local_game_version(cur, &gd, nested_data_dir(cur, &gd).as_deref(), app_root))
}

/// Copies valid probed values into `inst.detected_*`; returns `true` only when something actually changed.
pub(crate) fn apply_probe_to_instance(inst: &mut GameInstance, p: &LocalProbeResult) -> bool {
    fn set(slot: &mut Option<String>, v: Option<&str>) -> bool {
        let Some(v) = v.map(str::trim).filter(|v| launcher_service::is_valid_version_tag(v)) else { return false; };
        if slot.as_deref() == Some(v) { return false; }
        *slot = Some(v.to_string());
        true
    }
    let mut changed = set(&mut inst.detected_game_version, p.game_version.as_deref());
    changed |= set(&mut inst.detected_stream_version, p.stream_version.as_deref());
    changed |= set(&mut inst.detected_client_version, p.client_version.as_deref());
    if let Some(t) = p.build_time.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        if inst.detected_game_build_time.as_deref() != Some(t) {
            inst.detected_game_build_time = Some(t.to_string());
            changed = true;
        }
    }
    let has_valid_ver = p.game_version.as_deref().is_some_and(launcher_service::is_valid_version_tag);
    let src = p.source_label.trim();
    if has_valid_ver && !src.is_empty() && !src.eq_ignore_ascii_case("none") && inst.detected_local_source.as_deref() != Some(src) {
        inst.detected_local_source = Some(src.to_string());
        changed = true;
    }
    changed
}

fn restore_original_files(app_root: &Path, cur: &GameInstance, gd: &Path, bdir: &Path) -> Result<(), String> {
    let d = resolve_restore_target_dir(cur, gd, bdir)?;
    let live_vers = inspect_live_versions(app_root, cur, gd, bdir);
    let live_ref = live_vers.as_ref().map(|(b, s)| (b.as_str(), s.as_str()));
    backup_service::run_restore(&d, bdir, false, Some(&cur.executable_name), live_ref, false)
}

pub fn placeholder_report(inst: &GameInstance) -> PreLaunchReport {
    PreLaunchReport {
        health: HealthLevel::SafeOriginal, headline: "Scanning game files...".into(), recommendation: String::new(),
        can_launch_safely: false, can_apply_patch: false, can_restore: false,
        game_dir: inst.saved_game_dir(), data_dir: None, game_exe: inst.resolve_game_exe(inst.saved_game_dir().as_deref()), launcher_exe: inst.saved_launcher_exe(),
        client_version: None, live_base_version: "...".into(), live_stream_version: "...".into(),
        remote_version: None, remote_update_available: false, backup_base_version: None, backup_stream_version: None, stale_backup_mismatch: false,
        backup_file_count: 0, patched_file_count: 0, is_patched: false, patched_lang: None, game_running: false, launcher_running: false,
        checks: vec![
            SafetyCheck { title: "Game & Official Launcher".into(), detail: "Scanning...".into(), status: CheckStatus::Pass },
            SafetyCheck { title: "Process Guard".into(), detail: "Checking...".into(), status: CheckStatus::Pass },
            SafetyCheck { title: "Game Update Check".into(), detail: "Pending...".into(), status: CheckStatus::Pass },
        ],
        packs: Vec::new(), warnings: Vec::new(),
    }
}

pub fn build_hub_summaries(app_root: &Path, instances: &[GameInstance]) -> Vec<HubSummary> {
    let running_set = backup_service::snapshot_running_process_names();
    let check_proc = |name: &str, path: Option<&Path>| -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() { return false; }
        if let Some(ref set) = running_set {
            if !set.contains(&trimmed.to_ascii_lowercase()) {
                return false;
            }
        }
        backup_service::is_process_running_for_path(trimmed, path).unwrap_or(false)
    };
    instances.iter().map(|inst| {
        let inst_root = instance::resolve_instance_root(app_root, inst);
        let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
        let gd = inst.saved_game_dir().filter(|p| inst.resolve_data_dir(p).is_ok());
        let mf = backup_service::load_manifest(&bdir).ok();
        let patched_count = mf.as_ref().map(|m| m.files.iter().filter(|f| f.patched_sha256.is_some()).count()).unwrap_or(0);
        let is_patched = mf.as_ref().is_some_and(|m| m.commit_started || patched_count > 0);
        let active_lang = if is_patched { mf.as_ref().and_then(|m| m.active_lang.clone()).or_else(|| inst.active_lang.clone()).or_else(|| Some(inst.target_lang.clone())) } else { None };
        let ver = inst.detected_game_version.clone().filter(|v| launcher_service::is_valid_version_tag(v))
            .or_else(|| mf.as_ref().map(|m| m.raw_base_version.clone()).filter(|v| launcher_service::is_valid_version_tag(v)))
            .unwrap_or_else(|| "-".into());
        let game_exe = inst.resolve_game_exe(gd.as_deref());
        let launcher_exe = inst.saved_launcher_exe();
        let game_running = check_proc(&inst.tracked_game_exe_name(), game_exe.as_deref());
        let launcher_running = check_proc(&inst.tracked_launcher_exe_name(), launcher_exe.as_deref());
        HubSummary { game_found: gd.is_some(), update_available: false, game_running, launcher_running, active_lang, manifest_ver: ver }
    }).collect()
}

pub fn collect_font_sizes(inst_root: &Path, inst: &GameInstance) -> Vec<(String, u64)> {
    inst.font_slots.iter().map(|s| (format!("{} ({})", s.slot_name, s.font_file), fs::metadata(instance::resolve_app_path(inst_root, &s.font_file)).map(|m| m.len()).unwrap_or(0))).collect()
}

/// Resolves `(workspace_dir, master_path)` using the exact same precedence as `addon_service::expand_action_args`.
pub fn resolve_workspace_master_path(app_root: &Path, inst: &GameInstance) -> (PathBuf, PathBuf) {
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let ws_dir = addon_service::workspace_dir(app_root, inst);
    let ws_master = ws_dir.join("master").join("translation_master.json");
    if ws_master.is_file() {
        return (ws_dir, ws_master);
    }
    let pkgs = package_store::load_all_packages(app_root);
    if let Some(p) = package_store::resolve_selected_pack(app_root, inst, &pkgs)
        .and_then(|p| p.master_abs)
        .filter(|p| p.is_file())
    {
        return (ws_dir, p);
    }
    let (_, rel_master, _) = inst.effective_language_spec(None);
    let legacy = instance::resolve_app_path(&inst_root, &rel_master);
    if legacy.is_file() {
        return (ws_dir, legacy);
    }
    (ws_dir, ws_master)
}

fn resolve_workspace_pack_dir(app_root: &Path, inst: &GameInstance, ws_dir: &Path, master_p: &Path) -> PathBuf {
    let ws_pack = ws_dir.join("pack");
    if ws_pack.join("fonts").is_dir() || ws_pack.join("textures.json").is_file() {
        return ws_pack;
    }
    let pkgs = package_store::load_all_packages(app_root);
    if let Some(sel) = package_store::resolve_selected_pack(app_root, inst, &pkgs) {
        if sel.fonts_root.join("pack").join("fonts").is_dir() || sel.fonts_root.join("fonts").is_dir() {
            return sel.fonts_root;
        }
    }
    let inst_pack = instance::resolve_instance_root(app_root, inst).join("pack");
    if inst_pack.is_dir() {
        return inst_pack;
    }
    master_p.parent().map(Path::to_path_buf).unwrap_or_else(|| ws_dir.to_path_buf())
}

/// Streaming counter for `origin.json` (`unique_strings` field or `"origin"`/`"entries"` map count) in O(1) RAM.
pub fn count_origin_entries(path: &Path) -> Option<usize> {
    if !path.is_file() { return None; }
    struct MapLenVisitor;
    impl<'de> Visitor<'de> for MapLenVisitor {
        type Value = usize;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("map") }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<usize, A::Error> {
            let mut n = 0usize;
            while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() { n += 1; }
            Ok(n)
        }
    }
    struct MapLenSeed;
    impl<'de> serde::de::DeserializeSeed<'de> for MapLenSeed {
        type Value = usize;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<usize, D::Error> { d.deserialize_map(MapLenVisitor) }
    }
    struct OriginRootVisitor;
    impl<'de> Visitor<'de> for OriginRootVisitor {
        type Value = usize;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("origin json root") }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<usize, A::Error> {
            let mut unique: Option<usize> = None;
            let mut map_cnt: Option<usize> = None;
            while let Some(key) = map.next_key::<String>()? {
                match key.as_str() {
                    "unique_strings" => { unique = Some(map.next_value::<usize>()?); }
                    "origin" | "entries" if unique.is_none() => { map_cnt = Some(map.next_value_seed(MapLenSeed)?); }
                    _ => { let _: IgnoredAny = map.next_value()?; }
                }
            }
            Ok(unique.or(map_cnt).unwrap_or(0))
        }
    }
    let file = fs::File::open(path).ok()?;
    let reader = BufReader::with_capacity(64 * 1024, file);
    let mut de = serde_json::Deserializer::from_reader(reader);
    de.deserialize_map(OriginRootVisitor).ok()
}

pub fn count_jsonl_lines(path: &Path) -> Option<usize> {
    if !path.is_file() { return None; }
    let file = fs::File::open(path).ok()?;
    let count = BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .filter(|l| !l.trim().is_empty())
        .count();
    Some(count)
}

/// Scans workspace pipeline counts off the UI thread (`origin.json`, `delta_queue.jsonl`, `translation_master.json`, test backup).
pub fn scan_workspace_pipeline_stats(app_root: &Path, inst: &GameInstance) -> WorkspacePipelineStats {
    let (ws_dir, master_path) = resolve_workspace_master_path(app_root, inst);
    let origin_count = count_origin_entries(&ws_dir.join("origin").join("origin.json"));
    let delta_count = count_jsonl_lines(&ws_dir.join("delta").join("delta_queue.jsonl"));
    let master_present = master_path.is_file();
    let (master_translated, master_total) = if master_present {
        game_assets::read_master_stats_for_lang(&master_path, Some(&inst.source_lang))
            .map(|st| (st.translated, st.total))
            .unwrap_or((0, 0))
    } else {
        (0, 0)
    };
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
    let has_test_backup = backup_service::load_manifest(&bdir)
        .ok()
        .is_some_and(|m| m.commit_started || m.files.iter().any(|f| f.patched_sha256.is_some()));
    WorkspacePipelineStats {
        target_id: inst.id.clone(),
        workspace_dir: ws_dir,
        origin_count,
        delta_count,
        master_translated,
        master_total,
        master_present,
        master_path: master_present.then_some(master_path),
        has_test_backup,
    }
}

pub fn parse_qa_sample_line(raw: &str) -> (String, String, String) {
    let t = raw.trim();
    if let Some(open) = t.find('[') {
        if let Some(rel_close) = t[open + 1..].find(']') {
            let close = open + 1 + rel_close;
            let kind = t[..open].trim().to_string();
            let key = t[open + 1..close].trim().to_string();
            let detail = t[close + 1..].trim().trim_start_matches(':').trim().to_string();
            return (if kind.is_empty() { "issue".into() } else { kind }, key, detail);
        }
    }
    ("issue".into(), String::new(), t.to_string())
}

/// Streams `translation_master.json` in O(1) memory and extracts `(source, target)` ONLY for `wanted_keys`.
pub fn lookup_master_entries(master_path: &Path, wanted_keys: &[String]) -> HashMap<String, (String, String)> {
    let wanted: HashSet<&str> = wanted_keys.iter().map(String::as_str).filter(|k| !k.is_empty()).collect();
    if wanted.is_empty() || !master_path.is_file() {
        return HashMap::new();
    }
    #[derive(serde::Deserialize)]
    struct EntryLite {
        #[serde(default)]
        source: String,
        #[serde(default)]
        target: String,
    }
    struct EntriesLookup<'a>(&'a HashSet<&'a str>);
    impl<'de> Visitor<'de> for EntriesLookup<'_> {
        type Value = HashMap<String, (String, String)>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("entries map") }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut found = HashMap::with_capacity(self.0.len());
            while let Some(k) = map.next_key::<String>()? {
                if self.0.contains(k.as_str()) {
                    let e: EntryLite = map.next_value()?;
                    found.insert(k, (e.source, e.target));
                } else {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
            Ok(found)
        }
    }
    struct EntriesField<'a>(&'a HashSet<&'a str>);
    impl<'de> serde::de::DeserializeSeed<'de> for EntriesField<'_> {
        type Value = HashMap<String, (String, String)>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_map(EntriesLookup(self.0))
        }
    }
    struct RootLookup<'a>(&'a HashSet<&'a str>);
    impl<'de> Visitor<'de> for RootLookup<'_> {
        type Value = HashMap<String, (String, String)>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str("master json root") }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = HashMap::new();
            while let Some(k) = map.next_key::<String>()? {
                if k == "entries" {
                    out = map.next_value_seed(EntriesField(self.0))?;
                } else {
                    let _: IgnoredAny = map.next_value()?;
                }
            }
            Ok(out)
        }
    }
    let Ok(file) = fs::File::open(master_path) else { return HashMap::new(); };
    let reader = BufReader::with_capacity(64 * 1024, file);
    let mut de = serde_json::Deserializer::from_reader(reader);
    de.deserialize_map(RootLookup(&wanted)).unwrap_or_default()
}

/// Parses `audit --json-progress` NDJSON output into a structured `QaAuditReport` (capped at 50 editable issues).
pub fn parse_qa_audit_json(raw_lines: &[String], target_id: &str, master_path: Option<&Path>) -> Option<QaAuditReport> {
    let mut done_val: Option<serde_json::Value> = None;
    for line in raw_lines {
        let t = line.trim();
        if t.is_empty() { continue; }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
            if v.get("event").and_then(|e| e.as_str()) == Some("done") || v.get("total_issues").is_some() {
                done_val = Some(v);
            }
        }
    }
    let v = done_val.or_else(|| serde_json::from_str::<serde_json::Value>(raw_lines.join("\n").trim()).ok())?;
    let total_issues = v.get("total_issues").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let total_entries = v.get("total_entries").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    let pass = v.get("pass").and_then(|x| x.as_bool()).unwrap_or(total_issues == 0);
    let summary = v.get("summary").and_then(|x| x.as_str()).map(String::from)
        .unwrap_or_else(|| format!("Audit {}: {} entries | {} issue(s)", if pass { "PASS" } else { "FAIL" }, total_entries, total_issues));

    let mut raw_samples: Vec<String> = Vec::new();
    for field in ["samples", "glyph_samples"] {
        if let Some(arr) = v.get(field).and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    raw_samples.push(s.to_string());
                }
            }
        }
    }

    let mut merged: Vec<QaAuditIssue> = Vec::new();
    let mut key_pos: HashMap<String, usize> = HashMap::new();
    for raw in raw_samples {
        let (kind, key, detail) = parse_qa_sample_line(&raw);
        if !key.is_empty() {
            if let Some(&idx) = key_pos.get(&key) {
                let prev = &mut merged[idx];
                if !prev.kind.contains(&kind) {
                    prev.kind = format!("{}, {}", prev.kind, kind);
                }
                if !detail.is_empty() && !prev.detail.contains(&detail) {
                    prev.detail = if prev.detail.is_empty() { detail } else { format!("{} | {}", prev.detail, detail) };
                }
                prev.raw = format!("{}\n{}", prev.raw, raw);
                continue;
            }
        }
        if merged.len() >= 50 { break; }
        if !key.is_empty() {
            key_pos.insert(key.clone(), merged.len());
        }
        merged.push(QaAuditIssue {
            raw,
            kind,
            key,
            detail,
            source: String::new(),
            current_target: String::new(),
        });
    }

    if let Some(mp) = master_path {
        let keys: Vec<String> = merged.iter().filter(|i| !i.key.is_empty()).map(|i| i.key.clone()).collect();
        let map = lookup_master_entries(mp, &keys);
        for iss in &mut merged {
            if let Some((src, tgt)) = map.get(&iss.key) {
                iss.source = src.clone();
                iss.current_target = tgt.clone();
            }
        }
    }

    Some(QaAuditReport {
        target_id: target_id.to_string(),
        master_path: master_path.map(Path::to_path_buf),
        pass,
        total_entries,
        total_issues,
        summary,
        issues: merged,
    })
}

/// Atomically updates 1..=50 flagged entries' `target` field inside `translation_master.json`
/// (preserving all v1/v2 fields verbatim via `serde_json::Value` + `backup_service::atomic_write_bytes`).
pub fn apply_inline_qa_fixes(master_path: &Path, edits: &[(String, String)]) -> Result<usize, String> {
    if edits.is_empty() {
        return Err("No QA edits to save".into());
    }
    if edits.len() > 50 {
        return Err(format!("Inline QA Fixer supports up to 50 entries per batch (got {})", edits.len()));
    }
    if !master_path.is_file() {
        return Err(format!("Master file not found: {}", master_path.display()));
    }
    let raw = fs::read_to_string(master_path)
        .map_err(|e| format!("Failed reading {}: {e}", master_path.display()))?;
    let mut doc: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Invalid master JSON: {e}"))?;
    let entries = doc
        .get_mut("entries")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "Master JSON is missing an 'entries' object".to_string())?;
    let mut updated = 0usize;
    for (key, new_target) in edits {
        let Some(obj) = entries.get_mut(key).and_then(|v| v.as_object_mut()) else {
            continue;
        };
        let prev = obj.get("target").and_then(|v| v.as_str()).unwrap_or("");
        if prev != new_target {
            obj.insert("target".into(), serde_json::Value::String(new_target.clone()));
            let is_locked = obj.get("status").and_then(|v| v.as_str()).is_some_and(|s| s.eq_ignore_ascii_case("locked"));
            if !is_locked {
                obj.insert("status".into(), serde_json::Value::String("reviewed".into()));
            }
            updated += 1;
        }
    }
    let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| format!("Serialize master JSON failed: {e}"))?;
    backup_service::atomic_write_bytes(master_path, &bytes)?;
    Ok(updated)
}

fn run_verified_addon_capture(
    app_root: &Path,
    addon: &AddonManifest,
    args: &[String],
    extra_envs: &[(&str, String)],
    ro_paths: &[PathBuf],
    rw_paths: &[PathBuf],
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<Vec<String>, String> {
    let joined = addon_service::run_addon_command_sandboxed(
        app_root,
        addon,
        args,
        extra_envs,
        ro_paths,
        rw_paths,
        on_progress,
    )?;
    Ok(joined.lines().map(ToString::to_string).collect())
}

fn run_addon_audit_parsed(
    app_root: &Path,
    addon: &AddonManifest,
    inst: &GameInstance,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<QaAuditReport, String> {
    let (ws_dir, master_p) = resolve_workspace_master_path(app_root, inst);
    if !master_p.is_file() {
        return Err(format!("Master file not found: {}", master_p.display()));
    }
    let raw_args = addon
        .effective_actions()
        .into_iter()
        .find(|a| a.id == "audit")
        .map(|a| a.args)
        .unwrap_or_else(|| {
            vec![
                "audit".into(),
                "--master".into(),
                "{master_path}".into(),
                "--json-progress".into(),
            ]
        });
    let mut args = addon_service::expand_action_args(app_root, inst, &addon.inputs, &raw_args)?;
    if !args.iter().any(|a| a == "--json-progress") {
        args.push("--json-progress".into());
    }
    let mut ro_paths: Vec<PathBuf> = Vec::new();
    if let Some(parent) = master_p.parent() {
        ro_paths.push(parent.to_path_buf());
    }
    if ws_dir.exists() && !ro_paths.iter().any(|p| p == &ws_dir) {
        ro_paths.push(ws_dir.clone());
    }
    let pack_dir = resolve_workspace_pack_dir(app_root, inst, &ws_dir, &master_p);
    if pack_dir.exists() && !ro_paths.iter().any(|p| p == &pack_dir) {
        ro_paths.push(pack_dir);
    }
    let out = addon_service::run_addon_command_sandboxed_raw(app_root, addon, &args, &[], &ro_paths, &[], on_progress)?;
    let lines: Vec<String> = out.stdout.lines().map(ToString::to_string).collect();
    if let Some(qa) = parse_qa_audit_json(&lines, &inst.id, Some(&master_p)) {
        return Ok(qa);
    }
    if out.status_code != 0 {
        let msg = out.stderr.trim();
        let detail = if msg.is_empty() { out.stdout.trim() } else { msg };
        let tail = detail.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("Add-on audit failed");
        return Err(format!("{} exited with code {}: {}", addon.name, out.status_code, tail));
    }
    Ok(QaAuditReport {
        target_id: inst.id.clone(),
        master_path: Some(master_p),
        pass: true,
        total_entries: 0,
        total_issues: 0,
        summary: addon_service::summarize_addon_stdout(&lines, &addon.name, "Audit"),
        issues: Vec::new(),
    })
}

fn build_workspace_master_pack_zip(
    app_root: &Path,
    inst: &GameInstance,
    dst_zip: &Path,
) -> Result<(PathBuf, String, ModPackage), String> {
    let (ws_dir, master_p) = resolve_workspace_master_path(app_root, inst);
    let ws_master = ws_dir.join("master").join("translation_master.json");
    if !ws_master.is_file() {
        let (lcode, _, _) = inst.effective_language_spec(None);
        return catalog_service::build_mod_package_zip(app_root, inst, Some(&lcode), None, None, "", dst_zip);
    }
    let (lcode, _, thai) = inst.effective_language_spec(None);
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let stage = ws_dir.join(format!(".staging_master_pack_{stamp}"));
    if stage.exists() { let _ = fs::remove_dir_all(&stage); }
    fs::create_dir_all(stage.join("pack")).map_err(|e| e.to_string())?;
    let res = (|| -> Result<(PathBuf, String, ModPackage), String> {
        fs::copy(&master_p, stage.join("pack").join("translation_master.json"))
            .map_err(|e| format!("Copy workspace master failed: {e}"))?;
        let fonts_base = resolve_workspace_pack_dir(app_root, inst, &ws_dir, &master_p);
        let src_fonts = if fonts_base.join("fonts").is_dir() {
            fonts_base.join("fonts")
        } else {
            fonts_base.join("pack").join("fonts")
        };
        let has_fonts = if src_fonts.is_dir() && fs::read_dir(&src_fonts).ok().is_some_and(|mut r| r.next().is_some()) {
            instance_service::copy_dir_filtered(&fonts_base, &src_fonts, &stage.join("pack").join("fonts"))?;
            true
        } else {
            false
        };
        if let Some(icon_src) = package_store::resolve_pack_icon_path(&fonts_base)
            .or_else(|| package_store::resolve_pack_icon_path(&inst_root))
        {
            if let Some(ext) = icon_src.extension().and_then(|e| e.to_str()) {
                let _ = fs::copy(&icon_src, stage.join("pack").join(format!("icon.{}", ext.to_ascii_lowercase())));
            }
        }
        let author = if inst.author.trim().is_empty() { "community" } else { inst.author.trim() };
        let ver = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.trim() };
        let pack_id = package_store::clean_pack_slug(&format!("{}-{}-{}", inst.id, lcode, author), &inst.id);
        let m_sha = backup_service::file_sha256_hex(&master_p).ok();
        let target_ver = inst.saved_game_dir()
            .and_then(|gd| addon_service::probe_addon_game_version(app_root, inst, &gd))
            .unwrap_or_default();
        let pkg = ModPackage {
            schema_version: package_store::PACK_SCHEMA_V2.into(),
            id: pack_id,
            name: format!("{} ({})", inst.display_name, lcode.to_uppercase()),
            author: author.to_string(),
            target_instance_id: inst.id.clone(),
            game_id: inst.id.clone(),
            game_key: if inst.game_key.is_empty() { inst.id.clone() } else { inst.game_key.clone() },
            game_exe: inst.executable_name.clone(),
            server: inst.effective_server(),
            binding_mode: "explicit".into(),
            source_lang: inst.source_lang.clone(),
            target_lang: lcode,
            pack_version: ver.to_string(),
            target_game_version: target_ver.clone(),
            supported_game_versions: Vec::new(),
            use_thai_shaper: thai,
            master_path: Some("pack/translation_master.json".into()),
            override_dir: None,
            fonts_dir: if has_fonts { Some("pack/fonts".into()) } else { None },
            channel_url: inst.channel_url.clone().filter(|u| u.trim().starts_with("https://")),
            master_sha256: m_sha,
            translation_source: None,
            description: inst.description.clone(),
            min_hub_version: None,
            required_features: Vec::new(),
        };
        pkg.validate_strict_binding()?;
        backup_service::atomic_write_bytes(
            &stage.join(package_store::PACK_META_FILE),
            serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?.as_bytes(),
        )?;
        instance_service::build_pack_manifest(&stage, inst, &target_ver)?;
        security::safe_zip_dir(&stage, dst_zip)?;
        let sha = backup_service::file_sha256_hex(dst_zip)?;
        Ok((dst_zip.to_path_buf(), sha, pkg))
    })();
    let _ = fs::remove_dir_all(&stage);
    res
}

fn build_standalone_overlay_pack_zip(
    app_root: &Path,
    addon: &AddonManifest,
    inst: &GameInstance,
    dst_zip: &Path,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<(PathBuf, String, ModPackage), String> {
    let gd = inst.saved_game_dir().filter(|p| p.is_dir()).or_else(|| inst.auto_detect_game_dir())
        .ok_or_else(|| format!("Game folder not configured for '{}'", inst.display_name))?;
    let game_exe_path = inst.resolve_game_exe(Some(&gd));
    backup_service::assert_instance_processes_closed(
        &inst.tracked_game_exe_name(), game_exe_path.as_deref(),
        &inst.tracked_launcher_exe_name(), inst.saved_launcher_exe().as_deref(),
    )?;
    let (ws_dir, master_p) = resolve_workspace_master_path(app_root, inst);
    if !master_p.is_file() {
        return Err(format!("Master translation file not found: {}", master_p.display()));
    }
    let pack_dir = resolve_workspace_pack_dir(app_root, inst, &ws_dir, &master_p);
    let (lcode, _, thai) = inst.effective_language_spec(None);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let stage = ws_dir.join(format!(".staging_overlay_pack_{stamp}"));
    let ov_dir = stage.join("pack").join("override");
    let cfg_path = ws_dir.join(format!(".staging_overlay_cfg_{stamp}.json"));
    if stage.exists() { let _ = fs::remove_dir_all(&stage); }
    fs::create_dir_all(&ov_dir).map_err(|e| e.to_string())?;

    let res = (|| -> Result<(PathBuf, String, ModPackage), String> {
        let mut args = vec![
            "build-patch".into(),
            "--game-dir".into(), gd.display().to_string(),
            "--pack-dir".into(), pack_dir.display().to_string(),
            "--master".into(), master_p.display().to_string(),
            "--out-dir".into(), ov_dir.display().to_string(),
            "--lang".into(), lcode.clone(),
        ];
        let mut envs = vec![
            ("IMUGI_GAME_DIR", gd.display().to_string()),
            ("IMUGI_PACK_DIR", pack_dir.display().to_string()),
            ("IMUGI_OUT_DIR", ov_dir.display().to_string()),
            ("IMUGI_LANG", lcode.clone()),
            ("IMUGI_MASTER_PATH", master_p.display().to_string()),
        ];
        let dname = inst.data_dir_name.trim();
        if !dname.is_empty() {
            envs.push(("IMUGI_DATA_DIR_NAME", dname.to_string()));
        }
        let mut ro_paths = vec![gd.clone(), pack_dir.clone()];
        if let Some(mp) = master_p.parent() {
            if !ro_paths.iter().any(|p| p == mp) {
                ro_paths.push(mp.to_path_buf());
            }
        }
        if !inst.driver_config.is_null() {
            let cfg_bytes = serde_json::to_vec_pretty(&inst.driver_config).map_err(|e| e.to_string())?;
            backup_service::atomic_write_bytes(&cfg_path, &cfg_bytes)?;
            args.push("--driver-config".into());
            args.push(cfg_path.display().to_string());
            envs.push(("IMUGI_DRIVER_CONFIG", cfg_path.display().to_string()));
            ro_paths.push(cfg_path.clone());
        }
        let rw_paths = vec![ov_dir.clone()];
        let lines = run_verified_addon_capture(app_root, addon, &args, &envs, &ro_paths, &rw_paths, &mut |p, m| {
            on_progress(0.08 + p * 0.72, m);
        })?;
        let _ = lines;
        on_progress(0.84, "Writing pack metadata & manifest...");
        let author = if inst.author.trim().is_empty() { "community" } else { inst.author.trim() };
        let ver = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.trim() };
        let mut eff_inst = inst.clone();
        if eff_inst.patcher_addon.as_deref().map(str::trim).unwrap_or("").is_empty() {
            eff_inst.patcher_addon = Some(addon.id.clone());
        }
        let target_ver = addon_service::probe_addon_game_version(app_root, &eff_inst, &gd).unwrap_or_default();
        let pack_id = package_store::clean_pack_slug(&format!("{}-{}-overlay-{}", inst.id, lcode, author), &inst.id);
        let pkg = ModPackage {
            schema_version: package_store::PACK_SCHEMA_V2.into(),
            id: pack_id,
            name: format!("{} ({} Overlay)", inst.display_name, lcode.to_uppercase()),
            author: author.to_string(),
            target_instance_id: inst.id.clone(),
            game_id: inst.id.clone(),
            game_key: if inst.game_key.is_empty() { inst.id.clone() } else { inst.game_key.clone() },
            game_exe: inst.executable_name.clone(),
            server: inst.effective_server(),
            binding_mode: "explicit".into(),
            source_lang: inst.source_lang.clone(),
            target_lang: lcode,
            pack_version: ver.to_string(),
            target_game_version: target_ver.clone(),
            supported_game_versions: Vec::new(),
            use_thai_shaper: thai,
            master_path: None,
            override_dir: Some("pack/override".into()),
            fonts_dir: None,
            channel_url: inst.channel_url.clone().filter(|u| u.trim().starts_with("https://")),
            master_sha256: None,
            translation_source: None,
            description: inst.description.clone(),
            min_hub_version: None,
            required_features: Vec::new(),
        };
        pkg.validate_strict_binding()?;
        backup_service::atomic_write_bytes(
            &stage.join(package_store::PACK_META_FILE),
            serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?.as_bytes(),
        )?;
        instance_service::build_pack_manifest(&stage, inst, &target_ver)?;
        on_progress(0.92, "Compressing standalone overlay .imugi.zip...");
        security::safe_zip_dir(&stage, dst_zip)?;
        let sha = backup_service::file_sha256_hex(dst_zip)?;
        on_progress(1.0, "Done");
        Ok((dst_zip.to_path_buf(), sha, pkg))
    })();
    let _ = fs::remove_dir_all(&stage);
    let _ = fs::remove_file(&cfg_path);
    res
}

/// Safe 1-Click Language Pack switch (`Verify -> Restore Original -> Select -> Patch New Pack`).
/// Blocks switching to older/incompatible game builds or when processes/backups are unsafe BEFORE touching any file.
pub fn run_safe_switch_pack(
    app_root: &Path,
    cur: &GameInstance,
    settings: &LauncherSettings,
    pack_id: &str,
    lang_code: &str,
    force_addon_convert: bool,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<(GameInstance, String), String> {
    let inst_root = instance::resolve_instance_root(app_root, cur);
    let bdir = instance::resolve_app_path(&inst_root, &cur.backup_dir);
    let gd = cur.auto_detect_game_dir().ok_or_else(|| "Game folder not found — configure path in Settings".to_string())?;
    let game_exe_path = cur.resolve_game_exe(Some(&gd));
    backup_service::assert_instance_processes_closed(
        &cur.tracked_game_exe_name(), game_exe_path.as_deref(),
        &cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref(),
    )?;

    let pkgs = package_store::load_all_packages(app_root);
    let opts = package_store::packs_for_game(app_root, cur, &pkgs);
    let target = opts.into_iter().find(|o| o.pack_id.eq_ignore_ascii_case(pack_id))
        .ok_or_else(|| format!("Target language pack '{pack_id}' is not installed"))?;
    if !target.ready_to_patch {
        return Err(format!("Package '{}' is not ready to patch", target.label));
    }

    let _mf = backup_service::load_manifest(&bdir)
        .map_err(|e| format!("Cannot switch pack without a valid original backup: {e}"))?;
    on_progress(0.15, "Step 1/2: Restoring original game files...");
    restore_original_files(app_root, cur, &gd, &bdir)?;

    let mut next_inst = cur.clone();
    next_inst.active_pack_id = Some(target.pack_id.clone());
    next_inst.active_lang = Some(lang_code.to_string());
    instance::save_instance(app_root, &next_inst)?;

    on_progress(0.54, &format!("Step 2/2: Applying '{}'...", target.label));
    let (n, kind) = match apply_selected_pack_patch(
        app_root, &next_inst, settings, &gd, &bdir, Some(&target), force_addon_convert,
        &mut |p, msg| on_progress(0.54 + p * 0.44, msg),
    ) {
        Ok(res) => res,
        Err(e) => {
            // Roll back persisted active_pack_id / active_lang so disk and UI never stay stuck on a failed pack.
            let _ = instance::save_instance(app_root, cur);
            return Err(e);
        }
    };
    Ok((next_inst, format!("Switched to '{}' ({n} {kind} file(s))", target.label)))
}

/// Checks ONLY the currently selected language pack against `cur.package_sources`.
/// If a newer pack version (or changed content) exists: restores first (if patched) -> downloads & verifies -> patches.
/// Returns `Ok(None)` when already up to date, no pack selected, or sources are unreachable offline (never blocks offline play).
pub type AutoUpdatePackResult = Option<(String, Vec<ModPackage>, Vec<RegistryEntry>)>;

pub fn auto_update_and_patch_selected_pack_if_needed(
    app_root: &Path,
    cur: &GameInstance,
    settings: &LauncherSettings,
    currently_patched: bool,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<AutoUpdatePackResult, String> {
    if !settings.auto_update_and_patch_on_play || cur.package_sources.is_empty() {
        return Ok(None);
    }
    let pkgs = package_store::load_all_packages(app_root);
    let Some(sel) = package_store::resolve_selected_pack(app_root, cur, &pkgs) else {
        return Ok(None);
    };
    on_progress(0.28, "Checking selected language pack for updates...");
    let mut entries = Vec::new();
    for raw in &cur.package_sources {
        let eff = catalog_service::resolve_source_url(app_root, raw);
        if let Ok(doc) = instance_service::fetch_registry(&eff) {
            let lbl = if !doc.registry_name.trim().is_empty() { doc.registry_name } else { short_source_label(raw) };
            let is_loc = eff.starts_with("file://");
            for mut e in doc.instances { e.source_label = lbl.clone(); e.is_local_source = is_loc; entries.push(e); }
        }
    }
    if entries.is_empty() {
        return Ok(None);
    }
    let best = entries.iter()
        .filter(|e| e.matches_game(cur) && e.id.eq_ignore_ascii_case(&sel.pack_id))
        .max_by(|a, b| catalog_service::compare_pack_versions(&a.pack_version, &b.pack_version));
    let Some(best) = best else { return Ok(None); };
    let st = updater_service::check_pack_update_exact(
        Some(&sel.version), sel.master_sha256.as_deref(), &best.pack_version, best.master_sha256.as_deref(),
    );
    if !matches!(st, updater_service::PackUpdateExact::UpdateAvailable | updater_service::PackUpdateExact::ContentChangedSameVersion) {
        return Ok(None);
    }
    if !best.channel_url.starts_with("https://") && !best.channel_url.starts_with("file://") {
        return Ok(None);
    }

    let inst_root = instance::resolve_instance_root(app_root, cur);
    let bdir = instance::resolve_app_path(&inst_root, &cur.backup_dir);
    let gd = cur.auto_detect_game_dir().ok_or_else(|| "Game folder not found — configure path in Settings".to_string())?;
    let game_exe_path = cur.resolve_game_exe(Some(&gd));
    backup_service::assert_instance_processes_closed(
        &cur.tracked_game_exe_name(), game_exe_path.as_deref(),
        &cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref(),
    )?;
    on_progress(0.34, &format!("Downloading updated pack '{}' v{}...", best.name, best.pack_version));
    package_store::install_package_from_channel_url_with_progress(app_root, &best.channel_url, &mut |p, msg| {
        on_progress(0.34 + p * 0.16, msg);
    })?;
    let new_pkgs = package_store::load_all_packages(app_root);
    let updated_sel = package_store::resolve_selected_pack(app_root, cur, &new_pkgs)
        .ok_or_else(|| format!("Updated package '{}' not found after install", sel.pack_id))?;

    if currently_patched {
        on_progress(0.52, "Restoring original files before updating selected pack...");
        restore_original_files(app_root, cur, &gd, &bdir)?;
    }

    on_progress(0.58, &format!("Applying updated {} patch (v{})...", updated_sel.lang_code.to_uppercase(), best.pack_version));
    let _ = apply_selected_pack_patch(
        app_root, cur, settings, &gd, &bdir, Some(&updated_sel), false,
        &mut |p, m| on_progress(0.58 + p * 0.30, m),
    )?;

    Ok(Some((format!("Auto-updated & patched '{}' v{}", best.name, best.pack_version), new_pkgs, entries)))
}

#[allow(clippy::too_many_arguments, reason = "worker thread entry point takes owned state snapshots")]
pub fn spawn_worker(
    action: WorkerAction, mut inst: Option<GameInstance>, app_root: PathBuf, mut settings: LauncherSettings,
    catalog_snapshot: Vec<CatalogRecipeSummary>,
    logs_snapshot: Vec<String>, log_export_name: String, cancel_flag: Arc<AtomicBool>, waker: Option<Waker>, tx: Sender<WorkerMsg>,
) {
    thread::spawn(move || {
        let tx_panic = tx.clone();
        let waker_panic = waker.clone();
        let fallback_inst_id = inst.as_ref().map(|g| g.id.clone());
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let wake = || { if let Some(ref w) = waker { w(); } };
        let send_prog = |p: f32, msg: &str| { let _ = tx.send(WorkerMsg::Progress(p, msg.to_string())); wake(); };
        let send_diag = |lvl: &'static str, msg: String| { let _ = tx.send(WorkerMsg::DiagLog(lvl, msg)); wake(); };

        let mut updated_settings: Option<SettingsPatch> = None;
        let mut updated_instances: Option<(Vec<GameInstance>, Option<usize>)> = None;
        let mut updated_packages: Option<Vec<ModPackage>> = None;
        let mut updated_catalog: Option<Vec<CatalogRecipeSummary>> = None;
        let mut updated_addons: Option<Vec<crate::services::addon_service::AddonManifest>> = None;
        let mut available_addons: Option<Vec<crate::services::addon_service::AddonManifest>> = None;
        let mut app_update: Option<Result<settings_service::AppUpdateInfo, String>> = None;
        let mut staged_app_update: Option<updater_service::StagedAppUpdate> = None;
        let mut discovered: Option<Vec<RegistryEntry>> = None;
        let mut pending_import: Option<crate::services::local_repo::PendingInstanceImport> = None;
        let mut pending_form_pick: Option<(u8, PathBuf)> = None;
        let mut pending_storage_dir: Option<PathBuf> = None;
        let mut new_app_root: Option<PathBuf> = None;
        let mut tool_picked_target: Option<(PathBuf, Option<PathBuf>)> = None;
        let mut workspace_stats: Option<WorkspacePipelineStats> = None;
        let mut qa_audit_report: Option<QaAuditReport> = None;
        let mut saved_qa_edits: Vec<(String, String)> = Vec::new();
        let mut draft_probe_result: Option<DraftProbeOutcome> = None;
        let mut precomputed_local_probe: Option<Option<LocalProbeResult>> = None;
        let mut precomputed_remote_probe: Option<Option<version_probe::RemoteProbeResult>> = None;
        let mut precomputed_probe_persisted = false;
        let (mut open_imported, mut open_update_modal, mut start_session_watch, mut exit_app, mut not_found) = (false, false, false, false, false);

        let reload_list = |focus_id: Option<&str>| -> Option<(Vec<GameInstance>, Option<usize>)> {
            let all = instance::load_all_instances(&app_root).ok()?;
            let idx = focus_id.and_then(|id| all.iter().position(|p| p.id.eq_ignore_ascii_case(id)));
            Some((all, idx))
        };

        let reload_sources = |urls: &[String]| -> (Vec<RegistryEntry>, Vec<String>) {
            let (mut entries, mut errs) = (Vec::new(), Vec::new());
            for raw in urls {
                let eff = catalog_service::resolve_source_url(&app_root, raw);
                match instance_service::fetch_registry(&eff) {
                    Ok(doc) => {
                        let lbl = if !doc.registry_name.trim().is_empty() { doc.registry_name } else { short_source_label(raw) };
                        let is_loc = eff.starts_with("file://");
                        for mut e in doc.instances { e.source_label = lbl.clone(); e.is_local_source = is_loc; entries.push(e); }
                    }
                    Err(e) => errs.push(e),
                }
            }
            (entries, errs)
        };

        let summary: Result<String, String> = match action {
            WorkerAction::RefreshCatalog => {
                send_prog(0.20, "Loading Instance Catalog...");
                let (list, errs) = catalog_service::load_catalog_from_sources(&app_root, &settings.effective_catalog_sources());
                send_prog(0.56, "Syncing catalog icons...");
                let _ = catalog_service::sync_catalog_icons_only(&app_root, &list);
                send_prog(0.76, "Syncing installed instance artwork...");
                let synced_art = catalog_service::sync_missing_or_changed_artwork(&app_root, &list);
                if synced_art > 0 { updated_instances = reload_list(None); }
                send_prog(0.94, "Finalizing Instance Catalog...");
                let installed_all = instance::load_all_instances(&app_root).unwrap_or_default();
                let upd_count = installed_all.iter().filter(|g| {
                    list.iter().any(|r| r.matches_instance(g) && catalog_service::instance_needs_recipe_update(g, r))
                }).count();
                updated_catalog = Some(list);
                if upd_count > 0 {
                    Ok(format!("UPD_FOUND_N::{upd_count}"))
                } else if !errs.is_empty() {
                    Err(errs.join(" | "))
                } else {
                    Ok("UPD_UPTODATE".into())
                }
            }
            WorkerAction::AddCatalogLocalSource => match settings_service::pick_json_dialog("Select Local Instance Source (instances_catalog.json or instance.json)") {
                Ok(Some(path)) => {
                    let url = format!("file://{}", path.display());
                    let (test_list, errs) = catalog_service::load_catalog_from_sources(&app_root, std::slice::from_ref(&url));
                    if test_list.is_empty() && !errs.is_empty() { Err(errs.join(" | ")) } else {
                        let mut fresh = settings_service::load_settings(&app_root);
                        let mut srcs = fresh.effective_catalog_sources();
                        if !srcs.iter().any(|x| x.eq_ignore_ascii_case(&url)) { srcs.push(url); }
                        fresh.catalog_sources = srcs.clone(); fresh.catalog_source_url = None;
                        settings_service::save_settings(&app_root, &fresh).map(|_| {
                            settings.catalog_sources = srcs.clone();
                            settings.catalog_source_url = None;
                            updated_settings = Some(SettingsPatch::CatalogSources(srcs));
                            let (merged, _) = catalog_service::load_catalog_from_sources(&app_root, &fresh.effective_catalog_sources());
                            let _ = catalog_service::sync_catalog_icons_only(&app_root, &merged);
                            let cnt = merged.len(); updated_catalog = Some(merged);
                            format!("Added Instance Source ({cnt} entry/entries)")
                        })
                    }
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::InstallCatalogRecipe(ref recipe) => {
                send_prog(0.22, &format!("Downloading recipe & artwork for '{}'...", recipe.display_name));
                if cancel_flag.load(Ordering::SeqCst) { Ok("Install canceled".into()) } else {
                    catalog_service::install_catalog_recipe_from_source(&app_root, recipe).map(|(g, created)| {
                        send_prog(0.88, &format!("Finalizing '{}'...", g.display_name));
                        let (id, name) = (g.id.clone(), g.display_name.clone());
                        inst = Some(g); updated_instances = reload_list(Some(&id)); open_imported = false;
                        if created { format!("Installed Instance '{name}' — click Open or return to Hub") }
                        else { format!("Instance '{name}' is already installed") }
                    })
                }
            }
            WorkerAction::UpdateCatalogInstance(ref existing_id, ref recipe) => {
                send_prog(0.22, &format!("Downloading update '{}' -> v{}...", recipe.display_name, recipe.recipe_version));
                if cancel_flag.load(Ordering::SeqCst) { Ok("Update canceled".into()) } else {
                    catalog_service::update_installed_instance_from_recipe(&app_root, existing_id, recipe).map(|g| {
                        send_prog(0.88, &format!("Saving '{}' v{}...", g.display_name, g.pack_version));
                        let (id, name, ver) = (g.id.clone(), g.display_name.clone(), g.pack_version.clone());
                        inst = Some(g); updated_instances = reload_list(Some(&id));
                        format!("Updated Instance '{name}' to v{ver} (local paths preserved)")
                    })
                }
            }
            WorkerAction::UpdateAllCatalogInstances(ref items) => {
                let total = items.len().max(1);
                let mut done_n = 0usize;
                let mut errs = Vec::new();
                for (i, (existing_id, recipe)) in items.iter().enumerate() {
                    if cancel_flag.load(Ordering::SeqCst) { break; }
                    send_prog((i as f32 + 0.2) / total as f32, &format!("Updating {}/{}: {} -> v{}...", i + 1, total, recipe.display_name, recipe.recipe_version));
                    match catalog_service::update_installed_instance_from_recipe(&app_root, existing_id, recipe) {
                        Ok(_) => {
                            done_n += 1;
                        }
                        Err(e) => errs.push(format!("{}: {e}", recipe.display_name)),
                    }
                }
                updated_instances = reload_list(None);
                let (cat, _) = catalog_service::load_catalog_from_sources(&app_root, &settings.effective_catalog_sources());
                updated_catalog = Some(cat);
                if !errs.is_empty() && done_n == 0 { Err(errs.join(" | ")) }
                else if !errs.is_empty() { Ok(format!("Updated {done_n}/{total} instance(s) ({} failed)", errs.len())) }
                else { Ok(format!("Updated {done_n} instance(s)")) }
            }
            WorkerAction::InspectGameFolder => match settings_service::pick_folder_dialog("Select Game Folder to Auto-Fill") {
                Ok(Some(dir)) => crate::services::local_repo::inspect_folder_for_import_with_catalog(&app_root, &dir, &catalog_snapshot).map(|mut p| {
                    let dd = nested_data_dir(&p.instance, &dir);
                    let probed = version_probe::probe_local_game_version(&p.instance, &dir, dd.as_deref(), &app_root);
                    let _ = apply_probe_to_instance(&mut p.instance, &probed);
                    if p.instance.local_version_probe.is_none() {
                        if let Some(rule) = probed.suggested_rule {
                            p.instance.local_version_probe = Some(rule);
                        }
                    }
                    let ver_note = p.instance.detected_game_version.as_deref()
                        .map(|v| format!(" · Build {v}"))
                        .unwrap_or_default();
                    let msg = format!("Detected {} ({}{ver_note}) — review fields and save", p.instance.display_name, p.instance.engine);
                    pending_import = Some(p);
                    msg
                }),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::ProbeDraftVersion { ref instance, target } => {
                send_prog(0.25, "Probing local game version...");
                let gd = instance.saved_game_dir().filter(|p| p.is_dir());
                let local = gd.as_deref().map(|dir| {
                    let dd = nested_data_dir(instance, dir);
                    version_probe::probe_local_game_version(instance, dir, dd.as_deref(), &app_root)
                });
                let has_remote = instance.has_remote_version_check();
                let remote_rep = if has_remote {
                    send_prog(0.70, "Testing remote version probe...");
                    Some(version_probe::test_remote_game_version_detailed(instance, gd.as_deref(), local.as_ref()))
                } else {
                    None
                };
                let remote = remote_rep.as_ref().and_then(|r| r.result.clone());
                let http_status = remote_rep.as_ref().and_then(|r| r.http_status);
                let remote_err = remote_rep.as_ref().and_then(|r| r.error.clone());
                let mut parts = Vec::new();
                if let Some(ref lp) = local {
                    if let Some(ref v) = lp.game_version {
                        parts.push(format!("Local: {v} ({})", lp.source_label));
                    }
                }
                if let Some(ref rp) = remote {
                    let src = match http_status {
                        Some(code) => format!("HTTP {code} · {}", rp.source_label),
                        None => rp.source_label.clone(),
                    };
                    parts.push(format!("Remote: {} ({src})", rp.version));
                }
                let err = if let Some(re) = remote_err {
                    Some(re)
                } else if parts.is_empty() {
                    if gd.is_none() && !has_remote {
                        Some("Select a Game Folder or configure an Upstream URL first".into())
                    } else {
                        Some("No version detected from configured probe".into())
                    }
                } else {
                    None
                };
                draft_probe_result = Some(DraftProbeOutcome {
                    target,
                    local,
                    remote,
                    http_status,
                    error: err.clone(),
                });
                if let Some(msg) = err {
                    not_found = true;
                    Ok(if parts.is_empty() { msg } else { format!("{} | {msg}", parts.join(" | ")) })
                } else {
                    Ok(parts.join(" | "))
                }
            }
            WorkerAction::PickPendingGameDir => match settings_service::pick_folder_dialog("Select Game Folder") {
                Ok(Some(dir)) => {
                    pending_form_pick = Some((3, dir.clone()));
                    Ok(format!("Selected folder: {}", dir.display()))
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::PickPendingGameExe => match settings_service::pick_exe_dialog("Select Game Executable (.exe)") {
                Ok(Some(exe)) => crate::services::security::validate_launcher_exe(&exe).map(|_| {
                    let name = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    pending_form_pick = Some((4, exe));
                    format!("Selected executable: {name}")
                }),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::PickPendingLauncherExe => match settings_service::pick_exe_dialog("Select Official Launcher Executable (.exe)") {
                Ok(Some(exe)) => crate::services::security::validate_launcher_exe(&exe).map(|_| {
                    let name = exe.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    pending_form_pick = Some((0, exe));
                    format!("Selected launcher: {name}")
                }),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::PickPendingCover => match settings_service::pick_image_dialog("Select Cover Image (PNG / WebP / JPG)") {
                Ok(Some(img)) => settings_service::validate_image_file_limits(&img, false).map(|(_, w, h)| {
                    let name = img.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    pending_form_pick = Some((1, img));
                    format!("Selected cover: {name} ({w}x{h})")
                }),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::PickPendingIcon => match settings_service::pick_image_dialog("Select Icon Image (PNG / WebP / JPG, max 2048px)") {
                Ok(Some(img)) => settings_service::validate_image_file_limits(&img, true).map(|(_, w, h)| {
                    let name = img.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    pending_form_pick = Some((2, img));
                    format!("Selected icon: {name} ({w}x{h})")
                }),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::InspectInstanceRecipe => match settings_service::pick_json_dialog("Select Instance Recipe (.json) to Inspect") {
                Ok(Some(path)) => crate::services::local_repo::inspect_json_for_import(&app_root, &path).map(|p| {
                    let msg = format!("Inspected recipe '{}' — review before confirming", p.instance.display_name);
                    pending_import = Some(p);
                    msg
                }),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::ExportGitHubCatalog(ref repo_filter) => match settings_service::pick_folder_dialog("Select Output Folder for Instance Library (instances_catalog.json)") {
                Ok(Some(dst)) => {
                    let all = instance::load_all_instances(&app_root).unwrap_or_default();
                    let filtered: Result<Vec<GameInstance>, String> = if let Some(want) = repo_filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        let m: Vec<_> = all.iter().filter(|g| g.source_repo.eq_ignore_ascii_case(want)).cloned().collect();
                        if m.is_empty() { Err(format!("No installed instances found in Local Library '{want}'")) } else { Ok(m) }
                    } else {
                        Ok(all)
                    };
                    filtered.and_then(|list| catalog_service::export_github_catalog_bundle(&list, &dst).map(|(p, n)| format!("Exported Instance Library ({n} instance(s)) -> {}", p.display())))
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::ExportInstanceRecipeById(ref target_id) => {
                let all = instance::load_all_instances(&app_root).unwrap_or_default();
                match all.into_iter().find(|g| g.id.eq_ignore_ascii_case(target_id)) {
                    Some(cur) => match settings_service::pick_export_recipe_dialog("Export Instance (.json)", &format!("{}.imugi-instance.json", cur.id)) {
                        Ok(Some(dst)) => instance_service::export_instance_recipe(&cur, &dst).map(|p| format!("Exported Instance -> {}", p.display())),
                        Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                    },
                    None => Err(format!("Instance '{target_id}' not found")),
                }
            }
            WorkerAction::CheckAppUpdate => {
                let ch_lbl = if settings.update_channel.eq_ignore_ascii_case("alpha") { "Alpha" } else { "Stable" };
                send_prog(0.30, &format!("Checking Imugi Hub release ({ch_lbl})..."));
                let app_res = settings_service::check_app_update_for_channel(&app_root, &settings.update_channel);
                app_update = Some(app_res.clone());

                send_prog(0.70, "Checking add-on updates...");
                let (found_addons, addon_errs) = crate::services::addon_service::fetch_addon_sources(&app_root, &settings.effective_addon_sources(&app_root));
                let installed_addons = crate::services::addon_service::load_installed_addons(&app_root);
                let addon_upd_count = installed_addons.iter().filter(|inst_a| {
                    found_addons.iter().any(|avail| avail.id.eq_ignore_ascii_case(&inst_a.id) && crate::services::addon_service::has_addon_update(inst_a, avail))
                }).count();
                updated_addons = Some(installed_addons);
                available_addons = Some(found_addons);

                match app_res {
                    Ok(info) if info.update_available && addon_upd_count > 0 => {
                        Ok(format!("UPD_FOUND_BOTH::v{}::{addon_upd_count}", info.latest_version))
                    }
                    Ok(info) if info.update_available => {
                        Ok(format!("UPD_FOUND_VER::v{}", info.latest_version))
                    }
                    Ok(_) if addon_upd_count > 0 => {
                        Ok(format!("UPD_FOUND_ADDON::{addon_upd_count}"))
                    }
                    Ok(info) => {
                        if !addon_errs.is_empty() {
                            Err(addon_errs.join(" | "))
                        } else if info.latest_version.eq_ignore_ascii_case(&info.current_version) {
                            Ok(format!("UPD_UPTODATE_VER::v{} ({ch_lbl})", info.current_version))
                        } else {
                            Ok(format!("UPD_UPTODATE_VER::v{} ({ch_lbl}: v{})", info.current_version, info.latest_version))
                        }
                    }
                    Err(e) => {
                        if addon_upd_count > 0 {
                            Ok(format!("UPD_FOUND_ADDON::{addon_upd_count}"))
                        } else if settings_service::is_no_alpha_release_error(&e) {
                            if !addon_errs.is_empty() {
                                Err(addon_errs.join(" | "))
                            } else {
                                Ok(format!("UPD_NO_ALPHA::{}", settings_service::APP_VERSION))
                            }
                        } else {
                            Err(e)
                        }
                    }
                }
            }
            WorkerAction::ApplyAppUpdate(ref info) => {
                updater_service::ensure_safe_to_apply_app_update().and_then(|()| {
                    std::env::current_exe().map_err(|e| e.to_string()).and_then(|cur_exe| {
                        let staged = updater_service::prepare_app_update_with_progress(&app_root, info, &cur_exe, &mut |p, msg| send_prog(p, msg))?;
                        updater_service::ensure_safe_to_apply_app_update()?;
                        send_prog(0.96, &format!("Update v{} ready — restarting...", staged.version));
                        match updater_service::launch_staged_update(&staged) {
                            Ok(()) => {
                                exit_app = true;
                                Ok(format!("Restarting into Imugi Hub v{}...", staged.version))
                            }
                            Err(e) => {
                                staged_app_update = Some(staged);
                                Err(e)
                            }
                        }
                    })
                })
            }
            WorkerAction::PublishPackageSource => match inst.as_ref() {
                Some(cur) => match settings_service::pick_folder_dialog("Select Output Folder for Package Source (registry.json + channels/)") {
                    Ok(Some(dst)) => {
                        let (lcode, _, _) = cur.effective_language_spec(None);
                        updater_service::publish_package_source_bundle(&app_root, cur, Some(&lcode), None, None, "", None, &dst)
                            .map(|(reg, _, _sha, pkg)| format!("Published Package Source '{}' -> {}", pkg.id, reg.display()))
                    }
                    Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                },
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::ExportInstanceRecipe => match inst.as_ref() {
                Some(cur) => match settings_service::pick_export_recipe_dialog("Export Instance (.json)", &format!("{}.imugi-instance.json", cur.id)) {
                    Ok(Some(dst)) => instance_service::export_instance_recipe(cur, &dst).map(|p| format!("Exported Instance -> {}", p.display())),
                    Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                },
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::ImportPack => match settings_service::pick_import_package_dialog("Import Language Package (.imugi.zip / .zip / .json)") {
                Ok(Some(pkg_path)) => {
                    send_prog(0.20, "Reading & verifying language package...");
                    package_store::install_package_from_file(&app_root, &pkg_path, inst.as_ref(), None, None, None, None)
                        .map(|(_pkg, maybe_game, msg)| {
                            send_prog(0.85, "Refreshing language pack library...");
                            updated_packages = Some(package_store::load_all_packages(&app_root));
                            if let Some(g) = maybe_game {
                                let id = g.id.clone();
                                inst = Some(g);
                                updated_instances = reload_list(Some(&id));
                            }
                            msg
                        })
                        .map_err(|e| format!("Package import failed: {e}"))
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::BuildModPackage => match inst.as_ref() {
                Some(cur) => {
                    let (lcode, _, _) = cur.effective_language_spec(None);
                    match settings_service::pick_export_zip_dialog("Build Master Pack v2 (.imugi.zip)", &format!("{}-{}-master.imugi.zip", cur.id, lcode)) {
                        Ok(Some(dst)) => build_workspace_master_pack_zip(&app_root, cur, &dst)
                            .map(|(saved, _sha, pkg)| format!("Built Master Pack '{}' -> {}", pkg.id, saved.display())),
                        Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                    }
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::BuildStandaloneOverlayPack { ref addon_id } => match inst.as_ref() {
                Some(cur) => {
                    let (lcode, _, _) = cur.effective_language_spec(None);
                    let installed = addon_service::load_installed_addons(&app_root);
                    let addon_opt = installed.into_iter().find(|a| a.id.eq_ignore_ascii_case(addon_id));
                    match addon_opt {
                        Some(addon) => match settings_service::pick_export_zip_dialog("Build Standalone Overlay Pack (.imugi.zip)", &format!("{}-{}-overlay.imugi.zip", cur.id, lcode)) {
                            Ok(Some(dst)) => build_standalone_overlay_pack_zip(&app_root, &addon, cur, &dst, &mut |p, m| send_prog(p, m))
                                .map(|(saved, _sha, pkg)| format!("Built Overlay Pack '{}' -> {}", pkg.id, saved.display())),
                            Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                        },
                        None => Err(format!("Add-on '{addon_id}' is not installed")),
                    }
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RefreshInstanceSources => match inst.as_ref() {
                Some(cur) => {
                    send_prog(0.40, "Checking Instance package sources...");
                    let (entries, errs) = reload_sources(&cur.package_sources);
                    let pkgs_now = package_store::load_all_packages(&app_root);
                    let installed_opts = package_store::packs_for_game(&app_root, cur, &pkgs_now);
                    let upd_count = installed_opts.iter().filter(|opt| {
                        entries.iter()
                            .filter(|e| e.matches_game(cur) && e.id.eq_ignore_ascii_case(&opt.pack_id))
                            .max_by(|a, b| catalog_service::compare_pack_versions(&a.pack_version, &b.pack_version))
                            .is_some_and(|e| matches!(
                                updater_service::check_pack_update_exact(Some(&opt.version), opt.master_sha256.as_deref(), &e.pack_version, e.master_sha256.as_deref()),
                                updater_service::PackUpdateExact::UpdateAvailable | updater_service::PackUpdateExact::ContentChangedSameVersion
                            ))
                    }).count();
                    discovered = Some(entries);
                    updated_packages = Some(pkgs_now);
                    if upd_count > 0 {
                        Ok(format!("UPD_FOUND_N::{upd_count}"))
                    } else if !errs.is_empty() {
                        Err(errs.join(" | "))
                    } else {
                        Ok("UPD_UPTODATE".into())
                    }
                }
                None => Ok("No active instance".into()),
            },
            WorkerAction::AddInstanceLocalSource => match inst.as_mut() {
                Some(cur) => match settings_service::pick_json_dialog("Select Local Package Source (registry.json or channel.json)") {
                    Ok(Some(path)) => {
                        let url = format!("file://{}", path.display());
                        instance_service::fetch_registry(&url).map_err(|e| format!("Invalid source manifest: {e}")).and_then(|_| {
                            if !cur.package_sources.contains(&url) { cur.package_sources.push(url); instance::save_instance(&app_root, cur)?; }
                            updated_instances = reload_list(Some(&cur.id));
                            let (entries, _) = reload_sources(&cur.package_sources);
                            let cnt = entries.len(); discovered = Some(entries);
                            Ok(format!("Added Local Package Source ({cnt} package(s))"))
                        })
                    }
                    Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                },
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::InstallRegistryChannel(ref url) => {
                package_store::install_package_from_channel_url_with_progress(&app_root, url, &mut |p, msg| send_prog(p, msg)).map(|(_pkg, maybe_game, msg)| {
                    updated_packages = Some(package_store::load_all_packages(&app_root));
                    if let Some(g) = maybe_game { let id = g.id.clone(); inst = Some(g); updated_instances = reload_list(Some(&id)); }
                    msg
                })
            }
            WorkerAction::UpdateInstalledPackages(ref urls) => {
                let total = urls.len().max(1);
                let (mut ok_n, mut errs) = (0usize, Vec::new());
                for (i, url) in urls.iter().enumerate() {
                    let base = i as f32 / total as f32;
                    let span = 1.0 / total as f32;
                    match package_store::install_package_from_channel_url_with_progress(&app_root, url, &mut |p, msg| {
                        let lbl = if total > 1 { format!("[{}/{total}] {msg}", i + 1) } else { msg.to_string() };
                        send_prog(base + p * span, &lbl);
                    }) {
                        Ok(_) => ok_n += 1,
                        Err(e) => errs.push(e),
                    }
                }
                updated_packages = Some(package_store::load_all_packages(&app_root));
                if !errs.is_empty() && ok_n == 0 { Err(errs.join(" | ")) }
                else if !errs.is_empty() { Ok(format!("Updated {ok_n}/{total} installed pack(s) ({} failed)", errs.len())) }
                else { Ok(format!("Updated {ok_n} installed pack(s)")) }
            }
            WorkerAction::VerifyBackup => match inst.as_ref() {
                Some(cur) => { let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&app_root, cur), &cur.backup_dir); send_prog(0.50, "Verifying backup files..."); backup_service::verify_backup_dir(&bdir).map(|(ok, tot)| format!("Backup verified ({ok}/{tot} files)")) }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::CleanBackup => match inst.as_ref() {
                Some(cur) => (|| -> Result<String, String> {
                    let gd = cur.saved_game_dir().filter(|p| p.is_dir()).or_else(|| cur.auto_detect_game_dir());
                    let game_exe_path = cur.resolve_game_exe(gd.as_deref());
                    backup_service::assert_instance_processes_closed(
                        &cur.tracked_game_exe_name(), game_exe_path.as_deref(),
                        &cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref(),
                    )?;
                    let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&app_root, cur), &cur.backup_dir);
                    let live_vers = gd.as_deref().and_then(|d| inspect_live_versions(&app_root, cur, d, &bdir));
                    let live_ref = live_vers.as_ref().map(|(b, s)| (b.as_str(), s.as_str()));
                    // When no comparable live build exists, drift against the patched manifest still unlocks a stale backup.
                    let data_dir = gd.as_deref().and_then(|g| resolve_restore_target_dir(cur, g, &bdir).ok());
                    backup_service::clean_backup_checked_with_drift(&bdir, live_ref, data_dir.as_deref())
                })(),
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::BrowseGameDir => match inst.as_mut() {
                Some(cur) => match settings_service::pick_folder_dialog("Select Game Folder") {
                    Ok(Some(dir)) if cur.resolve_data_dir(&dir).is_ok() => {
                        cur.game_dir = Some(dir.display().to_string());
                        if let Some(ge) = cur.resolve_game_exe(Some(&dir)) { if security::validate_launcher_exe(&ge).is_ok() { cur.game_exe = Some(ge.display().to_string()); } }
                        if let Some(le) = cur.auto_detect_launcher_exe(Some(&dir)) { if security::validate_launcher_exe(&le).is_ok() { cur.launcher_exe = Some(le.display().to_string()); } }
                        instance::save_instance(&app_root, cur).map(|_| { updated_instances = reload_list(Some(&cur.id)); "Saved game folder path".into() })
                    }
                    Ok(Some(_)) => Err(format!("Expected folder '{}' not found in selected directory", cur.data_dir_name)),
                    Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                },
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::BrowseGameExe => match inst.as_mut() {
                Some(cur) => match settings_service::pick_exe_dialog("Select Game Executable (.exe)") {
                    Ok(Some(exe)) => security::validate_launcher_exe(&exe).and_then(|_| {
                        cur.game_exe = Some(exe.display().to_string());
                        if let Some(fname) = exe.file_name().and_then(|n| n.to_str()) { cur.executable_name = fname.to_string(); }
                        if cur.game_dir.is_none() {
                            if let Some(parent) = exe.parent() {
                                if cur.resolve_data_dir(parent).is_ok() { cur.game_dir = Some(parent.display().to_string()); }
                            }
                        }
                        instance::save_instance(&app_root, cur).map(|_| { updated_instances = reload_list(Some(&cur.id)); "Saved game executable path".into() })
                    }),
                    Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                },
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::BrowseLauncherExe => match inst.as_mut() {
                Some(cur) => match settings_service::pick_exe_dialog("Select Official Launcher (.exe)") {
                    Ok(Some(exe)) => security::validate_launcher_exe(&exe).and_then(|_| {
                        cur.launcher_exe = Some(exe.display().to_string());
                        if let Some(fname) = exe.file_name().and_then(|n| n.to_str()) { cur.launcher_exe_name = fname.to_string(); }
                        instance::save_instance(&app_root, cur).map(|_| { updated_instances = reload_list(Some(&cur.id)); "Saved launcher executable path".into() })
                    }),
                    Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                },
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::BrowseToolGameDir => match settings_service::pick_folder_dialog("Select Target Game Folder") {
                Ok(Some(dir)) if dir.is_dir() => {
                    let lbl = format!("Target folder: {}", dir.display());
                    tool_picked_target = Some((dir, None));
                    Ok(lbl)
                }
                Ok(Some(dir)) => Err(format!("Selected path is not a folder: {}", dir.display())),
                Ok(None) => Ok("Canceled".into()),
                Err(e) => Err(e),
            },
            WorkerAction::BrowseToolGameExe => match settings_service::pick_exe_dialog("Select Target Game Executable (.exe)") {
                Ok(Some(exe)) => security::validate_launcher_exe(&exe).and_then(|_| {
                    let parent = exe.parent().ok_or_else(|| "Selected executable has no parent folder".to_string())?.to_path_buf();
                    let lbl = format!("Target executable: {}", exe.display());
                    tool_picked_target = Some((parent, Some(exe)));
                    Ok(lbl)
                }),
                Ok(None) => Ok("Canceled".into()),
                Err(e) => Err(e),
            },
            WorkerAction::ImportWorkspaceZip => match inst.as_ref() {
                Some(cur) => match settings_service::pick_import_package_dialog("Load Workspace (.imugi-work.zip / .zip)") {
                    Ok(Some(src)) => {
                        send_prog(0.45, "Importing workspace archive...");
                        let res = crate::services::addon_service::import_workspace_zip(&app_root, cur, &src)
                            .map(|ws| format!("Loaded workspace -> {}", ws.display()));
                        workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                        res
                    }
                    Ok(None) => Ok("Canceled".into()),
                    Err(e) => Err(e),
                },
                None => Err("Select a target game first".into()),
            },
            WorkerAction::ExportWorkspaceZip => match inst.as_ref() {
                Some(cur) => {
                    let def = format!("{}-workspace.imugi-work.zip", cur.id);
                    match settings_service::pick_export_zip_dialog("Export Workspace (.imugi-work.zip)", &def) {
                        Ok(Some(dst)) => {
                            send_prog(0.45, "Exporting workspace archive...");
                            let res = crate::services::addon_service::export_workspace_zip(&app_root, cur, &dst)
                                .map(|out| format!("Exported workspace -> {}", out.display()));
                            workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                            res
                        }
                        Ok(None) => Ok("Canceled".into()),
                        Err(e) => Err(e),
                    }
                }
                None => Err("Select a target game first".into()),
            },
            WorkerAction::PickCoverImage | WorkerAction::PickInstanceIcon => match inst.as_ref() {
                Some(cur) => {
                    let is_icon = matches!(action, WorkerAction::PickInstanceIcon);
                    let (title, stem) = if is_icon { ("Select Custom Instance Icon", "icon") } else { ("Select Custom Cover Image", "cover") };
                    match settings_service::pick_image_dialog(title) {
                        Ok(Some(p)) => {
                            let dst_dir = instance::resolve_instance_root(&app_root, cur).join("custom");
                            settings_service::validate_and_import_image(&p, &dst_dir, stem, is_icon)
                                .map(|(_, w, h, ext)| format!("Saved custom {stem} ({} {w}x{h})", ext.to_uppercase()))
                        }
                        Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
                    }
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::PickAppBackground => match settings_service::pick_image_dialog("Select App Background Image") {
                Ok(Some(p)) => {
                    let dst_dir = app_root.join("custom");
                    settings_service::validate_and_import_image(&p, &dst_dir, "app_bg", false).and_then(|(_, w, h, ext)| {
                        let rel = format!("custom/app_bg.{ext}");
                        let mut fresh = settings_service::load_settings(&app_root);
                        fresh.appearance.app_bg_path = Some(rel.clone());
                        fresh.appearance.bg_mode = "image".into();
                        settings_service::save_settings(&app_root, &fresh)?;
                        updated_settings = Some(SettingsPatch::AppBackground(rel));
                        Ok(format!("Saved app background ({} {w}x{h})", ext.to_uppercase()))
                    })
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::CleanGarbage(include_legacy) => {
                send_prog(0.5, "Cleaning temporary files & excess backup snapshots...");
                updater_service::clean_garbage(&app_root, settings.max_backup_versions, include_legacy)
                    .map(|(n, bytes)| format!("Cleaned {n} item(s) ({:.2} MB freed)", bytes as f64 / 1_048_576.0))
            }
            WorkerAction::ResetCustomizations => match inst.as_ref() {
                Some(cur) => instance_service::reset_custom_overrides(&instance::resolve_instance_root(&app_root, cur)).map(|_| "Restored default artwork".into()),
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::BrowseStorageDir => match settings_service::pick_folder_dialog("Select Data Storage Folder for Imugi Hub") {
                Ok(Some(dir)) => match settings_service::validate_storage_dir(&dir) {
                    Ok(valid) => {
                        if instance::is_same_dir_path(&app_root, &valid) {
                            Err("Selected folder is already the active storage directory".into())
                        } else {
                            pending_storage_dir = Some(valid);
                            Ok("Canceled".into())
                        }
                    }
                    Err(e) => Err(e),
                },
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::ApplyStorageDir(ref target_dir) => {
                send_prog(0.35, "Copying data to new storage folder...");
                settings_service::apply_storage_dir_change(&app_root, target_dir, true).map(|(moved, n)| {
                    new_app_root = Some(moved.clone());
                    format!("Switched data storage -> {} ({n} file(s) copied)", moved.display())
                })
            }
            WorkerAction::ResetStorageDir => {
                send_prog(0.35, "Moving data back to AppData...");
                settings_service::reset_storage_dir_to_appdata(&app_root, true).map(|(moved, n)| {
                    new_app_root = Some(moved.clone());
                    format!("Reset data storage -> {} ({n} file(s) copied)", moved.display())
                })
            }
            WorkerAction::WipeAllAppData => {
                send_prog(0.45, "Checking instances and wiping all app data...");
                settings_service::wipe_all_app_data(&app_root).map(|n| {
                    exit_app = true;
                    format!("Wiped all Imugi Hub user data ({n} item(s))")
                })
            }
            WorkerAction::BrowseLogDir => match settings_service::pick_folder_dialog("Select Log Output Folder") {
                Ok(Some(dir)) => {
                    let dir_str = dir.display().to_string();
                    let mut fresh = settings_service::load_settings(&app_root);
                    fresh.log_dir = Some(dir_str.clone());
                    settings_service::save_settings(&app_root, &fresh).map(|_| {
                        updated_settings = Some(SettingsPatch::LogDir(dir_str.clone()));
                        format!("Set log folder -> {dir_str}")
                    })
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::ExportLogs => match settings_service::pick_save_log_dialog("Save Log File", &settings.effective_log_dir(&app_root), &log_export_name) {
                Ok(Some(dst)) => settings_service::export_logs_to_path(&dst, &logs_snapshot).map(|s| format!("Saved log -> {}", s.display())),
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::Rescan => Ok("Scan complete".into()),
            WorkerAction::CheckInstanceVersion => match inst.as_mut() {
                Some(cur) => {
                    let gd = cur.saved_game_dir().filter(|p| cur.resolve_data_dir(p).is_ok()).or_else(|| cur.auto_detect_game_dir());
                    let running = is_instance_process_running(cur, gd.as_deref());
                    send_prog(0.25, "Probing local game version...");
                    let probed = if running {
                        None
                    } else {
                        gd.as_deref().map(|dir| {
                            version_probe::probe_local_game_version(cur, dir, nested_data_dir(cur, dir).as_deref(), &app_root)
                        })
                    };
                    let mut changed = probed.as_ref().is_some_and(|p| apply_probe_to_instance(cur, p));
                    let remote_outcome = if running || !cur.has_remote_version_check() {
                        None
                    } else {
                        send_prog(0.60, "Checking game server version...");
                        let out = version_probe::probe_remote_game_version_cached(cur, gd.as_deref(), probed.as_ref(), true);
                        if let Some(ref dlog) = out.diag_log {
                            send_diag("INFO", dlog.clone());
                        }
                        changed |= out.cache_changed;
                        Some(out)
                    };
                    if !cur.has_remote_version_check() {
                        changed |= clear_detected_remote_state(cur);
                    }
                    if changed && instance::save_instance(&app_root, cur).is_ok() {
                        updated_instances = reload_list(Some(&cur.id));
                        precomputed_probe_persisted = true;
                    }
                    let mut parts = Vec::new();
                    if let Some(ref p) = probed {
                        if let Some(ref v) = p.game_version {
                            parts.push(format!("Build {v} ({})", p.source_label));
                        }
                    }
                    if let Some(ref out) = remote_outcome {
                        if let Some(ref r) = out.result {
                            parts.push(format!("Server {}", r.version));
                        }
                    } else if running {
                        parts.push("Game or launcher is running — check paused".into());
                    }
                    precomputed_local_probe = Some(probed);
                    precomputed_remote_probe = Some(remote_outcome.and_then(|o| o.result));
                    if parts.is_empty() {
                        not_found = true;
                        Ok("No game version detected — verify Game Folder or Probe Config".into())
                    } else {
                        Ok(format!("Version check: {}", parts.join(" | ")))
                    }
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::AutoScanPaths => match inst.as_mut() {
                Some(cur) => {
                    send_prog(0.22, "Auto-scanning drives & Windows Registry for game folder...");
                    let prev_dir = cur.saved_game_dir();
                    let prev_exe = cur.saved_game_exe();
                    let prev_launcher = cur.saved_launcher_exe();
                    cur.game_dir = None;
                    cur.game_exe = None;
                    cur.launcher_exe = None;
                    if let Some(gd) = cur.auto_detect_game_dir() {
                        send_prog(0.72, "Detected game folder — resolving executables...");
                        cur.game_dir = Some(gd.display().to_string());
                        if let Some(ge) = cur.resolve_game_exe(Some(&gd)) {
                            cur.game_exe = Some(ge.display().to_string());
                        }
                        if let Some(le) = cur.auto_detect_launcher_exe(Some(&gd)) {
                            cur.launcher_exe = Some(le.display().to_string());
                        }
                        instance::save_instance(&app_root, cur).map(|_| {
                            updated_instances = reload_list(Some(&cur.id));
                            format!("Found game folder: {}", gd.display())
                        })
                    } else if let Some(ref pd) = prev_dir.filter(|p| cur.resolve_data_dir(p).is_ok()) {
                        cur.game_dir = Some(pd.display().to_string());
                        cur.game_exe = prev_exe.map(|p| p.display().to_string())
                            .or_else(|| cur.resolve_game_exe(Some(pd)).map(|p| p.display().to_string()));
                        cur.launcher_exe = prev_launcher.map(|p| p.display().to_string())
                            .or_else(|| cur.auto_detect_launcher_exe(Some(pd)).map(|p| p.display().to_string()));
                        instance::save_instance(&app_root, cur).map(|_| {
                            updated_instances = reload_list(Some(&cur.id));
                            format!("Found game folder: {}", pd.display())
                        })
                    } else {
                        let _ = instance::save_instance(&app_root, cur);
                        updated_instances = reload_list(Some(&cur.id));
                        not_found = true;
                        Ok(format!("Game folder not found ({}) — use Browse to select manually", cur.executable_name))
                    }
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::LaunchOfficial => match inst.as_mut() {
                Some(cur) => {
                    let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&app_root, cur), &cur.backup_dir);
                    send_prog(0.12, "Checking game files & updates...");
                    let gd = cur.saved_game_dir().filter(|p| cur.resolve_data_dir(p).is_ok()).or_else(|| cur.auto_detect_game_dir());
                    let running = is_instance_process_running(cur, gd.as_deref());
                    let probed = if running { None } else { probe_instance_live(&app_root, cur) };
                    let remote_opt = if running || !cur.has_remote_version_check() {
                        None
                    } else {
                        let out = version_probe::probe_remote_game_version_cached(cur, gd.as_deref(), probed.as_ref(), false);
                        if let Some(ref dlog) = out.diag_log {
                            send_diag("INFO", dlog.clone());
                        }
                        if out.cache_changed && instance::save_instance(&app_root, cur).is_ok() {
                            updated_instances = reload_list(Some(&cur.id));
                        }
                        out.result
                    };
                    let rep = launcher_service::inspect_game_state_with_probes(cur, cur.saved_game_dir().as_deref(), cur.saved_launcher_exe().as_deref(), &bdir, probed.as_ref(), remote_opt.as_ref(), &mut |p, msg| {
                        send_prog(0.12 + p * 0.78, msg);
                    });
                    if rep.health == HealthLevel::UpdateDetected && rep.is_patched && !rep.stale_backup_mismatch {
                        open_update_modal = true;
                        Ok("Game update detected while patched — restore original files first".into())
                    } else if !rep.can_launch_safely {
                        let reason = if !rep.warnings.is_empty() {
                            rep.warnings.join(" | ")
                        } else if rep.game_running {
                            format!("{} is already running", cur.tracked_game_exe_name())
                        } else if rep.launcher_running {
                            format!("{} is already open", cur.tracked_launcher_exe_name())
                        } else {
                            rep.recommendation
                        };
                        Err(format!("Launch paused: {reason}"))
                    } else {
                        let pre_step: Result<String, String> = if settings.auto_update_and_patch_on_play {
                            match auto_update_and_patch_selected_pack_if_needed(&app_root, cur, &settings, rep.is_patched, &mut |p, msg| send_prog(p, msg)) {
                                Ok(Some((note, new_pkgs, entries))) => {
                                    updated_packages = Some(new_pkgs);
                                    discovered = Some(entries);
                                    if cur.is_addon_driver() {
                                        updated_addons = Some(crate::services::addon_service::load_installed_addons(&app_root));
                                    }
                                    let post = launcher_service::inspect_game_state(cur, cur.saved_game_dir().as_deref(), cur.saved_launcher_exe().as_deref(), &bdir);
                                    if !post.can_launch_safely {
                                        Err(format!("Post-update safety check paused launch: {}", post.warnings.join(" | ")))
                                    } else {
                                        Ok(format!("{note} -> "))
                                    }
                                }
                                Ok(None) => Ok(String::new()),
                                Err(e) => Err(format!("Auto-update pack before Play failed: {e}")),
                            }
                        } else {
                            Ok(String::new())
                        };
                        pre_step.and_then(|auto_note| {
                            let direct = cur.effective_launch_mode() == "game";
                            send_prog(0.95, if direct { "Starting Game..." } else { "Starting Official Launcher..." });
                            let (primary, fallback) = if direct { (rep.game_exe.as_ref(), rep.launcher_exe.as_ref()) } else { (rep.launcher_exe.as_ref(), rep.game_exe.as_ref()) };
                            let tgt = primary.or_else(|| cur.is_launcher_only().then_some(fallback).flatten());
                            let missing_msg = if direct { "Game executable not found" } else { "Official Launcher executable not found" };
                            tgt.ok_or_else(|| missing_msg.to_string())
                                .and_then(|exe| launcher_service::spawn_official_launcher(exe).map(|_| {
                                    start_session_watch = true;
                                    format!("{auto_note}Started ({})", exe.display())
                                }))
                        })
                    }
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::ApplyPatch | WorkerAction::ApplyPatchForceAddon => match inst.as_ref() {
                Some(cur) => {
                    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
                    let force_addon_convert = matches!(action, WorkerAction::ApplyPatchForceAddon);
                    let inst_root = instance::resolve_instance_root(&app_root, cur);
                    let bdir = instance::resolve_app_path(&inst_root, &cur.backup_dir);
                    let pkgs = package_store::load_all_packages(&app_root);
                    let sel = package_store::resolve_selected_pack(&app_root, cur, &pkgs);
                    let res = cur
                        .auto_detect_game_dir()
                        .ok_or_else(|| "Game folder not found — configure path in Settings".to_string())
                        .and_then(|gd| {
                            apply_selected_pack_patch(
                                &app_root, cur, &settings, &gd, &bdir, sel.as_ref(), force_addon_convert, &mut |p, msg| send_prog(p, msg),
                            )
                            .map(|(n, kind)| format!("Applied {kind} patch ({n} file(s))"))
                        });
                    if cur.is_addon_driver() {
                        updated_addons = Some(crate::services::addon_service::load_installed_addons(&app_root));
                    }
                    res
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::SwitchLanguagePack { ref pack_id, ref lang_code, force_addon_convert } => match inst.as_ref() {
                Some(cur) => {
                    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
                    let is_addon = cur.is_addon_driver();
                    let cur_id = cur.id.clone();
                    let res = run_safe_switch_pack(&app_root, cur, &settings, pack_id, lang_code, force_addon_convert, &mut |p, msg| send_prog(p, msg)).map(|(next, msg)| {
                        inst = Some(next);
                        msg
                    });
                    updated_instances = reload_list(Some(&cur_id));
                    if is_addon {
                        updated_addons = Some(crate::services::addon_service::load_installed_addons(&app_root));
                    }
                    res
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::RestoreOriginal => match inst.as_ref() {
                Some(cur) => {
                    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
                    let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&app_root, cur), &cur.backup_dir);
                    send_prog(0.25, "Verifying backup files...");
                    cur.auto_detect_game_dir().ok_or_else(|| "Game folder not found".to_string()).and_then(|gd| {
                        let game_exe_path = cur.resolve_game_exe(Some(&gd));
                        backup_service::assert_instance_processes_closed(
                            &cur.tracked_game_exe_name(), game_exe_path.as_deref(),
                            &cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref(),
                        )?;
                        send_prog(0.65, "Restoring original game files...");
                        restore_original_files(&app_root, cur, &gd, &bdir)?;
                        send_prog(0.96, "Original files restored");
                        Ok("Restored original files".into())
                    })
                }
                None => Err("No active Instance selected".into()),
            },
            WorkerAction::RefreshAddonSources => {
                send_prog(0.40, "Checking add-on sources...");
                let (found, errs) = crate::services::addon_service::fetch_addon_sources(&app_root, &settings.effective_addon_sources(&app_root));
                let installed_now = crate::services::addon_service::load_installed_addons(&app_root);
                let upd_count = installed_now.iter().filter(|inst_a| {
                    found.iter().any(|avail| avail.id.eq_ignore_ascii_case(&inst_a.id) && crate::services::addon_service::has_addon_update(inst_a, avail))
                }).count();
                updated_addons = Some(installed_now);
                available_addons = Some(found);
                if upd_count > 0 {
                    Ok(format!("UPD_FOUND_N::{upd_count}"))
                } else if !errs.is_empty() {
                    Err(errs.join(" | "))
                } else {
                    Ok("UPD_UPTODATE".into())
                }
            }
            WorkerAction::AddAddonLocalSource => match settings_service::pick_json_dialog("Select Local Add-on Catalog (addons_catalog.json)") {
                Ok(Some(p)) => {
                    let url = format!("file://{}", p.display().to_string().replace('\\', "/"));
                    let mut fresh = settings_service::load_settings(&app_root);
                    let mut srcs = fresh.effective_addon_sources(&app_root);
                    if !srcs.iter().any(|x| x.eq_ignore_ascii_case(&url)) { srcs.push(url); }
                    fresh.addon_sources = srcs.clone();
                    let _ = settings_service::save_settings(&app_root, &fresh);
                    let (found, _) = crate::services::addon_service::fetch_addon_sources(&app_root, &fresh.effective_addon_sources(&app_root));
                    available_addons = Some(found.clone());
                    updated_settings = Some(SettingsPatch::AddonSources(srcs));
                    Ok(format!("Added local add-on source ({} add-on(s))", found.len()))
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::ImportLocalAddonZip => match settings_service::pick_addon_zip_dialog("Select Imugi Add-on (.imugi-addon.zip)") {
                Ok(Some(p)) => {
                    let res = crate::services::addon_service::import_local_addon_zip(&app_root, &p, &mut |pct, m| send_prog(pct, m));
                    updated_addons = Some(crate::services::addon_service::load_installed_addons(&app_root));
                    res.map(|saved| format!("Imported add-on '{}' v{}", saved.name, saved.version))
                }
                Ok(None) => Ok("Canceled".into()), Err(e) => Err(e),
            },
            WorkerAction::InstallAddon(ref entry) => {
                let res = crate::services::addon_service::install_or_update_addon(&app_root, entry, &mut |p, m| send_prog(p, m));
                updated_addons = Some(crate::services::addon_service::load_installed_addons(&app_root));
                res.map(|saved| format!("Installed add-on '{}' v{}", saved.name, saved.version))
            }
            WorkerAction::UpdateAllAddons(ref entries) => {
                let total = entries.len().max(1);
                let mut ok_n = 0usize;
                let mut errs = Vec::new();
                for (i, entry) in entries.iter().enumerate() {
                    let base = i as f32 / total as f32;
                    let span = 1.0 / total as f32;
                    match crate::services::addon_service::install_or_update_addon(&app_root, entry, &mut |p, m| {
                        send_prog(base + p.clamp(0.0, 1.0) * span, m);
                    }) {
                        Ok(_) => ok_n += 1,
                        Err(e) => errs.push(format!("{}: {e}", entry.name)),
                    }
                }
                updated_addons = Some(crate::services::addon_service::load_installed_addons(&app_root));
                if errs.is_empty() {
                    Ok(format!("Updated {ok_n} add-on(s)"))
                } else {
                    Err(errs.join(" | "))
                }
            }
            WorkerAction::RunAddonAction { ref addon_id, ref action_id } => match inst.as_ref() {
                Some(cur) => {
                    let res = (|| -> Result<String, String> {
                        let installed = addon_service::load_installed_addons(&app_root);
                        let addon = installed.into_iter().find(|a| a.id.eq_ignore_ascii_case(addon_id))
                            .ok_or_else(|| format!("Add-on '{addon_id}' is not installed"))?;
                        if action_id.eq_ignore_ascii_case("audit") {
                            let qa = run_addon_audit_parsed(&app_root, &addon, cur, &mut |p, m| send_prog(p, m))?;
                            let pass = qa.pass;
                            let summary = qa.summary.clone();
                            qa_audit_report = Some(qa);
                            return if pass { Ok(summary) } else { Err(summary) };
                        }
                        let act = addon.effective_actions().into_iter().find(|a| &a.id == action_id)
                            .ok_or_else(|| format!("Action '{action_id}' not found on add-on '{}'", addon.name))?;
                        addon_service::run_addon_action(&app_root, &addon, &act, cur, &mut |p, m| send_prog(p, m))
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RunGameUpdateFlow { ref addon_id } => match inst.as_ref() {
                Some(cur) => {
                    let res = (|| -> Result<String, String> {
                        let installed = addon_service::load_installed_addons(&app_root);
                        let addon = installed.into_iter().find(|a| a.id.eq_ignore_ascii_case(addon_id))
                            .ok_or_else(|| format!("Add-on '{addon_id}' is not installed"))?;
                        let acts = addon.effective_actions();
                        let ext_act = acts.iter().find(|a| a.id == "extract").cloned()
                            .ok_or_else(|| format!("Add-on '{}' does not define an 'extract' action", addon.name))?;
                        let mig_act = acts.iter().find(|a| a.id == "migrate").cloned()
                            .ok_or_else(|| format!("Add-on '{}' does not define a 'migrate' action", addon.name))?;
                        send_prog(0.05, "Step 1/2: Extracting source text...");
                        let s1 = addon_service::run_addon_action(&app_root, &addon, &ext_act, cur, &mut |p, m| {
                            send_prog(0.05 + p * 0.50, m);
                        })?;
                        send_prog(0.58, "Step 2/2: Migrating translations & exporting delta...");
                        let s2 = addon_service::run_addon_action(&app_root, &addon, &mig_act, cur, &mut |p, m| {
                            send_prog(0.58 + p * 0.40, m);
                        })?;
                        Ok(format!("{s1} | {s2}"))
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RunMergeAndAudit { ref addon_id } => match inst.as_ref() {
                Some(cur) => {
                    let res = (|| -> Result<String, String> {
                        let installed = addon_service::load_installed_addons(&app_root);
                        let addon = installed.into_iter().find(|a| a.id.eq_ignore_ascii_case(addon_id))
                            .ok_or_else(|| format!("Add-on '{addon_id}' is not installed"))?;
                        let ws_dir = addon_service::ensure_workspace_dir(&app_root, cur)?;
                        let delta_p = ws_dir.join("delta").join("delta_queue.jsonl");
                        let has_delta = count_jsonl_lines(&delta_p).unwrap_or(0) > 0;
                        let mut merge_note = String::new();
                        if has_delta {
                            if let Some(merge_act) = addon.effective_actions().into_iter().find(|a| a.id == "merge") {
                                send_prog(0.06, "Step 1/2: Merging delta_queue.jsonl...");
                                merge_note = addon_service::run_addon_action(&app_root, &addon, &merge_act, cur, &mut |p, m| {
                                    send_prog(0.06 + p * 0.46, m);
                                })?;
                            }
                        }
                        send_prog(0.56, "Step 2/2: Auditing translation_master.json...");
                        let qa = run_addon_audit_parsed(&app_root, &addon, cur, &mut |p, m| {
                            send_prog(0.56 + p * 0.42, m);
                        })?;
                        let pass = qa.pass;
                        let summary = if merge_note.is_empty() {
                            qa.summary.clone()
                        } else {
                            format!("{merge_note} | {}", qa.summary)
                        };
                        qa_audit_report = Some(qa);
                        if pass { Ok(summary) } else { Err(summary) }
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RunQaAudit { ref addon_id } => match inst.as_ref() {
                Some(cur) => {
                    let res = (|| -> Result<String, String> {
                        let installed = addon_service::load_installed_addons(&app_root);
                        let addon = installed.into_iter().find(|a| a.id.eq_ignore_ascii_case(addon_id))
                            .ok_or_else(|| format!("Add-on '{addon_id}' is not installed"))?;
                        let qa = run_addon_audit_parsed(&app_root, &addon, cur, &mut |p, m| send_prog(p, m))?;
                        let pass = qa.pass;
                        let summary = qa.summary.clone();
                        qa_audit_report = Some(qa);
                        if pass { Ok(summary) } else { Err(summary) }
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::SaveQaFixesAndReaudit { ref addon_id, ref edits, reaudit } => match inst.as_ref() {
                Some(cur) => {
                    let res = (|| -> Result<String, String> {
                        send_prog(0.20, "Saving QA fixes to translation_master.json...");
                        let (_, master_p) = resolve_workspace_master_path(&app_root, cur);
                        let n = apply_inline_qa_fixes(&master_p, edits)?;
                        if reaudit {
                            send_prog(0.50, "Re-auditing translation_master.json...");
                            let installed = addon_service::load_installed_addons(&app_root);
                            let addon = installed.into_iter().find(|a| a.id.eq_ignore_ascii_case(addon_id))
                                .ok_or_else(|| format!("Add-on '{addon_id}' is not installed"))?;
                            let qa = run_addon_audit_parsed(&app_root, &addon, cur, &mut |p, m| {
                                send_prog(0.50 + p * 0.48, m);
                            })?;
                            let pass = qa.pass;
                            let summary = format!("Saved {n} fix(es) | {}", qa.summary);
                            qa_audit_report = Some(qa);
                            if pass { Ok(summary) } else { Err(summary) }
                        } else {
                            saved_qa_edits = edits.clone();
                            Ok(format!("Saved {n} QA fix(es)"))
                        }
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RunWorkspaceDryRun { ref addon_id } => match inst.as_ref() {
                Some(cur) => (|| -> Result<String, String> {
                    let gd = cur.saved_game_dir().filter(|p| p.is_dir()).or_else(|| cur.auto_detect_game_dir())
                        .ok_or_else(|| format!("Game folder not configured for '{}'", cur.display_name))?;
                    let (ws_dir, master_p) = resolve_workspace_master_path(&app_root, cur);
                    if !master_p.is_file() {
                        return Err(format!("Master translation file not found: {}", master_p.display()));
                    }
                    let pack_dir = resolve_workspace_pack_dir(&app_root, cur, &ws_dir, &master_p);
                    let mut eff = cur.clone();
                    if eff.patcher_addon.as_deref().map(str::trim).unwrap_or("").is_empty() {
                        eff.patcher_addon = Some(addon_id.clone());
                    }
                    let (lcode, _, _) = eff.effective_language_spec(None);
                    let addon_sources = settings.effective_addon_sources(&app_root);
                    addon_service::dry_run_addon_staged_patch(
                        &app_root, &addon_sources, &eff, &gd, &pack_dir, Some(&master_p), &lcode,
                        &mut |p, m| send_prog(p, m),
                    )
                })(),
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RunWorkspaceTestPatch { ref addon_id } => match inst.as_ref() {
                Some(cur) => {
                    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
                    let res = (|| -> Result<String, String> {
                        let gd = cur.saved_game_dir().filter(|p| p.is_dir()).or_else(|| cur.auto_detect_game_dir())
                            .ok_or_else(|| format!("Game folder not configured for '{}'", cur.display_name))?;
                        let game_exe_path = cur.resolve_game_exe(Some(&gd));
                        backup_service::assert_instance_processes_closed(
                            &cur.tracked_game_exe_name(), game_exe_path.as_deref(),
                            &cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref(),
                        )?;
                        let (ws_dir, master_p) = resolve_workspace_master_path(&app_root, cur);
                        if !master_p.is_file() {
                            return Err(format!("Master translation file not found: {}", master_p.display()));
                        }
                        let inst_root = instance::resolve_instance_root(&app_root, cur);
                        let bdir = instance::resolve_app_path(&inst_root, &cur.backup_dir);
                        if let Ok(mf) = backup_service::load_manifest(&bdir) {
                            if mf.commit_started || mf.files.iter().any(|f| f.patched_sha256.is_some()) {
                                send_prog(0.10, "Restoring previous test-patch backup first...");
                                restore_original_files(&app_root, cur, &gd, &bdir)?;
                            }
                        }
                        let pack_dir = resolve_workspace_pack_dir(&app_root, cur, &ws_dir, &master_p);
                        let mut eff = cur.clone();
                        if eff.patcher_addon.as_deref().map(str::trim).unwrap_or("").is_empty() {
                            eff.patcher_addon = Some(addon_id.clone());
                        }
                        let (lcode, _, _) = eff.effective_language_spec(None);
                        let addon_sources = settings.effective_addon_sources(&app_root);
                        let n = addon_service::apply_addon_staged_patch(
                            &app_root, &addon_sources, &eff, &gd, &pack_dir, Some(&master_p), &bdir, &lcode,
                            &mut |p, m| send_prog(0.15 + p * 0.85, m),
                        )?;
                        Ok(format!("Test-patched {n} file(s) from workspace"))
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RestoreWorkspaceTestPatch => match inst.as_ref() {
                Some(cur) => {
                    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
                    let res = (|| -> Result<String, String> {
                        let gd = cur.saved_game_dir().filter(|p| p.is_dir()).or_else(|| cur.auto_detect_game_dir())
                            .ok_or_else(|| "Game folder not found".to_string())?;
                        let game_exe_path = cur.resolve_game_exe(Some(&gd));
                        backup_service::assert_instance_processes_closed(
                            &cur.tracked_game_exe_name(), game_exe_path.as_deref(),
                            &cur.tracked_launcher_exe_name(), cur.saved_launcher_exe().as_deref(),
                        )?;
                        let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&app_root, cur), &cur.backup_dir);
                        send_prog(0.30, "Verifying backup & restoring original files...");
                        restore_original_files(&app_root, cur, &gd, &bdir)?;
                        send_prog(1.0, "Original files restored");
                        Ok("Restored original game files".into())
                    })();
                    workspace_stats = Some(scan_workspace_pipeline_stats(&app_root, cur));
                    res
                }
                None => Err("No target Instance selected".into()),
            },
            WorkerAction::RestoreAndLaunch => match inst.as_ref() {
                Some(cur) => {
                    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
                    let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&app_root, cur), &cur.backup_dir);
                    let state = launcher_service::inspect_game_state(cur, cur.saved_game_dir().as_deref(), cur.saved_launcher_exe().as_deref(), &bdir);
                    let step = backup_service::assert_instance_processes_closed(
                        &cur.tracked_game_exe_name(), state.game_exe.as_deref(),
                        &cur.tracked_launcher_exe_name(), state.launcher_exe.as_deref(),
                    ).and_then(|_| if state.is_patched {
                        send_prog(0.35, "Restoring original files before update...");
                        state.game_dir.as_ref().ok_or_else(|| "Game folder not found".to_string())
                            .and_then(|gd| restore_original_files(&app_root, cur, gd, &bdir))
                    } else { Ok(()) });
                    step.and_then(|_| {
                        send_prog(0.80, "Opening Official Launcher for update...");
                        let launch_res = if let Some(ref lexe) = state.launcher_exe {
                            launcher_service::spawn_official_launcher(lexe)
                        } else {
                            launcher_service::run_safe_launch_launcher(cur, cur.saved_game_dir().as_deref(), cur.saved_launcher_exe().as_deref(), &bdir).map(|_| ())
                        };
                        launch_res.map(|_| {
                            start_session_watch = true;
                            if state.is_patched {
                                "Restored original files & opened Official Launcher".into()
                            } else {
                                "Opened Official Launcher for update".into()
                            }
                        })
                    })
                }
                None => Err("No active Instance selected".into()),
            },
        };

        let needs_inspect = matches!(
            action,
            WorkerAction::Rescan
                | WorkerAction::CheckInstanceVersion
                | WorkerAction::AutoScanPaths
                | WorkerAction::LaunchOfficial
                | WorkerAction::ApplyPatch
                | WorkerAction::ApplyPatchForceAddon
                | WorkerAction::SwitchLanguagePack { .. }
                | WorkerAction::RestoreOriginal
                | WorkerAction::RestoreAndLaunch
                | WorkerAction::RunWorkspaceTestPatch { .. }
                | WorkerAction::RestoreWorkspaceTestPatch
                | WorkerAction::InstallCatalogRecipe(_)
                | WorkerAction::UpdateCatalogInstance(_, _)
                | WorkerAction::ImportPack
                | WorkerAction::RefreshInstanceSources
                | WorkerAction::AddInstanceLocalSource
                | WorkerAction::InstallRegistryChannel(_)
                | WorkerAction::UpdateInstalledPackages(_)
                | WorkerAction::VerifyBackup
                | WorkerAction::CleanBackup
                | WorkerAction::ResetCustomizations
                | WorkerAction::BrowseGameDir
                | WorkerAction::BrowseGameExe
                | WorkerAction::BrowseLauncherExe
                | WorkerAction::PickCoverImage
                | WorkerAction::PickInstanceIcon
        );
        let (report, master_stats, font_sizes, pack_sha_status, backup_manifest) = if let Some(cur) = inst.as_ref().filter(|_| needs_inspect) {
            let inst_root = instance::resolve_instance_root(&app_root, cur);
            let bdir = instance::resolve_app_path(&inst_root, &cur.backup_dir);
            let pkgs = package_store::load_all_packages(&app_root);
            let mpath = package_store::resolve_selected_pack(&app_root, cur, &pkgs).and_then(|p| p.master_abs)
                .unwrap_or_else(|| instance::resolve_app_path(&inst_root, &cur.effective_language_spec(None).1));
            let mut persisted: GameInstance = (*cur).clone();
            let probed = match precomputed_local_probe.take() {
                Some(p) => p,
                None => probe_instance_live(&app_root, &persisted),
            };
            let mut path_persisted = if precomputed_probe_persisted {
                false
            } else {
                probed.as_ref().is_some_and(|p| apply_probe_to_instance(&mut persisted, p))
            };
            let remote_opt = match precomputed_remote_probe.take() {
                Some(r) => r,
                None if persisted.has_remote_version_check()
                    && (matches!(action, WorkerAction::Rescan | WorkerAction::ImportPack)
                        || (version_probe::is_passive_client_log_probe(&persisted)
                            && matches!(
                                action,
                                WorkerAction::AutoScanPaths
                                    | WorkerAction::BrowseGameDir
                                    | WorkerAction::InstallCatalogRecipe(_)
                                    | WorkerAction::UpdateCatalogInstance(_, _)
                            ))) =>
                {
                    let gd = persisted.saved_game_dir().filter(|p| persisted.resolve_data_dir(p).is_ok())
                        .or_else(|| persisted.auto_detect_game_dir());
                    if is_instance_process_running(&persisted, gd.as_deref()) {
                        None
                    } else {
                        let force_manual = matches!(action, WorkerAction::Rescan);
                        let out = version_probe::probe_remote_game_version_cached(&mut persisted, gd.as_deref(), probed.as_ref(), force_manual);
                        if let Some(ref dlog) = out.diag_log {
                            send_diag("INFO", dlog.clone());
                        }
                        path_persisted |= out.cache_changed;
                        out.result
                    }
                }
                None => None,
            };
            if !persisted.has_remote_version_check() {
                path_persisted |= clear_detected_remote_state(&mut persisted);
            }
            let rep = launcher_service::inspect_game_state_with_probes(
                &persisted,
                persisted.saved_game_dir().as_deref(),
                persisted.saved_launcher_exe().as_deref(),
                &bdir,
                probed.as_ref(),
                remote_opt.as_ref(),
                &mut |p, msg| {
                    if matches!(action, WorkerAction::Rescan | WorkerAction::CheckInstanceVersion) { send_prog(p, msg); }
                },
            );
            // Persist newly auto-detected paths and changed detected_* versions into instance.json (respecting explicit Clear = Some("")).
            if persisted.saved_game_dir().is_none() {
                if let Some(ref gd) = rep.game_dir { persisted.game_dir = Some(gd.display().to_string()); path_persisted = true; }
            }
            if persisted.game_exe.is_none() {
                if let Some(ref ge) = rep.game_exe { persisted.game_exe = Some(ge.display().to_string()); path_persisted = true; }
            }
            if persisted.launcher_exe.is_none() {
                if let Some(ref le) = rep.launcher_exe { persisted.launcher_exe = Some(le.display().to_string()); path_persisted = true; }
            }
            if path_persisted && instance::save_instance(&app_root, &persisted).is_ok() {
                updated_instances = reload_list(Some(&persisted.id));
            }
            if matches!(action, WorkerAction::Rescan | WorkerAction::AutoScanPaths) && rep.game_dir.is_none() {
                not_found = true;
            }
            (Some(rep), game_assets::read_master_stats_for_lang(&mpath, Some(&cur.source_lang)).ok(), collect_font_sizes(&inst_root, cur), instance_service::verify_pack_manifest(&inst_root).ok(), backup_service::load_manifest(&bdir).ok())
        } else { (None, None, Vec::new(), None, None) };

        let final_summary = if not_found && matches!(action, WorkerAction::Rescan) && summary.is_ok() {
            Ok("Game folder not found — use Browse to select manually".into())
        } else {
            summary
        };

        if matches!(
            action,
            WorkerAction::ApplyPatch
                | WorkerAction::ApplyPatchForceAddon
                | WorkerAction::RestoreOriginal
                | WorkerAction::RestoreAndLaunch
                | WorkerAction::RunWorkspaceTestPatch { .. }
                | WorkerAction::RestoreWorkspaceTestPatch
                | WorkerAction::LaunchOfficial
                | WorkerAction::Rescan
                | WorkerAction::AutoScanPaths
        ) {
            settings_service::trim_working_set_memory();
        }
        let target_instance_id = inst.as_ref().map(|g| g.id.clone());
        let _ = tx.send(WorkerMsg::Done {
            target_instance_id,
            report, master_stats, font_sizes, pack_sha_status, backup_manifest, updated_settings,
            updated_instances, updated_packages, updated_catalog, updated_addons, available_addons,
            app_update, staged_app_update, discovered, pending_import, pending_form_pick,
            pending_storage_dir, new_app_root, tool_picked_target,
            workspace_stats, qa_audit_report, saved_qa_edits, draft_probe_result,
            open_imported, open_update_modal, start_session_watch, not_found,
            summary: final_summary, exit_app,
        });
        wake();
        }));
        if let Err(payload) = res {
            let msg = payload.downcast_ref::<&str>().copied()
                .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                .unwrap_or("unexpected panic");
            let _ = tx_panic.send(WorkerMsg::Done {
                target_instance_id: fallback_inst_id,
                report: None, master_stats: None, font_sizes: Vec::new(), pack_sha_status: None, backup_manifest: None,
                updated_settings: None, updated_instances: None, updated_packages: None, updated_catalog: None,
                updated_addons: None, available_addons: None, app_update: None, staged_app_update: None,
                discovered: None, pending_import: None, pending_form_pick: None, pending_storage_dir: None,
                new_app_root: None, tool_picked_target: None,
                workspace_stats: None, qa_audit_report: None, saved_qa_edits: Vec::new(), draft_probe_result: None,
                open_imported: false, open_update_modal: false, start_session_watch: false, not_found: false,
                summary: Err(format!("Internal worker error: {msg}")),
                exit_app: false,
            });
            if let Some(ref w) = waker_panic { w(); }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_target_honors_legacy_data_dir_backup_on_migrated_addon_instance() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_worker_restore_legacy_{ns}"));
        let gd = root.join("GameRoot");
        let dd = gd.join("Game_Data");
        let bdir = root.join("backup");
        fs::create_dir_all(dd.join("pkg")).unwrap();
        fs::create_dir_all(&bdir).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("demo-toolkit".into());
        inst.data_dir_name = "Game_Data".into();

        let mf = backup_service::BackupManifest {
            data_dir: dd.display().to_string(),
            raw_base_version: "3330236".into(),
            raw_streaming_version: "3330236".into(),
            commit_started: true,
            active_lang: Some("th".into()),
            files: vec![backup_service::BackupFileRecord {
                relative_path: "pkg/test.bin".into(),
                original_size: 4,
                original_sha256: "a".repeat(64),
                original_crc32: None,
                patched_sha256: Some("b".repeat(64)),
            }],
        };
        backup_service::save_manifest(&bdir, &mf).unwrap();

        let target = resolve_restore_target_dir(&inst, &gd, &bdir).unwrap();
        assert_eq!(target, dd, "nested data_dir backup must restore into data_dir, never game root");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_target_rejects_out_of_game_dir_manifest_path() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_worker_restore_oob_{ns}"));
        let gd = root.join("GameRoot");
        let outside = root.join("OutsideTarget");
        let bdir = root.join("backup");
        fs::create_dir_all(&gd).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&bdir).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "addon".into();
        let mf = backup_service::BackupManifest {
            data_dir: outside.display().to_string(),
            raw_base_version: "1".into(),
            raw_streaming_version: "1".into(),
            commit_started: true,
            active_lang: Some("th".into()),
            files: Vec::new(),
        };
        backup_service::save_manifest(&bdir, &mf).unwrap();

        let err = resolve_restore_target_dir(&inst, &gd, &bdir).unwrap_err();
        assert!(err.contains("outside game directory"), "unexpected err: {err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn addon_instance_applies_prebuilt_overlay_pack_without_invoking_toolkit() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_worker_overlay_on_addon_{ns}"));
        let gd = root.join("GameRoot");
        let bdir = root.join("backup");
        let ov_dir = root.join("packages").join("thai-mod").join("pack").join("override");
        fs::create_dir_all(gd.join("Game_Data/pkg")).unwrap();
        fs::write(gd.join("Game_Data/pkg/test.bytes"), b"ORIG").unwrap();
        fs::create_dir_all(ov_dir.join("Game_Data/pkg")).unwrap();
        fs::write(ov_dir.join("Game_Data/pkg/test.bytes"), b"MODD").unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("nonexistent-addon-should-not-run".into());
        inst.executable_name = "NoSuchGameProcess.exe".into();
        inst.data_dir_name = "Game_Data".into();

        let sel = package_store::GamePackOption {
            pack_id: "thai-mod".into(),
            label: "Thai Overlay Mod".into(),
            author: "tester".into(),
            version: "3330236".into(),
            target_game_version: "3330236".into(),
            supported_game_versions: Vec::new(),
            server: "JP".into(),
            source_kind: "Package".into(),
            lang_code: "th".into(),
            master_abs: None,
            override_abs: Some(ov_dir),
            fonts_root: root.join("packages").join("thai-mod"),
            use_thai_shaper: true,
            master_sha256: None,
            translation_source: None,
            icon_abs: None,
            ready_to_patch: true,
        };
        let settings = LauncherSettings::default();
        let (n, kind) = apply_selected_pack_patch(&root, &inst, &settings, &gd, &bdir, Some(&sel), false, &mut |_, _| {}).unwrap();
        assert_eq!((n, kind), (1, "overlay"));
        assert_eq!(fs::read(gd.join("Game_Data/pkg/test.bytes")).unwrap(), b"MODD");
        let mf = backup_service::load_manifest(&bdir).unwrap();
        assert_eq!(mf.raw_base_version, "override", "unprobed overlay must not copy pack target_game_version into backup manifest");

        restore_original_files(&root, &inst, &gd, &bdir).unwrap();
        assert_eq!(fs::read(gd.join("Game_Data/pkg/test.bytes")).unwrap(), b"ORIG");

        // When live game version is probeable, overlay backup records live probed version (not sel.target_game_version).
        inst.local_version_probe = Some(crate::instance::LocalVersionRule {
            kind: "static".into(),
            value: Some("35381908".into()),
            ..Default::default()
        });
        let (n2, kind2) = apply_selected_pack_patch(&root, &inst, &settings, &gd, &bdir, Some(&sel), false, &mut |_, _| {}).unwrap();
        assert_eq!((n2, kind2), (1, "overlay"));
        let mf2 = backup_service::load_manifest(&bdir).unwrap();
        assert_eq!(mf2.raw_base_version, "35381908", "overlay backup must record live probed version, not pack target_game_version");
        restore_original_files(&root, &inst, &gd, &bdir).unwrap();
        assert_eq!(fs::read(gd.join("Game_Data/pkg/test.bytes")).unwrap(), b"ORIG");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn addon_restore_works_without_addons_even_when_client_version_differs_in_scheme() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_restore_no_addon_{ns}"));
        let gd = root.join("GameRoot");
        let bdir = root.join("backup");
        fs::create_dir_all(gd.join("Game_Data/pkg")).unwrap();
        fs::write(gd.join("Game_Data/pkg/test.bytes"), b"ORIG").unwrap();
        // Client config reports dotted semver "1.0.2" while backup manifest records YooAsset build "3330236"
        fs::write(gd.join("config.ini"), r#"{"version":"1.0.2"}"#).unwrap();

        let mut mf = backup_service::create_backup(
            &gd.join("Game_Data"),
            &bdir,
            &["pkg/test.bytes".into()],
            "3330236",
            "3330236",
        ).unwrap();
        fs::write(gd.join("Game_Data/pkg/test.bytes"), b"MODD").unwrap();
        mf.commit_started = true;
        backup_service::save_manifest(&bdir, &mf).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("imugi-toolkit".into()); // Intentionally NOT installed in root/addons
        inst.executable_name = "NoSuchGameProcess.exe".into();
        inst.data_dir_name = "Game_Data".into();
        inst.launcher_config_file = Some("config.ini".into());

        restore_original_files(&root, &inst, &gd, &bdir).unwrap();
        assert_eq!(fs::read(gd.join("Game_Data/pkg/test.bytes")).unwrap(), b"ORIG");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn version_scheme_mismatch_does_not_false_warn() {
        assert!(!launcher_service::is_remote_newer("3330236", "1.0.2"));
        assert!(!launcher_service::is_remote_newer("1.0.2", "3330236"));
        assert!(package_store::build_matches("3330236", &[], "1.0.2"));
        assert!(package_store::build_matches("3330236", &[], "addon"));
        assert!(!package_store::build_matches("3299062", &[], "3330236"));
        assert!(package_store::build_matches("3330236", &[], "3330236"));
    }
}
