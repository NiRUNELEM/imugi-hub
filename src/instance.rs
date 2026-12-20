use crate::services::backup_service;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const DEFAULT_INSTANCES_DIR: &str = "instances";
pub const DEFAULT_ASSETS_DIR: &str = "assets";
pub const INSTANCE_MANIFEST_FILE: &str = "instance.json";
pub const APPDATA_DIR_NAME: &str = "ImugiHub";
pub const STORAGE_POINTER_FILE: &str = "storage.json";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CategoryRule {
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub table_prefixes: Vec<String>,
    #[serde(default)]
    pub table_exact: Vec<String>,
    #[serde(default)]
    pub is_fallback: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FontSlotRule {
    pub slot_name: String,
    pub font_file: String,
    #[serde(default)]
    pub default_asset_paths: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LanguagePack {
    pub code: String,
    pub label: String,
    pub master_path: String,
    #[serde(default)]
    pub use_thai_shaper: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalVersionRule {
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteVersionProbe {
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_ttl_secs: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GameInstance {
    pub id: String,
    #[serde(default)] pub game_key: String,
    #[serde(default)] pub server: String,
    #[serde(default)] pub dependencies: Vec<String>,
    #[serde(default)] pub package_sources: Vec<String>,
    #[serde(default)] pub source_repo: String,
    pub display_name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub official: bool,
    #[serde(default, alias = "profile_version")]
    pub pack_version: String,
    #[serde(default, alias = "profile_sync_url")]
    pub channel_url: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default = "default_pkg_driver")]
    pub package_driver: String,
    #[serde(default = "default_tbl_driver")]
    pub table_driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patcher_addon: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub driver_config: serde_json::Value,
    #[serde(default, skip_serializing)]
    pub mmap_keys_file: Option<String>,
    #[serde(default, skip_serializing)]
    pub mmap_header_sha256: Option<String>,
    #[serde(default = "default_src_lang")]
    pub source_lang: String,
    #[serde(default = "default_tgt_lang")]
    pub target_lang: String,
    #[serde(default)]
    pub active_lang: Option<String>,
    #[serde(default)]
    pub active_pack_id: Option<String>,
    #[serde(default)]
    pub languages: Vec<LanguagePack>,
    pub executable_name: String,
    pub data_dir_name: String,
    #[serde(default)]
    pub game_dir: Option<String>,
    #[serde(default)]
    pub game_exe: Option<String>,
    #[serde(default)]
    pub game_dir_candidates: Vec<String>,
    #[serde(default)]
    pub launcher_exe_name: String,
    #[serde(default)]
    pub launcher_exe: Option<String>,
    #[serde(default = "default_launch_mode")]
    pub launch_mode: String,
    #[serde(default)]
    pub launcher_dir_candidates: Vec<String>,
    #[serde(default)]
    pub launcher_config_file: Option<String>,
    #[serde(default)]
    pub remote_version_url: Option<String>,
    #[serde(default)]
    pub remote_version_json_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_version_probe: Option<LocalVersionRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_version_probe: Option<RemoteVersionProbe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_game_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_stream_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_client_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_game_build_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_local_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_build_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_checked_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_last_modified: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_backoff_until: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_remote_status: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub custom_version_probe: bool,
    #[serde(default, skip_serializing)]
    pub vstring_package: String,
    #[serde(default = "default_one", skip_serializing)]
    pub vstring_path_key: i32,
    #[serde(default, skip_serializing)]
    pub table_package: String,
    #[serde(default, skip_serializing)]
    pub table_asset_path: String,
    #[serde(default, skip_serializing)]
    pub default_package: String,
    #[serde(default, skip_serializing)]
    pub static_package: String,
    #[serde(default, skip_serializing)]
    pub static_text_path: String,
    #[serde(default, skip_serializing)]
    pub sdf_asset_paths: Vec<String>,
    #[serde(default, skip_serializing)]
    pub startup_resources_asset: String,
    #[serde(default, skip_serializing)]
    pub startup_static_asset: String,
    #[serde(default)]
    pub font_slots: Vec<FontSlotRule>,
    #[serde(default = "default_master")]
    pub master_path: String,
    #[serde(default)]
    pub origin_path: Option<String>,
    #[serde(default)]
    pub glossary_path: Option<String>,
    #[serde(default)]
    pub remote_catalog_url: Option<String>,
    #[serde(default = "default_backup")]
    pub backup_dir: String,
    #[serde(default)]
    pub max_backup_versions: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_version: Option<String>,
    #[serde(default)]
    pub category_rules: Vec<CategoryRule>,
}

fn default_engine() -> String { "Unity".into() }
fn default_pkg_driver() -> String { "generic_unity".into() }
fn default_tbl_driver() -> String { "none".into() }
fn default_src_lang() -> String { "jp".into() }
fn default_tgt_lang() -> String { "th".into() }
fn default_one() -> i32 { 1 }
fn default_launch_mode() -> String { "launcher".into() }
fn default_master() -> String { "pack/translation_master.json".into() }
fn default_backup() -> String { "backup".into() }
fn is_false(v: &bool) -> bool { !*v }

#[derive(Serialize, Deserialize, Default)]
struct StoragePointerDoc {
    #[serde(default)]
    storage_dir: String,
}

/// Default Windows Roaming AppData directory (`%APPDATA%\ImugiHub`).
pub fn default_appdata_root() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        let t = appdata.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join(APPDATA_DIR_NAME);
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let t = profile.trim();
        if !t.is_empty() {
            return PathBuf::from(t).join("AppData").join("Roaming").join(APPDATA_DIR_NAME);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Bootstrap pointer file kept in `%APPDATA%\ImugiHub\storage.json` so custom storage folders persist across launches.
pub fn storage_pointer_path() -> PathBuf {
    default_appdata_root().join(STORAGE_POINTER_FILE)
}

fn is_blocked_storage_path(p: &Path) -> bool {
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
    const FORBIDDEN: &[&str] = &[
        "\\windows",
        "\\system32",
        "\\syswow64",
        "\\program files",
        "\\program files (x86)",
        "\\programdata",
    ];
    FORBIDDEN.iter().any(|f| norm.ends_with(f) || norm.contains(&format!("{f}\\")))
}

pub fn read_custom_storage_dir(pointer_path: &Path) -> Option<PathBuf> {
    let raw = fs::read_to_string(pointer_path).ok()?;
    let doc: StoragePointerDoc = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let trimmed = doc.storage_dir.trim();
    if trimmed.is_empty() || trimmed.contains('\0') || crate::services::security::is_unc_or_device_path(trimmed) {
        return None;
    }
    let p = PathBuf::from(trimmed);
    if is_blocked_storage_path(&p) {
        return None;
    }
    if let Ok(canon) = fs::canonicalize(&p) {
        if is_blocked_storage_path(&canon) {
            return None;
        }
    }
    Some(p)
}

pub fn write_storage_pointer(pointer_path: &Path, custom_dir: Option<&Path>) -> Result<(), String> {
    match custom_dir {
        Some(dir) => {
            if let Some(parent) = pointer_path.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("Failed to create AppData directory: {e}"))?;
            }
            let doc = StoragePointerDoc { storage_dir: dir.display().to_string() };
            let json = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
            backup_service::atomic_write_bytes(pointer_path, json.as_bytes())
        }
        None => {
            if pointer_path.is_file() {
                fs::remove_file(pointer_path).map_err(|e| format!("Failed to clear storage pointer: {e}"))?;
            }
            Ok(())
        }
    }
}

pub fn is_same_dir_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| -> String {
        fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .trim_start_matches(r"\\?\")
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    norm(a) == norm(b)
}

pub fn is_default_storage_root(root: &Path) -> bool {
    is_same_dir_path(root, &default_appdata_root())
}

fn resolve_storage_root_from(pointer_path: &Path, fallback_root: &Path) -> PathBuf {
    if let Some(custom) = read_custom_storage_dir(pointer_path) {
        if fs::create_dir_all(&custom).is_ok() {
            return custom;
        }
    }
    let _ = fs::create_dir_all(fallback_root);
    fallback_root.to_path_buf()
}

/// Resolves the persistent data storage root:
/// 1) `IMUGI_DATA_DIR` env override (for CLI automation / isolated tests)
/// 2) Custom folder configured in `%APPDATA%\ImugiHub\storage.json`
/// 3) Default `%APPDATA%\ImugiHub` (auto-created on first run)
pub fn resolve_app_root() -> PathBuf {
    if let Ok(env_dir) = std::env::var("IMUGI_DATA_DIR") {
        let t = env_dir.trim();
        if !t.is_empty() {
            let p = PathBuf::from(t);
            let _ = fs::create_dir_all(&p);
            return p;
        }
    }
    #[cfg(test)]
    {
        // Unit tests stay isolated from real user %APPDATA%\ImugiHub unless explicitly testing AppData.
        let p = std::env::temp_dir().join("imugi_hub_unit_test_default");
        let _ = fs::create_dir_all(&p);
        p
    }
    #[cfg(not(test))]
    {
        resolve_storage_root_from(&storage_pointer_path(), &default_appdata_root())
    }
}

pub fn resolve_app_path(base_root: &Path, rel_or_abs: &str) -> PathBuf {
    let p = Path::new(rel_or_abs);
    if p.is_absolute() { p.to_path_buf() } else { base_root.join(p) }
}

pub fn instance_dir(app_root: &Path, id: &str) -> PathBuf {
    app_root.join(DEFAULT_INSTANCES_DIR).join(id.trim())
}

pub fn resolve_instance_root(app_root: &Path, inst: &GameInstance) -> PathBuf {
    let dir = instance_dir(app_root, &inst.id);
    if dir.join(INSTANCE_MANIFEST_FILE).is_file() { dir } else { app_root.to_path_buf() }
}

const IMAGE_EXTS: &[&str] = &["png", "webp", "jpg", "jpeg", "bmp"];

/// Steam-style artwork layering: `custom/` overrides `pack/` and survives updates; Reset Custom restores defaults.
pub fn resolve_cover_path(inst_root: &Path) -> Option<PathBuf> {
    for dir in ["custom", "pack", ""] {
        for ext in IMAGE_EXTS {
            let p = if dir.is_empty() { inst_root.join(format!("cover.{ext}")) } else { inst_root.join(dir).join(format!("cover.{ext}")) };
            if p.is_file() { return Some(p); }
        }
    }
    None
}
pub fn resolve_icon_path(inst_root: &Path) -> Option<PathBuf> {
    for dir in ["custom", "pack", ""] {
        for ext in IMAGE_EXTS {
            let p = if dir.is_empty() { inst_root.join(format!("icon.{ext}")) } else { inst_root.join(dir).join(format!("icon.{ext}")) };
            if p.is_file() { return Some(p); }
        }
    }
    None
}

/// Resolves user-customized artwork strictly under `instances/<id>/custom/` (never overwritten by updates).
pub fn resolve_custom_asset_path(inst_root: &Path, role: &str) -> Option<PathBuf> {
    for ext in IMAGE_EXTS {
        let p = inst_root.join("custom").join(format!("{role}.{ext}"));
        if p.is_file() { return Some(p); }
    }
    None
}

/// Removes legacy bundled `instances/<id>/pack/{cover,icon}.*` and root-level `{cover,icon}.*`
/// so versioned catalog artwork takes effect without ever touching user `custom/` artwork.
pub fn purge_legacy_pack_artwork(inst_root: &Path, role: &str) {
    for ext in IMAGE_EXTS {
        let _ = fs::remove_file(inst_root.join("pack").join(format!("{role}.{ext}")));
        let _ = fs::remove_file(inst_root.join(format!("{role}.{ext}")));
    }
}

/// Shared asset cache root (`<app_root>/assets/shared/`) storing per-instance versioned artwork.
pub fn shared_assets_dir(app_root: &Path) -> PathBuf {
    app_root.join(DEFAULT_ASSETS_DIR).join("shared")
}

/// Deterministic per-instance versioned asset stem (`<instance_id>-<role>-<12hex>`).
/// Including `asset_ver` guarantees unchanged artwork is never re-downloaded while version bumps refresh cleanly.
pub fn shared_asset_stem(game_key: &str, instance_id: &str, role: &str, raw_ref: &str, asset_ver: Option<&str>) -> String {
    let grp_raw = if !instance_id.trim().is_empty() { instance_id.trim() } else { game_key.trim() };
    let slug: String = grp_raw.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let slug = if slug.is_empty() { "instance".into() } else { slug };
    let ver = asset_ver.map(str::trim).unwrap_or("");
    let key_in = if ver.is_empty() {
        format!("{}|{}|{}", slug, role, raw_ref.trim().replace('\\', "/").to_ascii_lowercase())
    } else {
        format!("{}|{}|{}|{}", slug, role, raw_ref.trim().replace('\\', "/").to_ascii_lowercase(), ver)
    };
    let hash = backup_service::sha256_hex(key_in.as_bytes());
    format!("{slug}-{role}-{}", &hash[..12])
}

/// Removes older cached versions of `<slug>-<role>-*` (except `keep_stem`) to keep `assets/shared/` clean.
pub fn prune_old_shared_asset_versions(app_root: &Path, game_key: &str, instance_id: &str, role: &str, keep_stem: &str) {
    let grp_raw = if !instance_id.trim().is_empty() { instance_id.trim() } else { game_key.trim() };
    let slug: String = grp_raw.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let slug = if slug.is_empty() { "instance".into() } else { slug };
    let prefix = format!("{slug}-{role}-");
    if let Ok(rd) = fs::read_dir(shared_assets_dir(app_root)) {
        for ent in rd.flatten() {
            let p = ent.path();
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                if stem.starts_with(&prefix) && !stem.eq_ignore_ascii_case(keep_stem) {
                    let _ = fs::remove_file(&p);
                }
            }
        }
    }
}

pub fn resolve_shared_asset_path(
    app_root: &Path,
    game_key: &str,
    fallback_id: &str,
    role: &str,
    raw_ref: Option<&str>,
    asset_ver: Option<&str>,
) -> Option<PathBuf> {
    let raw = raw_ref.map(str::trim).filter(|s| !s.is_empty())?;
    let dir = shared_assets_dir(app_root);
    let stem = shared_asset_stem(game_key, fallback_id, role, raw, asset_ver);
    for ext in IMAGE_EXTS {
        let p = dir.join(format!("{stem}.{ext}"));
        if p.is_file() { return Some(p); }
    }
    None
}

/// Resolves Instance cover with strict precedence:
/// 1) `instances/<id>/custom/cover.*` (user custom, never overwritten)
/// 2) `assets/shared/<id>-cover-<ver_hash>.*` (versioned catalog cover)
/// 3) legacy `instances/<id>/{pack,root}/cover.*`
pub fn resolve_cover_path_for(app_root: &Path, inst: &GameInstance) -> Option<PathBuf> {
    let root = resolve_instance_root(app_root, inst);
    resolve_custom_asset_path(&root, "cover")
        .or_else(|| resolve_shared_asset_path(app_root, &inst.game_key, &inst.id, "cover", inst.cover_file.as_deref(), inst.cover_version.as_deref()))
        .or_else(|| resolve_cover_path(&root))
}

/// Resolves Instance icon with strict precedence:
/// 1) `instances/<id>/custom/icon.*` (user custom, never overwritten)
/// 2) `assets/shared/<id>-icon-<ver_hash>.*` (versioned catalog icon)
/// 3) legacy `instances/<id>/{pack,root}/icon.*`
pub fn resolve_icon_path_for(app_root: &Path, inst: &GameInstance) -> Option<PathBuf> {
    let root = resolve_instance_root(app_root, inst);
    resolve_custom_asset_path(&root, "icon")
        .or_else(|| resolve_shared_asset_path(app_root, &inst.game_key, &inst.id, "icon", inst.icon_file.as_deref(), inst.icon_version.as_deref()))
        .or_else(|| resolve_icon_path(&root))
}

impl GameInstance {
    pub fn new_generic_template() -> Self {
        Self {
            id: "custom-unity-game".into(), game_key: String::new(), server: "GLOBAL".into(), dependencies: Vec::new(), package_sources: Vec::new(), source_repo: String::new(),
            display_name: "Custom Unity Game".into(), author: String::new(),
            official: false, pack_version: "1.0.0".into(), channel_url: None, description: String::new(),
            engine: "Unity".into(), package_driver: "generic_unity".into(), table_driver: "none".into(),
            patcher_addon: None, driver_config: serde_json::Value::Null,
            mmap_keys_file: None, mmap_header_sha256: None,
            source_lang: "jp".into(), target_lang: "th".into(), active_lang: None, active_pack_id: None, languages: Vec::new(),
            executable_name: "Game.exe".into(), data_dir_name: "Game_Data".into(),
            game_dir: None, game_exe: None, game_dir_candidates: Vec::new(),
            launcher_exe_name: "Launcher.exe".into(), launcher_exe: None, launch_mode: default_launch_mode(), launcher_dir_candidates: Vec::new(),
            launcher_config_file: None, remote_version_url: None, remote_version_json_path: None,
            local_version_probe: None, remote_version_probe: None,
            detected_game_version: None, detected_stream_version: None, detected_client_version: None, detected_game_build_time: None,
            detected_local_source: None,
            detected_remote_version: None, detected_remote_build_time: None,
            detected_remote_checked_at: None, detected_remote_etag: None, detected_remote_last_modified: None,
            detected_remote_backoff_until: None, detected_remote_status: None,
            custom_version_probe: false,
            vstring_package: String::new(), vstring_path_key: 1, table_package: String::new(), table_asset_path: String::new(),
            default_package: String::new(), static_package: String::new(), static_text_path: String::new(),
            sdf_asset_paths: Vec::new(), startup_resources_asset: String::new(), startup_static_asset: String::new(),
            font_slots: vec![FontSlotRule { slot_name: "primary".into(), font_file: "pack/fonts/a00.ttf".into(), default_asset_paths: Vec::new() }],
            master_path: "pack/translation_master.json".into(), origin_path: Some("origin/origin.json".into()),
            glossary_path: Some("pack/glossary.json".into()), remote_catalog_url: None, backup_dir: "backup".into(), max_backup_versions: None,
            cover_file: None, icon_file: None, cover_version: None, icon_version: None,
            category_rules: vec![
                CategoryRule { id: "01_ui".into(), description: "UI & System".into(), kinds: vec!["static_ui".into(), "startup".into()], table_prefixes: vec!["ui_".into(), "menu".into()], table_exact: Vec::new(), is_fallback: false },
                CategoryRule { id: "02_general".into(), description: "General Text".into(), kinds: Vec::new(), table_prefixes: Vec::new(), table_exact: Vec::new(), is_fallback: true },
            ],
        }
    }

    pub fn resolve_language(&self, code: Option<&str>) -> Option<&LanguagePack> {
        let want = code.or(self.active_lang.as_deref()).unwrap_or(&self.target_lang);
        self.languages.iter().find(|l| l.code.eq_ignore_ascii_case(want)).or_else(|| self.languages.first())
    }

    /// Returns `(lang_code, master_path, use_thai_shaper)` for a requested or active language.
    pub fn effective_language_spec(&self, code: Option<&str>) -> (String, String, bool) {
        if let Some(lp) = self.resolve_language(code) {
            (lp.code.clone(), lp.master_path.clone(), lp.use_thai_shaper)
        } else {
            let c = code.unwrap_or(&self.target_lang).to_string();
            let thai = c.eq_ignore_ascii_case("th");
            (c, self.master_path.clone(), thai)
        }
    }

    /// Seamlessly migrates legacy pre-v1.0.0 `yooasset_v231` profiles in memory to the
    /// external `addon` driver (`imugi-toolkit`) with all legacy fields packed into `driver_config`.
    pub fn migrate_legacy_driver(&mut self) {
        if self.package_driver == "yooasset_v231" {
            self.package_driver = "addon".into();
            self.table_driver = "none".into();
            if self.patcher_addon.as_deref().map(str::trim).unwrap_or("").is_empty() {
                self.patcher_addon = Some("imugi-toolkit".into());
            }
            if self.driver_config.is_null() {
                let mut cfg = serde_json::Map::new();
                cfg.insert("engine".into(), serde_json::json!("yooasset_v231"));
                if !self.vstring_package.is_empty() {
                    cfg.insert("vstring_package".into(), serde_json::json!(self.vstring_package));
                }
                cfg.insert("vstring_path_key".into(), serde_json::json!(self.vstring_path_key));
                if !self.table_package.is_empty() {
                    cfg.insert("table_package".into(), serde_json::json!(self.table_package));
                }
                if !self.table_asset_path.is_empty() {
                    cfg.insert("table_asset_path".into(), serde_json::json!(self.table_asset_path));
                }
                if !self.default_package.is_empty() {
                    cfg.insert("default_package".into(), serde_json::json!(self.default_package));
                }
                if !self.static_package.is_empty() {
                    cfg.insert("static_package".into(), serde_json::json!(self.static_package));
                }
                if !self.static_text_path.is_empty() {
                    cfg.insert("static_text_path".into(), serde_json::json!(self.static_text_path));
                }
                if !self.sdf_asset_paths.is_empty() {
                    cfg.insert("sdf_asset_paths".into(), serde_json::json!(self.sdf_asset_paths));
                }
                if !self.startup_resources_asset.is_empty() {
                    cfg.insert("startup_resources_asset".into(), serde_json::json!(self.startup_resources_asset));
                }
                if !self.startup_static_asset.is_empty() {
                    cfg.insert("startup_static_asset".into(), serde_json::json!(self.startup_static_asset));
                }
                if !self.font_slots.is_empty() {
                    cfg.insert("font_slots".into(), serde_json::json!(self.font_slots));
                }
                if let Some(ref mk) = self.mmap_keys_file {
                    if !mk.trim().is_empty() {
                        cfg.insert("mmap_keys_file".into(), serde_json::json!(mk));
                    }
                }
                if let Some(ref mh) = self.mmap_header_sha256 {
                    if !mh.trim().is_empty() {
                        cfg.insert("mmap_header_sha256".into(), serde_json::json!(mh));
                    }
                }
                self.driver_config = serde_json::Value::Object(cfg);
            }
            self.vstring_package.clear();
            self.table_package.clear();
            self.table_asset_path.clear();
            self.default_package.clear();
            self.static_package.clear();
            self.static_text_path.clear();
            self.sdf_asset_paths.clear();
            self.startup_resources_asset.clear();
            self.startup_static_asset.clear();
            self.mmap_keys_file = None;
            self.mmap_header_sha256 = None;
        }
    }

    pub fn is_file_override(&self) -> bool { self.package_driver == "file_override" }
    pub fn is_addon_driver(&self) -> bool { self.package_driver == "addon" }
    pub fn is_launcher_only(&self) -> bool { self.package_driver == "launcher_only" }
    pub fn uses_root_override_backup(&self) -> bool { self.is_file_override() || self.is_addon_driver() }
    pub fn supports_patching(&self) -> bool { self.uses_root_override_backup() }
    pub fn has_remote_version_check(&self) -> bool {
        if let Some(ref rp) = self.remote_version_probe {
            let k = rp.kind.trim().to_ascii_lowercase();
            if k.is_empty() || matches!(k.as_str(), "none" | "offline") {
                return false;
            }
            if k == "client_log" {
                return rp.path.as_deref().map(str::trim).is_some_and(|p| !p.is_empty());
            }
            return rp.url.as_deref().map(str::trim).is_some_and(|u| !u.is_empty());
        }
        self.remote_version_url.as_deref().map(str::trim).is_some_and(|u| !u.is_empty())
    }

    pub fn clear_remote_probe_cache(&mut self) {
        self.detected_remote_version = None;
        self.detected_remote_build_time = None;
        self.detected_remote_checked_at = None;
        self.detected_remote_etag = None;
        self.detected_remote_last_modified = None;
        self.detected_remote_backoff_until = None;
        self.detected_remote_status = None;
    }

    pub fn copy_remote_probe_cache_from(&mut self, src: &GameInstance) {
        self.detected_remote_version = src.detected_remote_version.clone();
        self.detected_remote_build_time = src.detected_remote_build_time.clone();
        self.detected_remote_checked_at = src.detected_remote_checked_at;
        self.detected_remote_etag = src.detected_remote_etag.clone();
        self.detected_remote_last_modified = src.detected_remote_last_modified.clone();
        self.detected_remote_backoff_until = src.detected_remote_backoff_until;
        self.detected_remote_status = src.detected_remote_status.clone();
    }

    pub fn remote_probe_config_eq(&self, other: &GameInstance) -> bool {
        self.remote_version_probe == other.remote_version_probe
            && self.remote_version_url == other.remote_version_url
            && self.remote_version_json_path == other.remote_version_json_path
    }
    pub fn effective_max_backup_versions(&self, global_cap: usize) -> usize { self.max_backup_versions.unwrap_or(global_cap).clamp(1, 5) }
    pub fn effective_server(&self) -> String {
        if !self.server.trim().is_empty() { return self.server.trim().to_ascii_uppercase(); }
        let hint = format!("{} {} {}", self.executable_name, self.id, self.source_lang).to_ascii_lowercase();
        for (needle, tag) in [("jp", "JP"), ("tw", "TW"), ("kr", "KR"), ("cn", "CN")] {
            if hint.contains(needle) { return tag.into(); }
        }
        "GLOBAL".into()
    }

    pub fn validate(&self) -> Result<(), String> {
        let clean_id: String = self.id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        if clean_id.is_empty() || clean_id != self.id.trim() {
            return Err("Profile id must use only letters, digits, '-' or '_'".into());
        }
        if !matches!(self.package_driver.as_str(), "file_override" | "addon" | "generic_unity" | "launcher_only") {
            return Err(format!("Unsupported package_driver '{}'", self.package_driver));
        }
        if let Some(raw_aid) = self.patcher_addon.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let clean_aid: String = raw_aid.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
            if clean_aid != raw_aid {
                return Err(format!("Profile '{}' has invalid patcher_addon id '{}' (only letters, digits, '-' or '_')", self.id, raw_aid));
            }
        }
        if self.is_addon_driver() && self.patcher_addon.as_deref().map(str::trim).unwrap_or("").is_empty() {
            return Err(format!("Addon driver profile '{}' requires a valid patcher_addon id (letters, digits, '-' or '_')", self.id));
        }
        crate::services::security::validate_recipe_exe_names(&self.executable_name, &self.launcher_exe_name)?;
        if let Some(ref ge) = self.game_exe {
            crate::services::security::validate_exe_path_string(ge)?;
        }
        if let Some(ref le) = self.launcher_exe {
            crate::services::security::validate_exe_path_string(le)?;
        }
        let has_any_exe = !self.executable_name.trim().is_empty()
            || !self.launcher_exe_name.trim().is_empty()
            || self.saved_game_exe().is_some()
            || self.saved_launcher_exe().is_some();
        if !has_any_exe {
            return Err(format!("Profile '{}' must define an executable or launcher .exe", self.id));
        }
        let dd = self.data_dir_name.trim();
        if !dd.is_empty() && (dd.contains('/') || dd.contains('\\') || dd.contains("..") || dd.contains(':') || dd.contains('\0')) {
            return Err(format!("Invalid data_dir_name '{}' in profile '{}'", self.data_dir_name, self.id));
        }
        if self.package_driver == "generic_unity" && dd.is_empty() {
            return Err(format!("Unity profile '{}' must define data_dir_name", self.id));
        }
        backup_service::safe_child_path(Path::new("."), &self.backup_dir)
            .map_err(|e| format!("Invalid backup_dir in profile '{}': {e}", self.id))?;
        if let Some(ref cfg) = self.launcher_config_file {
            let t = cfg.trim();
            if !t.is_empty() {
                backup_service::safe_child_path(Path::new("."), t)
                    .map_err(|e| format!("Invalid launcher_config_file in profile '{}': {e}", self.id))?;
            }
        }
        if !self.master_path.trim().is_empty() {
            backup_service::safe_child_path(Path::new("."), self.master_path.trim())
                .map_err(|e| format!("Invalid master_path in profile '{}': {e}", self.id))?;
        }
        for lp in &self.languages {
            backup_service::safe_child_path(Path::new("."), lp.master_path.trim())
                .map_err(|e| format!("Invalid language '{}' master_path in profile '{}': {e}", lp.code, self.id))?;
        }
        for cand in self.game_dir_candidates.iter().chain(self.launcher_dir_candidates.iter()) {
            if crate::services::security::is_unc_or_device_path(cand) {
                return Err(format!("Blocked UNC/device path in directory candidates for profile '{}': {cand}", self.id));
            }
        }
        for src in &self.package_sources {
            let t = src.trim();
            if !t.is_empty() {
                crate::services::security::validate_catalog_source_url(t)
                    .map_err(|e| format!("Invalid package_sources URL in profile '{}': {e}", self.id))?;
            }
        }
        for (lbl, opt) in [("channel_url", self.channel_url.as_deref()), ("remote_catalog_url", self.remote_catalog_url.as_deref())] {
            if let Some(u) = opt.map(str::trim).filter(|s| !s.is_empty()) {
                crate::services::security::validate_catalog_source_url(u)
                    .map_err(|e| format!("Invalid {lbl} in profile '{}': {e}", self.id))?;
            }
        }
        if let Some(u) = self.remote_version_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            crate::services::security::validate_https_url(u)
                .map_err(|e| format!("Invalid remote_version_url in profile '{}': {e}", self.id))?;
        }
        if let Some(ref lp) = self.local_version_probe {
            let k = lp.kind.trim().to_ascii_lowercase();
            if !k.is_empty()
                && !matches!(
                    k.as_str(),
                    "auto"
                        | "addon"
                        | "yooasset_manifest"
                        | "unity_ggm"
                        | "steam_acf"
                        | "json_file"
                        | "regex_file"
                        | "pe_version"
                        | "file_sha256"
                        | "static"
                )
            {
                return Err(format!("Unsupported local_version_probe.kind '{}' in profile '{}'", lp.kind, self.id));
            }
            if let Some(rel) = lp.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let res = if matches!(k.as_str(), "json_file" | "regex_file") {
                    backup_service::validate_safe_probe_path(rel, false).map(|_| ())
                } else {
                    backup_service::safe_child_path(Path::new("."), rel).map(|_| ())
                };
                res.map_err(|e| format!("Invalid local_version_probe.path in profile '{}': {e}", self.id))?;
            }
        }
        if let Some(ref rp) = self.remote_version_probe {
            let k = rp.kind.trim().to_ascii_lowercase();
            if !k.is_empty()
                && !matches!(k.as_str(), "none" | "offline" | "client_log" | "http_json" | "http_regex" | "http_header")
            {
                return Err(format!("Unsupported remote_version_probe.kind '{}' in profile '{}'", rp.kind, self.id));
            }
            if let Some(m) = rp.method.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let mu = m.to_ascii_uppercase();
                if !matches!(mu.as_str(), "GET" | "POST" | "HEAD") {
                    return Err(format!("Unsupported remote_version_probe.method '{}' in profile '{}'", m, self.id));
                }
            }
            if k == "client_log" {
                let raw_path = rp.path.as_deref().map(str::trim).unwrap_or("");
                if raw_path.is_empty() {
                    return Err(format!("remote_version_probe kind 'client_log' requires a log path in profile '{}'", self.id));
                }
                backup_service::validate_safe_probe_path(raw_path, true)
                    .map_err(|e| format!("Invalid remote_version_probe.path in profile '{}': {e}", self.id))?;
            } else if let Some(raw_path) = rp.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                backup_service::validate_safe_probe_path(raw_path, true)
                    .map_err(|e| format!("Invalid remote_version_probe.path in profile '{}': {e}", self.id))?;
            }
            if let Some(u) = rp.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                crate::services::security::validate_https_url(u)
                    .map_err(|e| format!("Invalid remote_version_probe.url in profile '{}': {e}", self.id))?;
            }
            crate::services::security::validate_http_probe_params(&rp.headers, rp.body.as_deref())
                .map_err(|e| format!("Invalid remote_version_probe params in profile '{}': {e}", self.id))?;
            if let Some(ttl) = rp.cache_ttl_secs {
                if !(300..=86400).contains(&ttl) {
                    return Err(format!("remote_version_probe.cache_ttl_secs must be 300..=86400 in profile '{}'", self.id));
                }
            }
        }
        fn check_driver_cfg(val: &serde_json::Value, profile_id: &str) -> Result<(), String> {
            match val {
                serde_json::Value::String(s) => {
                    if s.contains('\0')
                        || crate::services::security::is_unc_or_device_path(s)
                        || s.replace('\\', "/").split('/').any(|seg| seg == "..")
                    {
                        return Err(format!("Blocked unsafe path in driver_config for profile '{profile_id}': {s}"));
                    }
                }
                serde_json::Value::Array(arr) => {
                    for item in arr { check_driver_cfg(item, profile_id)?; }
                }
                serde_json::Value::Object(map) => {
                    for v in map.values() { check_driver_cfg(v, profile_id)?; }
                }
                _ => {}
            }
            Ok(())
        }
        check_driver_cfg(&self.driver_config, &self.id)?;
        Ok(())
    }

    /// Returns a clean, shareable copy with all machine-local paths and non-HTTPS sources stripped.
    pub fn sanitized_for_export(&self) -> GameInstance {
        let mut clean = self.clone();
        clean.game_dir = None;
        clean.game_exe = None;
        clean.launcher_exe = None;
        clean.active_lang = None;
        clean.active_pack_id = None;
        clean.detected_game_version = None;
        clean.detected_stream_version = None;
        clean.detected_client_version = None;
        clean.detected_game_build_time = None;
        clean.detected_local_source = None;
        clean.clear_remote_probe_cache();
        clean.custom_version_probe = false;
        clean.languages.clear();
        if let Some(ref mut rp) = clean.remote_version_probe {
            if rp.url.as_deref().is_some_and(|u| !u.trim().is_empty() && !u.trim().starts_with("https://")) {
                rp.url = None;
            }
        }
        clean.package_sources.retain(|s| s.trim().starts_with("https://"));
        if clean.channel_url.as_deref().is_some_and(|u| !u.trim().starts_with("https://")) {
            clean.channel_url = None;
        }
        if clean.remote_catalog_url.as_deref().is_some_and(|u| !u.trim().starts_with("https://")) {
            clean.remote_catalog_url = None;
        }
        if let Some(ref mk) = clean.mmap_keys_file {
            if backup_service::safe_child_path(Path::new("."), mk).is_err() {
                clean.mmap_keys_file = None;
            }
        }
        if let Some(obj) = clean.driver_config.as_object_mut() {
            if let Some(mk) = obj.get("mmap_keys_file").and_then(|v| v.as_str()) {
                if backup_service::safe_child_path(Path::new("."), mk).is_err() {
                    obj.remove("mmap_keys_file");
                }
            }
        }
        if clean.backup_dir != "backup" || backup_service::safe_child_path(Path::new("."), &clean.backup_dir).is_err() {
            clean.backup_dir = default_backup();
        }
        clean
    }

    pub fn saved_game_dir(&self) -> Option<PathBuf> { self.game_dir.as_deref().filter(|s| !s.trim().is_empty()).map(PathBuf::from) }
    pub fn saved_game_exe(&self) -> Option<PathBuf> { self.game_exe.as_deref().filter(|s| !s.trim().is_empty()).map(PathBuf::from) }
    pub fn saved_launcher_exe(&self) -> Option<PathBuf> { self.launcher_exe.as_deref().filter(|s| !s.trim().is_empty()).map(PathBuf::from) }
    pub fn effective_launch_mode(&self) -> &str { if self.launch_mode.eq_ignore_ascii_case("game") { "game" } else { "launcher" } }
    pub fn resolve_game_exe(&self, game_dir: Option<&Path>) -> Option<PathBuf> {
        if let Some(raw) = self.game_exe.as_deref() {
            let trimmed = raw.trim();
            if trimmed.is_empty() { return None; } // Explicitly cleared by user
            let p = PathBuf::from(trimmed);
            if p.is_file() { return Some(p); }
        }
        let gdir = game_dir?;
        if self.executable_name.trim().is_empty() { return None; }
        let cand = gdir.join(&self.executable_name);
        cand.is_file().then_some(cand)
    }
    pub fn tracked_game_exe_name(&self) -> String {
        self.saved_game_exe().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|s| !s.trim().is_empty()).unwrap_or_else(|| self.executable_name.clone())
    }
    pub fn tracked_launcher_exe_name(&self) -> String {
        self.saved_launcher_exe().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|s| !s.trim().is_empty()).unwrap_or_else(|| self.launcher_exe_name.clone())
    }
    pub fn is_valid_data_dir(&self, dir: &Path) -> bool {
        if self.uses_root_override_backup() || self.is_launcher_only() { dir.is_dir() }
        else { dir.is_dir() && (dir.join("resources.assets").is_file() || dir.join("globalgamemanagers").is_file() || dir.join("data.unity3d").is_file()) }
    }
    pub fn is_valid_game_dir(&self, dir: &Path) -> bool {
        if self.is_launcher_only() {
            return dir.is_dir();
        }
        if self.uses_root_override_backup() {
            return dir.is_dir()
                && (self.resolve_game_exe(Some(dir)).is_some()
                    || (!self.executable_name.trim().is_empty() && dir.join(&self.executable_name).is_file())
                    || (!self.data_dir_name.trim().is_empty() && dir.join(&self.data_dir_name).is_dir()));
        }
        dir.join(&self.executable_name).is_file() && self.is_valid_data_dir(&dir.join(&self.data_dir_name))
    }

    pub fn auto_detect_game_dir(&self) -> Option<PathBuf> {
        if let Some(saved) = self.saved_game_dir() { if self.resolve_data_dir(&saved).is_ok() { return Some(saved); } }
        let extra_roots = ["Program Files", "Program Files (x86)", "Games", "Game"];
        for letter in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if !root.exists() { continue; }
            for rel in &self.game_dir_candidates {
                if crate::services::security::is_unc_or_device_path(rel) { continue; }
                let cand = root.join(rel);
                if self.is_valid_game_dir(&cand) { return Some(cand); }
            }
            for sub in extra_roots { let base = root.join(sub); if base.is_dir() { if let Some(found) = self.scan_children_for_game(&base) { return Some(found); } } }
        }
        for reg_dir in scan_registry_install_dirs(&self.executable_name, &self.launcher_exe_name) {
            if self.is_valid_game_dir(&reg_dir) { return Some(reg_dir); }
            if let Some(found) = reg_dir.parent().and_then(|p| self.scan_children_for_game(p)) { return Some(found); }
        }
        None
    }

    fn scan_children_for_game(&self, parent: &Path) -> Option<PathBuf> {
        fs::read_dir(parent).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && self.is_valid_game_dir(p))
    }

    pub fn auto_detect_launcher_exe(&self, game_dir: Option<&Path>) -> Option<PathBuf> {
        if let Some(saved) = self.saved_launcher_exe() {
            if saved.is_file() { return Some(saved); }
        }
        if self.launcher_exe_name.trim().is_empty() { return None; }
        if let Some(gdir) = game_dir {
            let direct = gdir.join(&self.launcher_exe_name);
            if direct.is_file() { return Some(direct); }
            if let Some(parent) = gdir.parent() {
                if let Ok(entries) = fs::read_dir(parent) {
                    for ent in entries.flatten() {
                        let cand = ent.path().join(&self.launcher_exe_name);
                        if cand.is_file() { return Some(cand); }
                    }
                }
            }
        }
        for letter in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if !root.exists() { continue; }
            for rel in &self.launcher_dir_candidates {
                if crate::services::security::is_unc_or_device_path(rel) { continue; }
                let cand = root.join(rel).join(&self.launcher_exe_name);
                if cand.is_file() { return Some(cand); }
            }
        }
        for reg_dir in scan_registry_install_dirs(&self.launcher_exe_name, &self.executable_name) {
            let cand = reg_dir.join(&self.launcher_exe_name);
            if cand.is_file() { return Some(cand); }
        }
        None
    }

    pub fn resolve_data_dir(&self, game_dir: &Path) -> Result<PathBuf, String> {
        if self.is_launcher_only() {
            if game_dir.is_dir() { return Ok(game_dir.to_path_buf()); }
            return Err(format!("Directory does not exist: {}", game_dir.display()));
        }
        if self.uses_root_override_backup() {
            if self.is_valid_game_dir(game_dir) { return Ok(game_dir.to_path_buf()); }
            return Err(format!("Cannot locate '{}' inside {}", self.executable_name, game_dir.display()));
        }
        if self.is_valid_data_dir(game_dir) { return Ok(game_dir.to_path_buf()); }
        let direct = game_dir.join(&self.data_dir_name);
        if self.is_valid_data_dir(&direct) { return Ok(direct); }
        for rel in &self.game_dir_candidates {
            if let Some(leaf) = Path::new(rel).file_name() {
                let nested = game_dir.join(leaf).join(&self.data_dir_name);
                if self.is_valid_data_dir(&nested) { return Ok(nested); }
            }
        }
        Err(format!("Cannot locate valid {} inside {}", self.data_dir_name, game_dir.display()))
    }
}

pub(crate) fn strip_win_icon_index(raw: &str) -> &str {
    let s = raw.trim().trim_matches('"').trim();
    if let Some((head, tail)) = s.rsplit_once(',') {
        let t = tail.trim().trim_matches('"');
        if !t.is_empty() && t.parse::<i32>().is_ok() {
            return head.trim().trim_matches('"').trim();
        }
    }
    s
}

fn scan_registry_install_dirs(primary_exe: &str, secondary_exe: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let stem1 = primary_exe.trim_end_matches(".exe").to_ascii_lowercase();
    let stem2 = secondary_exe.trim_end_matches(".exe").to_ascii_lowercase();
    if stem1.is_empty() && stem2.is_empty() {
        return dirs;
    }
    const PS_SCAN: &str = concat!(
        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; ",
        "$n1 = $env:IMUGI_REG_N1; $n2 = $env:IMUGI_REG_N2; ",
        "$paths = @('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', ",
        "'HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*', ",
        "'HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*'); ",
        "foreach ($kp in $paths) { ",
        "Get-ItemProperty -Path $kp -ErrorAction SilentlyContinue | ForEach-Object { ",
        "$blob = (\"$($_.DisplayName) $($_.InstallLocation) $($_.DisplayIcon)\").ToLowerInvariant(); ",
        "$hit = (($n1 -ne '') -and $blob.Contains($n1)) -or (($n2 -ne '') -and $blob.Contains($n2)); ",
        "if ($hit) { ",
        "if ($_.InstallLocation) { Write-Output $_.InstallLocation }; ",
        "if ($_.DisplayIcon) { Write-Output $_.DisplayIcon } ",
        "} } }"
    );
    let mut cmd = Command::new(crate::services::security::system32_exe(r"WindowsPowerShell\v1.0\powershell.exe"));
    crate::services::security::no_window(&mut cmd)
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", PS_SCAN])
        .env("IMUGI_REG_N1", &stem1)
        .env("IMUGI_REG_N2", &stem2);
    let Ok(out) = cmd.output() else {
        return dirs;
    };
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let cleaned = strip_win_icon_index(line);
        if cleaned.is_empty() || crate::services::security::is_unc_or_device_path(cleaned) {
            continue;
        }
        let p = PathBuf::from(cleaned);
        let dir = if p.is_file() {
            p.parent().map(Path::to_path_buf)
        } else if p.is_dir() {
            Some(p)
        } else {
            None
        };
        if let Some(d) = dir {
            if !dirs.contains(&d) {
                dirs.push(d);
            }
        }
    }
    dirs
}

pub fn load_profile_file(path: &Path) -> Result<GameInstance, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let clean = crate::services::version_probe::strip_utf8_bom(&raw);
    let mut profile: GameInstance = serde_json::from_str(clean).map_err(|e| format!("Failed to parse {}: {e}", path.display()))?;
    profile.migrate_legacy_driver();
    profile.validate()?;
    Ok(profile)
}

/// Saves an instance manifest into `<app_root>/instances/<id>/instance.json` and ensures subdirs exist.
pub fn save_instance(app_root: &Path, inst: &GameInstance) -> Result<PathBuf, String> {
    inst.validate()?;
    let instances_root = app_root.join(DEFAULT_INSTANCES_DIR);
    fs::create_dir_all(&instances_root).map_err(|e| format!("Failed to create instances dir: {e}"))?;
    let inst_dir = backup_service::safe_child_path(&instances_root, inst.id.trim())?;
    fs::create_dir_all(inst_dir.join("pack").join("fonts"))
        .map_err(|e| format!("Failed to create pack/fonts dir: {e}"))?;
    fs::create_dir_all(inst_dir.join("origin"))
        .map_err(|e| format!("Failed to create origin dir: {e}"))?;
    fs::create_dir_all(inst_dir.join("backup"))
        .map_err(|e| format!("Failed to create backup dir: {e}"))?;
    let dst = inst_dir.join(INSTANCE_MANIFEST_FILE);
    let pretty = serde_json::to_string_pretty(inst).map_err(|e| e.to_string())?;
    backup_service::atomic_write_bytes(&dst, pretty.as_bytes())?;
    Ok(dst)
}

pub fn delete_instance(app_root: &Path, id: &str) -> Result<(), String> {
    let instances_root = app_root.join(DEFAULT_INSTANCES_DIR);
    let inst_dir = backup_service::safe_child_path(&instances_root, id.trim())?;
    if inst_dir.is_dir() {
        fs::remove_dir_all(&inst_dir).map_err(|e| format!("Failed to delete instance '{id}': {e}"))?;
    }
    Ok(())
}

/// Loads all self-contained instances from `<app_root>/instances/*/instance.json`.
/// Returns an empty list when no instances exist (clean empty-state Hub).
pub fn load_all_instances(app_root: &Path) -> Result<Vec<GameInstance>, String> {
    let dir = app_root.join(DEFAULT_INSTANCES_DIR);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| format!("Failed to list {}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_dir() && p.join(INSTANCE_MANIFEST_FILE).is_file())
        .collect();
    dirs.sort();
    let mut instances = Vec::new();
    for d in dirs {
        match load_profile_file(&d.join(INSTANCE_MANIFEST_FILE)) {
            Ok(inst) => instances.push(inst),
            Err(e) => eprintln!("Skipping invalid instance {}: {e}", d.display()),
        }
    }
    Ok(instances)
}

pub fn resolve_profile(app_root: &Path, selector: Option<&str>) -> Result<GameInstance, String> {
    if let Some(sel) = selector {
        let as_path = Path::new(sel);
        if as_path.is_file() { return load_profile_file(as_path); }
        let all = load_all_instances(app_root)?;
        return all
            .into_iter()
            .find(|p| p.id.eq_ignore_ascii_case(sel))
            .ok_or_else(|| format!("Instance '{sel}' not found in '{DEFAULT_INSTANCES_DIR}'"));
    }
    let all = load_all_instances(app_root)?;
    all.into_iter().next().ok_or_else(|| "No instances installed yet. Create or import an instance first.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn saves_reloads_and_deletes_self_contained_instance() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("azure_imugi_inst_{ns}"));
        assert!(load_all_instances(&tmp).unwrap().is_empty());

        let mut p = GameInstance::new_generic_template();
        p.id = "custom-unity-test".into();
        p.game_dir = Some(r"D:\Games\SampleUnity".into());
        p.launcher_exe = Some(r"D:\Games\SampleLauncher.exe".into());
        let saved = save_instance(&tmp, &p).unwrap();
        assert!(saved.ends_with("instance.json"));
        let all = load_all_instances(&tmp).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "custom-unity-test");
        assert_eq!(all[0].game_dir.as_deref(), Some(r"D:\Games\SampleUnity"));
        delete_instance(&tmp, "custom-unity-test").unwrap();
        assert!(load_all_instances(&tmp).unwrap().is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn resolves_multilanguage_spec_and_thai_shaper_gating() {
        let mut p = GameInstance::new_generic_template();
        p.languages = vec![
            LanguagePack { code: "th".into(), label: "ไทย (TH)".into(), master_path: "pack/langs/th/translation_master.json".into(), use_thai_shaper: true },
            LanguagePack { code: "en".into(), label: "English (EN)".into(), master_path: "pack/langs/en/translation_master.json".into(), use_thai_shaper: false },
        ];
        p.active_lang = Some("en".into());
        assert_eq!(p.effective_language_spec(None), ("en".into(), "pack/langs/en/translation_master.json".into(), false));
        assert_eq!(p.effective_language_spec(Some("th")), ("th".into(), "pack/langs/th/translation_master.json".into(), true));
        // Fallback when languages list is empty
        p.languages.clear();
        assert_eq!(p.effective_language_spec(Some("en")), ("en".into(), "pack/translation_master.json".into(), false));
        assert_eq!(p.effective_language_spec(Some("th")), ("th".into(), "pack/translation_master.json".into(), true));
    }

    #[test]
    fn migrates_legacy_yooasset_v231_profile_to_addon_driver_config() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("azure_imugi_legacy_mig_{ns}"));
        fs::create_dir_all(&tmp).unwrap();
        let legacy_json = r#"{
            "id": "azur-promilia-jp",
            "display_name": "Azur Promilia (JP)",
            "executable_name": "AzurPromiliaJP.exe",
            "data_dir_name": "AzurPromiliaJP_Data",
            "package_driver": "yooasset_v231",
            "table_driver": "mmap_vstring_lrgb1001",
            "vstring_package": "raw_base_package",
            "vstring_path_key": 1,
            "table_package": "raw_streaming_package",
            "table_asset_path": "Assets/Table/lang.bytes",
            "default_package": "default_package",
            "static_package": "static_package",
            "static_text_path": "Assets/Static/text.asset",
            "sdf_asset_paths": ["Assets/Font/sdf.asset"]
        }"#;
        let path = tmp.join("instance.json");
        fs::write(&path, legacy_json).unwrap();
        let loaded = load_profile_file(&path).unwrap();
        assert_eq!(loaded.package_driver, "addon");
        assert_eq!(loaded.table_driver, "none");
        assert_eq!(loaded.patcher_addon.as_deref(), Some("imugi-toolkit"));
        assert!(loaded.is_addon_driver() && loaded.supports_patching());
        assert_eq!(loaded.driver_config["engine"], "yooasset_v231");
        assert_eq!(loaded.driver_config["vstring_package"], "raw_base_package");
        assert_eq!(loaded.driver_config["table_package"], "raw_streaming_package");
        assert_eq!(loaded.driver_config["sdf_asset_paths"][0], "Assets/Font/sdf.asset");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_tampered_storage_pointer_and_falls_back_to_default() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("azure_imugi_storage_tamper_{ns}"));
        let ptr = tmp.join(STORAGE_POINTER_FILE);
        let fallback = tmp.join("appdata_fallback");
        let safe_custom = tmp.join("custom_data");
        fs::create_dir_all(&tmp).unwrap();

        let blocked = [
            r"\\attacker.tld\share\ImugiHub",
            r"\\?\UNC\attacker.tld\share\ImugiHub",
            r"\\.\PhysicalDrive0",
            r"C:\",
            "C:/",
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Program Files\ImugiHub",
            r"C:\Program Files (x86)\ImugiHub",
            r"C:\ProgramData\ImugiHub",
            r"D:\Safe\..\..\Windows",
            "relative\\dir",
        ];
        for bad in blocked {
            write_storage_pointer(&ptr, Some(Path::new(bad))).unwrap();
            assert!(read_custom_storage_dir(&ptr).is_none(), "tampered path must be rejected: {bad}");
            assert_eq!(
                resolve_storage_root_from(&ptr, &fallback),
                fallback,
                "tampered storage.json must fall back to default root: {bad}"
            );
        }

        write_storage_pointer(&ptr, Some(&safe_custom)).unwrap();
        assert_eq!(read_custom_storage_dir(&ptr), Some(safe_custom.clone()));
        assert_eq!(resolve_storage_root_from(&ptr, &fallback), safe_custom);
        assert!(safe_custom.is_dir());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn validate_blocks_unsafe_paths_and_unc_candidates() {
        let base = GameInstance::new_generic_template();
        assert!(base.validate().is_ok());

        let mut bad_cfg = base.clone();
        bad_cfg.launcher_config_file = Some(r"..\secret.json".into());
        assert!(bad_cfg.validate().is_err());

        let mut bad_cfg_abs = base.clone();
        bad_cfg_abs.launcher_config_file = Some(r"C:\Windows\win.ini".into());
        assert!(bad_cfg_abs.validate().is_err());

        let mut bad_master = base.clone();
        bad_master.master_path = r"..\..\outside.json".into();
        assert!(bad_master.validate().is_err());

        let mut bad_lang = base.clone();
        bad_lang.languages = vec![LanguagePack {
            code: "th".into(),
            label: "TH".into(),
            master_path: r"\\attacker\share\master.json".into(),
            use_thai_shaper: true,
        }];
        assert!(bad_lang.validate().is_err());

        let mut bad_game_cand = base.clone();
        bad_game_cand.game_dir_candidates = vec![r"/\attacker\share\game".into()];
        assert!(bad_game_cand.validate().is_err());

        let mut bad_launch_cand = base.clone();
        bad_launch_cand.launcher_dir_candidates = vec![r"\\?\UNC\attacker\share".into()];
        assert!(bad_launch_cand.validate().is_err());
    }

    #[test]
    fn version_probe_fields_validate_export_strip_bom_and_preserve_comma_paths() {
        let mut g = GameInstance::new_generic_template();
        g.local_version_probe = Some(LocalVersionRule {
            kind: "json_file".into(),
            path: Some("game-launcher-config.json".into()),
            json_path: Some("/version".into()),
            ..Default::default()
        });
        g.remote_version_probe = Some(RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://example.com/version.json".into()),
            json_path: Some("/version".into()),
            ..Default::default()
        });
        g.detected_game_version = Some("35381908".into());
        g.detected_stream_version = Some("35381908".into());
        g.detected_client_version = Some("1.0.2".into());
        g.detected_game_build_time = Some("2026-12-17T23:34:23Z".into());
        assert!(g.validate().is_ok());

        let exported = g.sanitized_for_export();
        assert!(exported.detected_game_version.is_none());
        assert!(exported.detected_stream_version.is_none());
        assert!(exported.detected_client_version.is_none());
        assert!(exported.detected_game_build_time.is_none());
        assert!(exported.local_version_probe.is_some());

        // Traversal in local_version_probe.path or non-HTTPS remote_version_probe.url rejected
        let mut bad_lp = g.clone();
        bad_lp.local_version_probe.as_mut().unwrap().path = Some("../secret.json".into());
        assert!(bad_lp.validate().is_err());
        let mut bad_rp = g.clone();
        bad_rp.remote_version_probe.as_mut().unwrap().url = Some("http://insecure.example/v.json".into());
        assert!(bad_rp.validate().is_err());

        // BOM-prefixed instance.json with declarative yooasset_manifest probe parses cleanly
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_bom_inst_{ns}"));
        fs::create_dir_all(&tmp).unwrap();
        let p = tmp.join("instance.json");
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(br#"{"id":"bom-game","display_name":"BOM Game","executable_name":"BomGame.exe","data_dir_name":"BomGame_Data","local_version_probe":{"kind":"yooasset_manifest"}}"#);
        fs::write(&p, raw).unwrap();
        let loaded = load_profile_file(&p).unwrap();
        assert_eq!(loaded.local_version_probe.as_ref().map(|r| r.kind.as_str()), Some("yooasset_manifest"));
        assert!(!loaded.has_remote_version_check());

        // Registry icon index stripping preserves commas inside folder names
        assert_eq!(strip_win_icon_index(r#""C:\Games\A, B\Game.exe",0"#), r"C:\Games\A, B\Game.exe");
        assert_eq!(strip_win_icon_index(r"C:\Games\A, B\Game.exe,-101"), r"C:\Games\A, B\Game.exe");
        assert_eq!(strip_win_icon_index(r"C:\Games\A, B\Game.exe"), r"C:\Games\A, B\Game.exe");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn validates_client_log_probe_ttl_headers_and_strips_client_cache_on_export() {
        let mut g = GameInstance::new_generic_template();
        g.remote_version_probe = Some(RemoteVersionProbe {
            kind: "client_log".into(),
            path: Some("PersistentDataPath/Log/MJLog_*.log".into()),
            pattern: Some(r"Asset server:\[[0-9]+\.([0-9]+)\.".into()),
            cache_ttl_secs: Some(1800),
            ..Default::default()
        });
        g.detected_local_source = Some("yooasset_manifest".into());
        g.detected_remote_version = Some("35381908".into());
        g.detected_remote_checked_at = Some(1_700_000_000);
        g.detected_remote_etag = Some("\"abc\"".into());
        g.detected_remote_last_modified = Some("Thu, 17 Dec 2026 23:34:23 GMT".into());
        g.detected_remote_backoff_until = Some(1_700_000_900);
        g.detected_remote_status = Some("client_log".into());
        g.custom_version_probe = true;

        assert!(g.has_remote_version_check());
        assert!(g.validate().is_ok());

        let exported = g.sanitized_for_export();
        assert!(exported.detected_local_source.is_none());
        assert!(exported.detected_remote_version.is_none());
        assert!(exported.detected_remote_checked_at.is_none());
        assert!(exported.detected_remote_etag.is_none());
        assert!(exported.detected_remote_last_modified.is_none());
        assert!(exported.detected_remote_backoff_until.is_none());
        assert!(exported.detected_remote_status.is_none());
        assert!(!exported.custom_version_probe);

        // Reject unsafe client_log paths
        for bad_path in [
            "",
            "../Log/MJLog_*.log",
            "PersistentDataPath/../MJLog_*.log",
            "/PersistentDataPath/Log/MJLog_*.log",
            r"C:\Games\MJLog_*.log",
            r"\\server\share\MJLog_*.log",
            "PersistentDataPath/*/MJLog_*.log",
            "PersistentDataPath/Log/MJLog_*_*.log",
        ] {
            let mut bad = g.clone();
            bad.remote_version_probe.as_mut().unwrap().path = Some(bad_path.into());
            assert!(bad.validate().is_err(), "unsafe client_log path must fail: {bad_path}");
        }

        // Reject out-of-range cache_ttl_secs, forbidden headers, >6 headers, >1024B body
        let mut bad_ttl = g.clone();
        bad_ttl.remote_version_probe.as_mut().unwrap().cache_ttl_secs = Some(60);
        assert!(bad_ttl.validate().is_err());
        bad_ttl.remote_version_probe.as_mut().unwrap().cache_ttl_secs = Some(90000);
        assert!(bad_ttl.validate().is_err());

        let mut bad_hdr = g.clone();
        bad_hdr.remote_version_probe.as_mut().unwrap().headers.insert("Authorization".into(), "Bearer secret".into());
        assert!(bad_hdr.validate().is_err());

        let mut bad_body = g.clone();
        bad_body.remote_version_probe.as_mut().unwrap().body = Some("a".repeat(1025));
        assert!(bad_body.validate().is_err());
    }
}
