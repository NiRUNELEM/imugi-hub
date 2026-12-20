#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod gui;
mod i18n;
mod instance;
mod services;

use crate::services::{backup_service, launcher_service};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

fn main() {
    let args: Vec<String> = env::args().collect();
    // Default (no args), explicit "gui", or Rune headless flags (--snap / --scene / --theme / --size) launch Rune GUI
    if args.len() == 1
        || args[1] == "gui"
        || matches!(
            args[1].as_str(),
            "--snap" | "--scene" | "--theme" | "--size" | "--list-scenes" | "--dump-tree"
        )
    {
        gui::run_gui();
        return;
    }
    #[cfg(all(windows, not(debug_assertions)))]
    {
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> i32;
        }
        unsafe {
            let _ = AttachConsole(u32::MAX);
        }
    }
    let cmd = args[1].as_str();

    let mut profile_sel: Option<String> = None;
    let mut game_dir_arg: Option<PathBuf> = None;
    let mut launcher_arg: Option<PathBuf> = None;
    let mut out_path = PathBuf::from(r"data\output.zip");
    let mut backup_dir_arg: Option<PathBuf> = None;
    let mut in_path = PathBuf::from(r"data\input.bin");
    let mut lang_arg: Option<String> = None;
    let mut url_arg: Option<String> = None;
    let mut author_arg: Option<String> = None;
    let mut ver_arg: Option<String> = None;
    let mut game_ver_arg = String::new();
    let mut id_arg: Option<String> = None;
    let mut name_arg: Option<String> = None;
    let mut srv_arg: Option<String> = None;
    let mut pack_arg: Option<String> = None;
    let mut key_arg: Option<PathBuf> = None;
    let mut data_dir_arg: Option<PathBuf> = None;
    let mut clean_backup = false;
    let mut force_restore = false;
    let mut check_remote = false;

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--profile" if i + 1 < args.len() => { profile_sel = Some(args[i + 1].clone()); i += 2; }
            "--game-dir" if i + 1 < args.len() => { game_dir_arg = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--launcher" if i + 1 < args.len() => { launcher_arg = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--out" if i + 1 < args.len() => { out_path = PathBuf::from(&args[i + 1]); i += 2; }
            "--backup-dir" if i + 1 < args.len() => { backup_dir_arg = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--in" if i + 1 < args.len() => { in_path = PathBuf::from(&args[i + 1]); i += 2; }
            "--lang" if i + 1 < args.len() => { lang_arg = Some(args[i + 1].clone()); i += 2; }
            "--url" if i + 1 < args.len() => { url_arg = Some(args[i + 1].clone()); i += 2; }
            "--author" if i + 1 < args.len() => { author_arg = Some(args[i + 1].clone()); i += 2; }
            "--pack-version" if i + 1 < args.len() => { ver_arg = Some(args[i + 1].clone()); i += 2; }
            "--game-version" if i + 1 < args.len() => { game_ver_arg = args[i + 1].clone(); i += 2; }
            "--id" if i + 1 < args.len() => { id_arg = Some(args[i + 1].clone()); i += 2; }
            "--name" if i + 1 < args.len() => { name_arg = Some(args[i + 1].clone()); i += 2; }
            "--server" if i + 1 < args.len() => { srv_arg = Some(args[i + 1].clone()); i += 2; }
            "--pack" if i + 1 < args.len() => { pack_arg = Some(args[i + 1].clone()); i += 2; }
            "--key" if i + 1 < args.len() => { key_arg = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--data-dir" if i + 1 < args.len() => { data_dir_arg = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--clean" => { clean_backup = true; i += 1; }
            "--force" => { force_restore = true; i += 1; }
            "--remote" => { check_remote = true; i += 1; }
            other => {
                if cmd == "verify-addon" && i == 2 && !other.starts_with("--") {
                    in_path = PathBuf::from(other);
                    i += 1;
                } else {
                    eprintln!("Unknown argument: {other}");
                    process::exit(1);
                }
            }
        }
    }

    if cmd == "keygen" {
        let out_key = if args.iter().any(|a| a == "--out") {
            out_path.clone()
        } else {
            PathBuf::from("imugi-release-signing.key")
        };
        match services::security::generate_ed25519_keypair().and_then(|(sk, pk)| {
            backup_service::atomic_write_bytes(&out_key, format!("{sk}\n").as_bytes())?;
            Ok(pk)
        }) {
            Ok(pk) => {
                println!("Generated Ed25519 signing keypair:");
                println!("  Private key saved -> {} (KEEP OFFLINE, NEVER COMMIT TO GIT)", out_key.display());
                println!("  OFFICIAL_RELEASE_PUBKEY_HEX = \"{pk}\"");
            }
            Err(err) => {
                eprintln!("Error: {err}");
                process::exit(1);
            }
        }
        return;
    }
    if cmd == "verify-addon" {
        match services::addon_service::verify_addon_zip(&in_path) {
            Ok(mf) => {
                println!(
                    "OK: {} v{} ({}) [exe={}, bundle_sha256={}]",
                    mf.id, mf.version, mf.spec, mf.exe_rel, mf.bundle_sha256
                );
                return;
            }
            Err(err) => {
                eprintln!("Error: {err}");
                process::exit(1);
            }
        }
    }
    if cmd == "sign-addon" {
        let res = (|| -> Result<(), String> {
            let key_path = key_arg.as_deref().ok_or_else(|| "--key <private_key_file> required".to_string())?;
            let mf = services::addon_service::verify_addon_zip(&in_path)?;
            let ver = ver_arg.as_deref().unwrap_or(&mf.version);
            let bytes = fs::read(&in_path).map_err(|e| format!("Failed to read {}: {e}", in_path.display()))?;
            let sha = backup_service::sha256_hex(&bytes);
            let sk = fs::read_to_string(key_path).map_err(|e| format!("Failed to read key {}: {e}", key_path.display()))?;
            let sig_doc = services::security::sign_ed25519_release(sk.trim(), ver, &sha)?;
            let sig_path = PathBuf::from(format!("{}.sig", in_path.display()));
            backup_service::atomic_write_bytes(&sig_path, sig_doc.as_bytes())?;
            let fname = in_path.file_name().and_then(|n| n.to_str()).unwrap_or("addon.imugi-addon.zip");
            if let Some(dir) = in_path.parent() {
                backup_service::atomic_write_bytes(&dir.join("SHA256SUMS.txt"), format!("{sha}  {fname}\n").as_bytes())?;
            }
            println!("Signed add-on {} v{} ({})", mf.id, ver, in_path.display());
            println!("  SHA-256 -> {sha}");
            println!("  Signature -> {}", sig_path.display());
            Ok(())
        })();
        if let Err(err) = res {
            eprintln!("Error: {err}");
            process::exit(1);
        }
        return;
    }
    if cmd == "sign-release" {
        let res = (|| -> Result<(), String> {
            let key_path = key_arg.as_deref().ok_or_else(|| "--key <private_key_file> required".to_string())?;
            let ver = ver_arg.as_deref().unwrap_or(services::settings_service::APP_VERSION);
            let bytes = fs::read(&in_path).map_err(|e| format!("Failed to read {}: {e}", in_path.display()))?;
            services::security::validate_pe_x64_gui_exe(&bytes)?;
            let sha = backup_service::sha256_hex(&bytes);
            let sk = fs::read_to_string(key_path).map_err(|e| format!("Failed to read key {}: {e}", key_path.display()))?;
            let sig_doc = services::security::sign_ed25519_release(sk.trim(), ver, &sha)?;
            let sig_path = PathBuf::from(format!("{}.sig", in_path.display()));
            backup_service::atomic_write_bytes(&sig_path, sig_doc.as_bytes())?;
            let fname = in_path.file_name().and_then(|n| n.to_str()).unwrap_or("imugi-hub.exe");
            if let Some(dir) = in_path.parent() {
                backup_service::atomic_write_bytes(&dir.join("SHA256SUMS.txt"), format!("{sha}  {fname}\n").as_bytes())?;
            }
            println!("Signed {} (v{ver}, PE x64 GUI OK)", in_path.display());
            println!("  SHA-256 -> {sha}");
            println!("  Signature -> {}", sig_path.display());
            Ok(())
        })();
        if let Err(err) = res {
            eprintln!("Error: {err}");
            process::exit(1);
        }
        return;
    }

    let app_root = data_dir_arg.unwrap_or_else(instance::resolve_app_root);
    if cmd == "init-instance" {
        let res = if let Some(ref gd) = game_dir_arg {
            services::catalog_service::init_instance_from_folder(&app_root, gd, id_arg.as_deref(), name_arg.as_deref(), srv_arg.as_deref())
                .map(|(g, created, matched)| println!("Instance '{}' (exe={}, server={}, driver={}, created={}, catalog_match={})", g.id, g.executable_name, g.effective_server(), g.package_driver, created, matched))
        } else if let Some(ref rid) = id_arg {
            services::catalog_service::install_catalog_recipe(&app_root, rid)
                .map(|(g, created)| println!("Catalog instance '{}' (exe={}, server={}, created={})", g.id, g.executable_name, g.effective_server(), created))
        } else {
            Err("Specify --game-dir <path> or --id <catalog_recipe_id>".into())
        };
        if let Err(err) = res {
            eprintln!("Error: {err}");
            process::exit(1);
        }
        return;
    }
    if cmd == "import-zip" {
        if let Err(err) = services::instance_service::import_instance_file(&app_root, &in_path)
            .map(|inst| println!("Imported {} (v{}) -> instances/{}/", inst.display_name, inst.pack_version, inst.id))
        {
            eprintln!("Error: {err}");
            process::exit(1);
        }
        return;
    }
    if cmd == "import-pack" {
        let tgt = profile_sel.as_deref().and_then(|s| instance::resolve_profile(&app_root, Some(s)).ok());
        match services::package_store::install_package_from_file(&app_root, &in_path, tgt.as_ref(), None, author_arg.as_deref(), ver_arg.as_deref(), None) {
            Ok((pkg, new_g, msg)) => println!("{msg} [pack_id={}, target={}, binding={}, new_game={}]", pkg.id, pkg.target_instance_id, pkg.binding_mode, new_g.is_some()),
            Err(err) => {
                eprintln!("Blocked/Error: {err}");
                process::exit(1);
            }
        }
        return;
    }
    if cmd == "inspect-source" {
        let Some(ref u) = url_arg else {
            eprintln!("Error: --url <https://...|file://...> required");
            process::exit(1);
        };
        match services::instance_service::fetch_registry(u) {
            Ok(doc) => {
                println!("Source: {} (schema: {}, {} package(s))", doc.registry_name, doc.schema_version, doc.instances.len());
                for e in &doc.instances {
                    println!("  - {} [id={}] by {} | {} -> {} | Build {} | v{}", e.name, e.id, e.author, e.source_lang, e.target_lang, e.target_game_version, e.pack_version);
                }
            }
            Err(err) => {
                eprintln!("Error: {err}");
                process::exit(1);
            }
        }
        return;
    }
    if cmd == "probe-version" {
        let inst = match profile_sel.as_deref() {
            Some(sel) => match instance::resolve_profile(&app_root, Some(sel)) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("Instance error: {e}");
                    process::exit(1);
                }
            },
            None => instance::GameInstance::new_generic_template(),
        };
        let target_dir = game_dir_arg
            .clone()
            .or_else(|| inst.saved_game_dir())
            .or_else(|| inst.auto_detect_game_dir());
        let Some(gdir) = target_dir else {
            eprintln!("Error: --game-dir <dir> or configured --profile <id> required");
            process::exit(1);
        };
        let local = services::version_probe::probe_local_game_version(&inst, &gdir, None, &app_root);
        let remote = if check_remote {
            services::version_probe::probe_remote_game_version_with_context(&inst, Some(&gdir), Some(&local))
        } else {
            None
        };
        let payload = serde_json::json!({
            "game_dir": gdir.display().to_string(),
            "local": local,
            "remote": remote,
        });
        match serde_json::to_string_pretty(&payload) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("Error: {e}");
                process::exit(1);
            }
        }
        return;
    }
    let profile = match instance::resolve_profile(&app_root, profile_sel.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("Instance error: {e}");
            process::exit(1);
        }
    };
    let inst_root = instance::resolve_instance_root(&app_root, &profile);
    let game_dir = game_dir_arg
        .clone()
        .or_else(|| profile.auto_detect_game_dir())
        .unwrap_or_else(|| PathBuf::from("."));
    let backup_dir = backup_dir_arg
        .unwrap_or_else(|| instance::resolve_app_path(&inst_root, &profile.backup_dir));

    let res = match cmd {
        "check" => {
            let rep = launcher_service::inspect_game_state(
                &profile,
                game_dir_arg.as_deref(),
                launcher_arg.as_deref(),
                &backup_dir,
            );
            println!("Instance: {} ({})", profile.display_name, profile.id);
            println!("Status: {:?} - {}", rep.health, rep.headline);
            println!("Recommendation: {}", rep.recommendation);
            for c in &rep.checks {
                println!("  [{:?}] {}: {}", c.status, c.title, c.detail);
            }
            Ok(())
        }
        "launch-launcher" => launcher_service::run_safe_launch_launcher(
            &profile,
            game_dir_arg.as_deref(),
            launcher_arg.as_deref(),
            &backup_dir,
        )
        .map(|msg| println!("{msg}")),
        "restore" => gui::resolve_restore_target_dir(&profile, &game_dir, &backup_dir).and_then(|d| {
            let game_exe_path = profile.resolve_game_exe(Some(&game_dir));
            backup_service::assert_instance_processes_closed(
                &profile.tracked_game_exe_name(),
                game_exe_path.as_deref(),
                &profile.tracked_launcher_exe_name(),
                profile.saved_launcher_exe().as_deref(),
            )?;
            backup_service::run_restore(
                &d,
                &backup_dir,
                clean_backup,
                Some(&profile.executable_name),
                None,
                force_restore,
            )
        }),
        "export-zip" => services::instance_service::export_instance_zip(&app_root, &profile, &out_path)
            .map(|(p, sha)| println!("Exported {} (SHA-256: {sha})", p.display())),
        "build-pack" => services::catalog_service::build_mod_package_zip(
            &app_root, &profile, lang_arg.as_deref(), author_arg.as_deref(), ver_arg.as_deref(), &game_ver_arg, &out_path,
        ).map(|(p, sha, pkg)| println!("Built v2 Package '{}' -> {} [target={}, exe={}, server={}, SHA-256: {sha}]", pkg.id, p.display(), pkg.target_instance_id, pkg.game_exe, pkg.server)),
        "publish-pack-source" => services::updater_service::publish_package_source_bundle(
            &app_root, &profile, lang_arg.as_deref(), author_arg.as_deref(), ver_arg.as_deref(), &game_ver_arg, None, &out_path,
        ).map(|(reg, ch, sha, pkg)| println!("Published Package Source '{}' -> {} [channel={}, bundle_sha256={sha}, master_sha256={}]", pkg.id, reg.display(), ch.display(), pkg.master_sha256.as_deref().unwrap_or("-"))),
        "bind-pack" => pack_arg.as_deref().ok_or_else(|| "--pack <pack_id> required".to_string())
            .and_then(|pid| services::package_store::bind_package_to_instance(&app_root, pid, &profile))
            .map(|pkg| println!("Bound package '{}' -> instance '{}' ({}, {})", pkg.id, pkg.target_instance_id, pkg.game_exe, pkg.server)),
        _ => {
            eprintln!("Usage: imugi-hub <gui|keygen|sign-release|sign-addon|verify-addon|probe-version|init-instance|check|launch-launcher|restore|build-pack|publish-pack-source|import-pack|bind-pack|export-zip|import-zip|inspect-source> [options]");
            process::exit(1);
        }
    };

    if let Err(err) = res {
        eprintln!("Error: {err}");
        process::exit(1);
    }
}
