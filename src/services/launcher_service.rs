use crate::instance::GameInstance;
use crate::services::backup_service;
use crate::services::game_assets::PackCheckItem;
use crate::services::version_probe::{self, LocalProbeResult, RemoteProbeResult};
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
    let v: Value = serde_json::from_str(version_probe::strip_utf8_bom(&raw)).ok()?;
    v.get("version").and_then(|x| x.as_str()).map(String::from)
}

#[cfg(test)]
pub fn parse_remote_version_payload(body: &str) -> Option<String> {
    parse_remote_version_payload_with_path(body, None)
}

pub fn parse_remote_version_payload_with_path(body: &str, json_path: Option<&str>) -> Option<String> {
    let clean = version_probe::strip_utf8_bom(body);
    if let Ok(v) = serde_json::from_str::<Value>(clean) {
        if let Some(jp) = json_path.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(val) = version_probe::extract_json_version(&v, jp) {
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
    for line in clean.lines().take(20) {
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

pub fn is_valid_version_tag(v: &str) -> bool {
    let t = v.trim();
    !t.is_empty()
        && !matches!(
            t.to_ascii_lowercase().as_str(),
            "-" | "?" | "..." | "unknown" | "generic" | "addon" | "override"
        )
}

pub fn versions_share_scheme(a: &str, b: &str) -> bool {
    let a = a.trim().trim_start_matches(['v', 'V']);
    let b = b.trim().trim_start_matches(['v', 'V']);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let a_hash = a.starts_with("sha256:");
    let b_hash = b.starts_with("sha256:");
    if a_hash != b_hash {
        return false;
    }
    if a_hash {
        return true;
    }
    a.contains('.') == b.contains('.')
}

/// Parses ISO-8601 (`YYYY-MM-DDTHH:MM:SSZ`) or YooAsset (`YYYY/MM/DD HH:MM:SS`) timestamps into a sortable UTC tuple.
pub fn parse_iso_timestamp_key(raw: &str) -> Option<(i32, u8, u8, u8, u8, u8)> {
    let s = raw.trim();
    if s.len() < 10 {
        return None;
    }
    let norm = s.replace(['/', 'T'], " ");
    let mut parts = norm.split_whitespace();
    let date_part = parts.next()?;
    let mut d_it = date_part.split('-');
    let year: i32 = d_it.next()?.parse().ok()?;
    let month: u8 = d_it.next()?.parse().ok()?;
    let day: u8 = d_it.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (hour, min, sec) = if let Some(time_raw) = parts.next() {
        let time_core = time_raw
            .trim_end_matches('Z')
            .split(['.', '+', '-'])
            .next()
            .unwrap_or(time_raw);
        let mut t_it = time_core.split(':');
        let h: u8 = t_it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let m: u8 = t_it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        let sc: u8 = t_it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
        (h.min(23), m.min(59), sc.min(59))
    } else {
        (0, 0, 0)
    };
    Some((year, month, day, hour, min, sec))
}

/// Timestamp-aware remote update comparison that handles 8-digit hotfix vs 7-digit mainline builds safely.
pub fn is_remote_update_available(
    remote_ver: &str,
    remote_build_time: Option<&str>,
    local_ver: &str,
    local_build_time: Option<&str>,
) -> bool {
    let r = remote_ver.trim().trim_start_matches(['v', 'V']);
    let l = local_ver.trim().trim_start_matches(['v', 'V']);
    if !is_valid_version_tag(r) || !is_valid_version_tag(l) || r.eq_ignore_ascii_case(l) {
        return false;
    }
    if !versions_share_scheme(r, l) {
        return false;
    }
    if let (Some(rt), Some(lt)) = (
        remote_build_time.and_then(parse_iso_timestamp_key),
        local_build_time.and_then(parse_iso_timestamp_key),
    ) {
        return rt > lt;
    }
    if r.starts_with("sha256:") {
        return false;
    }
    is_remote_newer(r, l)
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

fn upsert_safety_check(checks: &mut Vec<SafetyCheck>, title: &str, detail: String, status: CheckStatus) {
    if let Some(existing) = checks.iter_mut().find(|c| c.title == title) {
        existing.detail = detail;
        existing.status = status;
    } else {
        checks.push(SafetyCheck {
            title: title.into(),
            detail,
            status,
        });
    }
}

/// Single Source of Truth report evaluator shared by `fast_local_report`, `inspect_game_state_with_probes`,
/// and post-probe GUI refreshes. Never falls back to stale `backup_manifest` versions as live game version.
pub fn finalize_report_state(
    profile: &GameInstance,
    report: &mut PreLaunchReport,
    backup_manifest: Option<&backup_service::BackupManifest>,
    probed_opt: Option<&LocalProbeResult>,
    remote_opt: Option<&RemoteProbeResult>,
) {
    finalize_report_state_inner(profile, report, backup_manifest, probed_opt, remote_opt);
}

fn finalize_report_state_inner(
    profile: &GameInstance,
    report: &mut PreLaunchReport,
    backup_manifest: Option<&backup_service::BackupManifest>,
    probed_opt: Option<&LocalProbeResult>,
    remote_opt: Option<&RemoteProbeResult>,
) {
    let eff_client = probed_opt
        .and_then(|p| p.client_version.as_deref())
        .or(report.client_version.as_deref())
        .or(profile.detected_client_version.as_deref())
        .map(str::trim)
        .filter(|v| is_valid_version_tag(v))
        .map(str::to_string);
    report.client_version = eff_client.clone();

    let live_base = probed_opt
        .and_then(|p| p.game_version.as_deref())
        .filter(|v| is_valid_version_tag(v))
        .or_else(|| profile.detected_game_version.as_deref().filter(|v| is_valid_version_tag(v)))
        .or_else(|| {
            if !profile.is_addon_driver() {
                eff_client.as_deref().filter(|v| is_valid_version_tag(v))
            } else {
                None
            }
        })
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "-".into());

    let live_stream = probed_opt
        .and_then(|p| p.stream_version.as_deref())
        .filter(|v| is_valid_version_tag(v))
        .or_else(|| profile.detected_stream_version.as_deref().filter(|v| is_valid_version_tag(v)))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| live_base.clone());

    let local_build_time = probed_opt
        .and_then(|p| p.build_time.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            profile
                .detected_game_build_time
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });

    report.live_base_version = live_base.clone();
    report.live_stream_version = live_stream.clone();

    let mut interrupted = false;
    if profile.uses_root_override_backup() {
        if let Some(mf) = backup_manifest {
            report.backup_file_count = mf.files.len();
            report.patched_file_count = mf.files.iter().filter(|f| f.patched_sha256.is_some()).count();
            report.is_patched = mf.commit_started || report.patched_file_count > 0;
            interrupted = backup_service::is_interrupted_commit(mf);
            report.patched_lang = if report.is_patched {
                mf.active_lang
                    .clone()
                    .or_else(|| profile.active_lang.clone())
                    .or_else(|| Some(profile.target_lang.clone()))
            } else {
                None
            };
            report.backup_base_version = Some(mf.raw_base_version.trim().to_string()).filter(|v| !v.is_empty());
            report.backup_stream_version = Some(mf.raw_streaming_version.trim().to_string()).filter(|v| !v.is_empty());
        } else {
            report.backup_file_count = 0;
            report.patched_file_count = 0;
            report.is_patched = false;
            report.patched_lang = None;
            report.backup_base_version = None;
            report.backup_stream_version = None;
        }
    } else {
        report.backup_file_count = 0;
        report.patched_file_count = 0;
        report.is_patched = false;
        report.patched_lang = None;
        report.backup_base_version = None;
        report.backup_stream_version = None;
    }

    let mut staged_local_update = false;
    report.stale_backup_mismatch = if report.is_patched {
        if let Some(mf) = backup_manifest {
            let base_mismatch = is_valid_version_tag(&live_base)
                && is_valid_version_tag(&mf.raw_base_version)
                && versions_share_scheme(&live_base, &mf.raw_base_version)
                && !live_base.eq_ignore_ascii_case(mf.raw_base_version.trim());
            let stream_mismatch = is_valid_version_tag(&live_stream)
                && is_valid_version_tag(&mf.raw_streaming_version)
                && versions_share_scheme(&live_stream, &mf.raw_streaming_version)
                && !live_stream.eq_ignore_ascii_case(mf.raw_streaming_version.trim());
            if base_mismatch || stream_mismatch {
                let intact_on_disk = report
                    .data_dir
                    .as_deref()
                    .is_some_and(|ddir| backup_service::all_tracked_files_intact_on_disk(ddir, mf));
                if intact_on_disk {
                    if !backup_service::manifest_tracks_live_build(mf, &live_base, &live_stream) {
                        staged_local_update = true;
                    }
                    false
                } else {
                    true
                }
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    let (eff_remote_ver, eff_remote_time): (Option<&str>, Option<&str>) = if let Some(rem) = remote_opt {
        (
            is_valid_version_tag(&rem.version).then_some(rem.version.trim()),
            rem.build_time.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        )
    } else if profile.has_remote_version_check() {
        let cached_ver = profile
            .detected_remote_version
            .as_deref()
            .map(str::trim)
            .filter(|v| is_valid_version_tag(v));
        let cached_time = profile
            .detected_remote_build_time
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        (cached_ver, cached_time)
    } else {
        (None, None)
    };
    report.remote_version = eff_remote_ver.map(str::to_string);
    report.remote_update_available = eff_remote_ver
        .is_some_and(|rv| is_remote_update_available(rv, eff_remote_time, &live_base, local_build_time));

    report.warnings.retain(|w| {
        !w.starts_with("Game updated while patched")
            && !w.starts_with("Game update detected (Backup ")
            && !w.starts_with("Game update detected (Remote")
            && !w.starts_with("Game update available (Server")
            && !w.starts_with("Interrupted patch detected")
    });

    let has_game = report.game_dir.is_some() && report.data_dir.is_some();
    let direct_mode = profile.effective_launch_mode() == "game";
    let has_launch_target = if direct_mode {
        report.game_exe.as_ref().is_some_and(|p| p.is_file())
            || (profile.is_launcher_only() && report.launcher_exe.as_ref().is_some_and(|p| p.is_file()))
    } else {
        report.launcher_exe.as_ref().is_some_and(|p| p.is_file())
            || (profile.is_launcher_only() && report.game_exe.as_ref().is_some_and(|p| p.is_file()))
    };

    if has_game {
        let ver_detail = if is_valid_version_tag(&live_base) {
            let mut parts = vec![format!("Local Build: {live_base}")];
            if is_valid_version_tag(&live_stream) && !live_stream.eq_ignore_ascii_case(&live_base) {
                parts.push(format!("Stream: {live_stream}"));
            }
            if let Some(ref cv) = eff_client {
                if !cv.eq_ignore_ascii_case(&live_base) {
                    parts.push(format!("Client: {cv}"));
                }
            }
            if let Some(bt) = local_build_time {
                parts.push(format!("Updated: {bt}"));
            }
            parts.join(" · ")
        } else {
            "Not detected yet (run Check Version in Settings)".into()
        };
        upsert_safety_check(&mut report.checks, "Game Version", ver_detail, CheckStatus::Pass);
        upsert_safety_check(
            &mut report.checks,
            "Game Update Check",
            match (&report.remote_version, report.remote_update_available, report.stale_backup_mismatch, staged_local_update) {
                (_, _, true, _) => format!(
                    "Local game updated (Backup {} -> Live {live_base})",
                    report.backup_base_version.as_deref().unwrap_or("-")
                ),
                (_, _, false, true) => format!(
                    "Pending game update detected (Backup {} -> Live {live_base}) — restore before updating",
                    report.backup_base_version.as_deref().unwrap_or("-")
                ),
                (Some(rv), true, false, false) => format!("New version {rv} available (local {live_base})"),
                (Some(rv), false, false, false) => format!("Up to date (Server {rv})"),
                (None, _, false, false) => if profile.has_remote_version_check() {
                    "Configured (click Check Game Version to query server)".into()
                } else {
                    "Local client detection active (Offline / Local-only)".into()
                },
            },
            if report.remote_update_available || report.stale_backup_mismatch || staged_local_update {
                CheckStatus::Warn
            } else {
                CheckStatus::Pass
            },
        );
        if profile.uses_root_override_backup() {
            let active_tag = report
                .patched_lang
                .as_deref()
                .unwrap_or(&profile.target_lang)
                .to_uppercase();
            let src_tag = profile.source_lang.to_uppercase();
            let (p_status, p_detail) = if report.stale_backup_mismatch {
                (CheckStatus::Warn, format!("Stale backup ({}) — discard required", report.backup_base_version.as_deref().unwrap_or("-")))
            } else if interrupted {
                (CheckStatus::Warn, "Interrupted patch — restore required".into())
            } else if report.is_patched {
                (CheckStatus::Pass, format!("PATCHED · {active_tag} ({} files)", report.patched_file_count))
            } else {
                (CheckStatus::Pass, format!("ORIGINAL · {src_tag}"))
            };
            upsert_safety_check(&mut report.checks, "Patch Status", p_detail, p_status);
        }
    }

    let idle = !report.game_running && !report.launcher_running;
    if !has_game {
        report.health = HealthLevel::ActionRequired;
        report.headline = "Game folder not set".into();
        report.recommendation = "Select the game folder in Settings or import an Instance config.".into();
        report.can_launch_safely = false;
        report.can_apply_patch = false;
        report.can_restore = false;
    } else if report.stale_backup_mismatch {
        report.warnings.push(format!(
            "Game updated while patched (Backup {} != Live {live_base}). Verify/Repair in Official Launcher, then discard the stale backup in Backup tab.",
            report.backup_base_version.as_deref().unwrap_or("-")
        ));
        report.health = HealthLevel::UpdateDetected;
        report.headline = "Game update detected (Version Mismatch)".into();
        report.recommendation = "Verify/Repair in Official Launcher, then discard the stale backup in Backup tab.".into();
        report.can_launch_safely = false;
        report.can_apply_patch = false;
        report.can_restore = false;
    } else if interrupted {
        report.warnings.push("Interrupted patch detected. Restore original files before continuing.".into());
        report.health = HealthLevel::ActionRequired;
        report.headline = "Interrupted patch detected".into();
        report.recommendation = "Restore original files before launching.".into();
        report.can_launch_safely = false;
        report.can_apply_patch = false;
        report.can_restore = profile.uses_root_override_backup() && report.backup_file_count > 0 && idle;
    } else if (staged_local_update || report.remote_update_available) && report.is_patched {
        if staged_local_update {
            report.warnings.push(format!(
                "Game update detected (Backup {} -> Live {live_base}) while patched. All tracked files are intact — restore original files before updating.",
                report.backup_base_version.as_deref().unwrap_or("-")
            ));
            report.headline = "Game update detected while patched".into();
        } else {
            report.warnings.push(format!(
                "Game update detected (Remote {} > Local {live_base}) while patched. Restore before updating.",
                report.remote_version.as_deref().unwrap_or("?")
            ));
            report.headline = "Remote update detected while patched".into();
        }
        report.health = HealthLevel::UpdateDetected;
        report.recommendation = "Use Restore & Update to restore original files before running Official Launcher.".into();
        report.can_launch_safely = false;
        report.can_apply_patch = false;
        report.can_restore = profile.uses_root_override_backup() && report.backup_file_count > 0 && idle;
    } else if report.remote_update_available {
        report.warnings.push(format!(
            "Game update available (Server {} > Local {live_base}). Update via Official Launcher before patching.",
            report.remote_version.as_deref().unwrap_or("?")
        ));
        report.health = HealthLevel::UpdateDetected;
        report.headline = "Remote game update available".into();
        report.recommendation = "Update via Official Launcher before patching.".into();
        report.can_launch_safely = has_launch_target && idle;
        report.can_apply_patch = profile.supports_patching() && !report.is_patched && idle;
        report.can_restore = false;
    } else if report.is_patched {
        let active_tag = report
            .patched_lang
            .as_deref()
            .unwrap_or(&profile.target_lang)
            .to_uppercase();
        let mode_lbl = if profile.is_addon_driver() { "External Patcher" } else { "File Override" };
        report.health = HealthLevel::SafePatched;
        report.headline = format!("PATCHED · {active_tag}");
        report.recommendation = format!("{mode_lbl} active ({} files) · Ready to launch", report.patched_file_count);
        report.can_launch_safely = has_launch_target && idle;
        report.can_apply_patch = false;
        report.can_restore = profile.uses_root_override_backup() && report.backup_file_count > 0 && idle;
    } else {
        report.health = HealthLevel::SafeOriginal;
        report.headline = format!("Ready ({})", profile.display_name);
        report.recommendation = "Ready to launch".into();
        report.can_launch_safely = has_launch_target && idle;
        report.can_apply_patch = profile.supports_patching() && idle;
        report.can_restore = false;
    }
}

#[allow(clippy::too_many_arguments)]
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
    inspect_game_state_with_probe(profile, game_dir_override, launcher_override, backup_dir, false, None, &mut |_, _| {})
}

pub fn inspect_game_state_with_progress(
    profile: &GameInstance,
    game_dir_override: Option<&Path>,
    launcher_override: Option<&Path>,
    backup_dir: &Path,
    check_remote: bool,
    on_progress: &mut dyn FnMut(f32, &str),
) -> PreLaunchReport {
    inspect_game_state_with_probe(profile, game_dir_override, launcher_override, backup_dir, check_remote, None, on_progress)
}

#[allow(clippy::too_many_arguments)]
pub fn inspect_game_state_with_probe(
    profile: &GameInstance,
    game_dir_override: Option<&Path>,
    launcher_override: Option<&Path>,
    backup_dir: &Path,
    check_remote: bool,
    probed_opt: Option<&LocalProbeResult>,
    on_progress: &mut dyn FnMut(f32, &str),
) -> PreLaunchReport {
    let remote_probe = if check_remote && !profile.is_launcher_only() {
        on_progress(0.70, "Checking remote game version...");
        let gdir = game_dir_override
            .map(Path::to_path_buf)
            .or_else(|| profile.saved_game_dir());
        version_probe::probe_remote_game_version_with_context(profile, gdir.as_deref(), probed_opt)
    } else {
        None
    };
    inspect_game_state_with_probes(
        profile,
        game_dir_override,
        launcher_override,
        backup_dir,
        probed_opt,
        remote_probe.as_ref(),
        on_progress,
    )
}

/// Full local inspection using pre-computed local/remote probes (performs zero extra remote HTTP requests).
#[allow(clippy::too_many_arguments)]
pub fn inspect_game_state_with_probes(
    profile: &GameInstance,
    game_dir_override: Option<&Path>,
    launcher_override: Option<&Path>,
    backup_dir: &Path,
    probed_opt: Option<&LocalProbeResult>,
    remote_opt: Option<&RemoteProbeResult>,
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
    let client_version = probed_opt
        .and_then(|p| p.client_version.clone())
        .or_else(|| game_dir.as_ref().and_then(|g| read_client_version(profile, g)));

    let direct_mode = profile.effective_launch_mode() == "game";
    let shortcut_fallback_exe = if profile.is_launcher_only() {
        if direct_mode { launcher_exe.as_ref() } else { game_exe.as_ref() }
    } else {
        None
    }
    .filter(|p| p.is_file());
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
        (Some(_), Some(_), _, _) if shortcut_fallback_exe.is_some() => {
            let fname = shortcut_fallback_exe
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            checks.push(SafetyCheck {
                title: "Game & Launch Target".into(),
                detail: format!("Shortcut: {fname}"),
                status: CheckStatus::Pass,
            });
        }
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

    let mf = if profile.uses_root_override_backup() {
        backup_service::load_manifest(backup_dir).ok()
    } else {
        None
    };

    let mut rep = empty_report(
        HealthLevel::SafeOriginal,
        String::new(),
        String::new(),
        game_dir, data_dir, game_exe, launcher_exe, client_version, game_running, launcher_running, checks, warnings,
    );
    finalize_report_state_inner(profile, &mut rep, mf.as_ref(), probed_opt, remote_opt);
    on_progress(1.0, "Scan complete.");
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

    #[test]
    fn finalize_report_state_computes_stale_backup_mismatch_and_timestamp_remote_updates() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_finalize_test_{ns}"));
        let gdir = root.join("game");
        fs::create_dir_all(&gdir).unwrap();
        let gexe = gdir.join("Demo.exe");
        fs::write(&gexe, b"MZ").unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "demo-addon".into();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("imugi-toolkit".into());
        inst.executable_name = "Demo.exe".into();
        inst.launch_mode = "game".into();
        inst.game_dir = Some(gdir.display().to_string());
        inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://example.invalid/version.json".into()),
            ..Default::default()
        });
        inst.detected_remote_version = Some("3540000".into());
        inst.detected_remote_build_time = Some("2026-12-20T12:00:00Z".into());

        let mf = backup_service::BackupManifest {
            data_dir: gdir.display().to_string(),
            raw_base_version: "3299062".into(),
            raw_streaming_version: "3299062".into(),
            commit_started: true,
            active_lang: Some("th".into()),
            files: vec![backup_service::BackupFileRecord {
                relative_path: "a.r".into(),
                original_size: 8,
                original_sha256: "a".repeat(64),
                original_crc32: None,
                patched_sha256: Some("b".repeat(64)),
            }],
        };

        // 1. Without probe/detected version, live_base_version MUST stay "-" (never stale backup "3299062")
        let mut rep = empty_report(
            HealthLevel::SafeOriginal, String::new(), String::new(),
            Some(gdir.clone()), Some(gdir.clone()), Some(gexe.clone()), None, None,
            false, false, Vec::new(), Vec::new(),
        );
        finalize_report_state(&inst, &mut rep, Some(&mf), None, None);
        assert_eq!(rep.live_base_version, "-");
        assert_eq!(rep.backup_base_version.as_deref(), Some("3299062"));
        assert!(!rep.stale_backup_mismatch);

        // 2. With live probed 35381908 (older than catalog 7-digit 3540000 by build_time!),
        //    both stale_backup_mismatch AND timestamp-aware remote_update_available trigger accurately!
        let probe = LocalProbeResult {
            game_version: Some("35381908".into()),
            stream_version: Some("35381908".into()),
            client_version: Some("1.0.2".into()),
            build_time: Some("2026-12-17T23:34:23Z".into()),
            source_label: "addon".into(),
            suggested_rule: None,
        };
        finalize_report_state(&inst, &mut rep, Some(&mf), Some(&probe), None);
        assert_eq!(rep.live_base_version, "35381908");
        assert!(rep.stale_backup_mismatch);
        assert!(rep.remote_update_available, "7-digit 3540000 with newer timestamp must beat 8-digit 35381908");
        assert_eq!(rep.health, HealthLevel::UpdateDetected);
        assert!(!rep.can_launch_safely);
        assert!(!rep.can_restore);
        assert!(!rep.can_apply_patch);

        // 3. Reverse check: newer 7-digit local (3540000 @ Dec 20) vs older 8-digit remote (35381908 @ Dec 17) -> NOT update available
        assert!(!is_remote_update_available(
            "35381908",
            Some("2026-12-17T23:34:23Z"),
            "3540000",
            Some("2026-12-20T12:00:00Z"),
        ));
        assert!(is_remote_update_available(
            "3540000",
            Some("2026-12-20T12:00:00Z"),
            "35381908",
            Some("2026-12-17T23:34:23Z"),
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn finalize_and_inspect_honor_manifest_tracks_live_build_and_unpatched_remote_advisory() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_rc2_launcher_{ns}"));
        let gdir = root.join("game");
        let bdir = root.join("backup");
        let rel_mf = "Demo_Data/.res/raw_base_package/ManifestFiles/0release_raw_base_package_35381908.bytes";
        fs::create_dir_all(gdir.join("Demo_Data/.res/raw_base_package/ManifestFiles")).unwrap();
        let gexe = gdir.join("Demo.exe");
        fs::write(&gexe, b"MZ").unwrap();
        fs::write(gdir.join(rel_mf), b"ORIG").unwrap();

        let mut mf = backup_service::create_backup(&gdir, &bdir, &[rel_mf.into()], "3538223", "3538223").unwrap();
        fs::write(gdir.join(rel_mf), b"PATCHED").unwrap();
        mf.commit_started = true;
        mf.files[0].patched_sha256 = Some(backup_service::file_sha256_hex(&gdir.join(rel_mf)).unwrap());
        backup_service::save_manifest(&bdir, &mf).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "demo-rc2".into();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("imugi-toolkit".into());
        inst.executable_name = "Demo.exe".into();
        inst.data_dir_name = "Demo_Data".into();
        inst.launch_mode = "game".into();
        inst.game_dir = Some(gdir.display().to_string());

        let local = LocalProbeResult {
            game_version: Some("35381908".into()),
            stream_version: Some("35381908".into()),
            source_label: "yooasset_manifest".into(),
            ..Default::default()
        };
        let same_rem = RemoteProbeResult {
            version: "35381908".into(),
            build_time: None,
            source_label: "client_log".into(),
        };

        // Tracked manifest + clean patched disk file => NOT stale, SafePatched, can_restore=true
        let rep = inspect_game_state_with_probes(&inst, Some(&gdir), None, &bdir, Some(&local), Some(&same_rem), &mut |_, _| {});
        assert!(!rep.stale_backup_mismatch);
        assert_eq!(rep.health, HealthLevel::SafePatched);
        assert!(rep.can_restore && rep.can_launch_safely);

        // Server > Local while unpatched => UpdateDetected, can_launch_safely=true, advisory warning present
        let newer_rem = RemoteProbeResult {
            version: "35390000".into(),
            build_time: None,
            source_label: "client_log".into(),
        };
        let mut unpatched_rep = empty_report(
            HealthLevel::SafeOriginal, String::new(), String::new(),
            Some(gdir.clone()), Some(gdir.clone()), Some(gexe.clone()), None, None,
            false, false, Vec::new(), Vec::new(),
        );
        finalize_report_state(&inst, &mut unpatched_rep, None, Some(&local), Some(&newer_rem));
        assert!(unpatched_rep.remote_update_available);
        assert_eq!(unpatched_rep.health, HealthLevel::UpdateDetected);
        assert!(unpatched_rep.can_launch_safely);
        assert!(unpatched_rep.warnings.iter().any(|w| w.contains("Official Launcher before patching")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_local_manifest_bump_allows_restore_and_overwritten_file_blocks_restore() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_staged_upd_{ns}"));
        let gdir = root.join("game");
        let bdir = root.join("backup");
        fs::create_dir_all(&gdir).unwrap();
        let gexe = gdir.join("Demo.exe");
        let lexe = gdir.join("Launcher.exe");
        fs::write(&gexe, b"MZ").unwrap();
        fs::write(&lexe, b"MZ").unwrap();
        fs::write(gdir.join("bundle.r"), b"ORIG-35381908").unwrap();

        let mut mf = backup_service::create_backup(&gdir, &bdir, &["bundle.r".into()], "35381908", "35381908").unwrap();
        fs::write(gdir.join("bundle.r"), b"PATCHED-35381908").unwrap();
        mf.commit_started = true;
        mf.active_lang = Some("th".into());
        mf.files[0].patched_sha256 = Some(backup_service::file_sha256_hex(&gdir.join("bundle.r")).unwrap());
        backup_service::save_manifest(&bdir, &mf).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "demo-staged".into();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("imugi-toolkit".into());
        inst.executable_name = "Demo.exe".into();
        inst.launcher_exe = Some(lexe.display().to_string());
        inst.game_dir = Some(gdir.display().to_string());

        let staged_probe = LocalProbeResult {
            game_version: Some("35620693".into()),
            stream_version: Some("35620693".into()),
            source_label: "yooasset_manifest".into(),
            ..Default::default()
        };

        // Case (a): Staged manifest bumped live build to 35620693 while tracked file still matches patched_sha256
        let rep = inspect_game_state_with_probes(&inst, Some(&gdir), Some(&lexe), &bdir, Some(&staged_probe), None, &mut |_, _| {});
        assert!(!rep.stale_backup_mismatch, "intact tracked files must NOT flag stale_backup_mismatch");
        assert_eq!(rep.health, HealthLevel::UpdateDetected);
        assert!(rep.can_restore, "Restore must stay enabled when all tracked files are intact");
        assert!(!rep.can_launch_safely, "Direct launch should stay paused until restored");

        // Case (b): Live build bumped AND tracked file overwritten on disk -> stale_backup_mismatch, Restore blocked
        fs::write(gdir.join("bundle.r"), b"OFFICIAL-35620693").unwrap();
        let rep_overwritten = inspect_game_state_with_probes(&inst, Some(&gdir), Some(&lexe), &bdir, Some(&staged_probe), None, &mut |_, _| {});
        assert!(rep_overwritten.stale_backup_mismatch, "overwritten tracked file must flag stale_backup_mismatch");
        assert_eq!(rep_overwritten.health, HealthLevel::UpdateDetected);
        assert!(!rep_overwritten.can_restore, "Restore must be blocked when a tracked file was overwritten");
        assert!(!rep_overwritten.can_launch_safely);

        let _ = fs::remove_dir_all(&root);
    }
}
