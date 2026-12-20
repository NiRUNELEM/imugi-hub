use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn push_u16(out: &mut Vec<u8>, v: u16) { out.extend_from_slice(&v.to_le_bytes()); }
fn push_u32(out: &mut Vec<u8>, v: u32) { out.extend_from_slice(&v.to_le_bytes()); }
fn pad4(out: &mut Vec<u8>) { while !out.len().is_multiple_of(4) { out.push(0); } }
fn push_utf16_nul(out: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() { push_u16(out, u); }
    push_u16(out, 0);
}

fn write_empty_res_header(out: &mut Vec<u8>) {
    push_u32(out, 0);
    push_u32(out, 32);
    push_u16(out, 0xFFFF);
    push_u16(out, 0x0000);
    push_u16(out, 0xFFFF);
    push_u16(out, 0x0000);
    push_u32(out, 0);
    push_u16(out, 0);
    push_u16(out, 0);
    push_u32(out, 0);
    push_u32(out, 0);
}

fn write_res_entry(out: &mut Vec<u8>, res_type: u16, res_id: u16, data: &[u8]) {
    push_u32(out, data.len() as u32);
    push_u32(out, 32);
    push_u16(out, 0xFFFF);
    push_u16(out, res_type);
    push_u16(out, 0xFFFF);
    push_u16(out, res_id);
    push_u32(out, 0);
    push_u16(out, 0x1010);
    push_u16(out, 0x0409);
    push_u32(out, 0);
    push_u32(out, 0);
    out.extend_from_slice(data);
    pad4(out);
}

fn build_ver_block(key: &str, val_type: u16, val_len: u16, val: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = Vec::new();
    push_u16(&mut b, 0); // patched wLength
    push_u16(&mut b, val_len);
    push_u16(&mut b, val_type);
    push_utf16_nul(&mut b, key);
    pad4(&mut b);
    if !val.is_empty() {
        b.extend_from_slice(val);
        pad4(&mut b);
    }
    for ch in children {
        pad4(&mut b);
        b.extend_from_slice(ch);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn build_version_info(v0: u16, v1: u16, v2: u16, ver: &str) -> Vec<u8> {
    let str_item = |k: &str, v: &str| {
        let mut vb = Vec::new();
        push_utf16_nul(&mut vb, v);
        build_ver_block(k, 1, (vb.len() / 2) as u16, &vb, &[])
    };
    let strings = vec![
        str_item("FileDescription", "Imugi Hub"),
        str_item("ProductName", "Imugi Hub"),
        str_item("FileVersion", ver),
        str_item("ProductVersion", ver),
        str_item("OriginalFilename", "imugi-hub.exe"),
    ];
    let str_table = build_ver_block("040904B0", 1, 0, &[], &strings);
    let sfi = build_ver_block("StringFileInfo", 1, 0, &[], &[str_table]);

    let mut trans_val = Vec::new();
    push_u16(&mut trans_val, 0x0409);
    push_u16(&mut trans_val, 0x04B0);
    let trans = build_ver_block("Translation", 0, trans_val.len() as u16, &trans_val, &[]);
    let vfi = build_ver_block("VarFileInfo", 1, 0, &[], &[trans]);

    let mut ffi = Vec::with_capacity(52);
    push_u32(&mut ffi, 0xFEEF04BD); // dwSignature
    push_u32(&mut ffi, 0x00010000); // dwStrucVersion
    push_u32(&mut ffi, ((v0 as u32) << 16) | (v1 as u32)); // dwFileVersionMS
    push_u32(&mut ffi, (v2 as u32) << 16); // dwFileVersionLS
    push_u32(&mut ffi, ((v0 as u32) << 16) | (v1 as u32)); // dwProductVersionMS
    push_u32(&mut ffi, (v2 as u32) << 16); // dwProductVersionLS
    push_u32(&mut ffi, 0x3F);       // dwFileFlagsMask
    push_u32(&mut ffi, 0);          // dwFileFlags
    push_u32(&mut ffi, 0x00040004); // VOS_NT_WINDOWS32
    push_u32(&mut ffi, 0x00000001); // VFT_APP
    push_u32(&mut ffi, 0);          // dwFileSubtype
    push_u32(&mut ffi, 0);          // dwFileDateMS
    push_u32(&mut ffi, 0);          // dwFileDateLS

    build_ver_block("VS_VERSION_INFO", 0, ffi.len() as u16, &ffi, &[sfi, vfi])
}

fn build_win_res(ico: &[u8], v0: u16, v1: u16, v2: u16, ver: &str) -> Result<Vec<u8>, String> {
    if ico.len() < 6 { return Err("ICO too small".into()); }
    let typ = u16::from_le_bytes([ico[2], ico[3]]);
    let cnt = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if typ != 1 || cnt == 0 || ico.len() < 6 + cnt * 16 {
        return Err("Invalid ICO header".into());
    }
    let mut res = Vec::with_capacity(ico.len() + 1024);
    write_empty_res_header(&mut res);

    let mut grp = Vec::with_capacity(6 + cnt * 14);
    push_u16(&mut grp, 0);
    push_u16(&mut grp, 1);
    push_u16(&mut grp, cnt as u16);

    for i in 0..cnt {
        let base = 6 + i * 16;
        let sz = u32::from_le_bytes([ico[base + 8], ico[base + 9], ico[base + 10], ico[base + 11]]) as usize;
        let off = u32::from_le_bytes([ico[base + 12], ico[base + 13], ico[base + 14], ico[base + 15]]) as usize;
        if off.checked_add(sz).is_none_or(|end| end > ico.len()) {
            return Err(format!("ICO entry {i} out of bounds"));
        }
        let icon_id = (i + 1) as u16;
        write_res_entry(&mut res, 3, icon_id, &ico[off..off + sz]);
        grp.extend_from_slice(&ico[base..base + 12]);
        push_u16(&mut grp, icon_id);
    }
    write_res_entry(&mut res, 14, 1, &grp);
    write_res_entry(&mut res, 16, 1, &build_version_info(v0, v1, v2, ver));
    Ok(res)
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let ico_path = manifest_dir.join("assets").join("app.ico");
    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
    let nums: Vec<u16> = ver.split('.').filter_map(|p| p.parse::<u16>().ok()).collect();
    let (v0, v1, v2) = (
        nums.first().copied().unwrap_or(0),
        nums.get(1).copied().unwrap_or(0),
        nums.get(2).copied().unwrap_or(0),
    );

    if target_env == "gnu" {
        let ico_rc = ico_path.to_string_lossy().replace('\\', "/");
        let rc_src = format!(
            "1 ICON \"{ico_rc}\"\n\
             1 VERSIONINFO\n\
             FILEVERSION {v0},{v1},{v2},0\n\
             PRODUCTVERSION {v0},{v1},{v2},0\n\
             FILEOS 0x40004\n\
             FILETYPE 0x1\n\
             BEGIN\n\
               BLOCK \"StringFileInfo\"\n\
               BEGIN\n\
                 BLOCK \"040904B0\"\n\
                 BEGIN\n\
                   VALUE \"FileDescription\", \"Imugi Hub\"\n\
                   VALUE \"ProductName\", \"Imugi Hub\"\n\
                   VALUE \"FileVersion\", \"{ver}\"\n\
                   VALUE \"ProductVersion\", \"{ver}\"\n\
                   VALUE \"OriginalFilename\", \"imugi-hub.exe\"\n\
                 END\n\
               END\n\
               BLOCK \"VarFileInfo\"\n\
               BEGIN\n\
                 VALUE \"Translation\", 0x0409, 1200\n\
               END\n\
             END\n"
        );
        let rc_path = out_dir.join("imugi_hub.rc");
        let obj_path = out_dir.join("imugi_icon.o");
        fs::write(&rc_path, rc_src).expect("failed to write imugi_hub.rc");
        let status = Command::new("windres")
            .args(["-O", "coff", "-i"])
            .arg(&rc_path)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .expect("failed to run windres");
        assert!(status.success(), "windres failed compiling imugi_hub.rc");
        println!("cargo:rustc-link-arg-bins={}", obj_path.display());
    } else if target_env == "msvc" {
        let ico = fs::read(&ico_path).expect("assets/app.ico missing");
        let res_bytes = build_win_res(&ico, v0, v1, v2, &ver).expect("failed to build Win32 resources");
        let res_path = out_dir.join("imugi_icon.res");
        fs::write(&res_path, res_bytes).expect("failed to write imugi_icon.res");
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
