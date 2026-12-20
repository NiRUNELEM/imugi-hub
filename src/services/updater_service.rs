//! App Self-Updater (SHA-256 verified External Swapper), 4-Axis Accurate Package Verifier,
//! and Shareable Package Source Publisher (`registry.json` + `channels/*.channel.json` + v2 `.imugi.zip`).

use crate::instance::GameInstance;
use crate::services::{
    backup_service, catalog_service,
    instance_service::{self, ChannelDoc, RegistryDoc, RegistryEntry},
    package_store::ModPackage,
    settings_service::AppUpdateInfo,
};
#[cfg(test)]
use crate::services::package_store;
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

static UPDATE_STAGING_BUSY: AtomicBool = AtomicBool::new(false);

struct UpdateStagingGuard;

impl UpdateStagingGuard {
    fn try_acquire() -> Result<Self, String> {
        if UPDATE_STAGING_BUSY
            .compare_exchange(false, true, AtomicOrdering::AcqRel, AtomicOrdering::Acquire)
            .is_err()
        {
            return Err("An app update staging operation is already in progress".into());
        }
        Ok(Self)
    }
}

impl Drop for UpdateStagingGuard {
    fn drop(&mut self) {
        UPDATE_STAGING_BUSY.store(false, AtomicOrdering::Release);
    }
}

/// Rejects applying an app self-update while any add-on execution or I/O operation is active.
pub fn ensure_safe_to_apply_app_update() -> Result<(), String> {
    if crate::services::addon_service::any_addon_or_io_busy() {
        return Err("Cannot apply app update while an add-on or I/O operation is in progress".into());
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct StagedAppUpdate {
    pub current_exe: PathBuf,
    pub target_exe: PathBuf,
    pub staged_exe: PathBuf,
    pub swap_script: PathBuf,
    pub version: String,
    pub sha256: String,
}

/// If `current_exe` uses a versioned release filename (e.g. `imugi-hub-v0.5.0-windows-x64.exe`),
/// returns the updated filename (`imugi-hub-v0.5.2-windows-x64.exe`) in the same directory;
/// otherwise preserves custom/generic names (e.g. `imugi-hub.exe`) in place.
pub fn resolve_updated_exe_path(current_exe: &Path, new_version: &str) -> PathBuf {
    let ver = new_version.trim().trim_start_matches('v').trim_start_matches('V');
    if ver.is_empty() || ver.contains('/') || ver.contains('\\') || ver.contains("..") || ver.contains(':') || ver.chars().any(char::is_control) {
        return current_exe.to_path_buf();
    }
    let Some(fname) = current_exe.file_name().and_then(|n| n.to_str()) else {
        return current_exe.to_path_buf();
    };
    let lower = fname.to_ascii_lowercase();
    if let Some(pos) = lower.find("-v") {
        let after = &fname[pos + 2..];
        let mut vlen = after
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        if vlen > 0 && after.as_bytes()[0].is_ascii_digit() {
            let rest = &after[vlen..];
            let rest_low = rest.to_ascii_lowercase();
            if ["-alpha", "-beta", "-rc", "-dev", "-pre"].iter().any(|p| rest_low.starts_with(p)) {
                let pre_len = 1 + rest[1..]
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'.')
                    .count();
                vlen += pre_len;
            }
            let new_name = format!("{}-v{}{}", &fname[..pos], ver, &after[vlen..]);
            return current_exe.with_file_name(new_name);
        }
    }
    current_exe.to_path_buf()
}

/// Downloads a release artifact (`.exe` or `.zip`), verifies strict newer version, pinned origin,
/// pre-verified Ed25519 signature, mandatory 64-hex SHA-256, and PE32+ x64 GUI header,
/// stages `imugi-hub.exe.new` and generates a zero-TOCTOU rollback-safe external swapper script.
/// Never touches `instances/`, `packages/`, `settings.json`, or `backup/`.
#[cfg(test)]
pub fn prepare_app_update(app_root: &Path, info: &AppUpdateInfo, current_exe: &Path) -> Result<StagedAppUpdate, String> {
    prepare_app_update_with_progress(app_root, info, current_exe, &mut |_, _| {})
}

pub fn prepare_app_update_with_progress(
    app_root: &Path,
    info: &AppUpdateInfo,
    current_exe: &Path,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<StagedAppUpdate, String> {
    let pinned_owner = crate::services::settings_service::OFFICIAL_GITHUB_OWNER.trim();
    let pinned_pk = crate::services::settings_service::OFFICIAL_RELEASE_PUBKEY_HEX.trim();
    prepare_app_update_with_policy_progress(
        app_root,
        info,
        current_exe,
        (!pinned_owner.is_empty()).then_some((pinned_owner, crate::services::settings_service::OFFICIAL_HUB_REPO)),
        !pinned_pk.is_empty(),
        on_progress,
    )
}

#[cfg(test)]
pub(crate) fn prepare_app_update_with_policy(
    app_root: &Path,
    info: &AppUpdateInfo,
    current_exe: &Path,
    pinned_owner_repo: Option<(&str, &str)>,
    require_sig: bool,
) -> Result<StagedAppUpdate, String> {
    prepare_app_update_with_policy_progress(app_root, info, current_exe, pinned_owner_repo, require_sig, &mut |_, _| {})
}

pub(crate) fn prepare_app_update_with_policy_progress(
    app_root: &Path,
    info: &AppUpdateInfo,
    current_exe: &Path,
    pinned_owner_repo: Option<(&str, &str)>,
    require_sig: bool,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<StagedAppUpdate, String> {
    on_progress(0.08, &format!("Validating Imugi Hub v{} release...", info.latest_version));
    let cur_ver = crate::services::settings_service::APP_VERSION;
    if !info.update_available
        || catalog_service::compare_pack_versions(cur_ver, &info.latest_version) != Ordering::Less
    {
        return Err(format!(
            "Refusing downgrade or non-newer update (current v{cur_ver}, target v{})",
            info.latest_version
        ));
    }
    if require_sig && !info.signature_verified {
        return Err("Refusing app update without verified Ed25519 cryptographic signature".into());
    }
    let want_sha = info.sha256.as_deref().map(str::trim).unwrap_or("");
    if want_sha.len() != 64 || !want_sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Release manifest missing valid 64-char SHA-256 checksum — refusing unverified app update".into());
    }
    let dl_raw = info.download_url.trim();
    if dl_raw.is_empty() { return Err("Release manifest missing download_url".into()); }
    if let Some((owner, repo)) = pinned_owner_repo {
        crate::services::security::validate_official_release_asset_url(dl_raw, owner, repo)?;
    } else if !cfg!(test) {
        return Err("Official GitHub release channel is not configured in this build yet".into());
    }
    let eff_url = catalog_service::resolve_source_url(app_root, dl_raw);
    let ver_lbl = info.latest_version.clone();
    on_progress(0.12, &format!("Downloading Imugi Hub v{ver_lbl}..."));
    let bytes = if eff_url.starts_with("https://") {
        crate::services::security::curl_https_bytes_with_progress(&eff_url, "60", crate::services::security::MAX_APP_RELEASE_BYTES, &mut |dl| {
            let pct = (dl * 100.0).round() as u32;
            on_progress(0.12 + dl * 0.64, &format!("Downloading Imugi Hub v{ver_lbl} ({pct}%)..."));
        })?
    } else {
        instance_service::read_url_bytes_with_progress(&eff_url, "30", &mut |dl| {
            let pct = (dl * 100.0).round() as u32;
            on_progress(0.12 + dl * 0.64, &format!("Loading Imugi Hub v{ver_lbl} ({pct}%)..."));
        })?
    };
    if bytes.len() as u64 > crate::services::security::MAX_APP_RELEASE_BYTES {
        return Err("Downloaded release binary exceeds maximum safety size".into());
    }
    on_progress(0.82, "Verifying SHA-256 checksum...");
    let got_sha = backup_service::sha256_hex(&bytes);
    if !got_sha.eq_ignore_ascii_case(want_sha) {
        return Err(format!("App update SHA-256 mismatch! expected {want_sha}, got {got_sha}"));
    }

    on_progress(0.90, "Staging & validating executable...");

    let _staging_guard = UpdateStagingGuard::try_acquire()?;
    let stage = app_root.join(".update_staging");
    if stage.exists() { let _ = fs::remove_dir_all(&stage); }
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let res = (|| -> Result<StagedAppUpdate, String> {
        let staged_exe = stage.join("imugi-hub.exe.new");

        if eff_url.to_ascii_lowercase().ends_with(".zip") {
            let zip_path = stage.join("release.zip");
            backup_service::atomic_write_bytes(&zip_path, &bytes)?;
            let unpack = stage.join("unpacked");
            crate::services::security::safe_unzip_app_release(&zip_path, &unpack)?;
            let found_exe = find_exe_recursive(&unpack)
                .ok_or_else(|| "Release zip does not contain an .exe binary".to_string())?;
            fs::copy(&found_exe, &staged_exe).map_err(|e| format!("Stage exe failed: {e}"))?;
            let _ = fs::remove_file(&zip_path);
            let _ = fs::remove_dir_all(&unpack);
        } else {
            backup_service::atomic_write_bytes(&staged_exe, &bytes)?;
        }
        let head = fs::read(&staged_exe).map_err(|e| format!("Read staged exe failed: {e}"))?;
        crate::services::security::validate_pe_x64_gui_exe(&head)?;
        let staged_exe_sha = backup_service::sha256_hex(&head);

        // Zero-TOCTOU PowerShell swapper: reads PID/paths/expected SHA-256 from env vars, re-verifies SHA-256 right before Move-Item,
        // keeps `.bak` rollback with automatic recovery on failure, relaunches & cleans staging.
        let swap_script = stage.join("apply_update.ps1");
        let script = r#"$ErrorActionPreference = 'Stop'
$pidWait = [int]$env:IMUGI_WAIT_PID
$src = $env:IMUGI_STAGED_EXE
$dst = $env:IMUGI_TARGET_EXE
$old = if ([string]::IsNullOrEmpty($env:IMUGI_OLD_EXE)) { $dst } else { $env:IMUGI_OLD_EXE }
$wantSha = $env:IMUGI_EXPECTED_SHA256
$bak = "$dst.bak"
$stageDir = Split-Path -Parent $src
for ($i = 0; $i -lt 60; $i++) {
    if (-not (Get-Process -Id $pidWait -ErrorAction SilentlyContinue)) { break }
    Start-Sleep -Milliseconds 250
}
if (Get-Process -Id $pidWait -ErrorAction SilentlyContinue) { exit 1 }
$gotSha = (Get-FileHash -LiteralPath $src -Algorithm SHA256).Hash.ToLowerInvariant()
if ([string]::IsNullOrEmpty($wantSha) -or ($gotSha -ne $wantSha.ToLowerInvariant())) {
    Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    throw "TOCTOU SHA-256 mismatch before swap (expected $wantSha, got $gotSha)"
}
if (Test-Path -LiteralPath $old) { Copy-Item -LiteralPath $old -Destination $bak -Force }
try {
    Move-Item -LiteralPath $src -Destination $dst -Force
    if (($old -ne $dst) -and (Test-Path -LiteralPath $old)) {
        Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
    }
} catch {
    if (Test-Path -LiteralPath $bak) { Copy-Item -LiteralPath $bak -Destination $old -Force -ErrorAction SilentlyContinue }
    throw
}
if (-not $env:IMUGI_TEST_NO_RELAUNCH) { Start-Process -FilePath $dst -WorkingDirectory (Split-Path -Parent $dst) }
Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
"#;
        backup_service::atomic_write_bytes(&swap_script, script.as_bytes())?;
        let target_exe = resolve_updated_exe_path(current_exe, &info.latest_version);
        Ok(StagedAppUpdate {
            current_exe: current_exe.to_path_buf(),
            target_exe,
            staged_exe,
            swap_script,
            version: info.latest_version.clone(),
            sha256: staged_exe_sha,
        })
    })();
    if res.is_err() { let _ = fs::remove_dir_all(&stage); }
    res
}

/// Spawns the detached swapper script so the current process can exit and be replaced atomically.
pub fn launch_staged_update(staged: &StagedAppUpdate) -> Result<(), String> {
    ensure_safe_to_apply_app_update()?;
    let mut cmd = Command::new(crate::services::security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    crate::services::security::no_window(&mut cmd)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
        .arg(&staged.swap_script)
        .env("IMUGI_WAIT_PID", std::process::id().to_string())
        .env("IMUGI_STAGED_EXE", &staged.staged_exe)
        .env("IMUGI_TARGET_EXE", &staged.target_exe)
        .env("IMUGI_OLD_EXE", &staged.current_exe)
        .env("IMUGI_EXPECTED_SHA256", &staged.sha256);
    cmd.spawn()
        .map_err(|e| format!("Failed to launch external updater swapper: {e}"))?;
    Ok(())
}

/// Cleans stale `.bak` and `.update_staging` artifacts left over after a successful restart.
pub fn cleanup_old_update_artifacts(app_root: &Path) {
    let stage = app_root.join(".update_staging");
    if stage.is_dir() { let _ = fs::remove_dir_all(&stage); }
    if let Ok(exe) = std::env::current_exe() {
        let mut bak = exe.into_os_string();
        bak.push(".bak");
        let bak_path = PathBuf::from(bak);
        if bak_path.is_file() { let _ = fs::remove_file(&bak_path); }
    }
}

fn find_exe_recursive(dir: &Path) -> Option<PathBuf> {
    for ent in fs::read_dir(dir).ok()?.flatten() {
        let p = ent.path();
        if p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            return Some(p);
        }
        if p.is_dir() {
            if let Some(found) = find_exe_recursive(&p) { return Some(found); }
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackUpdateExact {
    NotInstalled,
    UpToDate,
    UpdateAvailable,
    ContentChangedSameVersion,
    NewerInstalled,
}

/// High-accuracy package update detector combining semantic version comparison + `master_sha256` fingerprint.
/// Catches even same-version hotfixes published by a translator!
pub fn check_pack_update_exact(
    installed_ver: Option<&str>,
    installed_master_sha: Option<&str>,
    candidate_ver: &str,
    candidate_master_sha: Option<&str>,
) -> PackUpdateExact {
    let Some(cur_v) = installed_ver.map(str::trim).filter(|s| !s.is_empty()) else {
        return PackUpdateExact::NotInstalled;
    };
    match catalog_service::compare_pack_versions(cur_v, candidate_ver) {
        Ordering::Less => PackUpdateExact::UpdateAvailable,
        Ordering::Greater => PackUpdateExact::NewerInstalled,
        Ordering::Equal => {
            if let (Some(a), Some(b)) = (
                installed_master_sha.map(str::trim).filter(|s| s.len() == 64),
                candidate_master_sha.map(str::trim).filter(|s| s.len() == 64),
            ) {
                if !a.eq_ignore_ascii_case(b) {
                    return PackUpdateExact::ContentChangedSameVersion;
                }
            }
            PackUpdateExact::UpToDate
        }
    }
}

#[cfg(test)]
#[derive(Clone, Debug)]
pub struct PackageVerifyReport {
    pub sha256_ok: bool,
    pub binding_ok: bool,
    pub build_status: String, // "EXACT" | "MISMATCH" | "UNSPECIFIED"
    pub content_ok: bool,
    pub entry_count: usize,
    pub live_master_sha256: Option<String>,
    pub issues: Vec<String>,
}

#[cfg(test)]
impl PackageVerifyReport {
    pub fn is_valid(&self) -> bool { self.sha256_ok && self.binding_ok && self.content_ok }
}

/// 4-Axis Accurate Package Verifier:
/// (1) `pack_manifest.json` per-file SHA-256 + `master_sha256`,
/// (2) Strict target Instance binding (`target_instance_id`/`game_exe`/`server`),
/// (3) Live Game Build match (`target_game_version` vs `live_base_version`),
/// (4) JSON structure & non-empty translation entries count.
#[cfg(test)]
pub fn verify_package_for_instance(
    app_root: &Path,
    pkg: &ModPackage,
    inst: &GameInstance,
    live_base_version: Option<&str>,
) -> PackageVerifyReport {
    let pdir = package_store::package_dir(app_root, &pkg.id);
    let mut issues = Vec::new();

    // Axis 1: Cryptographic manifest & master_sha256
    let manifest_ok = match instance_service::verify_pack_manifest(&pdir) {
        Ok((ok, tot)) if ok == tot => true,
        Ok((ok, tot)) => { issues.push(format!("pack_manifest mismatch ({ok}/{tot})")); false }
        Err(e) => { issues.push(format!("pack_manifest error: {e}")); false }
    };
    let mut rel_paths_safe = true;
    let master_abs = match pkg.master_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(r) => match backup_service::safe_child_path(&pdir, r) {
            Ok(p) => p.is_file().then_some(p),
            Err(e) => { rel_paths_safe = false; issues.push(format!("Blocked unsafe master_path: {e}")); None }
        },
        None => None,
    };
    if let Some(f_rel) = pkg.fonts_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Err(e) = backup_service::safe_child_path(&pdir, f_rel) {
            rel_paths_safe = false;
            issues.push(format!("Blocked unsafe fonts_dir: {e}"));
        }
    }
    let live_master_sha256 = master_abs.as_deref().and_then(|p| backup_service::file_sha256_hex(p).ok());
    let master_sha_match = match (pkg.master_sha256.as_deref().filter(|s| !s.is_empty()), live_master_sha256.as_deref()) {
        (Some(want), Some(got)) if !want.eq_ignore_ascii_case(got) => {
            let want_short: String = want.chars().take(12).collect();
            let got_short: String = got.chars().take(12).collect();
            issues.push(format!("master_sha256 mismatch (pack.json {want_short}.. vs disk {got_short}..)"));
            false
        }
        (Some(_), None) => { issues.push("translation_master.json missing on disk".into()); false }
        _ => true,
    };
    let sha256_ok = manifest_ok && master_sha_match && rel_paths_safe;

    // Axis 2: Strict Target Instance Binding
    let binding_ok = pkg.validate_strict_binding().is_ok() && pkg.matches_game(inst);
    if !binding_ok {
        issues.push(format!("Target binding mismatch (pack target='{}' server='{}' vs instance '{}' '{}')", pkg.target_instance_id, pkg.server, inst.id, inst.effective_server()));
    }

    // Axis 3: Live Game Build Compatibility (checks primary target + declared multi-build rollback versions)
    let build_status = match (pkg.target_game_version.trim(), live_base_version.map(str::trim).filter(|s| !s.is_empty() && *s != "...")) {
        ("", _) => "UNSPECIFIED".to_string(),
        (_, Some(live)) if pkg.supports_game_build(live) => "EXACT".to_string(),
        (want, Some(live)) => { issues.push(format!("Build mismatch: pack targets {want}, live game is {live}")); "MISMATCH".to_string() }
        (_, None) => "UNSPECIFIED".to_string(),
    };

    // Axis 4: Content integrity (valid translation_master.json OR non-empty override_dir payload)
    let (content_ok, entry_count) = if let Some(ov_rel) = pkg.override_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        match backup_service::safe_child_path(&pdir, ov_rel) {
            Ok(ov_dir) => {
                let mut cnt = 0usize;
                fn count_files(d: &Path, acc: &mut usize) {
                    if let Ok(rd) = fs::read_dir(d) {
                        for ent in rd.flatten() {
                            let Ok(ft) = ent.file_type() else { continue; };
                            if ft.is_symlink() { continue; }
                            let p = ent.path();
                            if ft.is_dir() { count_files(&p, acc); } else if ft.is_file() { *acc += 1; }
                        }
                    }
                }
                if ov_dir.is_dir() { count_files(&ov_dir, &mut cnt); }
                if cnt == 0 { issues.push(format!("Empty or missing overlay directory '{ov_rel}'")); (false, 0) } else { (true, cnt) }
            }
            Err(e) => {
                issues.push(format!("Blocked unsafe override_dir '{ov_rel}': {e}"));
                (false, 0)
            }
        }
    } else {
        match master_abs.as_deref().and_then(|p| fs::read_to_string(p).ok()) {
            Some(raw) => match serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) {
                Ok(val) => {
                    let n = val.get("entries").and_then(|e| e.as_object()).map(|m| m.len()).unwrap_or(0);
                    if n == 0 { issues.push("translation_master.json has 0 entries".into()); (false, 0) } else { (true, n) }
                }
                Err(e) => { issues.push(format!("Invalid translation_master.json: {e}")); (false, 0) }
            },
            None => { issues.push("Missing translation_master.json".into()); (false, 0) }
        }
    };

    PackageVerifyReport { sha256_ok, binding_ok, build_status, content_ok, entry_count, live_master_sha256, issues }
}

/// Translator Publisher: builds a strict v2 `.imugi.zip` + `channels/<pack_id>.channel.json` + `registry.json`
/// inside `out_dir`, ready for direct `git push` to a GitHub Package Source or immediate local `file://` subscription!
#[allow(clippy::too_many_arguments)]
pub fn publish_package_source_bundle(
    app_root: &Path,
    inst: &GameInstance,
    lang_code: Option<&str>,
    author: Option<&str>,
    version: Option<&str>,
    target_game_ver: &str,
    base_url_override: Option<&str>,
    out_dir: &Path,
) -> Result<(PathBuf, PathBuf, String, ModPackage), String> {
    fs::create_dir_all(out_dir.join("channels")).map_err(|e| e.to_string())?;
    let (lcode, _, _) = inst.effective_language_spec(lang_code);
    let ver_lbl = version.filter(|s| !s.trim().is_empty())
        .or_else(|| (!inst.pack_version.trim().is_empty()).then_some(inst.pack_version.as_str()))
        .unwrap_or("1.0.0");
    let tmp_zip = out_dir.join(".tmp_publish.imugi.zip");
    let (_, bundle_sha256, pkg) = catalog_service::build_mod_package_zip(app_root, inst, Some(&lcode), author, Some(ver_lbl), target_game_ver, &tmp_zip)?;
    let zip_name = format!("{}-v{}.imugi.zip", pkg.id, pkg.pack_version);
    let dst_zip = out_dir.join(&zip_name);
    if dst_zip.exists() { let _ = fs::remove_file(&dst_zip); }
    fs::rename(&tmp_zip, &dst_zip).map_err(|e| format!("Rename bundle failed: {e}"))?;

    let base_url = base_url_override
        .map(str::trim).filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(|| format!("file://{}", out_dir.display().to_string().replace('\\', "/")));

    let channel_rel = format!("channels/{}.channel.json", pkg.id);
    let channel_doc = ChannelDoc {
        id: pkg.id.clone(),
        pack_version: pkg.pack_version.clone(),
        target_game_version: pkg.target_game_version.clone(),
        bundle_url: format!("{base_url}/{zip_name}"),
        bundle_sha256: bundle_sha256.clone(),
        master_sha256: pkg.master_sha256.clone(),
        min_hub_version: pkg.min_hub_version.clone(),
        required_features: pkg.required_features.clone(),
    };
    let channel_path = out_dir.join(&channel_rel);
    backup_service::atomic_write_bytes(&channel_path, serde_json::to_string_pretty(&channel_doc).map_err(|e| e.to_string())?.as_bytes())?;

    // Preserve any existing entries in `registry.json` and upsert this package cleanly!
    let reg_path = out_dir.join("registry.json");
    let mut reg_doc = fs::read_to_string(&reg_path).ok()
        .and_then(|raw| serde_json::from_str::<RegistryDoc>(raw.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(RegistryDoc { schema_version: "imugi-registry-v1".into(), registry_name: format!("{} Package Source", pkg.author), instances: Vec::new() });
    let entry = RegistryEntry {
        id: pkg.id.clone(), name: pkg.name.clone(), author: pkg.author.clone(), verified: true,
        engine: inst.engine.clone(), target_instance_id: pkg.target_instance_id.clone(),
        game_key: pkg.game_key.clone(), game_exe: pkg.game_exe.clone(),
        source_lang: pkg.source_lang.clone(), target_lang: pkg.target_lang.clone(),
        target_game_version: pkg.target_game_version.clone(), pack_version: pkg.pack_version.clone(),
        server: pkg.server.clone(), description: pkg.description.clone(), status: String::new(),
        channel_url: format!("{base_url}/{channel_rel}"), master_sha256: pkg.master_sha256.clone(),
        source_label: String::new(), is_local_source: base_url.starts_with("file://"),
    };
    if let Some(prev) = reg_doc.instances.iter_mut().find(|e| e.id.eq_ignore_ascii_case(&entry.id)) {
        *prev = entry;
    } else {
        reg_doc.instances.push(entry);
    }
    backup_service::atomic_write_bytes(&reg_path, serde_json::to_string_pretty(&reg_doc).map_err(|e| e.to_string())?.as_bytes())?;
    Ok((reg_path, channel_path, bundle_sha256, pkg))
}

#[derive(Clone, Debug, Default)]
pub struct GarbageReport {
    pub temp_items: Vec<PathBuf>,
    pub excess_backup_snapshots: Vec<PathBuf>,
    pub legacy_root_backup: Option<PathBuf>,
    pub reclaimable_bytes: u64,
    pub legacy_bytes: u64,
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0; };
    if meta.file_type().is_symlink() { return 0; }
    if meta.is_file() { return meta.len(); }
    let Ok(rd) = fs::read_dir(path) else { return 0; };
    rd.flatten().map(|e| dir_size_bytes(&e.path())).sum()
}

fn inspect_temp_dir(dir: &Path, rep: &mut GarbageReport) {
    if let Ok(ents) = fs::read_dir(dir) {
        for ent in ents.flatten() {
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().to_string();
            if name.starts_with(".staging") || name == ".update_staging" || name.ends_with(".azure_imugi_tmp") || name.ends_with(".bak") {
                rep.reclaimable_bytes += dir_size_bytes(&p);
                rep.temp_items.push(p);
            }
        }
    }
}

/// Scans safe garbage across `app_root` without ever touching active patched backups or game files:
/// (1) `.staging_*`, `.update_staging`, `*.azure_imugi_tmp`, `*.bak`
/// (2) `instances/*/backup_history/*` snapshots exceeding `max_backup_versions`
/// (3) Legacy root `backup/` reported separately so user opts in explicitly.
pub fn scan_garbage(app_root: &Path, max_backup_versions: usize) -> GarbageReport {
    let mut rep = GarbageReport::default();
    let keep = max_backup_versions.clamp(1, 5);
    inspect_temp_dir(app_root, &mut rep);
    inspect_temp_dir(&app_root.join("packages"), &mut rep);
    inspect_temp_dir(&app_root.join("addons"), &mut rep);

    if let Ok(insts) = fs::read_dir(app_root.join("instances")) {
        for ent in insts.flatten() {
            let ip = ent.path();
            if !ip.is_dir() { continue; }
            inspect_temp_dir(&ip, &mut rep);
            let inst_cap = fs::read_to_string(ip.join("instance.json")).ok()
                .and_then(|s| serde_json::from_str::<GameInstance>(crate::services::version_probe::strip_utf8_bom(&s)).ok())
                .map(|g| g.effective_max_backup_versions(keep))
                .unwrap_or(keep);
            let keep_hist = inst_cap.saturating_sub(1);
            let hist = ip.join("backup_history");
            let list = backup_service::list_backup_history_oldest_first(&hist);
            if list.len() > keep_hist {
                let excess = list.len() - keep_hist;
                for old in list.into_iter().take(excess) {
                    rep.reclaimable_bytes += dir_size_bytes(&old);
                    rep.excess_backup_snapshots.push(old);
                }
            }
        }
    }

    let leg = app_root.join("backup");
    if leg.is_dir() {
        rep.legacy_bytes = dir_size_bytes(&leg);
        rep.legacy_root_backup = Some(leg);
    }
    rep
}

/// Safely removes temp/staging garbage + excess backup history snapshots beyond `max_backup_versions`.
/// Refuses to run while any add-on, I/O, or app update staging operation is active.
/// Never touches any active `instances/<id>/backup/`!
pub fn clean_garbage(app_root: &Path, max_backup_versions: usize, include_legacy_root: bool) -> Result<(usize, u64), String> {
    if crate::services::addon_service::any_addon_or_io_busy()
        || UPDATE_STAGING_BUSY.load(AtomicOrdering::Acquire)
    {
        return Err("Cannot clean temporary files while an add-on, package, or app update operation is in progress".into());
    }
    let rep = scan_garbage(app_root, max_backup_versions);
    let (mut removed, mut freed) = (0usize, 0u64);
    let mut rm = |p: &Path| {
        let sz = dir_size_bytes(p);
        let ok = if p.is_dir() { fs::remove_dir_all(p).is_ok() } else { fs::remove_file(p).is_ok() };
        if ok { removed += 1; freed += sz; }
    };
    for p in &rep.temp_items { rm(p); }
    for p in &rep.excess_backup_snapshots { rm(p); }
    if include_legacy_root {
        if let Some(ref leg) = rep.legacy_root_backup { rm(leg); }
    }
    Ok((removed, freed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_valid_pe_x64_gui(tag: &[u8]) -> Vec<u8> {
        let mut pe = vec![0u8; 256];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x58..0x5A].copy_from_slice(&0x020Bu16.to_le_bytes());
        pe[0x58 + 68..0x58 + 70].copy_from_slice(&2u16.to_le_bytes());
        pe.extend_from_slice(tag);
        pe
    }

    #[test]
    fn app_updater_verifies_sha256_stages_swapper_and_rejects_tamper() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_upd_test_{ns}"));
        fs::create_dir_all(&root).unwrap();
        let fake_new = root.join("new_bin.exe");
        let payload = make_valid_pe_x64_gui(b"IMUGI-0.4.1-PAYLOAD");
        fs::write(&fake_new, &payload).unwrap();
        let sha = backup_service::file_sha256_hex(&fake_new).unwrap();
        let cur_exe = root.join("imugi-hub.exe");
        fs::write(&cur_exe, b"MZ-OLD").unwrap();

        let bad_info = AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "9.9.9".into(), update_available: true,
            download_url: format!("file://{}", fake_new.display()), sha256: Some("0".repeat(64)),
            signature_verified: true, notes: String::new(),
        };
        assert!(prepare_app_update(&root, &bad_info, &cur_exe).is_err(), "tampered SHA-256 must abort");

        let ok_info = AppUpdateInfo { sha256: Some(sha.clone()), ..bad_info };
        let downgrade_info = AppUpdateInfo { latest_version: "0.3.9".into(), ..ok_info.clone() };
        assert!(prepare_app_update(&root, &downgrade_info, &cur_exe).is_err(), "downgrade version must be refused");
        let same_ver_info = AppUpdateInfo { latest_version: format!("v{}", crate::services::settings_service::APP_VERSION), ..ok_info.clone() };
        assert!(prepare_app_update(&root, &same_ver_info, &cur_exe).is_err(), "same version with v prefix must be refused");
        assert_eq!(catalog_service::compare_pack_versions("0.4.0", "v0.4.0"), Ordering::Equal);
        assert_eq!(catalog_service::compare_pack_versions("0.4.0-rc1", "0.4.0"), Ordering::Less);
        assert_eq!(catalog_service::compare_pack_versions("0.4.1", "0.4.0"), Ordering::Greater);
        assert!(prepare_app_update(&root, &ok_info, &cur_exe).is_err(), "production pinned prepare_app_update must reject non-GitHub file:// URL");
        let staged = prepare_app_update_with_policy(&root, &ok_info, &cur_exe, None, true).unwrap();
        assert!(staged.staged_exe.is_file() && staged.swap_script.is_file() && staged.sha256 == sha);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_github_release_api_assets_digest_and_sha256sums_roundtrip() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_gh_rel_test_{ns}"));
        let gh_dir = root.join("local_github_release");
        fs::create_dir_all(&gh_dir).unwrap();

        let (sk_hex, pk_hex) = crate::services::security::generate_ed25519_keypair().unwrap();
        let new_exe = gh_dir.join("imugi-hub-v0.9.0-windows-x64.exe");
        let payload = make_valid_pe_x64_gui(b"LOCAL-GITHUB-RELEASE-V0.9.0");
        fs::write(&new_exe, &payload).unwrap();
        let sha = backup_service::file_sha256_hex(&new_exe).unwrap();
        let sig_file = gh_dir.join("imugi-hub-v9.9.0-windows-x64.exe.sig");
        let sig_doc = crate::services::security::sign_ed25519_release(&sk_hex, "9.9.0", &sha).unwrap();
        fs::write(&sig_file, &sig_doc).unwrap();

        // Case 1: Modern GitHub Releases API JSON with `assets[].digest = "sha256:..."` + detached Ed25519 `.sig`
        let gh_json_1 = gh_dir.join("latest_digest.json");
        let doc1 = serde_json::json!({
            "tag_name": "v9.9.0",
            "html_url": "https://github.com/example/imugi-hub/releases/tag/v9.9.0",
            "body": "Local GitHub Release test build",
            "assets": [
                {
                    "name": "imugi-hub-v9.9.0-windows-x64.exe",
                    "browser_download_url": format!("file://{}", new_exe.display()),
                    "digest": format!("sha256:{sha}")
                },
                {
                    "name": "imugi-hub-v9.9.0-windows-x64.exe.sig",
                    "browser_download_url": format!("file://{}", sig_file.display())
                }
            ]
        });
        fs::write(&gh_json_1, serde_json::to_string_pretty(&doc1).unwrap()).unwrap();
        let info1 = crate::services::settings_service::check_app_update_with_policy(
            &root, &format!("file://{}", gh_json_1.display()), None, Some(&pk_hex),
        ).unwrap();
        assert!(info1.update_available && info1.signature_verified && info1.latest_version == "9.9.0" && info1.sha256.as_deref() == Some(sha.as_str()));

        // Case 1b: Wrong public key or missing .sig MUST fail closed before download!
        let (_, wrong_pk) = crate::services::security::generate_ed25519_keypair().unwrap();
        assert!(
            crate::services::settings_service::check_app_update_with_policy(
                &root, &format!("file://{}", gh_json_1.display()), None, Some(&wrong_pk),
            ).is_err(),
            "Ed25519 signature mismatch must fail closed"
        );

        // Case 2: Classic GitHub Releases API JSON with `SHA256SUMS.txt` + `.sig` sidecar assets
        let sums = gh_dir.join("SHA256SUMS.txt");
        fs::write(&sums, format!("{sha}  imugi-hub-v9.9.0-windows-x64.exe\n")).unwrap();
        let gh_json_2 = gh_dir.join("latest_sums.json");
        let doc2 = serde_json::json!({
            "tag_name": "v9.9.0",
            "body": "Classic release with SHA256SUMS.txt",
            "assets": [
                { "name": "imugi-hub-v9.9.0-windows-x64.exe", "browser_download_url": format!("file://{}", new_exe.display()) },
                { "name": "SHA256SUMS.txt", "browser_download_url": format!("file://{}", sums.display()) },
                { "name": "imugi-hub-v9.9.0-windows-x64.exe.sig", "browser_download_url": format!("file://{}", sig_file.display()) }
            ]
        });
        fs::write(&gh_json_2, serde_json::to_string_pretty(&doc2).unwrap()).unwrap();
        let info2 = crate::services::settings_service::check_app_update_with_policy(
            &root, &format!("file://{}", gh_json_2.display()), None, Some(&pk_hex),
        ).unwrap();
        assert!(info2.update_available && info2.signature_verified && info2.sha256.as_deref() == Some(sha.as_str()));

        let cur_exe = root.join("imugi-hub.exe");
        fs::write(&cur_exe, b"MZ-OLD-0.4.0").unwrap();
        let staged = prepare_app_update_with_policy(&root, &info2, &cur_exe, None, true).unwrap();
        assert_eq!(fs::read(&staged.staged_exe).unwrap(), payload);
        assert!(staged.swap_script.is_file());

        // Case 3: App Release distributed as `.zip` containing valid PE `.exe` must extract cleanly after SHA-256 verification!
        let zip_src_dir = root.join("zip_src");
        fs::create_dir_all(&zip_src_dir).unwrap();
        fs::write(zip_src_dir.join("imugi-hub.exe"), &payload).unwrap();
        let rel_zip = gh_dir.join("imugi-hub-v9.9.0.zip");
        crate::services::security::safe_zip_dir(&zip_src_dir, &rel_zip).unwrap();
        let zip_sha = backup_service::file_sha256_hex(&rel_zip).unwrap();
        let info_zip = AppUpdateInfo {
            current_version: "1.0.0".into(), latest_version: "9.9.0".into(), update_available: true,
            download_url: format!("file://{}", rel_zip.display().to_string().replace('\\', "/")),
            sha256: Some(zip_sha), signature_verified: true, notes: "Zip release".into(),
        };
        let staged_zip = prepare_app_update_with_policy(&root, &info_zip, &cur_exe, None, true).unwrap();
        assert_eq!(fs::read(&staged_zip.staged_exe).unwrap(), payload);
        assert!(!root.join(".update_staging/release.zip").exists(), "intermediate release.zip must be cleaned after staging");
        assert!(!root.join(".update_staging/unpacked").exists(), "intermediate unpacked/ must be cleaned after staging");

        // Case 3b: Failed zip staging (disallowed .bat inside verified zip) must clean up .update_staging completely!
        let bad_zip_src = root.join("bad_zip_src");
        fs::create_dir_all(&bad_zip_src).unwrap();
        fs::write(bad_zip_src.join("evil.bat"), b"@echo off").unwrap();
        let bad_zip = gh_dir.join("bad-release.zip");
        crate::services::security::safe_zip_dir(&bad_zip_src, &bad_zip).unwrap();
        let bad_sha = backup_service::file_sha256_hex(&bad_zip).unwrap();
        let bad_zip_info = AppUpdateInfo {
            current_version: "1.0.0".into(), latest_version: "9.9.1".into(), update_available: true,
            download_url: format!("file://{}", bad_zip.display().to_string().replace('\\', "/")),
            sha256: Some(bad_sha), signature_verified: true, notes: "Bad zip".into(),
        };
        assert!(prepare_app_update_with_policy(&root, &bad_zip_info, &cur_exe, None, true).is_err());
        assert!(!root.join(".update_staging").exists(), "failed update must auto-remove .update_staging");
        // Re-stage valid update for swapper execution test below
        let staged = prepare_app_update_with_policy(&root, &info2, &cur_exe, None, true).unwrap();

        // Case 4a: TOCTOU tamper test — wrong IMUGI_EXPECTED_SHA256 must abort swapper and preserve old binary untouched!
        let toctou = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&staged.swap_script)
            .env("IMUGI_WAIT_PID", "99999999")
            .env("IMUGI_STAGED_EXE", &staged.staged_exe)
            .env("IMUGI_TARGET_EXE", &cur_exe)
            .env("IMUGI_EXPECTED_SHA256", "0".repeat(64))
            .env("IMUGI_TEST_NO_RELAUNCH", "1")
            .status()
            .expect("powershell toctou test");
        assert!(!toctou.success(), "TOCTOU hash mismatch must abort swapper");
        assert_eq!(fs::read(&cur_exe).unwrap(), b"MZ-OLD-0.4.0", "old binary must remain untouched on TOCTOU abort");

        // Case 4b: Re-stage & run real Windows PowerShell swapper with matching SHA-256!
        let staged = prepare_app_update_with_policy(&root, &info2, &cur_exe, None, true).unwrap();
        let status = Command::new("powershell")
            .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&staged.swap_script)
            .env("IMUGI_WAIT_PID", "99999999")
            .env("IMUGI_STAGED_EXE", &staged.staged_exe)
            .env("IMUGI_TARGET_EXE", &cur_exe)
            .env("IMUGI_EXPECTED_SHA256", &staged.sha256)
            .env("IMUGI_TEST_NO_RELAUNCH", "1")
            .status()
            .expect("powershell swapper execution");
        assert!(status.success(), "apply_update.ps1 failed");
        assert_eq!(fs::read(&cur_exe).unwrap(), payload, "target exe was not atomically updated");
        assert_eq!(fs::read(root.join("imugi-hub.exe.bak")).unwrap(), b"MZ-OLD-0.4.0", "rollback .bak missing or corrupt");
        assert_eq!(
            resolve_updated_exe_path(Path::new(r"C:\Apps\imugi-hub-v0.5.0-windows-x64.exe"), "0.5.2"),
            PathBuf::from(r"C:\Apps\imugi-hub-v0.5.2-windows-x64.exe")
        );
        assert_eq!(
            resolve_updated_exe_path(Path::new(r"C:\Apps\imugi-hub-v0.5.7-alpha.1-windows-x64.exe"), "0.5.7-alpha.2"),
            PathBuf::from(r"C:\Apps\imugi-hub-v0.5.7-alpha.2-windows-x64.exe")
        );
        assert_eq!(
            resolve_updated_exe_path(Path::new(r"C:\Apps\imugi-hub-v0.5.7-alpha.1-windows-x64.exe"), "0.5.7"),
            PathBuf::from(r"C:\Apps\imugi-hub-v0.5.7-windows-x64.exe")
        );
        assert_eq!(
            resolve_updated_exe_path(Path::new(r"C:\Apps\imugi-hub.exe"), "0.5.2"),
            PathBuf::from(r"C:\Apps\imugi-hub.exe")
        );
        assert_eq!(catalog_service::compare_pack_versions("0.5.6", "0.5.7-alpha.1"), Ordering::Less);
        assert_eq!(catalog_service::compare_pack_versions("0.5.7-alpha.1", "0.5.7-alpha.2"), Ordering::Less);
        assert_eq!(catalog_service::compare_pack_versions("0.5.7-alpha.2", "0.5.7-alpha.10"), Ordering::Less);
        assert_eq!(catalog_service::compare_pack_versions("0.5.7-alpha.10", "0.5.7"), Ordering::Less);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn publish_source_install_and_4axis_verify_detects_hotfix_and_tamper() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_pub_test_{ns}"));
        let mut inst = GameInstance::new_generic_template();
        inst.id = "azur-sim-jp".into(); inst.server = "JP".into(); inst.display_name = "Azur Sim (JP)".into();
        inst.executable_name = "AzurSimJP.exe".into(); inst.data_dir_name = "AzurSimJP_Data".into();
        instance::save_instance(&root, &inst).unwrap();
        let inst_dir = instance::instance_dir(&root, &inst.id);
        fs::create_dir_all(inst_dir.join("pack")).unwrap();
        fs::write(inst_dir.join("pack/translation_master.json"), r#"{"format":"v1","entries":{"k1":"สวัสดี"}}"#).unwrap();

        let src_repo = root.join("pack_source_repo");
        let (reg_p, _ch_p, _bsha, built) = publish_package_source_bundle(&root, &inst, Some("th"), Some("niru"), Some("1.0.0"), "3299062", None, &src_repo).unwrap();
        assert!(built.master_sha256.as_deref().is_some_and(|s| s.len() == 64));

        // Player subscribes to registry.json & installs via channel_url
        let player_root = root.join("player_app");
        let reg = instance_service::fetch_registry(&format!("file://{}", reg_p.display())).unwrap();
        assert_eq!(reg.instances.len(), 1);
        let (installed_pkg, _, _) = package_store::install_package_from_channel_url(&player_root, &reg.instances[0].channel_url).unwrap();
        let rep = verify_package_for_instance(&player_root, &installed_pkg, &inst, Some("3299062"));
        assert!(rep.is_valid() && rep.build_status == "EXACT" && rep.entry_count == 1);

        // Same-version hotfix (different master_sha256) is caught accurately!
        fs::write(inst_dir.join("pack/translation_master.json"), r#"{"format":"v1","entries":{"k1":"สวัสดีครับ"}}"#).unwrap();
        let (_, _, _, hotfix) = publish_package_source_bundle(&root, &inst, Some("th"), Some("niru"), Some("1.0.0"), "3299062", None, &src_repo).unwrap();
        assert_eq!(
            check_pack_update_exact(Some(&installed_pkg.pack_version), rep.live_master_sha256.as_deref(), &hotfix.pack_version, hotfix.master_sha256.as_deref()),
            PackUpdateExact::ContentChangedSameVersion
        );

        // Tampering disk master breaks SHA-256 check!
        let p_master = package_store::package_dir(&player_root, &installed_pkg.id).join("pack/translation_master.json");
        fs::write(&p_master, r#"{"format":"v1","entries":{"k1":"TAMPERED"}}"#).unwrap();
        let bad_rep = verify_package_for_instance(&player_root, &installed_pkg, &inst, Some("3299062"));
        assert!(!bad_rep.sha256_ok && !bad_rep.is_valid());
        // Garbage collector prunes excess backup_history & .staging_* while keeping newest (cap - 1) archived snapshots
        let hist = instance::instance_dir(&root, &inst.id).join("backup_history");
        for v in ["v100", "v101", "v102"] { fs::create_dir_all(hist.join(v)).unwrap(); fs::write(hist.join(v).join("f.bin"), b"1234").unwrap(); }
        fs::create_dir_all(root.join(".staging_orphan")).unwrap();
        fs::write(root.join(".staging_orphan/tmp.bin"), b"abcd").unwrap();
        let g = scan_garbage(&root, 3);
        assert_eq!(g.temp_items.len(), 1);
        assert_eq!(g.excess_backup_snapshots.len(), 1);
        let (cnt, freed) = clean_garbage(&root, 3, false).unwrap();
        assert_eq!(cnt, 2);
        assert!(freed >= 8 && !hist.join("v100").exists() && hist.join("v101").exists() && hist.join("v102").exists());

        // Busy guard blocks clean_garbage while any add-on or I/O operation is active
        {
            let _io = crate::services::addon_service::acquire_io_op_guard();
            assert!(clean_garbage(&root, 3, false).is_err(), "clean_garbage must refuse to run while I/O is busy");
        }

        // Generic Game.exe isolation: two distinct Game.exe games must not collide in packages or registry
        let mut rpg_a = GameInstance::new_generic_template();
        rpg_a.id = "rpg-alpha".into(); rpg_a.executable_name = "Game.exe".into(); rpg_a.server = "GLOBAL".into();
        let mut rpg_b = GameInstance::new_generic_template();
        rpg_b.id = "rpg-beta".into(); rpg_b.executable_name = "Game.exe".into(); rpg_b.server = "GLOBAL".into();
        let pack_a = ModPackage {
            schema_version: package_store::PACK_SCHEMA_V2.into(), id: "rpg-alpha-th".into(), name: "Alpha TH".into(),
            target_instance_id: "rpg-alpha".into(), game_id: "rpg-alpha".into(), game_exe: "Game.exe".into(),
            server: "GLOBAL".into(), binding_mode: "explicit".into(), ..Default::default()
        };
        assert!(pack_a.matches_game(&rpg_a) && !pack_a.matches_game(&rpg_b), "Game.exe packs must isolate by target_instance_id");
        let rec_a = catalog_service::CatalogRecipeSummary {
            id: "rpg-alpha".into(), executable_name: "Game.exe".into(), server: "GLOBAL".into(), ..Default::default()
        };
        assert!(rec_a.matches_instance(&rpg_a) && !rec_a.matches_instance(&rpg_b), "Game.exe recipes must isolate by id");
        assert!(instance_service::is_allowed_pack_ext(Path::new("delta/queue.jsonl")), ".jsonl must be allowed consistently");
        assert!(crate::services::settings_service::validate_storage_dir(Path::new(r"\\attacker\share\ImugiHub")).is_err(), "UNC storage dir must be rejected");

        let _ = fs::remove_dir_all(&root);
    }
}
