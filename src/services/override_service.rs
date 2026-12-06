//! Tier 2 (In Development / Experimental): Engine-agnostic `file_override` driver.
//! Supports both:
//! - Replace mode (backs up existing target file with SHA-256 before atomic replace)
//! - Drop-in mode (e.g. Unreal `Content/Paks/~mods/*_P.pak` where no original existed -> cleanly deleted on Restore)

use crate::instance::GameInstance;
use crate::services::backup_service::{self, BackupFileRecord, BackupManifest, DROPIN_SENTINEL};
use std::fs;
use std::path::{Path, PathBuf};

fn collect_override_files(base: &Path, cur: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    if backup_service::is_symlink_or_reparse(cur) {
        return Err(format!("Blocked symlink/junction in override payload: {}", cur.display()));
    }
    let rd = fs::read_dir(cur).map_err(|e| format!("Read override dir {}: {e}", cur.display()))?;
    for ent in rd.flatten() {
        let p = ent.path();
        if backup_service::is_symlink_or_reparse(&p) {
            return Err(format!("Blocked symlink/junction in override payload: {}", p.display()));
        }
        let Ok(ft) = ent.file_type() else { continue; };
        if ft.is_dir() {
            collect_override_files(base, &p, out)?;
        } else if ft.is_file() {
            let rel = p.strip_prefix(base).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            if !crate::services::instance_service::is_allowed_pack_ext(&p) {
                return Err(format!("Blocked disallowed file type in override payload: {rel}"));
            }
            out.push((rel, p));
        }
    }
    Ok(())
}

/// Applies all files under `<pack_root>/override/` (or `<pack_root>/files/`) into `game_dir`
/// with atomic SHA-256 backup and crash-safe manifest recording.
pub fn run_file_override_patch(
    inst: &GameInstance,
    pack_root: &Path,
    game_dir: &Path,
    backup_dir: &Path,
    lang_code: &str,
    on_log: &mut dyn FnMut(f32, &str),
) -> Result<usize, String> {
    let src_root = ["override", "files"].into_iter()
        .map(|sub| pack_root.join(sub))
        .find(|p| p.is_dir())
        .ok_or_else(|| format!("No override/ or files/ payload found in {}", pack_root.display()))?;
    run_override_dir_patch(inst, &src_root, game_dir, backup_dir, lang_code, "override", "override", on_log)
}

fn is_blocked_override_target(p: &Path) -> bool {
    let raw = p.to_string_lossy();
    if raw.trim().is_empty() || raw.contains('\0') || crate::services::security::is_unc_or_device_path(&raw) {
        return true;
    }
    if !p.is_absolute() || p.parent().is_none() || p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return true;
    }
    let norm = raw
        .trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches("//?/")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    const FORBIDDEN: &[&str] = &["\\windows", "\\system32", "\\syswow64", "\\programdata"];
    FORBIDDEN.iter().any(|f| norm.ends_with(f) || norm.contains(&format!("{f}\\")))
}

fn validate_override_target_root(target_root: &Path) -> Result<(), String> {
    if is_blocked_override_target(target_root) {
        return Err(format!("Blocked unsafe override target directory: {}", target_root.display()));
    }
    if let Ok(canon) = fs::canonicalize(target_root) {
        if is_blocked_override_target(&canon) {
            return Err(format!("Blocked unsafe override target directory: {}", target_root.display()));
        }
    }
    Ok(())
}

/// Applies every file inside `src_root` directly onto `target_root` with SHA-256 backup, drop-in tracking,
/// explicit version tags (for exact restore and game update checks), and atomic rollback.
#[allow(clippy::too_many_arguments)]
pub fn run_override_dir_patch(
    inst: &GameInstance,
    src_root: &Path,
    target_root: &Path,
    backup_dir: &Path,
    lang_code: &str,
    raw_base_version: &str,
    raw_streaming_version: &str,
    on_log: &mut dyn FnMut(f32, &str),
) -> Result<usize, String> {
    validate_override_target_root(target_root)?;
    let game_exe_path = inst.resolve_game_exe(inst.saved_game_dir().as_deref());
    backup_service::assert_instance_processes_closed(
        &inst.tracked_game_exe_name(),
        game_exe_path.as_deref(),
        &inst.tracked_launcher_exe_name(),
        inst.saved_launcher_exe().as_deref(),
    )?;
    if backup_dir.join(backup_service::MANIFEST_NAME).exists() {
        let existing = backup_service::load_manifest(backup_dir)
            .map_err(|e| format!("Refusing to patch: existing backup manifest is unreadable ({e})"))?;
        if existing.commit_started || existing.files.iter().any(|f| f.patched_sha256.is_some()) {
            return Err("Backup contains an active patch. Restore original files first!".into());
        }
    }
    if !src_root.is_dir() {
        return Err(format!("Override payload directory not found: {}", src_root.display()));
    }

    let mut files = Vec::new();
    collect_override_files(src_root, src_root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        return Err("Override payload folder is empty".into());
    }

    on_log(0.25, &format!("Backing up {} target path(s)...", files.len()));
    let mut records = Vec::with_capacity(files.len());
    for (rel, _) in &files {
        let live = backup_service::safe_child_path(target_root, rel)?;
        backup_service::reject_symlink_or_reparse_in_tree(target_root, &live)?;
        if live.is_file() {
            let (sha, sz) = backup_service::store_backup_blob(backup_dir, &live)?;
            records.push(BackupFileRecord { relative_path: rel.clone(), original_size: sz, original_sha256: sha, original_crc32: None, patched_sha256: None });
        } else {
            records.push(BackupFileRecord { relative_path: rel.clone(), original_size: 0, original_sha256: DROPIN_SENTINEL.into(), original_crc32: None, patched_sha256: None });
        }
    }

    let mut mf = BackupManifest {
        data_dir: target_root.display().to_string(),
        raw_base_version: raw_base_version.to_string(),
        raw_streaming_version: raw_streaming_version.to_string(),
        commit_started: true,
        active_lang: Some(lang_code.to_string()),
        files: records,
    };
    backup_service::save_manifest(backup_dir, &mf)?;

    on_log(0.65, &format!("Applying {} override file(s)...", files.len()));
    for (idx, (rel, src)) in files.iter().enumerate() {
        let live = backup_service::safe_child_path(target_root, rel)?;
        backup_service::reject_symlink_or_reparse_in_tree(target_root, &live)?;
        let step_res = backup_service::atomic_replace_from_file(src, &live)
            .and_then(|_| backup_service::file_sha256_hex(&live));
        match step_res {
            Ok(patched_sha) => {
                mf.files[idx].patched_sha256 = Some(patched_sha);
            }
            Err(e) => {
                return match backup_service::run_restore(target_root, backup_dir, false, None, None, true) {
                    Ok(()) => Err(format!("Override commit failed on {rel} ({e}); rolled back")),
                    Err(re) => Err(format!("Override commit failed on {rel} ({e}); rollback failed ({re})")),
                };
            }
        }
    }
    backup_service::save_manifest(backup_dir, &mf)?;
    on_log(1.0, "Override patch complete");
    Ok(files.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn file_override_replace_and_dropin_restore_roundtrip() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_override_test_{ns}"));
        let game = root.join("game");
        let pack = root.join("pack_src");
        let bdir = root.join("backup");
        fs::create_dir_all(game.join("data")).unwrap();
        fs::write(game.join("data/strings.json"), b"{\"hello\":\"JP\"}").unwrap();
        fs::create_dir_all(pack.join("override/data")).unwrap();
        fs::create_dir_all(pack.join("override/Content/Paks/~mods")).unwrap();
        fs::write(pack.join("override/data/strings.json"), b"{\"hello\":\"TH\"}").unwrap();
        fs::write(pack.join("override/Content/Paks/~mods/Thai_P.pak"), b"FAKE-UE-PAK").unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "file_override".into();
        inst.executable_name = "NoSuchGameProcess.exe".into();
        inst.launcher_exe_name = String::new();
        assert!(inst.validate().is_ok() && inst.is_file_override());

        let n = run_file_override_patch(&inst, &pack, &game, &bdir, "th", &mut |_, _| {}).unwrap();
        assert_eq!(n, 2);
        assert_eq!(fs::read(game.join("data/strings.json")).unwrap(), b"{\"hello\":\"TH\"}");
        assert!(game.join("Content/Paks/~mods/Thai_P.pak").is_file());
        let (ok, tot) = backup_service::verify_backup_dir(&bdir).unwrap();
        assert_eq!((ok, tot), (2, 2));

        backup_service::run_restore(&game, &bdir, false, None, None, true).unwrap();
        assert_eq!(fs::read(game.join("data/strings.json")).unwrap(), b"{\"hello\":\"JP\"}");
        assert!(!game.join("Content/Paks/~mods/Thai_P.pak").exists(), "drop-in _P.pak must be removed on restore");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn override_patch_blocks_unc_drive_root_and_system_targets() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_override_block_{ns}"));
        let src = root.join("src");
        let bdir = root.join("backup");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("strings.json"), b"{}").unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "file_override".into();
        inst.executable_name = "NoSuchGameProcess.exe".into();
        inst.launcher_exe_name = String::new();

        for bad in [
            r"\\attacker.tld\share\game",
            r"\\?\UNC\attacker.tld\share\game",
            r"\\.\PhysicalDrive0",
            r"C:\",
            "C:/",
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Windows\SysWOW64",
            r"C:\ProgramData\MyGame",
            r"D:\Games\..\Windows",
            r"relative\dir",
            "Windows",
        ] {
            let err = run_override_dir_patch(
                &inst,
                &src,
                Path::new(bad),
                &bdir,
                "th",
                "1",
                "1",
                &mut |_, _| {},
            )
            .unwrap_err();
            assert!(err.contains("Blocked unsafe override target"), "expected block for {bad}, got: {err}");
            assert!(!bdir.exists(), "must abort before creating backup dir for {bad}");
        }

        // Program Files game installs remain allowed by target_root validation.
        assert!(validate_override_target_root(Path::new(r"C:\Program Files (x86)\Steam\steamapps\common\SampleGame")).is_ok());

        let _ = fs::remove_dir_all(&root);
    }
}
