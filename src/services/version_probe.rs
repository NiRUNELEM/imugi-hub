//! Universal local and remote game version probing (zero external regex/PE crates).
//! Supports declarative local rules (`auto`, `yooasset_manifest`, `addon`, `unity_ggm`, `steam_acf`,
//! `json_file`, `regex_file`, `pe_version`, `file_sha256`, `static`)
//! and remote probes (`none`/`offline`, `client_log`, `http_json`, `http_regex`, `http_header`).

use crate::instance::{GameInstance, LocalVersionRule, RemoteVersionProbe};
use crate::services::{addon_service, backup_service, launcher_service, security};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_JSON_PROBE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_REGEX_PROBE_BYTES: u64 = 512 * 1024;
const MAX_CLIENT_LOG_SCAN_BYTES: u64 = 32 * 1024 * 1024;
const MAX_CLIENT_LOG_CANDIDATES: usize = 5;
const MAX_UNITY_GGM_BYTES: u64 = 64 * 1024;
const MAX_PE_RSRC_BYTES: usize = 256 * 1024;
const STREAM_HASH_BUF: usize = 64 * 1024;
const YOOASSET_MAGIC: u32 = 0x0059_4F4F; // "OOY\0"
const HARD_REMOTE_COOLDOWN_SECS: u64 = 60;
const DEFAULT_REMOTE_TTL_SECS: u64 = 1800;
const MIN_REMOTE_TTL_SECS: u64 = 300;
const MAX_REMOTE_TTL_SECS: u64 = 86400;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalProbeResult {
    pub game_version: Option<String>,
    pub stream_version: Option<String>,
    pub client_version: Option<String>,
    pub build_time: Option<String>,
    pub source_label: String,
    pub suggested_rule: Option<LocalVersionRule>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteProbeResult {
    pub version: String,
    pub build_time: Option<String>,
    pub source_label: String,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteCacheOutcome {
    pub result: Option<RemoteProbeResult>,
    #[allow(dead_code, reason = "inspected by unit tests for cache hit verification")]
    pub from_cache: bool,
    #[allow(dead_code, reason = "inspected by unit tests for anti-monkey cooldown and backoff verification")]
    pub cooldown_secs_left: u64,
    pub cache_changed: bool,
    /// Technical diagnostic note for the Diagnostics log only (never surfaced as a cooldown nag in user UI).
    pub diag_log: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RemoteTestReport {
    pub result: Option<RemoteProbeResult>,
    pub http_status: Option<u16>,
    pub error: Option<String>,
}

/// Returns `true` when the instance's remote probe reads a local client/launcher log file (zero network I/O).
pub fn is_passive_client_log_probe(inst: &GameInstance) -> bool {
    inst.remote_version_probe.as_ref().is_some_and(|rp| {
        rp.kind.trim().eq_ignore_ascii_case("client_log")
            && rp.path.as_deref().is_some_and(|p| !p.trim().is_empty())
    })
}

/// Strips a leading UTF-8 BOM (`\u{FEFF}`) if present.
pub fn strip_utf8_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

/// Strips a leading UTF-8 BOM byte sequence (`EF BB BF`) if present.
pub fn strip_utf8_bom_bytes(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

fn clean_version_value(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if launcher_service::is_valid_version_tag(trimmed) {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn read_file_capped(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let mut out = Vec::new();
    f.by_ref().take(max_bytes).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Decodes UTF-8 (with optional BOM) or UTF-16LE / UTF-16BE text safely.
pub fn decode_text_bom_safe(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    // Heuristic UTF-16LE without BOM: alternating non-zero ASCII and NUL bytes in prefix
    let sample = &bytes[..bytes.len().min(64)];
    if sample.len() >= 8 && sample.len().is_multiple_of(2) {
        let odd_nuls = sample.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
        let even_nonzero = sample.iter().step_by(2).filter(|&&b| b != 0).count();
        if odd_nuls >= sample.len() / 3 && even_nonzero >= sample.len() / 3 {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            return String::from_utf16_lossy(&units);
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Extracts a raw string/numeric scalar from JSON using either RFC 6901 (`/a/b/0`) or dot notation (`a.b.0`).
fn extract_json_raw_scalar(val: &Value, selector: &str) -> Option<String> {
    let sel = selector.trim();
    if sel.is_empty() {
        return None;
    }
    let found = if sel.starts_with('/') {
        val.pointer(sel)
    } else if sel.contains('/') {
        let ptr = format!("/{sel}");
        val.pointer(&ptr)
    } else {
        let mut cur = val;
        for seg in sel.split('.').filter(|s| !s.is_empty()) {
            cur = match cur {
                Value::Object(map) => map.get(seg)?,
                Value::Array(arr) => {
                    let idx: usize = seg.parse().ok()?;
                    arr.get(idx)?
                }
                _ => return None,
            };
        }
        Some(cur)
    }?;
    json_scalar_to_string(found)
}

/// Extracts a version tag from JSON using RFC 6901 or dot notation, with optional regex capture extraction
/// (for live-service APIs where the build version lives inside a URL or package filename).
pub fn extract_json_version_with_pattern(val: &Value, selector: &str, pattern: Option<&str>) -> Option<String> {
    let raw = extract_json_raw_scalar(val, selector)?;
    if let Some(pat) = pattern.map(str::trim).filter(|s| !s.is_empty()) {
        regex_extract_first(&raw, pat)
    } else {
        clean_version_value(&raw)
    }
}

/// Extracts a string/numeric value from JSON using either RFC 6901 (`/a/b/0`) or dot notation (`a.b.0`).
pub fn extract_json_version(val: &Value, selector: &str) -> Option<String> {
    extract_json_version_with_pattern(val, selector, None)
}

fn json_scalar_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Streaming 64 KiB SHA-256 returning `sha256:<12hex>` without loading large binaries into RAM.
pub fn file_sha256_prefix12(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; STREAM_HASH_BUF];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(19);
    hex.push_str("sha256:");
    for b in &digest[..6] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Some(hex)
}

/// Rejects Unity engine PE versions (`20xx.*`, `6000.*`) and placeholder zero versions (`0.0.0.0`).
pub fn is_rejected_pe_version(ver: &str) -> bool {
    let v = ver.trim().trim_start_matches(['v', 'V']);
    if v.is_empty() {
        return true;
    }
    if v.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c == '0')) {
        return true;
    }
    let first = v.split('.').next().unwrap_or("");
    (first.len() == 4 && first.starts_with("20") && first.bytes().all(|b| b.is_ascii_digit()))
        || first == "6000"
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let s = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let s = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Parses `VS_VERSION_INFO` raw resource bytes (checks `StringFileInfo` ProductVersion/FileVersion and `VS_FIXEDFILEINFO`).
pub fn parse_vs_version_info_bytes(res: &[u8]) -> Option<String> {
    // 1) Try UTF-16LE StringFileInfo entries for ProductVersion / FileVersion first
    for key_ascii in ["ProductVersion", "FileVersion"] {
        if let Some(val) = extract_utf16le_version_string(res, key_ascii) {
            let trimmed = val.split_whitespace().next().unwrap_or(val.trim()).trim();
            if !trimmed.is_empty() && !is_rejected_pe_version(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    // 2) Fallback to VS_FIXEDFILEINFO signature (0xFEEF04BD)
    let sig = 0xFEEF_04BDu32.to_le_bytes();
    if let Some(pos) = res.windows(4).position(|w| w == sig) {
        let fv_ms = read_u32_le(res, pos + 8)?;
        let fv_ls = read_u32_le(res, pos + 12)?;
        let pv_ms = read_u32_le(res, pos + 16)?;
        let pv_ls = read_u32_le(res, pos + 20)?;
        for (ms, ls) in [(pv_ms, pv_ls), (fv_ms, fv_ls)] {
            let v = format!(
                "{}.{}.{}.{}",
                (ms >> 16) & 0xFFFF,
                ms & 0xFFFF,
                (ls >> 16) & 0xFFFF,
                ls & 0xFFFF
            );
            if !is_rejected_pe_version(&v) {
                return Some(v);
            }
        }
    }
    None
}

fn extract_utf16le_version_string(res: &[u8], key_ascii: &str) -> Option<String> {
    let mut needle = Vec::with_capacity((key_ascii.len() + 1) * 2);
    for b in key_ascii.bytes() {
        needle.push(b);
        needle.push(0);
    }
    needle.extend_from_slice(&[0, 0]);
    let pos = res.windows(needle.len()).position(|w| w == needle.as_slice())?;
    let mut cur = pos + needle.len();
    // DWORD-align value offset
    while cur < res.len() && (cur % 4 != 0) {
        cur += 1;
    }
    // Skip at most one optional extra NUL word if padding landed on 0
    if cur + 2 <= res.len() && res[cur] == 0 && res[cur + 1] == 0 {
        return None;
    }
    let mut units = Vec::new();
    while cur + 2 <= res.len() && units.len() < 128 {
        let u = u16::from_le_bytes([res[cur], res[cur + 1]]);
        if u == 0 {
            break;
        }
        units.push(u);
        cur += 2;
    }
    if units.is_empty() {
        None
    } else {
        Some(String::from_utf16_lossy(&units))
    }
}

struct PeSection {
    virt_addr: u32,
    virt_size: u32,
    raw_size: u32,
    raw_ptr: u32,
}

fn rva_to_file_offset(sections: &[PeSection], rva: u32) -> Option<u64> {
    for s in sections {
        let span = s.virt_size.max(s.raw_size);
        if rva >= s.virt_addr && rva < s.virt_addr.saturating_add(span) {
            let delta = rva - s.virt_addr;
            if delta < s.raw_size {
                return Some(s.raw_ptr as u64 + delta as u64);
            }
        }
    }
    None
}

fn read_at_exact(f: &mut File, offset: u64, len: usize) -> Option<Vec<u8>> {
    if len == 0 || len > MAX_PE_RSRC_BYTES {
        return None;
    }
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn find_rsrc_child_offset(
    f: &mut File,
    rsrc_file_base: u64,
    dir_rel: u32,
    want_id: Option<u32>,
) -> Option<(bool, u32)> {
    let hdr = read_at_exact(f, rsrc_file_base.checked_add(dir_rel as u64)?, 16)?;
    let num_named = read_u16_le(&hdr, 12)? as usize;
    let num_id = read_u16_le(&hdr, 14)? as usize;
    let total = num_named.saturating_add(num_id).min(512);
    if total == 0 {
        return None;
    }
    let entries = read_at_exact(f, rsrc_file_base.checked_add(dir_rel as u64 + 16)?, total * 8)?;
    let start_idx = if want_id.is_some() { num_named } else { 0 };
    for idx in start_idx..total {
        let off = idx * 8;
        let name_or_id = read_u32_le(&entries, off)?;
        let data_or_subdir = read_u32_le(&entries, off + 4)?;
        if let Some(target_id) = want_id {
            if name_or_id != target_id {
                continue;
            }
        }
        let is_subdir = (data_or_subdir & 0x8000_0000) != 0;
        let child_off = data_or_subdir & 0x7FFF_FFFF;
        return Some((is_subdir, child_off));
    }
    None
}

/// Pure-Rust Windows PE `.rsrc` `VS_VERSION_INFO` reader using bounded seeks (zero PowerShell spawn, zero full-file RAM read).
pub fn probe_pe_version_file(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut dos = [0u8; 64];
    f.read_exact(&mut dos).ok()?;
    if &dos[0..2] != b"MZ" {
        return None;
    }
    let pe_off = read_u32_le(&dos, 0x3C)? as u64;
    let coff = read_at_exact(&mut f, pe_off, 24)?;
    if &coff[0..4] != b"PE\0\0" {
        return None;
    }
    let num_sections = read_u16_le(&coff, 6)? as usize;
    let opt_size = read_u16_le(&coff, 20)? as usize;
    if num_sections == 0 || num_sections > 128 || !(112..=4096).contains(&opt_size) {
        return None;
    }
    let opt = read_at_exact(&mut f, pe_off + 24, opt_size)?;
    let magic = read_u16_le(&opt, 0)?;
    let dd_off = match magic {
        0x010B => 96usize,  // PE32
        0x020B => 112usize, // PE32+
        _ => return None,
    };
    let rsrc_rva = read_u32_le(&opt, dd_off + 16)?;
    let rsrc_size = read_u32_le(&opt, dd_off + 20)?;
    if rsrc_rva == 0 || rsrc_size == 0 {
        return None;
    }
    let sec_table_off = pe_off + 24 + opt_size as u64;
    let sec_bytes = read_at_exact(&mut f, sec_table_off, num_sections * 40)?;
    let mut sections = Vec::with_capacity(num_sections);
    for i in 0..num_sections {
        let base = i * 40;
        sections.push(PeSection {
            virt_size: read_u32_le(&sec_bytes, base + 8)?,
            virt_addr: read_u32_le(&sec_bytes, base + 12)?,
            raw_size: read_u32_le(&sec_bytes, base + 16)?,
            raw_ptr: read_u32_le(&sec_bytes, base + 20)?,
        });
    }
    let rsrc_file_base = rva_to_file_offset(&sections, rsrc_rva)?;
    // Level 1: Type == 16 (RT_VERSION)
    let (is_sub1, off1) = find_rsrc_child_offset(&mut f, rsrc_file_base, 0, Some(16))?;
    if !is_sub1 {
        return None;
    }
    // Level 2: First resource ID/name
    let (is_sub2, off2) = find_rsrc_child_offset(&mut f, rsrc_file_base, off1, None)?;
    if !is_sub2 {
        return None;
    }
    // Level 3: First language entry -> IMAGE_RESOURCE_DATA_ENTRY
    let (is_sub3, off3) = find_rsrc_child_offset(&mut f, rsrc_file_base, off2, None)?;
    if is_sub3 {
        return None;
    }
    let data_entry = read_at_exact(&mut f, rsrc_file_base.checked_add(off3 as u64)?, 16)?;
    let data_rva = read_u32_le(&data_entry, 0)?;
    let data_size = (read_u32_le(&data_entry, 4)? as usize).min(MAX_PE_RSRC_BYTES);
    let data_file_off = rva_to_file_offset(&sections, data_rva)?;
    let res_bytes = read_at_exact(&mut f, data_file_off, data_size)?;
    parse_vs_version_info_bytes(&res_bytes)
}

// --- Bounded zero-dependency regex matcher (group-1 extraction, ReDoS-safe step budget) ---

#[derive(Clone, Debug)]
enum CharMatcher {
    Any,
    Literal(char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
    Class { negated: bool, items: Vec<ClassItem> },
}

#[derive(Clone, Debug)]
enum ClassItem {
    Single(char),
    Range(char, char),
    Digit,
    Word,
    Space,
}

impl CharMatcher {
    fn matches(&self, ch: char, ci: bool) -> bool {
        let eq = |a: char, b: char| {
            if ci {
                a.eq_ignore_ascii_case(&b)
            } else {
                a == b
            }
        };
        match self {
            CharMatcher::Any => ch != '\n' && ch != '\r',
            CharMatcher::Literal(c) => eq(ch, *c),
            CharMatcher::Digit => ch.is_ascii_digit(),
            CharMatcher::NonDigit => !ch.is_ascii_digit(),
            CharMatcher::Word => ch.is_ascii_alphanumeric() || ch == '_',
            CharMatcher::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
            CharMatcher::Space => ch.is_whitespace(),
            CharMatcher::NonSpace => !ch.is_whitespace(),
            CharMatcher::Class { negated, items } => {
                let mut hit = false;
                for item in items {
                    let m = match item {
                        ClassItem::Single(c) => eq(ch, *c),
                        ClassItem::Range(a, b) => {
                            if ci {
                                let cl = ch.to_ascii_lowercase();
                                cl >= a.to_ascii_lowercase() && cl <= b.to_ascii_lowercase()
                            } else {
                                ch >= *a && ch <= *b
                            }
                        }
                        ClassItem::Digit => ch.is_ascii_digit(),
                        ClassItem::Word => ch.is_ascii_alphanumeric() || ch == '_',
                        ClassItem::Space => ch.is_whitespace(),
                    };
                    if m {
                        hit = true;
                        break;
                    }
                }
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[derive(Clone, Debug)]
enum RxNode {
    Atom(CharMatcher),
    AnchorStart,
    AnchorEnd,
    Group { index: Option<usize>, branches: Vec<Vec<RxNode>> },
    Repeat { inner: Box<RxNode>, min: usize, max: Option<usize>, lazy: bool },
}

struct RxParser {
    chars: Vec<char>,
    pos: usize,
    next_group: usize,
    case_insensitive: bool,
}

impl RxParser {
    fn new(pattern: &str) -> Self {
        let mut p = pattern;
        let mut ci = false;
        if let Some(rest) = p.strip_prefix("(?i)") {
            ci = true;
            p = rest;
        }
        Self {
            chars: p.chars().collect(),
            pos: 0,
            next_group: 1,
            case_insensitive: ci,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next_ch(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_branches(&mut self, stop_paren: bool) -> Option<Vec<Vec<RxNode>>> {
        let mut branches = Vec::new();
        let mut cur = Vec::new();
        while let Some(ch) = self.peek() {
            if stop_paren && ch == ')' {
                self.pos += 1;
                branches.push(cur);
                return Some(branches);
            }
            if ch == '|' {
                self.pos += 1;
                branches.push(cur);
                cur = Vec::new();
                continue;
            }
            let node = self.parse_atom()?;
            let quantified = self.parse_quantifier(node);
            cur.push(quantified);
        }
        if stop_paren {
            return None;
        }
        branches.push(cur);
        Some(branches)
    }

    fn parse_atom(&mut self) -> Option<RxNode> {
        let ch = self.next_ch()?;
        match ch {
            '^' => Some(RxNode::AnchorStart),
            '$' => Some(RxNode::AnchorEnd),
            '.' => Some(RxNode::Atom(CharMatcher::Any)),
            '\\' => {
                let esc = self.next_ch()?;
                let m = match esc {
                    'd' => CharMatcher::Digit,
                    'D' => CharMatcher::NonDigit,
                    'w' => CharMatcher::Word,
                    'W' => CharMatcher::NonWord,
                    's' => CharMatcher::Space,
                    'S' => CharMatcher::NonSpace,
                    't' => CharMatcher::Literal('\t'),
                    'r' => CharMatcher::Literal('\r'),
                    'n' => CharMatcher::Literal('\n'),
                    other => CharMatcher::Literal(other),
                };
                Some(RxNode::Atom(m))
            }
            '[' => self.parse_class(),
            '(' => {
                let non_capturing = self.peek() == Some('?') && self.chars.get(self.pos + 1) == Some(&':');
                let idx = if non_capturing {
                    self.pos += 2;
                    None
                } else {
                    let g = self.next_group;
                    self.next_group += 1;
                    Some(g)
                };
                let branches = self.parse_branches(true)?;
                Some(RxNode::Group { index: idx, branches })
            }
            other => Some(RxNode::Atom(CharMatcher::Literal(other))),
        }
    }

    fn parse_class(&mut self) -> Option<RxNode> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut items = Vec::new();
        while let Some(ch) = self.next_ch() {
            if ch == ']' && !items.is_empty() {
                return Some(RxNode::Atom(CharMatcher::Class { negated, items }));
            }
            let item = if ch == '\\' {
                let esc = self.next_ch()?;
                match esc {
                    'd' => ClassItem::Digit,
                    'w' => ClassItem::Word,
                    's' => ClassItem::Space,
                    't' => ClassItem::Single('\t'),
                    'r' => ClassItem::Single('\r'),
                    'n' => ClassItem::Single('\n'),
                    other => ClassItem::Single(other),
                }
            } else {
                ClassItem::Single(ch)
            };
            if let ClassItem::Single(start_c) = item {
                if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&c| c != ']') {
                    self.pos += 1;
                    let end_c = match self.next_ch()? {
                        '\\' => self.next_ch()?,
                        c => c,
                    };
                    items.push(ClassItem::Range(start_c, end_c));
                    continue;
                }
            }
            items.push(item);
        }
        None
    }

    fn parse_quantifier(&mut self, node: RxNode) -> RxNode {
        let Some(ch) = self.peek() else { return node; };
        let (min, max) = match ch {
            '*' => { self.pos += 1; (0, None) }
            '+' => { self.pos += 1; (1, None) }
            '?' => { self.pos += 1; (0, Some(1)) }
            '{' => {
                let saved = self.pos;
                self.pos += 1;
                if let Some(bounds) = self.parse_brace_bounds() {
                    bounds
                } else {
                    self.pos = saved;
                    return node;
                }
            }
            _ => return node,
        };
        let lazy = if self.peek() == Some('?') {
            self.pos += 1;
            true
        } else {
            false
        };
        RxNode::Repeat { inner: Box::new(node), min, max, lazy }
    }

    fn parse_brace_bounds(&mut self) -> Option<(usize, Option<usize>)> {
        let mut s_min = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                s_min.push(c);
                self.pos += 1;
            } else {
                break;
            }
        }
        let min: usize = s_min.parse().ok()?;
        match self.next_ch()? {
            '}' => Some((min, Some(min))),
            ',' => {
                if self.peek() == Some('}') {
                    self.pos += 1;
                    return Some((min, None));
                }
                let mut s_max = String::new();
                while let Some(c) = self.peek() {
                    if c.is_ascii_digit() {
                        s_max.push(c);
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                if self.next_ch()? != '}' {
                    return None;
                }
                let max: usize = s_max.parse().ok()?;
                Some((min, Some(max.max(min))))
            }
            _ => None,
        }
    }
}

struct RxExec<'a> {
    input: &'a [char],
    ci: bool,
    budget: usize,
    group1: Option<(usize, usize)>,
}

impl<'a> RxExec<'a> {
    fn match_seq(&mut self, seq: &[RxNode], pos: usize, rest: &[&[RxNode]]) -> Option<usize> {
        if self.budget == 0 {
            return None;
        }
        self.budget -= 1;
        let Some((first, tail)) = seq.split_first() else {
            if let Some((next_seq, more)) = rest.split_first() {
                return self.match_seq(next_seq, pos, more);
            }
            return Some(pos);
        };
        match first {
            RxNode::AnchorStart => {
                if pos == 0 || self.input.get(pos.wrapping_sub(1)) == Some(&'\n') {
                    self.match_seq(tail, pos, rest)
                } else {
                    None
                }
            }
            RxNode::AnchorEnd => {
                if pos == self.input.len() || matches!(self.input.get(pos), Some('\n' | '\r')) {
                    self.match_seq(tail, pos, rest)
                } else {
                    None
                }
            }
            RxNode::Atom(m) => {
                let ch = *self.input.get(pos)?;
                if m.matches(ch, self.ci) {
                    self.match_seq(tail, pos + 1, rest)
                } else {
                    None
                }
            }
            RxNode::Group { index, branches } => {
                let saved_g1 = self.group1;
                for br in branches {
                    if *index == Some(1) {
                        // Find inner end first, then match continuation
                        let mut inner_ends = Vec::new();
                        self.collect_group_ends(br, pos, &mut inner_ends);
                        for end_pos in inner_ends {
                            self.group1 = Some((pos, end_pos));
                            if let Some(final_pos) = self.match_seq(tail, end_pos, rest) {
                                return Some(final_pos);
                            }
                        }
                    } else {
                        let mut next_rest = Vec::with_capacity(rest.len() + 1);
                        next_rest.push(tail);
                        next_rest.extend_from_slice(rest);
                        if let Some(final_pos) = self.match_seq(br, pos, &next_rest) {
                            return Some(final_pos);
                        }
                    }
                    self.group1 = saved_g1;
                }
                None
            }
            RxNode::Repeat { inner, min, max, lazy } => {
                let mut positions = vec![pos];
                let mut cur = pos;
                let limit = max.unwrap_or(self.input.len().saturating_sub(pos));
                for _ in 0..limit {
                    let Some(next_p) = self.match_single_node(inner, cur) else { break; };
                    if next_p == cur {
                        break;
                    }
                    cur = next_p;
                    positions.push(cur);
                }
                if positions.len() <= *min {
                    return None;
                }
                let range = *min..positions.len();
                if *lazy {
                    for count in range {
                        if let Some(final_pos) = self.match_seq(tail, positions[count], rest) {
                            return Some(final_pos);
                        }
                    }
                } else {
                    for count in range.rev() {
                        if let Some(final_pos) = self.match_seq(tail, positions[count], rest) {
                            return Some(final_pos);
                        }
                    }
                }
                None
            }
        }
    }

    fn match_single_node(&mut self, node: &RxNode, pos: usize) -> Option<usize> {
        let slice = std::slice::from_ref(node);
        self.match_seq(slice, pos, &[])
    }

    fn collect_group_ends(&mut self, br: &[RxNode], pos: usize, out: &mut Vec<usize>) {
        // Fast path for common capturing groups like `([^"]+)` or `([0-9.]+)`
        if br.len() == 1 {
            if let RxNode::Repeat { inner, min, max, lazy } = &br[0] {
                let mut positions = vec![pos];
                let mut cur = pos;
                let limit = max.unwrap_or(self.input.len().saturating_sub(pos));
                for _ in 0..limit {
                    let Some(next_p) = self.match_single_node(inner, cur) else { break; };
                    if next_p == cur {
                        break;
                    }
                    cur = next_p;
                    positions.push(cur);
                }
                if positions.len() > *min {
                    if *lazy {
                        out.extend_from_slice(&positions[*min..]);
                    } else {
                        for &p in positions[*min..].iter().rev() {
                            out.push(p);
                        }
                    }
                }
                return;
            }
        }
        if let Some(end) = self.match_seq(br, pos, &[]) {
            out.push(end);
        }
    }
}

fn match_last_in_chars(chars: &[char], branches: &[Vec<RxNode>], ci: bool) -> Option<String> {
    let first_atom = if branches.len() == 1 {
        match branches[0].first() {
            Some(RxNode::Atom(m)) => Some(m),
            _ => None,
        }
    } else {
        None
    };
    let mut last_hit: Option<String> = None;
    let mut start = 0usize;
    while start <= chars.len() {
        if let Some(m) = first_atom {
            if start >= chars.len() || !m.matches(chars[start], ci) {
                start += 1;
                continue;
            }
        }
        let mut matched_end: Option<usize> = None;
        for br in branches {
            let mut exec = RxExec {
                input: chars,
                ci,
                budget: 50_000,
                group1: None,
            };
            if let Some(end) = exec.match_seq(br, start, &[]) {
                let (s, e) = exec.group1.unwrap_or((start, end));
                let matched: String = chars[s..e].iter().collect();
                if let Some(clean) = clean_version_value(&matched) {
                    last_hit = Some(clean);
                    matched_end = Some(end);
                    break;
                }
            }
        }
        start = match matched_end {
            Some(end) => end.max(start + 1),
            None => start + 1,
        };
    }
    last_hit
}

fn extract_ascii_literal_prefix(branches: &[Vec<RxNode>], ci: bool) -> Vec<u8> {
    if branches.len() != 1 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for node in &branches[0] {
        match node {
            RxNode::Atom(CharMatcher::Literal(c)) if c.is_ascii() => {
                let b = *c as u8;
                out.push(if ci { b.to_ascii_lowercase() } else { b });
            }
            RxNode::AnchorStart if out.is_empty() => continue,
            _ => break,
        }
    }
    out
}

fn bytes_contains_ascii(haystack: &[u8], needle: &[u8], ci: bool) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.len() < needle.len() {
        return false;
    }
    let first = needle[0];
    let end = haystack.len() - needle.len();
    if !ci {
        let mut i = 0;
        while i <= end {
            if haystack[i] == first && &haystack[i..i + needle.len()] == needle {
                return true;
            }
            i += 1;
        }
    } else {
        let mut i = 0;
        while i <= end {
            if haystack[i].to_ascii_lowercase() == first
                && haystack[i..i + needle.len()]
                    .iter()
                    .zip(needle.iter())
                    .all(|(a, b)| a.to_ascii_lowercase() == *b)
            {
                return true;
            }
            i += 1;
        }
    }
    false
}

fn scan_log_file_last_match(
    path: &Path,
    branches: &[Vec<RxNode>],
    ci: bool,
    literal_prefix: &[u8],
) -> Option<String> {
    use std::io::{BufRead, BufReader};
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len == 0 {
        return None;
    }
    if len > MAX_CLIENT_LOG_SCAN_BYTES {
        f.seek(SeekFrom::Start(len - MAX_CLIENT_LOG_SCAN_BYTES)).ok()?;
    }
    let mut reader = BufReader::with_capacity(64 * 1024, f.take(MAX_CLIENT_LOG_SCAN_BYTES));
    let mut line_buf = Vec::with_capacity(512);
    let mut last_hit: Option<String> = None;
    loop {
        line_buf.clear();
        let n = reader.read_until(b'\n', &mut line_buf).ok()?;
        if n == 0 {
            break;
        }
        if !bytes_contains_ascii(&line_buf, literal_prefix, ci) {
            continue;
        }
        let slice = &line_buf[..line_buf.len().min(64 * 1024)];
        let line_str = String::from_utf8_lossy(slice);
        let trimmed = line_str.trim_end_matches(['\r', '\n']);
        let chars: Vec<char> = trimmed.chars().collect();
        if let Some(hit) = match_last_in_chars(&chars, branches, ci) {
            last_hit = Some(hit);
        }
    }
    last_hit
}

/// Runs a bounded pure-Rust regex over `text`, returning capture group 1 if present else the full match.
pub fn regex_extract_first(text: &str, pattern: &str) -> Option<String> {
    let pat = pattern.trim();
    if pat.is_empty() || pat.len() > 256 {
        return None;
    }
    let mut parser = RxParser::new(pat);
    let branches = parser.parse_branches(false)?;
    let ci = parser.case_insensitive;
    let chars: Vec<char> = text.chars().collect();
    for start in 0..=chars.len() {
        for br in &branches {
            let mut exec = RxExec {
                input: &chars,
                ci,
                budget: 50_000,
                group1: None,
            };
            if let Some(end) = exec.match_seq(br, start, &[]) {
                let (s, e) = exec.group1.unwrap_or((start, end));
                let matched: String = chars[s..e].iter().collect();
                if let Some(clean) = clean_version_value(&matched) {
                    return Some(clean);
                }
            }
        }
    }
    None
}

fn read_launcher_client_version(inst: &GameInstance, game_dir: &Path) -> Option<String> {
    let cfg_rel = inst.launcher_config_file.as_deref()?.trim();
    if cfg_rel.is_empty() {
        return None;
    }
    let cfg_path = backup_service::safe_child_path(game_dir, cfg_rel).ok()?;
    let bytes = read_file_capped(&cfg_path, MAX_JSON_PROBE_BYTES)?;
    let text = decode_text_bom_safe(&bytes);
    let val: Value = serde_json::from_str(strip_utf8_bom(&text)).ok()?;
    extract_json_version(&val, "/version")
}

fn resolve_safe_local_probe_file(game_dir: &Path, raw: &str) -> Option<PathBuf> {
    let (token, rel, _) = backup_service::validate_safe_probe_path(raw.trim(), false).ok()?;
    let base = backup_service::resolve_probe_root_dir(token, Some(game_dir)).ok()?;
    if backup_service::is_symlink_or_reparse(&base) {
        return None;
    }
    let path = backup_service::safe_child_path(&base, &rel).ok()?;
    backup_service::reject_symlink_or_reparse_in_tree(&base, &path).ok()?;
    path.is_file().then_some(path)
}

fn probe_json_file_rule(game_dir: &Path, rel: &str, json_path: &str, pattern: Option<&str>) -> Option<String> {
    let path = resolve_safe_local_probe_file(game_dir, rel)?;
    let bytes = read_file_capped(&path, MAX_JSON_PROBE_BYTES)?;
    let text = decode_text_bom_safe(&bytes);
    let val: Value = serde_json::from_str(strip_utf8_bom(&text)).ok()?;
    extract_json_version_with_pattern(&val, json_path, pattern)
}

fn probe_regex_file_rule(game_dir: &Path, rel: &str, pattern: Option<&str>) -> Option<String> {
    let path = resolve_safe_local_probe_file(game_dir, rel)?;
    let bytes = read_file_capped(&path, MAX_REGEX_PROBE_BYTES)?;
    let text = decode_text_bom_safe(&bytes);
    if let Some(pat) = pattern.map(str::trim).filter(|s| !s.is_empty()) {
        regex_extract_first(&text, pat)
    } else {
        text.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .and_then(clean_version_value)
    }
}

fn resolve_target_file(inst: &GameInstance, game_dir: &Path, explicit_rel: Option<&str>) -> Option<(PathBuf, String)> {
    if let Some(rel) = explicit_rel.map(str::trim).filter(|s| !s.is_empty()) {
        let p = backup_service::safe_child_path(game_dir, rel).ok()?;
        return p.is_file().then(|| (p, rel.to_string()));
    }
    if let Some(exe) = inst.resolve_game_exe(Some(game_dir)) {
        let lbl = exe
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| inst.executable_name.clone());
        return Some((exe, lbl));
    }
    let exe_name = inst.executable_name.trim();
    if !exe_name.is_empty() {
        let p = game_dir.join(exe_name);
        if p.is_file() {
            return Some((p, exe_name.to_string()));
        }
    }
    None
}

fn resolve_unity_data_dir(inst: &GameInstance, game_dir: &Path, data_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(d) = data_dir {
        if d.is_dir() && !crate::instance::is_same_dir_path(d, game_dir) {
            return Some(d.to_path_buf());
        }
    }
    let dd = inst.data_dir_name.trim();
    if !dd.is_empty() {
        let p = game_dir.join(dd);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Some(found) = std::fs::read_dir(game_dir)
        .ok()
        .and_then(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .find(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("_Data")))
        })
    {
        return Some(found);
    }
    data_dir.filter(|d| d.is_dir()).map(Path::to_path_buf)
}

fn read_yoo_str(buf: &[u8], pos: &mut usize) -> Option<String> {
    let len = read_u16_le(buf, *pos)? as usize;
    *pos += 2;
    let slice = buf.get(*pos..*pos + len)?;
    *pos += len;
    String::from_utf8(slice.to_vec()).ok()
}

fn parse_yooasset_header_bytes(buf: &[u8]) -> Option<(String, String)> {
    if read_u32_le(buf, 0)? != YOOASSET_MAGIC {
        return None;
    }
    let mut pos = 4usize;
    let _fmt = read_yoo_str(buf, &mut pos)?;
    pos = pos.checked_add(11)?; // 3 flags + 8 name_style/bundle_type
    if pos > buf.len() {
        return None;
    }
    let _pipeline = read_yoo_str(buf, &mut pos)?;
    let _pkg = read_yoo_str(buf, &mut pos)?;
    let ver = read_yoo_str(buf, &mut pos)?;
    let note = read_yoo_str(buf, &mut pos)?;
    Some((ver, note))
}

fn format_yoo_note_iso(note: &str) -> Option<(String, u64)> {
    let trimmed = note.trim();
    let (d_part, t_part) = trimmed.split_once(' ')?;
    let mut dp = d_part.split(['/', '-']);
    let y: u32 = dp.next()?.parse().ok()?;
    let mo: u8 = dp.next()?.parse().ok()?;
    let d: u8 = dp.next()?.parse().ok()?;
    let mut tp = t_part.split(':');
    let h: u8 = tp.next()?.parse().ok()?;
    let mi: u8 = tp.next()?.parse().ok()?;
    let s: u8 = tp.next()?.parse().ok()?;
    if !(1970..=2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let packed = ((y as u64) * 10_000_000_000)
        + ((mo as u64) * 100_000_000)
        + ((d as u64) * 1_000_000)
        + ((h as u64) * 10_000)
        + ((mi as u64) * 100)
        + (s as u64);
    Some((format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z"), packed))
}

fn read_yooasset_pkg_best(res_root: &Path, pkg_name: &str) -> Option<(String, Option<String>)> {
    type YooRank = (u64, u64, u64);
    let mf_dir = res_root.join(pkg_name).join("ManifestFiles");
    let scan_dir = if mf_dir.is_dir() { mf_dir } else { res_root.join(pkg_name) };
    if !scan_dir.is_dir() {
        return None;
    }
    let mut best: Option<(YooRank, String, Option<String>)> = None;
    let entries = std::fs::read_dir(&scan_dir).ok()?;
    for ent in entries.flatten() {
        let path = ent.path();
        if !path.is_file() || !path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("bytes")) {
            continue;
        }
        let Some(raw) = read_file_capped(&path, 4096) else { continue; };
        let Some((ver_raw, note)) = parse_yooasset_header_bytes(&raw) else { continue; };
        let Some(ver) = clean_version_value(&ver_raw) else { continue; };
        let (iso, note_key) = match format_yoo_note_iso(&note) {
            Some((s, packed)) => (Some(s), packed),
            None => (None, 0),
        };
        let mtime = path
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let ver_u64 = ver.parse::<u64>().unwrap_or(0);
        let rank = (note_key, mtime, ver_u64);
        if best.as_ref().is_none_or(|(b_rank, _, _)| rank > *b_rank) {
            best = Some((rank, ver, iso));
        }
    }
    best.map(|(_, v, iso)| (v, iso))
}

/// Fast (<0.2 ms) pure-Rust YooAsset 2.3.1 OOY0 header probe (works with zero external add-ons installed).
pub fn probe_yooasset_manifest_local(
    inst: &GameInstance,
    game_dir: &Path,
    data_dir: Option<&Path>,
    client_version: Option<String>,
) -> Option<LocalProbeResult> {
    let ddir_opt = resolve_unity_data_dir(inst, game_dir, data_dir);
    let res_root = if let Some(ref ddir) = ddir_opt {
        let live_res = ddir.join(".res");
        let builtin_res = ddir.join("StreamingAssets").join(".res");
        if live_res.is_dir() {
            live_res
        } else if builtin_res.is_dir() {
            builtin_res
        } else if !crate::instance::is_same_dir_path(ddir, game_dir) && game_dir.join(".res").is_dir() {
            game_dir.join(".res")
        } else {
            return None;
        }
    } else {
        let root_res = game_dir.join(".res");
        if root_res.is_dir() {
            root_res
        } else {
            return None;
        }
    };
    let dcfg = inst.driver_config.as_object();
    let vstring_pkg = dcfg
        .and_then(|m| m.get("vstring_package"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("raw_base_package");
    let table_pkg = dcfg
        .and_then(|m| m.get("table_package"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("raw_streaming_package");
    let default_pkg = dcfg
        .and_then(|m| m.get("default_package"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default_package");

    let base_res = read_yooasset_pkg_best(&res_root, vstring_pkg)
        .or_else(|| read_yooasset_pkg_best(&res_root, default_pkg));
    let stream_res = read_yooasset_pkg_best(&res_root, table_pkg);
    let (base_ver, base_time) = base_res.or_else(|| stream_res.clone())?;
    let stream_ver = stream_res.map(|(v, _)| v).unwrap_or_else(|| base_ver.clone());
    Some(LocalProbeResult {
        game_version: Some(base_ver),
        stream_version: Some(stream_ver),
        client_version,
        build_time: base_time,
        source_label: "yooasset_manifest".into(),
        suggested_rule: Some(LocalVersionRule {
            kind: "yooasset_manifest".into(),
            ..Default::default()
        }),
    })
}

/// Pure-Rust Unity `globalgamemanagers` `PlayerSettings.bundleVersion` probe via `app.info` anchors.
pub fn probe_unity_ggm_version(game_dir: &Path, data_dir: Option<&Path>, inst: &GameInstance) -> Option<String> {
    let ddir = resolve_unity_data_dir(inst, game_dir, data_dir)?;
    let app_info = ddir.join("app.info");
    let ggm = ddir.join("globalgamemanagers");
    if !app_info.is_file() || !ggm.is_file() {
        return None;
    }
    let info_raw = read_file_capped(&app_info, 4096)?;
    let info_txt = decode_text_bom_safe(&info_raw);
    let mut lines = info_txt.lines().map(str::trim).filter(|l| !l.is_empty());
    let company = lines.next()?;
    let product = lines.next()?;
    let bytes = read_file_capped(&ggm, MAX_UNITY_GGM_BYTES)?;

    // In Unity PlayerSettings (serialized in globalgamemanagers), companyName, productName, and
    // bundleVersion are stored as 4-byte LE length-prefixed ASCII/UTF-8 strings aligned to 4 bytes.
    let mut needle = Vec::with_capacity(4 + company.len() + 3 + 4 + product.len());
    needle.extend_from_slice(&(company.len() as u32).to_le_bytes());
    needle.extend_from_slice(company.as_bytes());
    while needle.len() % 4 != 0 {
        needle.push(0);
    }
    needle.extend_from_slice(&(product.len() as u32).to_le_bytes());
    needle.extend_from_slice(product.as_bytes());

    let pos = bytes.windows(needle.len()).position(|w| w == needle.as_slice())?;
    let mut cur = pos + needle.len();
    while cur % 4 != 0 {
        cur += 1;
    }
    // Scan the next few length-prefixed fields (skipping optional iPhone/Android metadata or icons)
    // for the first valid non-engine version string.
    let scan_limit = (cur + 256).min(bytes.len());
    while cur + 4 <= scan_limit {
        let slen = read_u32_le(&bytes, cur)? as usize;
        if (1..=48).contains(&slen) && cur + 4 + slen <= bytes.len() {
            if let Ok(cand) = std::str::from_utf8(&bytes[cur + 4..cur + 4 + slen]) {
                let trimmed = cand.trim();
                if trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
                    && trimmed.bytes().any(|b| b.is_ascii_digit())
                    && trimmed.contains('.')
                    && !is_rejected_pe_version(trimmed)
                {
                    if let Some(clean) = clean_version_value(trimmed) {
                        return Some(clean);
                    }
                }
            }
        }
        cur += 4;
    }
    None
}

/// Pure-Rust Steam `appmanifest_<appid>.acf` `buildid` probe.
pub fn probe_steam_acf_version(game_dir: &Path, explicit_appid: Option<&str>) -> Option<String> {
    let appid = explicit_appid
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string)
        .or_else(|| {
            let p = game_dir.join("steam_appid.txt");
            let raw = read_file_capped(&p, 64)?;
            let txt = decode_text_bom_safe(&raw);
            let id = txt.trim();
            (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_string())
        })?;
    let parent = game_dir.parent()?;
    let steamapps = if parent.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("common")) {
        parent.parent()?
    } else {
        return None;
    };
    let acf = steamapps.join(format!("appmanifest_{appid}.acf"));
    if !acf.is_file() {
        return None;
    }
    let raw = read_file_capped(&acf, MAX_REGEX_PROBE_BYTES)?;
    let txt = decode_text_bom_safe(&raw);
    regex_extract_first(&txt, r#"(?i)"buildid"\s+"(\d+)""#)
}

/// Probes the live local game version according to `inst.local_version_probe` (or `"auto"` waterfall).
pub fn probe_local_game_version(
    inst: &GameInstance,
    game_dir: &Path,
    data_dir: Option<&Path>,
    app_root: &Path,
) -> LocalProbeResult {
    let client_version = read_launcher_client_version(inst, game_dir);
    let rule = inst.local_version_probe.as_ref();
    let kind = rule
        .map(|r| r.kind.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "auto".into());

    match kind.as_str() {
        "yooasset_manifest" => {
            if let Some(res) = probe_yooasset_manifest_local(inst, game_dir, data_dir, client_version.clone()) {
                return res;
            }
            if inst.is_addon_driver() {
                if let Some(info) = addon_service::probe_addon_game_version_ext(app_root, inst, game_dir) {
                    if info.game_version.is_some() {
                        return LocalProbeResult {
                            game_version: info.game_version,
                            stream_version: info.stream_version,
                            client_version,
                            build_time: info.build_time,
                            source_label: "addon".into(),
                            suggested_rule: Some(LocalVersionRule {
                                kind: "yooasset_manifest".into(),
                                ..Default::default()
                            }),
                        };
                    }
                }
            }
            LocalProbeResult {
                client_version,
                source_label: "yooasset_manifest".into(),
                ..Default::default()
            }
        }
        "addon" => {
            if let Some(info) = addon_service::probe_addon_game_version_ext(app_root, inst, game_dir) {
                if info.game_version.is_some() {
                    return LocalProbeResult {
                        game_version: info.game_version,
                        stream_version: info.stream_version,
                        client_version,
                        build_time: info.build_time,
                        source_label: "addon".into(),
                        suggested_rule: Some(LocalVersionRule {
                            kind: "addon".into(),
                            ..Default::default()
                        }),
                    };
                }
            }
            // Instant zero-spawn fallback for YooAsset games before the add-on binary is installed
            if let Some(res) = probe_yooasset_manifest_local(inst, game_dir, data_dir, client_version.clone()) {
                return res;
            }
            LocalProbeResult {
                client_version,
                source_label: "addon".into(),
                ..Default::default()
            }
        }
        "unity_ggm" => {
            let ver = probe_unity_ggm_version(game_dir, data_dir, inst);
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: "unity_ggm".into(),
                suggested_rule: Some(LocalVersionRule {
                    kind: "unity_ggm".into(),
                    ..Default::default()
                }),
            }
        }
        "steam_acf" => {
            let appid_hint = rule.and_then(|r| r.value.as_deref().or(r.path.as_deref()));
            let ver = probe_steam_acf_version(game_dir, appid_hint);
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: "steam_acf".into(),
                suggested_rule: rule.cloned().or_else(|| Some(LocalVersionRule {
                    kind: "steam_acf".into(),
                    ..Default::default()
                })),
            }
        }
        "json_file" => {
            let rel = rule.and_then(|r| r.path.as_deref()).unwrap_or("").trim();
            let jp = rule.and_then(|r| r.json_path.as_deref()).unwrap_or("/version").trim();
            let pat = rule.and_then(|r| r.pattern.as_deref());
            let ver = (!rel.is_empty())
                .then(|| probe_json_file_rule(game_dir, rel, jp, pat))
                .flatten();
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: format!("json_file:{rel}"),
                suggested_rule: rule.cloned(),
            }
        }
        "regex_file" => {
            let rel = rule.and_then(|r| r.path.as_deref()).unwrap_or("").trim();
            let pat = rule.and_then(|r| r.pattern.as_deref());
            let ver = (!rel.is_empty())
                .then(|| probe_regex_file_rule(game_dir, rel, pat))
                .flatten();
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: format!("regex_file:{rel}"),
                suggested_rule: rule.cloned(),
            }
        }
        "pe_version" => {
            let rel = rule.and_then(|r| r.path.as_deref());
            let ver = resolve_target_file(inst, game_dir, rel)
                .and_then(|(p, _)| probe_pe_version_file(&p))
                .and_then(|v| clean_version_value(&v));
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: "pe_version".into(),
                suggested_rule: rule.cloned(),
            }
        }
        "file_sha256" => {
            let rel = rule.and_then(|r| r.path.as_deref());
            let resolved = resolve_target_file(inst, game_dir, rel);
            let lbl = resolved.as_ref().map(|(_, l)| l.clone()).unwrap_or_default();
            let ver = resolved.and_then(|(p, _)| file_sha256_prefix12(&p));
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: format!("file_sha256:{lbl}"),
                suggested_rule: rule.cloned(),
            }
        }
        "static" => {
            let ver = rule.and_then(|r| r.value.as_deref()).and_then(clean_version_value);
            LocalProbeResult {
                game_version: ver.clone(),
                stream_version: ver,
                client_version,
                build_time: None,
                source_label: "static".into(),
                suggested_rule: rule.cloned(),
            }
        }
        _ => {
            // 1) Native <0.2ms YooAsset 2.3.1 OOY0 header probe (ahead of static launcher_config_file)
            if let Some(res) = probe_yooasset_manifest_local(inst, game_dir, data_dir, client_version.clone()) {
                return res;
            }
            // 2) Add-on probe if package_driver == "addon"
            if inst.is_addon_driver() {
                if let Some(info) = addon_service::probe_addon_game_version_ext(app_root, inst, game_dir) {
                    if info.game_version.is_some() {
                        return LocalProbeResult {
                            game_version: info.game_version,
                            stream_version: info.stream_version,
                            client_version,
                            build_time: info.build_time,
                            source_label: "addon".into(),
                            suggested_rule: Some(LocalVersionRule {
                                kind: "addon".into(),
                                ..Default::default()
                            }),
                        };
                    }
                }
            }
            // 3) launcher_config_file /version
            if let (Some(cfg_rel), Some(cv)) = (inst.launcher_config_file.as_deref(), client_version.as_ref()) {
                let rel = cfg_rel.trim();
                if !rel.is_empty() {
                    return LocalProbeResult {
                        game_version: Some(cv.clone()),
                        stream_version: Some(cv.clone()),
                        client_version: Some(cv.clone()),
                        build_time: None,
                        source_label: format!("json_file:{rel}"),
                        suggested_rule: Some(LocalVersionRule {
                            kind: "json_file".into(),
                            path: Some(rel.to_string()),
                            json_path: Some("/version".into()),
                            ..Default::default()
                        }),
                    };
                }
            }
            // 4) Steam appmanifest_<appid>.acf buildid (when under steamapps/common/<Game>)
            if let Some(v) = probe_steam_acf_version(game_dir, None) {
                return LocalProbeResult {
                    game_version: Some(v.clone()),
                    stream_version: Some(v),
                    client_version,
                    build_time: None,
                    source_label: "steam_acf".into(),
                    suggested_rule: Some(LocalVersionRule {
                        kind: "steam_acf".into(),
                        ..Default::default()
                    }),
                };
            }
            // 5) Common version files
            for rel in ["version.txt", "Build/build.version"] {
                if let Some(v) = probe_regex_file_rule(game_dir, rel, None) {
                    return LocalProbeResult {
                        game_version: Some(v.clone()),
                        stream_version: Some(v),
                        client_version,
                        build_time: None,
                        source_label: format!("regex_file:{rel}"),
                        suggested_rule: Some(LocalVersionRule {
                            kind: "regex_file".into(),
                            path: Some(rel.into()),
                            ..Default::default()
                        }),
                    };
                }
            }
            for rel in ["data/System.json", "www/data/System.json"] {
                if let Some(v) = probe_json_file_rule(game_dir, rel, "/versionId", None) {
                    return LocalProbeResult {
                        game_version: Some(v.clone()),
                        stream_version: Some(v),
                        client_version,
                        build_time: None,
                        source_label: format!("json_file:{rel}"),
                        suggested_rule: Some(LocalVersionRule {
                            kind: "json_file".into(),
                            path: Some(rel.into()),
                            json_path: Some("/versionId".into()),
                            ..Default::default()
                        }),
                    };
                }
            }
            if let Some(v) = probe_regex_file_rule(game_dir, "Config/DefaultGame.ini", Some(r"(?i)^ProjectVersion\s*=\s*(.+)$")) {
                return LocalProbeResult {
                    game_version: Some(v.clone()),
                    stream_version: Some(v),
                    client_version,
                    build_time: None,
                    source_label: "regex_file:Config/DefaultGame.ini".into(),
                    suggested_rule: Some(LocalVersionRule {
                        kind: "regex_file".into(),
                        path: Some("Config/DefaultGame.ini".into()),
                        pattern: Some(r"(?i)^ProjectVersion\s*=\s*(.+)$".into()),
                        ..Default::default()
                    }),
                };
            }
            // 6) Unity globalgamemanagers developer bundleVersion
            if let Some(v) = probe_unity_ggm_version(game_dir, data_dir, inst) {
                return LocalProbeResult {
                    game_version: Some(v.clone()),
                    stream_version: Some(v),
                    client_version,
                    build_time: None,
                    source_label: "unity_ggm".into(),
                    suggested_rule: Some(LocalVersionRule {
                        kind: "unity_ggm".into(),
                        ..Default::default()
                    }),
                };
            }
            // 7) Pure-Rust PE VS_VERSION_INFO of executable_name (rejects Unity 20xx.*/6000.* & 0.0.0.0)
            if let Some((exe_path, exe_lbl)) = resolve_target_file(inst, game_dir, None) {
                if let Some(v) = probe_pe_version_file(&exe_path).and_then(|s| clean_version_value(&s)) {
                    return LocalProbeResult {
                        game_version: Some(v.clone()),
                        stream_version: Some(v),
                        client_version,
                        build_time: None,
                        source_label: format!("pe_version:{exe_lbl}"),
                        suggested_rule: Some(LocalVersionRule {
                            kind: "pe_version".into(),
                            path: Some(exe_lbl),
                            ..Default::default()
                        }),
                    };
                }
                // 5) Streaming 64 KiB sha256:<12hex> of executable_name
                if let Some(h) = file_sha256_prefix12(&exe_path) {
                    return LocalProbeResult {
                        game_version: Some(h.clone()),
                        stream_version: Some(h),
                        client_version,
                        build_time: None,
                        source_label: format!("file_sha256:{exe_lbl}"),
                        suggested_rule: Some(LocalVersionRule {
                            kind: "file_sha256".into(),
                            path: Some(exe_lbl),
                            ..Default::default()
                        }),
                    };
                }
            }
            LocalProbeResult {
                client_version,
                source_label: "auto".into(),
                ..Default::default()
            }
        }
    }
}

fn is_safe_placeholder_value(val: &str) -> bool {
    !val.is_empty()
        && val.len() <= 64
        && !val.contains("..")
        && val
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn read_steam_appid_hint(inst: &GameInstance, game_dir: Option<&Path>) -> Option<String> {
    if let Some(ref lp) = inst.local_version_probe {
        if lp.kind.trim().eq_ignore_ascii_case("steam_acf") {
            if let Some(v) = lp.value.as_deref().or(lp.path.as_deref()).map(str::trim) {
                if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
                    return Some(v.to_string());
                }
            }
        }
    }
    let gd = game_dir?;
    let raw = read_file_capped(&gd.join("steam_appid.txt"), 64)?;
    let txt = decode_text_bom_safe(&raw);
    let id = txt.trim();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_string())
}

/// Safely substitutes local probe placeholders (`{local_version}`, `{stream_version}`, `{client_version}`,
/// `{server}`, `{steam_appid}`) into remote probe URLs or request bodies when values match `^[A-Za-z0-9._-]{1,64}$`.
pub fn substitute_probe_placeholders(
    template: &str,
    inst: &GameInstance,
    game_dir: Option<&Path>,
    local: Option<&LocalProbeResult>,
) -> String {
    let local_ver = local
        .and_then(|l| l.game_version.as_deref())
        .or(inst.detected_game_version.as_deref());
    let stream_ver = local
        .and_then(|l| l.stream_version.as_deref())
        .or(inst.detected_stream_version.as_deref());
    let client_ver = local
        .and_then(|l| l.client_version.as_deref())
        .or(inst.detected_client_version.as_deref());
    let server = inst.effective_server();
    let steam_appid = read_steam_appid_hint(inst, game_dir);

    let mut out = template.to_string();
    let pairs: [(&str, Option<&str>); 5] = [
        ("{local_version}", local_ver),
        ("{stream_version}", stream_ver),
        ("{client_version}", client_ver),
        ("{server}", Some(server.as_str())),
        ("{steam_appid}", steam_appid.as_deref()),
    ];
    for (token, raw_opt) in pairs {
        if let Some(raw) = raw_opt.map(str::trim) {
            if is_safe_placeholder_value(raw) {
                out = out.replace(token, raw);
            }
        }
    }
    out
}

fn matches_single_star_glob(name: &str, glob: &str) -> bool {
    let low_name = name.to_ascii_lowercase();
    let low_glob = glob.to_ascii_lowercase();
    if let Some((prefix, suffix)) = low_glob.split_once('*') {
        low_name.len() >= prefix.len() + suffix.len()
            && low_name.starts_with(prefix)
            && low_name.ends_with(suffix)
    } else {
        low_name == low_glob
    }
}

/// Zero-network passive server version reader: resolves a safe relative log glob under `game_dir`
/// or an allowed user-scope root token (`$LOCALAPPDATALOW/`, `$LOCALAPPDATA/`, `$APPDATA/`, `$DOCUMENTS/`),
/// rejects symlinks/junctions, checks up to the 5 newest matching files in descending mtime order,
/// stream-scans lines (up to 32 MiB per file) with a single compiled pattern, and extracts the LAST match.
/// Never logs raw log lines.
#[cfg(test)]
pub fn probe_client_log_version(game_dir: &Path, rule: &RemoteVersionProbe) -> Option<RemoteProbeResult> {
    probe_client_log_version_opt(Some(game_dir), rule)
}

fn probe_client_log_version_opt(game_dir: Option<&Path>, rule: &RemoteVersionProbe) -> Option<RemoteProbeResult> {
    let raw_path = rule.path.as_deref()?.trim();
    let (token, parent_rel, file_glob) = backup_service::validate_safe_probe_path(raw_path, true).ok()?;
    let base_root = backup_service::resolve_probe_root_dir(token, game_dir).ok()?;
    let pat = rule.pattern.as_deref().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 256)?;
    let mut parser = RxParser::new(pat);
    let branches = parser.parse_branches(false)?;
    let ci = parser.case_insensitive;
    let literal_prefix = extract_ascii_literal_prefix(&branches, ci);
    if backup_service::is_symlink_or_reparse(&base_root) {
        return None;
    }
    let parent_dir = if parent_rel.is_empty() {
        base_root.clone()
    } else {
        let p = backup_service::safe_child_path(&base_root, &parent_rel).ok()?;
        backup_service::reject_symlink_or_reparse_in_tree(&base_root, &p).ok()?;
        p
    };
    if !parent_dir.is_dir() {
        return None;
    }
    let mut candidates: Vec<((u128, String), PathBuf)> = Vec::new();
    for ent in std::fs::read_dir(&parent_dir).ok()?.flatten() {
        let p = ent.path();
        if backup_service::is_symlink_or_reparse(&p) || !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !matches_single_star_glob(fname, &file_glob) {
            continue;
        }
        let mtime = p
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        candidates.push(((mtime, fname.to_ascii_lowercase()), p));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, target) in candidates.into_iter().take(MAX_CLIENT_LOG_CANDIDATES) {
        if backup_service::reject_symlink_or_reparse_in_tree(&base_root, &target).is_err() {
            continue;
        }
        if let Some(ver) = scan_log_file_last_match(&target, &branches, ci, &literal_prefix) {
            return Some(RemoteProbeResult {
                version: ver,
                build_time: None,
                source_label: "client_log".into(),
            });
        }
    }
    None
}

struct PreparedHttpProbe {
    kind: String,
    url: String,
    method: Option<String>,
    headers: BTreeMap<String, String>,
    body: Option<String>,
    json_path: Option<String>,
    pattern: Option<String>,
    header_name: Option<String>,
    ttl_secs: u64,
}

fn prepare_http_probe(
    inst: &GameInstance,
    game_dir: Option<&Path>,
    local: Option<&LocalProbeResult>,
) -> Option<PreparedHttpProbe> {
    if let Some(ref rp) = inst.remote_version_probe {
        let kind = rp.kind.trim().to_ascii_lowercase();
        if kind.is_empty() || matches!(kind.as_str(), "none" | "offline" | "client_log") {
            return None;
        }
        let raw_url = rp.url.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        let url = substitute_probe_placeholders(raw_url, inst, game_dir, local);
        if security::validate_https_url(&url).is_err() {
            return None;
        }
        let method = match kind.as_str() {
            "http_header" => rp
                .method
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(Some("HEAD"))
                .map(str::to_string),
            _ => rp
                .method
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        };
        let body = rp
            .body
            .as_deref()
            .map(|b| substitute_probe_placeholders(b, inst, game_dir, local));
        if security::validate_http_probe_params(&rp.headers, body.as_deref()).is_err() {
            return None;
        }
        let ttl_secs = rp
            .cache_ttl_secs
            .unwrap_or(DEFAULT_REMOTE_TTL_SECS)
            .clamp(MIN_REMOTE_TTL_SECS, MAX_REMOTE_TTL_SECS);
        return Some(PreparedHttpProbe {
            kind,
            url,
            method,
            headers: rp.headers.clone(),
            body,
            json_path: rp.json_path.clone(),
            pattern: rp.pattern.clone(),
            header_name: rp.header_name.clone(),
            ttl_secs,
        });
    }
    let raw_url = inst.remote_version_url.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let url = substitute_probe_placeholders(raw_url, inst, game_dir, local);
    if security::validate_https_url(&url).is_err() {
        return None;
    }
    Some(PreparedHttpProbe {
        kind: "remote_version_url".into(),
        url,
        method: None,
        headers: BTreeMap::new(),
        body: None,
        json_path: inst.remote_version_json_path.clone(),
        pattern: None,
        header_name: None,
        ttl_secs: DEFAULT_REMOTE_TTL_SECS,
    })
}

fn parse_http_probe_result(
    prep: &PreparedHttpProbe,
    resp: &security::HttpProbeResponse,
) -> Option<RemoteProbeResult> {
    let build_time = resp.headers.get("last-modified").cloned();
    match prep.kind.as_str() {
        "http_json" => {
            let text = decode_text_bom_safe(&resp.bytes);
            let body_clean = strip_utf8_bom(&text);
            let ver = if let Some(jp) = prep.json_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                serde_json::from_str::<Value>(body_clean)
                    .ok()
                    .and_then(|v| extract_json_version_with_pattern(&v, jp, prep.pattern.as_deref()))
            } else {
                launcher_service::parse_remote_version_payload_with_path(body_clean, None)
            }?;
            Some(RemoteProbeResult {
                version: ver,
                build_time,
                source_label: "http_json".into(),
            })
        }
        "http_regex" => {
            let text = decode_text_bom_safe(&resp.bytes);
            let pat = prep.pattern.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
            let ver = regex_extract_first(&text, pat)?;
            Some(RemoteProbeResult {
                version: ver,
                build_time,
                source_label: "http_regex".into(),
            })
        }
        "http_header" => {
            let want_hdr = prep
                .header_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase);
            let raw_val = if let Some(h) = want_hdr {
                resp.headers.get(&h).cloned()
            } else {
                resp.headers
                    .get("etag")
                    .or_else(|| resp.headers.get("last-modified"))
                    .cloned()
            }?;
            let ver = if let Some(pat) = prep.pattern.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                regex_extract_first(&raw_val, pat)?
            } else {
                let cleaned = raw_val
                    .trim()
                    .trim_start_matches("W/")
                    .trim_matches('"')
                    .trim()
                    .to_string();
                clean_version_value(&cleaned)?
            };
            Some(RemoteProbeResult {
                version: ver,
                build_time,
                source_label: "http_header".into(),
            })
        }
        "remote_version_url" => {
            let text = decode_text_bom_safe(&resp.bytes);
            let ver = launcher_service::parse_remote_version_payload_with_path(
                strip_utf8_bom(&text),
                prep.json_path.as_deref(),
            )?;
            Some(RemoteProbeResult {
                version: ver,
                build_time,
                source_label: "remote_version_url".into(),
            })
        }
        _ => None,
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cached_remote_result(inst: &GameInstance) -> Option<RemoteProbeResult> {
    let ver = inst
        .detected_remote_version
        .as_deref()
        .map(str::trim)
        .filter(|v| launcher_service::is_valid_version_tag(v))?;
    Some(RemoteProbeResult {
        version: ver.to_string(),
        build_time: inst.detected_remote_build_time.clone(),
        source_label: inst
            .detected_remote_status
            .clone()
            .unwrap_or_else(|| "cached".into()),
    })
}

fn next_backoff_step(prev_status: Option<&str>) -> (u8, u64) {
    match prev_status.unwrap_or("") {
        s if s.starts_with("backoff_1") => (2, 3600),
        s if s.starts_with("backoff_2") || s.starts_with("backoff_3") => (3, 21600),
        _ => (1, 900),
    }
}

fn probe_remote_game_version_cached_inner<F>(
    inst: &mut GameInstance,
    game_dir: Option<&Path>,
    local: Option<&LocalProbeResult>,
    force_manual: bool,
    now: u64,
    mut fetch_http: F,
) -> RemoteCacheOutcome
where
    F: FnMut(
        &PreparedHttpProbe,
        Option<&str>,
        Option<&str>,
    ) -> Result<security::HttpProbeResponse, String>,
{
    if !inst.has_remote_version_check() {
        return RemoteCacheOutcome::default();
    }
    if let Some(ref rp) = inst.remote_version_probe {
        if rp.kind.trim().eq_ignore_ascii_case("client_log") {
            let eff_dir = game_dir.map(Path::to_path_buf).or_else(|| inst.saved_game_dir());
            if let Some(res) = probe_client_log_version_opt(eff_dir.as_deref(), rp) {
                inst.detected_remote_version = Some(res.version.clone());
                inst.detected_remote_build_time = res.build_time.clone();
                inst.detected_remote_checked_at = Some(now);
                inst.detected_remote_backoff_until = None;
                inst.detected_remote_status = Some("client_log".into());
                return RemoteCacheOutcome {
                    result: Some(res),
                    from_cache: false,
                    cooldown_secs_left: 0,
                    cache_changed: true,
                    diag_log: None,
                };
            }
            return RemoteCacheOutcome {
                result: cached_remote_result(inst),
                from_cache: inst.detected_remote_version.is_some(),
                cooldown_secs_left: 0,
                cache_changed: false,
                diag_log: Some("Passive client_log check found no matching version entry yet".into()),
            };
        }
    }

    let Some(prep) = prepare_http_probe(inst, game_dir, local) else {
        return RemoteCacheOutcome::default();
    };

    // 1) Active backoff blocks network requests and fails open with cached value
    if let Some(until) = inst.detected_remote_backoff_until {
        if until > now {
            let left = until - now;
            let cached = cached_remote_result(inst);
            let ver_hint = cached
                .as_ref()
                .map(|r| format!("; using cached Server {}", r.version))
                .unwrap_or_default();
            return RemoteCacheOutcome {
                result: cached,
                from_cache: true,
                cooldown_secs_left: left,
                cache_changed: false,
                diag_log: Some(format!(
                    "Remote version check deferred (backoff {left}s remaining{ver_hint})"
                )),
            };
        }
    }

    // 2) Hard anti-spam cooldown (60s) applies even when force_manual == true
    if let Some(checked_at) = inst.detected_remote_checked_at {
        if now >= checked_at && now - checked_at < HARD_REMOTE_COOLDOWN_SECS {
            let left = HARD_REMOTE_COOLDOWN_SECS - (now - checked_at);
            let cached = cached_remote_result(inst);
            let ver_hint = cached
                .as_ref()
                .map(|r| format!("; using cached Server {}", r.version))
                .unwrap_or_default();
            return RemoteCacheOutcome {
                result: cached,
                from_cache: true,
                cooldown_secs_left: left,
                cache_changed: false,
                diag_log: Some(format!(
                    "Remote version check skipped (cooldown {left}s remaining{ver_hint})"
                )),
            };
        }
    }

    // 3) Soft TTL applies on automatic/background checks (!force_manual)
    if !force_manual {
        if let Some(checked_at) = inst.detected_remote_checked_at {
            if now >= checked_at && now - checked_at < prep.ttl_secs {
                let left = prep.ttl_secs - (now - checked_at);
                let cached = cached_remote_result(inst);
                let ver_hint = cached
                    .as_ref()
                    .map(|r| format!("; using cached Server {}", r.version))
                    .unwrap_or_default();
                return RemoteCacheOutcome {
                    result: cached,
                    from_cache: true,
                    cooldown_secs_left: 0,
                    cache_changed: false,
                    diag_log: Some(format!(
                        "Remote version check served from cache (TTL {left}s remaining{ver_hint})"
                    )),
                };
            }
        }
    }

    match fetch_http(
        &prep,
        inst.detected_remote_etag.as_deref(),
        inst.detected_remote_last_modified.as_deref(),
    ) {
        Ok(resp) if resp.not_modified => {
            inst.detected_remote_checked_at = Some(now);
            inst.detected_remote_backoff_until = None;
            if let Some(etag) = resp.headers.get("etag") {
                inst.detected_remote_etag = Some(etag.clone());
            }
            if let Some(lm) = resp.headers.get("last-modified") {
                inst.detected_remote_last_modified = Some(lm.clone());
            }
            inst.detected_remote_status = Some("not_modified".into());
            let cached = cached_remote_result(inst);
            let ver_hint = cached
                .as_ref()
                .map(|r| format!(" (Server {})", r.version))
                .unwrap_or_default();
            RemoteCacheOutcome {
                result: cached,
                from_cache: true,
                cooldown_secs_left: 0,
                cache_changed: true,
                diag_log: Some(format!("Remote version check HTTP 304 Not Modified{ver_hint}")),
            }
        }
        Ok(resp) if (200..300).contains(&resp.status) => {
            if let Some(parsed) = parse_http_probe_result(&prep, &resp) {
                inst.detected_remote_version = Some(parsed.version.clone());
                inst.detected_remote_build_time = parsed.build_time.clone();
                inst.detected_remote_checked_at = Some(now);
                inst.detected_remote_backoff_until = None;
                if let Some(etag) = resp.headers.get("etag") {
                    inst.detected_remote_etag = Some(etag.clone());
                }
                if let Some(lm) = resp.headers.get("last-modified") {
                    inst.detected_remote_last_modified = Some(lm.clone());
                }
                inst.detected_remote_status = Some(parsed.source_label.clone());
                let diag = format!(
                    "Remote version check HTTP {} -> Server {} ({})",
                    resp.status, parsed.version, parsed.source_label
                );
                RemoteCacheOutcome {
                    result: Some(parsed),
                    from_cache: false,
                    cooldown_secs_left: 0,
                    cache_changed: true,
                    diag_log: Some(diag),
                }
            } else {
                inst.detected_remote_checked_at = Some(now);
                inst.detected_remote_status = Some("parse_failed".into());
                RemoteCacheOutcome {
                    result: cached_remote_result(inst),
                    from_cache: inst.detected_remote_version.is_some(),
                    cooldown_secs_left: 0,
                    cache_changed: true,
                    diag_log: Some(format!(
                        "Remote version check HTTP {} — configured selector did not match payload",
                        resp.status
                    )),
                }
            }
        }
        Ok(resp) => {
            let (step, step_secs) = next_backoff_step(inst.detected_remote_status.as_deref());
            let wait_secs = resp
                .retry_after_secs
                .map(|s| s.clamp(HARD_REMOTE_COOLDOWN_SECS, MAX_REMOTE_TTL_SECS))
                .unwrap_or(step_secs);
            inst.detected_remote_backoff_until = Some(now.saturating_add(wait_secs));
            inst.detected_remote_status = Some(format!("backoff_{step}:http_{}", resp.status));
            RemoteCacheOutcome {
                result: cached_remote_result(inst),
                from_cache: true,
                cooldown_secs_left: wait_secs,
                cache_changed: true,
                diag_log: Some(format!(
                    "Remote version check returned HTTP {}; backing off {wait_secs}s",
                    resp.status
                )),
            }
        }
        Err(err) => {
            let (step, step_secs) = next_backoff_step(inst.detected_remote_status.as_deref());
            inst.detected_remote_backoff_until = Some(now.saturating_add(step_secs));
            inst.detected_remote_status = Some(format!("backoff_{step}:network"));
            RemoteCacheOutcome {
                result: cached_remote_result(inst),
                from_cache: true,
                cooldown_secs_left: step_secs,
                cache_changed: true,
                diag_log: Some(format!(
                    "Remote version check failed ({}); backing off {step_secs}s",
                    security::humanize_user_error(&err)
                )),
            }
        }
    }
}

/// Non-destructive remote probe test for Settings / Create Instance / Target IDE editors.
/// Returns structured HTTP status, extracted version, or an actionable diagnostic error without mutating cache.
pub fn test_remote_game_version_detailed(
    inst: &GameInstance,
    game_dir: Option<&Path>,
    local: Option<&LocalProbeResult>,
) -> RemoteTestReport {
    if !inst.has_remote_version_check() {
        return RemoteTestReport::default();
    }
    if let Some(ref rp) = inst.remote_version_probe {
        if rp.kind.trim().eq_ignore_ascii_case("client_log") {
            let eff_dir = game_dir.map(Path::to_path_buf).or_else(|| inst.saved_game_dir());
            let raw_p = rp.path.as_deref().unwrap_or("").trim();
            if eff_dir.is_none() && !raw_p.starts_with('$') {
                return RemoteTestReport {
                    error: Some("Game folder is not configured for client_log probe".into()),
                    ..Default::default()
                };
            }
            return match probe_client_log_version_opt(eff_dir.as_deref(), rp) {
                Some(res) => RemoteTestReport {
                    result: Some(res),
                    http_status: None,
                    error: None,
                },
                None => RemoteTestReport {
                    result: None,
                    http_status: None,
                    error: Some("No matching version found in configured log path".into()),
                },
            };
        }
    }
    let raw_url = inst
        .remote_version_probe
        .as_ref()
        .and_then(|rp| rp.url.as_deref())
        .or(inst.remote_version_url.as_deref())
        .map(str::trim)
        .unwrap_or("");
    if raw_url.is_empty() {
        return RemoteTestReport {
            error: Some("Remote endpoint URL is empty".into()),
            ..Default::default()
        };
    }
    let resolved_url = substitute_probe_placeholders(raw_url, inst, game_dir, local);
    if let Err(e) = security::validate_https_url(&resolved_url) {
        return RemoteTestReport {
            error: Some(e),
            ..Default::default()
        };
    }
    let Some(prep) = prepare_http_probe(inst, game_dir, local) else {
        return RemoteTestReport {
            error: Some("Remote HTTP probe parameters rejected by security policy".into()),
            ..Default::default()
        };
    };
    match security::curl_https_probe(
        &prep.url,
        prep.method.as_deref(),
        &prep.headers,
        prep.body.as_deref(),
        None,
        None,
        "6",
        security::MAX_REMOTE_META_BYTES,
    ) {
        Ok(resp) if (200..300).contains(&resp.status) => match parse_http_probe_result(&prep, &resp) {
            Some(parsed) => RemoteTestReport {
                result: Some(parsed),
                http_status: Some(resp.status),
                error: None,
            },
            None => RemoteTestReport {
                result: None,
                http_status: Some(resp.status),
                error: Some(format!(
                    "HTTP {} OK — selector did not match response payload",
                    resp.status
                )),
            },
        },
        Ok(resp) => RemoteTestReport {
            result: None,
            http_status: Some(resp.status),
            error: Some(format!("Server returned HTTP {}", resp.status)),
        },
        Err(e) => RemoteTestReport {
            result: None,
            http_status: None,
            error: Some(security::humanize_user_error(&e)),
        },
    }
}

/// Probes remote game version with local context (`client_log`, placeholder substitution, and HTTPS probes).
/// Stateless (does not mutate cache fields); returns `None` when configured as `"none"` or `"offline"`.
pub fn probe_remote_game_version_with_context(
    inst: &GameInstance,
    game_dir: Option<&Path>,
    local: Option<&LocalProbeResult>,
) -> Option<RemoteProbeResult> {
    if let Some(ref rp) = inst.remote_version_probe {
        if rp.kind.trim().eq_ignore_ascii_case("client_log") {
            let eff_dir = game_dir.map(Path::to_path_buf).or_else(|| inst.saved_game_dir());
            return probe_client_log_version_opt(eff_dir.as_deref(), rp);
        }
    }
    let prep = prepare_http_probe(inst, game_dir, local)?;
    let resp = security::curl_https_probe(
        &prep.url,
        prep.method.as_deref(),
        &prep.headers,
        prep.body.as_deref(),
        None,
        None,
        "6",
        security::MAX_REMOTE_META_BYTES,
    )
    .ok()?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    parse_http_probe_result(&prep, &resp)
}

/// Cached remote probe enforcing 60s hard cooldown, configurable soft TTL (default 30m),
/// `If-None-Match` / `If-Modified-Since` (`HTTP 304`), exponential backoff, and zero-traffic `client_log`.
pub fn probe_remote_game_version_cached(
    inst: &mut GameInstance,
    game_dir: Option<&Path>,
    local: Option<&LocalProbeResult>,
    force_manual: bool,
) -> RemoteCacheOutcome {
    let now = now_unix_secs();
    probe_remote_game_version_cached_inner(inst, game_dir, local, force_manual, now, |prep, inm, ims| {
        security::curl_https_probe(
            &prep.url,
            prep.method.as_deref(),
            &prep.headers,
            prep.body.as_deref(),
            inm,
            ims,
            "6",
            security::MAX_REMOTE_META_BYTES,
        )
    })
}

/// Probes remote game version using declarative `remote_version_probe` or legacy `remote_version_url`.
/// Returns `None` without network I/O when configured as `"none"` or `"offline"`.
#[allow(dead_code)]
pub fn probe_remote_game_version(inst: &GameInstance) -> Option<RemoteProbeResult> {
    probe_remote_game_version_with_context(inst, inst.saved_game_dir().as_deref(), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("imugi_vprobe_{tag}_{ns}"));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn build_synthetic_pe_with_version(version_resource: &[u8]) -> Vec<u8> {
        let mut buf = vec![0u8; 0x400 + 0x200];
        // DOS header
        buf[0..2].copy_from_slice(b"MZ");
        buf[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        // PE header at 0x80
        let pe = 0x80usize;
        buf[pe..pe + 4].copy_from_slice(b"PE\0\0");
        buf[pe + 4..pe + 6].copy_from_slice(&0x8664u16.to_le_bytes());
        buf[pe + 6..pe + 8].copy_from_slice(&1u16.to_le_bytes()); // 1 section
        buf[pe + 20..pe + 22].copy_from_slice(&0xF0u16.to_le_bytes()); // opt header size = 240
        // Optional header (PE32+) at 0x98
        let opt = pe + 24;
        buf[opt..opt + 2].copy_from_slice(&0x020Bu16.to_le_bytes());
        // Resource DataDirectory[2] at opt + 112 + 16
        let rsrc_rva: u32 = 0x2000;
        let rsrc_raw: u32 = 0x400;
        buf[opt + 128..opt + 132].copy_from_slice(&rsrc_rva.to_le_bytes());
        buf[opt + 132..opt + 136].copy_from_slice(&0x400u32.to_le_bytes());
        // Section header .rsrc at opt + 0xF0 = 0x188
        let sec = opt + 0xF0;
        buf[sec..sec + 5].copy_from_slice(b".rsrc");
        buf[sec + 8..sec + 12].copy_from_slice(&0x1000u32.to_le_bytes()); // VirtualSize
        buf[sec + 12..sec + 16].copy_from_slice(&rsrc_rva.to_le_bytes()); // VirtualAddress
        buf[sec + 16..sec + 20].copy_from_slice(&0x1000u32.to_le_bytes()); // SizeOfRawData
        buf[sec + 20..sec + 24].copy_from_slice(&rsrc_raw.to_le_bytes()); // PointerToRawData

        // Resize to accommodate rsrc
        buf.resize(0x1400, 0);
        let b = rsrc_raw as usize;
        // Level 1 dir at rel 0x00: 0 named, 1 id entry (id=16, subdir -> rel 0x20)
        buf[b + 14..b + 16].copy_from_slice(&1u16.to_le_bytes());
        buf[b + 16..b + 20].copy_from_slice(&16u32.to_le_bytes());
        buf[b + 20..b + 24].copy_from_slice(&(0x8000_0000u32 | 0x20).to_le_bytes());
        // Level 2 dir at rel 0x20: 1 id entry (id=1, subdir -> rel 0x40)
        buf[b + 0x20 + 14..b + 0x20 + 16].copy_from_slice(&1u16.to_le_bytes());
        buf[b + 0x20 + 16..b + 0x20 + 20].copy_from_slice(&1u32.to_le_bytes());
        buf[b + 0x20 + 20..b + 0x20 + 24].copy_from_slice(&(0x8000_0000u32 | 0x40).to_le_bytes());
        // Level 3 dir at rel 0x40: 1 id entry (lang=1033, data entry -> rel 0x60)
        buf[b + 0x40 + 14..b + 0x40 + 16].copy_from_slice(&1u16.to_le_bytes());
        buf[b + 0x40 + 16..b + 0x40 + 20].copy_from_slice(&1033u32.to_le_bytes());
        buf[b + 0x40 + 20..b + 0x40 + 24].copy_from_slice(&0x60u32.to_le_bytes());
        // Data entry at rel 0x60 -> payload at rel 0x80 (RVA = 0x2080)
        buf[b + 0x60..b + 0x64].copy_from_slice(&(rsrc_rva + 0x80).to_le_bytes());
        buf[b + 0x64..b + 0x68].copy_from_slice(&(version_resource.len() as u32).to_le_bytes());
        buf[b + 0x80..b + 0x80 + version_resource.len()].copy_from_slice(version_resource);
        buf
    }

    fn fixed_file_info_bytes(pv: (u16, u16, u16, u16)) -> Vec<u8> {
        let mut r = vec![0u8; 64];
        r[0..4].copy_from_slice(&0xFEEF_04BDu32.to_le_bytes());
        let ms = ((pv.0 as u32) << 16) | (pv.1 as u32);
        let ls = ((pv.2 as u32) << 16) | (pv.3 as u32);
        r[8..12].copy_from_slice(&ms.to_le_bytes());
        r[12..16].copy_from_slice(&ls.to_le_bytes());
        r[16..20].copy_from_slice(&ms.to_le_bytes());
        r[20..24].copy_from_slice(&ls.to_le_bytes());
        r
    }

    #[test]
    fn pure_rust_pe_parser_reads_game_version_and_rejects_unity_and_zero() {
        let dir = tmp_dir("pe");
        let good_exe = dir.join("GoodGame.exe");
        fs::write(&good_exe, build_synthetic_pe_with_version(&fixed_file_info_bytes((2, 4, 1, 0)))).unwrap();
        assert_eq!(probe_pe_version_file(&good_exe).as_deref(), Some("2.4.1.0"));

        let unity_exe = dir.join("UnityGame.exe");
        fs::write(&unity_exe, build_synthetic_pe_with_version(&fixed_file_info_bytes((2022, 3, 62, 1234)))).unwrap();
        assert_eq!(probe_pe_version_file(&unity_exe), None, "Unity 20xx.* version must be rejected");

        let unity6_exe = dir.join("Unity6Game.exe");
        fs::write(&unity6_exe, build_synthetic_pe_with_version(&fixed_file_info_bytes((6000, 0, 12, 1)))).unwrap();
        assert_eq!(probe_pe_version_file(&unity6_exe), None, "Unity 6000.* version must be rejected");

        let zero_exe = dir.join("ZeroGame.exe");
        fs::write(&zero_exe, build_synthetic_pe_with_version(&fixed_file_info_bytes((0, 0, 0, 0)))).unwrap();
        assert_eq!(probe_pe_version_file(&zero_exe), None, "0.0.0.0 must be rejected");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn probes_json_regex_utf16_sha256_static_and_auto_waterfall() {
        let dir = tmp_dir("modes");
        let gdir = dir.join("game");
        fs::create_dir_all(gdir.join("Config")).unwrap();
        fs::create_dir_all(gdir.join("data")).unwrap();

        // UTF-8 BOM JSON file
        let mut json_bytes = vec![0xEF, 0xBB, 0xBF];
        json_bytes.extend_from_slice(br#"{"game":{"build":"3.7.2"}}"#);
        fs::write(gdir.join("meta.json"), &json_bytes).unwrap();

        // UTF-16LE INI file for regex_file
        let ini_text = "[/Script/EngineSettings.GeneralProjectSettings]\r\nProjectVersion=1.9.4-rc2\r\n";
        let mut u16_bytes = vec![0xFF, 0xFE];
        for u in ini_text.encode_utf16() {
            u16_bytes.extend_from_slice(&u.to_le_bytes());
        }
        fs::write(gdir.join("Config/DefaultGame.ini"), &u16_bytes).unwrap();
        fs::write(gdir.join("MyGame.exe"), b"MZ-PAYLOAD-BYTES").unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "probe-test".into();
        inst.executable_name = "MyGame.exe".into();
        inst.package_driver = "file_override".into();

        // 1. json_file (dot path & RFC 6901)
        inst.local_version_probe = Some(LocalVersionRule {
            kind: "json_file".into(),
            path: Some("meta.json".into()),
            json_path: Some("game.build".into()),
            ..Default::default()
        });
        assert_eq!(probe_local_game_version(&inst, &gdir, None, &dir).game_version.as_deref(), Some("3.7.2"));

        // 2. regex_file with UTF-16LE + capture group 1
        inst.local_version_probe = Some(LocalVersionRule {
            kind: "regex_file".into(),
            path: Some("Config/DefaultGame.ini".into()),
            pattern: Some(r"(?i)^ProjectVersion\s*=\s*(.+)$".into()),
            ..Default::default()
        });
        assert_eq!(probe_local_game_version(&inst, &gdir, None, &dir).game_version.as_deref(), Some("1.9.4-rc2"));

        // 3. file_sha256 streaming 64 KiB
        inst.local_version_probe = Some(LocalVersionRule {
            kind: "file_sha256".into(),
            ..Default::default()
        });
        let sha_res = probe_local_game_version(&inst, &gdir, None, &dir);
        let gv = sha_res.game_version.as_deref().unwrap();
        assert!(gv.starts_with("sha256:") && gv.len() == 19, "got: {gv}");

        // 4. static
        inst.local_version_probe = Some(LocalVersionRule {
            kind: "static".into(),
            value: Some("9.0.1".into()),
            ..Default::default()
        });
        assert_eq!(probe_local_game_version(&inst, &gdir, None, &dir).game_version.as_deref(), Some("9.0.1"));

        // 5. auto waterfall picks Config/DefaultGame.ini before sha256 fallback
        inst.local_version_probe = None;
        let auto_res = probe_local_game_version(&inst, &gdir, None, &dir);
        assert_eq!(auto_res.game_version.as_deref(), Some("1.9.4-rc2"));
        assert_eq!(auto_res.suggested_rule.as_ref().map(|r| r.kind.as_str()), Some("regex_file"));

        // 6. remote offline returns None without network
        inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "offline".into(),
            url: Some("https://example.com/should-not-call".into()),
            ..Default::default()
        });
        assert!(probe_remote_game_version(&inst).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    fn build_yoo_header(pkg: &str, ver: &str, note: &str) -> Vec<u8> {
        fn push_s(out: &mut Vec<u8>, s: &str) {
            out.extend_from_slice(&(s.len() as u16).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        let mut out = Vec::new();
        out.extend_from_slice(&YOOASSET_MAGIC.to_le_bytes());
        push_s(&mut out, "2.3.1");
        out.extend_from_slice(&[0u8; 11]);
        push_s(&mut out, "RawFileBuildPipeline");
        push_s(&mut out, pkg);
        push_s(&mut out, ver);
        push_s(&mut out, note);
        out
    }

    #[test]
    fn native_yooasset_unity_ggm_and_steam_acf_probes_work_without_addons() {
        let dir = tmp_dir("native_engines");

        // 1. YooAsset OOY0 header probe: newer 7-digit (3540000) beats older 8-digit (35381908) by note timestamp
        let yoo_game = dir.join("yoo_game");
        let base_mf = yoo_game.join("Demo_Data/.res/raw_base_package/ManifestFiles");
        let strm_mf = yoo_game.join("Demo_Data/.res/raw_streaming_package/ManifestFiles");
        fs::create_dir_all(&base_mf).unwrap();
        fs::create_dir_all(&strm_mf).unwrap();
        fs::write(yoo_game.join("game-launcher-config.json"), br#"{"version":"1.0.2"}"#).unwrap();
        fs::write(
            base_mf.join("0release_raw_base_package_35381908.bytes"),
            build_yoo_header("raw_base_package", "35381908", "2026/12/17 23:34:23"),
        ).unwrap();
        fs::write(
            base_mf.join("0release_raw_base_package_3540000.bytes"),
            build_yoo_header("raw_base_package", "3540000", "2026/12/20 12:00:00"),
        ).unwrap();
        fs::write(
            strm_mf.join("0release_raw_streaming_package_3540001.bytes"),
            build_yoo_header("raw_streaming_package", "3540001", "2026/12/20 12:05:00"),
        ).unwrap();

        let mut yoo_inst = GameInstance::new_generic_template();
        yoo_inst.executable_name = "Demo.exe".into();
        yoo_inst.data_dir_name = "Demo_Data".into();
        yoo_inst.launcher_config_file = Some("game-launcher-config.json".into());
        // Auto mode picks YooAsset ahead of static launcher_config_file ("1.0.2")
        let yres = probe_local_game_version(&yoo_inst, &yoo_game, None, &dir);
        assert_eq!(yres.game_version.as_deref(), Some("3540000"));
        assert_eq!(yres.stream_version.as_deref(), Some("3540001"));
        assert_eq!(yres.client_version.as_deref(), Some("1.0.2"));
        assert_eq!(yres.build_time.as_deref(), Some("2026-12-20T12:00:00Z"));
        assert_eq!(yres.source_label, "yooasset_manifest");

        // 2. Unity globalgamemanagers developer bundleVersion probe
        let unity_game = dir.join("unity_game");
        let udata = unity_game.join("Indie_Data");
        fs::create_dir_all(&udata).unwrap();
        fs::write(udata.join("app.info"), b"StudioAlpha\nIndieQuest\n").unwrap();
        let mut ggm = vec![0u8; 64];
        fn push_aligned(out: &mut Vec<u8>, s: &str) {
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
        }
        push_aligned(&mut ggm, "StudioAlpha");
        push_aligned(&mut ggm, "IndieQuest");
        push_aligned(&mut ggm, "1.4.2-beta");
        fs::write(udata.join("globalgamemanagers"), &ggm).unwrap();
        let mut uinst = GameInstance::new_generic_template();
        uinst.executable_name = "Indie.exe".into();
        uinst.data_dir_name = "Indie_Data".into();
        let ures = probe_local_game_version(&uinst, &unity_game, None, &dir);
        assert_eq!(ures.game_version.as_deref(), Some("1.4.2-beta"));
        assert_eq!(ures.source_label, "unity_ggm");

        // 3. Steam appmanifest_<appid>.acf buildid probe
        let steamapps = dir.join("steamapps");
        let steam_game = steamapps.join("common").join("SpaceCraft");
        fs::create_dir_all(&steam_game).unwrap();
        fs::write(steam_game.join("steam_appid.txt"), b"123456\n").unwrap();
        fs::write(
            steamapps.join("appmanifest_123456.acf"),
            b"\"AppState\"\n{\n\t\"appid\"\t\t\"123456\"\n\t\"buildid\"\t\t\"16842901\"\n}\n",
        ).unwrap();
        let mut sinst = GameInstance::new_generic_template();
        sinst.executable_name = "SpaceCraft.exe".into();
        sinst.data_dir_name = String::new();
        let sres = probe_local_game_version(&sinst, &steam_game, None, &dir);
        assert_eq!(sres.game_version.as_deref(), Some("16842901"));
        assert_eq!(sres.source_label, "steam_acf");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn yooasset_prefers_nested_data_dir_over_stale_root_res_when_data_dir_equals_game_dir() {
        let dir = tmp_dir("stale_root_res");
        let game = dir.join("AZUPRO_JP");
        let stale_mf = game.join(".res/raw_base_package/ManifestFiles");
        let live_mf = game.join("AzurPromiliaJP_Data/.res/raw_base_package/ManifestFiles");
        fs::create_dir_all(&stale_mf).unwrap();
        fs::create_dir_all(&live_mf).unwrap();
        fs::write(
            stale_mf.join("0release_raw_base_package_3330236.bytes"),
            build_yoo_header("raw_base_package", "3330236", "2026/10/01 10:00:00"),
        )
        .unwrap();
        fs::write(
            live_mf.join("0release_raw_base_package_35381908.bytes"),
            build_yoo_header("raw_base_package", "35381908", "2026/12/17 23:34:23"),
        )
        .unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.package_driver = "addon".into();
        inst.patcher_addon = Some("imugi-toolkit".into());
        inst.executable_name = "AzurPromiliaJP.exe".into();
        inst.data_dir_name = "AzurPromiliaJP_Data".into();
        inst.local_version_probe = Some(LocalVersionRule {
            kind: "yooasset_manifest".into(),
            ..Default::default()
        });

        // Passing data_dir = Some(&game) (as resolve_data_dir returns for addon/file_override)
        // MUST resolve AzurPromiliaJP_Data/.res (35381908) instead of stale game_dir/.res (3330236).
        let res = probe_local_game_version(&inst, &game, Some(&game), &dir);
        assert_eq!(res.game_version.as_deref(), Some("35381908"));
        assert_eq!(res.source_label, "yooasset_manifest");

        // Fallback to game_dir/.res works ONLY when nested Data/.res and Data/StreamingAssets/.res do not exist.
        fs::remove_dir_all(game.join("AzurPromiliaJP_Data/.res")).unwrap();
        let fallback = probe_local_game_version(&inst, &game, Some(&game), &dir);
        assert_eq!(fallback.game_version.as_deref(), Some("3330236"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_log_tail_regex_extracts_last_mjlog_match_and_substitutes_safe_placeholders() {
        let dir = tmp_dir("client_log_placeholders");
        let game = dir.join("AZUPRO_JP");
        let log_dir = game.join("PersistentDataPath/Log");
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(game.join("steam_appid.txt"), b"246810\n").unwrap();

        // Older log file (lower name/mtime)
        fs::write(
            log_dir.join("MJLog_2026_1210_0900_00.log"),
            "[Version Info]Asset server:[3075915.3330236.3330236.3330236.3330236]\n",
        )
        .unwrap();
        // Login log where match is >1.5 MiB before EOF (realistic gameplay log appended after login)
        let mut big = Vec::with_capacity(1700 * 1024);
        big.extend_from_slice(b"[19:26:55.100][1][Important]-[Login]-[Version Info]Asset server:[3075915.35380001.3538000.35380001.3538000]\n");
        big.extend_from_slice(b"[19:27:12.383][1][Important]-[Login]-[Version Info]Asset server:[3075915.35381908.3538223.35381908.3538223]\n");
        let gameplay_line = b"[20:01:00.000][Info] gameplay tick frame update payload padding line\n";
        while big.len() < 1600 * 1024 {
            big.extend_from_slice(gameplay_line);
        }
        fs::write(log_dir.join("MJLog_2026_1218_1926_53.log"), &big).unwrap();
        // Even newer tiny aborted session log with zero login matches -> must fall back to 1218_1926_53!
        fs::write(
            log_dir.join("MJLog_2026_1219_0800_00.log"),
            "[08:00:01.000][Info] startup aborted before login\n",
        )
        .unwrap();

        let rule = RemoteVersionProbe {
            kind: "client_log".into(),
            path: Some("PersistentDataPath/Log/MJLog_*.log".into()),
            pattern: Some(r"Asset server:\[[0-9]+\.([0-9]+)\.".into()),
            ..Default::default()
        };
        let res = probe_client_log_version(&game, &rule).expect("client_log match");
        assert_eq!(res.version, "35381908");
        assert_eq!(res.source_label, "client_log");

        // Traversal path rejected
        let bad_rule = RemoteVersionProbe {
            kind: "client_log".into(),
            path: Some("../Log/MJLog_*.log".into()),
            pattern: Some(r"Asset server:\[[0-9]+\.([0-9]+)\.".into()),
            ..Default::default()
        };
        assert!(probe_client_log_version(&game, &bad_rule).is_none());

        // Safe placeholder substitution vs unsafe injection values
        let mut inst = GameInstance::new_generic_template();
        inst.server = "JP".into();
        let local = LocalProbeResult {
            game_version: Some("35381908".into()),
            stream_version: Some("3538223".into()),
            client_version: Some("1.0.2".into()),
            ..Default::default()
        };
        let url = substitute_probe_placeholders(
            "https://api.example.com/v?g={local_version}&s={stream_version}&c={client_version}&r={server}&id={steam_appid}",
            &inst,
            Some(&game),
            Some(&local),
        );
        assert_eq!(url, "https://api.example.com/v?g=35381908&s=3538223&c=1.0.2&r=JP&id=246810");

        let unsafe_local = LocalProbeResult {
            game_version: Some("../../evil?a=1".into()),
            ..Default::default()
        };
        let safe_out = substitute_probe_placeholders(
            "https://api.example.com/v?g={local_version}",
            &inst,
            Some(&game),
            Some(&unsafe_local),
        );
        assert_eq!(safe_out, "https://api.example.com/v?g={local_version}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_cache_enforces_60s_cooldown_30m_ttl_304_and_exponential_backoff() {
        let mut inst = GameInstance::new_generic_template();
        inst.remote_version_probe = Some(RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://api.example.com/version.json".into()),
            json_path: Some("/version".into()),
            ..Default::default()
        });

        let mut calls = 0usize;
        let t0 = 1_700_000_000u64;

        // 1) Initial 200 OK populates cache, ETag, Last-Modified
        let out1 = probe_remote_game_version_cached_inner(&mut inst, None, None, false, t0, |_, inm, ims| {
            calls += 1;
            assert!(inm.is_none() && ims.is_none());
            let mut h = BTreeMap::new();
            h.insert("etag".into(), "\"etag-v1\"".into());
            h.insert("last-modified".into(), "Thu, 17 Dec 2026 23:34:23 GMT".into());
            Ok(security::HttpProbeResponse {
                status: 200,
                bytes: br#"{"version":"35381908"}"#.to_vec(),
                headers: h,
                not_modified: false,
                retry_after_secs: None,
            })
        });
        assert_eq!(calls, 1);
        assert!(!out1.from_cache);
        assert_eq!(out1.result.as_ref().map(|r| r.version.as_str()), Some("35381908"));
        assert_eq!(inst.detected_remote_etag.as_deref(), Some("\"etag-v1\""));

        // 2) Within 60s hard cooldown, even force_manual=true skips network!
        let out_cd = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t0 + 30, |_, _, _| {
            calls += 1;
            unreachable!("must not hit network during 60s cooldown");
        });
        assert_eq!(calls, 1);
        assert!(out_cd.from_cache);
        assert_eq!(out_cd.cooldown_secs_left, 30);
        assert_eq!(out_cd.result.as_ref().map(|r| r.version.as_str()), Some("35381908"));

        // 3) After 60s but within 30m TTL, auto (!force_manual) serves cache without network
        let out_ttl = probe_remote_game_version_cached_inner(&mut inst, None, None, false, t0 + 600, |_, _, _| {
            calls += 1;
            unreachable!("must not hit network within 30m soft TTL");
        });
        assert_eq!(calls, 1);
        assert!(out_ttl.from_cache);
        assert_eq!(out_ttl.cooldown_secs_left, 0);

        // 4) After 60s with force_manual=true sends ETag & handles HTTP 304 cleanly
        let out_304 = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t0 + 600, |_, inm, ims| {
            calls += 1;
            assert_eq!(inm, Some("\"etag-v1\""));
            assert_eq!(ims, Some("Thu, 17 Dec 2026 23:34:23 GMT"));
            Ok(security::HttpProbeResponse {
                status: 304,
                bytes: Vec::new(),
                headers: BTreeMap::new(),
                not_modified: true,
                retry_after_secs: None,
            })
        });
        assert_eq!(calls, 2);
        assert!(out_304.from_cache && out_304.cache_changed);
        assert_eq!(inst.detected_remote_checked_at, Some(t0 + 600));
        assert_eq!(out_304.result.as_ref().map(|r| r.version.as_str()), Some("35381908"));

        // 5) Exponential backoff on 429/503: 900s -> 3600s -> 21600s, failing open with cached version
        let t_fail1 = t0 + 3000;
        let b1 = probe_remote_game_version_cached_inner(&mut inst, None, None, false, t_fail1, |_, _, _| {
            calls += 1;
            Ok(security::HttpProbeResponse { status: 429, ..Default::default() })
        });
        assert_eq!(calls, 3);
        assert_eq!(b1.cooldown_secs_left, 900);
        assert_eq!(b1.result.as_ref().map(|r| r.version.as_str()), Some("35381908"));

        // Active backoff blocks network even with force_manual=true
        let b1_active = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t_fail1 + 100, |_, _, _| {
            unreachable!("must respect active backoff");
        });
        assert_eq!(b1_active.cooldown_secs_left, 800);

        let t_fail2 = t_fail1 + 901;
        let b2 = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t_fail2, |_, _, _| {
            calls += 1;
            Ok(security::HttpProbeResponse { status: 503, ..Default::default() })
        });
        assert_eq!(calls, 4);
        assert_eq!(b2.cooldown_secs_left, 3600);

        let t_fail3 = t_fail2 + 3601;
        let b3 = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t_fail3, |_, _, _| {
            calls += 1;
            Err("offline".into())
        });
        assert_eq!(calls, 5);
        assert_eq!(b3.cooldown_secs_left, 21600);

        // Retry-After overrides default backoff step
        let t_fail4 = t_fail3 + 21601;
        let b4 = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t_fail4, |_, _, _| {
            calls += 1;
            Ok(security::HttpProbeResponse {
                status: 429,
                retry_after_secs: Some(300),
                ..Default::default()
            })
        });
        assert_eq!(calls, 6);
        assert_eq!(b4.cooldown_secs_left, 300);
    }

    #[test]
    fn monkey_reload_silent_cooldown_blocks_http_spam_and_emits_diag_log() {
        let mut inst = GameInstance::new_generic_template();
        inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://cdn.example.com/ver.json".into()),
            json_path: Some("/version".into()),
            ..Default::default()
        });
        let mut calls = 0usize;
        let t0 = 1_800_000_000u64;

        // Simulate 5 rapid monkey-reloads (force_manual=true) within 20 seconds -> only 1 actual HTTP call!
        for step in 0..5u64 {
            let out = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t0 + step * 4, |_, _, _| {
                calls += 1;
                let mut hdrs = BTreeMap::new();
                hdrs.insert("etag".into(), "\"v35381908\"".into());
                Ok(security::HttpProbeResponse {
                    status: 200,
                    bytes: br#"{"version":"35381908"}"#.to_vec(),
                    headers: hdrs,
                    not_modified: false,
                    retry_after_secs: None,
                })
            });
            assert_eq!(out.result.as_ref().map(|r| r.version.as_str()), Some("35381908"));
            if step == 0 {
                assert!(!out.from_cache);
                assert_eq!(out.cooldown_secs_left, 0);
            } else {
                assert!(out.from_cache);
                assert!(out.cooldown_secs_left > 0);
                assert!(out.diag_log.as_deref().is_some_and(|d| d.contains("cooldown") && d.contains("35381908")));
            }
        }
        assert_eq!(calls, 1, "rapid monkey reloads within 60s must only hit server once");

        // After 61s, explicit reload re-validates with ETag (304 Not Modified)
        let after_cd = probe_remote_game_version_cached_inner(&mut inst, None, None, true, t0 + 61, |_, inm, _| {
            calls += 1;
            assert_eq!(inm, Some("\"v35381908\""));
            Ok(security::HttpProbeResponse {
                status: 304,
                not_modified: true,
                ..Default::default()
            })
        });
        assert_eq!(calls, 2);
        assert!(after_cd.diag_log.as_deref().is_some_and(|d| d.contains("304")));
    }

    #[test]
    fn detailed_remote_test_reports_client_log_and_security_blocks() {
        let dir = tmp_dir("detailed_remote_test");
        let log_dir = dir.join("PersistentDataPath").join("Log");
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(
            log_dir.join("MJLog_2026_1220_1000_00.log"),
            "[10:00:01][Version Info]Asset server:[3075915.35381908.3538223.35381908.3538223]\n",
        )
        .unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "client_log".into(),
            path: Some("PersistentDataPath/Log/MJLog_*.log".into()),
            pattern: Some(r"Asset server:\[[0-9]+\.([0-9]+)\.".into()),
            ..Default::default()
        });
        assert!(is_passive_client_log_probe(&inst));
        let ok_rep = test_remote_game_version_detailed(&inst, Some(&dir), None);
        assert_eq!(ok_rep.result.as_ref().map(|r| r.version.as_str()), Some("35381908"));
        assert!(ok_rep.error.is_none());

        // SSRF private host must be rejected with clear diagnostic error without network call
        inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://127.0.0.1/version.json".into()),
            json_path: Some("/version".into()),
            ..Default::default()
        });
        let ssrf_rep = test_remote_game_version_detailed(&inst, Some(&dir), None);
        assert!(ssrf_rep.result.is_none());
        assert!(ssrf_rep.error.as_deref().is_some_and(|e| e.to_ascii_lowercase().contains("private") || e.to_ascii_lowercase().contains("loopback")));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn user_scope_probe_roots_and_regex_json_header_extraction() {
        // 1. Safe user-scope root token validation
        for ok in [
            "$LOCALAPPDATALOW/Company/Game/Player.log",
            "$LOCALAPPDATA/Game/Saved/Logs/Game_*.log",
            "$APPDATA/Launcher/version.json",
            "$DOCUMENTS/My Games/Demo/game.log",
        ] {
            let (tok, _, _) = backup_service::validate_safe_probe_path(ok, true).expect("valid token path");
            assert!(tok.is_some(), "expected token for {ok}");
        }
        for bad in [
            "$WINDIR/system.ini",
            "$LOCALAPPDATALOW/",
            "$LOCALAPPDATALOW/../escape.log",
            "$LOCALAPPDATA/C:/bad.log",
            "$APPDATA/*/wildcard.log",
        ] {
            assert!(backup_service::validate_safe_probe_path(bad, true).is_err(), "must reject {bad}");
        }

        // 2. JSON + optional regex capture extracts build from URL/filename in both local json_file and http_json
        let payload: Value = serde_json::from_str(
            r#"{"data":{"pkg_url":"https://cdn.example.com/builds/rel_35381908_win64.zip"}}"#,
        )
        .unwrap();
        assert_eq!(
            extract_json_version_with_pattern(&payload, "/data/pkg_url", Some(r"rel_([0-9]+)_win64")),
            Some("35381908".into())
        );

        // 3. HTTP JSON + HTTP Header with optional regex capture in parse_http_probe_result
        let mut inst = GameInstance::new_generic_template();
        inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://cdn.example.com/api/version".into()),
            method: Some("POST".into()),
            body: Some(r#"{"server":"{server}"}"#.into()),
            json_path: Some("/data/pkg_url".into()),
            pattern: Some(r"rel_([0-9]+)_win64".into()),
            cache_ttl_secs: Some(900),
            ..Default::default()
        });
        assert!(inst.validate().is_ok());
        let prep_json = prepare_http_probe(&inst, None, None).expect("prep http_json POST");
        assert_eq!(prep_json.method.as_deref(), Some("POST"));
        assert_eq!(prep_json.body.as_deref(), Some(r#"{"server":"GLOBAL"}"#));
        let resp_json = security::HttpProbeResponse {
            status: 200,
            bytes: br#"{"data":{"pkg_url":"https://cdn.example.com/builds/rel_35381908_win64.zip"}}"#.to_vec(),
            ..Default::default()
        };
        let parsed_json = parse_http_probe_result(&prep_json, &resp_json).expect("parsed http_json regex");
        assert_eq!(parsed_json.version, "35381908");

        let mut hdr_inst = GameInstance::new_generic_template();
        hdr_inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_header".into(),
            url: Some("https://cdn.example.com/latest".into()),
            header_name: Some("content-disposition".into()),
            pattern: Some(r"build-([0-9.]+)\.zip".into()),
            ..Default::default()
        });
        let prep_hdr = prepare_http_probe(&hdr_inst, None, None).expect("prep http_header");
        let mut hdrs = BTreeMap::new();
        hdrs.insert("content-disposition".into(), r#"attachment; filename="game-build-2.4.1.zip""#.into());
        let resp_hdr = security::HttpProbeResponse { status: 200, headers: hdrs, ..Default::default() };
        let parsed_hdr = parse_http_probe_result(&prep_hdr, &resp_hdr).expect("parsed http_header regex");
        assert_eq!(parsed_hdr.version, "2.4.1");

        // 4. Local json_file with pattern extracts build from nested URL field
        let dir = tmp_dir("json_file_regex");
        fs::write(dir.join("launcher.json"), r#"{"manifest":"https://cdn.example.com/v_900123.bin"}"#).unwrap();
        let mut local_inst = GameInstance::new_generic_template();
        local_inst.local_version_probe = Some(crate::instance::LocalVersionRule {
            kind: "json_file".into(),
            path: Some("launcher.json".into()),
            json_path: Some("/manifest".into()),
            pattern: Some(r"v_([0-9]+)\.bin".into()),
            ..Default::default()
        });
        let loc_res = probe_local_game_version(&local_inst, &dir, None, &dir);
        assert_eq!(loc_res.game_version.as_deref(), Some("900123"));
        let _ = fs::remove_dir_all(&dir);
    }
}
