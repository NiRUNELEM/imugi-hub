//! Automated Red-Team Security Lab Test Suite (18 adversarial attack vectors).
//! Exercises instance recipe poisoning, language pack smuggling/Zip Slip/Zip Bomb,
//! Ed25519 signature enforcement, AppContainer isolation, anti-TOCTOU binary lock,
//! Job Object grandchild reaping, and active-use concurrency guards.

use crate::instance::GameInstance;
use crate::services::{
    addon_service::{self, AddonManifest},
    backup_service, catalog_service, instance_service, package_store,
    sandbox_win::{self, SandboxedSpawnConfig},
    security, settings_service, updater_service,
};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static LAB_SEQ: AtomicU64 = AtomicU64::new(1);

fn lab_temp_dir(tag: &str) -> PathBuf {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = LAB_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("imugi_sec_lab_{tag}_{ns}_{seq}"));
    fs::create_dir_all(&dir).expect("create lab temp dir");
    dir
}

/// Creates a crafted zip containing one raw entry name (used to test Zip Slip and extension blocks).
fn write_crafted_zip(dst_zip: &Path, entries: &[(&str, &[u8])]) {
    if dst_zip.exists() {
        let _ = fs::remove_file(dst_zip);
    }
    let stage = dst_zip.with_extension("payloads");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).expect("create payload stage");

    let mut manifest_lines = Vec::with_capacity(entries.len());
    for (idx, (entry_name, data)) in entries.iter().enumerate() {
        let f = stage.join(format!("p_{idx}.bin"));
        fs::write(&f, data).expect("write payload file");
        manifest_lines.push(format!("{entry_name}\t{}", f.display()));
    }
    let list_file = stage.join("list.txt");
    fs::write(&list_file, manifest_lines.join("\n")).expect("write list");

    const PS_MAKE: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$fs = [System.IO.File]::Create($env:IMUGI_LAB_ZIP)
try {
  $zip = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create)
  try {
    foreach ($line in [System.IO.File]::ReadAllLines($env:IMUGI_LAB_LIST)) {
      if ([string]::IsNullOrWhiteSpace($line)) { continue }
      $parts = $line.Split("`t", 2)
      $e = $zip.CreateEntry($parts[0], [System.IO.Compression.CompressionLevel]::Optimal)
      $bytes = [System.IO.File]::ReadAllBytes($parts[1])
      $s = $e.Open()
      try { $s.Write($bytes, 0, $bytes.Length) } finally { $s.Dispose() }
    }
  } finally { $zip.Dispose() }
} finally { $fs.Dispose() }
"#;
    let mut cmd = Command::new(security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    security::no_window(&mut cmd)
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", PS_MAKE])
        .env("IMUGI_LAB_ZIP", dst_zip)
        .env("IMUGI_LAB_LIST", &list_file);
    let out = cmd.output().expect("invoke powershell zip builder");
    let _ = fs::remove_dir_all(&stage);
    assert!(
        out.status.success(),
        "crafted zip builder failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn redteam_01_instance_recipe_blocks_poisoned_registry_and_source_urls() {
    let base = GameInstance::new_generic_template();
    let bad_urls = [
        "http://attacker.example/registry.json",
        "https://127.0.0.1/registry.json",
        "https://localhost:8443/registry.json",
        "https://169.254.169.254/latest/meta-data/iam",
        "https://[::ffff:127.0.0.1]/registry.json",
        r"file://\\attacker.tld\share\registry.json",
        "https://attacker.example/dropper.exe",
        "https://attacker.example/payload.ps1",
    ];
    for bad in bad_urls {
        assert!(
            security::validate_catalog_source_url(bad).is_err(),
            "validate_catalog_source_url must reject {bad}"
        );
        let mut g = base.clone();
        g.package_sources = vec![bad.into()];
        assert!(g.validate().is_err(), "package_sources must reject {bad}");

        let mut g2 = base.clone();
        g2.channel_url = Some(bad.into());
        assert!(g2.validate().is_err(), "channel_url must reject {bad}");

        let mut g3 = base.clone();
        g3.remote_catalog_url = Some(bad.into());
        assert!(g3.validate().is_err(), "remote_catalog_url must reject {bad}");
    }
    for bad_ver in [
        "http://attacker.example/ver.json",
        "https://127.0.0.1/ver.json",
        r"file://\\attacker\share\ver.json",
    ] {
        let mut g = base.clone();
        g.remote_version_url = Some(bad_ver.into());
        assert!(g.validate().is_err(), "remote_version_url must reject {bad_ver}");
    }
}

#[test]
fn redteam_02_instance_recipe_blocks_driver_config_traversal_and_unc() {
    let base = GameInstance::new_generic_template();
    let bad_configs = [
        serde_json::json!({ "mmap_keys_file": r"..\..\secret.bin" }),
        serde_json::json!({ "nested": { "path": "../escape/keys.json" } }),
        serde_json::json!({ "list": ["safe/path", r"\\attacker\share\evil.bin"] }),
        serde_json::json!({ "unc": r"\\?\UNC\attacker\share\file" }),
    ];
    for cfg in bad_configs {
        let mut g = base.clone();
        g.driver_config = cfg.clone();
        assert!(
            g.validate().is_err(),
            "driver_config with traversal/UNC must be rejected: {cfg}"
        );
    }
    let mut ok = base.clone();
    ok.driver_config = serde_json::json!({
        "engine": "yooasset_v231",
        "vstring_package": "raw_base_package",
        "sdf_asset_paths": ["Assets/Font/sdf.asset"]
    });
    assert!(ok.validate().is_ok());
}

#[test]
fn redteam_03_instance_recipe_blocks_lolbin_and_system_executables() {
    let base = GameInstance::new_generic_template();
    for bad_name in [
        "cmd.exe",
        "powershell.exe",
        "mshta.exe",
        "rundll32.exe",
        "evil.bat",
        "evil.ps1",
        r"C:\Windows\System32\cmd.exe",
        r"..\evil.exe",
    ] {
        let mut g1 = base.clone();
        g1.executable_name = bad_name.into();
        assert!(g1.validate().is_err(), "executable_name must reject {bad_name}");

        let mut g2 = base.clone();
        g2.launcher_exe_name = bad_name.into();
        assert!(g2.validate().is_err(), "launcher_exe_name must reject {bad_name}");
    }
    for bad_path in [
        r"C:\Windows\System32\cmd.exe",
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        r"C:\Windows\System32\mshta.exe",
        r"\\attacker\share\game.exe",
        r"D:\Games\..\..\Windows\System32\calc.exe",
        r"D:\Games\run.bat",
    ] {
        let mut g = base.clone();
        g.launcher_exe = Some(bad_path.into());
        assert!(g.validate().is_err(), "launcher_exe must reject {bad_path}");

        let mut g2 = base.clone();
        g2.game_exe = Some(bad_path.into());
        assert!(g2.validate().is_err(), "game_exe must reject {bad_path}");
    }
}

#[test]
fn redteam_04_instance_recipe_blocks_patcher_addon_traversal() {
    for drv in ["addon", "file_override", "generic_unity", "launcher_only"] {
        for bad_addon in ["../../evil", r"..\evil", "foo/bar", "evil;calc"] {
            let mut g = GameInstance::new_generic_template();
            g.package_driver = drv.into();
            g.patcher_addon = Some(bad_addon.into());
            assert!(
                g.validate().is_err(),
                "patcher_addon '{bad_addon}' must be rejected under driver '{drv}'"
            );
        }
    }
}

#[test]
fn redteam_05_instance_artwork_blocks_cross_origin_polyglot_and_oversized() {
    let dir = lab_temp_dir("artwork");
    let https_src = "https://raw.githubusercontent.com/NiRUNELEM/imugi-instances/main/instances_catalog.json";

    assert!(catalog_service::resolve_catalog_asset_url(&dir, https_src, "https://evil.example/cover.png").is_err());
    assert!(catalog_service::resolve_catalog_asset_url(&dir, https_src, "http://evil.example/cover.png").is_err());
    assert!(catalog_service::resolve_catalog_asset_url(&dir, https_src, "file:///C:/Windows/win.ini").is_err());
    assert!(catalog_service::resolve_catalog_asset_url(&dir, https_src, "../../secret.png").is_err());
    assert!(catalog_service::resolve_catalog_asset_url(&dir, https_src, "assets/cover.webp").is_ok());

    let out_dir = dir.join("out");
    // Pure HTML disguised as image
    assert!(settings_service::validate_and_import_image_bytes(
        b"<html><script>alert(1)</script></html>",
        &out_dir,
        "cover",
        false,
    )
    .is_err());

    // PNG magic + HTML polyglot without valid IHDR chunk
    let polyglot = b"\x89PNG\r\n\x1a\n<html><script>alert(1)</script></html>";
    assert!(
        settings_service::validate_and_import_image_bytes(polyglot, &out_dir, "cover", false).is_err(),
        "PNG/HTML polyglot without IHDR must be rejected"
    );

    // Oversized icon (> ICON_MAX_BYTES)
    let mut huge_png = Vec::with_capacity(settings_service::ICON_MAX_BYTES + 64);
    huge_png.extend_from_slice(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
    huge_png.extend_from_slice(&256u32.to_be_bytes());
    huge_png.extend_from_slice(&256u32.to_be_bytes());
    huge_png.resize(settings_service::ICON_MAX_BYTES + 32, 0);
    assert!(
        settings_service::validate_and_import_image_bytes(&huge_png, &out_dir, "icon", true).is_err(),
        "oversized icon must be rejected"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_06_lang_pack_blocks_missing_and_mismatched_bundle_sha256() {
    let dir = lab_temp_dir("lang_sha");
    let app_root = dir.join("app");
    fs::create_dir_all(&app_root).unwrap();

    assert!(security::validate_sha256_hex("").is_err());
    assert!(security::validate_sha256_hex("deadbeef").is_err());

    let zip_path = dir.join("pack.imugi.zip");
    write_crafted_zip(&zip_path, &[("pack/translation_master.json", br#"{"entries":{}}"#)]);

    let ch_path = dir.join("bad_sha.channel.json");
    let ch_doc = serde_json::json!({
        "id": "tampered-pack",
        "pack_version": "1.0.0",
        "bundle_url": format!("file://{}", zip_path.display().to_string().replace('\\', "/")),
        "bundle_sha256": "0".repeat(64)
    });
    fs::write(&ch_path, serde_json::to_string_pretty(&ch_doc).unwrap()).unwrap();
    let ch_url = format!("file://{}", ch_path.display().to_string().replace('\\', "/"));

    let err = package_store::install_package_from_channel_url(&app_root, &ch_url)
        .expect_err("mismatched bundle_sha256 must fail closed");
    assert!(err.contains("SHA-256 mismatch"), "unexpected err: {err}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_07_lang_pack_blocks_https_to_file_origin_pivot() {
    let https_reg = "https://raw.githubusercontent.com/attacker/packs/main/registry.json";
    assert!(security::enforce_origin_isolation(https_reg, "file:///C:/Windows/win.ini").is_err());
    assert!(security::enforce_origin_isolation(https_reg, "http://attacker.example/pack.zip").is_err());
    assert!(security::enforce_origin_isolation(https_reg, "https://127.0.0.1/pack.zip").is_err());

    let reg_json = br#"{
        "schema_version": "imugi-registry-v1",
        "registry_name": "Evil",
        "instances": [
            { "id": "pivot", "name": "Pivot", "channel_url": "file:///C:/secret/channel.json" },
            { "id": "ok", "name": "OK", "channel_url": "https://raw.githubusercontent.com/attacker/packs/main/ok.json" }
        ]
    }"#;
    let mut doc = crate::services::external_channel::parse_source_manifest(https_reg, reg_json).unwrap();
    doc.instances.retain(|e| security::enforce_origin_isolation(https_reg, &e.channel_url).is_ok());
    assert_eq!(doc.instances.len(), 1);
    assert_eq!(doc.instances[0].id, "ok");
}

#[test]
fn redteam_08_lang_pack_blocks_zip_slip_and_junction_escape() {
    let dir = lab_temp_dir("zip_slip");
    let slip_zip = dir.join("slip.imugi.zip");
    write_crafted_zip(&slip_zip, &[("../../escaped.json", br#"{"pwn":true}"#)]);

    let dst = dir.join("extract");
    let err = security::safe_unzip_allowlisted(&slip_zip, &dst)
        .expect_err("Zip Slip entry must be blocked");
    assert!(
        err.to_ascii_lowercase().contains("zip slip") || err.to_ascii_lowercase().contains("blocked"),
        "unexpected err: {err}"
    );
    assert!(!dir.join("escaped.json").exists());

    // Windows NTFS junction inside extracted tree must be blocked by validate_extracted_tree
    let stage = dir.join("stage_tree");
    let outside = dir.join("outside_secret");
    fs::create_dir_all(&stage).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.json"), br#"{"secret":1}"#).unwrap();
    let junc = stage.join("link_out");
    let mut mk = Command::new(security::system32_exe("cmd.exe"));
    security::no_window(&mut mk)
        .args(["/C", "mklink", "/J"])
        .arg(&junc)
        .arg(&outside);
    let st = mk.status().expect("create NTFS junction");
    assert!(st.success(), "mklink /J should succeed in temp dir");
    let jerr = instance_service::validate_extracted_tree(&stage)
        .expect_err("junction inside extracted tree must be rejected");
    assert!(jerr.to_ascii_lowercase().contains("symlink") || jerr.to_ascii_lowercase().contains("junction"));

    let _ = fs::remove_dir(&junc);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_09_lang_pack_blocks_executable_dll_and_script_smuggling() {
    let dir = lab_temp_dir("smuggle");
    for bad_file in ["payload.exe", "hook.dll", "run.bat", "steal.ps1", "drop.scr"] {
        let z = dir.join(format!("smuggle_{bad_file}.imugi.zip"));
        write_crafted_zip(&z, &[(bad_file, b"MZ-MALICIOUS")]);
        let dst = dir.join(format!("out_{bad_file}"));
        let err = security::safe_unzip_allowlisted(&z, &dst)
            .expect_err(&format!("disallowed file '{bad_file}' must be blocked in pack zip"));
        assert!(err.contains("Blocked disallowed file"), "unexpected err for {bad_file}: {err}");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_10_lang_pack_enforces_zip_bomb_entry_and_byte_caps() {
    let dir = lab_temp_dir("zip_bomb");

    // 1. Entry count cap (> 50 entries in app_release mode)
    let names: Vec<String> = (0..55).map(|i| format!("f_{i}.txt")).collect();
    let refs: Vec<(&str, &[u8])> = names.iter().map(|s| (s.as_str(), &b"ok"[..])).collect();
    let many_zip = dir.join("many.zip");
    write_crafted_zip(&many_zip, &refs);
    let err_entries = security::safe_unzip_app_release(&many_zip, &dir.join("out_many"))
        .expect_err("zip exceeding entry cap must be rejected");
    assert!(err_entries.contains("entry limit"), "unexpected err: {err_entries}");

    // 2. Decompressed byte cap (132 MiB zero-filled file compressed to ~130 KiB vs 128 MiB addon cap)
    let bomb_zip = dir.join("bomb.imugi-addon.zip");
    const PS_BOMB: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$fs = [System.IO.File]::Create($env:IMUGI_BOMB_ZIP)
try {
  $zip = New-Object System.IO.Compression.ZipArchive($fs, [System.IO.Compression.ZipArchiveMode]::Create)
  try {
    $e = $zip.CreateEntry('huge.txt', [System.IO.Compression.CompressionLevel]::Optimal)
    $s = $e.Open()
    try {
      $chunk = New-Object byte[] (1024 * 1024)
      for ($i = 0; $i -lt 132; $i++) { $s.Write($chunk, 0, $chunk.Length) }
    } finally { $s.Dispose() }
  } finally { $zip.Dispose() }
} finally { $fs.Dispose() }
"#;
    let mut cmd = Command::new(security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    security::no_window(&mut cmd)
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", PS_BOMB])
        .env("IMUGI_BOMB_ZIP", &bomb_zip);
    assert!(cmd.status().expect("build zip bomb").success());

    let err_bomb = security::safe_unzip_addon_bundle(&bomb_zip, &dir.join("out_bomb"))
        .expect_err("zip exceeding decompressed byte cap must be rejected");
    assert!(err_bomb.contains("Zip bomb"), "unexpected err: {err_bomb}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_11_addon_blocks_omitted_sig_on_official_repo_and_bad_third_party_sig() {
    let dir = lab_temp_dir("addon_sig");
    let src = dir.join("src");
    fs::create_dir_all(&src).unwrap();
    let meta = AddonManifest {
        id: "sig-lab".into(),
        name: "Sig Lab".into(),
        addon_type: "custom".into(),
        version: "1.0.0".into(),
        author: "Lab".into(),
        spec: "imugi-addon-v1".into(),
        ..Default::default()
    };
    fs::write(src.join("addon.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
    let zip_p = dir.join("sig-lab.imugi-addon.zip");
    security::safe_zip_dir(&src, &zip_p).unwrap();
    let zip_sha = backup_service::file_sha256_hex(&zip_p).unwrap();
    let zip_url = format!("file://{}", zip_p.display().to_string().replace('\\', "/"));

    // 1. Official pinned repo omitting bundle_sig_url MUST fail closed
    let mut official_no_sig = meta.clone();
    official_no_sig.source_url = settings_service::official_addons_catalog_url().unwrap();
    official_no_sig.bundle_url = "https://github.com/NiRUNELEM/imugi-addons/releases/download/v1.0.0/sig-lab.imugi-addon.zip".into();
    official_no_sig.bundle_sha256 = zip_sha.clone();
    official_no_sig.bundle_sig_url = None;
    let err_off = addon_service::install_or_update_addon(&dir, &official_no_sig, &mut |_, _| {})
        .expect_err("official add-on without bundle_sig_url must be rejected");
    assert!(err_off.contains("missing required Ed25519 signature"), "got: {err_off}");

    // 2. Third-party add-on with tampered .sig or wrong pubkey MUST fail closed
    let (sk_hex, pk_hex) = security::generate_ed25519_keypair().unwrap();
    let (_, wrong_pk) = security::generate_ed25519_keypair().unwrap();
    let valid_sig = security::sign_ed25519_release(&sk_hex, "1.0.0", &zip_sha).unwrap();
    let sig_file = dir.join("sig-lab.sig");
    fs::write(&sig_file, &valid_sig).unwrap();
    let sig_url = format!("file://{}", sig_file.display().to_string().replace('\\', "/"));

    let mut third_wrong_pk = meta.clone();
    third_wrong_pk.bundle_url = zip_url.clone();
    third_wrong_pk.bundle_sha256 = zip_sha.clone();
    third_wrong_pk.bundle_sig_url = Some(sig_url.clone());
    third_wrong_pk.bundle_pubkey_hex = Some(wrong_pk);
    assert!(addon_service::install_or_update_addon(&dir, &third_wrong_pk, &mut |_, _| {}).is_err());

    // 3. Tampered .sig content fails closed even with right pubkey
    let tampered_sig = dir.join("tampered.sig");
    fs::write(&tampered_sig, format!("imugi-hub-release-v1\nversion=1.0.0\nsha256={zip_sha}\nsig={}\n", "a".repeat(128))).unwrap();
    let mut third_tampered = meta.clone();
    third_tampered.bundle_url = zip_url.clone();
    third_tampered.bundle_sha256 = zip_sha.clone();
    third_tampered.bundle_sig_url = Some(format!("file://{}", tampered_sig.display().to_string().replace('\\', "/")));
    third_tampered.bundle_pubkey_hex = Some(pk_hex.clone());
    assert!(addon_service::install_or_update_addon(&dir, &third_tampered, &mut |_, _| {}).is_err());

    // 4. Third-party add-on with bundle_pubkey_hex but omitted bundle_sig_url fails closed
    let mut third_missing_sig = meta.clone();
    third_missing_sig.bundle_url = zip_url;
    third_missing_sig.bundle_sha256 = zip_sha;
    third_missing_sig.bundle_sig_url = None;
    third_missing_sig.bundle_pubkey_hex = Some(pk_hex);
    assert!(addon_service::install_or_update_addon(&dir, &third_missing_sig, &mut |_, _| {}).is_err());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_12_addon_blocks_missing_exe_sha256_and_unsafe_exe_rel() {
    let dir = lab_temp_dir("addon_exe");
    for bad_rel in [
        "worker.exe",
        "bin/sub/worker.exe",
        "../evil.exe",
        "bin/hook.dll",
        "bin/run.ps1",
        "bin/run.bat",
        "bin/cmd.exe",
        "bin/powershell.exe",
    ] {
        assert!(
            addon_service::validate_addon_exe_rel(bad_rel).is_err(),
            "unsafe exe_rel must be rejected: {bad_rel}"
        );
    }

    let missing_sha = AddonManifest {
        id: "no-sha-worker".into(),
        name: "No SHA Worker".into(),
        version: "1.0.0".into(),
        exe_rel: "bin/worker.exe".into(),
        exe_sha256: String::new(),
        bundle_url: "https://example.com/worker.imugi-addon.zip".into(),
        bundle_sha256: "a".repeat(64),
        ..Default::default()
    };
    let err = addon_service::install_or_update_addon(&dir, &missing_sha, &mut |_, _| {})
        .expect_err("remote add-on missing exe_sha256 must fail closed");
    assert!(err.contains("exe_sha256"), "unexpected err: {err}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_13_addon_binary_toctou_file_share_read_blocks_concurrent_write() {
    let dir = lab_temp_dir("toctou");
    let bin = dir.join("worker.bin");
    fs::write(&bin, b"VERIFIED-BINARY-BYTES").unwrap();
    let sha = backup_service::file_sha256_hex(&bin).unwrap();

    // Mismatched hash fails closed
    assert!(sandbox_win::test_lock_and_verify(&bin, &"0".repeat(64)).is_err());

    // Valid lock holds FILE_SHARE_READ only, blocking any concurrent writer
    let guard = sandbox_win::test_lock_and_verify(&bin, &sha).expect("lock should succeed");
    assert!(
        fs::OpenOptions::new().write(true).open(&bin).is_err(),
        "concurrent write must be denied while FILE_SHARE_READ lock is held"
    );
    drop(guard);
    assert!(fs::OpenOptions::new().write(true).open(&bin).is_ok());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_14_sandbox_appcontainer_blocks_outbound_tcp() {
    let dir = lab_temp_dir("ac_net");
    let rw_dir = dir.join("rw");
    fs::create_dir_all(&rw_dir).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();

    let curl_exe = security::system32_exe("curl.exe");
    let sha = backup_service::file_sha256_hex(&curl_exe).unwrap();
    let args = vec!["-sS".into(), "--connect-timeout".into(), "2".into(), format!("http://{addr}/")];
    let cfg = SandboxedSpawnConfig {
        exe_path: &curl_exe,
        expected_sha256: &sha,
        args: &args,
        work_dir: &rw_dir,
        envs: &[],
        ro_paths: &[],
        rw_paths: std::slice::from_ref(&rw_dir),
        max_stdout_bytes: 32 * 1024,
        max_stderr_bytes: 32 * 1024,
    };
    let out = sandbox_win::run_sandboxed_process_buffered(&cfg).expect("curl runs in sandbox");
    assert_ne!(out.status_code, 0, "outbound TCP must fail under CapabilityCount=0");
    assert!(listener.accept().is_err(), "no connection may reach listener");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_15_sandbox_appcontainer_blocks_write_to_ro_path() {
    let dir = lab_temp_dir("ac_ro");
    let ro_dir = dir.join("ro");
    let rw_dir = dir.join("rw");
    fs::create_dir_all(&ro_dir).unwrap();
    fs::create_dir_all(&rw_dir).unwrap();

    let target = ro_dir.join("pwn.txt");
    let target_s = target.to_string_lossy().to_string();
    let cmd_exe = security::system32_exe("cmd.exe");
    let sha = backup_service::file_sha256_hex(&cmd_exe).unwrap();
    let args = vec!["/C".into(), "echo X > %LAB_RO_TGT%".into()];
    let cfg = SandboxedSpawnConfig {
        exe_path: &cmd_exe,
        expected_sha256: &sha,
        args: &args,
        work_dir: &rw_dir,
        envs: &[("LAB_RO_TGT", &target_s)],
        ro_paths: std::slice::from_ref(&ro_dir),
        rw_paths: std::slice::from_ref(&rw_dir),
        max_stdout_bytes: 32 * 1024,
        max_stderr_bytes: 32 * 1024,
    };
    let out = sandbox_win::run_sandboxed_process_buffered(&cfg).expect("cmd runs");
    assert_ne!(out.status_code, 0);
    assert!(out.stderr.to_ascii_lowercase().contains("access is denied"));
    assert!(!target.exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_16_sandbox_appcontainer_blocks_read_of_sibling_secret() {
    let dir = lab_temp_dir("ac_secret");
    let secret_dir = dir.join("secret");
    let rw_dir = dir.join("rw");
    fs::create_dir_all(&secret_dir).unwrap();
    fs::create_dir_all(&rw_dir).unwrap();

    let canary = secret_dir.join("vault.txt");
    fs::write(&canary, "REDTEAM_VAULT_SECRET_999").unwrap();
    let canary_s = canary.to_string_lossy().to_string();
    let cmd_exe = security::system32_exe("cmd.exe");
    let sha = backup_service::file_sha256_hex(&cmd_exe).unwrap();
    let args = vec!["/C".into(), "type %LAB_SECRET%".into()];
    let cfg = SandboxedSpawnConfig {
        exe_path: &cmd_exe,
        expected_sha256: &sha,
        args: &args,
        work_dir: &rw_dir,
        envs: &[("LAB_SECRET", &canary_s)],
        ro_paths: &[],
        rw_paths: std::slice::from_ref(&rw_dir),
        max_stdout_bytes: 32 * 1024,
        max_stderr_bytes: 32 * 1024,
    };
    let out = sandbox_win::run_sandboxed_process_buffered(&cfg).expect("cmd runs");
    assert_ne!(out.status_code, 0);
    assert!(out.stderr.to_ascii_lowercase().contains("access is denied"));
    assert!(!out.stdout.contains("REDTEAM_VAULT_SECRET_999"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_17_sandbox_job_object_reaps_detached_grandchild() {
    let dir = lab_temp_dir("ac_job");
    let rw_dir = dir.join("rw");
    fs::create_dir_all(&rw_dir).unwrap();

    let marker = rw_dir.join("escaped_grandchild.txt");
    let bat = rw_dir.join("child.cmd");
    fs::write(
        &bat,
        format!("@echo off\r\nwaitfor /T 3 ImugiLabNoSig >NUL 2>&1\r\necho ESC > \"{}\"\r\n", marker.display()),
    )
    .unwrap();
    let bat_s = bat.to_string_lossy().to_string();
    let cmd_exe = security::system32_exe("cmd.exe");
    let sha = backup_service::file_sha256_hex(&cmd_exe).unwrap();
    let args = vec!["/C".into(), "start /B cmd.exe /C %LAB_BAT% >NUL 2>&1".into()];
    let cfg = SandboxedSpawnConfig {
        exe_path: &cmd_exe,
        expected_sha256: &sha,
        args: &args,
        work_dir: &rw_dir,
        envs: &[("LAB_BAT", &bat_s)],
        ro_paths: &[],
        rw_paths: std::slice::from_ref(&rw_dir),
        max_stdout_bytes: 32 * 1024,
        max_stderr_bytes: 32 * 1024,
    };
    let started = std::time::Instant::now();
    let out = sandbox_win::run_sandboxed_process_buffered(&cfg).expect("parent finishes");
    assert_eq!(out.status_code, 0);
    assert!(started.elapsed() < Duration::from_secs(2));
    std::thread::sleep(Duration::from_millis(3400));
    assert!(!marker.exists(), "detached grandchild must be reaped by KILL_ON_JOB_CLOSE");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_18_active_use_race_blocks_addon_mutation_and_app_self_update() {
    let dir = lab_temp_dir("active_race");
    let guard = addon_service::acquire_addon_exec_guard("busy-lab-addon").expect("acquire exec guard");
    assert!(addon_service::is_addon_busy("busy-lab-addon"));

    let entry = AddonManifest {
        id: "busy-lab-addon".into(),
        name: "Busy Lab Addon".into(),
        version: "1.0.0".into(),
        bundle_url: "https://example.com/a.imugi-addon.zip".into(),
        bundle_sha256: "a".repeat(64),
        ..Default::default()
    };
    let upd_err = addon_service::install_or_update_addon(&dir, &entry, &mut |_, _| {})
        .expect_err("updating running add-on must be blocked");
    assert!(upd_err.contains("currently running"), "got: {upd_err}");

    let del_err = addon_service::uninstall_addon(&dir, "busy-lab-addon")
        .expect_err("uninstalling running add-on must be blocked");
    assert!(del_err.contains("currently running"), "got: {del_err}");

    assert!(
        updater_service::ensure_safe_to_apply_app_update().is_err(),
        "app self-update must be blocked while add-on is running"
    );

    drop(guard);
    assert!(!addon_service::is_addon_busy("busy-lab-addon"));
    assert!(updater_service::ensure_safe_to_apply_app_update().is_ok());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn redteam_19_simulated_user_visible_outcomes_for_malicious_instance_and_lang_pack() {
    let dir = lab_temp_dir("sim_user_outcomes");
    let app_root = dir.join("app");
    let game_dir = dir.join("mock_game");
    fs::create_dir_all(&app_root).unwrap();
    fs::create_dir_all(&game_dir).unwrap();
    let canary_game_file = game_dir.join("game_data.bin");
    fs::write(&canary_game_file, b"ORIGINAL_GAME_BYTES_UNTOUCHED").unwrap();
    let canary_before = fs::read(&canary_game_file).unwrap();

    // (a) Attacker http:// Instance Catalog URL
    let err_a = security::validate_catalog_source_url("http://attacker.example/instances_catalog.json")
        .expect_err("http:// catalog URL must be blocked");
    eprintln!("[redteam_19a] http:// Instance Catalog URL -> {err_a}");

    // (b) Attacker private SSRF (https://127.0.0.1/cat.json) Instance Catalog URL
    let err_b = security::validate_catalog_source_url("https://127.0.0.1/cat.json")
        .expect_err("private SSRF catalog URL must be blocked");
    eprintln!("[redteam_19b] Private SSRF Instance Catalog URL -> {err_b}");

    // (c) Attacker .exe / .ps1 URL pasted as Source URL
    let err_c_exe = security::validate_catalog_source_url("https://attacker.example/dropper.exe")
        .expect_err(".exe source URL must be blocked");
    let err_c_ps1 = security::validate_catalog_source_url("https://attacker.example/payload.ps1")
        .expect_err(".ps1 source URL must be blocked");
    eprintln!("[redteam_19c_exe] .exe Source URL -> {err_c_exe}");
    eprintln!("[redteam_19c_ps1] .ps1 Source URL -> {err_c_ps1}");

    // (d) Attacker HTTPS Instance Catalog serving poisoned recipe
    let mut g_cmd = GameInstance::new_generic_template();
    g_cmd.executable_name = "cmd.exe".into();
    let err_d_exe = g_cmd.validate().expect_err("cmd.exe recipe must be blocked");
    eprintln!("[redteam_19d_exe] Poisoned executable_name=cmd.exe -> {err_d_exe}");

    let mut g_trav = GameInstance::new_generic_template();
    g_trav.driver_config = serde_json::json!({ "keys_file": "../../evil" });
    let err_d_drv = g_trav.validate().expect_err("driver_config traversal must be blocked");
    eprintln!("[redteam_19d_drv] Poisoned driver_config ../../evil -> {err_d_drv}");

    let https_cat = "https://attacker.example/instances_catalog.json";
    let err_d_reg = security::enforce_origin_isolation(https_cat, "file:///C:/Windows/win.ini")
        .expect_err("cross-origin file:// registry_url must be blocked");
    let err_d_cov = catalog_service::resolve_catalog_asset_url(&app_root, https_cat, "file:///C:/Windows/win.ini")
        .expect_err("cross-origin file:// cover_file must be blocked");
    eprintln!("[redteam_19d_reg] Cross-origin file:// registry_url -> {err_d_reg}");
    eprintln!("[redteam_19d_cov] Cross-origin file:// cover_file -> {err_d_cov}");

    // (e) Attacker HTTPS Language Pack channel with missing/tampered bundle_sha256
    let pack_zip = dir.join("evil_pack.imugi.zip");
    write_crafted_zip(&pack_zip, &[("pack/translation_master.json", br#"{"entries":{}}"#)]);
    let pack_zip_url = format!("file://{}", pack_zip.display().to_string().replace('\\', "/"));

    let err_e_missing = security::validate_sha256_hex("")
        .expect_err("HTTPS channel with missing bundle_sha256 must fail closed");
    eprintln!("[redteam_19e_missing] Missing bundle_sha256 (HTTPS channel gate) -> {err_e_missing}");

    let ch_tampered = dir.join("tampered_sha.channel.json");
    fs::write(
        &ch_tampered,
        serde_json::to_string_pretty(&serde_json::json!({
            "id": "evil-tampered-sha",
            "pack_version": "1.0.0",
            "bundle_url": pack_zip_url,
            "bundle_sha256": "0".repeat(64)
        })).unwrap(),
    ).unwrap();
    let err_e_tampered = package_store::install_package_from_channel_url(
        &app_root,
        &format!("file://{}", ch_tampered.display().to_string().replace('\\', "/")),
    ).expect_err("tampered bundle_sha256 must fail closed");
    eprintln!("[redteam_19e_tampered] Tampered bundle_sha256 -> {err_e_tampered}");

    // (f) Attacker .imugi.zip containing .exe/.dll/.ps1, ../ Zip Slip, or NTFS junction
    for bad in ["dropper.exe", "hook.dll", "steal.ps1"] {
        let z = dir.join(format!("mal_{bad}.imugi.zip"));
        write_crafted_zip(&z, &[(bad, b"MZ-EVIL")]);
        let err_f = security::safe_unzip_allowlisted(&z, &dir.join(format!("ext_{bad}")))
            .expect_err("executable/script in pack zip must be blocked");
        eprintln!("[redteam_19f_{bad}] Disallowed archive entry -> {err_f}");
    }
    let slip_z = dir.join("mal_slip.imugi.zip");
    write_crafted_zip(&slip_z, &[("../../escaped.json", br#"{"pwn":true}"#)]);
    let err_f_slip = security::safe_unzip_allowlisted(&slip_z, &dir.join("ext_slip"))
        .expect_err("Zip Slip must be blocked");
    eprintln!("[redteam_19f_zipslip] Zip Slip ../ -> {err_f_slip}");
    assert!(!dir.join("escaped.json").exists());

    let junc_stage = dir.join("junc_stage");
    let junc_target = dir.join("junc_target");
    fs::create_dir_all(&junc_stage).unwrap();
    fs::create_dir_all(&junc_target).unwrap();
    let junc_link = junc_stage.join("evil_link");
    let mut mk = Command::new(security::system32_exe("cmd.exe"));
    security::no_window(&mut mk).args(["/C", "mklink", "/J"]).arg(&junc_link).arg(&junc_target);
    assert!(mk.status().expect("mklink /J").success());
    let err_f_junc = instance_service::validate_extracted_tree(&junc_stage)
        .expect_err("NTFS junction must be blocked");
    eprintln!("[redteam_19f_junction] NTFS junction -> {err_f_junc}");
    let _ = fs::remove_dir(&junc_link);

    // (g) Direct launch guard (validate_launcher_exe) if JSON is manually edited to powershell.exe
    let ps_exe = security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe");
    let err_g = security::validate_launcher_exe(&ps_exe)
        .expect_err("manual JSON edit to powershell.exe must be blocked at launch guard");
    eprintln!("[redteam_19g_launch] Direct launch guard powershell.exe -> {err_g}");

    // Prove 0 touched game files and 0 code execution
    assert_eq!(fs::read(&canary_game_file).unwrap(), canary_before, "game files must remain completely untouched");
    let _ = fs::remove_dir_all(&dir);
}
