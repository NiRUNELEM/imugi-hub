use crate::instance::GameInstance;
use crate::services::backup_service;
use crate::services::game_assets::PackCheckItem;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthLevel {
    SafeOriginal,
    SafePatched,
    UpdateDetected,
    ActionRequired,
}

#[derive(Clone, Debug)]
pub struct SafetyCheck {
    pub title: String,
    pub detail: String,
    pub status: CheckStatus,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct PreLaunchReport {
    pub health: HealthLevel,
    pub headline: String,
    pub recommendation: String,
    pub can_launch_safely: bool,
    pub can_apply_patch: bool,
    pub can_restore: bool,
    pub game_dir: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub game_exe: Option<PathBuf>,
    pub launcher_exe: Option<PathBuf>,
    pub client_version: Option<String>,
    pub live_base_version: String,
    pub live_stream_version: String,
    pub remote_version: Option<String>,
    pub remote_update_available: bool,
    pub backup_base_version: Option<String>,
    pub backup_stream_version: Option<String>,
    pub stale_backup_mismatch: bool,
    pub backup_file_count: usize,
    pub patched_file_count: usize,
    pub is_patched: bool,
    pub patched_lang: Option<String>,
    pub game_running: bool,
    pub launcher_running: bool,
    pub checks: Vec<SafetyCheck>,
    pub packs: Vec<PackCheckItem>,
    pub warnings: Vec<String>,
}

fn read_client_version(profile: &GameInstance, game_dir: &Path) -> Option<String> {
    let cfg_name = profile.launcher_config_file.as_deref()?;
    let cfg_path = backup_service::safe_child_path(game_dir, cfg_name).ok()?;
    let raw = fs::read_to_string(cfg_path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    v.get("version").and_then(|x| x.as_str()).map(String::from)
}

/// Lightweight read-only HTTPS GET to detect remote game updates BEFORE opening Official Launcher (anti-SSRF + 2 MB cap).
pub fn fetch_remote_version(url: &str, json_path: Option<&str>) -> Option<String> {
    let bytes = crate::services::security::curl_https_bytes(url, "5", crate::services::security::MAX_REMOTE_META_BYTES).ok()?;
    let body = String::from_utf8_lossy(&bytes);
    parse_remote_version_payload_with_path(&body, json_path)
}

#[cfg(test)]
pub fn parse_remote_version_payload(body: &str) -> Option<String> {
    parse_remote_version_payload_with_path(body, None)
}

pub fn parse_remote_version_payload_with_path(body: &str, json_path: Option<&str>) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        if let Some(jp) = json_path.map(str::trim).filter(|s| !s.is_empty()) {
            let ptr = if jp.starts_with('/') { jp.to_string() } else { format!("/{jp}") };
            if let Some(val) = v.pointer(&ptr).and_then(|x| x.as_u64().map(|n| n.to_string()).or_else(|| x.as_str().map(String::from))) {
                return Some(val);
            }
        }
        if let Some(pkg_ver) = v
            .pointer("/game_content/packages/raw_base_package")
            .and_then(|x| x.as_u64().map(|n| n.to_string()).or_else(|| x.as_str().map(String::from)))
        {
            return Some(pkg_ver);
        }
        for key in ["content_version", "client_version", "version"] {
            if let Some(s) = v.get(key).and_then(|x| x.as_str()) {
                return Some(s.to_string());
            }
            if let Some(n) = v.get(key).and_then(|x| x.as_u64()) {
                return Some(n.to_string());
            }
        }
    }
    for line in body.lines().take(20) {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("version:") {
            let val = rest.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

pub fn is_remote_newer(remote: &str, local: &str) -> bool {
    let r = remote.trim().trim_start_matches(['v', 'V']);
    let l = local.trim().trim_start_matches(['v', 'V']);
    if r.is_empty() || l.is_empty() || l == "-" || l == "?" || r == l {
        return false;
    }
    if let (Ok(rn), Ok(ln)) = (r.parse::<u64>(), l.parse::<u64>()) {
        return rn > ln;
    }
    // Never compare across incompatible version schemes (e.g. dotted semver "1.0.2" vs integer build "3330236").
    if r.contains('.') != l.contains('.') {
        return false;
    }
    if r.contains('.') && l.contains('.') {
        return crate::services::catalog_service::compare_pack_versions(l, r) == std::cmp::Ordering::Less;
    }
    false
}

fn empty_report(
    health: HealthLevel,
    headline: String,
    recommendation: String,
    game_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    game_exe: Option<PathBuf>,
    launcher_exe: Option<PathBuf>,
    client_version: Option<String>,
    game_running: bool,
    launcher_running: bool,
    checks: Vec<SafetyCheck>,
    warnings: Vec<String>,
) -> PreLaunchReport {
    PreLaunchReport {
        health, headline, recommendation,
        can_launch_safely: false, can_apply_patch: false, can_restore: false,
        game_dir, data_dir, game_exe, launcher_exe, client_version,
        live_base_version: "-".into(), live_stream_version: "-".into(),
        remote_version: None, remote_update_available: false,
        backup_base_version: None, backup_stream_version: None, stale_backup_mismatch: false,
        backup_file_count: 0, patched_file_count: 0, is_patched: false, patched_lang: None,
        game_running, launcher_running, checks, packs: Vec::new(), warnings,
    }
}

pub fn inspect_game_state(
    profile: &GameInstance,
    game_dir_override: Option<&Path>,
    launcher_override: Option<&Path>,
    backup_dir: &Path,
) -> PreLaunchReport {
    inspect_game_state_with_progress(profile, game_dir_override, launcher_override, backup_dir, false, &mut |_, _| {})
}

pub fn inspect_game_state_with_progress(
    profile: &GameInstance,
    game_dir_override: Option<&Path>,
    launcher_override: Option<&Path>,
    backup_dir: &Path,
    check_remote: bool,
    on_progress: &mut dyn FnMut(f32, &str),
) -> PreLaunchReport {
    on_progress(0.12, "Scanning game folder and Official Launcher...");
    let game_dir = game_dir_override
        .map(Path::to_path_buf)
        .filter(|p| profile.resolve_data_dir(p).is_ok())
        .or_else(|| {
            if profile.is_launcher_only() {
                profile.saved_game_exe().and_then(|e| e.parent().map(Path::to_path_buf))
                    .or_else(|| profile.saved_launcher_exe().and_then(|e| e.parent().map(Path::to_path_buf)))
                    .filter(|p| p.is_dir())
            } else {
                profile.auto_detect_game_dir()
            }
        });
    let game_exe = profile.resolve_game_exe(game_dir.as_deref());
    let launcher_explicitly_cleared = profile.launcher_exe.as_deref().is_some_and(|s| s.trim().is_empty());
    let launcher_exe = launcher_override
        .map(Path::to_path_buf)
        .filter(|p| p.is_file())
        .or_else(|| if launcher_explicitly_cleared { None } else { profile.auto_detect_launcher_exe(game_dir.as_deref()) });

    let mut checks = Vec::new();
    let mut warnings = Vec::new();

    let data_dir = game_dir.as_ref().and_then(|g| profile.resolve_data_dir(g).ok());
    let client_version = game_dir.as_ref().and_then(|g| read_client_version(profile, g));

    let direct_mode = profile.effective_launch_mode() == "game";
    let shortcut_fallback_exe = profile.is_launcher_only()
        .then(|| if direct_mode { launcher_exe.as_ref() } else { game_exe.as_ref() })
        .flatten();
    match (&game_dir, &data_dir, &game_exe, &launcher_exe) {
        (Some(_), Some(_), Some(gexe), _) if direct_mode => checks.push(SafetyCheck {
            title: "Game & Launch Target".into(),
            detail: format!("Direct: {}", gexe.file_name().unwrap_or_default().to_string_lossy()),
            status: CheckStatus::Pass,
        }),
        (Some(_), Some(_), _, Some(lexe)) if lexe.is_file() => checks.push(SafetyCheck {
            title: "Game & Launch Target".into(),
            detail: format!("Launcher: {}", lexe.file_name().unwrap_or_default().to_string_lossy()),
            status: CheckStatus::Pass,
        }),
        (Some(_), Some(_), _, _) if shortcut_fallback_exe.is_some_and(|p| p.is_file()) => checks.push(SafetyCheck {
            title: "Game & Launch Target".into(),
            detail: format!("Shortcut: {}", shortcut_fallback_exe.unwrap().file_name().unwrap_or_default().to_string_lossy()),
            status: CheckStatus::Pass,
        }),
        (Some(_), Some(_), _, _) => {
            let missing_lbl = if direct_mode { profile.tracked_game_exe_name() } else { profile.tracked_launcher_exe_name() };
            warnings.push(format!("Launch target ({missing_lbl}) not found. Use Browse in Settings to configure it."));
            checks.push(SafetyCheck { title: "Game & Launch Target".into(), detail: format!("Game found; missing {missing_lbl}"), status: CheckStatus::Warn });
        }
        _ => {
            checks.push(SafetyCheck { title: "Game & Launch Target".into(), detail: "Game folder not found".into(), status: CheckStatus::Warn });
        }
    }

    on_progress(0.30, "Checking running game & launcher processes...");
    let tracked_game = profile.tracked_game_exe_name();
    let tracked_launcher = profile.tracked_launcher_exe_name();
    let game_running = backup_service::is_process_running_for_path(&tracked_game, game_exe.as_deref()).unwrap_or(false);
    let launcher_running = backup_service::is_process_running_for_path(&tracked_launcher, launcher_exe.as_deref()).unwrap_or(false);
    if game_running {
        checks.push(SafetyCheck { title: "Process Guard".into(), detail: format!("{tracked_game} is running (actions paused)"), status: CheckStatus::Pass });
    } else if launcher_running {
        checks.push(SafetyCheck { title: "Process Guard".into(), detail: format!("{tracked_launcher} is open (actions paused)"), status: CheckStatus::Pass });
    } else {
        checks.push(SafetyCheck {
            title: "Process Guard".into(),
            detail: format!("Idle ({tracked_game} / {tracked_launcher})"),
            status: CheckStatus::Pass,
        });
    }

    let (Some(_gdir), Some(_ddir)) = (game_dir.as_ref(), data_dir.as_ref()) else {
        on_progress(1.0, "Scan finished (game directory not found).");
        return empty_report(
            HealthLevel::ActionRequired,
            "Game folder not set".into(),
            "Select the game folder in Settings or import an Instance config.".into(),
            game_dir, data_dir, game_exe, launcher_exe, client_version, game_running, launcher_running, checks, warnings,
        );
    };

    let has_launch_target = if direct_mode {
        game_exe.as_ref().is_some_and(|p| p.is_file())
            || (profile.is_launcher_only() && launcher_exe.as_ref().is_some_and(|p| p.is_file()))
    } else {
        launcher_exe.as_ref().is_some_and(|p| p.is_file())
            || (profile.is_launcher_only() && game_exe.as_ref().is_some_and(|p| p.is_file()))
    };

    let remote_version = if check_remote && !profile.is_launcher_only() {
        on_progress(0.70, "Checking remote game version URL...");
        profile.remote_version_url.as_deref().and_then(|u| fetch_remote_version(u, profile.remote_version_json_path.as_deref()))
    } else { None };
    let backup_ver = backup_service::load_manifest(backup_dir)
        .ok()
        .map(|m| m.raw_base_version.trim().to_string())
        .filter(|v| !v.is_empty() && !matches!(v.as_str(), "-" | "?" | "generic" | "addon" | "override"));
    let local_ver = if profile.is_addon_driver() {
        backup_ver.or_else(|| client_version.clone()).unwrap_or_else(|| "-".into())
    } else {
        client_version.clone().or(backup_ver).unwrap_or_else(|| "-".into())
    };
    let remote_update_available = remote_version.as_deref().is_some_and(|rv| is_remote_newer(rv, &local_ver));
    let drv_label = if profile.is_launcher_only() {
        "Launcher Shortcut"
    } else if profile.is_addon_driver() {
        "External Patcher (Add-on)"
    } else if profile.is_file_override() {
        "File-Override Driver"
    } else {
        "Generic Safe Launcher"
    };
    checks.push(SafetyCheck { title: "Package Driver".into(), detail: drv_label.into(), status: CheckStatus::Pass });
    checks.push(SafetyCheck {
        title: "Game Update Check".into(),
        detail: match (&remote_version, remote_update_available) {
            (Some(rv), true) => format!("New version {rv} available (local {local_ver})"),
            (Some(rv), false) => format!("Up to date (Remote {rv})"),
            (None, _) => "Ready (configure remote_version_url to enable remote checks)".into(),
        },
        status: if remote_update_available { CheckStatus::Warn } else { CheckStatus::Pass },
    });
    let (mut is_patched, mut backup_file_count, mut patched_file_count) = (false, 0usize, 0usize);
    let mut patched_lang: Option<String> = None;
    let mut interrupted = false;
    if profile.uses_root_override_backup() {
        if let Ok(mf) = backup_service::load_manifest(backup_dir) {
            backup_file_count = mf.files.len();
            patched_file_count = mf.files.iter().filter(|f| f.patched_sha256.is_some()).count();
            is_patched = mf.commit_started || patched_file_count > 0;
            interrupted = backup_service::is_interrupted_commit(&mf);
            if is_patched {
                patched_lang = mf.active_lang.clone()
                    .or_else(|| profile.active_lang.clone())
                    .or_else(|| Some(profile.target_lang.clone()));
            }
            if interrupted {
                warnings.push("Interrupted patch detected. Restore original files before continuing.".into());
            }
        }
        let active_tag = patched_lang.as_deref().unwrap_or(&profile.target_lang).to_uppercase();
        let src_tag = profile.source_lang.to_uppercase();
        let (p_status, p_detail) = if interrupted {
            (CheckStatus::Warn, "Interrupted patch — restore required".into())
        } else if is_patched {
            (CheckStatus::Pass, format!("PATCHED · {active_tag} ({patched_file_count} files)"))
        } else {
            (CheckStatus::Pass, format!("ORIGINAL · {src_tag}"))
        };
        checks.push(SafetyCheck { title: "Patch Status".into(), detail: p_detail, status: p_status });
    }

    let (health, headline, recommendation, can_launch_safely) = if remote_update_available && is_patched {
        warnings.push(format!(
            "Game update detected (Remote {} > Local {local_ver}) while patched. Restore before updating.",
            remote_version.as_deref().unwrap_or("?")
        ));
        (
            HealthLevel::UpdateDetected,
            "Remote update detected while patched".into(),
            "Use Restore & Update to restore original files before running Official Launcher.".into(),
            false,
        )
    } else if interrupted {
        (
            HealthLevel::ActionRequired,
            "Interrupted patch detected".into(),
            "Restore original files before launching.".into(),
            false,
        )
    } else if remote_update_available {
        (
            HealthLevel::UpdateDetected,
            "Remote game update available".into(),
            "Ready to launch".into(),
            has_launch_target && !game_running && !launcher_running,
        )
    } else if is_patched {
        let active_tag = patched_lang.as_deref().unwrap_or(&profile.target_lang).to_uppercase();
        let mode_lbl = if profile.is_addon_driver() { "External Patcher" } else { "File Override" };
        (
            HealthLevel::SafePatched,
            format!("PATCHED · {active_tag}"),
            format!("{mode_lbl} active ({patched_file_count} files) · Ready to launch"),
            has_launch_target && !game_running && !launcher_running,
        )
    } else {
        (
            HealthLevel::SafeOriginal,
            format!("Ready ({})", profile.display_name),
            "Ready to launch".into(),
            has_launch_target && !game_running && !launcher_running,
        )
    };

    on_progress(1.0, "Scan complete.");
    let mut rep = empty_report(
        health,
        headline,
        recommendation,
        game_dir, data_dir, game_exe, launcher_exe, client_version, game_running, launcher_running, checks, warnings,
    );
    rep.can_launch_safely = can_launch_safely;
    rep.can_apply_patch = profile.uses_root_override_backup() && !is_patched && !game_running && !launcher_running;
    rep.can_restore = profile.uses_root_override_backup() && is_patched && backup_file_count > 0 && !game_running && !launcher_running;
    rep.is_patched = is_patched;
    rep.patched_lang = patched_lang;
    rep.backup_file_count = backup_file_count;
    rep.patched_file_count = patched_file_count;
    rep.live_base_version = local_ver;
    rep.remote_version = remote_version;
    rep.remote_update_available = remote_update_available;
    rep
}

pub fn spawn_official_launcher(launcher_exe: &Path) -> Result<(), String> {
    crate::services::security::validate_launcher_exe(launcher_exe)?;
    let work_dir = launcher_exe.parent().ok_or_else(|| "Invalid launcher path".to_string())?;
    match Command::new(launcher_exe).current_dir(work_dir).spawn() {
        Ok(_) => Ok(()),
        Err(e) if e.raw_os_error() == Some(740) => {
            // UAC-elevated launcher: pass paths strictly via env vars (zero PowerShell injection)
            const PS_RUNAS: &str = "Start-Process -FilePath $env:IMUGI_EXE -WorkingDirectory $env:IMUGI_DIR -Verb RunAs";
            let mut cmd = Command::new(crate::services::security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
            crate::services::security::no_window(&mut cmd)
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", PS_RUNAS])
                .env("IMUGI_EXE", launcher_exe)
                .env("IMUGI_DIR", work_dir);
            let out = cmd
                .output()
                .map_err(|pe| format!("Failed to invoke UAC shell launch: {pe}"))?;
            if out.status.success() {
                Ok(())
            } else {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if stderr.to_ascii_lowercase().contains("canceled") || stderr.contains("1223") {
                    Err("Elevation prompt (UAC) canceled by user".into())
                } else {
                    let st = Command::new(crate::services::security::windows_exe("explorer.exe")).arg(launcher_exe).spawn()
                        .map_err(|ee| format!("UAC launch failed ({}): {ee}", stderr.trim()))?;
                    let _ = st;
                    Ok(())
                }
            }
        }
        Err(e) => Err(format!("Failed to launch {}: {e}", launcher_exe.display())),
    }
}

pub fn run_safe_launch_launcher(
    profile: &GameInstance,
    game_dir_override: Option<&Path>,
    launcher_override: Option<&Path>,
    backup_dir: &Path,
) -> Result<String, String> {
    let report = inspect_game_state_with_progress(
        profile, game_dir_override, launcher_override, backup_dir, true, &mut |_, _| {},
    );
    if !report.can_launch_safely {
        let reasons = if !report.warnings.is_empty() {
            report.warnings.join(" | ")
        } else if report.game_running {
            format!("{} is already running", profile.tracked_game_exe_name())
        } else if report.launcher_running {
            format!("{} is already open", profile.tracked_launcher_exe_name())
        } else {
            report.recommendation.clone()
        };
        return Err(format!("Pre-launch guard blocked opening launcher: {reasons}"));
    }
    let target_exe = if profile.effective_launch_mode() == "game" {
        report.game_exe.as_ref()
            .or_else(|| profile.is_launcher_only().then_some(report.launcher_exe.as_ref()).flatten())
            .ok_or_else(|| "Game executable path not found".to_string())?
    } else {
        report.launcher_exe.as_ref()
            .or_else(|| profile.is_launcher_only().then_some(report.game_exe.as_ref()).flatten())
            .ok_or_else(|| "Official Launcher path not found".to_string())?
    };
    spawn_official_launcher(target_exe)?;
    if profile.is_launcher_only() {
        Ok(format!("Launched: {}", target_exe.display()))
    } else {
        Ok(format!("Ready to launch. Started: {}", target_exe.display()))
    }
}

/// Evaluates whether a remote version payload requires pausing launch.
#[cfg(test)]
pub fn evaluate_prelaunch_remote_update(
    remote_payload: &str,
    json_path: Option<&str>,
    local_version: &str,
    is_patched: bool,
) -> (Option<String>, bool, bool) {
    let rv = parse_remote_version_payload_with_path(remote_payload, json_path);
    let update_available = rv.as_deref().is_some_and(|r| is_remote_newer(r, local_version));
    let must_pause_launcher = update_available && is_patched;
    (rv, update_available, must_pause_launcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_yaml_remote_versions_and_compares() {
        assert_eq!(
            parse_remote_version_payload(r#"{"game_content":{"packages":{"raw_base_package":3301000}}}"#),
            Some("3301000".into())
        );
        assert_eq!(
            parse_remote_version_payload_with_path(r#"{"data":{"game":{"latest":{"version":"2.4.1"}}}}"#, Some("/data/game/latest/version")),
            Some("2.4.1".into())
        );
        assert_eq!(parse_remote_version_payload("version: 1.8.1\npath: x.exe\n"), Some("1.8.1".into()));
        assert!(is_remote_newer("3301000", "3299062"));
        assert!(!is_remote_newer("3273853", "3299062"));
        assert!(is_remote_newer("1.0.3", "1.0.2"));
        assert!(is_remote_newer("v2.0.0", "v1.0.1"));
        assert!(!is_remote_newer("v1.0.1", "v2.0.0"));
        assert!(is_remote_newer("1.0.0", "1.0.0-alpha.1"));
        assert!(!is_remote_newer("1.0.0-alpha.1", "1.0.0"));
        assert!(!is_remote_newer("v1.0.0", "1.0.0"));
    }

    #[test]
    fn simulates_prelaunch_game_update_before_opening_launcher() {
        // Case 1: Patched at 3299062, remote server publishes 3301000 -> MUST pause launcher before opening!
        let yoo_payload = r#"{"game_content":{"packages":{"raw_base_package":3301000}}}"#;
        let (rv, upd, pause) = evaluate_prelaunch_remote_update(yoo_payload, None, "3299062", true);
        assert_eq!(rv.as_deref(), Some("3301000"));
        assert!(upd && pause, "patched client must pause launcher when remote update exists");

        // Case 2: Original (unpatched) at 3299062, remote 3301000 -> notifies update, safe to open launcher!
        let (_, upd2, pause2) = evaluate_prelaunch_remote_update(yoo_payload, None, "3299062", false);
        assert!(upd2 && !pause2, "original client can safely open launcher to update");

        // Case 3: Custom game JSON pointer (e.g. generic / UE5 launcher API)
        let custom_payload = r#"{"release":{"build":"1.5.0"}}"#;
        let (rv3, upd3, pause3) = evaluate_prelaunch_remote_update(custom_payload, Some("/release/build"), "1.4.2", true);
        assert_eq!(rv3.as_deref(), Some("1.5.0"));
        assert!(upd3 && pause3);
    }

    #[test]
    fn live_windows_process_guard_detects_current_process_and_rejects_absent() {
        let cur_exe = std::env::current_exe().unwrap();
        let cur_name = cur_exe.file_name().unwrap().to_string_lossy().to_string();
        assert!(backup_service::is_process_running(&cur_name).unwrap(), "current test exe must be detected as running");
        assert!(!backup_service::is_process_running("imugi_definitely_not_running_99999.exe").unwrap());
    }

    #[test]
    fn spawn_rejects_missing_launcher_binary() {
        assert!(spawn_official_launcher(Path::new(r"C:\nonexistent\launcher_xyz.exe")).is_err());
    }

    #[test]
    fn inspect_game_state_reports_patched_and_can_restore_for_file_override() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_file_override_inspect_{ns}"));
        let gdir = root.join("game");
        let pack_root = root.join("pack");
        let bdir = root.join("backup");
        fs::create_dir_all(gdir.join("data")).unwrap();
        fs::create_dir_all(pack_root.join("override").join("data")).unwrap();
        fs::write(gdir.join("ImugiOverrideTestGame.exe"), b"MZ").unwrap();
        fs::write(gdir.join("data").join("strings.json"), br#"{"hello":"world"}"#).unwrap();
        fs::write(pack_root.join("override").join("data").join("strings.json"), br#"{"hello":"patched"}"#).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "override-inspect-test".into();
        inst.package_driver = "file_override".into();
        inst.executable_name = "ImugiOverrideTestGame.exe".into();
        inst.launcher_exe_name = String::new();
        inst.data_dir_name = String::new();
        inst.launch_mode = "game".into();
        inst.game_dir = Some(gdir.display().to_string());

        let before = inspect_game_state(&inst, Some(&gdir), None, &bdir);
        assert!(!before.is_patched);
        assert!(before.can_apply_patch);
        assert!(!before.can_restore);
        assert_eq!(before.health, HealthLevel::SafeOriginal);

        crate::services::override_service::run_file_override_patch(&inst, &pack_root, &gdir, &bdir, "th", &mut |_, _| {}).unwrap();

        let after = inspect_game_state(&inst, Some(&gdir), None, &bdir);
        assert!(after.is_patched, "patched file_override instance must report is_patched == true");
        assert!(after.can_restore, "patched file_override instance must report can_restore == true");
        assert!(!after.can_apply_patch, "patched file_override instance must disable apply_patch");
        assert_eq!(after.health, HealthLevel::SafePatched);
        assert_eq!(after.patched_lang.as_deref(), Some("th"));
        assert_eq!(after.backup_file_count, 1);
        assert_eq!(after.patched_file_count, 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn inspect_game_state_flags_half_patched_commit_as_action_required() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_half_patched_{ns}"));
        let gdir = root.join("game");
        let bdir = root.join("backup");
        fs::create_dir_all(&gdir).unwrap();
        fs::write(gdir.join("HalfPatchedTest.exe"), b"MZ").unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "half-patched-test".into();
        inst.package_driver = "file_override".into();
        inst.executable_name = "HalfPatchedTest.exe".into();
        inst.launcher_exe_name = String::new();
        inst.data_dir_name = String::new();
        inst.launch_mode = "game".into();
        inst.game_dir = Some(gdir.display().to_string());

        let mf = backup_service::BackupManifest {
            data_dir: gdir.display().to_string(),
            raw_base_version: "1".into(),
            raw_streaming_version: "1".into(),
            commit_started: true,
            active_lang: Some("th".into()),
            files: vec![
                backup_service::BackupFileRecord {
                    relative_path: "a.json".into(),
                    original_size: 10,
                    original_sha256: "a".repeat(64),
                    original_crc32: None,
                    patched_sha256: Some("b".repeat(64)),
                },
                backup_service::BackupFileRecord {
                    relative_path: "b.json".into(),
                    original_size: 10,
                    original_sha256: "c".repeat(64),
                    original_crc32: None,
                    patched_sha256: None,
                },
            ],
        };
        backup_service::save_manifest(&bdir, &mf).unwrap();

        let rep = inspect_game_state(&inst, Some(&gdir), None, &bdir);
        assert_eq!(rep.health, HealthLevel::ActionRequired, "half-patched 1/2 must report ActionRequired");
        assert!(!rep.can_launch_safely, "half-patched state must block launch");
        assert!(rep.warnings.iter().any(|w| w.contains("Interrupted")));
        let _ = fs::remove_dir_all(&root);
    }
}
