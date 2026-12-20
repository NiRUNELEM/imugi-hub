use crate::services::{backup_service, catalog_service, instance_service};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const SETTINGS_FILE: &str = "settings.json";
pub const SOURCES_FILE: &str = "sources.json";
pub const DEFAULT_CATALOG_SOURCE: &str = "catalog/instances_catalog.json";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Compile-time pinned official GitHub release anchor (cannot be edited in UI or overridden by settings.json).
/// Set `OFFICIAL_GITHUB_OWNER` and `OFFICIAL_RELEASE_PUBKEY_HEX` before building the production release binary.
pub const OFFICIAL_GITHUB_OWNER: &str = "NiRUNELEM";
pub const OFFICIAL_HUB_REPO: &str = "imugi-hub";
pub const OFFICIAL_INSTANCES_REPO: &str = "imugi-instances";
pub const OFFICIAL_ADDONS_REPO: &str = "imugi-addons";
#[allow(dead_code)]
pub const OFFICIAL_LANG_PACKS_REPO: &str = "imugi-lang-packs";
pub const THIRD_PARTY_RISK_POLICY_VERSION: u32 = 1;
/// 64-hex Ed25519 verifying public key embedded at compile time (matching private key stays strictly offline).
pub const OFFICIAL_RELEASE_PUBKEY_HEX: &str = "bf2ce50646acd7ab1f70ae2aec90f356769c708d9e011dc6064e6c93f732fda4";

pub fn official_app_update_url_for_channel(channel: &str) -> Option<String> {
    let owner = OFFICIAL_GITHUB_OWNER.trim();
    if owner.is_empty() { return None; }
    if channel.eq_ignore_ascii_case("alpha") {
        Some(format!("https://api.github.com/repos/{owner}/{OFFICIAL_HUB_REPO}/releases?per_page=10"))
    } else {
        Some(format!("https://api.github.com/repos/{owner}/{OFFICIAL_HUB_REPO}/releases/latest"))
    }
}

pub fn official_hub_repo_url() -> String {
    let owner = OFFICIAL_GITHUB_OWNER.trim();
    if owner.is_empty() { "https://github.com/".into() } else { format!("https://github.com/{owner}/{OFFICIAL_HUB_REPO}") }
}

pub fn official_instances_catalog_url() -> Option<String> {
    let owner = OFFICIAL_GITHUB_OWNER.trim();
    (!owner.is_empty()).then(|| format!("https://raw.githubusercontent.com/{owner}/{OFFICIAL_INSTANCES_REPO}/main/instances_catalog.json"))
}

pub fn official_addons_catalog_url() -> Option<String> {
    let owner = OFFICIAL_GITHUB_OWNER.trim();
    (!owner.is_empty()).then(|| format!("https://raw.githubusercontent.com/{owner}/{OFFICIAL_ADDONS_REPO}/main/addons_catalog.json"))
}

pub fn is_app_update_configured() -> bool {
    !OFFICIAL_GITHUB_OWNER.trim().is_empty() && OFFICIAL_RELEASE_PUBKEY_HEX.trim().len() == 64
}

fn matches_official_github_repos(url: &str, allowed_repos: &[&str]) -> bool {
    let owner = OFFICIAL_GITHUB_OWNER.trim();
    if owner.is_empty() {
        return false;
    }
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if lower.starts_with("https://github.com/") {
        &trimmed["https://github.com/".len()..]
    } else if lower.starts_with("https://raw.githubusercontent.com/") {
        &trimmed["https://raw.githubusercontent.com/".len()..]
    } else {
        return false;
    };
    let mut parts = rest.split('/');
    let Some(u_owner) = parts.next() else { return false; };
    let Some(u_repo_raw) = parts.next() else { return false; };
    let u_repo = u_repo_raw.split(['?', '#']).next().unwrap_or("");
    u_owner.eq_ignore_ascii_case(owner)
        && allowed_repos.iter().any(|r| u_repo.eq_ignore_ascii_case(r))
}

/// Returns true iff `url` points to an official pinned Imugi GitHub repository
/// (`imugi-hub`, `imugi-instances`, `imugi-addons`, or `imugi-lang-packs`) over HTTPS.
#[allow(dead_code)]
pub fn is_official_source_url(url: &str) -> bool {
    matches_official_github_repos(
        url,
        &[
            OFFICIAL_HUB_REPO,
            OFFICIAL_INSTANCES_REPO,
            OFFICIAL_ADDONS_REPO,
            OFFICIAL_LANG_PACKS_REPO,
        ],
    )
}

/// Returns true iff `url` points to the official pinned `imugi-addons` GitHub repository over HTTPS.
pub fn is_official_addon_source_url(url: &str) -> bool {
    matches_official_github_repos(url, &[OFFICIAL_ADDONS_REPO])
}

/// Hints Windows to trim idle resident pages from the process Working Set (`SetProcessWorkingSetSize(-1, -1)`).
/// Keeps the GUI 100% live and instant to resume (<10 ms soft page fault) while freeing RAM for games.
pub fn trim_working_set_memory() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn SetProcessWorkingSetSize(h_process: isize, min_ws: usize, max_ws: usize) -> i32;
        }
        unsafe {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
}

/// Returns the Win32 `HWND` of this Imugi Hub window so native OS file/folder pickers and DWM attributes target the main framed window.
pub fn app_window_hwnd() -> isize {
    #[cfg(windows)]
    {
        const GWL_STYLE: i32 = -16;
        const WS_CAPTION: u32 = 0x00C0_0000;
        #[link(name = "user32")]
        extern "system" {
            fn GetForegroundWindow() -> isize;
            fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
            fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
            fn IsWindowVisible(hwnd: isize) -> i32;
            #[cfg(target_pointer_width = "64")]
            fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
            #[cfg(target_pointer_width = "32")]
            #[link_name = "GetWindowLongW"]
            fn GetWindowLongPtrW(hwnd: isize, n_index: i32) -> isize;
        }
        let my_pid = std::process::id();
        unsafe {
            let fg = GetForegroundWindow();
            if fg != 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, &mut pid);
                if pid == my_pid && (GetWindowLongPtrW(fg, GWL_STYLE) as u32 & WS_CAPTION) == WS_CAPTION {
                    return fg;
                }
            }
            struct Ctx {
                pid: u32,
                found_visible: isize,
                found_hidden: isize,
            }
            extern "system" fn visit(hwnd: isize, lparam: isize) -> i32 {
                unsafe {
                    let ctx = &mut *(lparam as *mut Ctx);
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    if pid != ctx.pid {
                        return 1;
                    }
                    if (GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION) != WS_CAPTION {
                        return 1;
                    }
                    if IsWindowVisible(hwnd) != 0 {
                        ctx.found_visible = hwnd;
                        return 0;
                    }
                    if ctx.found_hidden == 0 {
                        ctx.found_hidden = hwnd;
                    }
                    1
                }
            }
            let mut ctx = Ctx { pid: my_pid, found_visible: 0, found_hidden: 0 };
            EnumWindows(visit, (&mut ctx as *mut Ctx) as isize);
            if ctx.found_visible != 0 { ctx.found_visible } else { ctx.found_hidden }
        }
    }
    #[cfg(not(windows))]
    { 0 }
}

/// Applies Windows 11 DWM corner preference (`0 => DWMWCP_DONOTROUND`, `1..=5 => DWMWCP_ROUNDSMALL`,
/// `_ => DWMWCP_ROUND`) and dark frame borders (`DWMWA_USE_IMMERSIVE_DARK_MODE`) to the main HWND
/// without triggering a `WM_NCCALCSIZE` swapchain stall via `SetWindowPos`.
pub fn apply_window_corner_preference(corner_radius: u8) {
    #[cfg(windows)]
    {
        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
        const DWMWCP_DONOTROUND: i32 = 1;
        const DWMWCP_ROUND: i32 = 2;
        const DWMWCP_ROUNDSMALL: i32 = 3;
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: isize,
                dw_attribute: u32,
                pv_attribute: *const std::ffi::c_void,
                cb_attribute: u32,
            ) -> i32;
        }
        let hwnd = app_window_hwnd();
        if hwnd == 0 {
            return;
        }
        let dark: i32 = 1;
        let pref: i32 = match corner_radius {
            0 => DWMWCP_DONOTROUND,
            1..=5 => DWMWCP_ROUNDSMALL,
            _ => DWMWCP_ROUND,
        };
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&pref as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = corner_radius;
    }
}

/// Returns true iff the current OS foreground window belongs to this Imugi Hub process (<0.01 ms).
pub fn is_app_window_foreground() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn GetForegroundWindow() -> isize;
            fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
        }
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd == 0 { return false; }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            pid == std::process::id()
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Copies UTF-8 text to the Windows clipboard as UTF-16 (`CF_UNICODETEXT`).
pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        const CF_UNICODETEXT: u32 = 13;
        const GMEM_MOVEABLE: u32 = 0x0002;
        #[link(name = "user32")]
        extern "system" {
            fn OpenClipboard(hwnd: isize) -> i32;
            fn EmptyClipboard() -> i32;
            fn SetClipboardData(format: u32, mem: isize) -> isize;
            fn CloseClipboard() -> i32;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalAlloc(flags: u32, bytes: usize) -> isize;
            fn GlobalLock(mem: isize) -> *mut u16;
            fn GlobalUnlock(mem: isize) -> i32;
            fn GlobalFree(mem: isize) -> isize;
        }
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = wide.len() * std::mem::size_of::<u16>();
        unsafe {
            if OpenClipboard(0) == 0 {
                return Err("Could not open system clipboard".into());
            }
            let _ = EmptyClipboard();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem == 0 {
                let _ = CloseClipboard();
                return Err("Could not allocate clipboard buffer".into());
            }
            let ptr = GlobalLock(hmem);
            if ptr.is_null() {
                let _ = GlobalFree(hmem);
                let _ = CloseClipboard();
                return Err("Could not lock clipboard buffer".into());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, hmem) == 0 {
                let _ = GlobalFree(hmem);
                let _ = CloseClipboard();
                return Err("Could not write text to clipboard".into());
            }
            let _ = CloseClipboard();
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err("Clipboard copy is only supported on Windows".into())
    }
}

#[derive(Deserialize, Default)]
struct SourcesSeed {
    #[serde(default)]
    registry_urls: Vec<String>,
}

fn default_true() -> bool { true }
fn default_max_backups() -> usize { 1 }
fn default_grid_cols() -> u8 { 3 }
fn default_card_h() -> u16 { 238 }
fn default_accent() -> String { "blue".into() }
fn default_surface() -> String { "graphite".into() }
fn default_op94() -> u8 { 94 }
fn default_op92() -> u8 { 92 }
fn default_op95() -> u8 { 95 }
fn default_btn_op() -> u8 { 88 }
fn default_dim52() -> u8 { 52 }
fn default_corner_radius() -> u8 { 10 }
fn default_bg_mode() -> String { "image".into() }
fn default_hub_card_style() -> String { "card".into() }
fn default_hub_scroll_mode() -> String { "vertical".into() }

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct AppearanceSettings {
    #[serde(default = "default_grid_cols")]
    pub grid_columns: u8,
    #[serde(default = "default_card_h")]
    pub card_height: u16,
    #[serde(default = "default_hub_card_style")]
    pub hub_card_style: String,
    #[serde(default = "default_hub_scroll_mode")]
    pub hub_scroll_mode: String,
    #[serde(default = "default_accent")]
    pub accent: String,
    #[serde(default = "default_surface")]
    pub surface_theme: String,
    #[serde(default = "default_op94")]
    pub top_bar_opacity: u8,
    #[serde(default = "default_op92")]
    pub bottom_bar_opacity: u8,
    #[serde(default = "default_op95")]
    pub panel_opacity: u8,
    #[serde(default = "default_btn_op")]
    pub button_opacity: u8,
    #[serde(default = "default_dim52")]
    pub backdrop_dim: u8,
    #[serde(default)]
    pub backdrop_blur: u8,
    #[serde(default = "default_corner_radius")]
    pub corner_radius: u8,
    #[serde(default = "default_bg_mode")]
    pub bg_mode: String,
    #[serde(default)]
    pub bg_color: String,
    #[serde(default)]
    pub app_bg_path: Option<String>,
    #[serde(default = "default_true")]
    pub drag_scroll: bool,
    #[serde(default)]
    pub hero_transitions: bool,
    #[serde(default)]
    pub page_transitions: bool,
    #[serde(default)]
    pub edge_fade: bool,
    #[serde(default)]
    pub glass_borders: bool,
    #[serde(default)]
    pub card_hover_glow: bool,
    #[serde(default)]
    pub animate_layout: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            grid_columns: 3, card_height: 238, hub_card_style: "card".into(), hub_scroll_mode: "vertical".into(), accent: "blue".into(), surface_theme: "graphite".into(),
            top_bar_opacity: 94, bottom_bar_opacity: 92, panel_opacity: 95, button_opacity: 88, backdrop_dim: 52, backdrop_blur: 0, corner_radius: 10,
            bg_mode: "image".into(), bg_color: String::new(), app_bg_path: None,
            drag_scroll: true, hero_transitions: false, page_transitions: false, edge_fade: false, glass_borders: false, card_hover_glow: false, animate_layout: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LauncherSettings {
    #[serde(default = "default_true")]
    pub auto_scan_on_start: bool,
    #[serde(default = "default_true")]
    pub check_app_update_on_start: bool,
    #[serde(default = "default_true")]
    pub check_instance_update_on_start: bool,
    #[serde(default = "default_true")]
    pub check_pack_update_on_start: bool,
    #[serde(default = "default_true")]
    pub auto_update_instance_on_open: bool,
    #[serde(default = "default_true")]
    pub auto_update_and_patch_on_play: bool,
    #[serde(default)]
    pub close_after_launch: bool,
    #[serde(default)]
    pub developer_mode: bool,
    #[serde(default = "default_true")]
    pub show_overview_wizard: bool,
    #[serde(default)]
    pub welcome_dismissed: bool,
    #[serde(default = "default_max_backups")]
    pub max_backup_versions: usize,
    #[serde(default)]
    pub appearance: AppearanceSettings,
    #[serde(default)]
    pub catalog_source_url: Option<String>,
    #[serde(default)]
    pub catalog_sources: Vec<String>,
    #[serde(default, alias = "plugin_sources")]
    pub addon_sources: Vec<String>,
    #[serde(default)]
    pub last_profile_id: Option<String>,
    #[serde(default)]
    pub log_dir: Option<String>,
    #[serde(default = "default_update_channel")]
    pub update_channel: String,
    #[serde(default)]
    pub ui_locale: Option<String>,
    #[serde(default)]
    pub registry_urls: Vec<String>,
    #[serde(default)]
    pub third_party_risk_accepted: bool,
    #[serde(default)]
    pub third_party_risk_version: u32,
}

impl Default for LauncherSettings {
    fn default() -> Self {
        Self {
            auto_scan_on_start: true,
            check_app_update_on_start: true,
            check_instance_update_on_start: true,
            check_pack_update_on_start: true,
            auto_update_instance_on_open: true,
            auto_update_and_patch_on_play: true,
            close_after_launch: false,
            developer_mode: false,
            show_overview_wizard: true,
            welcome_dismissed: false,
            max_backup_versions: 1,
            appearance: AppearanceSettings::default(),
            catalog_source_url: None,
            catalog_sources: official_instances_catalog_url().map(|u| vec![u]).unwrap_or_else(|| vec![DEFAULT_CATALOG_SOURCE.into()]),
            addon_sources: official_addons_catalog_url().map(|u| vec![u]).unwrap_or_default(),
            last_profile_id: None,
            log_dir: None,
            update_channel: default_update_channel(),
            ui_locale: None,
            registry_urls: Vec::new(),
            third_party_risk_accepted: false,
            third_party_risk_version: 0,
        }
    }
}

impl LauncherSettings {
    pub fn effective_log_dir(&self, app_root: &Path) -> PathBuf {
        self.log_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| app_root.join("logs"))
    }

    pub fn effective_catalog_sources(&self) -> Vec<String> {
        let mut out: Vec<String> = self.catalog_sources.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if let Some(legacy) = self.catalog_source_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if !out.iter().any(|x| x.eq_ignore_ascii_case(legacy)) { out.push(legacy.to_string()); }
        }
        if out.is_empty() {
            out.push(official_instances_catalog_url().unwrap_or_else(|| DEFAULT_CATALOG_SOURCE.into()));
        }
        out
    }

    pub fn effective_addon_sources(&self, app_root: &Path) -> Vec<String> {
        let mut out: Vec<String> = self.addon_sources.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if out.is_empty() {
            if let Some(official) = official_addons_catalog_url() {
                out.push(official);
            } else {
                let def = crate::services::addon_service::DEFAULT_ADDON_SOURCE;
                if app_root.join(def.replace('/', "\\")).is_file() {
                    out.push(def.to_string());
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub download_url: String,
    pub sha256: Option<String>,
    pub signature_verified: bool,
    pub notes: String,
}

fn default_update_channel() -> String { "stable".into() }

#[derive(Deserialize, Default)]
struct GitHubReleaseAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Deserialize, Default)]
struct AppReleaseDoc {
    #[serde(default)]
    version: String,
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    download_url: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubReleaseAsset>,
}

fn clean_sha256_hex(raw: &str) -> Option<String> {
    let s = raw.trim().strip_prefix("sha256:").or_else(|| raw.trim().strip_prefix("SHA256:")).unwrap_or(raw.trim()).trim();
    if s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) { Some(s.to_ascii_lowercase()) } else { None }
}

fn extract_sha256_for_asset(text: &str, asset_name: &str) -> Option<String> {
    let mut fallback = None;
    for line in text.lines() {
        let low = line.to_ascii_lowercase();
        for tok in line.split(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | ',' | ';' | '`' | '*')) {
            if let Some(hex) = clean_sha256_hex(tok) {
                if !asset_name.is_empty() && low.contains(&asset_name.to_ascii_lowercase()) { return Some(hex); }
                if fallback.is_none() { fallback = Some(hex); }
            }
        }
    }
    fallback
}

/// Checks the compile-time locked official GitHub Release channel.
/// Enforces pinned feed URL, pinned GitHub download origin, mandatory SHA-256, and pre-download Ed25519 signature verification.
pub fn check_app_update(app_root: &Path) -> Result<AppUpdateInfo, String> {
    let ch = load_settings(app_root).update_channel;
    check_app_update_for_channel(app_root, &ch)
}

/// Same as `check_app_update`, using an explicit channel (`"stable"` or `"alpha"`).
pub fn check_app_update_for_channel(app_root: &Path, channel: &str) -> Result<AppUpdateInfo, String> {
    let feed = official_app_update_url_for_channel(channel)
        .ok_or_else(|| "Official GitHub release channel is not configured in this build yet".to_string())?;
    let pubkey = OFFICIAL_RELEASE_PUBKEY_HEX.trim();
    if pubkey.len() != 64 {
        return Err("Embedded Ed25519 release signing key is not configured in this build yet".into());
    }
    check_app_update_with_policy(
        app_root,
        &feed,
        Some((OFFICIAL_GITHUB_OWNER.trim(), OFFICIAL_HUB_REPO)),
        Some(pubkey),
    )
}

pub const NO_ALPHA_RELEASE_ERR: &str = "NO_ALPHA_RELEASE";

pub fn is_no_alpha_release_error(err: &str) -> bool {
    err == NO_ALPHA_RELEASE_ERR
}

fn release_doc_ver(r: &AppReleaseDoc) -> &str {
    if !r.version.trim().is_empty() { r.version.trim() } else { r.tag_name.trim() }
}

fn select_best_release_doc(bytes: &[u8], allow_prerelease: bool) -> Result<AppReleaseDoc, String> {
    let bytes = crate::services::version_probe::strip_utf8_bom_bytes(bytes);
    if let Ok(single) = serde_json::from_slice::<AppReleaseDoc>(bytes) {
        return Ok(single);
    }
    let list: Vec<AppReleaseDoc> = serde_json::from_slice(bytes)
        .map_err(|e| format!("Invalid app release JSON: {e}"))?;
    if allow_prerelease && !list.iter().any(|r| !r.draft && r.prerelease && !release_doc_ver(r).is_empty()) {
        return Err(NO_ALPHA_RELEASE_ERR.to_string());
    }
    list.into_iter()
        .filter(|r| !r.draft && (allow_prerelease || !r.prerelease) && !release_doc_ver(r).is_empty())
        .max_by(|a, b| catalog_service::compare_pack_versions(release_doc_ver(a), release_doc_ver(b)))
        .ok_or_else(|| "No published GitHub releases found for this channel".to_string())
}

pub(crate) fn check_app_update_with_policy(
    app_root: &Path,
    raw_feed: &str,
    pinned_owner_repo: Option<(&str, &str)>,
    required_pubkey_hex: Option<&str>,
) -> Result<AppUpdateInfo, String> {
    let eff = catalog_service::resolve_source_url(app_root, raw_feed);
    if let Some((owner, repo)) = pinned_owner_repo {
        crate::services::security::validate_official_release_feed_url(&eff, owner, repo)?;
    }
    let bytes = instance_service::read_url_bytes(&eff, "10")?;
    let is_alpha_feed = eff.contains("/releases?");
    let doc = select_best_release_doc(&bytes, is_alpha_feed)?;
    let latest_raw = if !doc.version.trim().is_empty() { doc.version.trim() } else { doc.tag_name.trim() };
    if latest_raw.is_empty() { return Err("Release JSON missing version / tag_name".into()); }
    let latest = latest_raw.trim_start_matches(['v', 'V']).to_string();
    let update_available = catalog_service::compare_pack_versions(APP_VERSION, &latest) == std::cmp::Ordering::Less;

    let best_asset = doc.assets.iter()
        .find(|a| { let n = a.name.to_ascii_lowercase(); n.ends_with(".exe") && (n.contains("imugi") || n.contains("win")) })
        .or_else(|| doc.assets.iter().find(|a| a.name.to_ascii_lowercase().ends_with(".exe")))
        .or_else(|| doc.assets.iter().find(|a| { let n = a.name.to_ascii_lowercase(); n.ends_with(".zip") && (n.contains("imugi") || n.contains("win")) }))
        .or_else(|| doc.assets.iter().find(|a| a.name.to_ascii_lowercase().ends_with(".zip")));

    let download_url = if !doc.download_url.trim().is_empty() {
        doc.download_url.clone()
    } else if let Some(a) = best_asset.filter(|a| !a.browser_download_url.trim().is_empty()) {
        a.browser_download_url.clone()
    } else {
        doc.html_url.clone()
    };

    if update_available {
        if let Some((owner, repo)) = pinned_owner_repo {
            crate::services::security::validate_official_release_asset_url(&download_url, owner, repo)?;
        } else {
            crate::services::security::enforce_origin_isolation(&eff, &download_url)?;
        }
    }

    let asset_name = best_asset.map(|a| a.name.as_str()).unwrap_or("");
    let mut sha256 = doc.sha256.as_deref().and_then(clean_sha256_hex)
        .or_else(|| best_asset.and_then(|a| a.digest.as_deref()).and_then(clean_sha256_hex));
    if sha256.is_none() {
        if let Some(sum_asset) = doc.assets.iter().find(|a| {
            let n = a.name.to_ascii_lowercase();
            n.contains("sha256") || n.ends_with(".sha256") || n == "checksums.txt"
        }) {
            let sum_eff = catalog_service::resolve_source_url(app_root, &sum_asset.browser_download_url);
            let sum_allowed = if let Some((owner, repo)) = pinned_owner_repo {
                crate::services::security::validate_official_release_asset_url(&sum_eff, owner, repo).is_ok()
            } else {
                crate::services::security::enforce_origin_isolation(&eff, &sum_eff).is_ok()
            };
            if sum_allowed {
                if let Ok(sb) = instance_service::read_url_bytes(&sum_eff, "10") {
                    sha256 = extract_sha256_for_asset(&String::from_utf8_lossy(&sb), asset_name);
                }
            }
        }
    }
    if sha256.is_none() {
        let notes_body = if !doc.notes.trim().is_empty() { &doc.notes } else { &doc.body };
        sha256 = extract_sha256_for_asset(notes_body, asset_name);
    }

    // Pre-download Ed25519 cryptographic signature verification (fail-closed when a pubkey is pinned).
    let mut signature_verified = false;
    if update_available {
        if let Some(pubkey_hex) = required_pubkey_hex.map(str::trim).filter(|s| !s.is_empty()) {
            let want_sha = sha256.as_deref()
                .ok_or_else(|| "Release missing 64-hex SHA-256 checksum required for Ed25519 verification".to_string())?;
            let expected_sig_name = format!("{}.sig", asset_name.to_ascii_lowercase());
            let sig_asset = doc.assets.iter().find(|a| a.name.to_ascii_lowercase() == expected_sig_name)
                .or_else(|| doc.assets.iter().find(|a| a.name.to_ascii_lowercase().ends_with(".sig")))
                .ok_or_else(|| "Release missing detached Ed25519 signature (.sig) — refusing unverified update".to_string())?;
            let sig_eff = catalog_service::resolve_source_url(app_root, &sig_asset.browser_download_url);
            if let Some((owner, repo)) = pinned_owner_repo {
                crate::services::security::validate_official_release_asset_url(&sig_eff, owner, repo)?;
            } else {
                crate::services::security::enforce_origin_isolation(&eff, &sig_eff)?;
            }
            let sig_bytes = instance_service::read_url_bytes(&sig_eff, "10")?;
            let sig_txt = String::from_utf8_lossy(&sig_bytes);
            crate::services::security::verify_ed25519_release_sig(pubkey_hex, &latest, want_sha, &sig_txt)?;
            signature_verified = true;
        }
    }

    Ok(AppUpdateInfo {
        current_version: APP_VERSION.into(),
        latest_version: latest,
        update_available,
        download_url,
        sha256,
        signature_verified,
        notes: if !doc.notes.trim().is_empty() { doc.notes } else { doc.body },
    })
}

/// Resets app-global settings back to defaults (OS locale auto-detect, default local catalog source).
pub fn reset_to_defaults(app_root: &Path) -> Result<LauncherSettings, String> {
    let cfg = LauncherSettings {
        registry_urls: load_default_sources(app_root),
        ..LauncherSettings::default()
    };
    save_settings(app_root, &cfg)?;
    Ok(cfg)
}

/// Reads default non-placeholder registry URLs from `sources.json` (like `/etc/pacman.conf` / `paru` repos).
pub fn load_default_sources(app_root: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(app_root.join(SOURCES_FILE)) else { return Vec::new(); };
    let Ok(seed) = serde_json::from_str::<SourcesSeed>(crate::services::version_probe::strip_utf8_bom(&raw)) else { return Vec::new(); };
    seed.registry_urls
        .into_iter()
        .map(|u| u.trim().to_string())
        .filter(|u| (u.starts_with("https://") || u.starts_with("file://")) && !u.contains('<'))
        .collect()
}

pub fn load_settings(app_root: &Path) -> LauncherSettings {
    let path = app_root.join(SETTINGS_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return LauncherSettings {
            registry_urls: load_default_sources(app_root),
            ..LauncherSettings::default()
        };
    };
    serde_json::from_str(crate::services::version_probe::strip_utf8_bom(&raw)).unwrap_or_default()
}

pub fn save_settings(app_root: &Path, settings: &LauncherSettings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    backup_service::atomic_write_bytes(&app_root.join(SETTINGS_FILE), json.as_bytes())
}

const STORAGE_DATA_FILES: &[&str] = &[SETTINGS_FILE, SOURCES_FILE];
const STORAGE_DATA_DIRS: &[&str] = &["instances", "packages", "addons", "local_repos", "workspaces", "custom", "assets", "catalog", "logs"];

fn norm_win_path(p: &Path) -> String {
    fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn validate_storage_path_bounds(dir: &Path) -> Result<(), String> {
    let raw = dir.to_string_lossy();
    if raw.trim().is_empty() || raw.contains('\0') || crate::services::security::is_unc_or_device_path(&raw) {
        return Err(format!("Refusing network/UNC or device path for app storage: {}", dir.display()));
    }
    if !dir.is_absolute() || dir.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return Err("Storage directory must be an absolute path without parent traversal".into());
    }
    if dir.parent().is_none() {
        return Err("Refusing drive root as storage directory — choose a dedicated subfolder (e.g. D:\\ImugiHub)".into());
    }
    let check_forbidden = |p: &Path| -> Result<(), String> {
        let s = p.to_string_lossy();
        if crate::services::security::is_unc_or_device_path(&s) {
            return Err(format!("Refusing network/UNC or device path for app storage: {}", dir.display()));
        }
        let low = s
            .trim()
            .trim_start_matches(r"\\?\")
            .trim_start_matches("//?/")
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        for forbidden in ["\\windows", "\\system32", "\\syswow64", "\\program files", "\\program files (x86)", "\\programdata"] {
            if low.ends_with(forbidden) || low.contains(&format!("{forbidden}\\")) {
                return Err(format!("Refusing system directory for app storage: {}", dir.display()));
            }
        }
        Ok(())
    };
    check_forbidden(dir)?;
    if let Ok(canon) = fs::canonicalize(dir) {
        check_forbidden(&canon)?;
    }
    Ok(())
}

/// Validates that a user-selected Data Storage directory is absolute, non-root, non-system, and writable.
pub fn validate_storage_dir(dir: &Path) -> Result<PathBuf, String> {
    validate_storage_path_bounds(dir)?;
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create storage directory: {e}"))?;
    let probe = dir.join(".imugi_write_probe");
    fs::write(&probe, b"ok").map_err(|e| format!("Storage directory is not writable: {e}"))?;
    let _ = fs::remove_file(&probe);
    Ok(dir.to_path_buf())
}

fn copy_tree_safe(src: &Path, dst: &Path) -> Result<usize, String> {
    let Ok(meta) = fs::symlink_metadata(src) else { return Ok(0); };
    if meta.file_type().is_symlink() || !meta.is_dir() { return Ok(0); }
    fs::create_dir_all(dst).map_err(|e| format!("Create {} failed: {e}", dst.display()))?;
    let mut count = 0usize;
    for ent in fs::read_dir(src).map_err(|e| format!("Read {} failed: {e}", src.display()))?.flatten() {
        let Ok(ft) = ent.file_type() else { continue; };
        if ft.is_symlink() { continue; }
        let sp = ent.path();
        let dp = dst.join(ent.file_name());
        if ft.is_dir() {
            count += copy_tree_safe(&sp, &dp)?;
        } else if ft.is_file() {
            fs::copy(&sp, &dp).map_err(|e| format!("Copy {} -> {} failed: {e}", sp.display(), dp.display()))?;
            count += 1;
        }
    }
    Ok(count)
}

/// Safely switches persistent storage directory, copying existing user data without deleting originals until verified,
/// and records/clears the bootstrap pointer in `%APPDATA%\ImugiHub\storage.json`.
pub fn switch_storage_dir(
    pointer_path: &Path,
    default_root: &Path,
    current_root: &Path,
    new_root: &Path,
    migrate: bool,
) -> Result<(PathBuf, usize), String> {
    let valid = validate_storage_dir(new_root)?;
    let cur_n = norm_win_path(current_root);
    let new_n = norm_win_path(&valid);
    if cur_n == new_n {
        return Err("Selected folder is already the active storage directory".into());
    }
    if migrate && (new_n.starts_with(&format!("{cur_n}\\")) || cur_n.starts_with(&format!("{new_n}\\"))) {
        return Err("Cannot migrate storage into a nested subfolder or parent of the current storage directory".into());
    }
    let mut copied = 0usize;
    if migrate {
        for f in STORAGE_DATA_FILES {
            let sp = current_root.join(f);
            if sp.is_file() {
                fs::copy(&sp, valid.join(f)).map_err(|e| format!("Copy {f} failed: {e}"))?;
                copied += 1;
            }
        }
        for d in STORAGE_DATA_DIRS {
            copied += copy_tree_safe(&current_root.join(d), &valid.join(d))?;
        }
    }
    let is_def = new_n == norm_win_path(default_root);
    crate::instance::write_storage_pointer(pointer_path, (!is_def).then_some(valid.as_path()))?;
    Ok((valid, copied))
}

pub fn apply_storage_dir_change(current_root: &Path, new_root: &Path, migrate: bool) -> Result<(PathBuf, usize), String> {
    switch_storage_dir(
        &crate::instance::storage_pointer_path(),
        &crate::instance::default_appdata_root(),
        current_root,
        new_root,
        migrate,
    )
}

pub fn reset_storage_dir_to_appdata(current_root: &Path, migrate: bool) -> Result<(PathBuf, usize), String> {
    let def = crate::instance::default_appdata_root();
    switch_storage_dir(&crate::instance::storage_pointer_path(), &def, current_root, &def, migrate)
}

/// Checks every installed instance before wiping all app data.
/// Returns a list of blocking reasons if any instance is still patched, running, or has unfinished work.
pub fn check_wipe_all_data_blockers(app_root: &Path) -> Vec<String> {
    let mut blockers = Vec::new();
    let mut checked_backup_dirs: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let instances = crate::instance::load_all_instances(app_root).unwrap_or_default();
    for inst in &instances {
        let inst_root = crate::instance::resolve_instance_root(app_root, inst);
        let bdir = crate::instance::resolve_app_path(&inst_root, &inst.backup_dir);
        checked_backup_dirs.insert(bdir.clone());
        let rep = crate::services::launcher_service::inspect_game_state(
            inst,
            inst.saved_game_dir().as_deref(),
            inst.saved_launcher_exe().as_deref(),
            &bdir,
        );
        if rep.is_patched {
            blockers.push(format!("{} — patched (restore original files first)", inst.display_name));
        }
        if rep.game_running {
            blockers.push(format!("{} — game is running", inst.display_name));
        }
        if rep.launcher_running {
            blockers.push(format!("{} — launcher is running", inst.display_name));
        }
        let mf_path = bdir.join(backup_service::MANIFEST_NAME);
        if mf_path.exists() {
            match backup_service::load_manifest(&bdir) {
                Ok(mf) => {
                    let has_patched = mf.commit_started || mf.files.iter().any(|f| f.patched_sha256.is_some());
                    if has_patched && !rep.is_patched {
                        blockers.push(format!("{} — active/unfinished patch backup present (restore original files first)", inst.display_name));
                    }
                }
                Err(_) => {
                    blockers.push(format!("{} — unreadable backup manifest present (verify or restore before wiping)", inst.display_name));
                }
            }
        }
    }
    // Fail closed for raw instance subdirectories whose instance.json or backup_manifest.json is unreadable/active.
    let insts_root = app_root.join(crate::instance::DEFAULT_INSTANCES_DIR);
    if let Ok(rd) = fs::read_dir(&insts_root) {
        for ent in rd.flatten() {
            let sub = ent.path();
            if !sub.is_dir() { continue; }
            let name = ent.file_name().to_string_lossy().into_owned();
            let inst_file = sub.join(crate::instance::INSTANCE_MANIFEST_FILE);
            if inst_file.exists() && crate::instance::load_profile_file(&inst_file).is_err() {
                blockers.push(format!("{name} — unreadable instance.json present (inspect or fix before wiping)"));
            }
            let bdir = sub.join("backup");
            if !checked_backup_dirs.contains(&bdir) && bdir.join(backup_service::MANIFEST_NAME).exists() {
                match backup_service::load_manifest(&bdir) {
                    Ok(mf) => {
                        if mf.commit_started || mf.files.iter().any(|f| f.patched_sha256.is_some()) {
                            blockers.push(format!("{name} — active/unfinished patch backup present (restore original files first)"));
                        }
                    }
                    Err(_) => {
                        blockers.push(format!("{name} — unreadable backup manifest present (verify or restore before wiping)"));
                    }
                }
            }
        }
    }
    if let Ok(rd) = fs::read_dir(app_root) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with(".staging") || name == ".update_staging" {
                blockers.push(format!("Pending temporary work folder: {}", ent.file_name().to_string_lossy()));
            }
        }
    }
    blockers
}

/// Permanently wipes all Imugi Hub user data (instances, packages, add-ons, workspaces, settings,
/// logs, catalog, and `%APPDATA%\ImugiHub`) so uninstalling leaves zero leftover files.
/// Refuses to proceed if any instance is still patched, running, or has unfinished work.
pub fn wipe_all_app_data(app_root: &Path) -> Result<usize, String> {
    validate_storage_path_bounds(app_root)?;
    let blockers = check_wipe_all_data_blockers(app_root);
    if !blockers.is_empty() {
        return Err(format!("Cannot wipe app data yet:\n- {}", blockers.join("\n- ")));
    }
    let mut removed = 0usize;
    let known_files = ["settings.json", "settings.json.tmp", "sources.json", "sources.json.tmp", "storage_location.txt"];
    for d in STORAGE_DATA_DIRS.iter().chain(["backup", ".update_staging"].iter()) {
        let p = app_root.join(d);
        if p.exists() {
            fs::remove_dir_all(&p).map_err(|e| format!("Failed to remove {}: {e}", p.display()))?;
            removed += 1;
        }
    }
    for f in known_files {
        let p = app_root.join(f);
        if p.is_file() {
            fs::remove_file(&p).map_err(|e| format!("Failed to remove {}: {e}", p.display()))?;
            removed += 1;
        }
    }
    let def_root = crate::instance::default_appdata_root();
    let ptr = crate::instance::storage_pointer_path();
    let env_override = std::env::var("IMUGI_DATA_DIR").ok().is_some_and(|v| !v.trim().is_empty());
    let app_is_def = crate::instance::is_same_dir_path(app_root, &def_root);
    let mut ptr_existed = false;
    if (!env_override || app_is_def) && ptr.is_file() {
        let _ = fs::remove_file(&ptr);
        ptr_existed = true;
        removed += 1;
    }
    if app_root.exists() {
        let _ = fs::remove_dir(app_root);
    }
    if def_root.exists() && (!env_override || app_is_def || ptr_existed) {
        let _ = fs::remove_dir(&def_root);
    }
    Ok(removed)
}

pub fn export_logs_to_path(log_path: &Path, lines: &[String]) -> Result<PathBuf, String> {
    let body = lines.join("\n") + "\n";
    backup_service::atomic_write_bytes(log_path, body.as_bytes())?;
    Ok(log_path.to_path_buf())
}

const PS_OWNER_PRELUDE: &str = concat!(
    "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
    "Add-Type -AssemblyName System.Windows.Forms; ",
    "$h = [long]$env:IMUGI_OWNER_HWND; ",
    "$o = if ($h -ne 0) { ",
    "Add-Type -TypeDefinition 'using System; using System.Windows.Forms; public class ImugiWin : IWin32Window { private IntPtr h; public IntPtr Handle { get { return h; } } public ImugiWin(long p) { h = new IntPtr(p); } }' -ReferencedAssemblies System.Windows.Forms; ",
    "New-Object ImugiWin($h) ",
    "} else { $f = New-Object System.Windows.Forms.Form; $f.TopMost = $true; $f }; "
);

/// Native Windows Save File Picker via STA PowerShell (owned by Imugi Hub HWND so it stays on top).
fn pick_save_dialog(title: &str, initial_dir: Option<&Path>, default_name: &str, filter: &str, err_ctx: &str) -> Result<Option<PathBuf>, String> {
    if let Some(d) = initial_dir { let _ = fs::create_dir_all(d); }
    let ps = format!(
        "{PS_OWNER_PRELUDE}$d = New-Object System.Windows.Forms.SaveFileDialog; $d.Title = $env:IMUGI_TITLE; $d.FileName = $env:IMUGI_NAME; $d.Filter = $env:IMUGI_FILTER; if ($env:IMUGI_DIR) {{ $d.InitialDirectory = $env:IMUGI_DIR }}; if ($d.ShowDialog($o) -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $d.FileName }}"
    );
    let mut cmd = Command::new(crate::services::security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    crate::services::security::no_window(&mut cmd)
        .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &ps])
        .env("IMUGI_OWNER_HWND", app_window_hwnd().to_string())
        .env("IMUGI_TITLE", title)
        .env("IMUGI_NAME", default_name)
        .env("IMUGI_FILTER", filter);
    if let Some(d) = initial_dir { cmd.env("IMUGI_DIR", d); }
    let out = cmd.output().map_err(|e| format!("Failed to open {err_ctx}: {e}"))?;
    let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if picked.is_empty() { Ok(None) } else { Ok(Some(PathBuf::from(picked))) }
}

pub fn pick_save_log_dialog(title: &str, initial_dir: &Path, default_name: &str) -> Result<Option<PathBuf>, String> {
    pick_save_dialog(title, Some(initial_dir), default_name, "Log Files (*.log;*.txt)|*.log;*.txt|All Files (*.*)|*.*", "save dialog")
}

/// Native Windows Folder Picker via STA PowerShell (owned by Imugi Hub HWND so it stays on top).
pub fn pick_folder_dialog(title: &str) -> Result<Option<PathBuf>, String> {
    let ps = format!(
        "{PS_OWNER_PRELUDE}$d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = $env:IMUGI_TITLE; $d.UseDescriptionForTitle = $true; if ($d.ShowDialog($o) -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $d.SelectedPath }}"
    );
    let mut cmd = Command::new(crate::services::security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    crate::services::security::no_window(&mut cmd)
        .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &ps])
        .env("IMUGI_OWNER_HWND", app_window_hwnd().to_string())
        .env("IMUGI_TITLE", title);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to open folder dialog: {e}"))?;
    let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if picked.is_empty() { Ok(None) } else { Ok(Some(PathBuf::from(picked))) }
}

/// Shared native Windows OpenFileDialog helper via STA PowerShell (owned by Imugi Hub HWND so it stays on top).
fn pick_file_dialog(title: &str, filter: &str, err_ctx: &str) -> Result<Option<PathBuf>, String> {
    let ps = format!(
        "{PS_OWNER_PRELUDE}$d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = $env:IMUGI_TITLE; $d.Filter = $env:IMUGI_FILTER; if ($d.ShowDialog($o) -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $d.FileName }}"
    );
    let mut cmd = Command::new(crate::services::security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    crate::services::security::no_window(&mut cmd)
        .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &ps])
        .env("IMUGI_OWNER_HWND", app_window_hwnd().to_string())
        .env("IMUGI_TITLE", title)
        .env("IMUGI_FILTER", filter);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to open {err_ctx}: {e}"))?;
    let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if picked.is_empty() { Ok(None) } else { Ok(Some(PathBuf::from(picked))) }
}

pub fn pick_exe_dialog(title: &str) -> Result<Option<PathBuf>, String> {
    pick_file_dialog(title, "Executable (*.exe)|*.exe|All Files (*.*)|*.*", "file dialog")
}

pub fn pick_import_package_dialog(title: &str) -> Result<Option<PathBuf>, String> {
    pick_file_dialog(title, "Package (*.imugi.zip;*.zip;*.json)|*.imugi.zip;*.zip;*.json|All Files (*.*)|*.*", "import dialog")
}

pub fn pick_export_zip_dialog(title: &str, default_name: &str) -> Result<Option<PathBuf>, String> {
    pick_save_dialog(title, None, default_name, "Imugi Package (*.imugi.zip)|*.imugi.zip|Zip Archive (*.zip)|*.zip", "export dialog")
}

pub fn pick_export_recipe_dialog(title: &str, default_name: &str) -> Result<Option<PathBuf>, String> {
    pick_save_dialog(title, None, default_name, "Imugi Instance Recipe (*.json)|*.json", "export recipe dialog")
}

pub fn pick_image_dialog(title: &str) -> Result<Option<PathBuf>, String> {
    pick_file_dialog(title, "Image Files (*.png;*.webp;*.jpg;*.jpeg;*.bmp)|*.png;*.webp;*.jpg;*.jpeg;*.bmp|All Files (*.*)|*.*", "image dialog")
}

pub const ICON_MAX_BYTES: usize = 8 * 1024 * 1024;
pub const ICON_MAX_DIM: u32 = 2048;
pub const BG_MAX_BYTES: usize = 50 * 1024 * 1024;
pub const BG_MAX_DIM: u32 = 16384;

/// Parses magic bytes & exact pixel dimensions for PNG, WebP (VP8/VP8L/VP8X), JPEG, and BMP.
pub fn inspect_image_bytes(b: &[u8]) -> Result<(&'static str, u32, u32), String> {
    if b.len() >= 24 && b.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR") {
        let w = u32::from_be_bytes([b[16], b[17], b[18], b[19]]);
        let h = u32::from_be_bytes([b[20], b[21], b[22], b[23]]);
        return Ok(("png", w, h));
    }
    if b.len() >= 30 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        match &b[12..16] {
            b"VP8X" => {
                let w = 1 + (b[24] as u32 | ((b[25] as u32) << 8) | ((b[26] as u32) << 16));
                let h = 1 + (b[27] as u32 | ((b[28] as u32) << 8) | ((b[29] as u32) << 16));
                return Ok(("webp", w, h));
            }
            b"VP8L" if b[20] == 0x2F => {
                let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
                return Ok(("webp", (bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1));
            }
            b"VP8 " if b.len() >= 30 && b[23] == 0x9D && b[24] == 0x01 && b[25] == 0x2A => {
                let w = u16::from_le_bytes([b[26], b[27]]) as u32 & 0x3FFF;
                let h = u16::from_le_bytes([b[28], b[29]]) as u32 & 0x3FFF;
                return Ok(("webp", w, h));
            }
            _ => return Err("Unsupported WebP variant".into()),
        }
    }
    if b.len() >= 26 && &b[0..2] == b"BM" {
        let w = i32::from_le_bytes([b[18], b[19], b[20], b[21]]).unsigned_abs();
        let h = i32::from_le_bytes([b[22], b[23], b[24], b[25]]).unsigned_abs();
        return Ok(("bmp", w, h));
    }
    if b.len() >= 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < b.len() {
            if b[i] != 0xFF { i += 1; continue; }
            while i < b.len() && b[i] == 0xFF { i += 1; }
            if i >= b.len() { break; }
            let marker = b[i]; i += 1;
            if matches!(marker, 0xD8 | 0xD9 | 0x01) || (0xD0..=0xD7).contains(&marker) { continue; }
            if i + 2 > b.len() { break; }
            let seg_len = u16::from_be_bytes([b[i], b[i + 1]]) as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) && i + 7 <= b.len() {
                let h = u16::from_be_bytes([b[i + 3], b[i + 4]]) as u32;
                let w = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                return Ok(("jpg", w, h));
            }
            if seg_len < 2 { break; }
            i = i.saturating_add(seg_len);
        }
        return Err("Corrupt JPEG header".into());
    }
    Err("Unsupported or corrupt image format (supported: PNG, WebP, JPG, BMP)".into())
}

/// Validates raw image bytes against format, byte size, and pixel dimension limits without writing to disk.
pub fn validate_image_bytes_limits(bytes: &[u8], is_icon: bool) -> Result<(&'static str, u32, u32), String> {
    let (max_b, max_d, kind_lbl) = if is_icon { (ICON_MAX_BYTES, ICON_MAX_DIM, "Icon") } else { (BG_MAX_BYTES, BG_MAX_DIM, "Background/Cover") };
    if bytes.len() > max_b {
        return Err(format!("{kind_lbl} file too large ({:.1} MB > max {} MB)", bytes.len() as f64 / 1_048_576.0, max_b / 1_048_576));
    }
    let (ext, w, h) = inspect_image_bytes(bytes)?;
    if w < 16 || h < 16 || w > max_d || h > max_d {
        return Err(format!("{kind_lbl} dimensions {w}x{h} out of range (allowed: 16..={max_d}px)"));
    }
    Ok((ext, w, h))
}

/// Validates an image file on disk against format, size, and dimension limits without copying it yet.
pub fn validate_image_file_limits(src: &Path, is_icon: bool) -> Result<(&'static str, u32, u32), String> {
    let bytes = fs::read(src).map_err(|e| format!("Failed to read image: {e}"))?;
    validate_image_bytes_limits(&bytes, is_icon)
}

/// Validates raw image bytes (format, file size, and pixel dimensions),
/// cleans stale extensions, and writes `<dst_dir>/<stem>.<ext>` atomically.
pub fn validate_and_import_image_bytes(bytes: &[u8], dst_dir: &Path, stem: &str, is_icon: bool) -> Result<(PathBuf, u32, u32, &'static str), String> {
    let (ext, w, h) = validate_image_bytes_limits(bytes, is_icon)?;
    fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    for old_ext in ["png", "webp", "jpg", "jpeg", "bmp"] {
        let old = dst_dir.join(format!("{stem}.{old_ext}"));
        if old.is_file() { let _ = fs::remove_file(old); }
    }
    let dst = dst_dir.join(format!("{stem}.{ext}"));
    backup_service::atomic_write_bytes(&dst, bytes)?;
    Ok((dst, w, h, ext))
}

/// Validates image format, file size, and pixel dimensions (enforcing Icon <= 1024px / 2MB, HD Cover/BG <= 4K / 15MB),
/// cleans stale extensions, and writes `<dst_dir>/<stem>.<ext>` atomically.
pub fn validate_and_import_image(src: &Path, dst_dir: &Path, stem: &str, is_icon: bool) -> Result<(PathBuf, u32, u32, &'static str), String> {
    let bytes = fs::read(src).map_err(|e| format!("Failed to read image: {e}"))?;
    validate_and_import_image_bytes(&bytes, dst_dir, stem, is_icon)
}

pub fn pick_json_dialog(title: &str) -> Result<Option<PathBuf>, String> {
    pick_file_dialog(title, "JSON / JSONL (*.json;*.jsonl)|*.json;*.jsonl|All Files (*.*)|*.*", "JSON dialog")
}

pub fn pick_addon_zip_dialog(title: &str) -> Result<Option<PathBuf>, String> {
    pick_file_dialog(title, "Imugi Add-on (*.imugi-addon.zip;*.zip)|*.imugi-addon.zip;*.zip", "add-on dialog")
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct UnityFolderProbe {
    pub id: String,
    pub display_name: String,
    pub executable_name: String,
    pub data_dir_name: String,
    pub launcher_exe_name: String,
    pub game_exe: Option<String>,
    pub launcher_exe: Option<String>,
    pub game_dir: String,
    pub engine: String,
    pub recommended_driver: String,
}

fn is_noise_utility_exe(file_name: &str) -> bool {
    let low = file_name.to_ascii_lowercase();
    let stem = low.strip_suffix(".exe").unwrap_or(&low);
    const PREFIXES: &[&str] = &[
        "unins", "uninst", "uninstall", "setup", "install", "createdump", "crash",
        "ue4prereq", "ueprereq", "vcredist", "vc_redist", "dxsetup", "hpatchz",
        "clearthirdparty", "msedgewebview", "notification_helper", "elevated_tracing",
        "easyanticheat", "battleye", "zfgamebrowser", "unitycrashhandler",
        "krinstallexternal", "bsengine", "vc_runtime", "dotnet", "directx",
    ];
    PREFIXES.iter().any(|p| stem.starts_with(p))
        || stem.contains("crashreport")
        || stem.contains("crashhandler")
        || stem.contains("updater")
        || stem.contains("prereq")
        || stem.contains("redist")
        || stem.contains("webview")
}

fn slugify_probe_id(raw: &str, fallback: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let clean = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if clean.is_empty() { fallback.into() } else { clean }
}

fn scan_exes_bounded(
    root: &Path,
    max_depth: usize,
    budget: &mut usize,
    out: &mut Vec<(usize, PathBuf)>,
    is_unreal: &mut bool,
) {
    let mut queue = std::collections::VecDeque::new();
    queue.push_back((root.to_path_buf(), 0usize));
    while let Some((dir, depth)) = queue.pop_front() {
        if *budget == 0 { break; }
        let Ok(rd) = fs::read_dir(&dir) else { continue; };
        let mut subdirs = Vec::new();
        for ent in rd.flatten() {
            if *budget == 0 { break; }
            *budget -= 1;
            let Ok(ft) = ent.file_type() else { continue; };
            if ft.is_symlink() { continue; }
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().to_string();
            let low = name.to_ascii_lowercase();
            if ft.is_dir() {
                if low == "engine" && (p.join("Binaries").is_dir() || p.join("Content").is_dir()) {
                    *is_unreal = true;
                }
                if depth < max_depth
                    && !low.starts_with('.')
                    && !matches!(
                        low.as_str(),
                        "engine" | "saved" | "cache" | "logs" | "temp" | "redist" | "_commonredist"
                            | "directx" | "krwebviewruntime" | "kr_game_cache" | "launcherdownload"
                            | "launcherdownloadconfig" | "content" | "plugins" | "config"
                            | "locales" | "resources" | "crashsightlog" | "persistentdatapath"
                    )
                {
                    subdirs.push((p, depth + 1));
                }
            } else if ft.is_file() && low.ends_with(".exe") && !is_noise_utility_exe(&name) && crate::services::security::validate_launcher_exe(&p).is_ok() {
                out.push((depth, p));
            }
        }
        for sub in subdirs {
            queue.push_back(sub);
        }
    }
}

/// Universal Game / App Directory Probe:
/// 1) Detects Unity (`*_Data`)
/// 2) Falls back cleanly to Unreal Engine / Steam / Standalone PC games & apps (depth-2 bounded scan)
///    so folders like `Wuthering Waves` auto-detect both game `.exe` and `launcher.exe` as a Launcher Shortcut.
pub fn probe_unity_game_folder(dir: &Path) -> Result<UnityFolderProbe, String> {
    if !dir.is_dir() {
        return Err("Selected path is not a directory".into());
    }
    let mut data_dir_name = None;
    let mut exe_name = None;
    for ent in fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        let p = ent.path();
        let name = ent.file_name().to_string_lossy().to_string();
        if p.is_dir() && name.ends_with("_Data") {
            let stem = name.trim_end_matches("_Data");
            let cand_exe = format!("{stem}.exe");
            data_dir_name = Some(name);
            if dir.join(&cand_exe).is_file() {
                exe_name = Some(cand_exe);
            }
            break;
        }
    }

    if let Some(data_dir_name) = data_dir_name {
        let stem = data_dir_name.trim_end_matches("_Data");
        let executable_name = exe_name.unwrap_or_else(|| format!("{stem}.exe"));
        let game_exe_path = dir.join(&executable_name);

        let mut launcher_exe: Option<PathBuf> = None;
        if let Some(parent) = dir.parent() {
            if let Ok(ents) = fs::read_dir(parent) {
                for ent in ents.flatten() {
                    let p = ent.path();
                    if p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().contains("launcher")) {
                        if let Ok(files) = fs::read_dir(&p) {
                            for f in files.flatten() {
                                let fp = f.path();
                                let fname = f.file_name().to_string_lossy().to_string();
                                if fp.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                                    && !is_noise_utility_exe(&fname)
                                    && crate::services::security::validate_launcher_exe(&fp).is_ok()
                                {
                                    launcher_exe = Some(fp);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        let launcher_exe_name = launcher_exe
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Launcher.exe".into());
        return Ok(UnityFolderProbe {
            id: slugify_probe_id(stem, "custom-unity"),
            display_name: stem.to_string(),
            executable_name,
            data_dir_name,
            launcher_exe_name,
            game_exe: game_exe_path.is_file().then(|| game_exe_path.display().to_string()),
            launcher_exe: launcher_exe.map(|p| p.display().to_string()),
            game_dir: dir.display().to_string(),
            engine: "Unity".into(),
            recommended_driver: "file_override".into(),
        });
    }

    // Universal fallback: Unreal Engine / Steam / Standalone PC game or app folder
    let folder_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Custom App")
        .to_string();
    let folder_norm: String = folder_name.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();

    let mut exes: Vec<(usize, PathBuf)> = Vec::new();
    let mut is_unreal = false;
    let mut budget = 400usize;
    scan_exes_bounded(dir, 1, &mut budget, &mut exes, &mut is_unreal);
    if exes.is_empty() {
        return Err("No launchable .exe found in this folder — pick one in the Executable (.exe) row".into());
    }

    let mut launchers: Vec<(usize, PathBuf)> = Vec::new();
    let mut games: Vec<(usize, PathBuf)> = Vec::new();
    for (d, p) in exes {
        let fname = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if fname.contains("launcher") {
            launchers.push((d, p));
        } else {
            games.push((d, p));
        }
    }

    // Pick best launcher: shallowest depth, preferring exact `launcher.exe`
    launchers.sort_by_key(|(d, p)| {
        let fname = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let exact = if fname == "launcher.exe" { 0u8 } else { 1u8 };
        (*d, exact, fname)
    });
    let best_launcher = launchers.first().map(|(_, p)| p.clone());

    // Pick best game exe: folder-name match first, then shallowest depth, then largest file size
    games.sort_by(|(da, pa), (db, pb)| {
        let score = |d: usize, p: &Path| -> (u8, usize, std::cmp::Reverse<u64>) {
            let stem = p.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let snorm: String = stem.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
            let name_rank = if !folder_norm.is_empty() && snorm == folder_norm {
                0
            } else if !folder_norm.is_empty() && (snorm.contains(&folder_norm) || folder_norm.contains(&snorm)) {
                1
            } else {
                2
            };
            let sz = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            (name_rank, d, std::cmp::Reverse(sz))
        };
        score(*da, pa).cmp(&score(*db, pb))
    });
    let best_game = games.first().map(|(_, p)| p.clone());

    let Some(primary_exe) = best_game.clone().or_else(|| best_launcher.clone()) else {
        return Err("No launchable .exe found in this folder — pick one in the Executable (.exe) row".into());
    };
    let executable_name = primary_exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Game.exe".into());
    let launcher_exe_name = best_launcher
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    Ok(UnityFolderProbe {
        id: slugify_probe_id(&folder_name, "custom-app"),
        display_name: folder_name,
        executable_name,
        data_dir_name: String::new(),
        launcher_exe_name,
        game_exe: best_game.map(|p| p.display().to_string()),
        launcher_exe: best_launcher.map(|p| p.display().to_string()),
        game_dir: dir.display().to_string(),
        engine: if is_unreal { "Unreal Engine".into() } else { "PC Game / App".into() },
        recommended_driver: "launcher_only".into(),
    })
}

pub fn open_folder_in_explorer(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("Directory does not exist: {}", dir.display()));
    }
    Command::new(crate::services::security::windows_exe("explorer.exe"))
        .arg(dir)
        .spawn()
        .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    Ok(())
}

/// Safely opens a validated `https://` URL in the default browser (blocks SSRF, non-HTTPS, and shell metacharacters).
pub fn open_https_url(url: &str) -> Result<(), String> {
    let u = url.trim();
    crate::services::security::validate_https_url(u)?;
    if u.contains(['"', '`', '&', '|', ';', '\r', '\n']) {
        return Err(format!("Blocked unsafe URL: {u}"));
    }
    Command::new(crate::services::security::windows_exe("explorer.exe"))
        .arg(u)
        .spawn()
        .map_err(|e| format!("Failed to open browser: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn settings_roundtrip_atomic_save_and_load() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("azure_imugi_cfg_{ns}"));
        fs::create_dir_all(&dir).unwrap();

        let cfg = LauncherSettings {
            auto_scan_on_start: false,
            close_after_launch: true,
            last_profile_id: Some("unity-yoo-jp".into()),
            log_dir: Some(dir.join("custom_logs").display().to_string()),
            ..LauncherSettings::default()
        };
        save_settings(&dir, &cfg).unwrap();

        let loaded = load_settings(&dir);
        assert!(!loaded.auto_scan_on_start);
        assert!(loaded.close_after_launch);
        assert_eq!(loaded.last_profile_id.as_deref(), Some("unity-yoo-jp"));
        assert_eq!(loaded.effective_log_dir(&dir), dir.join("custom_logs"));
        let reset = reset_to_defaults(&dir).unwrap();
        assert!(reset.auto_scan_on_start && !reset.close_after_launch && reset.ui_locale.is_none());
        let expected_def_cat = official_instances_catalog_url().unwrap_or_else(|| DEFAULT_CATALOG_SOURCE.into());
        assert_eq!(reset.effective_catalog_sources(), vec![expected_def_cat]);
        fs::write(dir.join("app_release.json"), r#"{"tag_name":"v9.9.9","html_url":"https://github.com/imugi/tool/releases/tag/v9.9.9","body":"New release"}"#).unwrap();
        let upd = check_app_update_with_policy(&dir, "app_release.json", None, None).unwrap();
        assert!(upd.update_available && upd.latest_version == "9.9.9");
        // Production check_app_update_with_policy strictly refuses any unpinned feed URL
        assert!(check_app_update_with_policy(&dir, "https://evil.example/latest.json", Some(("NiRUNELEM", OFFICIAL_HUB_REPO)), Some(OFFICIAL_RELEASE_PUBKEY_HEX)).is_err());
        let exported = export_logs_to_path(&loaded.effective_log_dir(&dir).join("test.log"), &["line1".into()]).unwrap();
        assert!(exported.is_file());

        // Storage directory validation & safe AppData <-> Custom migration roundtrip
        assert!(validate_storage_dir(Path::new(r"C:\")).is_err());
        assert!(validate_storage_dir(Path::new(r"C:\Windows\Temp\imugi")).is_err());
        let ptr = dir.join("appdata_default").join("storage.json");
        let def_root = dir.join("appdata_default");
        let custom_root = dir.join("custom_storage");
        fs::create_dir_all(def_root.join("instances/sample")).unwrap();
        fs::write(def_root.join("instances/sample/instance.json"), r#"{"id":"sample"}"#).unwrap();
        fs::write(def_root.join(SETTINGS_FILE), r#"{"max_backup_versions":4}"#).unwrap();
        let (moved, cnt) = switch_storage_dir(&ptr, &def_root, &def_root, &custom_root, true).unwrap();
        assert_eq!(moved, custom_root);
        assert!(cnt >= 2 && custom_root.join("instances/sample/instance.json").is_file());
        assert_eq!(crate::instance::read_custom_storage_dir(&ptr), Some(custom_root.clone()));
        assert!(switch_storage_dir(&ptr, &def_root, &custom_root, &custom_root.join("nested"), true).is_err(), "nested migration must be rejected");
        let (back, _) = switch_storage_dir(&ptr, &def_root, &custom_root, &def_root, false).unwrap();
        assert_eq!(back, def_root);
        assert!(crate::instance::read_custom_storage_dir(&ptr).is_none(), "resetting to AppData must clear storage.json pointer");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn probe_detects_generic_unity_folder() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let gdir = std::env::temp_dir().join(format!("azure_imugi_probe_{ns}"));
        fs::create_dir_all(gdir.join("StarGame_Data")).unwrap();
        fs::write(gdir.join("StarGame.exe"), b"MZ").unwrap();
        let probe = probe_unity_game_folder(&gdir).unwrap();
        assert_eq!(probe.id, "stargame");
        assert_eq!(probe.executable_name, "StarGame.exe");
        assert_eq!(probe.data_dir_name, "StarGame_Data");
        assert_eq!(probe.recommended_driver, "file_override");
        let _ = fs::remove_dir_all(&gdir);
    }

    #[test]
    fn first_boot_seeds_valid_sources_json_and_skips_placeholders() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("imugi_sources_{ns}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(SOURCES_FILE),
            r#"{"registry_urls":["https://raw.githubusercontent.com/<USER>/repo/main/registry.json","https://raw.githubusercontent.com/imugi/packs/main/registry.json","http://insecure.example/reg.json"]}"#,
        ).unwrap();
        let cfg = load_settings(&dir);
        assert_eq!(cfg.registry_urls, vec!["https://raw.githubusercontent.com/imugi/packs/main/registry.json"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_validator_accepts_png_webp_jpg_and_enforces_icon_limits() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("imugi_img_val_{ns}"));
        fs::create_dir_all(&dir).unwrap();
        let make_png = |w: u32, h: u32| {
            let mut b = Vec::from(&b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"[..]);
            b.extend_from_slice(&w.to_be_bytes());
            b.extend_from_slice(&h.to_be_bytes());
            b.extend_from_slice(&[8, 6, 0, 0, 0]);
            b
        };
        let make_webp_vp8x = |w: u32, h: u32| {
            let mut b = vec![0u8; 30];
            b[0..4].copy_from_slice(b"RIFF");
            b[8..12].copy_from_slice(b"WEBP");
            b[12..16].copy_from_slice(b"VP8X");
            let wm = w - 1; let hm = h - 1;
            b[24] = (wm & 0xFF) as u8; b[25] = ((wm >> 8) & 0xFF) as u8; b[26] = ((wm >> 16) & 0xFF) as u8;
            b[27] = (hm & 0xFF) as u8; b[28] = ((hm >> 8) & 0xFF) as u8; b[29] = ((hm >> 16) & 0xFF) as u8;
            b
        };
        let p_ico = dir.join("ok_icon.png"); fs::write(&p_ico, make_png(256, 256)).unwrap();
        let p_big = dir.join("big_6k.webp"); fs::write(&p_big, make_webp_vp8x(6236, 3508)).unwrap();
        let p_bad = dir.join("bad.txt"); fs::write(&p_bad, b"not an image").unwrap();

        let out_dir = dir.join("custom");
        let (saved_ico, iw, ih, iext) = validate_and_import_image(&p_ico, &out_dir, "icon", true).unwrap();
        assert_eq!((iw, ih, iext), (256, 256, "png"));
        assert!(saved_ico.is_file());

        // 6K WebP rejected as Icon (> 2048px), accepted as Background/Cover!
        assert!(validate_and_import_image(&p_big, &out_dir, "icon", true).is_err());
        let (saved_bg, bw, bh, bext) = validate_and_import_image(&p_big, &out_dir, "cover", false).unwrap();
        assert_eq!((bw, bh, bext), (6236, 3508, "webp"));
        assert!(saved_bg.is_file());

        // Corrupt file rejected cleanly
        assert!(validate_and_import_image(&p_bad, &out_dir, "cover", false).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_channel_selection_picks_highest_semver_and_isolates_prereleases() {
        let mixed = br#"[
            {"tag_name":"v0.6.0","draft":false,"prerelease":false,"assets":[]},
            {"tag_name":"v0.6.1-alpha.4","draft":false,"prerelease":true,"assets":[]}
        ]"#;
        assert_eq!(select_best_release_doc(mixed, true).unwrap().tag_name, "v0.6.1-alpha.4");
        assert_eq!(select_best_release_doc(mixed, false).unwrap().tag_name, "v0.6.0");

        let with_final = br#"[
            {"tag_name":"v0.6.1-alpha.4","draft":false,"prerelease":true,"assets":[]},
            {"tag_name":"v0.6.1","draft":false,"prerelease":false,"assets":[]}
        ]"#;
        assert_eq!(select_best_release_doc(with_final, true).unwrap().tag_name, "v0.6.1");
        assert_eq!(select_best_release_doc(with_final, false).unwrap().tag_name, "v0.6.1");

        let stable_only = br#"[
            {"tag_name":"v1.3.0","draft":false,"prerelease":false,"assets":[]},
            {"tag_name":"v1.3.1-alpha.1","draft":true,"prerelease":true,"assets":[]}
        ]"#;
        assert_eq!(select_best_release_doc(stable_only, true).err().as_deref(), Some(NO_ALPHA_RELEASE_ERR));
        assert_eq!(select_best_release_doc(stable_only, false).unwrap().tag_name, "v1.3.0");
    }

    #[test]
    fn wipe_blockers_fail_closed_on_corrupt_instance_and_backup_and_open_url_blocks_ssrf() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_wipe_failclosed_{ns}"));
        let bad_inst = root.join("instances").join("broken-game");
        fs::create_dir_all(bad_inst.join("backup")).unwrap();
        fs::write(bad_inst.join("instance.json"), b"{invalid").unwrap();
        fs::write(bad_inst.join("backup").join(backup_service::MANIFEST_NAME), b"{corrupt").unwrap();
        let blockers = check_wipe_all_data_blockers(&root);
        assert!(blockers.iter().any(|b| b.contains("unreadable instance.json")), "got: {blockers:?}");
        assert!(blockers.iter().any(|b| b.contains("unreadable backup manifest")), "got: {blockers:?}");
        assert!(wipe_all_app_data(&root).is_err());

        // M2: open_https_url must reject SSRF & backslash URLs
        assert!(open_https_url("https://127.0.0.1/admin").is_err());
        assert!(open_https_url(r"https://127.0.0.1\foo").is_err());

        // UTF-8 BOM settings.json must load cleanly instead of resetting to defaults
        let bom_root = root.join("bom_settings");
        fs::create_dir_all(&bom_root).unwrap();
        let mut bom_bytes = vec![0xEF, 0xBB, 0xBF];
        bom_bytes.extend_from_slice(br#"{"max_backup_versions":4,"developer_mode":true}"#);
        fs::write(bom_root.join(SETTINGS_FILE), bom_bytes).unwrap();
        let bom_cfg = load_settings(&bom_root);
        assert_eq!(bom_cfg.max_backup_versions, 4);
        assert!(bom_cfg.developer_mode);

        let _ = fs::remove_dir_all(&root);
    }
}
