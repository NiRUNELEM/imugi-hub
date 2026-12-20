use crate::instance::{self, GameInstance, INSTANCE_MANIFEST_FILE};
use crate::services::{backup_service, security};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const PACK_MANIFEST_FILE: &str = "pack/pack_manifest.json";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PackManifest {
    #[serde(default)]
    pub schema_version: String,
    #[serde(default)]
    pub instance_id: String,
    #[serde(default)]
    pub pack_version: String,
    #[serde(default)]
    pub target_game_version: String,
    pub files: BTreeMap<String, String>, // relative path under instance dir -> sha256 hex
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RegistryDoc {
    #[serde(default)]
    pub schema_version: String,
    #[serde(default)]
    pub registry_name: String,
    #[serde(default)]
    pub instances: Vec<RegistryEntry>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub target_instance_id: String,
    #[serde(default)]
    pub game_key: String,
    #[serde(default)]
    pub game_exe: String,
    #[serde(default)]
    pub source_lang: String,
    #[serde(default)]
    pub target_lang: String,
    #[serde(default)]
    pub target_game_version: String,
    #[serde(default)]
    pub pack_version: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub channel_url: String,
    #[serde(default)]
    pub master_sha256: Option<String>,
    #[serde(skip)]
    pub source_label: String,
    #[serde(skip)]
    pub is_local_source: bool,
}

impl RegistryEntry {
    pub fn is_coming_soon(&self) -> bool {
        let st = self.status.trim();
        st.eq_ignore_ascii_case("soon") || st.eq_ignore_ascii_case("coming_soon")
    }

    /// Strict game + server matcher so a shared multi-game `imugi-lang-packs/registry.json`
    /// only displays packs belonging to the active Instance (zero cross-game leakage).
    pub fn matches_game(&self, game: &GameInstance) -> bool {
        let g_srv = game.effective_server();
        let e_srv = self.server.trim().to_ascii_uppercase();
        if !e_srv.is_empty() && e_srv != "GLOBAL" && g_srv != "GLOBAL" && e_srv != g_srv {
            return false;
        }
        if !self.target_instance_id.trim().is_empty() {
            return self.target_instance_id.trim().eq_ignore_ascii_case(&game.id);
        }
        if !self.game_key.trim().is_empty() && !game.game_key.trim().is_empty() {
            return self.game_key.trim().eq_ignore_ascii_case(&game.game_key);
        }
        if !self.game_exe.trim().is_empty()
            && !game.executable_name.trim().is_empty()
            && !crate::services::catalog_service::is_generic_exe_name(&self.game_exe)
        {
            return self.game_exe.trim().eq_ignore_ascii_case(game.executable_name.trim());
        }
        // Fallback for legacy/external single-channel entries lacking explicit game fields
        let norm = |s: &str| -> Vec<String> {
            s.to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|t| t.len() >= 2 && !matches!(*t, "jp" | "en" | "th" | "cn" | "kr" | "tw" | "patch" | "mod" | "pack" | "exe"))
                .map(String::from)
                .collect()
        };
        let g_toks = norm(&format!("{} {} {}", game.game_key, game.id, game.display_name));
        let e_toks = norm(&format!("{} {}", self.id, self.name));
        if g_toks.is_empty() || e_toks.is_empty() { return true; }
        let overlap = g_toks.iter().filter(|t| e_toks.contains(t)).count();
        overlap >= g_toks.len().min(2)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ChannelDoc {
    pub id: String,
    pub pack_version: String,
    #[serde(default)]
    pub target_game_version: String,
    pub bundle_url: String,
    pub bundle_sha256: String,
    #[serde(default)]
    pub master_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_hub_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_features: Vec<String>,
}

/// STRIDE Allowlist: Community/remote instance packages may NEVER contain executable scripts or binaries.
pub fn is_allowed_pack_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "json" | "jsonl" | "gz" | "ttf" | "otf" | "png" | "webp" | "jpg" | "jpeg" | "bmp" | "txt" | "md"
            | "r" | "bytes" | "hash" | "pak" | "ucas" | "utoc" | "assets" | "bundle" | "resource" | "ress"
            | "csv" | "tsv" | "xml" | "yaml" | "yml" | "ini" | "cfg" | "ftl" | "po" | "mo"
    )
}

fn collect_files_rec(_root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if backup_service::is_symlink_or_reparse(dir) {
        return Err(format!("Blocked symlink/junction directory: {}", dir.display()));
    }
    if !dir.is_dir() {
        return Ok(());
    }
    for ent in fs::read_dir(dir).map_err(|e| format!("Failed to read {}: {e}", dir.display()))?.flatten() {
        let p = ent.path();
        if backup_service::is_symlink_or_reparse(&p) {
            return Err(format!("Blocked symlink/junction entry: {}", p.display()));
        }
        if p.is_dir() {
            collect_files_rec(_root, &p, out)?;
        } else if p.is_file() {
            out.push(p);
        }
    }
    Ok(())
}

pub fn validate_extracted_tree(root: &Path) -> Result<usize, String> {
    let mut files = Vec::new();
    collect_files_rec(root, root, &mut files)?;
    for f in &files {
        let rel_str = f.strip_prefix(root).map_err(|e| format!("Invalid staged path {}: {e}", f.display()))?.to_string_lossy().replace('\\', "/");
        backup_service::safe_child_path(root, &rel_str)?;
        if !is_allowed_pack_ext(f) { return Err(format!("Blocked disallowed file type in package: {rel_str}")); }
    }
    Ok(files.len())
}

/// Builds and writes `pack/pack_manifest.json` with SHA-256 checksums for every file inside `pack/`.
pub fn build_pack_manifest(inst_dir: &Path, inst: &GameInstance, target_game_ver: &str) -> Result<PackManifest, String> {
    let mut files_list = Vec::new();
    collect_files_rec(inst_dir, &inst_dir.join("pack"), &mut files_list)?;
    let mut hashes = BTreeMap::new();
    for f in files_list {
        let rel_s = f.strip_prefix(inst_dir).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
        if rel_s == PACK_MANIFEST_FILE { continue; }
        if !is_allowed_pack_ext(&f) { return Err(format!("Disallowed file in pack/: {rel_s}")); }
        hashes.insert(rel_s, backup_service::file_sha256_hex(&f)?);
    }
    let mf = PackManifest {
        schema_version: "imugi-pack-v1".into(), instance_id: inst.id.clone(),
        pack_version: if inst.pack_version.is_empty() { "1.0.0".into() } else { inst.pack_version.clone() },
        target_game_version: target_game_ver.to_string(), files: hashes,
    };
    backup_service::atomic_write_bytes(&inst_dir.join(PACK_MANIFEST_FILE), serde_json::to_string_pretty(&mf).map_err(|e| e.to_string())?.as_bytes())?;
    Ok(mf)
}

/// Verifies every file listed in `pack/pack_manifest.json` against its recorded SHA-256 hash.
pub fn verify_pack_manifest(inst_dir: &Path) -> Result<(usize, usize), String> {
    let mf_path = inst_dir.join(PACK_MANIFEST_FILE);
    if !mf_path.is_file() {
        return Ok((0, 0));
    }
    let raw = fs::read_to_string(&mf_path).map_err(|e| e.to_string())?;
    let mf: PackManifest = serde_json::from_str(crate::services::version_probe::strip_utf8_bom(&raw))
        .map_err(|e| format!("Corrupt pack_manifest.json: {e}"))?;
    let mut ok = 0usize;
    let total = mf.files.len();
    for (rel, expected) in &mf.files {
        let full = backup_service::safe_child_path(inst_dir, rel)?;
        if !full.is_file() {
            return Err(format!("Missing pack file: {rel}"));
        }
        let actual = backup_service::file_sha256_hex(&full)?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!("SHA-256 mismatch on {rel}"));
        }
        ok += 1;
    }
    Ok((ok, total))
}

pub fn copy_dir_filtered(src_root: &Path, src: &Path, dst: &Path) -> Result<(), String> {
    if backup_service::is_symlink_or_reparse(src) {
        return Err(format!("Blocked symlink/junction source: {}", src.display()));
    }
    if backup_service::is_symlink_or_reparse(dst) {
        return Err(format!("Blocked symlink/junction destination: {}", dst.display()));
    }
    if !src.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for ent in fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let sp = ent.path();
        let dp = dst.join(ent.file_name());
        if backup_service::is_symlink_or_reparse(&sp) {
            return Err(format!("Blocked symlink/junction source: {}", sp.display()));
        }
        if backup_service::is_symlink_or_reparse(&dp) {
            return Err(format!("Blocked symlink/junction destination: {}", dp.display()));
        }
        if sp.is_dir() {
            copy_dir_filtered(src_root, &sp, &dp)?;
        } else if sp.is_file() {
            if !is_allowed_pack_ext(&sp) {
                let rel = sp.strip_prefix(src_root).unwrap_or(&sp);
                return Err(format!("Blocked disallowed file: {}", rel.display()));
            }
            fs::copy(&sp, &dp).map_err(|e| format!("Copy failed {}: {e}", sp.display()))?;
        }
    }
    Ok(())
}

fn run_ps_zip(src_dir: &Path, dst_zip: &Path) -> Result<(), String> {
    security::safe_zip_dir(src_dir, dst_zip)
}

pub fn run_ps_unzip(src_zip: &Path, dst_dir: &Path) -> Result<(), String> {
    security::safe_unzip_allowlisted(src_zip, dst_dir)
}

/// Exports a clean, portable `.imugi.zip` (strips local machine `game_dir`/`launcher_exe`, includes SHA-256 `pack_manifest.json`).
pub fn export_instance_zip(app_root: &Path, inst: &GameInstance, dst_zip: &Path) -> Result<(PathBuf, String), String> {
    let inst_dir = instance::instance_dir(app_root, &inst.id);
    if !inst_dir.join(INSTANCE_MANIFEST_FILE).is_file() {
        return Err(format!("Instance '{}' directory not found", inst.id));
    }
    let stage = inst_dir.join(".staging_export");
    if stage.exists() { let _ = fs::remove_dir_all(&stage); }
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;

    let mut portable = inst.sanitized_for_export();
    portable.languages = inst.languages.clone();
    let pretty = serde_json::to_string_pretty(&portable).map_err(|e| e.to_string())?;
    backup_service::atomic_write_bytes(&stage.join(INSTANCE_MANIFEST_FILE), pretty.as_bytes())?;

    if inst_dir.join("pack").is_dir() {
        copy_dir_filtered(&inst_dir, &inst_dir.join("pack"), &stage.join("pack"))?;
        let target_ver = inst.detected_game_version.as_deref().unwrap_or("");
        build_pack_manifest(&stage, &portable, target_ver)?;
    }
    if inst_dir.join("cover.png").is_file() {
        let _ = fs::copy(inst_dir.join("cover.png"), stage.join("cover.png"));
    }

    let res = run_ps_zip(&stage, dst_zip);
    let _ = fs::remove_dir_all(&stage);
    res?;
    let sha = backup_service::file_sha256_hex(dst_zip)?;
    Ok((dst_zip.to_path_buf(), sha))
}

/// Merges an incoming instance manifest while STRIPPING any foreign `game_dir`/`launcher_exe` (anti-trojan path injection).
pub fn merge_preserving_local(existing: Option<&GameInstance>, mut incoming: GameInstance) -> Result<GameInstance, String> {
    incoming.validate()?;
    incoming.game_dir = existing.and_then(|p| p.game_dir.clone());
    incoming.game_exe = existing.and_then(|p| p.game_exe.clone());
    incoming.launcher_exe = existing.and_then(|p| p.launcher_exe.clone());
    if let Some(ex) = existing {
        incoming.launch_mode = ex.launch_mode.clone();
        if ex.active_lang.is_some() { incoming.active_lang = ex.active_lang.clone(); }
        if ex.active_pack_id.is_some() { incoming.active_pack_id = ex.active_pack_id.clone(); }
        if !ex.backup_dir.trim().is_empty() { incoming.backup_dir = ex.backup_dir.clone(); }
        if ex.max_backup_versions.is_some() { incoming.max_backup_versions = ex.max_backup_versions; }
        incoming.custom_version_probe = ex.custom_version_probe;
        if ex.custom_version_probe {
            incoming.local_version_probe = ex.local_version_probe.clone();
            incoming.remote_version_probe = ex.remote_version_probe.clone();
            incoming.remote_version_url = ex.remote_version_url.clone();
            incoming.remote_version_json_path = ex.remote_version_json_path.clone();
        }
        incoming.detected_game_version = ex.detected_game_version.clone();
        incoming.detected_stream_version = ex.detected_stream_version.clone();
        incoming.detected_client_version = ex.detected_client_version.clone();
        incoming.detected_game_build_time = ex.detected_game_build_time.clone();
        incoming.detected_local_source = ex.detected_local_source.clone();
        if incoming.has_remote_version_check() && incoming.remote_probe_config_eq(ex) {
            incoming.copy_remote_probe_cache_from(ex);
        } else {
            incoming.clear_remote_probe_cache();
        }
    } else {
        incoming.backup_dir = "backup".into();
        incoming.custom_version_probe = false;
        incoming.detected_local_source = None;
        incoming.clear_remote_probe_cache();
    }
    if incoming.channel_url.is_none() {
        incoming.channel_url = existing.and_then(|p| p.channel_url.clone());
    }
    Ok(incoming)
}

/// Imports either a `.json` instance manifest or a `.imugi.zip` / `.zip` portable instance package.
pub fn import_instance_file(app_root: &Path, src_path: &Path) -> Result<GameInstance, String> {
    let ext = src_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "json" {
        let incoming = instance::load_profile_file(src_path)?;
        let existing = instance::load_profile_file(&instance::instance_dir(app_root, &incoming.id).join(INSTANCE_MANIFEST_FILE)).ok();
        let merged = merge_preserving_local(existing.as_ref(), incoming)?;
        instance::save_instance(app_root, &merged)?;
        return Ok(merged);
    }
    if ext != "zip" {
        return Err("Unsupported file type (expected .imugi.zip, .zip, or .json)".into());
    }

    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
    static IMPORT_STAGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = IMPORT_STAGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_stage = app_root
        .join(instance::DEFAULT_INSTANCES_DIR)
        .join(format!(".staging_import_{}_{seq}", std::process::id()));
    let res = (|| -> Result<GameInstance, String> {
        run_ps_unzip(src_path, &tmp_stage)?;
        validate_extracted_tree(&tmp_stage)?;

        // Support native Imugi packages (`instance.json`) OR external upstream catalog archives
        let native_root = if tmp_stage.join(INSTANCE_MANIFEST_FILE).is_file() {
            Some(tmp_stage.clone())
        } else {
            fs::read_dir(&tmp_stage).ok().and_then(|rd| {
                rd.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.join(INSTANCE_MANIFEST_FILE).is_file())
            })
        };
        let Some(pkg_root) = native_root else {
            let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("external-pack");
            let id: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect::<String>().trim_matches('-').to_string();
            let id = if id.is_empty() { "external-pack".into() } else { id };
            let mut gen = GameInstance::new_generic_template();
            gen.id = id.clone(); gen.display_name = id.replace('-', " ");
            let inst_dir = instance::instance_dir(app_root, &id);
            let existing = instance::load_profile_file(&inst_dir.join(INSTANCE_MANIFEST_FILE)).ok();
            let merged = merge_preserving_local(existing.as_ref(), gen)?;
            let dst_pack = inst_dir.join("pack");
            fs::create_dir_all(&dst_pack).map_err(|e| e.to_string())?;
            let new_up = dst_pack.join(format!(".staging_upstream_{}_{seq}", std::process::id()));
            if new_up.exists() { let _ = fs::remove_dir_all(&new_up); }
            copy_dir_filtered(&tmp_stage, &tmp_stage, &new_up)?;
            if let Err(e) = crate::services::package_store::atomic_swap_dir(&new_up, &dst_pack.join("upstream")) {
                let _ = fs::remove_dir_all(&new_up);
                return Err(e);
            }
            instance::save_instance(app_root, &merged)?;
            let _ = build_pack_manifest(&inst_dir, &merged, "");
            return Ok(merged);
        };

        verify_pack_manifest(&pkg_root)?;
        let incoming = instance::load_profile_file(&pkg_root.join(INSTANCE_MANIFEST_FILE))?;
        let dst_dir = instance::instance_dir(app_root, &incoming.id);
        let existing = instance::load_profile_file(&dst_dir.join(INSTANCE_MANIFEST_FILE)).ok();
        let merged = merge_preserving_local(existing.as_ref(), incoming)?;

        fs::create_dir_all(&dst_dir).map_err(|e| e.to_string())?;
        // Atomic swap of pack/ BEFORE committing instance.json (never touches backup/ or origin/)
        let staged_pack = pkg_root.join("pack");
        if staged_pack.is_dir() {
            let new_pack = dst_dir.join(format!(".staging_pack_{}_{seq}", std::process::id()));
            if new_pack.exists() { let _ = fs::remove_dir_all(&new_pack); }
            copy_dir_filtered(&pkg_root, &staged_pack, &new_pack)?;
            if let Err(e) = crate::services::package_store::atomic_swap_dir(&new_pack, &dst_dir.join("pack")) {
                let _ = fs::remove_dir_all(&new_pack);
                return Err(format!("Failed to activate pack/: {e}"));
            }
        }
        instance::save_instance(app_root, &merged)?;
        if pkg_root.join("cover.png").is_file() {
            let _ = fs::copy(pkg_root.join("cover.png"), dst_dir.join("cover.png"));
        }
        Ok(merged)
    })();
    let _ = fs::remove_dir_all(&tmp_stage);
    res
}

fn read_local_file_url_capped(rest: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let local_path = if rest.starts_with('/') && rest.as_bytes().get(2) == Some(&b':') { &rest[1..] } else { rest };
    if local_path.trim().is_empty() || local_path.contains('\0') || security::is_unc_or_device_path(local_path) {
        return Err("Blocked unsafe local file:// path".into());
    }
    let p = Path::new(local_path);
    if p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err("Blocked path traversal in file:// URL".into());
    }
    let meta = fs::metadata(p).map_err(|e| format!("Failed to read local file {}: {e}", p.display()))?;
    if meta.len() > max_bytes {
        return Err(format!("Local file exceeds safety limit ({max_bytes} bytes): {}", p.display()));
    }
    fs::read(p).map_err(|e| format!("Failed to read local file {}: {e}", p.display()))
}

pub fn read_url_bytes_capped(url: &str, timeout_secs: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("file://") {
        return read_local_file_url_capped(rest, max_bytes);
    }
    security::curl_https_bytes(url, timeout_secs, max_bytes)
}

pub fn read_url_bytes(url: &str, timeout_secs: &str) -> Result<Vec<u8>, String> {
    read_url_bytes_capped(url, timeout_secs, security::MAX_REMOTE_BUNDLE_BYTES)
}

pub fn read_url_bytes_with_progress(
    url: &str,
    timeout_secs: &str,
    on_progress: &mut dyn FnMut(f32),
) -> Result<Vec<u8>, String> {
    let url = url.trim();
    if let Some(rest) = url.strip_prefix("file://") {
        on_progress(0.4);
        let bytes = read_local_file_url_capped(rest, security::MAX_REMOTE_BUNDLE_BYTES)?;
        on_progress(1.0);
        return Ok(bytes);
    }
    security::curl_https_bytes_with_progress(url, timeout_secs, security::MAX_REMOTE_BUNDLE_BYTES, on_progress)
}

pub fn fetch_registry(url: &str) -> Result<RegistryDoc, String> {
    let bytes = read_url_bytes_capped(url, "8", security::MAX_REMOTE_META_BYTES)?;
    let mut doc = crate::services::external_channel::parse_source_manifest(url, &bytes)?;
    doc.instances.retain(|e| security::enforce_origin_isolation(url, &e.channel_url).is_ok());
    for e in &mut doc.instances {
        if e.server.trim().is_empty() {
            e.server = crate::services::external_channel::infer_server_tag(&format!("{} {} {}", e.id, e.name, e.source_lang));
        }
    }
    Ok(doc)
}

/// Lutris-Style Instance Recipe Export: writes ONLY lightweight game/server/dependency JSON (~2 KB, ZERO local paths or pack data).
pub fn export_instance_recipe(inst: &GameInstance, dst_json: &Path) -> Result<PathBuf, String> {
    let mut recipe = inst.sanitized_for_export();
    recipe.server = inst.effective_server();
    if recipe.dependencies.is_empty() {
        recipe.dependencies.push(inst.id.clone());
    }
    let json = serde_json::to_string_pretty(&recipe).map_err(|e| e.to_string())?;
    backup_service::atomic_write_bytes(dst_json, json.as_bytes())?;
    Ok(dst_json.to_path_buf())
}

pub fn fetch_channel(url: &str) -> Result<ChannelDoc, String> {
    let bytes = read_url_bytes_capped(url, "8", security::MAX_REMOTE_META_BYTES)?;
    let ch = crate::services::external_channel::parse_channel_doc(url, &bytes)?;
    security::enforce_origin_isolation(url, &ch.bundle_url)?;
    Ok(ch)
}

fn exclusive_packages_for_instance(app_root: &Path, id: &str) -> Vec<String> {
    let all_insts = instance::load_all_instances(app_root).unwrap_or_default();
    let Some(target) = all_insts.iter().find(|g| g.id.eq_ignore_ascii_case(id)) else {
        return Vec::new();
    };
    let others: Vec<&GameInstance> = all_insts.iter().filter(|g| !g.id.eq_ignore_ascii_case(id)).collect();
    crate::services::package_store::load_all_packages(app_root)
        .into_iter()
        .filter(|pkg| pkg.matches_game(target) && !others.iter().any(|o| pkg.matches_game(o)))
        .map(|pkg| pkg.id)
        .collect()
}

/// Counts installed language packages bound exclusively to `id` (cascade-removed on instance deletion).
pub fn count_exclusive_packages(app_root: &Path, id: &str) -> usize {
    exclusive_packages_for_instance(app_root, id).len()
}

/// Safely deletes an instance AND all exclusively bound language packages (zero orphan junk)
/// ONLY when its game/launcher processes are closed and its backup is neither active nor corrupt.
pub fn delete_instance_checked(app_root: &Path, id: &str) -> Result<usize, String> {
    let inst_dir = instance::instance_dir(app_root, id);
    let inst_file = inst_dir.join(INSTANCE_MANIFEST_FILE);
    let inst_opt = if inst_file.exists() {
        Some(instance::load_profile_file(&inst_file).map_err(|e| {
            format!("Cannot remove instance: unreadable {INSTANCE_MANIFEST_FILE} ({e})")
        })?)
    } else {
        None
    };
    if let Some(ref inst) = inst_opt {
        let game_exe_path = inst.resolve_game_exe(inst.saved_game_dir().as_deref());
        backup_service::assert_instance_processes_closed(
            &inst.tracked_game_exe_name(),
            game_exe_path.as_deref(),
            &inst.tracked_launcher_exe_name(),
            inst.saved_launcher_exe().as_deref(),
        )?;
    }
    let resolved_bdir = inst_opt
        .as_ref()
        .map(|inst| instance::resolve_app_path(&inst_dir, &inst.backup_dir))
        .unwrap_or_else(|| inst_dir.join("backup"));
    let check_bdir = |bdir: &Path| -> Result<(), String> {
        if bdir.join(backup_service::MANIFEST_NAME).exists() {
            let mf = backup_service::load_manifest(bdir).map_err(|e| {
                format!("Cannot remove instance: unreadable backup manifest ({e}); inspect or restore backups first")
            })?;
            let patched = mf.commit_started || mf.files.iter().any(|f| f.patched_sha256.is_some());
            if patched {
                return Err("Cannot remove instance while game is patched; restore original files first to protect backups".into());
            }
        }
        Ok(())
    };
    check_bdir(&resolved_bdir)?;
    let default_bdir = inst_dir.join("backup");
    if default_bdir != resolved_bdir {
        check_bdir(&default_bdir)?;
    }
    let doomed_pkgs = exclusive_packages_for_instance(app_root, id);
    instance::delete_instance(app_root, id)?;
    let mut removed_pkgs = 0usize;
    for pid in doomed_pkgs {
        if crate::services::package_store::delete_package(app_root, &pid).is_ok() {
            removed_pkgs += 1;
        }
    }
    Ok(removed_pkgs)
}

/// Steam-style Reinstall / Clear Custom: removes `custom/` overrides (e.g. custom cover art) to restore pack defaults.
pub fn reset_custom_overrides(inst_root: &Path) -> Result<(), String> {
    let custom_dir = inst_root.join("custom");
    if custom_dir.is_dir() {
        fs::remove_dir_all(&custom_dir).map_err(|e| format!("Failed to reset custom overrides: {e}"))?;
    }
    Ok(())
}

/// Downloads a channel's bundle over HTTPS, verifies `bundle_sha256`, and atomically installs/updates the instance.
/// When `reset_custom` is false (Update/Sync), user `custom/` overrides survive; when true (Reinstall), `custom/` is cleared.
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn allowlist_blocks_executables_and_allows_assets() {
        assert!(is_allowed_pack_ext(Path::new("pack/translation_master.json")));
        assert!(is_allowed_pack_ext(Path::new("pack/fonts/a00.ttf")));
        assert!(is_allowed_pack_ext(Path::new("cover.png")));
        assert!(!is_allowed_pack_ext(Path::new("evil.exe")));
        assert!(!is_allowed_pack_ext(Path::new("hook.dll")));
        assert!(!is_allowed_pack_ext(Path::new("run.ps1")));
        assert!(!is_allowed_pack_ext(Path::new("script.bat")));
    }

    #[test]
    fn export_and_import_zip_roundtrips_with_sha256_and_preserves_local_paths() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("azure_imugi_zip_{ns}"));
        let mut inst = GameInstance::new_generic_template();
        inst.id = "sample-inst".into();
        inst.display_name = "Sample Game".into();
        inst.pack_version = "1.2.0".into();
        inst.game_dir = Some(r"D:\MyLocal\SampleGame".into());
        inst.launcher_exe = Some(r"D:\MyLocal\Launcher.exe".into());
        instance::save_instance(&root, &inst).unwrap();

        let inst_dir = instance::instance_dir(&root, "sample-inst");
        fs::write(inst_dir.join("pack/translation_master.json"), r#"{"format":"v1","entries":{}}"#).unwrap();
        let mf = build_pack_manifest(&inst_dir, &inst, "100").unwrap();
        assert_eq!(mf.files.len(), 1);
        assert_eq!(verify_pack_manifest(&inst_dir).unwrap(), (1, 1));

        let zip_out = root.join("sample.imugi.zip");
        let (_, zip_sha) = export_instance_zip(&root, &inst, &zip_out).unwrap();
        assert_eq!(zip_sha.len(), 64);

        // Tamper test on local pack file before re-importing
        fs::write(inst_dir.join("pack/translation_master.json"), "CORRUPT").unwrap();
        assert!(verify_pack_manifest(&inst_dir).is_err());

        // Steam-style custom artwork survives pack update, and resets on Reinstall/Clear Custom!
        fs::create_dir_all(inst_dir.join("custom")).unwrap();
        fs::write(inst_dir.join("custom/cover.png"), b"CUSTOM").unwrap();
        fs::write(inst_dir.join("pack/cover.png"), b"PACK").unwrap();

        // Re-import clean zip -> restores clean pack/ AND preserves local paths + custom/cover.png!
        let reimported = import_instance_file(&root, &zip_out).unwrap();
        assert_eq!(reimported.game_dir.as_deref(), Some(r"D:\MyLocal\SampleGame"));
        assert_eq!(reimported.launcher_exe.as_deref(), Some(r"D:\MyLocal\Launcher.exe"));
        assert_eq!(instance::resolve_cover_path(&inst_dir), Some(inst_dir.join("custom/cover.png")));
        reset_custom_overrides(&inst_dir).unwrap();
        assert_ne!(instance::resolve_cover_path(&inst_dir), Some(inst_dir.join("custom/cover.png")));
        assert_eq!(verify_pack_manifest(&inst_dir).unwrap(), (1, 1));

        // Safety guard: corrupt backup_manifest.json MUST fail closed on delete_instance_checked!
        fs::write(inst_dir.join("backup").join(backup_service::MANIFEST_NAME), b"{corrupt").unwrap();
        assert!(delete_instance_checked(&root, "sample-inst").is_err(), "corrupt manifest must block instance deletion");
        // Safety guard: deleting an instance whose backup_manifest marks an active patch MUST fail!
        let mf_patched = backup_service::BackupManifest {
            data_dir: "x".into(), raw_base_version: "1".into(), raw_streaming_version: "1".into(),
            commit_started: true, active_lang: Some("th".into()), files: Vec::new(),
        };
        backup_service::save_manifest(&inst_dir.join("backup"), &mf_patched).unwrap();
        assert!(delete_instance_checked(&root, "sample-inst").is_err());
        // Lutris recipe export MUST strip local paths & pack payloads while preserving dependencies!
        let rec_p = root.join("sample.imugi-instance.json");
        export_instance_recipe(&inst, &rec_p).unwrap();
        let root2 = std::env::temp_dir().join(format!("azure_imugi_lutris_{ns}"));
        let imported_rec = crate::services::local_repo::inspect_json_for_import(&root2, &rec_p).unwrap().instance;
        assert!(imported_rec.game_dir.is_none() && imported_rec.launcher_exe.is_none() && imported_rec.languages.is_empty());
        assert!(!imported_rec.dependencies.is_empty());
        let _ = fs::remove_dir_all(&root2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn registry_entry_isolates_games_and_delete_instance_cascades_bound_packs() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("azure_imugi_cascade_{ns}"));
        let mut game_a = GameInstance::new_generic_template();
        game_a.id = "azur-promilia-jp".into();
        game_a.game_key = "azur-promilia".into();
        game_a.display_name = "Azur Promilia (JP)".into();
        game_a.executable_name = "AzurPromiliaJP.exe".into();
        game_a.server = "JP".into();

        let mut game_b = GameInstance::new_generic_template();
        game_b.id = "other-rpg-jp".into();
        game_b.game_key = "other-rpg".into();
        game_b.display_name = "Other RPG (JP)".into();
        game_b.executable_name = "OtherRPGJP.exe".into();
        game_b.server = "JP".into();

        instance::save_instance(&root, &game_a).unwrap();
        instance::save_instance(&root, &game_b).unwrap();

        // 1. Multi-game registry.json strict matching (same server JP, different games!)
        let ent_a = RegistryEntry {
            id: "azur-promilia-jp-th".into(), name: "Azur Promilia TH".into(), author: "NiRU".into(),
            verified: true, engine: "Unity".into(), target_instance_id: "azur-promilia-jp".into(),
            game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(),
            source_lang: "jp".into(), target_lang: "th".into(), target_game_version: "1".into(),
            pack_version: "1.0".into(), server: "JP".into(), description: String::new(),
            channel_url: "https://example.com/a.json".into(), master_sha256: None,
            source_label: String::new(), is_local_source: false, ..Default::default()
        };
        let ent_b = RegistryEntry {
            id: "other-rpg-jp-th".into(), name: "Other RPG TH".into(), target_instance_id: "other-rpg-jp".into(),
            game_key: "other-rpg".into(), game_exe: "OtherRPGJP.exe".into(), ..ent_a.clone()
        };
        assert!(ent_a.matches_game(&game_a) && !ent_a.matches_game(&game_b));
        assert!(ent_b.matches_game(&game_b) && !ent_b.matches_game(&game_a));

        // 2. Cascade delete removes bound packs for game_a ONLY, leaving zero orphans while keeping game_b's pack!
        let mk_pkg = |id: &str, g: &GameInstance| crate::services::package_store::ModPackage {
            schema_version: crate::services::package_store::PACK_SCHEMA_V2.into(),
            id: id.into(), name: id.into(), author: "NiRU".into(),
            target_instance_id: g.id.clone(), game_id: g.id.clone(), game_key: g.game_key.clone(),
            game_exe: g.executable_name.clone(), server: g.server.clone(), binding_mode: "explicit".into(),
            source_lang: "jp".into(), target_lang: "th".into(), pack_version: "1.0".into(),
            target_game_version: "1".into(), supported_game_versions: Vec::new(), use_thai_shaper: true,
            master_path: None, override_dir: None, fonts_dir: None, channel_url: None, master_sha256: None,
            translation_source: None, description: String::new(),
            min_hub_version: None, required_features: Vec::new(),
        };
        crate::services::package_store::save_package(&root, &mk_pkg("pack-a-th", &game_a)).unwrap();
        crate::services::package_store::save_package(&root, &mk_pkg("pack-b-th", &game_b)).unwrap();
        assert_eq!(count_exclusive_packages(&root, "azur-promilia-jp"), 1);

        let removed = delete_instance_checked(&root, "azur-promilia-jp").unwrap();
        assert_eq!(removed, 1);
        let remaining = crate::services::package_store::load_all_packages(&root);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, "pack-b-th");
        assert!(!crate::services::package_store::package_dir(&root, "pack-a-th").exists());
        let _ = fs::remove_dir_all(&root);
    }
}
