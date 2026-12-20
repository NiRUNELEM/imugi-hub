//! Modular Add-on Manager (`addons/<addon_id>/addon.json` + optional `bin/<worker>.exe`).
//! Installs, updates, imports, and runs self-contained `.imugi-addon.zip` bundles strictly
//! inside Imugi Tools (zero standalone GUI windows, zero pre-installed bloat).

use crate::instance::{self, GameInstance};
use crate::services::{backup_service, catalog_service, instance_service, package_store, security};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
struct AddonLockState {
    exec_counts: HashMap<String, usize>,
    mutating: HashSet<String>,
}

static ADDON_LOCK_STATE: OnceLock<Mutex<AddonLockState>> = OnceLock::new();
static ACTIVE_IO_OPS: AtomicUsize = AtomicUsize::new(0);

fn lock_state() -> &'static Mutex<AddonLockState> {
    ADDON_LOCK_STATE.get_or_init(|| Mutex::new(AddonLockState::default()))
}

pub struct AddonExecGuard {
    addon_id: String,
}

impl Drop for AddonExecGuard {
    fn drop(&mut self) {
        if let Ok(mut st) = lock_state().lock() {
            if let Some(cnt) = st.exec_counts.get_mut(&self.addon_id) {
                if *cnt <= 1 {
                    st.exec_counts.remove(&self.addon_id);
                } else {
                    *cnt -= 1;
                }
            }
        }
    }
}

struct AddonMutationGuard {
    addon_id: String,
}

impl Drop for AddonMutationGuard {
    fn drop(&mut self) {
        if let Ok(mut st) = lock_state().lock() {
            st.mutating.remove(&self.addon_id);
        }
    }
}

pub struct IoOpGuard;

impl Drop for IoOpGuard {
    fn drop(&mut self) {
        ACTIVE_IO_OPS.fetch_sub(1, AtomicOrdering::AcqRel);
    }
}

pub fn acquire_addon_exec_guard(addon_id: &str) -> Result<AddonExecGuard, String> {
    let key = addon_id.trim().to_ascii_lowercase();
    let mut st = lock_state().lock().map_err(|_| "Add-on lock poisoned".to_string())?;
    if st.mutating.contains(&key) {
        return Err(format!("Add-on '{addon_id}' is currently being installed or updated"));
    }
    *st.exec_counts.entry(key.clone()).or_insert(0) += 1;
    Ok(AddonExecGuard { addon_id: key })
}

fn begin_addon_mutation(addon_id: &str) -> Result<AddonMutationGuard, String> {
    let key = addon_id.trim().to_ascii_lowercase();
    let mut st = lock_state().lock().map_err(|_| "Add-on lock poisoned".to_string())?;
    if st.exec_counts.get(&key).copied().unwrap_or(0) > 0 {
        return Err(format!("Add-on '{addon_id}' is currently running and cannot be modified"));
    }
    if st.mutating.contains(&key) {
        return Err(format!("Add-on '{addon_id}' is already being modified"));
    }
    st.mutating.insert(key.clone());
    Ok(AddonMutationGuard { addon_id: key })
}

pub fn acquire_io_op_guard() -> IoOpGuard {
    ACTIVE_IO_OPS.fetch_add(1, AtomicOrdering::AcqRel);
    IoOpGuard
}

pub fn is_addon_busy(addon_id: &str) -> bool {
    let key = addon_id.trim().to_ascii_lowercase();
    lock_state()
        .lock()
        .map(|st| st.exec_counts.get(&key).copied().unwrap_or(0) > 0 || st.mutating.contains(&key))
        .unwrap_or(false)
}

pub fn any_addon_or_io_busy() -> bool {
    if ACTIVE_IO_OPS.load(AtomicOrdering::Acquire) > 0 {
        return true;
    }
    lock_state()
        .lock()
        .map(|st| !st.exec_counts.is_empty() || !st.mutating.is_empty())
        .unwrap_or(false)
}

pub const DEFAULT_ADDONS_DIR: &str = "addons";
pub const ADDON_META_FILE: &str = "addon.json";
pub const DEFAULT_ADDON_SOURCE: &str = "addons/addons_catalog.json";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AddonAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_th: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description_th: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_file: Option<String>,
}

impl AddonAction {
    pub fn localized_label(&self, is_th: bool) -> &str {
        if is_th {
            if let Some(ref s) = self.label_th {
                if !s.trim().is_empty() { return s.as_str(); }
            }
        }
        &self.label
    }

    pub fn localized_description(&self, is_th: bool) -> &str {
        if is_th {
            if let Some(ref s) = self.description_th {
                if !s.trim().is_empty() { return s.as_str(); }
            }
        }
        &self.description
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AddonInput {
    pub id: String,
    #[serde(default = "default_input_kind", rename = "type")]
    pub kind: String, // "text" | "select" | "toggle"
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_th: Option<String>,
    #[serde(default)]
    pub default: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

fn default_input_kind() -> String { "text".into() }

impl AddonInput {
    pub fn localized_label(&self, is_th: bool) -> &str {
        if is_th {
            if let Some(ref s) = self.label_th {
                if !s.trim().is_empty() { return s.as_str(); }
            }
        }
        &self.label
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct AddonManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub addon_type: String, // "extractor" | "custom"
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub spec: String,
    #[serde(default)]
    pub engines: Vec<String>,
    #[serde(default)]
    pub exe_rel: String, // optional e.g. "bin/imugi-extractor.exe" (empty for pure-data add-on)
    #[serde(default)]
    pub exe_sha256: String,
    #[serde(default)]
    pub bundle_url: String,
    #[serde(default)]
    pub bundle_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_sig_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_pubkey_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_file: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub actions: Vec<AddonAction>,
    #[serde(default)]
    pub inputs: Vec<AddonInput>,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub source_label: String,
}

#[derive(Deserialize, Default)]
struct AddonCatalogDoc {
    #[serde(default, alias = "pool_name")]
    source_name: String,
    #[serde(default)]
    addons: Vec<AddonManifest>,
}

impl AddonManifest {
    pub fn is_extractor(&self) -> bool {
        self.addon_type.eq_ignore_ascii_case("toolkit")
            || self.addon_type.eq_ignore_ascii_case("extractor")
    }

    pub fn has_worker_exe(&self) -> bool { !self.exe_rel.trim().is_empty() }

    pub fn effective_actions(&self) -> Vec<AddonAction> {
        if !self.actions.is_empty() { return self.actions.clone(); }
        if self.is_extractor() {
            return vec![
                AddonAction {
                    id: "probe".into(),
                    label: "Probe Engine".into(),
                    description: "Detect game engine, build version, and recommended driver".into(),
                    args: vec!["probe".into(), "--game-dir".into(), "{game_dir}".into()],
                    primary: false,
                    step: None,
                    label_th: Some("ตรวจเอนจิน".into()),
                    description_th: Some("ตรวจสอบเอนจินเกม เวอร์ชันบิลด์ และไดรเวอร์ที่แนะนำ".into()),
                    output_file: None,
                },
                AddonAction {
                    id: "extract".into(),
                    label: "Extract Source Text".into(),
                    description: "Extract translatable strings into workspace/origin/origin.json".into(),
                    args: vec![
                        "extract".into(), "--game-dir".into(), "{game_dir}".into(),
                        "--profile".into(), "{instance_id}".into(),
                        "--source-lang".into(), "{source_lang}".into(),
                        "--out".into(), "{origin_path}".into(),
                        "--imugi-hub".into(), "{imugi_hub_exe}".into(),
                        "--json-progress".into(),
                    ],
                    primary: true,
                    step: Some(1),
                    label_th: Some("สกัดข้อความต้นฉบับ".into()),
                    description_th: Some("ดึงข้อความจากตัวเกมเป้าหมายออกมาเก็บที่ workspace/origin/origin.json".into()),
                    output_file: Some("origin/origin.json".into()),
                },
                AddonAction {
                    id: "migrate".into(),
                    label: "Migrate & Export Delta".into(),
                    description: "Carry over existing translations across builds and export untranslated delta_queue.jsonl".into(),
                    args: vec![
                        "migrate".into(), "--extracted".into(), "{origin_path}".into(),
                        "--master".into(), "{master_path}".into(),
                        "--out".into(), "{delta_path}".into(),
                        "--json-progress".into(),
                    ],
                    primary: false,
                    step: Some(2),
                    label_th: Some("ย้ายคำแปลและส่งออกส่วนค้างแปล".into()),
                    description_th: Some("คงคำแปลเดิมข้ามเวอร์ชันเกม แล้วส่งออกรายการค้างแปลเป็น delta_queue.jsonl".into()),
                    output_file: Some("delta/delta_queue.jsonl".into()),
                },
                AddonAction {
                    id: "merge".into(),
                    label: "Merge Translated Delta".into(),
                    description: "Validate placeholders/tags and merge delta_queue.jsonl into translation_master.json".into(),
                    args: vec![
                        "merge".into(), "--in".into(), "{delta_path}".into(),
                        "--master".into(), "{master_path}".into(),
                        "--json-progress".into(),
                    ],
                    primary: false,
                    step: Some(3),
                    label_th: Some("รวมคำแปลลงชุดหลัก".into()),
                    description_th: Some("ตรวจความถูกต้องของแท็ก/ตัวแปร แล้วรวม delta_queue.jsonl เข้า translation_master.json".into()),
                    output_file: Some("master/translation_master.json".into()),
                },
                AddonAction {
                    id: "build-pack".into(),
                    label: "Build Override Pack (.imugi.zip)".into(),
                    description: "Repack translated files for RPG Maker / Godot / JSON games into .imugi.zip".into(),
                    args: vec![
                        "build-pack".into(), "--game-dir".into(), "{game_dir}".into(),
                        "--master".into(), "{master_path}".into(),
                        "--out".into(), "{out_zip}".into(),
                        "--id".into(), "{instance_id}-{target_lang}".into(),
                        "--target-instance".into(), "{instance_id}".into(),
                        "--game-exe".into(), "{game_exe}".into(),
                        "--server".into(), "{server}".into(),
                        "--source-lang".into(), "{source_lang}".into(),
                        "--lang".into(), "{target_lang}".into(),
                        "--author".into(), "{author}".into(),
                        "--json-progress".into(),
                    ],
                    primary: false,
                    step: Some(4),
                    label_th: Some("สร้างแพ็ก Override (.imugi.zip)".into()),
                    description_th: Some("แพ็กไฟล์แปลสำหรับเกม RPG Maker / Godot / JSON เป็น .imugi.zip".into()),
                    output_file: Some("out".into()),
                },
            ];
        }
        Vec::new()
    }
}

pub fn addons_root(app_root: &Path) -> PathBuf { app_root.join(DEFAULT_ADDONS_DIR) }
pub fn addon_dir(app_root: &Path, id: &str) -> PathBuf { addons_root(app_root).join(id) }

const ADDON_IMAGE_EXTS: &[&str] = &["webp", "png", "jpg", "jpeg", "bmp"];

fn resolve_addon_asset_path(addon_root: &Path, role: &str, declared_file: Option<&str>) -> Option<PathBuf> {
    for ext in ADDON_IMAGE_EXTS {
        let p = addon_root.join("custom").join(format!("{role}.{ext}"));
        if p.is_file() { return Some(p); }
    }
    if let Some(rel) = declared_file.map(str::trim).filter(|s| !s.is_empty() && !s.starts_with("https://") && !s.starts_with("http://")) {
        if let Ok(p) = backup_service::safe_child_path(addon_root, &rel.replace('/', "\\")) {
            if p.is_file() { return Some(p); }
        }
    }
    for sub in ["", "assets"] {
        for ext in ADDON_IMAGE_EXTS {
            let p = if sub.is_empty() { addon_root.join(format!("{role}.{ext}")) } else { addon_root.join(sub).join(format!("{role}.{ext}")) };
            if p.is_file() { return Some(p); }
        }
    }
    None
}

/// Resolves an add-on's cover artwork with user override precedence:
/// `custom/cover.*` -> declared `cover_file` -> `cover.*` -> `assets/cover.*`.
pub fn resolve_addon_cover_path(addon_root: &Path, cover_file: Option<&str>) -> Option<PathBuf> {
    resolve_addon_asset_path(addon_root, "cover", cover_file)
}

/// Resolves an add-on's icon artwork with user override precedence:
/// `custom/icon.*` -> declared `icon_file` -> `icon.*` -> `assets/icon.*`.
pub fn resolve_addon_icon_path(addon_root: &Path, icon_file: Option<&str>) -> Option<PathBuf> {
    resolve_addon_asset_path(addon_root, "icon", icon_file)
}

fn sync_addon_asset_from_source(app_root: &Path, stage_dir: &Path, source_url: &str, role: &str, asset_file: &str) {
    let raw = asset_file.trim();
    if raw.is_empty() || resolve_addon_asset_path(stage_dir, role, Some(raw)).is_some() { return; }
    let ext = Path::new(raw.split('?').next().unwrap_or(raw))
        .extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default();
    if !ADDON_IMAGE_EXTS.contains(&ext.as_str()) { return; }
    let url = resolve_bundle_url(app_root, source_url, raw);
    if url.starts_with("https://") {
        if security::validate_https_url(&url).is_err() { return; }
    } else if !url.starts_with("file://") {
        return;
    }
    if !source_url.trim().is_empty() {
        let eff_src = catalog_service::resolve_source_url(app_root, source_url);
        if security::enforce_origin_isolation(&eff_src, &url).is_err() { return; }
    }
    let is_icon = role == "icon";
    let cap = if is_icon {
        crate::services::settings_service::ICON_MAX_BYTES as u64
    } else {
        crate::services::settings_service::BG_MAX_BYTES as u64
    };
    if let Ok(bytes) = instance_service::read_url_bytes_capped(&url, "15", cap) {
        let _ = crate::services::settings_service::validate_and_import_image_bytes(&bytes, stage_dir, role, is_icon);
    }
}

pub fn validate_addon_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if ok { Ok(()) } else { Err(format!("Invalid add-on id '{id}'")) }
}

pub fn validate_addon_exe_rel(exe_rel: &str) -> Result<(), String> {
    let t = exe_rel.trim().replace('\\', "/");
    if t.is_empty() { return Ok(()); }
    if t.contains("..") || t.starts_with('/') {
        return Err(format!("Invalid add-on executable path '{exe_rel}'"));
    }
    let parts: Vec<&str> = t.split('/').collect();
    if parts.len() != 2 || !parts[0].eq_ignore_ascii_case("bin") || !parts[1].to_ascii_lowercase().ends_with(".exe") {
        return Err(format!("Add-on executable must be bin/<name>.exe ('{exe_rel}')"));
    }
    security::validate_recipe_exe_names(parts[1], "")
}

pub fn addon_exe_path(app_root: &Path, addon: &AddonManifest) -> Result<Option<PathBuf>, String> {
    validate_addon_id(&addon.id)?;
    validate_addon_exe_rel(&addon.exe_rel)?;
    if !addon.has_worker_exe() { return Ok(None); }
    let p = backup_service::safe_child_path(&addon_dir(app_root, &addon.id), &addon.exe_rel.replace('/', "\\"))?;
    Ok(Some(p))
}

pub fn is_addon_ready(app_root: &Path, addon: &AddonManifest) -> bool {
    match addon_exe_path(app_root, addon) {
        Ok(Some(p)) => p.is_file(),
        Ok(None) => addon_dir(app_root, &addon.id).join(ADDON_META_FILE).is_file(),
        Err(_) => false,
    }
}

pub fn has_addon_update(installed: &AddonManifest, available: &AddonManifest) -> bool {
    let ord = catalog_service::compare_pack_versions(&installed.version, &available.version);
    let ver_newer = ord == std::cmp::Ordering::Less;
    let ver_eq = ord == std::cmp::Ordering::Equal;
    let sha_diff = !available.bundle_sha256.trim().is_empty()
        && !installed.bundle_sha256.trim().is_empty()
        && !available.bundle_sha256.eq_ignore_ascii_case(&installed.bundle_sha256);
    let exe_diff = !available.exe_sha256.trim().is_empty()
        && !installed.exe_sha256.trim().is_empty()
        && !available.exe_sha256.eq_ignore_ascii_case(&installed.exe_sha256);
    ver_newer || (ver_eq && (sha_diff || exe_diff))
}

pub fn load_installed_addons(app_root: &Path) -> Vec<AddonManifest> {
    let root = addons_root(app_root);
    let Ok(rd) = fs::read_dir(&root) else { return Vec::new(); };
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let p = ent.path().join(ADDON_META_FILE);
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(m) = serde_json::from_str::<AddonManifest>(raw.trim_start_matches('\u{feff}')) {
                    if validate_addon_id(&m.id).is_ok() { out.push(m); }
                }
            }
        }
    }
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    out
}

fn resolve_bundle_url(app_root: &Path, source_url: &str, raw_dl: &str) -> String {
    let dl = raw_dl.trim();
    if dl.starts_with("https://") || dl.starts_with("http://") { return dl.to_string(); }
    let stripped = dl.strip_prefix("file://").unwrap_or(dl);
    if stripped.starts_with(r"\\") || stripped.starts_with("//") || stripped.contains("..") || security::is_unc_or_device_path(stripped) {
        return String::new();
    }
    let rel_clean = stripped.trim_start_matches('/');
    if rel_clean.is_empty() || rel_clean.starts_with('\\') || rel_clean.starts_with('/') {
        return String::new();
    }
    let eff_src = catalog_service::resolve_source_url(app_root, source_url);
    if eff_src.starts_with("https://") {
        if let Some((base, _)) = eff_src.rsplit_once('/') {
            return format!("{base}/{rel_clean}");
        }
    }
    if let Some(src_fs) = eff_src.strip_prefix("file://") {
        let src_p = PathBuf::from(src_fs.replace('/', "\\"));
        if let Some(parent) = src_p.parent() {
            let cand = parent.join(rel_clean.replace('/', "\\"));
            if cand.is_file() {
                return format!("file://{}", cand.display().to_string().replace('\\', "/"));
            }
        }
    }
    let direct = PathBuf::from(rel_clean.replace('/', "\\"));
    if direct.is_file() { return format!("file://{}", direct.display().to_string().replace('\\', "/")); }
    let under_root = app_root.join(rel_clean.replace('/', "\\"));
    format!("file://{}", under_root.display().to_string().replace('\\', "/"))
}

/// Loads ONLY local (`file://` or relative) add-on sources synchronously (<2ms, zero UI thread blocking offline).
pub fn fetch_local_addon_sources(app_root: &Path, sources: &[String]) -> (Vec<AddonManifest>, Vec<String>) {
    let local_only: Vec<String> = sources
        .iter()
        .filter(|s| !s.trim().starts_with("https://") && !s.trim().starts_with("http://"))
        .cloned()
        .collect();
    if local_only.is_empty() { return (Vec::new(), Vec::new()); }
    fetch_addon_sources(app_root, &local_only)
}

pub fn fetch_addon_sources(app_root: &Path, sources: &[String]) -> (Vec<AddonManifest>, Vec<String>) {
    let (mut found, mut errs) = (Vec::new(), Vec::new());
    for raw_src in sources {
        let eff = catalog_service::resolve_source_url(app_root, raw_src);
        if let Err(e) = security::validate_catalog_source_url(&eff) {
            errs.push(format!("Add-on source blocked ({raw_src}): {e}"));
            continue;
        }
        match instance_service::read_url_bytes_capped(&eff, "15", security::MAX_REMOTE_META_BYTES) {
            Ok(bytes) => {
                let txt = String::from_utf8_lossy(&bytes);
                match serde_json::from_str::<AddonCatalogDoc>(txt.trim_start_matches('\u{feff}')) {
                    Ok(doc) => {
                        let lbl = if !doc.source_name.trim().is_empty() { doc.source_name } else { raw_src.clone() };
                        for mut a in doc.addons {
                            if validate_addon_id(&a.id).is_err() || validate_addon_exe_rel(&a.exe_rel).is_err() {
                                errs.push(format!("Skipped unsafe add-on '{}' from {lbl}", a.id));
                                continue;
                            }
                            a.source_url = raw_src.clone();
                            a.source_label = lbl.clone();
                            if let Some(prev) = found.iter_mut().find(|x: &&mut AddonManifest| x.id.eq_ignore_ascii_case(&a.id)) {
                                if catalog_service::compare_pack_versions(&prev.version, &a.version) != std::cmp::Ordering::Greater {
                                    *prev = a;
                                }
                            } else {
                                found.push(a);
                            }
                        }
                    }
                    Err(e) => errs.push(format!("Invalid add-on catalog JSON ({raw_src}): {e}")),
                }
            }
            Err(e) => errs.push(format!("Failed to fetch add-on source ({raw_src}): {e}")),
        }
    }
    (found, errs)
}

fn validate_addon_worker_in_dir(
    stage_dir: &Path,
    meta: &mut AddonManifest,
    require_declared_sha: bool,
) -> Result<(), String> {
    if meta.has_worker_exe() {
        let exe_p = backup_service::safe_child_path(stage_dir, &meta.exe_rel.replace('/', "\\"))?;
        if !exe_p.is_file() {
            return Err(format!("Add-on archive is missing declared worker '{}'", meta.exe_rel));
        }
        security::validate_launcher_exe(&exe_p)?;
        let actual_exe_sha = backup_service::file_sha256_hex(&exe_p)?;
        let declared = meta.exe_sha256.trim();
        if declared.is_empty() {
            if require_declared_sha {
                return Err(format!(
                    "Add-on '{}' is missing required exe_sha256 for worker '{}'",
                    meta.name, meta.exe_rel
                ));
            }
        } else {
            security::validate_sha256_hex(declared)
                .map_err(|_| format!("Add-on '{}' has invalid exe_sha256", meta.name))?;
            if !actual_exe_sha.eq_ignore_ascii_case(declared) {
                return Err(format!(
                    "Worker binary SHA-256 mismatch inside '{}' (expected {}, got {actual_exe_sha})",
                    meta.name, meta.exe_sha256
                ));
            }
        }
        meta.exe_sha256 = actual_exe_sha;
    }
    Ok(())
}

/// Validates a local `.imugi-addon.zip` archive against the `imugi-addon-v1` spec without installing it.
pub fn verify_addon_zip(zip_path: &Path) -> Result<AddonManifest, String> {
    if !zip_path.is_file() {
        return Err(format!("Add-on file not found: {}", zip_path.display()));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_root = std::env::temp_dir().join(format!("imugi_verify_addon_{stamp}"));
    let stage_dir = tmp_root.join("extracted");
    let _cleanup = StagingCleanupGuard { paths: vec![tmp_root.clone()] };
    fs::create_dir_all(&stage_dir).map_err(|e| e.to_string())?;

    security::safe_unzip_addon_bundle(zip_path, &stage_dir)?;
    let meta_path = stage_dir.join(ADDON_META_FILE);
    if !meta_path.is_file() {
        return Err("Invalid .imugi-addon.zip: missing addon.json at archive root".into());
    }
    let raw = fs::read_to_string(&meta_path).map_err(|e| format!("Failed reading addon.json: {e}"))?;
    let mut meta: AddonManifest = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Invalid addon.json: {e}"))?;
    if !meta.spec.trim().eq_ignore_ascii_case("imugi-addon-v1") {
        return Err(format!("Unsupported add-on spec '{}' (expected imugi-addon-v1)", meta.spec));
    }
    validate_addon_id(&meta.id)?;
    validate_addon_exe_rel(&meta.exe_rel)?;
    validate_addon_worker_in_dir(&stage_dir, &mut meta, false)?;
    meta.bundle_sha256 = backup_service::file_sha256_hex(zip_path)?;
    Ok(meta)
}

fn finalize_staged_addon(
    app_root: &Path,
    stage_dir: &Path,
    override_entry: Option<&AddonManifest>,
    actual_bundle_sha: &str,
) -> Result<AddonManifest, String> {
    let meta_path = stage_dir.join(ADDON_META_FILE);
    if !meta_path.is_file() {
        return Err("Invalid .imugi-addon.zip: missing addon.json at archive root".into());
    }
    let raw = fs::read_to_string(&meta_path).map_err(|e| format!("Failed reading addon.json: {e}"))?;
    let mut meta: AddonManifest = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Invalid addon.json: {e}"))?;
    validate_addon_id(&meta.id)?;
    validate_addon_exe_rel(&meta.exe_rel)?;

    if let Some(ov) = override_entry {
        if !meta.id.eq_ignore_ascii_case(&ov.id) {
            return Err(format!("Add-on id mismatch: catalog '{}' != archive '{}'", ov.id, meta.id));
        }
        meta.source_url = ov.source_url.clone();
        if meta.source_label.is_empty() { meta.source_label = ov.source_label.clone(); }
        if meta.bundle_url.is_empty() { meta.bundle_url = ov.bundle_url.clone(); }
        if meta.bundle_sig_url.is_none() { meta.bundle_sig_url = ov.bundle_sig_url.clone(); }
        if meta.bundle_pubkey_hex.is_none() { meta.bundle_pubkey_hex = ov.bundle_pubkey_hex.clone(); }
        if meta.cover_file.is_none() { meta.cover_file = ov.cover_file.clone(); }
        if meta.icon_file.is_none() { meta.icon_file = ov.icon_file.clone(); }
        let ov_sha = ov.exe_sha256.trim();
        if !ov_sha.is_empty() {
            let meta_sha = meta.exe_sha256.trim();
            if !meta_sha.is_empty() && !meta_sha.eq_ignore_ascii_case(ov_sha) {
                return Err(format!(
                    "Worker binary SHA-256 mismatch between catalog and archive for '{}'",
                    meta.name
                ));
            }
            meta.exe_sha256 = ov_sha.to_string();
        }
    }
    meta.bundle_sha256 = actual_bundle_sha.to_string();
    if let Some(ref cf) = meta.cover_file {
        sync_addon_asset_from_source(app_root, stage_dir, &meta.source_url, "cover", cf);
    }
    if let Some(ref icf) = meta.icon_file {
        sync_addon_asset_from_source(app_root, stage_dir, &meta.source_url, "icon", icf);
    }

    let _local_mut_guard = if override_entry.is_none() {
        Some(begin_addon_mutation(&meta.id)?)
    } else {
        None
    };
    validate_addon_worker_in_dir(stage_dir, &mut meta, override_entry.is_some())?;

    let final_dir = addon_dir(app_root, &meta.id);
    fs::create_dir_all(addons_root(app_root)).map_err(|e| e.to_string())?;
    // Preserve user custom artwork overrides inside addons/<id>/custom/ across updates.
    let old_custom = final_dir.join("custom");
    if old_custom.is_dir() {
        let dst_custom = stage_dir.join("custom");
        let _ = fs::create_dir_all(&dst_custom);
        if let Ok(rd) = fs::read_dir(&old_custom) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() {
                    if let Some(name) = p.file_name() { let _ = fs::copy(&p, dst_custom.join(name)); }
                }
            }
        }
    }
    // Atomic 3-step swap: move old -> .bak_swap first (fails safely without deleting if locked),
    // then stage -> final_dir (rolling back on error), then remove .bak_swap only after success.
    let bak_dir = addons_root(app_root).join(format!("{}.bak_swap", meta.id));
    if bak_dir.exists() {
        let _ = fs::remove_dir_all(&bak_dir);
    }
    let had_old = final_dir.exists();
    if had_old {
        fs::rename(&final_dir, &bak_dir)
            .map_err(|e| format!("Failed preparing atomic swap for '{}': {e}", meta.id))?;
    }
    if let Err(e) = fs::rename(stage_dir, &final_dir) {
        if had_old {
            let _ = fs::rename(&bak_dir, &final_dir);
        }
        return Err(format!("Failed activating add-on directory: {e}"));
    }
    let json = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    if let Err(e) = backup_service::atomic_write_bytes(&final_dir.join(ADDON_META_FILE), json.as_bytes()) {
        let _ = fs::remove_dir_all(&final_dir);
        if had_old {
            let _ = fs::rename(&bak_dir, &final_dir);
        }
        return Err(e);
    }
    if had_old && bak_dir.exists() {
        let _ = fs::remove_dir_all(&bak_dir);
    }
    Ok(meta)
}

fn verify_addon_bundle_sig_with_pubkey(
    app_root: &Path,
    entry: &AddonManifest,
    expected_sha: &str,
    official_pubkey_hex: &str,
) -> Result<(), String> {
    let is_official = crate::services::settings_service::is_official_addon_source_url(&entry.source_url);
    let raw_sig = entry.bundle_sig_url.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (raw_sig, verify_pubkey) = if is_official {
        let sig = raw_sig.ok_or_else(|| {
            format!(
                "Official add-on '{}' is missing required Ed25519 signature (bundle_sig_url)",
                entry.name
            )
        })?;
        (sig, official_pubkey_hex.trim())
    } else {
        let Some(sig) = raw_sig else {
            if entry.bundle_pubkey_hex.as_deref().map(str::trim).is_some_and(|s| !s.is_empty()) {
                return Err(format!(
                    "Third-party add-on '{}' specifies bundle_pubkey_hex without bundle_sig_url",
                    entry.name
                ));
            }
            return Ok(());
        };
        let pk = entry
            .bundle_pubkey_hex
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                format!(
                    "Third-party add-on '{}' specifies bundle_sig_url without bundle_pubkey_hex",
                    entry.name
                )
            })?;
        if pk.len() != 64 || !pk.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!(
                "Third-party add-on '{}' has invalid 64-hex bundle_pubkey_hex",
                entry.name
            ));
        }
        (sig, pk)
    };
    let sig_url = resolve_bundle_url(app_root, &entry.source_url, raw_sig);
    if sig_url.starts_with("https://") {
        security::validate_https_url(&sig_url)?;
    } else if let Some(rest) = sig_url.strip_prefix("file://") {
        if rest.contains("..") || security::is_unc_or_device_path(rest) {
            return Err("Blocked unsafe local add-on signature path".into());
        }
    } else {
        return Err("Add-on signature URL must use https:// or local file://".into());
    }
    if !entry.source_url.trim().is_empty() {
        let eff_src = catalog_service::resolve_source_url(app_root, &entry.source_url);
        security::enforce_origin_isolation(&eff_src, &sig_url)?;
    }
    let sig_bytes = instance_service::read_url_bytes_capped(&sig_url, "15", 64 * 1024)
        .map_err(|e| format!("Failed to fetch add-on Ed25519 signature for '{}': {e}", entry.name))?;
    let sig_text = String::from_utf8_lossy(&sig_bytes);
    security::verify_ed25519_release_sig(verify_pubkey, &entry.version, expected_sha, &sig_text)
        .map_err(|e| format!("Add-on '{}' signature verification failed: {e}", entry.name))
}

/// Downloads `.imugi-addon.zip`, verifies mandatory SHA-256 + optional Ed25519 signature + inner worker SHA-256, and installs into `addons/<id>/`.
pub fn install_or_update_addon(
    app_root: &Path,
    entry: &AddonManifest,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<AddonManifest, String> {
    validate_addon_id(&entry.id)?;
    validate_addon_exe_rel(&entry.exe_rel)?;
    if entry.has_worker_exe() {
        security::validate_sha256_hex(&entry.exe_sha256)
            .map_err(|_| format!("Add-on '{}' is missing a valid 64-hex exe_sha256", entry.name))?;
    }
    let _mut_guard = begin_addon_mutation(&entry.id)?;
    let _io_guard = acquire_io_op_guard();
    security::validate_sha256_hex(&entry.bundle_sha256)
        .map_err(|_| format!("Add-on '{}' is missing a valid 64-hex bundle SHA-256", entry.name))?;
    let expected_sha = entry.bundle_sha256.trim();
    let dl_url = resolve_bundle_url(app_root, &entry.source_url, &entry.bundle_url);
    if dl_url.starts_with("https://") {
        security::validate_https_url(&dl_url)?;
    } else if let Some(rest) = dl_url.strip_prefix("file://") {
        if rest.contains("..") || security::is_unc_or_device_path(rest) {
            return Err("Blocked unsafe local add-on bundle path".into());
        }
        if !rest.to_ascii_lowercase().ends_with(".zip") {
            return Err("Local add-on bundle must be a .imugi-addon.zip file".into());
        }
    } else {
        return Err("Add-on bundle URL must use https:// or local file://".into());
    }
    if !entry.source_url.trim().is_empty() {
        let eff_src = catalog_service::resolve_source_url(app_root, &entry.source_url);
        security::enforce_origin_isolation(&eff_src, &dl_url)?;
    }
    verify_addon_bundle_sig_with_pubkey(
        app_root,
        entry,
        expected_sha,
        crate::services::settings_service::OFFICIAL_RELEASE_PUBKEY_HEX,
    )?;

    on_progress(0.10, &format!("Downloading {} v{}...", entry.name, entry.version));
    let aname = entry.name.clone();
    let aver = entry.version.clone();
    let bytes = instance_service::read_url_bytes_with_progress(&dl_url, "60", &mut |dl| {
        let pct = (dl * 100.0).round() as u32;
        on_progress(0.10 + dl * 0.58, &format!("Downloading {aname} v{aver} ({pct}%)..."));
    })?;
    if bytes.is_empty() || bytes.len() > 128 * 1024 * 1024 {
        return Err(format!("Downloaded add-on bundle size invalid ({} bytes)", bytes.len()));
    }

    on_progress(0.74, "Verifying .imugi-addon.zip SHA-256...");
    let actual_sha = backup_service::sha256_hex(&bytes);
    if !actual_sha.eq_ignore_ascii_case(expected_sha) {
        return Err(format!("SHA-256 mismatch for '{}' (expected {expected_sha}, got {actual_sha})", entry.name));
    }

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_root = addons_root(app_root).join(format!(".staging_{}_{}_{}", entry.id, std::process::id(), stamp));
    let _ = fs::remove_dir_all(&tmp_root);
    fs::create_dir_all(&tmp_root).map_err(|e| e.to_string())?;
    let tmp_zip = tmp_root.join("bundle.imugi-addon.zip");
    let stage_dir = tmp_root.join("extracted");
    fs::write(&tmp_zip, &bytes).map_err(|e| e.to_string())?;

    on_progress(0.86, "Extracting & verifying add-on contents...");
    let res = security::safe_unzip_addon_bundle(&tmp_zip, &stage_dir)
        .and_then(|_| finalize_staged_addon(app_root, &stage_dir, Some(entry), &actual_sha));
    let _ = fs::remove_dir_all(&tmp_root);
    let saved = res?;
    on_progress(0.98, &format!("Installed {} v{}", saved.name, saved.version));
    Ok(saved)
}

/// Imports a local `.imugi-addon.zip` archive directly into `addons/<id>/`.
pub fn import_local_addon_zip(
    app_root: &Path,
    zip_path: &Path,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<AddonManifest, String> {
    if !zip_path.is_file() { return Err(format!("Add-on file not found: {}", zip_path.display())); }
    let _io_guard = acquire_io_op_guard();
    on_progress(0.25, "Hashing local .imugi-addon.zip...");
    let zip_sha = backup_service::file_sha256_hex(zip_path)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_root = addons_root(app_root).join(format!(".staging_local_import_{}_{}", std::process::id(), stamp));
    let _ = fs::remove_dir_all(&tmp_root);
    fs::create_dir_all(&tmp_root).map_err(|e| e.to_string())?;
    let stage_dir = tmp_root.join("extracted");

    on_progress(0.65, "Extracting & validating add-on archive...");
    let res = security::safe_unzip_addon_bundle(zip_path, &stage_dir)
        .and_then(|_| finalize_staged_addon(app_root, &stage_dir, None, &zip_sha));
    let _ = fs::remove_dir_all(&tmp_root);
    let saved = res?;
    on_progress(1.0, &format!("Imported {} v{}", saved.name, saved.version));
    Ok(saved)
}

pub fn uninstall_addon(app_root: &Path, id: &str) -> Result<(), String> {
    validate_addon_id(id)?;
    let _mut_guard = begin_addon_mutation(id)?;
    let _io_guard = acquire_io_op_guard();
    let dir = addon_dir(app_root, id);
    if dir.exists() { fs::remove_dir_all(&dir).map_err(|e| format!("Failed to remove add-on '{id}': {e}"))?; }
    Ok(())
}

pub fn workspace_dir(app_root: &Path, inst: &GameInstance) -> PathBuf {
    let safe_id: String = inst
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' })
        .collect();
    let slug = if safe_id.is_empty() { "default" } else { safe_id.as_str() };
    app_root.join("workspaces").join(slug)
}

pub fn ensure_workspace_dir(app_root: &Path, inst: &GameInstance) -> Result<PathBuf, String> {
    let ws = workspace_dir(app_root, inst);
    for sub in ["origin", "delta", "master", "out"] {
        fs::create_dir_all(ws.join(sub))
            .map_err(|e| format!("Failed to create workspace folder '{}': {e}", ws.join(sub).display()))?;
    }
    Ok(ws)
}

pub fn export_workspace_zip(app_root: &Path, inst: &GameInstance, dst_zip: &Path) -> Result<PathBuf, String> {
    let ws = ensure_workspace_dir(app_root, inst)?;
    security::safe_zip_dir(&ws, dst_zip)?;
    Ok(dst_zip.to_path_buf())
}

pub fn import_workspace_zip(app_root: &Path, inst: &GameInstance, src_zip: &Path) -> Result<PathBuf, String> {
    let ws = ensure_workspace_dir(app_root, inst)?;
    let parent = ws.parent().unwrap_or(app_root);
    let slug = ws.file_name().and_then(|n| n.to_str()).unwrap_or("default");
    let stage = parent.join(format!(".staging_ws_{slug}"));
    if stage.exists() { let _ = fs::remove_dir_all(&stage); }
    if let Err(e) = security::safe_unzip_allowlisted(src_zip, &stage) {
        let _ = fs::remove_dir_all(&stage);
        return Err(e);
    }
    for sub in ["origin", "delta", "master", "out"] {
        let _ = fs::create_dir_all(stage.join(sub));
    }
    let old_ws = parent.join(format!(".old_ws_{slug}"));
    if old_ws.exists() { let _ = fs::remove_dir_all(&old_ws); }
    if ws.exists() {
        if let Err(e) = fs::rename(&ws, &old_ws) {
            let _ = fs::remove_dir_all(&stage);
            return Err(format!("Failed preparing workspace swap: {e}"));
        }
    }
    if let Err(e) = fs::rename(&stage, &ws) {
        if old_ws.exists() { let _ = fs::rename(&old_ws, &ws); }
        let _ = fs::remove_dir_all(&stage);
        return Err(format!("Failed activating imported workspace: {e}"));
    }
    if old_ws.exists() { let _ = fs::remove_dir_all(&old_ws); }
    Ok(ws)
}

pub fn load_workspace_inputs(app_root: &Path, inst: &GameInstance) -> std::collections::BTreeMap<String, String> {
    let p = workspace_dir(app_root, inst).join("addon_inputs.json");
    fs::read_to_string(&p)
        .ok()
        .and_then(|raw| serde_json::from_str(crate::services::version_probe::strip_utf8_bom(&raw)).ok())
        .unwrap_or_default()
}

pub fn save_workspace_inputs(
    app_root: &Path,
    inst: &GameInstance,
    values: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let ws = ensure_workspace_dir(app_root, inst)?;
    let body = serde_json::to_string_pretty(values).map_err(|e| e.to_string())?;
    backup_service::atomic_write_bytes(&ws.join("addon_inputs.json"), body.as_bytes())
}

pub fn expand_action_args(
    app_root: &Path,
    inst: &GameInstance,
    addon_inputs: &[AddonInput],
    raw_args: &[String],
) -> Result<Vec<String>, String> {
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let ws_dir = ensure_workspace_dir(app_root, inst)?;
    let saved_inputs = load_workspace_inputs(app_root, inst);
    let game_dir = inst.saved_game_dir().filter(|p| p.is_dir()).or_else(|| inst.auto_detect_game_dir());
    let game_exe_path = inst.resolve_game_exe(game_dir.as_deref());
    let origin_path = ws_dir.join("origin").join("origin.json");
    let (lang, rel_master, _) = inst.effective_language_spec(None);
    let ws_master = ws_dir.join("master").join("translation_master.json");
    let master_path = if ws_master.is_file() {
        ws_master
    } else {
        let pkgs = package_store::load_all_packages(app_root);
        package_store::resolve_selected_pack(app_root, inst, &pkgs)
            .and_then(|p| p.master_abs)
            .filter(|p| p.is_file())
            .unwrap_or_else(|| {
                let legacy = instance::resolve_app_path(&inst_root, &rel_master);
                if legacy.is_file() { legacy } else { ws_master }
            })
    };
    let delta_path = ws_dir.join("delta").join("delta_queue.jsonl");
    let out_zip = ws_dir.join("out").join(format!("{}-{}-override.imugi.zip", inst.id, lang));
    let self_exe = std::env::current_exe().unwrap_or_else(|_| app_root.join("imugi-hub.exe"));

    let mut out = Vec::with_capacity(raw_args.len());
    for raw in raw_args {
        if raw.contains("{game_dir}") && game_dir.is_none() {
            return Err(format!("Game folder not configured for '{}'", inst.display_name));
        }
        let gd_str = game_dir.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let ge_str = game_exe_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let mut expanded = raw
            .replace("{game_dir}", &gd_str)
            .replace("{game_exe_path}", &ge_str)
            .replace("{instance_id}", &inst.id)
            .replace("{instance_root}", &inst_root.display().to_string())
            .replace("{workspace_dir}", &ws_dir.display().to_string())
            .replace("{source_lang}", &inst.source_lang)
            .replace("{target_lang}", &lang)
            .replace("{server}", &inst.effective_server())
            .replace("{game_exe}", &inst.executable_name)
            .replace("{origin_path}", &origin_path.display().to_string())
            .replace("{master_path}", &master_path.display().to_string())
            .replace("{delta_path}", &delta_path.display().to_string())
            .replace("{out_zip}", &out_zip.display().to_string())
            .replace("{author}", if inst.author.trim().is_empty() { "Community" } else { inst.author.trim() })
            .replace("{imugi_hub_exe}", &self_exe.display().to_string())
            .replace("{imugi_tools_exe}", &self_exe.display().to_string());
        for inp in addon_inputs {
            let token = format!("{{input:{}}}", inp.id);
            if expanded.contains(&token) {
                let val = saved_inputs
                    .get(&inp.id)
                    .map(String::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(inp.default.as_str());
                if val.contains(['\0', '\r', '\n']) || val.contains("..") {
                    return Err(format!("Blocked unsafe value in add-on input '{}'", inp.id));
                }
                expanded = expanded.replace(&token, val);
            }
        }
        out.push(expanded);
    }
    Ok(out)
}

fn summarize_json_value(v: &serde_json::Value, addon_name: &str, action_label: &str) -> Option<String> {
    if let Some(s) = v.get("summary").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        return Some(s.to_string());
    }
    if v.get("event").and_then(|e| e.as_str()) == Some("done") {
        let n = v.get("unique_strings").or_else(|| v.get("strings")).and_then(|x| x.as_u64());
        let out_p = v.get("out").and_then(|x| x.as_str()).unwrap_or("");
        return Some(match n {
            Some(cnt) => format!("{addon_name}: {action_label} ({cnt} strings -> {out_p})"),
            None => format!("{addon_name}: {action_label} complete"),
        });
    }
    if let Some(eng) = v.get("engine").and_then(|x| x.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
        let drv = v.get("recommended_driver").or_else(|| v.get("driver")).and_then(|x| x.as_str()).unwrap_or("");
        let ver = v.get("build_version").or_else(|| v.get("game_version")).or_else(|| v.get("version")).and_then(|x| x.as_str()).unwrap_or("");
        let mut s = if drv.is_empty() { format!("Engine: {eng}") } else { format!("Engine: {eng} ({drv})") };
        if !ver.is_empty() && ver != "-" { s.push_str(&format!(" · Build {ver}")); }
        return Some(s);
    }
    None
}

/// Converts streamed NDJSON or pretty-printed multi-line JSON worker stdout into a clean 1-line summary.
pub fn summarize_addon_stdout(raw_lines: &[String], addon_name: &str, action_label: &str) -> String {
    let mut last_summary = String::new();
    for line in raw_lines {
        let t = line.trim();
        if t.is_empty() { continue; }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
            if v.get("event").and_then(|e| e.as_str()) == Some("progress") { continue; }
            if let Some(s) = summarize_json_value(&v, addon_name, action_label) {
                last_summary = s;
            }
        }
    }
    if !last_summary.is_empty() { return last_summary; }
    let full = raw_lines.join("\n");
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(full.trim()) {
        if let Some(s) = summarize_json_value(&v, addon_name, action_label) { return s; }
        return format!("{addon_name}: {action_label} completed");
    }
    for line in raw_lines.iter().rev() {
        let t = line.trim();
        if !t.is_empty() && !matches!(t, "{" | "}" | "[" | "]" | "}," | "],") {
            return t.to_string();
        }
    }
    format!("{addon_name}: {action_label} completed")
}

#[cfg(all(windows, test))]
mod win_job {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::ptr::{null, null_mut};

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: u32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

    #[repr(C)]
    #[allow(dead_code)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[allow(dead_code)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[allow(dead_code)]
    pub(super) struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> isize;
        fn SetInformationJobObject(
            h_job: isize,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn CloseHandle(h_object: isize) -> i32;
    }

    pub(super) struct WinJobGuard(isize);

    impl Drop for WinJobGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe { CloseHandle(self.0); }
            }
        }
    }

    pub(super) fn create_kill_on_close_job() -> Option<WinJobGuard> {
        let h_job = unsafe { CreateJobObjectW(null_mut(), null()) };
        if h_job == 0 {
            return None;
        }
        let guard = WinJobGuard(h_job);
        let mut info: JobObjectExtendedLimitInformation = unsafe { zeroed() };
        info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            SetInformationJobObject(
                h_job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                size_of::<JobObjectExtendedLimitInformation>() as u32,
            )
        };
        if ok == 0 {
            return None;
        }
        Some(guard)
    }
}

const MAX_ADDON_STDOUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_ADDON_STDERR_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddonCommandOutput {
    pub status_code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddonProbeInfo {
    pub game_version: Option<String>,
    pub stream_version: Option<String>,
    pub build_time: Option<String>,
    pub package_versions: std::collections::BTreeMap<String, String>,
}

/// Verifies an installed add-on's binary (`validate_launcher_exe` + SHA-256 pin), acquires an
/// active-use `AddonExecGuard`, and executes it inside the Windows AppContainer sandbox with
/// strictly scoped `ro_paths` / `rw_paths` and `work_dir = addons/<id>/`.
/// Returns raw exit code, non-progress stdout, and stderr without discarding stdout on non-zero exit.
pub fn run_addon_command_sandboxed_raw(
    app_root: &Path,
    addon: &AddonManifest,
    args: &[String],
    extra_envs: &[(&str, String)],
    ro_paths: &[PathBuf],
    rw_paths: &[PathBuf],
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<AddonCommandOutput, String> {
    let _exec_guard = acquire_addon_exec_guard(&addon.id)?;
    let exe = addon_exe_path(app_root, addon)?
        .ok_or_else(|| format!("Add-on '{}' has no executable worker configured", addon.name))?;
    if !exe.is_file() {
        return Err(format!("Add-on worker missing: {}. Re-install from Add-ons source.", exe.display()));
    }
    security::validate_launcher_exe(&exe)?;
    let expected_sha = addon.exe_sha256.trim();
    if expected_sha.len() != 64 || !expected_sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("Blocked '{}': missing verified exe_sha256 in addon.json. Re-install add-on.", addon.name));
    }
    let cur_sha = backup_service::file_sha256_hex(&exe)?;
    if !cur_sha.eq_ignore_ascii_case(expected_sha) {
        return Err(format!("Worker binary '{}' failed integrity check. Re-install add-on.", addon.name));
    }

    let work_dir = addon_dir(app_root, &addon.id);
    let mut scoped_ro: Vec<PathBuf> = Vec::with_capacity(ro_paths.len() + 1);
    scoped_ro.push(work_dir.clone());
    for p in ro_paths {
        if !scoped_ro.iter().any(|x| x == p) {
            scoped_ro.push(p.clone());
        }
    }
    let app_root_str = app_root.display().to_string();
    let mut env_pairs: Vec<(&str, &str)> = Vec::with_capacity(extra_envs.len() + 1);
    env_pairs.push(("IMUGI_DATA_DIR", app_root_str.as_str()));
    for (k, v) in extra_envs {
        env_pairs.push((*k, v.as_str()));
    }

    let cfg = crate::services::sandbox_win::SandboxedSpawnConfig {
        exe_path: &exe,
        expected_sha256: expected_sha,
        args,
        work_dir: &work_dir,
        envs: &env_pairs,
        ro_paths: &scoped_ro,
        rw_paths,
        max_stdout_bytes: MAX_ADDON_STDOUT_BYTES,
        max_stderr_bytes: MAX_ADDON_STDERR_BYTES,
    };

    let mut raw_stdout: Vec<String> = Vec::new();
    let mut stdout_bytes = 0usize;
    let out = crate::services::sandbox_win::run_sandboxed_process(&cfg, |line| {
        let t = line.trim();
        if t.is_empty() {
            return;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(t) {
            if v.get("event").and_then(|e| e.as_str()) == Some("progress") {
                let pct = v.get("pct").and_then(|p| p.as_f64()).unwrap_or(0.5) as f32;
                let msg = v.get("message").or_else(|| v.get("msg")).and_then(|m| m.as_str()).unwrap_or("Working...");
                on_progress(pct.clamp(0.05, 0.98), msg);
                return;
            }
        }
        if stdout_bytes.saturating_add(line.len()) <= MAX_ADDON_STDOUT_BYTES {
            stdout_bytes += line.len();
            raw_stdout.push(line.to_string());
        }
    })?;
    crate::services::settings_service::trim_working_set_memory();
    Ok(AddonCommandOutput {
        status_code: out.status_code,
        stdout: raw_stdout.join("\n"),
        stderr: out.stderr,
    })
}

fn is_audit_blocking_json_output(args: &[String], out: &AddonCommandOutput) -> bool {
    if out.status_code != 1 {
        return false;
    }
    if !args.first().is_some_and(|a| a.eq_ignore_ascii_case("audit")) {
        return false;
    }
    let trimmed = out.stdout.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.lines().any(|ln| {
        let t = ln.trim();
        t.starts_with('{') && serde_json::from_str::<serde_json::Value>(t).is_ok()
    }) || serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
}

/// Verifies an installed add-on's binary (`validate_launcher_exe` + SHA-256 pin), acquires an
/// active-use `AddonExecGuard`, and executes it inside the Windows AppContainer sandbox with
/// strictly scoped `ro_paths` / `rw_paths` and `work_dir = addons/<id>/`.
/// Streams NDJSON progress events to `on_progress` and returns non-progress stdout lines joined by `\n`.
/// Preserves JSON stdout when `audit` exits with code 1 (blocking QA issues found).
pub fn run_addon_command_sandboxed(
    app_root: &Path,
    addon: &AddonManifest,
    args: &[String],
    extra_envs: &[(&str, String)],
    ro_paths: &[PathBuf],
    rw_paths: &[PathBuf],
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<String, String> {
    let out = run_addon_command_sandboxed_raw(app_root, addon, args, extra_envs, ro_paths, rw_paths, on_progress)?;
    if out.status_code != 0 {
        if is_audit_blocking_json_output(args, &out) {
            return Ok(out.stdout);
        }
        let msg = out.stderr.trim();
        return Err(if msg.is_empty() {
            format!("{} failed (exit {})", addon.name, out.status_code)
        } else {
            msg.to_string()
        });
    }
    Ok(out.stdout)
}

#[allow(clippy::too_many_arguments)]
/// Verifies an installed add-on's binary (`validate_launcher_exe` + SHA-256 pin) and runs it in the AppContainer sandbox.
fn run_verified_addon_binary(
    app_root: &Path,
    addon: &AddonManifest,
    args: &[String],
    extra_envs: &[(&str, String)],
    ro_paths: &[PathBuf],
    rw_paths: &[PathBuf],
    action_label: &str,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<String, String> {
    on_progress(0.10, &format!("{}: {}...", addon.name, action_label));
    let joined = run_addon_command_sandboxed(app_root, addon, args, extra_envs, ro_paths, rw_paths, on_progress)?;
    on_progress(1.0, "Done");
    let raw_stdout: Vec<String> = joined.lines().map(ToString::to_string).collect();
    Ok(summarize_addon_stdout(&raw_stdout, &addon.name, action_label))
}

/// Runs a verified headless Add-on worker action directly inside the AppContainer sandbox (zero shell, streams NDJSON progress).
pub fn run_addon_action(
    app_root: &Path,
    addon: &AddonManifest,
    action: &AddonAction,
    inst: &GameInstance,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<String, String> {
    let args = expand_action_args(app_root, inst, &addon.inputs, &action.args)?;
    let gdir = inst.saved_game_dir().filter(|p| p.is_dir()).or_else(|| inst.auto_detect_game_dir());
    // Guard live game directory against reading half-updated files while Game or Official Launcher is active
    if action.args.iter().any(|a| a.contains("{game_dir}")) {
        let game_exe_path = inst.resolve_game_exe(gdir.as_deref());
        backup_service::assert_instance_processes_closed(
            &inst.tracked_game_exe_name(),
            game_exe_path.as_deref(),
            &inst.tracked_launcher_exe_name(),
            inst.saved_launcher_exe().as_deref(),
        )?;
    }
    let mut ro_paths: Vec<PathBuf> = Vec::new();
    let mut rw_paths: Vec<PathBuf> = Vec::new();
    if let Some(ref gd) = gdir {
        if action.args.iter().any(|a| a.contains("{game_dir}") || a.contains("{game_exe_path}")) {
            ro_paths.push(gd.clone());
        }
    }
    if args.iter().any(|a| a == "--imugi-hub") {
        if let Ok(cur_exe) = std::env::current_exe() {
            if let Some(parent) = cur_exe.parent() {
                ro_paths.push(parent.to_path_buf());
            }
        }
    }
    let ws_dir = workspace_dir(app_root, inst);
    if !action.id.eq_ignore_ascii_case("probe") {
        rw_paths.push(ws_dir);
    }
    run_verified_addon_binary(app_root, addon, &args, &[], &ro_paths, &rw_paths, &action.label, on_progress)
}

struct StagingCleanupGuard {
    paths: Vec<PathBuf>,
}
impl Drop for StagingCleanupGuard {
    fn drop(&mut self) {
        for p in &self.paths {
            if p.is_dir() { let _ = fs::remove_dir_all(p); }
            else if p.is_file() { let _ = fs::remove_file(p); }
        }
    }
}

/// Ensures the required external patcher add-on (`addon_id`) is installed.
/// Returns `(manifest, newly_installed)`:
/// - Already installed -> returns immediately (0 ms, 100% offline-safe).
/// - Missing -> fetches `addon_sources`, locates `addon_id`, and installs via `install_or_update_addon`
///   (preserving HTTPS/local-file validation + outer `bundle_sha256` + inner `exe_sha256` pinning).
pub fn ensure_patcher_addon_installed(
    app_root: &Path,
    addon_sources: &[String],
    addon_id: &str,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<(AddonManifest, bool), String> {
    let want = addon_id.trim();
    if want.is_empty() {
        return Err("No patcher_addon id configured".into());
    }
    if let Some(existing) = load_installed_addons(app_root)
        .into_iter()
        .find(|a| a.id.eq_ignore_ascii_case(want))
    {
        return Ok((existing, false));
    }
    on_progress(0.05, &format!("Installing patcher add-on '{want}'..."));
    let (found, errs) = fetch_addon_sources(app_root, addon_sources);
    let entry = found
        .into_iter()
        .find(|a| a.id.eq_ignore_ascii_case(want))
        .ok_or_else(|| {
            if errs.is_empty() {
                format!(
                    "Required patcher add-on '{want}' could not be downloaded (not found in configured Add-on sources — check Settings > Add-ons)"
                )
            } else {
                format!(
                    "Required patcher add-on '{want}' could not be downloaded (check internet connection or install in Settings > Add-ons): {}",
                    errs.join(" | ")
                )
            }
        })?;
    let installed = install_or_update_addon(app_root, &entry, on_progress)?;
    Ok((installed, true))
}

/// Parses an add-on `probe` JSON stdout payload into structured version/build metadata.
pub fn parse_addon_probe_json(raw: &str) -> Option<AddonProbeInfo> {
    let clean = crate::services::version_probe::strip_utf8_bom(raw).trim();
    let val: serde_json::Value = serde_json::from_str(clean).ok()?;
    let pick_ver = |key: &str| -> Option<String> {
        val.get(key)
            .and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())))
            .map(|s| s.trim().to_string())
            .filter(|v| crate::services::launcher_service::is_valid_version_tag(v))
    };
    let game_version = pick_ver("game_version").or_else(|| pick_ver("build_version"));
    let stream_version = pick_ver("stream_version").or_else(|| game_version.clone());
    let build_time = val
        .get("build_time")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let mut package_versions = std::collections::BTreeMap::new();
    if let Some(obj) = val.get("package_versions").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            if let Some(s) = v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string())) {
                let t = s.trim();
                if crate::services::launcher_service::is_valid_version_tag(t) {
                    package_versions.insert(k.clone(), t.to_string());
                }
            }
        }
    }
    if game_version.is_none() && stream_version.is_none() && package_versions.is_empty() {
        return None;
    }
    Some(AddonProbeInfo {
        game_version,
        stream_version,
        build_time,
        package_versions,
    })
}

/// Runs the installed `patcher_addon`'s lightweight `probe` subcommand (if installed & SHA-256 verified)
/// inside the Windows AppContainer sandbox to read extended engine version/stream/build-time metadata.
pub fn probe_addon_game_version_ext(app_root: &Path, inst: &GameInstance, game_dir: &Path) -> Option<AddonProbeInfo> {
    let addon_id = inst.patcher_addon.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let addon = load_installed_addons(app_root)
        .into_iter()
        .find(|a| a.id.eq_ignore_ascii_case(addon_id))?;
    let args = vec![
        "probe".to_string(),
        "--game-dir".to_string(),
        game_dir.display().to_string(),
    ];
    let mut extra_envs: Vec<(&str, String)> = Vec::new();
    let dname = inst.data_dir_name.trim();
    if !dname.is_empty() {
        extra_envs.push(("IMUGI_DATA_DIR_NAME", dname.to_string()));
    }
    let ro_paths = vec![game_dir.to_path_buf()];
    let raw = run_addon_command_sandboxed(app_root, &addon, &args, &extra_envs, &ro_paths, &[], &mut |_, _| {}).ok()?;
    parse_addon_probe_json(&raw)
}

/// Runs the installed `patcher_addon`'s lightweight `probe` subcommand (if installed & SHA-256 verified)
/// inside the Windows AppContainer sandbox to read the engine's live `game_version`.
pub fn probe_addon_game_version(app_root: &Path, inst: &GameInstance, game_dir: &Path) -> Option<String> {
    probe_addon_game_version_ext(app_root, inst, game_dir).and_then(|p| p.game_version)
}

#[derive(Serialize, Deserialize)]
struct BuildCacheManifest {
    files: Vec<(String, String)>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct CacheSourceFingerprint {
    rel_path: String,
    orig_len: u64,
    orig_sha256: String,
}

#[derive(Serialize, Deserialize, Default)]
struct BuildCacheMeta {
    sources: Vec<CacheSourceFingerprint>,
}

const BUILD_CACHE_META_FILE: &str = ".cache_meta.json";

fn is_cacheable_ver_tag(ver_tag: &str) -> bool {
    let t = ver_tag.trim();
    !t.is_empty()
        && !t.eq_ignore_ascii_case("addon")
        && !t.eq_ignore_ascii_case("1.0")
        && t != "-"
        && t != "?"
        && !t.eq_ignore_ascii_case("unknown")
        && !t.eq_ignore_ascii_case("generic")
}

fn collect_relative_files(root: &Path, cur: &Path, out: &mut Vec<String>) -> Result<(), String> {
    if backup_service::is_symlink_or_reparse(cur) {
        return Err(format!("Blocked symlink/junction directory: {}", cur.display()));
    }
    for ent in fs::read_dir(cur).map_err(|e| e.to_string())?.flatten() {
        let p = ent.path();
        if backup_service::is_symlink_or_reparse(&p) {
            return Err(format!("Blocked symlink/junction entry: {}", p.display()));
        }
        if p.is_dir() {
            collect_relative_files(root, &p, out)?;
        } else if p.is_file() {
            let rel = p.strip_prefix(root).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            if !rel.eq_ignore_ascii_case("cache_manifest.json")
                && !rel.eq_ignore_ascii_case(BUILD_CACHE_META_FILE)
            {
                out.push(rel);
            }
        }
    }
    Ok(())
}

fn fingerprint_fonts_dir(pack_dir: &Path) -> String {
    let mut records = Vec::new();
    for fonts_root in [pack_dir.join("pack").join("fonts"), pack_dir.join("fonts")] {
        if !fonts_root.is_dir() || backup_service::is_symlink_or_reparse(&fonts_root) {
            continue;
        }
        let Ok(rd) = fs::read_dir(&fonts_root) else { continue; };
        for ent in rd.flatten() {
            let p = ent.path();
            if backup_service::is_symlink_or_reparse(&p) || !p.is_file() {
                continue;
            }
            let Ok(meta) = fs::metadata(&p) else { continue; };
            let rel = p
                .strip_prefix(pack_dir)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| ent.file_name().to_string_lossy().into_owned());
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            records.push(format!("{rel}:{}:{mtime}", meta.len()));
        }
    }
    if records.is_empty() {
        return "-".into();
    }
    records.sort();
    backup_service::sha256_hex(records.join("|").as_bytes())
}

fn compute_build_cache_key(
    ver_tag: &str,
    master_path: Option<&Path>,
    pack_dir: &Path,
    inst: &GameInstance,
    addon: &AddonManifest,
    lang_code: &str,
) -> String {
    let master_sha = master_path
        .and_then(|p| backup_service::file_sha256_hex(p).ok())
        .unwrap_or_else(|| "-".into());
    let pack_mf_sha = backup_service::file_sha256_hex(&pack_dir.join("pack").join("pack_manifest.json"))
        .or_else(|_| backup_service::file_sha256_hex(&pack_dir.join("pack_manifest.json")))
        .unwrap_or_else(|_| "-".into());
    let tex_sha = backup_service::file_sha256_hex(&pack_dir.join("pack").join("textures.json"))
        .or_else(|_| backup_service::file_sha256_hex(&pack_dir.join("textures.json")))
        .unwrap_or_else(|_| "-".into());
    let fonts_fp = fingerprint_fonts_dir(pack_dir);
    let cfg_s = serde_json::to_string(&inst.driver_config).unwrap_or_default();
    let material = format!(
        "{ver_tag}|{master_sha}|{pack_mf_sha}|{tex_sha}|{fonts_fp}|{cfg_s}|{}|{}|{lang_code}",
        addon.version, addon.exe_sha256
    );
    backup_service::sha256_hex(material.as_bytes())
}

fn try_restore_build_cache(cache_dir: &Path, staging_dir: &Path, game_dir: &Path) -> bool {
    if backup_service::is_symlink_or_reparse(cache_dir) || backup_service::is_symlink_or_reparse(staging_dir) {
        return false;
    }
    let Ok(raw) = fs::read_to_string(cache_dir.join("cache_manifest.json")) else {
        return false;
    };
    let Ok(mf) = serde_json::from_str::<BuildCacheManifest>(raw.trim_start_matches('\u{feff}')) else {
        return false;
    };
    if mf.files.is_empty() {
        return false;
    }
    // Verify live source game file fingerprints recorded in .cache_meta.json before trusting cache.
    let Ok(meta_raw) = fs::read_to_string(cache_dir.join(BUILD_CACHE_META_FILE)) else {
        return false;
    };
    let Ok(meta) = serde_json::from_str::<BuildCacheMeta>(meta_raw.trim_start_matches('\u{feff}')) else {
        return false;
    };
    if meta.sources.len() != mf.files.len() {
        return false;
    }
    for fp in &meta.sources {
        let Ok(live) = backup_service::safe_child_path(game_dir, &fp.rel_path) else { return false; };
        if backup_service::reject_symlink_or_reparse_in_tree(game_dir, &live).is_err() {
            return false;
        }
        if fp.orig_sha256 == backup_service::DROPIN_SENTINEL {
            if live.exists() {
                return false;
            }
        } else {
            let Ok(live_meta) = fs::metadata(&live) else { return false; };
            if !live_meta.is_file() || live_meta.len() != fp.orig_len {
                return false;
            }
            let Ok(live_sha) = backup_service::file_sha256_hex(&live) else { return false; };
            if !live_sha.eq_ignore_ascii_case(&fp.orig_sha256) {
                return false;
            }
        }
    }

    let mut verified: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(mf.files.len());
    for (rel, expected_sha) in &mf.files {
        let Ok(src) = backup_service::safe_child_path(cache_dir, rel) else { return false; };
        if !src.is_file() || backup_service::reject_symlink_or_reparse_in_tree(cache_dir, &src).is_err() {
            return false;
        }
        let Ok(actual_sha) = backup_service::file_sha256_hex(&src) else { return false; };
        if !actual_sha.eq_ignore_ascii_case(expected_sha) {
            return false;
        }
        let Ok(dst) = backup_service::safe_child_path(staging_dir, rel) else { return false; };
        if backup_service::reject_symlink_or_reparse_in_tree(staging_dir, &dst).is_err() {
            return false;
        }
        verified.push((src, dst));
    }
    for (src, dst) in verified {
        if backup_service::atomic_replace_from_file(&src, &dst).is_err() {
            let _ = fs::remove_dir_all(staging_dir);
            let _ = fs::create_dir_all(staging_dir);
            return false;
        }
    }
    true
}

fn save_build_cache(staging_dir: &Path, cache_dir: &Path, game_dir: &Path) {
    let mut rels = Vec::new();
    if collect_relative_files(staging_dir, staging_dir, &mut rels).is_err() || rels.is_empty() {
        return;
    }
    rels.sort();
    let total_rels = rels.len();
    let _ = fs::remove_dir_all(cache_dir);
    if fs::create_dir_all(cache_dir).is_err() {
        return;
    }
    let mut entries = Vec::with_capacity(total_rels);
    let mut sources = Vec::with_capacity(total_rels);
    for rel in rels {
        let Ok(src) = backup_service::safe_child_path(staging_dir, &rel) else { continue; };
        if backup_service::reject_symlink_or_reparse_in_tree(staging_dir, &src).is_err() { continue; }
        let Ok(sha) = backup_service::file_sha256_hex(&src) else { continue; };
        let Ok(dst) = backup_service::safe_child_path(cache_dir, &rel) else { continue; };
        if backup_service::reject_symlink_or_reparse_in_tree(cache_dir, &dst).is_err() { continue; }
        let Ok(live) = backup_service::safe_child_path(game_dir, &rel) else { continue; };
        if backup_service::reject_symlink_or_reparse_in_tree(game_dir, &live).is_err() { continue; }
        let fp = if live.is_file() {
            let Ok(orig_len) = fs::metadata(&live).map(|m| m.len()) else { continue; };
            let Ok(orig_sha256) = backup_service::file_sha256_hex(&live) else { continue; };
            CacheSourceFingerprint { rel_path: rel.clone(), orig_len, orig_sha256 }
        } else {
            CacheSourceFingerprint {
                rel_path: rel.clone(),
                orig_len: 0,
                orig_sha256: backup_service::DROPIN_SENTINEL.into(),
            }
        };
        if backup_service::atomic_replace_from_file(&src, &dst).is_ok() {
            entries.push((rel, sha));
            sources.push(fp);
        }
    }
    if !entries.is_empty() && entries.len() == total_rels && entries.len() == sources.len() {
        if let (Ok(mf_json), Ok(meta_json)) = (
            serde_json::to_string_pretty(&BuildCacheManifest { files: entries }),
            serde_json::to_string_pretty(&BuildCacheMeta { sources }),
        ) {
            let meta_ok = backup_service::atomic_write_bytes(&cache_dir.join(BUILD_CACHE_META_FILE), meta_json.as_bytes()).is_ok();
            let mf_ok = backup_service::atomic_write_bytes(&cache_dir.join("cache_manifest.json"), mf_json.as_bytes()).is_ok();
            if !(meta_ok && mf_ok) {
                let _ = fs::remove_dir_all(cache_dir);
            }
        } else {
            let _ = fs::remove_dir_all(cache_dir);
        }
    } else {
        let _ = fs::remove_dir_all(cache_dir);
    }
}

type PreparedBuildArgs = (Vec<String>, Vec<(&'static str, String)>);

#[allow(clippy::too_many_arguments)]
fn prepare_build_patch_args(
    inst: &GameInstance,
    game_dir: &Path,
    pack_dir: &Path,
    out_dir: &Path,
    master_path: Option<&Path>,
    cfg_path: &Path,
    lang_code: &str,
    dry_run: bool,
) -> Result<PreparedBuildArgs, String> {
    let mut args = vec![
        "build-patch".to_string(),
        "--game-dir".into(), game_dir.display().to_string(),
        "--pack-dir".into(), pack_dir.display().to_string(),
        "--out-dir".into(), out_dir.display().to_string(),
        "--lang".into(), lang_code.to_string(),
    ];
    let mut envs = vec![
        ("IMUGI_GAME_DIR", game_dir.display().to_string()),
        ("IMUGI_PACK_DIR", pack_dir.display().to_string()),
        ("IMUGI_OUT_DIR", out_dir.display().to_string()),
        ("IMUGI_LANG", lang_code.to_string()),
    ];
    let dname = inst.data_dir_name.trim();
    if !dname.is_empty() {
        envs.push(("IMUGI_DATA_DIR_NAME", dname.to_string()));
    }
    if let Some(mp) = master_path {
        args.push("--master".into());
        args.push(mp.display().to_string());
        envs.push(("IMUGI_MASTER_PATH", mp.display().to_string()));
    }
    if !inst.driver_config.is_null() {
        let cfg_bytes = serde_json::to_vec_pretty(&inst.driver_config).map_err(|e| e.to_string())?;
        backup_service::atomic_write_bytes(cfg_path, &cfg_bytes)?;
        args.push("--driver-config".into());
        args.push(cfg_path.display().to_string());
        envs.push(("IMUGI_DRIVER_CONFIG", cfg_path.display().to_string()));
    }
    if dry_run {
        args.push("--dry-run".into());
    }
    Ok((args, envs))
}

#[allow(clippy::too_many_arguments)]
/// Pre-flight check invoking `build-patch --dry-run` without modifying live game files.
pub fn dry_run_addon_staged_patch(
    app_root: &Path,
    addon_sources: &[String],
    inst: &GameInstance,
    game_dir: &Path,
    pack_dir: &Path,
    master_path: Option<&Path>,
    lang_code: &str,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<String, String> {
    let addon_id = inst.patcher_addon.as_deref().map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Instance '{}' has no patcher_addon configured", inst.display_name))?;
    let (addon, _) = ensure_patcher_addon_installed(app_root, addon_sources, addon_id, on_progress)?;
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let staging_dir = inst_root.join(format!(".patch_dryrun_{stamp}"));
    let cfg_path = inst_root.join(format!(".patch_dryrun_cfg_{stamp}.json"));
    let _cleanup = StagingCleanupGuard { paths: vec![staging_dir.clone(), cfg_path.clone()] };
    fs::create_dir_all(&staging_dir).map_err(|e| e.to_string())?;
    let (args, envs) = prepare_build_patch_args(inst, game_dir, pack_dir, &staging_dir, master_path, &cfg_path, lang_code, true)?;
    let mut ro_paths = vec![game_dir.to_path_buf(), pack_dir.to_path_buf()];
    if let Some(mp) = master_path {
        if let Some(p) = mp.parent() {
            ro_paths.push(p.to_path_buf());
        }
    }
    if cfg_path.is_file() {
        ro_paths.push(cfg_path.clone());
    }
    let rw_paths = vec![staging_dir.clone()];
    run_verified_addon_binary(app_root, &addon, &args, &envs, &ro_paths, &rw_paths, "Dry-run patch", on_progress)
}

/// Staged Commit External Patcher: ensures an instance's declared `patcher_addon` is installed
/// (auto-downloading with SHA-256 verification if missing), runs it into an isolated staging directory
/// (reusing verified Content-Addressed Build Cache entries when unchanged),
/// then hands staged files to Imugi Hub's allowlist + SHA-256 backup + atomic commit engine.
#[allow(clippy::too_many_arguments)]
pub fn apply_addon_staged_patch(
    app_root: &Path,
    addon_sources: &[String],
    inst: &GameInstance,
    game_dir: &Path,
    pack_dir: &Path,
    master_path: Option<&Path>,
    backup_dir: &Path,
    lang_code: &str,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<usize, String> {
    let addon_id = inst.patcher_addon.as_deref().map(str::trim).filter(|s| !s.is_empty())
        .ok_or_else(|| format!("Instance '{}' has no patcher_addon configured", inst.display_name))?;
    let game_exe_path = inst.resolve_game_exe(Some(game_dir));
    backup_service::assert_instance_processes_closed(
        &inst.tracked_game_exe_name(),
        game_exe_path.as_deref(),
        &inst.tracked_launcher_exe_name(),
        inst.saved_launcher_exe().as_deref(),
    )?;
    let (mut addon, newly_installed) = ensure_patcher_addon_installed(
        app_root,
        addon_sources,
        addon_id,
        &mut |p, msg| on_progress(p * 0.25, msg),
    )?;

    let inst_root = instance::resolve_instance_root(app_root, inst);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let staging_dir = inst_root.join(format!(".patch_staging_{stamp}"));
    let cfg_path = inst_root.join(format!(".patch_staging_cfg_{stamp}.json"));
    let _cleanup = StagingCleanupGuard { paths: vec![staging_dir.clone(), cfg_path.clone()] };
    fs::create_dir_all(&staging_dir).map_err(|e| format!("Failed creating staging dir: {e}"))?;

    let initial_probe = probe_addon_game_version_ext(app_root, inst, game_dir);
    let mut ver_tag = initial_probe
        .as_ref()
        .and_then(|p| p.game_version.clone())
        .unwrap_or_else(|| "addon".into());
    let mut stream_tag = initial_probe
        .as_ref()
        .and_then(|p| p.stream_version.clone())
        .unwrap_or_else(|| ver_tag.clone());
    let mut cache_allowed = is_cacheable_ver_tag(&ver_tag);
    let cache_root = inst_root.join(".build_cache");
    let cache_key = compute_build_cache_key(&ver_tag, master_path, pack_dir, inst, &addon, lang_code);
    let cache_dir = cache_root.join(&cache_key);

    if cache_allowed && try_restore_build_cache(&cache_dir, &staging_dir, game_dir) {
        on_progress(0.56, "Restored verified build cache; skipping rebuild...");
    } else {
        let (args, envs) = prepare_build_patch_args(inst, game_dir, pack_dir, &staging_dir, master_path, &cfg_path, lang_code, false)?;
        let mut ro_paths = vec![game_dir.to_path_buf(), pack_dir.to_path_buf()];
        if let Some(mp) = master_path {
            if let Some(p) = mp.parent() {
                ro_paths.push(p.to_path_buf());
            }
        }
        if cfg_path.is_file() {
            ro_paths.push(cfg_path.clone());
        }
        let rw_paths = vec![staging_dir.clone()];
        if let Err(first_err) = run_verified_addon_binary(
            app_root,
            &addon,
            &args,
            &envs,
            &ro_paths,
            &rw_paths,
            "Build staged patch",
            &mut |p, msg| on_progress(0.05 + p * 0.50, msg),
        ) {
            let can_retry_update = !newly_installed
                && !addon_sources.is_empty()
                && !first_err.contains("integrity check");
            let newer = if can_retry_update {
                let (found, _) = fetch_addon_sources(app_root, addon_sources);
                found.into_iter().find(|entry| {
                    entry.id.eq_ignore_ascii_case(addon_id)
                        && crate::services::catalog_service::compare_pack_versions(&addon.version, &entry.version)
                            == std::cmp::Ordering::Less
                })
            } else {
                None
            };
            let Some(entry) = newer else {
                return Err(first_err);
            };
            on_progress(0.30, &format!("Updating patcher add-on '{}' to v{}...", entry.name, entry.version));
            addon = install_or_update_addon(app_root, &entry, &mut |p, msg| on_progress(0.30 + p * 0.15, msg))?;
            let _ = fs::remove_dir_all(&staging_dir);
            fs::create_dir_all(&staging_dir).map_err(|e| format!("Failed recreating staging dir: {e}"))?;
            run_verified_addon_binary(
                app_root,
                &addon,
                &args,
                &envs,
                &ro_paths,
                &rw_paths,
                "Build staged patch",
                &mut |p, msg| on_progress(0.45 + p * 0.12, msg),
            )?;
            // Re-probe live build version with the upgraded add-on so backup_manifest & build cache capture real tags.
            if let Some(reprobed) = probe_addon_game_version_ext(app_root, inst, game_dir) {
                if let Some(gv) = reprobed.game_version {
                    ver_tag = gv;
                    stream_tag = reprobed.stream_version.unwrap_or_else(|| ver_tag.clone());
                    cache_allowed = is_cacheable_ver_tag(&ver_tag);
                }
            }
        }
        if cache_allowed {
            let updated_key = compute_build_cache_key(&ver_tag, master_path, pack_dir, inst, &addon, lang_code);
            save_build_cache(&staging_dir, &cache_root.join(updated_key), game_dir);
        }
    }
    let global_cap = crate::services::settings_service::load_settings(app_root).max_backup_versions;
    let max_backups = inst.effective_max_backup_versions(global_cap);
    backup_service::rotate_backup_history_versions(backup_dir, &ver_tag, &stream_tag, max_backups)?;
    on_progress(0.58, "Validating staged files, creating SHA-256 backup & applying...");
    crate::services::override_service::run_override_dir_patch(
        inst,
        &staging_dir,
        game_dir,
        backup_dir,
        lang_code,
        &ver_tag,
        &stream_tag,
        &mut |p, msg| on_progress(0.58 + p * 0.42, msg),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_addon_zip_verifies_outer_and_inner_sha256_and_rejects_tamper() {
        let tmp = std::env::temp_dir().join("imugi_addon_service_test");
        let _ = fs::remove_dir_all(&tmp);
        let src_dir = tmp.join("build_src");
        fs::create_dir_all(src_dir.join("bin")).unwrap();
        let fake_exe = src_dir.join("bin").join("demo-worker.exe");
        fs::write(&fake_exe, b"MZ-demo-headless-addon").unwrap();
        let exe_sha = backup_service::file_sha256_hex(&fake_exe).unwrap();

        let meta = AddonManifest {
            id: "demo-addon".into(), name: "Demo Addon".into(), addon_type: "custom".into(),
            version: "0.2.0".into(), author: "Tester".into(), spec: "imugi-addon-v1".into(),
            engines: vec!["godot_csv_json".into()], exe_rel: "bin/demo-worker.exe".into(),
            exe_sha256: exe_sha.clone(), bundle_url: String::new(), bundle_sha256: String::new(),
            bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None,
            icon_file: None,
            description: "Test add-on bundle".into(), actions: Vec::new(), inputs: Vec::new(),
            source_url: String::new(), source_label: "Local Source".into(),
        };
        fs::write(src_dir.join("addon.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
        let bundle_zip = tmp.join("demo-addon-v0.2.0.imugi-addon.zip");
        security::safe_zip_dir(&src_dir, &bundle_zip).unwrap();
        let zip_sha = backup_service::file_sha256_hex(&bundle_zip).unwrap();

        let mut entry = meta.clone();
        entry.bundle_url = format!("file://{}", bundle_zip.display().to_string().replace('\\', "/"));
        entry.bundle_sha256 = zip_sha.clone();

        let saved = install_or_update_addon(&tmp, &entry, &mut |_, _| {}).unwrap();
        assert_eq!(saved.id, "demo-addon");
        assert_eq!(saved.exe_sha256, exe_sha);
        assert!(is_addon_ready(&tmp, &saved));
        assert_eq!(load_installed_addons(&tmp).len(), 1);

        // Tampered outer bundle SHA-256 rejected BEFORE unzip!
        let mut bad_zip = entry.clone();
        bad_zip.bundle_sha256 = "0".repeat(64);
        assert!(install_or_update_addon(&tmp, &bad_zip, &mut |_, _| {}).is_err());

        // LOLBin exe path rejected!
        assert!(validate_addon_exe_rel("bin/powershell.exe").is_err());
        assert!(validate_addon_exe_rel("../evil.exe").is_err());
        assert!(validate_addon_exe_rel("root.exe").is_err());

        uninstall_addon(&tmp, "demo-addon").unwrap();
        assert!(load_installed_addons(&tmp).is_empty());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn summarizes_multiline_probe_json_without_printing_closing_brace() {
        let lines: Vec<String> = vec![
            "{".into(),
            "  \"engine\": \"unity\",".into(),
            "  \"recommended_driver\": \"yooasset_v231\",".into(),
            "  \"build_version\": \"3330236\"".into(),
            "}".into(),
        ];
        let s = summarize_addon_stdout(&lines, "Imugi Toolkit", "Probe Engine");
        assert_ne!(s.trim(), "}");
        assert!(s.contains("unity") && s.contains("yooasset_v231") && s.contains("3330236"), "got: {s}");
    }

    #[test]
    fn workspace_zip_export_and_import_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("imugi_ws_zip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mut inst = GameInstance::new_generic_template();
        inst.id = "ws-demo".into();
        let ws = ensure_workspace_dir(&tmp, &inst).unwrap();
        fs::write(ws.join("origin/origin.json"), r#"{"entries":{}}"#).unwrap();
        fs::write(ws.join("delta/delta_queue.jsonl"), "{\"key\":\"k1\",\"source\":\"a\"}\n").unwrap();

        let archive = tmp.join("ws-demo.imugi-work.zip");
        export_workspace_zip(&tmp, &inst, &archive).unwrap();
        assert!(archive.is_file());

        let dst_root = tmp.join("pc2");
        let ws2 = import_workspace_zip(&dst_root, &inst, &archive).unwrap();
        assert_eq!(fs::read_to_string(ws2.join("origin/origin.json")).unwrap(), r#"{"entries":{}}"#);
        assert!(ws2.join("delta/delta_queue.jsonl").is_file());

        // Verify generic declarative AddonInput substitution + persistence
        let inputs = vec![
            AddonInput {
                id: "author".into(), kind: "text".into(), label: "Author".into(),
                label_th: None, default: "DefaultAuthor".into(), options: vec![], placeholder: None,
            },
            AddonInput {
                id: "fmt".into(), kind: "select".into(), label: "Format".into(),
                label_th: None, default: "zip".into(), options: vec!["zip".into(), "csv".into()], placeholder: None,
            },
        ];
        let mut vals = std::collections::BTreeMap::new();
        vals.insert("author".into(), "NiRU".into());
        save_workspace_inputs(&dst_root, &inst, &vals).unwrap();
        let expanded = expand_action_args(
            &dst_root, &inst, &inputs,
            &["--author".into(), "{input:author}".into(), "--fmt".into(), "{input:fmt}".into()],
        ).unwrap();
        assert_eq!(expanded, vec!["--author", "NiRU", "--fmt", "zip"]);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn addon_driver_staged_commit_enforces_validation_backup_and_restore() {
        let tmp = std::env::temp_dir().join("imugi_addon_driver_staged_test");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let game_dir = tmp.join("Game");
        let pack_dir = tmp.join("Pack");
        let backup_dir = tmp.join("Backup");
        fs::create_dir_all(game_dir.join("Data")).unwrap();
        fs::create_dir_all(&pack_dir).unwrap();
        fs::write(game_dir.join("SampleGame.exe"), b"MZ_GAME").unwrap();
        fs::write(game_dir.join("Data/strings.json"), br#"{"hello":"JP"}"#).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "sample-addon-game".into();
        inst.display_name = "Sample Addon Game".into();
        inst.executable_name = "SampleGame.exe".into();
        inst.data_dir_name = String::new();
        inst.package_driver = "addon".into();
        inst.table_driver = "none".into();
        inst.game_dir = Some(game_dir.display().to_string());
        inst.driver_config = serde_json::json!({ "format": "custom_v1", "table": "Data/strings.json" });

        // 1. Validation rejects missing or traversal patcher_addon
        inst.patcher_addon = None;
        assert!(inst.validate().is_err(), "addon driver without patcher_addon must fail");
        inst.patcher_addon = Some("../evil".into());
        assert!(inst.validate().is_err(), "traversal patcher_addon must fail");
        inst.patcher_addon = Some("community-patcher".into());
        assert!(inst.validate().is_ok());
        assert!(inst.is_addon_driver() && inst.supports_patching() && inst.uses_root_override_backup());

        // 2. sanitized_for_export preserves patcher_addon + driver_config while stripping local paths
        let exported = inst.sanitized_for_export();
        assert!(exported.game_dir.is_none());
        assert_eq!(exported.patcher_addon.as_deref(), Some("community-patcher"));
        assert_eq!(exported.driver_config["format"], "custom_v1");

        // 3. Missing installed add-on with no matching source returns actionable error without touching game_dir
        let miss_err = apply_addon_staged_patch(&tmp, &[], &inst, &game_dir, &pack_dir, None, &backup_dir, "th", &mut |_, _| {}).unwrap_err();
        assert!(miss_err.contains("could not be downloaded"), "unexpected error: {miss_err}");

        // 4. Tampered add-on binary fails integrity check BEFORE spawning
        let adir = addon_dir(&tmp, "community-patcher");
        fs::create_dir_all(adir.join("bin")).unwrap();
        let fake_worker = adir.join("bin/patcher.exe");
        fs::write(&fake_worker, b"MZ_TAMPERED").unwrap();
        let meta = AddonManifest {
            id: "community-patcher".into(), name: "Community Patcher".into(), addon_type: "patcher".into(),
            version: "1.0.0".into(), author: "Community".into(), spec: "imugi-addon-v1".into(),
            engines: vec!["custom".into()], exe_rel: "bin/patcher.exe".into(),
            exe_sha256: "0".repeat(64), bundle_url: String::new(), bundle_sha256: String::new(),
            bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None, icon_file: None,
            description: "Third-party patcher".into(),
            actions: Vec::new(), inputs: Vec::new(), source_url: String::new(), source_label: String::new(),
        };
        fs::write(adir.join("addon.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
        let tamper_err = apply_addon_staged_patch(&tmp, &[], &inst, &game_dir, &pack_dir, None, &backup_dir, "th", &mut |_, _| {}).unwrap_err();
        assert!(tamper_err.contains("integrity check"), "unexpected tamper error: {tamper_err}");

        // 5. Staged commit allowlist rejects malicious .dll BEFORE modifying game_dir
        let bad_stage = tmp.join("bad_stage");
        fs::create_dir_all(&bad_stage).unwrap();
        fs::write(bad_stage.join("version.dll"), b"MZ_BAD_DLL").unwrap();
        assert!(
            crate::services::override_service::run_override_dir_patch(&inst, &bad_stage, &game_dir, &backup_dir, "th", "addon", "addon", &mut |_, _| {}).is_err(),
            "Staged .dll must be blocked by Hub allowlist"
        );
        assert!(!game_dir.join("version.dll").exists());

        // 6. Valid staged output commits with SHA-256 backup, inspects as patched/restorable, and restores even after add-on removal
        let ok_stage = tmp.join("ok_stage");
        fs::create_dir_all(ok_stage.join("Data")).unwrap();
        fs::write(ok_stage.join("Data/strings.json"), br#"{"hello":"TH"}"#).unwrap();
        let n = crate::services::override_service::run_override_dir_patch(&inst, &ok_stage, &game_dir, &backup_dir, "th", "addon", "addon", &mut |_, _| {}).unwrap();
        assert_eq!(n, 1);
        assert_eq!(fs::read_to_string(game_dir.join("Data/strings.json")).unwrap(), r#"{"hello":"TH"}"#);

        let rep = crate::services::launcher_service::inspect_game_state(&inst, Some(&game_dir), None, &backup_dir);
        assert!(rep.is_patched && rep.can_restore && !rep.can_apply_patch);

        // Delete the external add-on completely -> Hub MUST still restore original bytes cleanly!
        fs::remove_dir_all(&adir).unwrap();
        backup_service::run_restore(&game_dir, &backup_dir, false, Some(&inst.executable_name), None, true).unwrap();
        assert_eq!(fs::read_to_string(game_dir.join("Data/strings.json")).unwrap(), r#"{"hello":"JP"}"#);

        // 7. Live end-to-end test using the real compiled imugi-toolkit.exe (build-patch -> Staged Commit -> Backup -> Restore)
        let real_tk = [
            "staging_github/imugi-addons/target/release/imugi-toolkit.exe",
            "staging_github/imugi-addons/imugi-toolkit/target/release/imugi-toolkit.exe",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("staging_github/imugi-addons/target/release/imugi-toolkit.exe"));
        if real_tk.is_file() {
            let live_dir = tmp.join("live_e2e_toolkit");
            let g_dir = live_dir.join("GodotGame");
            let p_dir = live_dir.join("Pack");
            let bk_dir = live_dir.join("Backup");
            fs::create_dir_all(g_dir.join("localization")).unwrap();
            fs::create_dir_all(&p_dir).unwrap();
            fs::write(g_dir.join("project.godot"), b"config_version=5\n").unwrap();
            fs::write(g_dir.join("GodotGame.exe"), b"MZ_GODOT").unwrap();
            fs::write(g_dir.join("localization/ui.json"), br#"{"play":"Play","exit":"Exit"}"#).unwrap();

            let master_p = p_dir.join("translation_master.json");
            fs::write(&master_p, r#"{"entries":{"json:localization/ui.json#/play":{"source":"Play","target":"เริ่มเกม"},"json:localization/ui.json#/exit":{"source":"Exit","target":"ออก"}}}"#).unwrap();

            let tk_dir = addon_dir(&live_dir, "imugi-toolkit");
            fs::create_dir_all(tk_dir.join("bin")).unwrap();
            let tk_exe = tk_dir.join("bin/imugi-toolkit.exe");
            fs::copy(&real_tk, &tk_exe).unwrap();
            let tk_sha = backup_service::file_sha256_hex(&tk_exe).unwrap();
            let tk_meta = AddonManifest {
                id: "imugi-toolkit".into(), name: "Imugi Toolkit".into(), addon_type: "toolkit".into(),
                version: "0.4.0".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
                engines: vec!["godot_csv_json".into()], exe_rel: "bin/imugi-toolkit.exe".into(),
                exe_sha256: tk_sha, bundle_url: String::new(), bundle_sha256: String::new(),
                bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None, icon_file: None, description: "Toolkit".into(),
                actions: Vec::new(), inputs: Vec::new(), source_url: String::new(), source_label: String::new(),
            };
            fs::write(tk_dir.join("addon.json"), serde_json::to_string_pretty(&tk_meta).unwrap()).unwrap();

            let mut g_inst = GameInstance::new_generic_template();
            g_inst.id = "godot-addon-demo".into();
            g_inst.display_name = "Godot Addon Demo".into();
            g_inst.executable_name = "GodotGame.exe".into();
            g_inst.data_dir_name = String::new();
            g_inst.package_driver = "addon".into();
            g_inst.table_driver = "none".into();
            g_inst.patcher_addon = Some("imugi-toolkit".into());
            g_inst.driver_config = serde_json::json!({ "engine": "godot_csv_json", "source_lang": "jp" });
            g_inst.game_dir = Some(g_dir.display().to_string());

            let patched_n = apply_addon_staged_patch(&live_dir, &[], &g_inst, &g_dir, &p_dir, Some(&master_p), &bk_dir, "th", &mut |_, _| {})
                .expect("Real compiled imugi-toolkit build-patch must stage and commit cleanly");
            assert_eq!(patched_n, 1);
            let patched_txt = fs::read_to_string(g_dir.join("localization/ui.json")).unwrap();
            assert!(patched_txt.contains("เริ่มเกม"), "Patched game file must contain Thai translation: {patched_txt}");

            let rep2 = crate::services::launcher_service::inspect_game_state(&g_inst, Some(&g_dir), None, &bk_dir);
            assert!(rep2.is_patched && rep2.can_restore && !rep2.can_apply_patch);

            // Remove toolkit completely and verify Hub restores 100% original bytes
            fs::remove_dir_all(&tk_dir).unwrap();
            backup_service::run_restore(&g_dir, &bk_dir, false, Some(&g_inst.executable_name), None, true).unwrap();
            assert_eq!(fs::read_to_string(g_dir.join("localization/ui.json")).unwrap(), r#"{"play":"Play","exit":"Exit"}"#);
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn auto_installs_missing_patcher_addon_from_local_catalog_in_one_call() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_auto_addon_{ns}"));
        let app_root = tmp.join("app");
        let repo_dir = tmp.join("addon_repo");
        let pkg_src = tmp.join("pkg_src");
        fs::create_dir_all(&app_root).unwrap();
        fs::create_dir_all(&repo_dir).unwrap();
        fs::create_dir_all(pkg_src.join("bin")).unwrap();

        // Package either real compiled imugi-toolkit.exe (for full 1-call staged patch E2E) or synthetic worker binary
        let real_tk = [
            "staging_github/imugi-addons/target/release/imugi-toolkit.exe",
            "staging_github/imugi-addons/imugi-toolkit/target/release/imugi-toolkit.exe",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("staging_github/imugi-addons/target/release/imugi-toolkit.exe"));
        let has_real_tk = real_tk.is_file();
        let exe_dst = pkg_src.join("bin/imugi-toolkit.exe");
        if has_real_tk {
            fs::copy(&real_tk, &exe_dst).unwrap();
        } else {
            fs::write(&exe_dst, b"MZ-synthetic-patcher").unwrap();
        }
        let exe_sha = backup_service::file_sha256_hex(&exe_dst).unwrap();
        let inner_meta = AddonManifest {
            id: "imugi-toolkit".into(), name: "Imugi Toolkit".into(), addon_type: "toolkit".into(),
            version: "1.0.0".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
            engines: vec!["godot_csv_json".into()], exe_rel: "bin/imugi-toolkit.exe".into(),
            exe_sha256: exe_sha.clone(), bundle_url: String::new(), bundle_sha256: String::new(),
            bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None, icon_file: None, description: "Toolkit".into(),
            actions: Vec::new(), inputs: Vec::new(), source_url: String::new(), source_label: String::new(),
        };
        fs::write(pkg_src.join("addon.json"), serde_json::to_string_pretty(&inner_meta).unwrap()).unwrap();
        let bundle_zip = repo_dir.join("imugi-toolkit-v1.0.0.imugi-addon.zip");
        security::safe_zip_dir(&pkg_src, &bundle_zip).unwrap();
        let bundle_sha = backup_service::file_sha256_hex(&bundle_zip).unwrap();

        let catalog_doc = serde_json::json!({
            "schema_version": "imugi-addons-catalog-v1",
            "catalog_name": "Local Add-on Catalog",
            "addons": [{
                "id": "imugi-toolkit",
                "name": "Imugi Toolkit",
                "addon_type": "toolkit",
                "version": "1.0.0",
                "author": "NiRU",
                "spec": "imugi-addon-v1",
                "engines": ["godot_csv_json"],
                "exe_rel": "bin/imugi-toolkit.exe",
                "exe_sha256": exe_sha,
                "bundle_url": "imugi-toolkit-v1.0.0.imugi-addon.zip",
                "bundle_sha256": bundle_sha,
                "description": "Local test toolkit"
            }]
        });
        let cat_path = repo_dir.join("addons_catalog.json");
        fs::write(&cat_path, serde_json::to_string_pretty(&catalog_doc).unwrap()).unwrap();
        let sources = vec![format!("file://{}", cat_path.display().to_string().replace('\\', "/"))];

        assert!(load_installed_addons(&app_root).is_empty(), "start with zero installed add-ons");
        if has_real_tk {
            // Single-call zero-friction Apply Patch: auto-installs missing imugi-toolkit AND commits patched files!
            let g_dir = tmp.join("GodotGame");
            let p_dir = tmp.join("Pack");
            let bk_dir = tmp.join("Backup");
            fs::create_dir_all(g_dir.join("localization")).unwrap();
            fs::create_dir_all(&p_dir).unwrap();
            fs::write(g_dir.join("project.godot"), b"config_version=5\n").unwrap();
            fs::write(g_dir.join("GodotGame.exe"), b"MZ_GODOT").unwrap();
            fs::write(g_dir.join("localization/ui.json"), br#"{"play":"Play"}"#).unwrap();
            let master_p = p_dir.join("translation_master.json");
            fs::write(&master_p, r#"{"entries":{"json:localization/ui.json#/play":{"source":"Play","target":"เริ่มเกม"}}}"#).unwrap();

            let mut inst = GameInstance::new_generic_template();
            inst.id = "godot-one-click".into();
            inst.display_name = "Godot One-Click".into();
            inst.executable_name = "GodotGame.exe".into();
            inst.data_dir_name = String::new();
            inst.package_driver = "addon".into();
            inst.table_driver = "none".into();
            inst.patcher_addon = Some("imugi-toolkit".into());
            inst.driver_config = serde_json::json!({ "engine": "godot_csv_json", "source_lang": "jp" });

            let n = apply_addon_staged_patch(&app_root, &sources, &inst, &g_dir, &p_dir, Some(&master_p), &bk_dir, "th", &mut |_, _| {})
                .expect("1-call apply_addon_staged_patch must auto-install missing add-on and patch cleanly");
            assert_eq!(n, 1);
            assert!(fs::read_to_string(g_dir.join("localization/ui.json")).unwrap().contains("เริ่มเกม"));
            // Second call returns already-installed (newly_installed == false, 100% offline-safe)
            let (already, newly) = ensure_patcher_addon_installed(&app_root, &[], "imugi-toolkit", &mut |_, _| {}).unwrap();
            assert_eq!(already.id, "imugi-toolkit");
            assert!(!newly);
        } else {
            let (installed, newly) = ensure_patcher_addon_installed(&app_root, &sources, "imugi-toolkit", &mut |_, _| {}).unwrap();
            assert!(newly && installed.id == "imugi-toolkit" && installed.exe_sha256 == exe_sha);
            let (_, newly2) = ensure_patcher_addon_installed(&app_root, &[], "imugi-toolkit", &mut |_, _| {}).unwrap();
            assert!(!newly2);
        }
        assert_eq!(load_installed_addons(&app_root).len(), 1);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn auto_updates_outdated_failing_patcher_addon_and_retries_once() {
        let real_tk = [
            "staging_github/imugi-addons/target/release/imugi-toolkit.exe",
            "staging_github/imugi-addons/imugi-toolkit/target/release/imugi-toolkit.exe",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("staging_github/imugi-addons/target/release/imugi-toolkit.exe"));
        if !real_tk.is_file() {
            return;
        }
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_auto_upd_addon_{ns}"));
        let app_root = tmp.join("app");
        let repo_dir = tmp.join("addon_repo");
        let pkg_src = tmp.join("pkg_src");
        fs::create_dir_all(&app_root).unwrap();
        fs::create_dir_all(&repo_dir).unwrap();
        fs::create_dir_all(pkg_src.join("bin")).unwrap();

        // 1. Pre-install an older v0.3.2 imugi-toolkit whose binary fails build-patch (valid matching sha256, non-executable stub)
        let old_dir = addon_dir(&app_root, "imugi-toolkit");
        fs::create_dir_all(old_dir.join("bin")).unwrap();
        let old_exe = old_dir.join("bin/imugi-toolkit.exe");
        fs::write(&old_exe, b"MZ-outdated-v032-fails-spawn").unwrap();
        let old_sha = backup_service::file_sha256_hex(&old_exe).unwrap();
        let old_meta = AddonManifest {
            id: "imugi-toolkit".into(), name: "Imugi Toolkit".into(), addon_type: "toolkit".into(),
            version: "0.3.2".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
            engines: vec!["godot_csv_json".into()], exe_rel: "bin/imugi-toolkit.exe".into(),
            exe_sha256: old_sha, bundle_url: String::new(), bundle_sha256: String::new(),
            bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None, icon_file: None, description: "Old v0.3.2".into(),
            actions: Vec::new(), inputs: Vec::new(), source_url: String::new(), source_label: String::new(),
        };
        fs::write(old_dir.join("addon.json"), serde_json::to_string_pretty(&old_meta).unwrap()).unwrap();

        // 2. Publish working v1.0.0 imugi-toolkit into local file:// catalog
        let new_exe = pkg_src.join("bin/imugi-toolkit.exe");
        fs::copy(&real_tk, &new_exe).unwrap();
        let new_sha = backup_service::file_sha256_hex(&new_exe).unwrap();
        let new_meta = AddonManifest {
            version: "1.0.0".into(), exe_sha256: new_sha.clone(), description: "Updated v1.0.0".into(), ..old_meta
        };
        fs::write(pkg_src.join("addon.json"), serde_json::to_string_pretty(&new_meta).unwrap()).unwrap();
        let bundle_zip = repo_dir.join("imugi-toolkit-v1.0.0.imugi-addon.zip");
        security::safe_zip_dir(&pkg_src, &bundle_zip).unwrap();
        let bundle_sha = backup_service::file_sha256_hex(&bundle_zip).unwrap();
        let cat_path = repo_dir.join("addons_catalog.json");
        fs::write(&cat_path, serde_json::to_string_pretty(&serde_json::json!({
            "schema_version": "imugi-addons-catalog-v1",
            "catalog_name": "Local Add-on Catalog",
            "addons": [{
                "id": "imugi-toolkit", "name": "Imugi Toolkit", "addon_type": "toolkit",
                "version": "1.0.0", "author": "NiRU", "spec": "imugi-addon-v1",
                "engines": ["godot_csv_json"], "exe_rel": "bin/imugi-toolkit.exe",
                "exe_sha256": new_sha, "bundle_url": "imugi-toolkit-v1.0.0.imugi-addon.zip",
                "bundle_sha256": bundle_sha, "description": "Updated v1.0.0"
            }]
        })).unwrap()).unwrap();
        let sources = vec![format!("file://{}", cat_path.display().to_string().replace('\\', "/"))];

        // 3. Single call to apply_addon_staged_patch fails on v0.3.2 -> auto-updates to v1.0.0 -> retries once -> succeeds!
        let g_dir = tmp.join("GodotGame");
        let p_dir = tmp.join("Pack");
        let bk_dir = tmp.join("Backup");
        fs::create_dir_all(g_dir.join("localization")).unwrap();
        fs::create_dir_all(&p_dir).unwrap();
        fs::write(g_dir.join("project.godot"), b"config_version=5\n").unwrap();
        fs::write(g_dir.join("GodotGame.exe"), b"MZ_GODOT").unwrap();
        fs::write(g_dir.join("localization/ui.json"), br#"{"play":"Play"}"#).unwrap();
        let master_p = p_dir.join("translation_master.json");
        fs::write(&master_p, r#"{"entries":{"json:localization/ui.json#/play":{"source":"Play","target":"เริ่มเกม"}}}"#).unwrap();

        let mut inst = GameInstance::new_generic_template();
        inst.id = "godot-self-heal".into();
        inst.display_name = "Godot Self-Heal".into();
        inst.executable_name = "GodotGame.exe".into();
        inst.data_dir_name = String::new();
        inst.package_driver = "addon".into();
        inst.table_driver = "none".into();
        inst.patcher_addon = Some("imugi-toolkit".into());
        inst.driver_config = serde_json::json!({ "engine": "godot_csv_json", "source_lang": "jp" });

        let n = apply_addon_staged_patch(&app_root, &sources, &inst, &g_dir, &p_dir, Some(&master_p), &bk_dir, "th", &mut |_, _| {})
            .expect("failing v0.3.2 add-on must auto-update to v1.0.0 and succeed on retry");
        assert_eq!(n, 1);
        assert!(fs::read_to_string(g_dir.join("localization/ui.json")).unwrap().contains("เริ่มเกม"));
        let installed = load_installed_addons(&app_root);
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].version, "1.0.0", "installed add-on must now be upgraded to v1.0.0");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn verify_addon_zip_accepts_valid_and_rejects_bad_spec_or_tamper() {
        let tmp = std::env::temp_dir().join("imugi_verify_addon_zip_test");
        let _ = fs::remove_dir_all(&tmp);
        let src = tmp.join("good_src");
        fs::create_dir_all(src.join("bin")).unwrap();
        let exe = src.join("bin/worker.exe");
        fs::write(&exe, b"MZ-worker").unwrap();
        let exe_sha = backup_service::file_sha256_hex(&exe).unwrap();
        let manifest = AddonManifest {
            id: "good-addon".into(), name: "Good Addon".into(), addon_type: "toolkit".into(),
            version: "1.0.0".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
            engines: vec!["godot_csv_json".into()], exe_rel: "bin/worker.exe".into(),
            exe_sha256: exe_sha.clone(), bundle_url: String::new(), bundle_sha256: String::new(),
            bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None, icon_file: None, description: "OK".into(),
            actions: Vec::new(), inputs: Vec::new(), source_url: String::new(), source_label: String::new(),
        };
        fs::write(src.join("addon.json"), serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        let good_zip = tmp.join("good.imugi-addon.zip");
        security::safe_zip_dir(&src, &good_zip).unwrap();

        let verified = verify_addon_zip(&good_zip).expect("valid add-on zip must verify cleanly");
        assert_eq!(verified.id, "good-addon");
        assert_eq!(verified.exe_sha256, exe_sha);

        // Bad spec rejected
        let mut bad_spec = manifest.clone();
        bad_spec.spec = "legacy-v0".into();
        fs::write(src.join("addon.json"), serde_json::to_string_pretty(&bad_spec).unwrap()).unwrap();
        let bad_zip = tmp.join("bad_spec.imugi-addon.zip");
        security::safe_zip_dir(&src, &bad_zip).unwrap();
        assert!(verify_addon_zip(&bad_zip).is_err());

        // Tampered worker sha rejected
        fs::write(src.join("addon.json"), serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        fs::write(&exe, b"MZ-tampered").unwrap();
        let tamper_zip = tmp.join("tampered.imugi-addon.zip");
        security::safe_zip_dir(&src, &tamper_zip).unwrap();
        assert!(verify_addon_zip(&tamper_zip).is_err());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn build_cache_hits_and_rebuilds_on_tamper() {
        let tmp = std::env::temp_dir().join("imugi_build_cache_test");
        let _ = fs::remove_dir_all(&tmp);
        let game_dir = tmp.join("game");
        let stage_in = tmp.join("stage_in");
        let cache_dir = tmp.join("cache_entry");
        let stage_out = tmp.join("stage_out");
        fs::create_dir_all(game_dir.join("Data")).unwrap();
        fs::create_dir_all(stage_in.join("Data")).unwrap();
        fs::create_dir_all(&stage_out).unwrap();
        fs::write(game_dir.join("Data/ui.json"), br#"{"ok":false}"#).unwrap();
        fs::write(stage_in.join("Data/ui.json"), br#"{"ok":true}"#).unwrap();

        // H4: Generic version tags must never reuse build cache
        for generic in ["", "addon", "1.0", "-", "?", "unknown", "generic"] {
            assert!(!is_cacheable_ver_tag(generic), "generic tag must disable cache: {generic}");
        }
        assert!(is_cacheable_ver_tag("3330236"));

        save_build_cache(&stage_in, &cache_dir, &game_dir);
        assert!(cache_dir.join(BUILD_CACHE_META_FILE).is_file());
        assert!(try_restore_build_cache(&cache_dir, &stage_out, &game_dir));
        assert_eq!(fs::read(stage_out.join("Data/ui.json")).unwrap(), br#"{"ok":true}"#);

        // H4: Changed live source game file must invalidate build cache
        fs::write(game_dir.join("Data/ui.json"), br#"{"ok":"updated-live"}"#).unwrap();
        let stage_out_live = tmp.join("stage_out_live");
        fs::create_dir_all(&stage_out_live).unwrap();
        assert!(!try_restore_build_cache(&cache_dir, &stage_out_live, &game_dir));

        // Restore live game file, then corrupt cached payload -> must reject cache hit cleanly
        fs::write(game_dir.join("Data/ui.json"), br#"{"ok":false}"#).unwrap();
        fs::write(cache_dir.join("Data/ui.json"), b"CORRUPTED").unwrap();
        let stage_out2 = tmp.join("stage_out2");
        fs::create_dir_all(&stage_out2).unwrap();
        assert!(!try_restore_build_cache(&cache_dir, &stage_out2, &game_dir));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn addon_ed25519_sig_and_win32_job_object_guards() {
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_addon_b2_{ns}"));
        fs::create_dir_all(&tmp).unwrap();

        let (sk, pk) = security::generate_ed25519_keypair().unwrap();
        let (_, wrong_pk) = security::generate_ed25519_keypair().unwrap();
        let sha = "a".repeat(64);
        let sig_text = security::sign_ed25519_release(&sk, "1.2.3", &sha).unwrap();
        let sig_file = tmp.join("addon.zip.sig");
        fs::write(&sig_file, &sig_text).unwrap();

        let mut entry = AddonManifest {
            id: "signed-addon".into(),
            name: "Signed Addon".into(),
            version: "1.2.3".into(),
            bundle_sha256: sha.clone(),
            bundle_sig_url: Some(format!("file://{}", sig_file.display().to_string().replace('\\', "/"))),
            bundle_pubkey_hex: Some(pk.clone()),
            ..Default::default()
        };
        // Third-party signed add-on with valid bundle_pubkey_hex succeeds
        assert!(verify_addon_bundle_sig_with_pubkey(&tmp, &entry, &sha, &wrong_pk).is_ok());
        // Third-party signed add-on with wrong bundle_pubkey_hex fails closed
        entry.bundle_pubkey_hex = Some(wrong_pk.clone());
        assert!(verify_addon_bundle_sig_with_pubkey(&tmp, &entry, &sha, &pk).is_err(), "wrong pubkey must fail closed");
        // Third-party signed add-on with missing bundle_pubkey_hex fails closed
        entry.bundle_pubkey_hex = None;
        assert!(verify_addon_bundle_sig_with_pubkey(&tmp, &entry, &sha, &pk).is_err(), "missing third-party pubkey must fail closed");
        // Third-party version replay fails closed
        entry.bundle_pubkey_hex = Some(pk.clone());
        entry.version = "1.2.4".into();
        assert!(verify_addon_bundle_sig_with_pubkey(&tmp, &entry, &sha, &pk).is_err(), "version replay must fail closed");

        // Official source without bundle_sig_url MUST fail closed
        let official_unsigned = AddonManifest {
            id: "official-addon".into(),
            name: "Official Addon".into(),
            version: "1.2.3".into(),
            bundle_sha256: sha.clone(),
            bundle_sig_url: None,
            source_url: crate::services::settings_service::official_addons_catalog_url().unwrap(),
            ..Default::default()
        };
        assert!(
            verify_addon_bundle_sig_with_pubkey(&tmp, &official_unsigned, &sha, &pk).is_err(),
            "official add-on without bundle_sig_url must fail closed"
        );

        // Busy lock guards: exec guard blocks uninstall & self-update
        {
            let _exec = acquire_addon_exec_guard("lock-test-addon").unwrap();
            assert!(is_addon_busy("lock-test-addon"));
            assert!(any_addon_or_io_busy());
            assert!(uninstall_addon(&tmp, "lock-test-addon").is_err());
            assert!(crate::services::updater_service::ensure_safe_to_apply_app_update().is_err());
        }
        assert!(!is_addon_busy("lock-test-addon"));

        #[cfg(windows)]
        {
            #[cfg(target_pointer_width = "64")]
            assert_eq!(std::mem::size_of::<win_job::JobObjectExtendedLimitInformation>(), 144);
            assert!(win_job::create_kill_on_close_job().is_some(), "Win32 Job Object creation must succeed");
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn addon_p0_p2_fixes_prevent_downgrade_preserve_audit_json_and_invalidate_font_cache() {
        // 1. has_addon_update never silently downgrades newer installed add-on
        let installed = AddonManifest {
            id: "tk".into(),
            version: "1.2.0".into(),
            bundle_sha256: "a".repeat(64),
            exe_sha256: "b".repeat(64),
            ..Default::default()
        };
        let older_cat = AddonManifest {
            id: "tk".into(),
            version: "1.1.3".into(),
            bundle_sha256: "c".repeat(64),
            exe_sha256: "d".repeat(64),
            ..Default::default()
        };
        let same_ver_hotfix = AddonManifest {
            id: "tk".into(),
            version: "1.2.0".into(),
            bundle_sha256: "e".repeat(64),
            exe_sha256: "b".repeat(64),
            ..Default::default()
        };
        assert!(!has_addon_update(&installed, &older_cat), "older catalog entry must never trigger downgrade");
        assert!(has_addon_update(&installed, &same_ver_hotfix), "same version with different SHA-256 must update");

        // 2. Audit exit code 1 with JSON stdout is preserved for Inline QA Fixer
        let audit_args = vec!["audit".into(), "--master".into(), "m.json".into(), "--json-progress".into()];
        let audit_out = AddonCommandOutput {
            status_code: 1,
            stdout: r#"{"total_blocking":2,"samples":[{"key":"k1"}]}"#.into(),
            stderr: "Blocking issues found".into(),
        };
        assert!(is_audit_blocking_json_output(&audit_args, &audit_out));
        let build_args = vec!["build-patch".into()];
        assert!(!is_audit_blocking_json_output(&build_args, &audit_out));

        // 3. Extended probe JSON parsing (stream_version, build_time, package_versions)
        let probe_json = r#"{"detected":true,"game_version":"35381908","stream_version":"35381908","build_time":"2026-12-17T23:34:23Z","package_versions":{"default_package":"3538223","raw_base_package":"35381908"}}"#;
        let parsed = parse_addon_probe_json(probe_json).expect("extended probe JSON must parse");
        assert_eq!(parsed.game_version.as_deref(), Some("35381908"));
        assert_eq!(parsed.stream_version.as_deref(), Some("35381908"));
        assert_eq!(parsed.build_time.as_deref(), Some("2026-12-17T23:34:23Z"));
        assert_eq!(parsed.package_versions.get("default_package").map(String::as_str), Some("3538223"));

        // 4. Build cache key changes when nested pack/pack_manifest.json or pack/fonts/* changes
        let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_cache_key_fonts_{ns}"));
        let pdir = tmp.join("pack_root");
        fs::create_dir_all(pdir.join("pack/fonts")).unwrap();
        fs::write(pdir.join("pack/pack_manifest.json"), b"{\"v\":1}").unwrap();
        fs::write(pdir.join("pack/fonts/a00.ttf"), b"FONT-V1").unwrap();
        let inst = GameInstance::new_generic_template();
        let k1 = compute_build_cache_key("35381908", None, &pdir, &inst, &installed, "th");
        fs::write(pdir.join("pack/fonts/a00.ttf"), b"FONT-V2-LONGER").unwrap();
        let k2 = compute_build_cache_key("35381908", None, &pdir, &inst, &installed, "th");
        assert_ne!(k1, k2, "editing font file must invalidate build cache key");
        fs::write(pdir.join("pack/pack_manifest.json"), b"{\"v\":2}").unwrap();
        let k3 = compute_build_cache_key("35381908", None, &pdir, &inst, &installed, "th");
        assert_ne!(k2, k3, "editing nested pack/pack_manifest.json must invalidate build cache key");
        let _ = fs::remove_dir_all(&tmp);
    }
}
