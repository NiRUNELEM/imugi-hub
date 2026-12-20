//! Centralized STRIDE security boundaries (zero extra crates):
//! - HTTPS-only anti-SSRF URL validation + bounded `curl.exe` (`--proto =https --proto-redir =https`)
//! - Mandatory 64-hex SHA-256 verification
//! - Anti-LOLBin & anti-Windows-system launcher executable guard
//! - Pre-extract Zip Slip, Zip Bomb, & Extension Allowlist guard via env-var PowerShell (zero command injection)

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

pub const MAX_REMOTE_BUNDLE_BYTES: u64 = 150 * 1024 * 1024; // 150 MB
pub const MAX_REMOTE_META_BYTES: u64 = 2 * 1024 * 1024; // 2 MB
pub const MAX_APP_RELEASE_BYTES: u64 = 250 * 1024 * 1024; // 250 MB

/// Resolves an executable under `%SystemRoot%\System32\<rel>` if present, preventing CWD/portable-dir binary planting.
pub fn system32_exe(rel: &str) -> PathBuf {
    if let Ok(root) = std::env::var("SystemRoot").or_else(|_| std::env::var("WINDIR")) {
        let cand = PathBuf::from(root).join("System32").join(rel);
        if cand.is_file() {
            return cand;
        }
    }
    PathBuf::from(rel)
}

/// Resolves an executable under `%SystemRoot%\<rel>` if present, preventing CWD/portable-dir binary planting.
pub fn windows_exe(rel: &str) -> PathBuf {
    if let Ok(root) = std::env::var("SystemRoot").or_else(|_| std::env::var("WINDIR")) {
        let cand = PathBuf::from(root).join(rel);
        if cand.is_file() {
            return cand;
        }
    }
    PathBuf::from(rel)
}

pub(crate) fn is_unc_or_device_path(raw: &str) -> bool {
    let norm = raw.trim().replace('\\', "/");
    let low = norm.to_ascii_lowercase();
    if low.starts_with("//?/unc/") || low.starts_with("/?/") || low.starts_with("/??/") {
        return true;
    }
    if let Some(after) = norm.strip_prefix("//?/") {
        let b = after.as_bytes();
        let is_drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/';
        return !is_drive;
    }
    norm.starts_with("//")
}

/// Suppresses console window creation (`CREATE_NO_WINDOW`) for background Windows child processes.
pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

const BLOCKED_EXES: &[&str] = &[
    "cmd", "powershell", "pwsh", "wscript", "cscript", "mshta", "rundll32",
    "regsvr32", "msiexec", "certutil", "bitsadmin", "explorer", "conhost",
    "schtasks", "wmic", "net", "net1", "sc", "reg", "taskkill", "forfiles",
    "pcalua", "odbcconf", "installutil", "msbuild", "csc", "vbc",
];

fn is_private_v4(a: Ipv4Addr) -> bool {
    let o = a.octets();
    o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 100 && (64..=127).contains(&o[1]))
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || o[0] >= 224
}

fn is_private_v6(a: Ipv6Addr) -> bool {
    let seg0 = a.segments()[0];
    a.is_loopback()
        || a.is_unspecified()
        || (seg0 & 0xfe00) == 0xfc00
        || (seg0 & 0xffc0) == 0xfe80
        || a.is_multicast()
        || a.to_ipv4_mapped().is_some_and(is_private_v4)
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => is_private_v6(v6),
    }
}

fn is_private_or_loopback_host(host: &str) -> bool {
    let h = host.trim().trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty()
        || h == "localhost" || h.ends_with(".localhost")
        || h.ends_with(".local") || h.ends_with(".internal")
    {
        return true;
    }
    if h.contains(':') {
        return match h.parse::<Ipv6Addr>() {
            Ok(a) => is_private_v6(a),
            Err(_) => true,
        };
    }
    // Alternate IPv4 notations (hex, octal, short, packed decimal) resolve differently in WinSock: reject outright.
    let labels: Vec<&str> = h.split('.').collect();
    let is_num_label = |p: &str| {
        !p.is_empty()
            && (p.bytes().all(|b| b.is_ascii_digit())
                || p.strip_prefix("0x").is_some_and(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_hexdigit())))
    };
    if labels.iter().all(|p| is_num_label(p)) {
        let canonical = labels.len() == 4
            && labels.iter().all(|p| p.len() <= 3 && (p.len() == 1 || !p.starts_with('0')) && p.parse::<u8>().is_ok());
        if !canonical {
            return true;
        }
        let o: Vec<u8> = labels.iter().filter_map(|p| p.parse().ok()).collect();
        return is_private_v4(Ipv4Addr::new(o[0], o[1], o[2], o[3]));
    }
    false
}

/// Validates that a remote URL is strictly `https://`, contains no control/whitespace/backslash/userinfo chars, and is not an SSRF target.
pub fn validate_https_url(url: &str) -> Result<(), String> {
    let u = url.trim();
    if u.is_empty() || u.contains('\\') || u.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Invalid URL characters".into());
    }
    let rest = u.strip_prefix("https://").ok_or_else(|| format!("Blocked non-HTTPS URL: {u}"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return Err("Blocked URL userinfo (@) in host authority".into());
    }
    let (host, port) = if authority.starts_with('[') {
        let Some((bracketed, after)) = authority.split_once(']') else {
            return Err(format!("Malformed IPv6 host authority: {authority}"));
        };
        let port = if let Some(ps) = after.strip_prefix(':') {
            let p = ps.parse::<u16>().map_err(|_| format!("Invalid port in URL: {authority}"))?;
            if p == 0 { return Err(format!("Invalid port in URL: {authority}")); }
            p
        } else if after.is_empty() {
            443
        } else {
            return Err(format!("Malformed host authority: {authority}"));
        };
        (bracketed.trim_start_matches('['), port)
    } else if let Some((h, ps)) = authority.split_once(':') {
        let p = ps.parse::<u16>().map_err(|_| format!("Invalid port in URL: {authority}"))?;
        if p == 0 { return Err(format!("Invalid port in URL: {authority}")); }
        (h, p)
    } else {
        (authority, 443)
    };
    if is_private_or_loopback_host(host) {
        return Err(format!("Blocked private/loopback host (anti-SSRF): {host}"));
    }
    if host.parse::<IpAddr>().is_err() {
        if let Ok(addrs) = (host, port).to_socket_addrs() {
            for addr in addrs {
                if is_private_ip(addr.ip()) {
                    return Err(format!("Blocked private/loopback resolved IP (anti-SSRF): {host} -> {}", addr.ip()));
                }
            }
        }
    }
    Ok(())
}

/// Strictly pins the official GitHub Releases API feed URL to `https://api.github.com/repos/<owner>/<repo>/releases/latest`.
pub fn validate_official_release_feed_url(url: &str, owner: &str, repo: &str) -> Result<(), String> {
    if owner.trim().is_empty() || repo.trim().is_empty() {
        return Err("Official release owner/repo is not configured".into());
    }
    validate_https_url(url)?;
    let stable = format!("https://api.github.com/repos/{}/{}/releases/latest", owner.trim(), repo.trim());
    let alpha = format!("https://api.github.com/repos/{}/{}/releases?per_page=10", owner.trim(), repo.trim());
    let trimmed = url.trim();
    if !trimmed.eq_ignore_ascii_case(&stable) && !trimmed.eq_ignore_ascii_case(&alpha) {
        return Err("Blocked unapproved app update feed URL (pinned to official GitHub Releases)".into());
    }
    Ok(())
}

/// Strictly pins app release asset downloads (`.exe`, `SHA256SUMS.txt`, `.sig`) to the official GitHub repository
/// or GitHub's immutable release asset CDN (`objects.githubusercontent.com` / `release-assets.githubusercontent.com`).
pub fn validate_official_release_asset_url(url: &str, owner: &str, repo: &str) -> Result<(), String> {
    if owner.trim().is_empty() || repo.trim().is_empty() {
        return Err("Official release owner/repo is not configured".into());
    }
    validate_https_url(url)?;
    let low = url.trim().to_ascii_lowercase();
    let pinned_repo = format!("https://github.com/{}/{}/releases/download/", owner.trim().to_ascii_lowercase(), repo.trim().to_ascii_lowercase());
    let allowed = low.starts_with(&pinned_repo)
        || low.starts_with("https://objects.githubusercontent.com/")
        || low.starts_with("https://release-assets.githubusercontent.com/");
    if !allowed {
        return Err(format!("Blocked untrusted app release asset origin: {url}"));
    }
    Ok(())
}

/// Verifies a Windows PE32+ (x64) GUI executable header (`MZ`, `PE\0\0`, `AMD64`, `PE32+`, `WINDOWS_GUI`).
pub fn validate_pe_x64_gui_exe(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 128 || !bytes.starts_with(b"MZ") {
        return Err("Staged update is not a valid Windows executable (missing MZ header)".into());
    }
    let pe_off = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    if pe_off.checked_add(24 + 70).is_none_or(|end| end > bytes.len()) {
        return Err("Corrupt or truncated PE header in staged update".into());
    }
    if &bytes[pe_off..pe_off + 4] != b"PE\0\0" {
        return Err("Invalid PE signature in staged update".into());
    }
    let machine = u16::from_le_bytes([bytes[pe_off + 4], bytes[pe_off + 5]]);
    if machine != 0x8664 {
        return Err(format!("Unsupported CPU architecture in staged update (expected x64 0x8664, got 0x{machine:04x})"));
    }
    let opt = pe_off + 24;
    let magic = u16::from_le_bytes([bytes[opt], bytes[opt + 1]]);
    if magic != 0x020B {
        return Err(format!("Expected PE32+ x64 executable (got magic 0x{magic:04x})"));
    }
    let subsystem = u16::from_le_bytes([bytes[opt + 68], bytes[opt + 69]]);
    if subsystem != 2 {
        return Err(format!("Expected Windows GUI executable (subsystem 2), got subsystem {subsystem}"));
    }
    Ok(())
}

fn decode_hex_fixed<const N: usize>(raw: &str) -> Result<[u8; N], String> {
    let s = raw.trim();
    if s.len() != N * 2 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Expected {}-char hex value", N * 2));
    }
    let mut out = [0u8; N];
    for i in 0..N {
        out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Canonical Ed25519 release payload binding app identity, semver version, and exact artifact SHA-256.
pub fn canonical_release_message(version: &str, sha256_hex: &str) -> String {
    let ver = version.trim().trim_start_matches(['v', 'V']);
    format!("imugi-hub-release-v1\nversion={ver}\nsha256={}\n", sha256_hex.trim().to_ascii_lowercase())
}

#[cfg(windows)]
fn fill_os_csprng(buf: &mut [u8]) -> Result<(), String> {
    #[link(name = "bcrypt")]
    extern "system" {
        fn BCryptGenRandom(h_alg: *mut core::ffi::c_void, pb_buf: *mut u8, cb_buf: u32, dw_flags: u32) -> i32;
    }
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let status = unsafe { BCryptGenRandom(core::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status == 0 { Ok(()) } else { Err(format!("BCryptGenRandom failed (NTSTATUS 0x{status:08x})")) }
}

/// Generates a fresh Ed25519 release signing keypair `(private_hex_64, public_hex_64)` via Windows CSPRNG.
pub fn generate_ed25519_keypair() -> Result<(String, String), String> {
    let mut seed = [0u8; 32];
    #[cfg(windows)]
    fill_os_csprng(&mut seed)?;
    #[cfg(not(windows))]
    return Err("OS CSPRNG keygen is only enabled on Windows".into());
    let sk = SigningKey::from_bytes(&seed);
    let pk = sk.verifying_key();
    let out = (encode_hex(&sk.to_bytes()), encode_hex(pk.as_bytes()));
    seed.fill(0);
    Ok(out)
}

/// Produces a deterministic detached Ed25519 `.sig` document for a release artifact.
pub fn sign_ed25519_release(privkey_hex: &str, version: &str, sha256_hex: &str) -> Result<String, String> {
    validate_sha256_hex(sha256_hex)?;
    let mut seed = decode_hex_fixed::<32>(privkey_hex).map_err(|_| "Invalid 64-hex Ed25519 private key".to_string())?;
    let sk = SigningKey::from_bytes(&seed);
    seed.fill(0);
    let msg = canonical_release_message(version, sha256_hex);
    let sig = sk.sign(msg.as_bytes());
    Ok(format!("{msg}sig={}\n", encode_hex(&sig.to_bytes())))
}

/// Strictly verifies a detached Ed25519 release signature (`verify_strict`, immune to small-order malleability).
pub fn verify_ed25519_release_sig(pubkey_hex: &str, version: &str, sha256_hex: &str, sig_text: &str) -> Result<(), String> {
    validate_sha256_hex(sha256_hex)?;
    let pk_bytes = decode_hex_fixed::<32>(pubkey_hex).map_err(|_| "Invalid embedded Ed25519 public key".to_string())?;
    let vk = VerifyingKey::from_bytes(&pk_bytes).map_err(|e| format!("Invalid Ed25519 public key: {e}"))?;
    let sig_hex = sig_text
        .lines()
        .map(str::trim)
        .find_map(|ln| {
            let candidate = ln.strip_prefix("sig=").or_else(|| ln.strip_prefix("SIG=")).unwrap_or(ln).trim();
            (candidate.len() == 128 && candidate.bytes().all(|b| b.is_ascii_hexdigit())).then_some(candidate)
        })
        .ok_or_else(|| "Release signature file missing valid 128-hex Ed25519 signature".to_string())?;
    let sig_bytes = decode_hex_fixed::<64>(sig_hex)?;
    let sig = Signature::from_bytes(&sig_bytes);
    let msg = canonical_release_message(version, sha256_hex);
    vk.verify_strict(msg.as_bytes(), &sig)
        .map_err(|_| "Ed25519 release signature verification FAILED — refusing untrusted update".to_string())
}

/// Enforces Origin Isolation: an `https://` manifest may NEVER redirect/reference a local `file://` resource.
pub fn enforce_origin_isolation(source_url: &str, child_url: &str) -> Result<(), String> {
    let src_https = source_url.trim().starts_with("https://");
    if src_https && !child_url.trim().starts_with("https://") {
        return Err(format!("Blocked cross-origin pivot from HTTPS source to non-HTTPS URL: {child_url}"));
    }
    if child_url.trim().starts_with("https://") {
        validate_https_url(child_url)?;
    }
    Ok(())
}

pub fn validate_sha256_hex(sha: &str) -> Result<(), String> {
    let s = sha.trim();
    if s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("Missing or invalid 64-hex SHA-256 checksum (mandatory for remote packages)".into())
    }
}

/// Validates a Catalog or Package Source URL before saving or fetching:
/// - `https://`: passes strict anti-SSRF host checks
/// - `file://`: blocks UNC network shares (`\\host` / `//host`, preventing SMB NTLM leaks) and requires `.json`
/// - relative local path: blocks `..` traversal and requires `.json`
pub fn validate_catalog_source_url(raw: &str) -> Result<(), String> {
    let u = raw.trim();
    if u.is_empty() || u.contains('<') || u.contains('>') || u.chars().any(char::is_control) {
        return Err("Invalid source URL".into());
    }
    if u.starts_with("https://") {
        validate_https_url(u)?;
        let path_part = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
        const BLOCKED_REMOTE_EXTS: &[&str] = &[
            ".exe", ".dll", ".bat", ".cmd", ".ps1", ".msi", ".scr", ".vbs", ".com", ".pif", ".hta",
        ];
        if BLOCKED_REMOTE_EXTS.iter().any(|ext| path_part.ends_with(ext)) {
            return Err(format!("Blocked executable/script URL as catalog source: {u}"));
        }
        return Ok(());
    }
    if u.starts_with("http://") {
        return Err("Blocked insecure http:// source (HTTPS required)".into());
    }
    if let Some(rest) = u.strip_prefix("file://") {
        let low = rest.replace('\\', "/");
        if low.starts_with("//") || low.starts_with("\\\\") || rest.contains("..") {
            return Err("Blocked UNC network share or traversal in file:// source".into());
        }
        if !low.to_ascii_lowercase().ends_with(".json") {
            return Err("Local catalog/package source must be a .json file".into());
        }
        return Ok(());
    }
    if u.contains("..") || u.starts_with('/') || u.starts_with('\\') || !u.to_ascii_lowercase().ends_with(".json") {
        return Err("Source must be https://, file://<local>.json, or a relative .json path".into());
    }
    Ok(())
}

/// Rejects malicious LOLBin or path-traversal executable names inside untrusted Catalog Instance JSON.
pub fn validate_recipe_exe_names(exe_name: &str, launcher_exe_name: &str) -> Result<(), String> {
    for raw in [exe_name, launcher_exe_name] {
        let name = raw.trim();
        if name.is_empty() { continue; }
        if name.contains('/') || name.contains('\\') || name.contains("..")
            || name.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | ';' | '|' | '&' | '<' | '>'))
        {
            return Err(format!("Blocked unsafe characters in recipe executable: {name}"));
        }
        if !name.to_ascii_lowercase().ends_with(".exe") {
            return Err(format!("Blocked non-.exe executable in catalog recipe: {name}"));
        }
        let stem = Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        if BLOCKED_EXES.contains(&stem.as_str()) {
            return Err(format!("Blocked system/shell executable in catalog recipe: {name}"));
        }
    }
    Ok(())
}

/// Validates a configured executable path string (`game_exe` / `launcher_exe`) without requiring the file to exist yet.
/// Rejects UNC/device paths, parent-dir traversal, non-.exe extensions, LOLBin stems, and Windows system directories.
pub fn validate_exe_path_string(raw: &str) -> Result<(), String> {
    let t = raw.trim();
    if t.is_empty() { return Ok(()); }
    if t.contains('\0') || is_unc_or_device_path(t) {
        return Err(format!("Blocked unsafe/UNC executable path: {t}"));
    }
    let p = Path::new(t);
    if p.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err(format!("Blocked path traversal in executable path: {t}"));
    }
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case("exe") {
        return Err(format!("Blocked non-.exe executable path: {t}"));
    }
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if BLOCKED_EXES.contains(&stem.as_str()) {
        return Err(format!("Blocked system/shell executable: {stem}.exe"));
    }
    let low = t.to_ascii_lowercase().replace('/', "\\");
    if low.contains("\\windows\\") || low.contains("\\system32\\") || low.contains("\\syswow64\\") {
        return Err(format!("Blocked Windows system directory binary: {t}"));
    }
    Ok(())
}

/// Strict anti-LOLBin & anti-system-binary guard before launching or UAC-elevating any launcher executable.
pub fn validate_launcher_exe(exe: &Path) -> Result<(), String> {
    if is_unc_or_device_path(&exe.to_string_lossy()) {
        return Err(format!("Blocked network/UNC launcher path: {}", exe.display()));
    }
    if !exe.is_file() {
        return Err(format!("Official Launcher not found: {}", exe.display()));
    }
    let ext = exe.extension().and_then(|e| e.to_str()).unwrap_or("");
    if !ext.eq_ignore_ascii_case("exe") {
        return Err(format!("Blocked non-.exe launcher target: {}", exe.display()));
    }
    let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if BLOCKED_EXES.contains(&stem.as_str()) {
        return Err(format!("Blocked system/shell executable: {}.exe", stem));
    }
    let canon = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let low = canon.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    if low.contains("\\windows\\") || low.contains("\\system32\\") || low.contains("\\syswow64\\") {
        return Err(format!("Blocked Windows system directory binary: {}", exe.display()));
    }
    Ok(())
}

/// Returns true when an error string represents an offline / unreachable network condition.
pub fn is_offline_network_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    low.contains("offline or unreachable")
        || low.contains("could not resolve host")
        || low.contains("failed to connect")
        || low.contains("timed out")
        || low.contains("connection refused")
}

/// Normalizes raw HTTP / curl / OS errors into calm, human-friendly single-line messages for UI display.
/// Full technical details remain preserved in Diagnostics logs.
pub fn humanize_user_error(raw: &str) -> String {
    let first = raw.lines().next().unwrap_or(raw).trim();
    let low = first.to_ascii_lowercase();
    if is_offline_network_error(&low) {
        return "Network unreachable — check your internet connection and try again".into();
    }
    if low.contains("429") || low.contains("rate limit") {
        return "GitHub API rate limit reached (HTTP 429) — wait a few minutes and retry".into();
    }
    if low.contains("404") || low.contains("not found") && low.contains("http") {
        return "Resource not found on remote source (HTTP 404)".into();
    }
    if low.contains("403") || low.contains("401") {
        return "Remote source denied access (HTTP 401/403)".into();
    }
    if low.contains("500") || low.contains("502") || low.contains("503") || low.contains("504") {
        return "Remote server is temporarily unavailable (HTTP 5xx) — try again shortly".into();
    }
    if low.contains("ssl") || low.contains("tls") || low.contains("certificate") {
        return "Secure HTTPS connection failed (TLS certificate check)".into();
    }
    if low.contains("sha-256") || low.contains("sha256") || low.contains("signature") {
        return "Integrity check failed — downloaded file was discarded for safety".into();
    }
    if low.contains("access is denied") || low.contains("os error 5") {
        return "Permission denied — close the game or run with sufficient folder access".into();
    }
    if low.contains("being used by another process") || low.contains("os error 32") {
        return "File is in use — close the game and Official Launcher first".into();
    }
    first.to_string()
}

/// Parses a `curl.exe -#` progress meter segment (e.g. `#### 42.3%`) into `[0.0..=1.0]`.
pub(crate) fn parse_curl_progress_pct(segment: &str) -> Option<f32> {
    let trimmed = segment.trim();
    let without_pct = trimmed.strip_suffix('%')?;
    let num_str = without_pct
        .rsplit(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .filter(|s| !s.is_empty())?;
    let val: f32 = num_str.parse().ok()?;
    if !val.is_finite() { return None; }
    Some((val / 100.0).clamp(0.0, 1.0))
}

static CURL_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

const FORBIDDEN_PROBE_HEADERS: &[&str] = &[
    "host",
    "cookie",
    "set-cookie",
    "authorization",
    "proxy-authorization",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
];
const MAX_PROBE_HEADERS: usize = 6;
const MAX_PROBE_HEADER_CHARS: usize = 256;
const MAX_PROBE_BODY_BYTES: usize = 1024;

#[derive(Clone, Debug, Default)]
pub struct HttpProbeResponse {
    pub status: u16,
    pub bytes: Vec<u8>,
    pub headers: std::collections::BTreeMap<String, String>,
    pub not_modified: bool,
    pub retry_after_secs: Option<u64>,
}

/// Validates STRIDE header blocklist, header count/length caps, and body byte cap for remote probes.
pub fn validate_http_probe_params(
    headers: &std::collections::BTreeMap<String, String>,
    body: Option<&str>,
) -> Result<(), String> {
    if headers.len() > MAX_PROBE_HEADERS {
        return Err(format!(
            "Too many HTTP headers in remote probe (max {MAX_PROBE_HEADERS})"
        ));
    }
    for (k, v) in headers {
        let kt = k.trim();
        if kt.is_empty()
            || kt.chars().count() > MAX_PROBE_HEADER_CHARS
            || kt.chars().any(|c| c.is_control() || c == ':')
            || v.chars().count() > MAX_PROBE_HEADER_CHARS
            || v.chars().any(char::is_control)
        {
            return Err("Invalid HTTP header name or value in remote probe".into());
        }
        let kl = kt.to_ascii_lowercase();
        if FORBIDDEN_PROBE_HEADERS.contains(&kl.as_str()) {
            return Err(format!("Blocked forbidden HTTP header in remote probe: {kt}"));
        }
    }
    if let Some(b) = body {
        if b.len() > MAX_PROBE_BODY_BYTES {
            return Err(format!(
                "Remote probe body exceeds {MAX_PROBE_BODY_BYTES} bytes"
            ));
        }
    }
    Ok(())
}

pub(crate) fn classify_probe_http_response(
    status: u16,
    bytes: Vec<u8>,
    headers: std::collections::BTreeMap<String, String>,
) -> Result<HttpProbeResponse, String> {
    if status == 304 {
        return Ok(HttpProbeResponse {
            status: 304,
            bytes: Vec::new(),
            headers,
            not_modified: true,
            retry_after_secs: None,
        });
    }
    if matches!(status, 401 | 403 | 429) || (500..600).contains(&status) {
        let retry_after_secs = headers
            .get("retry-after")
            .and_then(|v| v.trim().parse::<u64>().ok());
        return Ok(HttpProbeResponse {
            status,
            bytes: Vec::new(),
            headers,
            not_modified: false,
            retry_after_secs,
        });
    }
    if (200..300).contains(&status) {
        return Ok(HttpProbeResponse {
            status,
            bytes,
            headers,
            not_modified: false,
            retry_after_secs: None,
        });
    }
    Err(format!("HTTPS fetch failed (HTTP {status})"))
}

#[derive(Clone, Debug, Default)]
struct CurlRequestOpts<'a> {
    method: Option<&'a str>,
    headers: Option<&'a std::collections::BTreeMap<String, String>>,
    body: Option<&'a str>,
    if_none_match: Option<&'a str>,
    if_modified_since: Option<&'a str>,
    capture_headers: bool,
    probe_mode: bool,
}

fn parse_http_response_headers(raw: &str) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with("HTTP/") {
            map.clear();
            continue;
        }
        if let Some((k, v)) = t.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if !key.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}

/// Hardened HTTPS-only fetch with hop-by-hop redirect re-validation (never delegates `-L` blindly to curl).
fn curl_https_bytes_inner(
    url: &str,
    timeout_secs: &str,
    max_bytes: u64,
    opts: &CurlRequestOpts<'_>,
    mut on_progress: Option<&mut dyn FnMut(f32)>,
) -> Result<HttpProbeResponse, String> {
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{SystemTime, UNIX_EPOCH};

    const MAX_REDIRECT_HOPS: usize = 5;
    let mut cur_url = url.trim().to_string();
    let max_s = max_bytes.to_string();
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let seq = CURL_TMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let tmp_path = std::env::temp_dir().join(format!("imugi_dl_{}_{ns}_{seq}.tmp", std::process::id()));
    let hdr_path = std::env::temp_dir().join(format!("imugi_dl_{}_{ns}_{seq}.hdr", std::process::id()));
    let tmp_s = tmp_path.to_string_lossy().to_string();
    let hdr_s = hdr_path.to_string_lossy().to_string();

    if let Some(hdrs) = opts.headers {
        for (k, v) in hdrs {
            if k.trim().is_empty()
                || k.chars().any(|c| c.is_control() || c == ':')
                || v.chars().any(char::is_control)
            {
                return Err("Invalid HTTP header name or value".into());
            }
        }
    }
    let req_method = opts.method.map(str::trim).filter(|s| !s.is_empty()).map(str::to_ascii_uppercase);
    if let Some(ref m) = req_method {
        if !matches!(m.as_str(), "GET" | "HEAD" | "POST") {
            return Err(format!("Unsupported HTTP method for remote probe: {m}"));
        }
    }

    for hop in 0..=MAX_REDIRECT_HOPS {
        validate_https_url(&cur_url)?;
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_file(&hdr_path);

        let mut cmd = Command::new(system32_exe("curl.exe"));
        no_window(&mut cmd);
        if on_progress.is_some() {
            cmd.args(["-S", "-#"]);
        } else {
            cmd.args(["-sS"]);
        }
        cmd.args([
            "--proto", "=https",
            "--tlsv1.2",
            "--connect-timeout", "4",
            "--max-time", timeout_secs,
            "--max-filesize", &max_s,
            "-o", &tmp_s,
            "-w", "%{http_code}\n%{redirect_url}",
        ]);
        if opts.capture_headers {
            cmd.args(["-D", &hdr_s]);
        }
        if let Some(ref m) = req_method {
            if m == "HEAD" {
                cmd.arg("-I");
            } else if m != "GET" {
                cmd.args(["-X", m]);
            }
        }
        if let Some(body) = opts.body {
            if !body.is_empty() {
                cmd.args(["--data-raw", body]);
            }
        }
        if let Some(hdrs) = opts.headers {
            for (k, v) in hdrs {
                cmd.args(["-H", &format!("{}: {}", k.trim(), v.trim())]);
            }
        }
        if let Some(inm) = opts.if_none_match.map(str::trim).filter(|s| !s.is_empty() && s.len() <= MAX_PROBE_HEADER_CHARS && !s.chars().any(char::is_control)) {
            cmd.args(["-H", &format!("If-None-Match: {inm}")]);
        }
        if let Some(ims) = opts.if_modified_since.map(str::trim).filter(|s| !s.is_empty() && s.len() <= MAX_PROBE_HEADER_CHARS && !s.chars().any(char::is_control)) {
            cmd.args(["-H", &format!("If-Modified-Since: {ims}")]);
        }
        if cur_url.to_ascii_lowercase().starts_with("https://api.github.com/") {
            cmd.args(["-H", "Cache-Control: no-cache", "-H", "Accept: application/vnd.github+json"]);
        }
        cmd.args(["--", &cur_url])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| format!("Network request failed: {e}"))?;
        let mut last_err_line = String::new();
        let mut last_emitted: f32 = -1.0;

        if let Some(mut stderr) = child.stderr.take() {
            let mut buf = [0u8; 512];
            let mut cur = Vec::with_capacity(256);
            let mut handle_seg = |seg: &[u8]| {
                let text = String::from_utf8_lossy(seg);
                if let Some(ref mut cb) = on_progress {
                    if let Some(frac) = parse_curl_progress_pct(&text) {
                        if frac > last_emitted + 0.004 || (frac >= 1.0 && last_emitted < 1.0) {
                            last_emitted = frac;
                            cb(frac);
                        }
                        return;
                    }
                }
                let t = text.trim();
                if !t.is_empty() && !t.chars().all(|c| matches!(c, '#' | '=' | ' ' | '-')) {
                    last_err_line = t.to_string();
                }
            };
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 { break; }
                for &b in &buf[..n] {
                    if b == b'\r' || b == b'\n' {
                        if !cur.is_empty() {
                            handle_seg(&cur);
                            cur.clear();
                        }
                    } else if cur.len() < 1024 {
                        cur.push(b);
                    }
                }
            }
            if !cur.is_empty() {
                handle_seg(&cur);
            }
        }

        let mut meta_out = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_string(&mut meta_out);
        }

        let status = child.wait().map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::remove_file(&hdr_path);
            format!("Network request failed: {e}")
        })?;
        if !status.success() {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::remove_file(&hdr_path);
            let code = status.code().unwrap_or(-1);
            if matches!(code, 6 | 7 | 28) || is_offline_network_error(&last_err_line) {
                return Err(format!("Offline or unreachable host ({cur_url})"));
            }
            return Err(format!("HTTPS fetch failed ({last_err_line})"));
        }

        let mut lines = meta_out.lines();
        let http_code: u16 = lines.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        let redir_url = lines.next().unwrap_or("").trim();

        if matches!(http_code, 301 | 302 | 303 | 307 | 308) {
            let _ = fs::remove_file(&tmp_path);
            let _ = fs::remove_file(&hdr_path);
            if redir_url.is_empty() {
                return Err(format!("HTTPS redirect missing Location header (HTTP {http_code})"));
            }
            if hop >= MAX_REDIRECT_HOPS {
                return Err("Too many HTTPS redirects (limit 5)".into());
            }
            validate_https_url(redir_url)?;
            cur_url = redir_url.to_string();
            continue;
        }
        let resp_headers = if opts.capture_headers {
            fs::read_to_string(&hdr_path)
                .map(|raw| parse_http_response_headers(&raw))
                .unwrap_or_default()
        } else {
            std::collections::BTreeMap::new()
        };
        let _ = fs::remove_file(&hdr_path);

        if opts.probe_mode && (http_code == 304 || matches!(http_code, 401 | 403 | 429) || (500..600).contains(&http_code)) {
            let _ = fs::remove_file(&tmp_path);
            return classify_probe_http_response(http_code, Vec::new(), resp_headers);
        }
        if !(200..300).contains(&http_code) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("HTTPS fetch failed (HTTP {http_code})"));
        }

        let bytes = if req_method.as_deref() == Some("HEAD") && !tmp_path.is_file() {
            Vec::new()
        } else {
            let meta = fs::metadata(&tmp_path).map_err(|e| {
                let _ = fs::remove_file(&tmp_path);
                format!("Failed to inspect downloaded payload: {e}")
            })?;
            if meta.len() > max_bytes {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!("Remote payload exceeds safety limit ({max_bytes} bytes)"));
            }
            let b = fs::read(&tmp_path).map_err(|e| {
                let _ = fs::remove_file(&tmp_path);
                format!("Failed to read downloaded payload: {e}")
            })?;
            let _ = fs::remove_file(&tmp_path);
            b
        };
        if let Some(ref mut cb) = on_progress {
            if last_emitted < 1.0 {
                cb(1.0);
            }
        }
        return Ok(HttpProbeResponse {
            status: http_code,
            bytes,
            headers: resp_headers,
            not_modified: false,
            retry_after_secs: None,
        });
    }

    let _ = fs::remove_file(&tmp_path);
    let _ = fs::remove_file(&hdr_path);
    Err("Too many HTTPS redirects (limit 5)".into())
}

/// Hardened HTTPS-only version probe supporting conditional caching (`If-None-Match` / `If-Modified-Since`),
/// `HTTP 304` handling, and structured rate-limit/error responses (`429`/`401`/`403`/`5xx` + `Retry-After`).
#[allow(clippy::too_many_arguments)]
pub fn curl_https_probe(
    url: &str,
    method: Option<&str>,
    headers: &std::collections::BTreeMap<String, String>,
    body: Option<&str>,
    if_none_match: Option<&str>,
    if_modified_since: Option<&str>,
    timeout_secs: &str,
    max_bytes: u64,
) -> Result<HttpProbeResponse, String> {
    validate_http_probe_params(headers, body)?;
    let opts = CurlRequestOpts {
        method,
        headers: (!headers.is_empty()).then_some(headers),
        body,
        if_none_match,
        if_modified_since,
        capture_headers: true,
        probe_mode: true,
    };
    curl_https_bytes_inner(url, timeout_secs, max_bytes, &opts, None)
}

/// Hardened HTTPS-only fetch with streaming download progress (`0.0..=1.0`).
/// Validates every redirect hop through `validate_https_url` before following.
pub fn curl_https_bytes_with_progress(
    url: &str,
    timeout_secs: &str,
    max_bytes: u64,
    on_progress: &mut dyn FnMut(f32),
) -> Result<Vec<u8>, String> {
    curl_https_bytes_inner(url, timeout_secs, max_bytes, &CurlRequestOpts::default(), Some(on_progress))
        .map(|r| r.bytes)
}

/// Hardened HTTPS-only fetch: enforces TLS 1.2+, fast connect timeout (4s), hop-by-hop anti-SSRF redirect validation, and oversized response caps.
pub fn curl_https_bytes(url: &str, timeout_secs: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    curl_https_bytes_inner(url, timeout_secs, max_bytes, &CurlRequestOpts::default(), None)
        .map(|r| r.bytes)
}

/// Env-var parameterized Zip creator (zero PowerShell string interpolation).
pub fn safe_zip_dir(src_dir: &Path, dst_zip: &Path) -> Result<(), String> {
    if let Some(p) = dst_zip.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
    if dst_zip.exists() { let _ = fs::remove_file(dst_zip); }
    const PS_ZIP: &str = "Add-Type -AssemblyName System.IO.Compression.FileSystem; [System.IO.Compression.ZipFile]::CreateFromDirectory($env:IMUGI_ZIP_SRC, $env:IMUGI_ZIP_DST, [System.IO.Compression.CompressionLevel]::Optimal, $false)";
    let mut cmd = Command::new(system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    no_window(&mut cmd)
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", PS_ZIP])
        .env("IMUGI_ZIP_SRC", src_dir)
        .env("IMUGI_ZIP_DST", dst_zip);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to invoke ZipFile: {e}"))?;
    if !out.status.success() {
        return Err(format!("Zip export failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(())
}

fn safe_unzip_with_mode(src_zip: &Path, dst_dir: &Path, mode: &str) -> Result<(), String> {
    if dst_dir.exists() { let _ = fs::remove_dir_all(dst_dir); }
    fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    const PS_UNZIP: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$dst = [System.IO.Path]::GetFullPath($env:IMUGI_ZIP_DST)
if (-not $dst.EndsWith('\')) { $dst += '\' }
$mode = $env:IMUGI_ZIP_MODE
$packExt = @('.json','.jsonl','.gz','.ttf','.otf','.png','.webp','.jpg','.jpeg','.bmp','.txt','.md','.r','.bytes','.hash','.pak','.ucas','.utoc','.assets','.bundle','.resource','.ress','.csv','.tsv','.xml','.yaml','.yml','.ini','.cfg','.ftl','.po','.mo')
$addonExt = @('.json','.webp','.png','.jpg','.jpeg','.ftl','.txt','.md')
$appExt = @('.exe','.json','.txt','.md')
$maxEntries = if ($mode -eq 'pack') { 2000 } elseif ($mode -eq 'addon') { 500 } else { 50 }
$maxBytes = if ($mode -eq 'pack') { 1073741824 } else { 134217728 }
$zip = [System.IO.Compression.ZipFile]::OpenRead($env:IMUGI_ZIP_SRC)
try {
  if ($zip.Entries.Count -gt $maxEntries) { [Console]::Error.WriteLine("Zip entry limit exceeded (>$maxEntries)"); exit 1 }
  [long]$total = 0
  foreach ($e in $zip.Entries) {
    $name = $e.FullName -replace '/', '\'
    if ([string]::IsNullOrEmpty($name) -or $name.StartsWith('\') -or $name.Contains(':') -or $name.Contains('..')) { [Console]::Error.WriteLine("Blocked Zip Slip entry: $($e.FullName)"); exit 1 }
    if ($name.EndsWith('\')) { continue }
    $ext = [System.IO.Path]::GetExtension($name).ToLowerInvariant()
    $ok = if ($mode -eq 'pack') { $packExt -contains $ext }
      elseif ($mode -eq 'addon') { (($ext -eq '.exe') -and $name.ToLowerInvariant().StartsWith('bin\') -and ($name.Split('\').Count -eq 2)) -or ($addonExt -contains $ext) }
      else { $appExt -contains $ext }
    if (-not $ok) { [Console]::Error.WriteLine("Blocked disallowed file in zip: $($e.FullName)"); exit 1 }
    $total += $e.Length
    if ($total -gt $maxBytes) { [Console]::Error.WriteLine("Zip bomb limit exceeded"); exit 1 }
    $full = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($dst, $name))
    if (-not $full.StartsWith($dst, [System.StringComparison]::OrdinalIgnoreCase)) { [Console]::Error.WriteLine("Blocked Zip Slip target: $($e.FullName)"); exit 1 }
  }
  [long]$writtenTotal = 0
  $buf = New-Object byte[] 65536
  foreach ($e in $zip.Entries) {
    $name = $e.FullName -replace '/', '\'
    if ($name.EndsWith('\')) { continue }
    $full = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($dst, $name))
    $parent = [System.IO.Path]::GetDirectoryName($full)
    [System.IO.Directory]::CreateDirectory($parent) | Out-Null
    $inStream = $e.Open()
    $outStream = [System.IO.File]::Create($full)
    try {
      while (($n = $inStream.Read($buf, 0, $buf.Length)) -gt 0) {
        $writtenTotal += $n
        if ($writtenTotal -gt $maxBytes) {
          [Console]::Error.WriteLine("Zip bomb limit exceeded (actual stream size)")
          exit 1
        }
        $outStream.Write($buf, 0, $n)
      }
    } finally {
      $outStream.Dispose()
      $inStream.Dispose()
    }
  }
} finally { $zip.Dispose() }
"#;
    let mut cmd = Command::new(system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    no_window(&mut cmd)
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", PS_UNZIP])
        .env("IMUGI_ZIP_SRC", src_zip)
        .env("IMUGI_ZIP_DST", dst_dir)
        .env("IMUGI_ZIP_MODE", mode);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to invoke Unzip: {e}"))?;
    if !out.status.success() {
        let _ = fs::remove_dir_all(dst_dir);
        let msg = String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("Unknown unzip error").trim().to_string();
        return Err(format!("Blocked/failed zip extract: {msg}"));
    }
    Ok(())
}

/// Pre-extract hardened Zip extractor for language packs & recipes (blocks executables/scripts/Zip Slip/Zip Bombs).
pub fn safe_unzip_allowlisted(src_zip: &Path, dst_dir: &Path) -> Result<(), String> {
    safe_unzip_with_mode(src_zip, dst_dir, "pack")
}

/// Hardened `.imugi-addon.zip` extractor: data/metadata + `bin/<worker>.exe` ONLY.
pub fn safe_unzip_addon_bundle(src_zip: &Path, dst_dir: &Path) -> Result<(), String> {
    safe_unzip_with_mode(src_zip, dst_dir, "addon")
}

/// Hardened App Release `.zip` extractor (invoked ONLY after 64-hex SHA-256 verification): `.exe` + metadata ONLY.
pub fn safe_unzip_app_release(src_zip: &Path, dst_dir: &Path) -> Result<(), String> {
    safe_unzip_with_mode(src_zip, dst_dir, "app_release")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ssrf_http_and_origin_pivot() {
        assert!(validate_https_url("https://raw.githubusercontent.com/org/repo/main/channel.json").is_ok());
        assert!(validate_https_url("http://example.com/a.json").is_err());
        assert!(validate_https_url("https://127.0.0.1/admin").is_err());
        assert!(validate_https_url("https://localhost:8080/a").is_err());
        assert!(validate_https_url("https://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_https_url("https://192.168.1.1/router").is_err());
        assert!(validate_https_url("https://[::ffff:127.0.0.1]/a").is_err());
        assert!(validate_https_url("https://2130706433/a").is_err());
        assert!(validate_https_url("https://100.64.0.1/a").is_err());
        assert!(validate_https_url("https://127.1/a").is_err());
        assert!(validate_https_url("https://0177.0.0.1/a").is_err());
        assert!(validate_https_url("https://127.0.0.0x1/a").is_err());
        assert!(validate_https_url("https://[0:0:0:0:0:0:0:1]/a").is_err());
        assert!(validate_https_url("https://[0::ffff:127.0.0.1]/a").is_err());
        assert!(validate_https_url("https://localhost./a").is_err());
        assert!(validate_https_url("https://x.localhost/a").is_err());
        assert!(validate_https_url("https://fcdn.example.com/a.json").is_ok());
        assert!(validate_launcher_exe(Path::new(r"\\attacker.tld\share\evil.exe")).is_err());
        assert!(validate_launcher_exe(Path::new(r"\\?\UNC\attacker.tld\share\evil.exe")).is_err());
        assert!(validate_recipe_exe_names("Game.exe", "Launcher.exe").is_ok());
        assert!(validate_recipe_exe_names("Game.exe;calc", "Launcher.exe").is_err());
        assert!(validate_recipe_exe_names("cmd.exe", "Launcher.exe").is_err());
        assert!(enforce_origin_isolation("https://example.com/reg.json", "file:///C:/Windows/win.ini").is_err());
        assert!(enforce_origin_isolation("https://example.com/reg.json", "https://github.com/a/b.zip").is_ok());
        assert!(validate_sha256_hex("").is_err());
        assert!(validate_sha256_hex("not-a-hash").is_err());
        assert!(validate_sha256_hex("095ee822e4eb1a0318a5e8820c171e88847c34e96414508e53460018fdbd907f").is_ok());
    }

    #[test]
    fn blocks_windows_lolbins_and_system_binaries() {
        assert!(validate_launcher_exe(Path::new(r"C:\Windows\System32\cmd.exe")).is_err());
        assert!(validate_launcher_exe(Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe")).is_err());
        assert!(validate_launcher_exe(Path::new(r"C:\Windows\explorer.exe")).is_err());
        assert!(validate_catalog_source_url("https://raw.githubusercontent.com/u/r/main/instances_catalog.json").is_ok());
        assert!(validate_catalog_source_url("file://F:/repo/instances_catalog.json").is_ok());
        assert!(validate_catalog_source_url("http://evil.example/cat.json").is_err());
        assert!(validate_catalog_source_url("file://\\\\evil-smb\\share\\cat.json").is_err());
        assert!(validate_catalog_source_url("../secret.json").is_err());
        assert!(validate_recipe_exe_names("AzurPromiliaJP.exe", "AZUPRO_JP_Gamelauncher.exe").is_ok());
        assert!(validate_recipe_exe_names("cmd.exe", "Launcher.exe").is_err());
        assert!(validate_recipe_exe_names("..\\evil.exe", "Launcher.exe").is_err());
        assert!(validate_https_url("https://github.com@evil.example/fake.exe").is_err());
    }

    #[test]
    fn ed25519_release_signing_origin_pinning_and_pe_validator() {
        // Pinned official GitHub feed & asset origins
        assert!(validate_official_release_feed_url("https://api.github.com/repos/NiRU/imugi-hub/releases/latest", "NiRU", "imugi-hub").is_ok());
        assert!(validate_official_release_feed_url("https://api.github.com/repos/NiRU/imugi-hub/releases?per_page=10", "NiRU", "imugi-hub").is_ok());
        assert!(validate_official_release_feed_url("https://api.github.com/repos/evil/imugi-hub/releases/latest", "NiRU", "imugi-hub").is_err());
        assert!(validate_official_release_asset_url("https://github.com/NiRU/imugi-hub/releases/download/v0.5.0/imugi-hub.exe", "NiRU", "imugi-hub").is_ok());
        assert!(validate_official_release_asset_url("https://objects.githubusercontent.com/github-production-release-asset/abc", "NiRU", "imugi-hub").is_ok());
        assert!(validate_official_release_asset_url("https://github.com/evil/imugi-hub/releases/download/v0.5.0/imugi-hub.exe", "NiRU", "imugi-hub").is_err());
        assert!(validate_official_release_asset_url("https://evil.example/imugi-hub.exe", "NiRU", "imugi-hub").is_err());

        // Ed25519 sign + strict verify + tamper/version-swap/wrong-key rejection
        let (sk, pk) = generate_ed25519_keypair().unwrap();
        let (_, other_pk) = generate_ed25519_keypair().unwrap();
        let sha = "9d317541cbdb5903318b1c3ec36c6acdafbf351769c694b9854879368d6577ab";
        let sig = sign_ed25519_release(&sk, "0.5.0", sha).unwrap();
        assert!(verify_ed25519_release_sig(&pk, "0.5.0", sha, &sig).is_ok());
        assert!(verify_ed25519_release_sig(&pk, "v0.5.0", sha, &sig).is_ok());
        assert!(verify_ed25519_release_sig(&pk, "0.5.1", sha, &sig).is_err(), "version replay must fail");
        assert!(verify_ed25519_release_sig(&pk, "0.5.0", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", &sig).is_err(), "hash tamper must fail");
        assert!(verify_ed25519_release_sig(&other_pk, "0.5.0", sha, &sig).is_err(), "wrong pubkey must fail");

        // Minimal valid PE32+ x64 Windows GUI header passes; CUI/x86/garbage rejected
        let mut pe = vec![0u8; 256];
        pe[0..2].copy_from_slice(b"MZ");
        pe[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        pe[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe[0x44..0x46].copy_from_slice(&0x8664u16.to_le_bytes());
        pe[0x58..0x5A].copy_from_slice(&0x020Bu16.to_le_bytes());
        pe[0x58 + 68..0x58 + 70].copy_from_slice(&2u16.to_le_bytes());
        assert!(validate_pe_x64_gui_exe(&pe).is_ok());
        pe[0x58 + 68..0x58 + 70].copy_from_slice(&3u16.to_le_bytes());
        assert!(validate_pe_x64_gui_exe(&pe).is_err(), "CUI binary must be rejected");
        assert!(validate_pe_x64_gui_exe(b"<html>404</html>").is_err());
    }

    #[test]
    fn parses_curl_progress_meter_segments_cleanly() {
        assert!((parse_curl_progress_pct("                                                                           0.1%").unwrap() - 0.001).abs() < 1e-4);
        assert!((parse_curl_progress_pct("##############################                                            42.3%").unwrap() - 0.423).abs() < 1e-4);
        assert!((parse_curl_progress_pct("######################################################################## 100.0%").unwrap() - 1.0).abs() < 1e-4);
        assert!(parse_curl_progress_pct("#=#=#").is_none());
        assert!(parse_curl_progress_pct("curl: (22) The requested URL returned error: 404").is_none());
    }

    #[test]
    fn blocks_mixed_slash_unc_device_paths_and_backslash_urls() {
        // C2: Mixed-slash UNC & device paths
        for bad in [
            r"/\host\share",
            r"\/host\share",
            "/?/unc/host/share",
            r"\?\UNC\host\share",
            r"/\?\UNC\host\share",
            r"\\.\PhysicalDrive0",
            r"/\.\\PhysicalDrive0",
            "/??/C:/Windows",
        ] {
            assert!(is_unc_or_device_path(bad), "must block UNC/device path: {bad}");
        }
        assert!(!is_unc_or_device_path(r"C:\Games\Sample"));
        assert!(!is_unc_or_device_path(r"\\?\C:\Games\Sample"));
        assert!(!is_unc_or_device_path("//?/C:/Games/Sample"));

        // C3: Backslash authority bypass & private IP checks
        assert!(validate_https_url(r"https://127.0.0.1\foo").is_err());
        assert!(validate_https_url(r"https://example.com\evil").is_err());
        assert!(validate_https_url("https://[::1]/a").is_err());
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))));
        assert!(is_private_ip(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1))));
        assert!(!is_private_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
    }

    #[test]
    fn http_probe_validates_headers_body_and_classifies_304_and_backoff_statuses() {
        use std::collections::BTreeMap;

        let mut ok_hdrs = BTreeMap::new();
        ok_hdrs.insert("Accept".into(), "application/json".into());
        ok_hdrs.insert("X-App-Region".into(), "JP".into());
        assert!(validate_http_probe_params(&ok_hdrs, Some(r#"{"v":"1"}"#)).is_ok());

        for forbidden in [
            "Host",
            "cookie",
            "Set-Cookie",
            "Authorization",
            "Proxy-Authorization",
            "Content-Length",
            "Transfer-Encoding",
            "Connection",
            "Upgrade",
        ] {
            let mut h = BTreeMap::new();
            h.insert(forbidden.into(), "x".into());
            assert!(
                validate_http_probe_params(&h, None).is_err(),
                "forbidden header must be blocked: {forbidden}"
            );
        }

        let mut too_many = BTreeMap::new();
        for i in 0..7 {
            too_many.insert(format!("X-Custom-{i}"), "1".into());
        }
        assert!(validate_http_probe_params(&too_many, None).is_err());

        let mut too_long = BTreeMap::new();
        too_long.insert("X-Long".into(), "a".repeat(257));
        assert!(validate_http_probe_params(&too_long, None).is_err());
        assert!(validate_http_probe_params(&ok_hdrs, Some(&"x".repeat(1025))).is_err());

        // 304 Not Modified returns Ok with not_modified = true
        let mut h304 = BTreeMap::new();
        h304.insert("etag".into(), "\"v1\"".into());
        let r304 = classify_probe_http_response(304, Vec::new(), h304).unwrap();
        assert_eq!(r304.status, 304);
        assert!(r304.not_modified);
        assert_eq!(r304.retry_after_secs, None);

        // 429 with Retry-After parses seconds cleanly
        let mut h429 = BTreeMap::new();
        h429.insert("retry-after".into(), "120".into());
        let r429 = classify_probe_http_response(429, Vec::new(), h429).unwrap();
        assert_eq!(r429.status, 429);
        assert!(!r429.not_modified);
        assert_eq!(r429.retry_after_secs, Some(120));

        // 401/403/503 return Ok for backoff handling; 404 returns Err
        assert_eq!(classify_probe_http_response(401, Vec::new(), BTreeMap::new()).unwrap().status, 401);
        assert_eq!(classify_probe_http_response(403, Vec::new(), BTreeMap::new()).unwrap().status, 403);
        assert_eq!(classify_probe_http_response(503, Vec::new(), BTreeMap::new()).unwrap().status, 503);
        assert_eq!(classify_probe_http_response(200, b"ok".to_vec(), BTreeMap::new()).unwrap().bytes, b"ok");
        assert!(classify_probe_http_response(404, Vec::new(), BTreeMap::new()).is_err());
    }
}
