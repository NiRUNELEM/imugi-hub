use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn push_u16(out: &mut Vec<u8>, v: u16) { out.extend_from_slice(&v.to_le_bytes()); }
fn push_u32(out: &mut Vec<u8>, v: u32) { out.extend_from_slice(&v.to_le_bytes()); }
fn pad4(out: &mut Vec<u8>) { while out.len() % 4 != 0 { out.push(0); } }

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

fn build_icon_res(ico: &[u8]) -> Result<Vec<u8>, String> {
    if ico.len() < 6 { return Err("ICO too small".into()); }
    let typ = u16::from_le_bytes([ico[2], ico[3]]);
    let cnt = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if typ != 1 || cnt == 0 || ico.len() < 6 + cnt * 16 {
        return Err("Invalid ICO header".into());
    }
    let mut res = Vec::with_capacity(ico.len() + 512);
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
    Ok(res)
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR missing"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR missing"));
    let ico_path = manifest_dir.join("assets").join("app.ico");

    if target_env == "gnu" {
        let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.4.1".into());
        let nums: Vec<u16> = ver.split('.').filter_map(|p| p.parse::<u16>().ok()).collect();
        let (v0, v1, v2) = (
            nums.first().copied().unwrap_or(0),
            nums.get(1).copied().unwrap_or(0),
            nums.get(2).copied().unwrap_or(0),
        );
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
        let res_bytes = build_icon_res(&ico).expect("failed to build Win32 icon resource");
        let res_path = out_dir.join("imugi_icon.res");
        fs::write(&res_path, res_bytes).expect("failed to write imugi_icon.res");
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
