use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
#[cfg(not(windows))]
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEMP_SIBLING_SEQ: AtomicU64 = AtomicU64::new(0);

pub const MANIFEST_NAME: &str = "backup_manifest.json";
pub const BLOBS_DIR: &str = "blobs";

pub fn blob_path(backup_dir: &Path, sha256_hex: &str) -> Result<PathBuf, String> {
    let s = sha256_hex.trim().to_ascii_lowercase();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Invalid backup blob SHA-256: {sha256_hex}"));
    }
    Ok(backup_dir.join(BLOBS_DIR).join(s))
}

/// Stores an original game file once under `backup_dir/blobs/<sha256>` (content-addressed deduplication).
pub fn store_backup_blob(backup_dir: &Path, src_file: &Path) -> Result<(String, u64), String> {
    let sha = file_sha256_hex(src_file)?;
    let size = fs::metadata(src_file)
        .map_err(|e| format!("Failed reading metadata for {}: {e}", src_file.display()))?
        .len();
    let dst = blob_path(backup_dir, &sha)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed creating blobs dir: {e}"))?;
    }
    let already_valid = dst.is_file()
        && file_sha256_hex(&dst)
            .map(|h| h.eq_ignore_ascii_case(&sha))
            .unwrap_or(false);
    if !already_valid {
        let (copied_sha, _) = atomic_copy_and_hash(src_file, &dst)?;
        if !copied_sha.eq_ignore_ascii_case(&sha) {
            let _ = fs::remove_file(&dst);
            return Err(format!("Backup blob SHA-256 verification failed for {}", src_file.display()));
        }
    }
    Ok((sha, size))
}

/// Resolves a backed-up original file from deduplicated `blobs/<sha256>` or legacy `files/<rel>`.
pub fn backup_payload_path(backup_dir: &Path, rel: &str, expected_sha256: &str) -> Result<PathBuf, String> {
    if let Ok(bp) = blob_path(backup_dir, expected_sha256) {
        if bp.is_file() {
            return Ok(bp);
        }
    }
    safe_child_path(&backup_dir.join("files"), rel)
}
pub const DROPIN_SENTINEL: &str = "DROPIN_NEW";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BackupFileRecord {
    pub relative_path: String,
    pub original_size: u64,
    pub original_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_crc32: Option<u32>,
    pub patched_sha256: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct BackupManifest {
    #[serde(alias = "jp_data_dir")]
    pub data_dir: String,
    pub raw_base_version: String,
    pub raw_streaming_version: String,
    #[serde(default)]
    pub commit_started: bool,
    #[serde(default)]
    pub active_lang: Option<String>,
    pub files: Vec<BackupFileRecord>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn file_sha256_hex(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub fn safe_child_path(base: &Path, rel: &str) -> Result<PathBuf, String> {
    if rel.trim().is_empty() || rel.contains('\0') {
        return Err(format!("Invalid relative path: {rel:?}"));
    }
    let normalized = rel.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains(':') {
        return Err(format!("Path escapes base directory: {rel:?}"));
    }
    let mut out = base.to_path_buf();
    let mut count = 0usize;
    for comp in Path::new(&normalized).components() {
        match comp {
            Component::Normal(seg) => {
                out.push(seg);
                count += 1;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Path traversal rejected: {rel:?}"));
            }
        }
    }
    if count == 0 {
        return Err(format!("Empty relative path: {rel:?}"));
    }
    Ok(out)
}

/// Splits an optional sandboxed user-scope root prefix (`$LOCALAPPDATALOW/`, `$LOCALAPPDATA/`,
/// `$APPDATA/`, `$DOCUMENTS/`) from a probe path, returning `(Some(token), rel_tail)` or `(None, raw)`.
/// Rejects unknown `$...` tokens or empty relative tails.
pub fn split_safe_probe_root_token(raw: &str) -> Result<(Option<&'static str>, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.chars().any(char::is_control)
        || crate::services::security::is_unc_or_device_path(trimmed)
    {
        return Err(format!("Invalid probe path: {raw:?}"));
    }
    let norm = trimmed.replace('\\', "/");
    if let Some(rest) = norm.strip_prefix('$') {
        let Some((head, tail)) = rest.split_once('/') else {
            return Err(format!("Probe root token must include a relative subpath: {raw:?}"));
        };
        let token = match head.to_ascii_uppercase().as_str() {
            "LOCALAPPDATALOW" => "$LOCALAPPDATALOW",
            "LOCALAPPDATA" => "$LOCALAPPDATA",
            "APPDATA" => "$APPDATA",
            "DOCUMENTS" => "$DOCUMENTS",
            _ => {
                return Err(format!(
                    "Unsupported probe root token '${head}' (allowed: $LOCALAPPDATALOW, $LOCALAPPDATA, $APPDATA, $DOCUMENTS)"
                ));
            }
        };
        if tail.trim().is_empty() {
            return Err(format!("Probe root token '{token}' requires a relative subpath"));
        }
        return Ok((Some(token), tail.to_string()));
    }
    Ok((None, norm))
}

/// Validates a probe path relative to `game_dir` or one of the 4 allowed user-scope root tokens.
/// When `allow_filename_glob` is true, permits at most one `*` wildcard in the final filename segment.
/// Returns `(root_token, parent_or_rel, file_glob)`.
pub fn validate_safe_probe_path(
    raw: &str,
    allow_filename_glob: bool,
) -> Result<(Option<&'static str>, String, String), String> {
    let (token, rel) = split_safe_probe_root_token(raw)?;
    if allow_filename_glob {
        let (parent_rel, file_glob) = validate_safe_rel_glob_path(&rel)?;
        Ok((token, parent_rel, file_glob))
    } else {
        if rel.contains('*') || rel.contains('?') {
            return Err(format!("Wildcards are not allowed in probe path: {raw:?}"));
        }
        safe_child_path(Path::new("."), &rel)?;
        Ok((token, rel, String::new()))
    }
}

/// Resolves the concrete base directory for a validated probe root token (`None` -> `game_dir`).
pub fn resolve_probe_root_dir(token: Option<&str>, game_dir: Option<&Path>) -> Result<PathBuf, String> {
    match token {
        None => game_dir
            .map(Path::to_path_buf)
            .ok_or_else(|| "Game folder is not configured for relative probe path".to_string()),
        Some("$LOCALAPPDATALOW") => {
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let p = PathBuf::from(local.trim());
                if let Some(parent) = p.parent() {
                    return Ok(parent.join("LocalLow"));
                }
            }
            if let Ok(prof) = std::env::var("USERPROFILE") {
                return Ok(PathBuf::from(prof.trim()).join("AppData").join("LocalLow"));
            }
            Err("Unable to resolve $LOCALAPPDATALOW on this machine".into())
        }
        Some("$LOCALAPPDATA") => {
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                if !local.trim().is_empty() {
                    return Ok(PathBuf::from(local.trim()));
                }
            }
            if let Ok(prof) = std::env::var("USERPROFILE") {
                return Ok(PathBuf::from(prof.trim()).join("AppData").join("Local"));
            }
            Err("Unable to resolve $LOCALAPPDATA on this machine".into())
        }
        Some("$APPDATA") => {
            if let Ok(roam) = std::env::var("APPDATA") {
                if !roam.trim().is_empty() {
                    return Ok(PathBuf::from(roam.trim()));
                }
            }
            if let Ok(prof) = std::env::var("USERPROFILE") {
                return Ok(PathBuf::from(prof.trim()).join("AppData").join("Roaming"));
            }
            Err("Unable to resolve $APPDATA on this machine".into())
        }
        Some("$DOCUMENTS") => {
            if let Ok(prof) = std::env::var("USERPROFILE") {
                if !prof.trim().is_empty() {
                    return Ok(PathBuf::from(prof.trim()).join("Documents"));
                }
            }
            Err("Unable to resolve $DOCUMENTS on this machine".into())
        }
        Some(other) => Err(format!("Unsupported probe root token: {other}")),
    }
}

/// Validates a safe relative path under a game root allowing at most one `*` wildcard
/// in the final filename segment (e.g. `PersistentDataPath/Log/MJLog_*.log`).
/// Returns `(parent_rel, file_glob)` where `parent_rel` may be empty for root-level files.
pub fn validate_safe_rel_glob_path(raw: &str) -> Result<(String, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed.chars().any(char::is_control)
        || crate::services::security::is_unc_or_device_path(trimmed)
    {
        return Err(format!("Invalid relative glob path: {raw:?}"));
    }
    let norm = trimmed.replace('\\', "/");
    if norm.starts_with('/') || norm.ends_with('/') || norm.contains(':') || norm.contains('?') {
        return Err(format!("Path escapes base directory or uses unsupported wildcard: {raw:?}"));
    }
    let (parent_rel, file_glob) = match norm.rsplit_once('/') {
        Some((p, f)) => (p, f),
        None => ("", norm.as_str()),
    };
    if parent_rel.contains('*') {
        return Err(format!("Wildcard '*' is only allowed in the final filename segment: {raw:?}"));
    }
    if file_glob.is_empty() || matches!(file_glob, "." | "..") || file_glob.matches('*').count() > 1 {
        return Err(format!("Invalid filename glob pattern: {raw:?}"));
    }
    if !parent_rel.is_empty() {
        safe_child_path(Path::new("."), parent_rel)?;
    }
    safe_child_path(Path::new("."), &norm.replace('*', "_"))?;
    Ok((parent_rel.to_string(), file_glob.to_string()))
}

/// Returns `true` if `path` is a symlink or (on Windows) a reparse point / NTFS junction.
pub fn is_symlink_or_reparse(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Rejects `target` if `base` or any existing path component from `base` down to `target` is a symlink or NTFS junction.
pub fn reject_symlink_or_reparse_in_tree(base: &Path, target: &Path) -> Result<(), String> {
    if is_symlink_or_reparse(base) {
        return Err(format!("Blocked symlink/junction at base path: {}", base.display()));
    }
    if let Ok(rel) = target.strip_prefix(base) {
        let mut cur = base.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            if is_symlink_or_reparse(&cur) {
                return Err(format!("Blocked symlink/junction target: {}", cur.display()));
            }
        }
    } else if is_symlink_or_reparse(target) {
        return Err(format!("Blocked symlink/junction target: {}", target.display()));
    }
    Ok(())
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).map_err(|e| format!("Failed to create dir {}: {e}", p.display()))?;
    }
    let tmp = temp_sibling_path(path);
    fs::write(&tmp, bytes).map_err(|e| format!("Failed to write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Atomic rename failed ({} -> {}): {e}", tmp.display(), path.display())
    })
}

pub fn atomic_replace_from_file(src: &Path, dst: &Path) -> Result<(), String> {
    if is_symlink_or_reparse(src) {
        return Err(format!("Blocked symlink/junction source: {}", src.display()));
    }
    if is_symlink_or_reparse(dst) {
        return Err(format!("Blocked symlink/junction target: {}", dst.display()));
    }
    if let Some(p) = dst.parent() {
        fs::create_dir_all(p).map_err(|e| format!("Failed to create dir {}: {e}", p.display()))?;
    }
    let tmp = temp_sibling_path(dst);
    fs::copy(src, &tmp).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Copy to temp failed ({} -> {}): {e}", src.display(), tmp.display())
    })?;
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Atomic replace failed ({} -> {}): {e}", tmp.display(), dst.display())
    })
}

fn temp_sibling_path(dst: &Path) -> PathBuf {
    let mut name = dst
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    let seq = TEMP_SIBLING_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    name.push(format!(".{}.{seq}.azure_imugi_tmp", std::process::id()));
    dst.with_file_name(name)
}

/// Parses `tasklist /FO CSV /NH` output and matches column 0 (`"ImageName.exe"`) exactly (no 25-char truncation, no substring false positives).
#[cfg(any(not(windows), test))]
pub fn csv_tasklist_contains(csv_out: &str, exe_name: &str) -> bool {
    let want = exe_name.trim();
    if want.is_empty() { return false; }
    csv_out.lines().any(|line| {
        let trimmed = line.trim();
        if !trimmed.starts_with('"') { return false; }
        trimmed.split(',').next().map(|col| col.trim_matches('"').eq_ignore_ascii_case(want)).unwrap_or(false)
    })
}

#[cfg(windows)]
fn normalize_win_path_key(p: &Path) -> String {
    let resolved = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = resolved.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped.replace('/', "\\").to_ascii_lowercase()
}

#[cfg(windows)]
fn win32_process_running_matching(exe_name: &str, expected_path: Option<&Path>) -> Result<bool, String> {
    use std::ffi::OsString;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStringExt;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
        fn Process32FirstW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> isize;
        fn QueryFullProcessImageNameW(h_process: isize, dw_flags: u32, lp_exe_name: *mut u16, lpdw_size: *mut u32) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    struct WinHandle(isize);
    impl Drop for WinHandle {
        fn drop(&mut self) {
            if self.0 != 0 && self.0 != INVALID_HANDLE_VALUE {
                unsafe { CloseHandle(self.0); }
            }
        }
    }

    let want = exe_name.trim();
    if want.is_empty() { return Ok(false); }
    let want_path_key = expected_path.map(normalize_win_path_key);

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE || snap == 0 {
        return Err("Failed to snapshot Windows processes (CreateToolhelp32Snapshot)".into());
    }
    let _snap_guard = WinHandle(snap);

    let mut pe: ProcessEntry32W = unsafe { zeroed() };
    pe.dw_size = size_of::<ProcessEntry32W>() as u32;
    let mut ok = unsafe { Process32FirstW(snap, &mut pe) };
    let mut path_buf = [0u16; 1024];

    while ok != 0 {
        let nul_pos = pe.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(pe.sz_exe_file.len());
        let proc_name = OsString::from_wide(&pe.sz_exe_file[..nul_pos]).to_string_lossy().into_owned();
        if proc_name.eq_ignore_ascii_case(want) {
            let Some(ref exp_key) = want_path_key else {
                return Ok(true);
            };
            let hproc = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pe.th32_process_id) };
            if hproc == 0 {
                // Fail-safe: UAC-elevated launcher/game denies OpenProcess from standard user -> treat name match as active!
                return Ok(true);
            }
            let _proc_guard = WinHandle(hproc);
            let mut len = path_buf.len() as u32;
            let qok = unsafe { QueryFullProcessImageNameW(hproc, 0, path_buf.as_mut_ptr(), &mut len) };
            if qok == 0 || len == 0 {
                return Ok(true);
            }
            let actual = PathBuf::from(OsString::from_wide(&path_buf[..len as usize]));
            if normalize_win_path_key(&actual) == *exp_key {
                return Ok(true);
            }
        }
        ok = unsafe { Process32NextW(snap, &mut pe) };
    }
    Ok(false)
}

/// Captures a single fast Win32 snapshot of all running lowercase executable names.
/// Lets callers check `N` instances with 1 kernel snapshot instead of `2*N` snapshots.
pub fn snapshot_running_process_names() -> Option<std::collections::HashSet<String>> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::mem::{size_of, zeroed};
        use std::os::windows::ffi::OsStringExt;
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const INVALID_HANDLE_VALUE: isize = -1;
        #[repr(C)]
        struct ProcessEntry32W {
            dw_size: u32, cnt_usage: u32, th32_process_id: u32, th32_default_heap_id: usize,
            th32_module_id: u32, cnt_threads: u32, th32_parent_process_id: u32,
            pc_pri_class_base: i32, dw_flags: u32, sz_exe_file: [u16; 260],
        }
        extern "system" {
            fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> isize;
            fn Process32FirstW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(h_snapshot: isize, lppe: *mut ProcessEntry32W) -> i32;
            fn CloseHandle(h_object: isize) -> i32;
        }
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE || snap == 0 { return None; }
        let mut names = std::collections::HashSet::with_capacity(128);
        let mut pe: ProcessEntry32W = unsafe { zeroed() };
        pe.dw_size = size_of::<ProcessEntry32W>() as u32;
        let mut ok = unsafe { Process32FirstW(snap, &mut pe) };
        while ok != 0 {
            let nul = pe.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(pe.sz_exe_file.len());
            names.insert(OsString::from_wide(&pe.sz_exe_file[..nul]).to_string_lossy().to_ascii_lowercase());
            ok = unsafe { Process32NextW(snap, &mut pe) };
        }
        unsafe { CloseHandle(snap); }
        Some(names)
    }
    #[cfg(not(windows))]
    { None }
}

/// Checks if a process is running (<0.4ms native Win32 Toolhelp snapshot, zero child processes).
/// When `expected_path` is provided, matches exact normalized path and fails safe (returns `true`)
/// if `OpenProcess` is denied due to UAC elevation while the exact executable name matches.
pub fn is_process_running_for_path(exe_name: &str, expected_path: Option<&Path>) -> Result<bool, String> {
    if exe_name.trim().is_empty() { return Ok(false); }
    #[cfg(windows)]
    {
        win32_process_running_matching(exe_name, expected_path)
    }
    #[cfg(not(windows))]
    {
        let _ = expected_path;
        let filter = format!("IMAGENAME eq {}", exe_name.trim());
        let out = Command::new(crate::services::security::system32_exe("tasklist.exe"))
            .args(["/FI", &filter, "/FO", "CSV", "/NH"])
            .output()
            .map_err(|e| format!("Failed to check running processes: {e}"))?;
        Ok(csv_tasklist_contains(&String::from_utf8_lossy(&out.stdout), exe_name))
    }
}

pub fn is_process_running(exe_name: &str) -> Result<bool, String> {
    is_process_running_for_path(exe_name, None)
}

pub fn assert_game_not_running(exe_name: &str) -> Result<(), String> {
    if is_process_running(exe_name)? {
        return Err(format!(
            "{exe_name} is currently running. Close the game completely first."
        ));
    }
    Ok(())
}

/// Enforces that BOTH the tracked Game AND Official Launcher for an Instance are completely closed.
pub fn assert_instance_processes_closed(
    game_exe_name: &str,
    game_exe_path: Option<&Path>,
    launcher_exe_name: &str,
    launcher_exe_path: Option<&Path>,
) -> Result<(), String> {
    let gname = game_exe_name.trim();
    if !gname.is_empty() && is_process_running_for_path(gname, game_exe_path)? {
        return Err(format!("{gname} is currently running. Close the game completely first."));
    }
    let lname = launcher_exe_name.trim();
    if !lname.is_empty() && is_process_running_for_path(lname, launcher_exe_path)? {
        return Err(format!("{lname} is currently open. Close the Official Launcher completely first."));
    }
    Ok(())
}

pub fn save_manifest(backup_dir: &Path, manifest: &BackupManifest) -> Result<(), String> {
    let json = serde_json::to_string_pretty(manifest).map_err(|e| e.to_string())?;
    atomic_write_bytes(&backup_dir.join(MANIFEST_NAME), json.as_bytes())
}

pub fn load_manifest(backup_dir: &Path) -> Result<BackupManifest, String> {
    let path = backup_dir.join(MANIFEST_NAME);
    if !path.exists() {
        return Err(format!("No {MANIFEST_NAME} found in {}", backup_dir.display()));
    }
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let clean = crate::services::version_probe::strip_utf8_bom(&raw);
    serde_json::from_str(clean).map_err(|e| format!("Failed to parse {}: {e}", path.display()))
}

/// Lists backup history snapshot directories sorted by modification time ascending (oldest first).
pub fn list_backup_history_oldest_first(hist_root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(hist_root) else {
        return Vec::new();
    };
    let mut snaps: Vec<(u128, String, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .map(|p| {
            let mtime = fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            (mtime, name, p)
        })
        .collect();
    snaps.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    snaps.into_iter().map(|(_, _, p)| p).collect()
}

/// Prunes excess oldest snapshots in `backup_history/` immediately so total versions (active + history) never exceed `max_versions`.
pub fn prune_backup_history(backup_dir: &Path, max_versions: usize) -> usize {
    let keep_hist = max_versions.clamp(1, 5).saturating_sub(1);
    let Some(hist_root) = backup_dir.parent().map(|p| p.join("backup_history")) else { return 0; };
    let snaps = list_backup_history_oldest_first(&hist_root);
    if snaps.len() <= keep_hist { return 0; }
    let excess = snaps.len() - keep_hist;
    let mut removed = 0usize;
    for old in snaps.into_iter().take(excess) {
        if fs::remove_dir_all(&old).is_ok() { removed += 1; }
    }
    removed
}

/// Rotates a clean (unpatched) `backup/` into `backup_history/<ver>/` when game base or streaming build changes,
/// enforcing `max_versions` (1..=5 total including the new active backup). Never touches active patched backups.
pub fn rotate_backup_history_versions(
    backup_dir: &Path,
    next_base: &str,
    next_stream: &str,
    max_versions: usize,
) -> Result<(), String> {
    if !backup_dir.join(MANIFEST_NAME).exists() {
        return Ok(());
    }
    let existing = load_manifest(backup_dir)
        .map_err(|e| format!("Refusing to rotate backup: unreadable {MANIFEST_NAME} ({e})"))?;
    if existing.commit_started || existing.files.iter().any(|f| f.patched_sha256.is_some()) { return Ok(()); }
    let base_changed = !existing.raw_base_version.trim().is_empty()
        && !existing.raw_base_version.trim().eq_ignore_ascii_case(next_base.trim());
    let stream_changed = !existing.raw_streaming_version.trim().is_empty()
        && !next_stream.trim().is_empty()
        && !existing.raw_streaming_version.trim().eq_ignore_ascii_case(next_stream.trim());
    if !base_changed && !stream_changed { return Ok(()); }
    let keep_hist = max_versions.clamp(1, 5).saturating_sub(1);
    if keep_hist == 0 {
        fs::remove_dir_all(backup_dir)
            .map_err(|e| format!("Failed clearing obsolete unpatched backup: {e}"))?;
        prune_backup_history(backup_dir, max_versions);
        return Ok(());
    }
    if let Some(parent) = backup_dir.parent() {
        let hist_root = parent.join("backup_history");
        fs::create_dir_all(&hist_root).map_err(|e| e.to_string())?;
        let base_t = existing.raw_base_version.trim();
        let stream_t = existing.raw_streaming_version.trim();
        let raw_tag = if base_t.contains("..") || stream_t.contains("..") {
            String::new()
        } else if !stream_t.is_empty() && !stream_t.eq_ignore_ascii_case(base_t) {
            format!("{base_t}_{stream_t}")
        } else {
            base_t.to_string()
        };
        let tag: String = raw_tag.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
        let dst = if tag.is_empty() || tag.starts_with('.') || tag.contains("..") || tag.trim_matches('.').is_empty() {
            hist_root.join("prev")
        } else {
            safe_child_path(&hist_root, &tag).unwrap_or_else(|_| hist_root.join("prev"))
        };
        if dst.exists() {
            fs::remove_dir_all(&dst).map_err(|e| format!("Failed replacing archived backup snapshot: {e}"))?;
        }
        fs::rename(backup_dir, &dst).map_err(|e| format!("Archive old backup failed: {e}"))?;
        // Touch archived snapshot mtime marker if needed so ordering reflects archive time cleanly
        let _ = fs::write(dst.join(".archived_at"), format!("{}", SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)));
        prune_backup_history(backup_dir, max_versions);
    }
    Ok(())
}

#[allow(dead_code)]
/// Rotates a clean (unpatched) `backup/` into `backup_history/<ver>/` when game build changes,
/// enforcing `max_versions` (1..=5 total including the new active backup). Never touches active patched backups!
pub fn rotate_backup_history(backup_dir: &Path, next_version: &str, max_versions: usize) -> Result<(), String> {
    rotate_backup_history_versions(backup_dir, next_version, next_version, max_versions)
}

/// Single-pass atomic copy + SHA-256 (cuts backup disk reads in half vs copy+hash).
fn atomic_copy_and_hash(src: &Path, dst: &Path) -> Result<(String, u64), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    let tmp = temp_sibling_path(dst);
    let res = (|| -> Result<(String, u64), String> {
        let mut fin = File::open(src).map_err(|e| format!("Open failed {}: {e}", src.display()))?;
        let mut fout = File::create(&tmp).map_err(|e| format!("Create temp failed {}: {e}", tmp.display()))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 1024 * 1024];
        let mut total = 0u64;
        loop {
            let n = fin.read(&mut buf).map_err(|e| format!("Read failed {}: {e}", src.display()))?;
            if n == 0 { break; }
            hasher.update(&buf[..n]);
            fout.write_all(&buf[..n]).map_err(|e| format!("Write failed {}: {e}", tmp.display()))?;
            total += n as u64;
        }
        fout.sync_all().map_err(|e| format!("Sync failed {}: {e}", tmp.display()))?;
        drop(fout);
        fs::rename(&tmp, dst).map_err(|e| format!("Atomic replace failed ({} -> {}): {e}", tmp.display(), dst.display()))?;
        let sha: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Ok((sha, total))
    })();
    if res.is_err() { let _ = fs::remove_file(&tmp); }
    res
}

#[cfg(test)]
pub fn create_backup(
    data_dir: &Path,
    backup_dir: &Path,
    rel_paths: &[String],
    raw_base_version: &str,
    raw_streaming_version: &str,
) -> Result<BackupManifest, String> {
    let mut records = Vec::with_capacity(rel_paths.len());

    for rel in rel_paths {
        let src = safe_child_path(data_dir, rel)?;
        let (src_sha, orig_size) = store_backup_blob(backup_dir, &src)?;
        records.push(BackupFileRecord {
            relative_path: rel.clone(),
            original_size: orig_size,
            original_sha256: src_sha,
            original_crc32: None,
            patched_sha256: None,
        });
    }

    let manifest = BackupManifest {
        data_dir: data_dir.display().to_string(),
        raw_base_version: raw_base_version.to_string(),
        raw_streaming_version: raw_streaming_version.to_string(),
        commit_started: false,
        active_lang: None,
        files: records,
    };
    save_manifest(backup_dir, &manifest)?;
    Ok(manifest)
}

/// Lists tracked non-dropin patched files that have drifted externally on disk
/// (missing, unreadable, or matching neither `patched_sha256` nor `original_sha256`),
/// catching partial official game updates when no live build version probe is available.
pub fn find_externally_modified_files(data_dir: &Path, manifest: &BackupManifest) -> Vec<String> {
    let mut drifted = Vec::new();
    for rec in &manifest.files {
        if rec.original_sha256 == DROPIN_SENTINEL {
            continue;
        }
        let Some(ref patched_sha) = rec.patched_sha256 else {
            continue;
        };
        let Ok(dst) = safe_child_path(data_dir, &rec.relative_path) else {
            drifted.push(rec.relative_path.clone());
            continue;
        };
        if !dst.is_file() {
            drifted.push(rec.relative_path.clone());
            continue;
        }
        let Ok(live_sha) = file_sha256_hex(&dst) else {
            drifted.push(rec.relative_path.clone());
            continue;
        };
        if !live_sha.eq_ignore_ascii_case(patched_sha) && !live_sha.eq_ignore_ascii_case(&rec.original_sha256) {
            drifted.push(rec.relative_path.clone());
        }
    }
    drifted
}

/// Returns `true` when `manifest` records at least one patched non-dropin file and every
/// tracked non-dropin file still exists on disk under `data_dir` with its SHA-256 matching
/// `patched_sha256` or `original_sha256` (none overwritten externally by a game update).
pub fn all_tracked_files_intact_on_disk(data_dir: &Path, manifest: &BackupManifest) -> bool {
    let mut verified_count = 0usize;
    for rec in &manifest.files {
        if rec.original_sha256 == DROPIN_SENTINEL {
            continue;
        }
        let Some(ref patched_sha) = rec.patched_sha256 else {
            return false;
        };
        let Ok(dst) = safe_child_path(data_dir, &rec.relative_path) else {
            return false;
        };
        if !dst.is_file() {
            return false;
        }
        let Ok(live_sha) = file_sha256_hex(&dst) else {
            return false;
        };
        if !live_sha.eq_ignore_ascii_case(patched_sha)
            && !live_sha.eq_ignore_ascii_case(&rec.original_sha256)
        {
            return false;
        }
        verified_count += 1;
    }
    verified_count > 0
}

#[allow(dead_code)]
/// Returns `true` when any tracked non-dropin patched file has drifted externally on disk
/// (matching neither `patched_sha256` nor `original_sha256`), indicating a likely external or partial game update.
pub fn live_files_externally_updated(data_dir: &Path, manifest: &BackupManifest) -> bool {
    !find_externally_modified_files(data_dir, manifest).is_empty()
}

/// Returns `true` when `live_base` is valid and `mf.files` tracks a manifest filename containing
/// `_{live_base}.bytes` (case-insensitive), plus `_{live_stream}.bytes` if `live_stream` is valid and differs.
pub fn manifest_tracks_live_build(mf: &BackupManifest, live_base: &str, live_stream: &str) -> bool {
    let base = live_base.trim();
    if !crate::services::launcher_service::is_valid_version_tag(base) {
        return false;
    }
    let has_ver_file = |ver: &str| -> bool {
        let needle = format!("_{}.bytes", ver.to_ascii_lowercase());
        mf.files.iter().any(|rec| {
            let fname = rec
                .relative_path
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(&rec.relative_path)
                .to_ascii_lowercase();
            fname.contains(&needle)
        })
    };
    if !has_ver_file(base) {
        return false;
    }
    let stream = live_stream.trim();
    if crate::services::launcher_service::is_valid_version_tag(stream)
        && !stream.eq_ignore_ascii_case(base)
    {
        return has_ver_file(stream);
    }
    true
}

pub fn run_restore(
    data_dir: &Path,
    backup_dir: &Path,
    clean_backup: bool,
    process_to_check: Option<&str>,
    live_versions: Option<(&str, &str)>,
    force_cross_version: bool,
) -> Result<(), String> {
    if let Some(exe_name) = process_to_check {
        assert_game_not_running(exe_name)?;
    }
    let mut manifest = load_manifest(backup_dir)?;
    if !force_cross_version {
        if let Some((live_base, live_stream)) = live_versions {
            let version_differs = !live_base.trim().eq_ignore_ascii_case(manifest.raw_base_version.trim())
                || !live_stream.trim().eq_ignore_ascii_case(manifest.raw_streaming_version.trim());
            if version_differs && !all_tracked_files_intact_on_disk(data_dir, &manifest) {
                return Err(format!(
                    "Cross-version restore blocked! Backup is for raw_base={} / raw_streaming={}, but live game is {} / {}. Pass --force only if intentional.",
                    manifest.raw_base_version, manifest.raw_streaming_version, live_base, live_stream
                ));
            }
        } else {
            let drifted = find_externally_modified_files(data_dir, &manifest);
            if !drifted.is_empty() {
                let preview = drifted.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                let extra = if drifted.len() > 3 { format!(" (+{} more)", drifted.len() - 3) } else { String::new() };
                return Err(format!(
                    "Cross-version restore blocked! Live game files were modified externally ({preview}{extra}) and no longer match this backup. Discard stale backup or pass --force only if intentional."
                ));
            }
        }
    }
    // Pass 1: verify ALL paths, symlink/reparse boundaries, and SHA-256 hashes before touching any live game file
    let mut verified_pairs = Vec::with_capacity(manifest.files.len());
    for rec in &manifest.files {
        let dst = safe_child_path(data_dir, &rec.relative_path)?;
        reject_symlink_or_reparse_in_tree(data_dir, &dst)?;
        if rec.original_sha256 == DROPIN_SENTINEL {
            verified_pairs.push((rec.relative_path.clone(), PathBuf::new(), dst, DROPIN_SENTINEL.to_string()));
            continue;
        }
        let src = backup_payload_path(backup_dir, &rec.relative_path, &rec.original_sha256)?;
        let sha = file_sha256_hex(&src)?;
        if !sha.eq_ignore_ascii_case(&rec.original_sha256) {
            return Err(format!(
                "Backup file corrupted (aborting before touching game files): {}",
                rec.relative_path
            ));
        }
        verified_pairs.push((rec.relative_path.clone(), src, dst, rec.original_sha256.clone()));
    }

    // Pass 2: atomic replace (or remove drop-in mod files) + post-restore SHA-256 verification
    println!("Restoring {} verified original files...", verified_pairs.len());
    for (rel, src, dst, expected_sha) in &verified_pairs {
        if expected_sha == DROPIN_SENTINEL {
            reject_symlink_or_reparse_in_tree(data_dir, dst)?;
            if dst.exists() {
                fs::remove_file(dst).map_err(|e| format!("Failed to remove drop-in {rel}: {e}"))?;
            }
            println!("  Removed drop-in {rel}");
            continue;
        }
        atomic_replace_from_file(src, dst)?;
        let dst_sha = file_sha256_hex(dst)?;
        if !dst_sha.eq_ignore_ascii_case(expected_sha) {
            return Err(format!("Restored file SHA-256 mismatch: {rel}"));
        }
        println!("  Restored {rel}");
    }

    if clean_backup {
        fs::remove_dir_all(backup_dir)
            .map_err(|e| format!("Failed to clean backup dir: {e}"))?;
        println!("Restore complete! Backup directory removed (--clean).");
    } else {
        manifest.commit_started = false;
        manifest.active_lang = None;
        manifest.files.retain(|rec| rec.original_sha256 != DROPIN_SENTINEL);
        for rec in &mut manifest.files {
            rec.patched_sha256 = None;
        }
        save_manifest(backup_dir, &manifest)?;
        println!("Restore complete! Game is back to 100% original (clean backup retained).");
    }
    Ok(())
}

/// Verifies every original file listed in `backup_manifest.json` against its SHA-256 checksum.
pub fn verify_backup_dir(backup_dir: &Path) -> Result<(usize, usize), String> {
    let mf = load_manifest(backup_dir)?;
    let mut ok = 0usize;
    for rec in &mf.files {
        if rec.original_sha256 == DROPIN_SENTINEL { ok += 1; continue; }
        let p = backup_payload_path(backup_dir, &rec.relative_path, &rec.original_sha256)?;
        if !p.is_file() { return Err(format!("Missing backup file: {}", rec.relative_path)); }
        let sha = file_sha256_hex(&p)?;
        if !sha.eq_ignore_ascii_case(&rec.original_sha256) {
            return Err(format!("Backup SHA-256 mismatch: {}", rec.relative_path));
        }
        ok += 1;
    }
    Ok((ok, mf.files.len()))
}

/// Deletes `backup/` when unpatched, when the backup belongs to an obsolete game build
/// (`live_versions != backup manifest versions`), or when unprobed `data_dir` files drifted externally.
/// Blocks deletion whenever the game is still actively patched on the SAME build!
pub fn clean_backup_checked_with_drift(
    backup_dir: &Path,
    live_versions: Option<(&str, &str)>,
    data_dir: Option<&Path>,
) -> Result<String, String> {
    if !backup_dir.is_dir() { return Ok("Backup directory already clean".into()); }
    let mut stale_msg: Option<String> = None;
    if backup_dir.join(MANIFEST_NAME).exists() {
        let mf = load_manifest(backup_dir)
            .map_err(|e| format!("Cannot clean backup: unreadable {MANIFEST_NAME} ({e}); inspect or restore first"))?;
        let is_patched = mf.commit_started || mf.files.iter().any(|f| f.patched_sha256.is_some());
        if is_patched {
            let raw_cross_ver = live_versions.is_some_and(|(vb, vs)| {
                let b = vb.trim();
                let s = vs.trim();
                !b.is_empty() && !matches!(b, "?" | "-" | "...")
                    && (!b.eq_ignore_ascii_case(mf.raw_base_version.trim())
                        || (!s.is_empty() && !matches!(s, "?" | "-" | "...") && !s.eq_ignore_ascii_case(mf.raw_streaming_version.trim())))
            });
            let files_still_intact = raw_cross_ver
                && data_dir.is_some_and(|ddir| all_tracked_files_intact_on_disk(ddir, &mf));
            let is_cross_ver = raw_cross_ver && !files_still_intact;
            if is_cross_ver {
                let live_b = live_versions.map(|(b, _)| b).unwrap_or("?");
                stale_msg = Some(format!("Discarded stale backup from Build {} (live game is Build {live_b})", mf.raw_base_version));
            } else if let Some(ddir) = data_dir {
                let drifted = find_externally_modified_files(ddir, &mf);
                if drifted.is_empty() {
                    return Err("Cannot clean backup while game is patched; restore original files first".into());
                }
                stale_msg = Some(format!(
                    "Discarded stale backup ({} live file(s) modified externally)",
                    drifted.len()
                ));
            } else {
                return Err("Cannot clean backup while game is patched; restore original files first".into());
            }
        }
    }
    fs::remove_dir_all(backup_dir).map_err(|e| format!("Failed to clean backup/: {e}"))?;
    Ok(stale_msg.unwrap_or_else(|| "Cleaned backup directory".into()))
}

#[allow(dead_code)]
/// Deletes `backup/` when unpatched OR when the backup belongs to an obsolete game build
/// (`live_versions != backup manifest versions`, so cross-version restore is impossible anyway).
/// Blocks deletion whenever the game is still actively patched on the SAME build!
pub fn clean_backup_checked(backup_dir: &Path, live_versions: Option<(&str, &str)>) -> Result<String, String> {
    clean_backup_checked_with_drift(backup_dir, live_versions, None)
}

/// Returns `true` when a patch commit started (`commit_started == true`) but did not finish
/// recording `patched_sha256` for every tracked file (e.g. after a crash or power loss).
pub fn is_interrupted_commit(manifest: &BackupManifest) -> bool {
    manifest.commit_started && manifest.files.iter().any(|f| f.patched_sha256.is_none())
}

fn replace_ci_path(input: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() {
        return input.to_string();
    }
    let low_in = input.to_ascii_lowercase();
    let low_nd = needle.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cur = 0usize;
    while let Some(rel) = low_in[cur..].find(&low_nd) {
        let mut start = cur + rel;
        let end = start + low_nd.len();
        if input[cur..start].ends_with(r"\\?\") || input[cur..start].ends_with("//?/") {
            start -= 4;
        }
        out.push_str(&input[cur..start]);
        out.push_str(replacement);
        cur = end;
    }
    out.push_str(&input[cur..]);
    out
}

fn mask_windows_users_paths(input: &str) -> String {
    let low = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut cur = 0usize;
    let mut scan = 0usize;
    while scan < low.len() {
        let m_bs = low[scan..].find(r":\users\");
        let m_fs = low[scan..].find(":/users/");
        let rel = match (m_bs, m_fs) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => break,
        };
        let colon = scan + rel;
        let after_prefix = colon + 8;
        let valid_drive = colon > cur
            && bytes[colon - 1].is_ascii_alphabetic()
            && (colon < 2 || !bytes[colon - 2].is_ascii_alphanumeric());
        if !valid_drive {
            scan = after_prefix;
            continue;
        }
        let seg_len = input[after_prefix..]
            .char_indices()
            .find(|&(_, ch)| {
                matches!(
                    ch,
                    '\\' | '/' | ' ' | '\t' | '\r' | '\n' | '"' | '\'' | ')' | ']' | '}' | '>' | ',' | ';'
                )
            })
            .map(|(idx, _)| idx)
            .unwrap_or(input.len() - after_prefix);
        if seg_len == 0 {
            scan = after_prefix;
            continue;
        }
        let mut start = colon - 1;
        if input[cur..start].ends_with(r"\\?\") || input[cur..start].ends_with("//?/") {
            start -= 4;
        }
        out.push_str(&input[cur..start]);
        out.push_str("%USERPROFILE%");
        cur = after_prefix + seg_len;
        scan = cur;
    }
    out.push_str(&input[cur..]);
    out
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn mask_standalone_username(input: &str, username: &str) -> String {
    let uname = username.trim();
    if uname.len() < 2 {
        return input.to_string();
    }
    let low_in = input.to_ascii_lowercase();
    let low_un = uname.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cur = 0usize;
    let mut scan = 0usize;
    while let Some(rel) = low_in[scan..].find(&low_un) {
        let start = scan + rel;
        let end = start + low_un.len();
        let prev_ident = input[..start].chars().next_back().is_some_and(is_ident_char);
        let next_ident = input[end..].chars().next().is_some_and(is_ident_char);
        if prev_ident || next_ident {
            let step = input[start..].chars().next().map(char::len_utf8).unwrap_or(1);
            scan = start + step;
            continue;
        }
        out.push_str(&input[cur..start]);
        out.push_str("%USERNAME%");
        cur = end;
        scan = end;
    }
    out.push_str(&input[cur..]);
    out
}

fn sanitize_debug_report_with(raw: &str, user_profile: Option<&str>, username: Option<&str>) -> String {
    let mut out = raw.to_string();
    if let Some(prof) = user_profile.map(str::trim).filter(|s| !s.is_empty()) {
        let bs = prof.replace('/', "\\").trim_end_matches('\\').to_string();
        let fs = prof.replace('\\', "/").trim_end_matches('/').to_string();
        if !bs.is_empty() {
            out = replace_ci_path(&out, &bs, "%USERPROFILE%");
        }
        if !fs.is_empty() && fs != bs {
            out = replace_ci_path(&out, &fs, "%USERPROFILE%");
        }
    }
    out = mask_windows_users_paths(&out);
    if let Some(user) = username {
        out = mask_standalone_username(&out, user);
    }
    out
}

/// Masks the current Windows username and `%USERPROFILE%` / `C:\Users\<name>` paths as `%USERPROFILE%`.
pub fn sanitize_debug_report(raw: &str) -> String {
    let profile = std::env::var("USERPROFILE").ok();
    let username = std::env::var("USERNAME").ok();
    sanitize_debug_report_with(raw, profile.as_deref(), username.as_deref())
}

/// Deletes `backup/` ONLY when the game is NOT patched (prevents destroying original files!).
#[cfg(test)]
pub fn clean_backup_if_unpatched(backup_dir: &Path) -> Result<(), String> {
    clean_backup_checked(backup_dir, None).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_tmp_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("azure_imugi_{tag}_{ns}"));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn safe_child_path_blocks_traversal_and_absolute() {
        let base = Path::new(r"C:\Game\Data");
        assert!(safe_child_path(base, "../secret.txt").is_err());
        assert!(safe_child_path(base, r"a\..\..\evil.dll").is_err());
        assert!(safe_child_path(base, "/etc/passwd").is_err());
        assert!(safe_child_path(base, r"C:\Windows\win.ini").is_err());
        assert!(safe_child_path(base, "").is_err());
        let ok = safe_child_path(base, ".res/default_package/a.r").unwrap();
        assert!(ok.starts_with(base));
    }

    #[test]
    fn restore_aborts_untouched_when_any_backup_file_corrupt() {
        let root = unique_tmp_dir("restore_corrupt");
        let game = root.join("game");
        let backup = root.join("backup");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("a.bin"), b"orig-a").unwrap();
        fs::write(game.join("b.bin"), b"orig-b").unwrap();

        let rels = vec!["a.bin".to_string(), "b.bin".to_string()];
        let mut mf = create_backup(&game, &backup, &rels, "1", "1").unwrap();
        mf.commit_started = true;
        save_manifest(&backup, &mf).unwrap();

        // Simulate patched live files
        fs::write(game.join("a.bin"), b"patched-a").unwrap();
        fs::write(game.join("b.bin"), b"patched-b").unwrap();
        // Corrupt second backup blob
        let b_sha = mf.files[1].original_sha256.clone();
        let b_blob = backup_payload_path(&backup, "b.bin", &b_sha).unwrap();
        fs::write(&b_blob, b"corrupt-b").unwrap();

        assert!(run_restore(&game, &backup, false, None, Some(("2", "2")), false).is_err());
        assert!(run_restore(&game, &backup, false, None, Some(("1", "1")), false).is_err());
        // First file must remain untouched because Pass 1 aborted before Pass 2!
        assert_eq!(fs::read(game.join("a.bin")).unwrap(), b"patched-a");

        // Now fix b.bin blob and verify restore succeeds cleanly
        fs::write(&b_blob, b"orig-b").unwrap();
        run_restore(&game, &backup, false, None, Some(("1", "1")), false).unwrap();
        assert_eq!(fs::read(game.join("a.bin")).unwrap(), b"orig-a");
        assert_eq!(fs::read(game.join("b.bin")).unwrap(), b"orig-b");
        let after = load_manifest(&backup).unwrap();
        assert!(!after.commit_started);
        assert_eq!(verify_backup_dir(&backup).unwrap(), (2, 2));
        clean_backup_if_unpatched(&backup).unwrap();
        assert!(!backup.exists());
        // Exact CSV process matching (26-char launcher exe & zero false positive on INFO line)
        assert!(csv_tasklist_contains("\"AZUPRO_JP_Gamelauncher.exe\",\"1234\",\"Console\",\"1\",\"42,000 K\"\r\n", "AZUPRO_JP_Gamelauncher.exe"));
        assert!(!csv_tasklist_contains("INFO: No tasks are running which match AzurPromiliaJP.exe.\r\n", "AzurPromiliaJP.exe"));
        assert!(!csv_tasklist_contains("\"AzurPromiliaJP_Helper.exe\",\"555\",\"Console\",\"1\",\"10 K\"\r\n", "AzurPromiliaJP.exe"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_backup_blocks_same_build_patched_and_allows_cross_version_stale() {
        let root = unique_tmp_dir("stale_bk_clean");
        let game = root.join("game");
        let backup = root.join("backup");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("a.bin"), b"orig-a-3299062").unwrap();

        let rels = vec!["a.bin".to_string()];
        let mut mf = create_backup(&game, &backup, &rels, "3299062", "3299062").unwrap();
        mf.commit_started = true;
        mf.files[0].patched_sha256 = Some("1".repeat(64));
        save_manifest(&backup, &mf).unwrap();

        // 1. Same build (or unknown live build) MUST stay blocked to protect live patched files
        assert!(clean_backup_checked(&backup, None).is_err());
        assert!(clean_backup_checked(&backup, Some(("3299062", "3299062"))).is_err());
        assert!(backup.is_dir(), "backup must remain intact when same build is patched");

        // 2. Cross-version restore MUST stay blocked when game updated to 3350000 and overwrote a.bin
        fs::write(game.join("a.bin"), b"updated-a-3350000").unwrap();
        assert!(run_restore(&game, &backup, false, None, Some(("3350000", "3350000")), false).is_err());

        // 3. Discarding stale backup for updated live build 3350000 MUST succeed cleanly
        let msg = clean_backup_checked(&backup, Some(("3350000", "3350000"))).unwrap();
        assert!(msg.contains("3299062") && msg.contains("3350000"), "unexpected msg: {msg}");
        assert!(!backup.exists(), "stale cross-version backup must be removed");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rotate_backup_history_blocks_parent_dir_traversal() {
        let root = unique_tmp_dir("rotate_dotdot");
        let inst_dir = root.join("inst");
        let backup = inst_dir.join("backup");
        fs::create_dir_all(&backup).unwrap();
        fs::write(inst_dir.join("marker.txt"), b"keep").unwrap();
        let mf = BackupManifest {
            data_dir: "x".into(),
            raw_base_version: "..".into(),
            raw_streaming_version: "1".into(),
            commit_started: false,
            active_lang: None,
            files: Vec::new(),
        };
        save_manifest(&backup, &mf).unwrap();
        rotate_backup_history(&backup, "2", 3).unwrap();
        assert!(inst_dir.join("marker.txt").is_file(), "instance root must survive rotation");
        assert!(inst_dir.join("backup_history").join("prev").is_dir(), "unsafe tag must fall back to prev");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_interrupted_commit_states() {
        let mk = |commit_started: bool, patched: &[Option<&str>]| BackupManifest {
            data_dir: "Game_Data".into(),
            raw_base_version: "1".into(),
            raw_streaming_version: "1".into(),
            commit_started,
            active_lang: Some("th".into()),
            files: patched
                .iter()
                .enumerate()
                .map(|(i, p)| BackupFileRecord {
                    relative_path: format!("f{i}.bin"),
                    original_size: 16,
                    original_sha256: "a".repeat(64),
                    original_crc32: None,
                    patched_sha256: p.map(|s| s.to_string()),
                })
                .collect(),
        };
        assert!(!is_interrupted_commit(&mk(false, &[None, None])), "unpatched backup is not interrupted");
        assert!(!is_interrupted_commit(&mk(true, &[Some("b"), Some("c")])), "completed patch is not interrupted");
        assert!(!is_interrupted_commit(&mk(true, &[])), "empty file list is not interrupted");
        assert!(is_interrupted_commit(&mk(true, &[None, None])), "crash before recording hashes must be detected");
        assert!(is_interrupted_commit(&mk(true, &[Some("b"), None])), "partial commit crash must be detected");
    }

    #[test]
    fn sanitizes_debug_report_paths_and_username() {
        let raw = "AppData: C:\\Users\\Alice Smith\\AppData\\Roaming\\ImugiHub\n\
                   Forward: c:/users/Alice Smith/logs/app.log\n\
                   Verbatim: \\\\?\\C:\\Users\\Alice Smith\\temp.bin\n\
                   Other: D:\\Users\\Bob\\Desktop\\pack.zip\n\
                   Account: DESKTOP\\Alice_Dev (user=Alice_Dev)";
        let cleaned = sanitize_debug_report_with(raw, Some(r"C:\Users\Alice Smith"), Some("Alice_Dev"));
        assert!(!cleaned.contains("Alice Smith"), "profile path leaked: {cleaned}");
        assert!(!cleaned.contains("Bob"), "C:/Users path leaked: {cleaned}");
        assert!(!cleaned.contains("Alice_Dev"), "username leaked: {cleaned}");
        assert!(cleaned.contains(r"%USERPROFILE%\AppData\Roaming\ImugiHub"), "got: {cleaned}");
        assert!(cleaned.contains("%USERPROFILE%/logs/app.log"), "got: {cleaned}");
        assert!(cleaned.contains(r"%USERPROFILE%\temp.bin"), "got: {cleaned}");
        assert!(cleaned.contains(r"%USERPROFILE%\Desktop\pack.zip"), "got: {cleaned}");
        assert!(cleaned.contains(r"DESKTOP\%USERNAME%"), "got: {cleaned}");

        // Thai/non-ASCII text immediately before paths must never panic on UTF-8 boundaries.
        let thai_prefixed = "ที่C:\\Users\\Alice Smith\\app.log | แฟ้มD:\\Users\\Bob\\pack.zip | ที่\\\\?\\C:\\Users\\Alice Smith\\x.log";
        let thai_clean = sanitize_debug_report_with(thai_prefixed, Some(r"C:\Users\Alice Smith"), Some("Alice_Dev"));
        assert_eq!(thai_clean, "ที่%USERPROFILE%\\app.log | แฟ้ม%USERPROFILE%\\pack.zip | ที่%USERPROFILE%\\x.log");

        // Username substring ("user") must never corrupt %USERPROFILE% itself.
        let tricky = sanitize_debug_report_with(r"Dir: C:\Users\user\AppData | whoami: user", Some(r"C:\Users\user"), Some("user"));
        assert_eq!(tricky, r"Dir: %USERPROFILE%\AppData | whoami: %USERNAME%");

        // Live env smoke check on host Windows profile.
        if let Ok(prof) = std::env::var("USERPROFILE") {
            let sample = format!(r"Root: {prof}\AppData\Roaming\ImugiHub");
            let out = sanitize_debug_report(&sample);
            assert_eq!(out, r"Root: %USERPROFILE%\AppData\Roaming\ImugiHub");
        }
    }

    #[test]
    fn backup_blob_deduplication_reuses_blob_and_supports_legacy_files_restore() {
        let root = unique_tmp_dir("blob_dedup");
        let game = root.join("game");
        let backup = root.join("backup");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("dup1.bin"), b"identical-payload").unwrap();
        fs::write(game.join("dup2.bin"), b"identical-payload").unwrap();

        let mf = create_backup(&game, &backup, &["dup1.bin".into(), "dup2.bin".into()], "1", "1").unwrap();
        assert_eq!(mf.files[0].original_sha256, mf.files[1].original_sha256);
        let blobs: Vec<_> = fs::read_dir(backup.join(BLOBS_DIR)).unwrap().flatten().collect();
        assert_eq!(blobs.len(), 1, "identical backup payloads must share a single blob");
        assert!(!backup.join("files").exists(), "deduplicated backup should not write duplicate files/");

        fs::write(game.join("dup1.bin"), b"mod1").unwrap();
        fs::write(game.join("dup2.bin"), b"mod2").unwrap();
        run_restore(&game, &backup, false, None, None, true).unwrap();
        assert_eq!(fs::read(game.join("dup1.bin")).unwrap(), b"identical-payload");
        assert_eq!(fs::read(game.join("dup2.bin")).unwrap(), b"identical-payload");

        // Legacy backup stored under backup/files/<rel> must still verify and restore cleanly.
        let legacy_bk = root.join("legacy_backup");
        fs::create_dir_all(legacy_bk.join("files")).unwrap();
        let sha = sha256_hex(b"legacy-orig");
        fs::write(legacy_bk.join("files").join("old.bin"), b"legacy-orig").unwrap();
        fs::write(game.join("old.bin"), b"patched").unwrap();
        let legacy_mf = BackupManifest {
            data_dir: game.display().to_string(),
            raw_base_version: "1".into(),
            raw_streaming_version: "1".into(),
            commit_started: false,
            active_lang: Some("th".into()),
            files: vec![BackupFileRecord {
                relative_path: "old.bin".into(),
                original_size: 11,
                original_sha256: sha,
                original_crc32: None,
                patched_sha256: None,
            }],
        };
        save_manifest(&legacy_bk, &legacy_mf).unwrap();
        assert_eq!(verify_backup_dir(&legacy_bk).unwrap(), (1, 1));
        run_restore(&game, &legacy_bk, false, None, None, true).unwrap();
        assert_eq!(fs::read(game.join("old.bin")).unwrap(), b"legacy-orig");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fail_closed_on_corrupt_backup_manifest() {
        let root = unique_tmp_dir("corrupt_mf_closed");
        let backup = root.join("backup");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join(MANIFEST_NAME), b"{corrupt json").unwrap();
        assert!(clean_backup_checked(&backup, None).is_err(), "corrupt manifest must block clean_backup_checked");
        assert!(clean_backup_checked(&backup, Some(("9999", "9999"))).is_err(), "corrupt manifest must block cross-version clean too");
        assert!(rotate_backup_history(&backup, "2", 3).is_err(), "corrupt manifest must block rotate_backup_history");
        assert!(backup.join(MANIFEST_NAME).is_file(), "backup directory must remain untouched");
        assert!(!is_symlink_or_reparse(&backup.join(MANIFEST_NAME)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn restore_blocks_externally_updated_live_files_without_addon_and_allows_normal_patched_restore() {
        let root = unique_tmp_dir("ext_upd_guard");
        let game = root.join("game");
        let backup = root.join("backup");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("pack.bytes"), b"ORIGINAL_V1").unwrap();

        let mut mf = create_backup(&game, &backup, &["pack.bytes".into()], "3330236", "3330236").unwrap();
        fs::write(game.join("pack.bytes"), b"PATCHED_TH_V1").unwrap();
        mf.commit_started = true;
        mf.files[0].patched_sha256 = Some(file_sha256_hex(&game.join("pack.bytes")).unwrap());
        save_manifest(&backup, &mf).unwrap();

        // 1. External game update overwrote patched file -> blocked without add-on!
        fs::write(game.join("pack.bytes"), b"OFFICIAL_GAME_UPDATE_V2").unwrap();
        assert!(live_files_externally_updated(&game, &mf));
        let err = run_restore(&game, &backup, false, None, None, false).unwrap_err();
        assert!(err.contains("modified externally"), "unexpected err: {err}");
        assert_eq!(fs::read(game.join("pack.bytes")).unwrap(), b"OFFICIAL_GAME_UPDATE_V2");

        // 2. Normal patched file matching patched_sha256 -> restores cleanly without add-on!
        fs::write(game.join("pack.bytes"), b"PATCHED_TH_V1").unwrap();
        assert!(!live_files_externally_updated(&game, &mf));
        run_restore(&game, &backup, false, None, None, false).unwrap();
        assert_eq!(fs::read(game.join("pack.bytes")).unwrap(), b"ORIGINAL_V1");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn partial_drift_blocks_unprobed_restore_allows_clean_backup_and_rotates_on_stream_change() {
        let root = unique_tmp_dir("partial_drift");
        let inst = root.join("inst");
        let game = root.join("game");
        let backup = inst.join("backup");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("a.r"), b"ORIG-A").unwrap();
        fs::write(game.join("b.r"), b"ORIG-B").unwrap();

        let mut mf = create_backup(&game, &backup, &["a.r".into(), "b.r".into()], "35381908", "35381908").unwrap();
        fs::write(game.join("a.r"), b"PATCHED-A").unwrap();
        fs::write(game.join("b.r"), b"PATCHED-B").unwrap();
        mf.commit_started = true;
        mf.files[0].patched_sha256 = Some(file_sha256_hex(&game.join("a.r")).unwrap());
        mf.files[1].patched_sha256 = Some(file_sha256_hex(&game.join("b.r")).unwrap());
        save_manifest(&backup, &mf).unwrap();

        // Unique temp sibling paths never collide
        let t1 = temp_sibling_path(&game.join("a.r"));
        let t2 = temp_sibling_path(&game.join("a.r"));
        assert_ne!(t1, t2);

        // Partial official update touches ONLY a.r while b.r stays patched
        fs::write(game.join("a.r"), b"OFFICIAL-UPDATE-A").unwrap();
        let drifted = find_externally_modified_files(&game, &mf);
        assert_eq!(drifted, vec!["a.r".to_string()]);
        assert!(live_files_externally_updated(&game, &mf));
        assert!(run_restore(&game, &backup, false, None, None, false).is_err(), "partial drift must block unprobed auto-restore");
        assert_eq!(fs::read(game.join("a.r")).unwrap(), b"OFFICIAL-UPDATE-A");

        // Explicit discard with drift awareness must succeed (no CleanBackup deadlock)
        let msg = clean_backup_checked_with_drift(&backup, None, Some(&game)).unwrap();
        assert!(msg.contains("modified externally"), "got: {msg}");
        assert!(!backup.exists());

        // Stream-only version change rotates clean backup into backup_history
        let clean_mf = create_backup(&game, &backup, &["a.r".into()], "35381908", "35381908").unwrap();
        assert!(!clean_mf.commit_started);
        rotate_backup_history_versions(&backup, "35381908", "35390001", 3).unwrap();
        assert!(!backup.exists());
        assert_eq!(list_backup_history_oldest_first(&inst.join("backup_history")).len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn manifest_tracks_live_build_allows_restore_and_blocks_discard_for_3538223_vs_35381908() {
        let root = unique_tmp_dir("manifest_tracks_build");
        let game = root.join("game");
        let backup = root.join("backup");
        let rel_mf = "AzurPromiliaJP_Data/.res/raw_base_package/ManifestFiles/0release_raw_base_package_35381908.bytes";
        let rel_strm = "AzurPromiliaJP_Data/.res/raw_streaming_package/ManifestFiles/0release_raw_streaming_package_35381908.bytes";
        fs::create_dir_all(game.join("AzurPromiliaJP_Data/.res/raw_base_package/ManifestFiles")).unwrap();
        fs::create_dir_all(game.join("AzurPromiliaJP_Data/.res/raw_streaming_package/ManifestFiles")).unwrap();
        fs::write(game.join(rel_mf), b"ORIG-BASE-35381908").unwrap();
        fs::write(game.join(rel_strm), b"ORIG-STRM-35381908").unwrap();

        let mut mf = create_backup(
            &game,
            &backup,
            &[rel_mf.into(), rel_strm.into()],
            "3538223",
            "3538223",
        )
        .unwrap();
        fs::write(game.join(rel_mf), b"PATCHED-BASE-35381908").unwrap();
        fs::write(game.join(rel_strm), b"PATCHED-STRM-35381908").unwrap();
        mf.commit_started = true;
        mf.files[0].patched_sha256 = Some(file_sha256_hex(&game.join(rel_mf)).unwrap());
        mf.files[1].patched_sha256 = Some(file_sha256_hex(&game.join(rel_strm)).unwrap());
        save_manifest(&backup, &mf).unwrap();

        assert!(manifest_tracks_live_build(&mf, "35381908", "35381908"));
        assert!(!manifest_tracks_live_build(&mf, "3539999", "3539999"));
        assert!(!manifest_tracks_live_build(&mf, "35381908", "3539999"));

        // Active patched backup tracking live 35381908 MUST block discarding!
        assert!(clean_backup_checked_with_drift(&backup, Some(("35381908", "35381908")), Some(&game)).is_err());
        assert!(backup.is_dir());

        // True cross-version build (3539999) with overwritten game file blocks restore
        fs::write(game.join(rel_mf), b"OFFICIAL-3539999").unwrap();
        assert!(run_restore(&game, &backup, false, None, Some(("3539999", "3539999")), false).is_err());
        fs::write(game.join(rel_mf), b"PATCHED-BASE-35381908").unwrap();

        // External drift blocks restore even when filename tracks 35381908
        fs::write(game.join(rel_mf), b"EXTERNAL-UPDATE").unwrap();
        assert!(run_restore(&game, &backup, false, None, Some(("35381908", "35381908")), false).is_err());
        fs::write(game.join(rel_mf), b"PATCHED-BASE-35381908").unwrap();

        // Matching patched files + tracked 35381908 manifest restores cleanly!
        run_restore(&game, &backup, false, None, Some(("35381908", "35381908")), false).unwrap();
        assert_eq!(fs::read(game.join(rel_mf)).unwrap(), b"ORIG-BASE-35381908");
        assert_eq!(fs::read(game.join(rel_strm)).unwrap(), b"ORIG-STRM-35381908");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_version_restore_allows_intact_staged_manifest_and_blocks_overwritten_file() {
        let root = unique_tmp_dir("staged_manifest_restore");
        let game = root.join("game");
        let backup = root.join("backup");
        fs::create_dir_all(&game).unwrap();
        fs::write(game.join("bundle_a.r"), b"ORIG-A-35381908").unwrap();
        fs::write(game.join("bundle_b.r"), b"ORIG-B-35381908").unwrap();

        let mut mf = create_backup(
            &game,
            &backup,
            &["bundle_a.r".into(), "bundle_b.r".into()],
            "35381908",
            "35381908",
        )
        .unwrap();
        fs::write(game.join("bundle_a.r"), b"PATCHED-A-35381908").unwrap();
        fs::write(game.join("bundle_b.r"), b"PATCHED-B-35381908").unwrap();
        mf.commit_started = true;
        mf.files[0].patched_sha256 = Some(file_sha256_hex(&game.join("bundle_a.r")).unwrap());
        mf.files[1].patched_sha256 = Some(file_sha256_hex(&game.join("bundle_b.r")).unwrap());
        save_manifest(&backup, &mf).unwrap();

        // Case (b): Live build bumped AND a tracked file was overwritten by the game -> restore blocked
        fs::write(game.join("bundle_b.r"), b"OFFICIAL-HOTFIX-35620693").unwrap();
        assert!(!all_tracked_files_intact_on_disk(&game, &mf));
        assert!(run_restore(&game, &backup, false, None, Some(("35620693", "35620693")), false).is_err());
        assert_eq!(fs::read(game.join("bundle_b.r")).unwrap(), b"OFFICIAL-HOTFIX-35620693");

        // Case (a): Staged manifest bumped live build to 35620693 while all tracked files still match patched_sha256
        fs::write(game.join("bundle_b.r"), b"PATCHED-B-35381908").unwrap();
        assert!(all_tracked_files_intact_on_disk(&game, &mf));
        // Active restorable backup must NOT be discardable while patched files are still intact
        assert!(clean_backup_checked_with_drift(&backup, Some(("35620693", "35620693")), Some(&game)).is_err());
        // Restore succeeds cleanly across differing live build
        run_restore(&game, &backup, false, None, Some(("35620693", "35620693")), false).unwrap();
        assert_eq!(fs::read(game.join("bundle_a.r")).unwrap(), b"ORIG-A-35381908");
        assert_eq!(fs::read(game.join("bundle_b.r")).unwrap(), b"ORIG-B-35381908");

        let _ = fs::remove_dir_all(&root);
    }
}
