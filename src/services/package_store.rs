//! Decoupled Language Mod Package store (`packages/<pack_id>/pack.json`).
//! Strictly separates installed Games (`instances/`) from Language Mod Packs (`packages/`)
//! so multiple language packs (e.g. TH and EN community packs) share ONE Game entry and ONE `backup/`.

use crate::instance::{self, GameInstance};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_PACKAGES_DIR: &str = "packages";
pub const PACK_META_FILE: &str = "pack.json";
pub const PACK_SCHEMA_V2: &str = "imugi-mod-pack-v2";
pub const HUB_SUPPORTED_FEATURES: &[&str] = &["v2_manifest", "override_dir", "addon_v1", "thai_shaper_v2"];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct ModPackage {
    #[serde(default)]
    pub schema_version: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub target_instance_id: String,
    #[serde(default)]
    pub game_id: String,
    #[serde(default)]
    pub game_key: String,
    #[serde(default)]
    pub game_exe: String,
    #[serde(default)]
    pub server: String,
    #[serde(default = "default_binding")]
    pub binding_mode: String, // "explicit" | "inferred" | "unbound"
    #[serde(default = "default_src")]
    pub source_lang: String,
    #[serde(default = "default_tgt")]
    pub target_lang: String,
    #[serde(default)]
    pub pack_version: String,
    #[serde(default)]
    pub target_game_version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_game_versions: Vec<String>,
    #[serde(default)]
    pub use_thai_shaper: bool,
    #[serde(default)]
    pub master_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_dir: Option<String>,
    #[serde(default)]
    pub fonts_dir: Option<String>,
    #[serde(default)]
    pub channel_url: Option<String>,
    #[serde(default)]
    pub master_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_source: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_hub_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_features: Vec<String>,
}

/// Verifies that this Imugi Hub build satisfies a pack or channel manifest's minimum Hub version and required features.
pub fn check_hub_compatibility(
    min_hub_version: Option<&str>,
    required_features: &[String],
) -> Result<(), String> {
    if let Some(min_ver) = min_hub_version.map(str::trim).filter(|s| !s.is_empty()) {
        let cur = crate::services::settings_service::APP_VERSION;
        if crate::services::catalog_service::compare_pack_versions(cur, min_ver)
            == std::cmp::Ordering::Less
        {
            return Err(format!(
                "Package requires Imugi Hub v{min_ver} or newer (current v{cur})"
            ));
        }
    }
    for feat in required_features {
        let f = feat.trim();
        if f.is_empty() { continue; }
        if !HUB_SUPPORTED_FEATURES.iter().any(|s| s.eq_ignore_ascii_case(f)) {
            return Err(format!(
                "Package requires unsupported Imugi Hub feature '{f}'"
            ));
        }
    }
    Ok(())
}

fn default_binding() -> String { "explicit".into() }
fn default_src() -> String { "jp".into() }
fn default_tgt() -> String { "en".into() }

/// Unified selectable language mod pack option shown inside a Game's Overview/Config.
#[derive(Clone, Debug)]
pub struct GamePackOption {
    pub pack_id: String,
    pub label: String,
    pub lang_code: String,
    pub author: String,
    pub version: String,
    pub target_game_version: String,
    pub supported_game_versions: Vec<String>,
    pub server: String,
    pub source_kind: String, // "Built-in" or "Package"
    pub master_abs: Option<PathBuf>,
    pub override_abs: Option<PathBuf>,
    pub fonts_root: PathBuf,
    pub use_thai_shaper: bool,
    pub ready_to_patch: bool,
    pub master_sha256: Option<String>,
    pub translation_source: Option<String>,
    pub icon_abs: Option<PathBuf>,
}

/// Resolves an optional author logo/icon inside a Language Package (`pack/icon.{webp,png,jpg,jpeg,bmp}` or `icon.*`).
pub fn resolve_pack_icon_path(pack_dir: &Path) -> Option<PathBuf> {
    for dir in [pack_dir.join("pack"), pack_dir.to_path_buf()] {
        for ext in ["webp", "png", "jpg", "jpeg", "bmp"] {
            let p = dir.join(format!("icon.{ext}"));
            if p.is_file() { return Some(p); }
        }
    }
    None
}

fn norm_tokens(s: &str) -> Vec<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2 && !matches!(*t, "jp" | "en" | "th" | "cn" | "kr" | "patch" | "mod" | "pack" | "english" | "thai" | "exe"))
        .map(String::from)
        .collect()
}

pub fn build_matches(target: &str, supported: &[String], live_ver: &str) -> bool {
    let lv = live_ver.trim();
    let tv = target.trim();
    if lv.is_empty()
        || matches!(lv, "-" | "..." | "?" | "generic" | "addon" | "override")
        || tv.is_empty()
    {
        return true;
    }
    // Never falsely flag mismatch across incompatible version schemes (e.g. launcher semver "1.0.2" vs build "3330236").
    if lv.contains('.') != tv.contains('.') {
        return true;
    }
    tv.eq_ignore_ascii_case(lv) || supported.iter().any(|v| v.trim().eq_ignore_ascii_case(lv))
}

impl GamePackOption {
    /// Returns true if this pack matches the given live game build (target or any declared rollback/supported build).
    pub fn supports_game_build(&self, live_ver: &str) -> bool {
        build_matches(&self.target_game_version, &self.supported_game_versions, live_ver)
    }
}

impl ModPackage {
    /// Returns true if this package declares compatibility with `live_ver` (primary target or multi-build rollback list).
    #[cfg(test)]
    pub fn supports_game_build(&self, live_ver: &str) -> bool {
        build_matches(&self.target_game_version, &self.supported_game_versions, live_ver)
    }

    pub fn is_unbound(&self) -> bool {
        self.binding_mode.eq_ignore_ascii_case("unbound")
            || (self.target_instance_id.trim().is_empty() && self.game_id.trim().is_empty() && self.game_exe.trim().is_empty())
    }

    /// Strict schema gate for v2 Imugi Mod Packages (`pack.json`): MUST declare target instance + exe/key + server.
    pub fn validate_strict_binding(&self) -> Result<(), String> {
        validate_pack_id(&self.id)?;
        if self.target_instance_id.trim().is_empty() && self.game_id.trim().is_empty() {
            return Err("Package pack.json must specify 'target_instance_id' (target Game Instance)".into());
        }
        if self.game_exe.trim().is_empty() && self.game_key.trim().is_empty() {
            return Err("Package pack.json must specify 'game_exe' or 'game_key'".into());
        }
        if self.server.trim().is_empty() {
            return Err("Package pack.json must specify 'server' (e.g. JP, TW, KR, GLOBAL)".into());
        }
        Ok(())
    }

    /// Returns true if this language package targets the given Game AND Server (blocks Unbound & cross-server mismatch!).
    pub fn matches_game(&self, game: &GameInstance) -> bool {
        if self.is_unbound() { return false; }
        let g_srv = game.effective_server();
        let p_srv = if !self.server.trim().is_empty() {
            self.server.trim().to_ascii_uppercase()
        } else {
            crate::services::external_channel::infer_server_tag(&format!("{} {} {}", self.game_exe, self.id, self.source_lang))
        };
        if p_srv != "GLOBAL" && g_srv != "GLOBAL" && p_srv != g_srv { return false; }
        let explicit = self.binding_mode.eq_ignore_ascii_case("explicit");
        if !self.target_instance_id.trim().is_empty() {
            if self.target_instance_id.trim().eq_ignore_ascii_case(&game.id) {
                return true;
            }
            if explicit {
                return false;
            }
        }
        if !self.game_id.trim().is_empty() {
            if self.game_id.trim().eq_ignore_ascii_case(&game.id) {
                return true;
            }
            if explicit {
                return false;
            }
        }
        if !self.game_exe.trim().is_empty()
            && !game.executable_name.trim().is_empty()
            && !crate::services::catalog_service::is_generic_exe_name(&self.game_exe)
        {
            return self.game_exe.trim().eq_ignore_ascii_case(game.executable_name.trim());
        }
        if !self.game_key.trim().is_empty() && !game.game_key.trim().is_empty() && self.game_key.eq_ignore_ascii_case(&game.game_key) {
            return true;
        }
        if explicit { return false; }
        let g_toks = norm_tokens(&format!("{} {} {}", game.game_key, game.id, game.display_name));
        let p_toks = norm_tokens(&format!("{} {} {} {}", self.target_instance_id, self.game_id, self.id, self.name));
        if g_toks.is_empty() || p_toks.is_empty() { return false; }
        let overlap = g_toks.iter().filter(|t| p_toks.contains(t)).count();
        overlap >= g_toks.len().min(2)
    }
}

/// Explicitly binds an Unbound or Inferred local package in `packages/<pack_id>/pack.json` to a target Game Instance.
pub fn bind_package_to_instance(app_root: &Path, pack_id: &str, game: &GameInstance) -> Result<ModPackage, String> {
    validate_pack_id(pack_id)?;
    let p = package_dir(app_root, pack_id).join(PACK_META_FILE);
    let raw = fs::read_to_string(&p).map_err(|e| format!("Package '{pack_id}' not found: {e}"))?;
    let mut pkg: ModPackage = serde_json::from_str(crate::services::version_probe::strip_utf8_bom(&raw))
        .map_err(|e| format!("Corrupt pack.json: {e}"))?;
    pkg.schema_version = PACK_SCHEMA_V2.into();
    pkg.target_instance_id = game.id.clone();
    pkg.game_id = game.id.clone();
    pkg.game_key = if game.game_key.is_empty() { game.id.clone() } else { game.game_key.clone() };
    pkg.game_exe = game.executable_name.clone();
    pkg.server = game.effective_server();
    pkg.binding_mode = "explicit".into();
    save_package(app_root, &pkg)?;
    Ok(pkg)
}

pub fn packages_root(app_root: &Path) -> PathBuf { app_root.join(DEFAULT_PACKAGES_DIR) }
pub fn package_dir(app_root: &Path, pack_id: &str) -> PathBuf { packages_root(app_root).join(pack_id) }

fn validate_pack_id(id: &str) -> Result<(), String> {
    let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if ok { Ok(()) } else { Err(format!("Invalid package id '{id}'")) }
}

fn validate_pkg_rel_paths(pdir: &Path, pkg: &ModPackage) -> Result<(), String> {
    for (field, opt) in [
        ("master_path", pkg.master_path.as_deref()),
        ("override_dir", pkg.override_dir.as_deref()),
        ("fonts_dir", pkg.fonts_dir.as_deref()),
    ] {
        if let Some(rel) = opt.map(str::trim).filter(|s| !s.is_empty()) {
            crate::services::backup_service::safe_child_path(pdir, rel)
                .map_err(|_| format!("Blocked unsafe {field} in pack.json: {rel}"))?;
        }
    }
    Ok(())
}

pub fn save_package(app_root: &Path, pkg: &ModPackage) -> Result<PathBuf, String> {
    validate_pack_id(&pkg.id)?;
    let dir = package_dir(app_root, &pkg.id);
    validate_pkg_rel_paths(&dir, pkg)?;
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
    let path = dir.join(PACK_META_FILE);
    let tmp = dir.join(format!("{PACK_META_FILE}.tmp.{}", std::process::id()));
    let json = serde_json::to_string_pretty(pkg).map_err(|e| e.to_string())?;
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(path)
}

pub fn load_all_packages(app_root: &Path) -> Vec<ModPackage> {
    let root = packages_root(app_root);
    let Ok(ents) = fs::read_dir(&root) else { return Vec::new(); };
    let mut out = Vec::new();
    for ent in ents.flatten() {
        let ent_dir = ent.path();
        let Some(dir_name) = ent.file_name().to_str().map(String::from) else { continue; };
        let p = ent_dir.join(PACK_META_FILE);
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                let clean = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
                if let Ok(mut pkg) = serde_json::from_str::<ModPackage>(clean) {
                    if validate_pack_id(&pkg.id).is_err() || pkg.id != dir_name {
                        continue;
                    }
                    if check_hub_compatibility(pkg.min_hub_version.as_deref(), &pkg.required_features).is_err() {
                        continue;
                    }
                    // Self-heal stale master_sha256 in pack.json from verified pack_manifest.json (<1 KB read).
                    if let Some(ref rel) = pkg.master_path {
                        let mf_p = ent_dir.join("pack").join("pack_manifest.json");
                        if let Ok(mf_raw) = fs::read_to_string(&mf_p) {
                            if let Ok(mf_val) = serde_json::from_str::<serde_json::Value>(mf_raw.trim_start_matches('\u{feff}')) {
                                let key = rel.replace('\\', "/");
                                if let Some(sha) = mf_val.get("files").and_then(|f| f.get(&key)).and_then(|v| v.as_str()).filter(|s| s.len() == 64) {
                                    pkg.master_sha256 = Some(sha.to_string());
                                }
                            }
                        }
                    }
                    // Self-heal legacy overlay pack.json stamped with default_package build (e.g. 3538223) when
                    // pack/override actually ships a raw_base_package manifest (e.g. 35381908).
                    if pkg.master_path.is_none() {
                        if let Some(ov_rel) = pkg.override_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                            if let Ok(ov_dir) = crate::services::backup_service::safe_child_path(&ent_dir, ov_rel) {
                                if ov_dir.is_dir() {
                                    let (primary_ver, default_ver) = scan_overlay_manifest_versions(&ov_dir);
                                    if let (Some(primary), Some(def_v)) = (primary_ver, default_ver) {
                                        if !primary.eq_ignore_ascii_case(&def_v)
                                            && pkg.target_game_version.trim().eq_ignore_ascii_case(&def_v)
                                        {
                                            pkg.target_game_version = primary;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    out.push(pkg);
                }
            }
        }
    }
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    out
}

pub fn delete_package(app_root: &Path, pack_id: &str) -> Result<(), String> {
    validate_pack_id(pack_id)?;
    let dir = package_dir(app_root, pack_id);
    if dir.is_dir() { fs::remove_dir_all(&dir).map_err(|e| e.to_string())?; }
    Ok(())
}

/// Builds the complete, game-filtered list of selectable Language Mod Packs for one Game.
/// Combines: (1) matching installed packages from `packages/`, and (2) built-in `languages` in `instances/<game>/pack/langs/`.
pub fn packs_for_game(app_root: &Path, game: &GameInstance, all_pkgs: &[ModPackage]) -> Vec<GamePackOption> {
    let inst_root = instance::resolve_instance_root(app_root, game);
    let mut out = Vec::new();

    for lp in &game.languages {
        let m_abs = instance::resolve_app_path(&inst_root, &lp.master_path);
        out.push(GamePackOption {
            pack_id: format!("builtin:{}", lp.code),
            label: lp.label.clone(),
            lang_code: lp.code.clone(),
            author: if game.author.is_empty() { "local".into() } else { game.author.clone() },
            version: if game.pack_version.is_empty() { "1.0".into() } else { game.pack_version.clone() },
            target_game_version: String::new(),
            supported_game_versions: Vec::new(),
            server: game.effective_server(),
            source_kind: "Built-in".into(),
            ready_to_patch: m_abs.is_file(),
            master_abs: Some(m_abs),
            override_abs: None,
            fonts_root: inst_root.clone(),
            use_thai_shaper: lp.use_thai_shaper,
            master_sha256: None,
            translation_source: None,
            icon_abs: None,
        });
    }

    for pkg in all_pkgs.iter().filter(|p| p.matches_game(game)) {
        let pdir = package_dir(app_root, &pkg.id);
        let m_abs = pkg.master_path.as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|rel| crate::services::backup_service::safe_child_path(&pdir, rel).ok())
            .filter(|p| p.is_file());
        let ov_abs = pkg.override_dir.as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|rel| crate::services::backup_service::safe_child_path(&pdir, rel).ok())
            .filter(|p| p.is_dir());
        let fonts_root = pkg.fonts_dir.as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|rel| crate::services::backup_service::safe_child_path(&pdir, rel).ok())
            .map(|_| pdir.clone())
            .unwrap_or_else(|| inst_root.clone());
        let icon_abs = resolve_pack_icon_path(&pdir);
        out.push(GamePackOption {
            pack_id: pkg.id.clone(),
            label: pkg.name.clone(),
            lang_code: pkg.target_lang.clone(),
            author: if pkg.author.is_empty() { "external".into() } else { pkg.author.clone() },
            version: if pkg.pack_version.is_empty() { "1.0".into() } else { pkg.pack_version.clone() },
            target_game_version: pkg.target_game_version.clone(),
            supported_game_versions: pkg.supported_game_versions.clone(),
            server: if pkg.server.is_empty() { game.effective_server() } else { pkg.server.clone() },
            source_kind: "Package".into(),
            ready_to_patch: m_abs.is_some() || ov_abs.is_some(),
            master_abs: m_abs,
            override_abs: ov_abs,
            fonts_root,
            use_thai_shaper: pkg.use_thai_shaper || pkg.target_lang.eq_ignore_ascii_case("th"),
            master_sha256: pkg.master_sha256.clone(),
            translation_source: pkg.translation_source.clone(),
            icon_abs,
        });
    }
    out
}

/// Resolves the currently selected `GamePackOption` for a game (falls back to active_lang or first ready option).
pub fn resolve_selected_pack(app_root: &Path, game: &GameInstance, all_pkgs: &[ModPackage]) -> Option<GamePackOption> {
    let opts = packs_for_game(app_root, game, all_pkgs);
    if let Some(ref want) = game.active_pack_id {
        if let Some(found) = opts.iter().find(|o| o.pack_id.eq_ignore_ascii_case(want)) {
            return Some(found.clone());
        }
    }
    let fallback_lang = game.active_lang.as_deref().unwrap_or(&game.target_lang);
    opts.iter()
        .find(|o| o.lang_code.eq_ignore_ascii_case(fallback_lang))
        .or_else(|| opts.first())
        .cloned()
}

pub fn clean_pack_slug(raw: &str, fallback: &str) -> String {
    let s: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let trimmed = s.trim_matches('-').to_string();
    if trimmed.is_empty() { fallback.into() } else { trimmed }
}

fn infer_lang_code(hint: &str) -> String {
    let low = hint.to_ascii_lowercase();
    for (needle, code) in [("thai", "th"), ("english", "en"), ("vietnamese", "vi"), ("indonesian", "id"), ("korean", "ko"), ("chinese", "zh")] {
        if low.contains(needle) { return code.into(); }
    }
    if low.ends_with("-th") || low.contains("_th") { return "th".into(); }
    "en".into()
}

/// Walks an overlay payload directory and extracts `(primary_raw_ver, default_pkg_ver)` without
/// letting an alphabetically earlier `default_package` manifest shadow `raw_base_package`.
fn scan_overlay_manifest_versions(root: &Path) -> (Option<String>, Option<String>) {
    fn keep_latest(slot: &mut Option<String>, cand: &str) {
        if cand.is_empty() || !cand.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        let replace = match slot.as_deref() {
            None => true,
            Some(cur) => cand.parse::<u64>().unwrap_or(0) > cur.parse::<u64>().unwrap_or(0),
        };
        if replace {
            *slot = Some(cand.to_string());
        }
    }
    fn walk(dir: &Path, raw_base: &mut Option<String>, raw_stream: &mut Option<String>, def_pkg: &mut Option<String>) {
        let Ok(rd) = fs::read_dir(dir) else { return; };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                walk(&p, raw_base, raw_stream, def_pkg);
            } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if let Some(rest) = name.strip_prefix("0release_raw_base_package_").and_then(|s| s.strip_suffix(".bytes")) {
                    keep_latest(raw_base, rest);
                } else if let Some(rest) = name.strip_prefix("0release_raw_streaming_package_").and_then(|s| s.strip_suffix(".bytes")) {
                    keep_latest(raw_stream, rest);
                } else if let Some(rest) = name.strip_prefix("0release_default_package_").and_then(|s| s.strip_suffix(".bytes")) {
                    keep_latest(def_pkg, rest);
                }
            }
        }
    }
    let (mut raw_base, mut raw_stream, mut def_pkg) = (None, None, None);
    walk(root, &mut raw_base, &mut raw_stream, &mut def_pkg);
    (raw_base.or(raw_stream), def_pkg)
}

fn detect_overlay_build_ver(root: &Path, stem: &str) -> String {
    let (primary, fallback) = scan_overlay_manifest_versions(root);
    if let Some(v) = primary.or(fallback) {
        return v;
    }
    stem.split(|c: char| !c.is_ascii_digit())
        .rev()
        .find(|t| (5..=8).contains(&t.len()))
        .unwrap_or("")
        .to_string()
}

fn find_readme_summary(dir: &Path) -> Option<(PathBuf, String)> {
    let rd = fs::read_dir(dir).ok()?;
    for ent in rd.flatten() {
        let p = ent.path();
        let name = ent.file_name().to_string_lossy().to_ascii_lowercase();
        if p.is_file() && name.starts_with("readme") && (name.ends_with(".txt") || name.ends_with(".md")) {
            let summary = fs::read_to_string(&p).ok()
                .and_then(|raw| raw.trim_start_matches('\u{feff}').lines().map(str::trim).find(|l| !l.is_empty()).map(String::from))
                .unwrap_or_default();
            return Some((p, summary));
        }
    }
    None
}

static PKG_STAGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn next_pkg_stage_dir(root: &Path, prefix: &str) -> PathBuf {
    let seq = PKG_STAGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    root.join(format!("{prefix}_{}_{seq}", std::process::id()))
}

fn write_pkg_meta_in_dir(dir: &Path, pkg: &ModPackage) -> Result<(), String> {
    validate_pack_id(&pkg.id)?;
    validate_pkg_rel_paths(dir, pkg)?;
    let json = serde_json::to_string_pretty(pkg).map_err(|e| e.to_string())?;
    crate::services::backup_service::atomic_write_bytes(&dir.join(PACK_META_FILE), json.as_bytes())
}

pub(crate) fn atomic_swap_dir(stage_dir: &Path, final_dir: &Path) -> Result<(), String> {
    let parent = final_dir
        .parent()
        .ok_or_else(|| format!("Invalid destination directory: {}", final_dir.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed creating parent {}: {e}", parent.display()))?;
    let bak_dir = next_pkg_stage_dir(parent, ".bak_swap");
    if bak_dir.exists() {
        let _ = fs::remove_dir_all(&bak_dir);
    }
    let had_old = final_dir.exists();
    if had_old {
        fs::rename(final_dir, &bak_dir)
            .map_err(|e| format!("Failed preparing atomic swap for {}: {e}", final_dir.display()))?;
    }
    if let Err(e) = fs::rename(stage_dir, final_dir) {
        if had_old {
            let _ = fs::rename(&bak_dir, final_dir);
        }
        return Err(format!("Failed activating {}: {e}", final_dir.display()));
    }
    if had_old && bak_dir.exists() {
        let _ = fs::remove_dir_all(&bak_dir);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn try_stage_overlay_zip(
    app_root: &Path,
    stage_root: &Path,
    src_path: &Path,
    target_game: Option<&GameInstance>,
    channel_url: Option<&str>,
    author_hint: Option<&str>,
    version_hint: Option<&str>,
    game_ver_hint: Option<&str>,
) -> Result<Option<(ModPackage, Option<GameInstance>, String)>, String> {
    use crate::services::instance_service;

    // Unwrap a single outer wrapper directory unless it is already *_Data / override / files
    let mut scan_root = stage_root.to_path_buf();
    if let Ok(rd) = fs::read_dir(&scan_root) {
        let ents: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        if ents.len() == 1 && ents[0].is_dir() {
            let nm = ents[0].file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
            if !nm.ends_with("_data") && nm != "override" && nm != "files" {
                scan_root = ents[0].clone();
            }
        }
    }

    let child_dirs: Vec<(String, PathBuf)> = fs::read_dir(&scan_root).ok()
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let p = e.path();
                    p.is_dir().then(|| (e.file_name().to_string_lossy().to_string(), p))
                })
                .collect()
        })
        .unwrap_or_default();
    let data_dirs: Vec<&(String, PathBuf)> = child_dirs.iter()
        .filter(|(n, _)| n.to_ascii_lowercase().ends_with("_data"))
        .collect();

    let (matched_game, src_overlay_dir, preserve_data_folder_name): (GameInstance, PathBuf, Option<String>) =
        if !data_dirs.is_empty() {
            if let Some(g) = target_game {
                let Some((_, found_dir)) = data_dirs.iter().find(|(n, _)| n.eq_ignore_ascii_case(&g.data_dir_name)) else {
                    let found_list: Vec<&str> = data_dirs.iter().map(|(n, _)| n.as_str()).collect();
                    return Err(format!(
                        "Mod archive targets '{}', which does not match '{}' (expects '{}')",
                        found_list.join(", "), g.display_name, g.data_dir_name
                    ));
                };
                (g.clone(), found_dir.clone(), Some(g.data_dir_name.clone()))
            } else {
                let all_games = instance::load_all_instances(app_root).unwrap_or_default();
                let found_pair = data_dirs.iter().find_map(|(n, p)| {
                    all_games.iter()
                        .find(|g| !g.data_dir_name.is_empty() && g.data_dir_name.eq_ignore_ascii_case(n))
                        .map(|g| (g.clone(), p.clone(), Some(g.data_dir_name.clone())))
                });
                let Some(pair) = found_pair else { return Ok(None); };
                pair
            }
        } else if let Some((_, ov_dir)) = child_dirs.iter().find(|(n, _)| n.eq_ignore_ascii_case("override") || n.eq_ignore_ascii_case("files")) {
            let Some(g) = target_game else { return Ok(None); };
            (g.clone(), ov_dir.clone(), None)
        } else {
            return Ok(None);
        };

    let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("overlay-mod");
    let readme = find_readme_summary(&scan_root).or_else(|| find_readme_summary(stage_root));
    let lang_hint = format!(
        "{stem} {}",
        readme.as_ref().map(|(p, s)| format!("{} {s}", p.file_name().unwrap_or_default().to_string_lossy())).unwrap_or_default()
    );
    let tgt = infer_lang_code(&lang_hint);
    let build_ver = game_ver_hint.map(str::trim).filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| detect_overlay_build_ver(&src_overlay_dir, stem));
    let pack_id = clean_pack_slug(stem, &format!("{}-{tgt}-overlay", matched_game.id));
    let pdir = package_dir(app_root, &pack_id);
    let stage_dst = next_pkg_stage_dir(&packages_root(app_root), ".staging_pkg_dst");
    if stage_dst.exists() { let _ = fs::remove_dir_all(&stage_dst); }
    let ov_dst = match &preserve_data_folder_name {
        Some(dname) => stage_dst.join("pack").join("override").join(dname),
        None => stage_dst.join("pack").join("override"),
    };
    let build_res = (|| -> Result<(ModPackage, usize), String> {
        instance_service::copy_dir_filtered(&src_overlay_dir, &src_overlay_dir, &ov_dst)?;
        if let Some((ref rp, _)) = readme {
            let rname = rp.file_name().unwrap_or_default();
            let _ = fs::copy(rp, stage_dst.join(rname));
        }

        let pack_ver = version_hint.map(str::trim).filter(|s| !s.is_empty())
            .or_else(|| (!build_ver.is_empty()).then_some(build_ver.as_str()))
            .unwrap_or("1.0")
            .to_string();
        let mut mf_inst = matched_game.clone();
        mf_inst.id = pack_id.clone();
        mf_inst.pack_version = pack_ver.clone();
        let mf = instance_service::build_pack_manifest(&stage_dst, &mf_inst, &build_ver)?;
        let file_cnt = mf.files.len();

        let display_name = readme.as_ref()
            .map(|(_, s)| s.trim())
            .filter(|s| !s.is_empty() && s.chars().count() <= 64)
            .map(String::from)
            .unwrap_or_else(|| stem.replace('_', " "));
        let desc = format!(
            "Direct game overlay mod ({file_cnt} file(s), matched '{}'{})",
            preserve_data_folder_name.as_deref().unwrap_or("override"),
            if build_ver.is_empty() { String::new() } else { format!(", Build {build_ver}") }
        );
        let pkg = ModPackage {
            schema_version: PACK_SCHEMA_V2.into(),
            id: pack_id.clone(),
            name: display_name,
            author: author_hint.unwrap_or("local-mod").into(),
            target_instance_id: matched_game.id.clone(),
            game_id: matched_game.id.clone(),
            game_key: if matched_game.game_key.is_empty() { matched_game.id.clone() } else { matched_game.game_key.clone() },
            game_exe: matched_game.executable_name.clone(),
            server: matched_game.effective_server(),
            binding_mode: "explicit".into(),
            source_lang: matched_game.source_lang.clone(),
            target_lang: tgt.clone(),
            pack_version: pack_ver,
            target_game_version: build_ver.clone(),
            supported_game_versions: Vec::new(),
            use_thai_shaper: tgt.eq_ignore_ascii_case("th"),
            master_path: None,
            override_dir: Some("pack/override".into()),
            fonts_dir: None,
            channel_url: channel_url.map(String::from),
            master_sha256: None,
            translation_source: Some(format!("Overlay Mod ({file_cnt} files)")),
            description: desc,
            min_hub_version: None,
            required_features: Vec::new(),
        };
        write_pkg_meta_in_dir(&stage_dst, &pkg)?;
        atomic_swap_dir(&stage_dst, &pdir)?;
        Ok((pkg, file_cnt))
    })();
    if build_res.is_err() && stage_dst.exists() {
        let _ = fs::remove_dir_all(&stage_dst);
    }
    let (pkg, file_cnt) = build_res?;
    let bld_note = if build_ver.is_empty() { String::new() } else { format!(" · Build {build_ver}") };
    Ok(Some((
        pkg,
        None,
        format!("Imported & structured overlay pack '{pack_id}' ({file_cnt} file(s) -> {}{bld_note})", matched_game.display_name),
    )))
}

/// Installs a Language Mod Package (v2 `pack.json` `.imugi.zip`, legacy `.imugi.zip`, plain `.zip`, or `translation_master.json`).
/// Enforces strict target-instance binding on v2 packs; marks plain unknown packs as `unbound` (never silently guesses wrong!).
pub fn install_package_from_file(
    app_root: &Path, src_path: &Path, target_game: Option<&GameInstance>,
    channel_url: Option<&str>, author_hint: Option<&str>, version_hint: Option<&str>, game_ver_hint: Option<&str>,
) -> Result<(ModPackage, Option<GameInstance>, String), String> {
    use crate::services::{backup_service, instance_service};
    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
    let ext = src_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();

    // 1. Direct JSON: either translation_master.json or instance.json
    if ext == "json" {
        let raw = fs::read_to_string(src_path).map_err(|e| e.to_string())?;
        let val: serde_json::Value = serde_json::from_str(crate::services::version_probe::strip_utf8_bom(&raw))
            .map_err(|e| format!("Invalid JSON: {e}"))?;
        if val.get("entries").is_some() {
            let tgt = val.get("target_lang").and_then(|x| x.as_str()).filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase()).unwrap_or_else(|| infer_lang_code(&src_path.to_string_lossy()));
            let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("local-pack");
            let hdr_inst = val.get("target_instance_id").or_else(|| val.get("profile_id")).and_then(|x| x.as_str()).unwrap_or("");
            let hdr_exe = val.get("game_exe").and_then(|x| x.as_str()).unwrap_or("");
            let g_id = target_game.map(|g| g.id.clone()).unwrap_or_else(|| hdr_inst.to_string());
            let g_exe = target_game.map(|g| g.executable_name.clone()).unwrap_or_else(|| hdr_exe.to_string());
            let g_key = target_game.map(|g| g.game_key.clone()).unwrap_or_default();
            let bound = !g_id.is_empty() || !g_exe.is_empty();
            let pack_id = clean_pack_slug(&format!("{}-{}-{}", if g_id.is_empty() { stem } else { &g_id }, tgt, stem), "local-pack");
            let pdir = package_dir(app_root, &pack_id);
            let stage_dst = next_pkg_stage_dir(&packages_root(app_root), ".staging_pkg_dst");
            fs::create_dir_all(&stage_dst).map_err(|e| e.to_string())?;
            let staged_res = (|| -> Result<ModPackage, String> {
                fs::copy(src_path, stage_dst.join("translation_master.json")).map_err(|e| e.to_string())?;
                let pkg = ModPackage {
                    schema_version: PACK_SCHEMA_V2.into(), id: pack_id.clone(), name: format!("{} ({})", stem, tgt.to_uppercase()),
                    author: author_hint.unwrap_or("local").into(), target_instance_id: g_id.clone(), game_id: g_id, game_key: g_key, game_exe: g_exe,
                    server: target_game.map(|g| g.effective_server()).unwrap_or_else(|| "GLOBAL".into()),
                    binding_mode: if bound { "explicit" } else { "unbound" }.into(),
                    source_lang: target_game.map(|g| g.source_lang.clone()).unwrap_or_else(|| "jp".into()), target_lang: tgt.clone(),
                    pack_version: version_hint.unwrap_or("1.0").into(), target_game_version: game_ver_hint.unwrap_or("").into(), supported_game_versions: Vec::new(),
                    use_thai_shaper: tgt.eq_ignore_ascii_case("th"), master_path: Some("translation_master.json".into()), override_dir: None, fonts_dir: None,
                    channel_url: channel_url.map(String::from), master_sha256: backup_service::file_sha256_hex(&stage_dst.join("translation_master.json")).ok(),
                    translation_source: None,
                    description: format!("Imported from {}", src_path.file_name().unwrap_or_default().to_string_lossy()),
                    min_hub_version: None,
                    required_features: Vec::new(),
                };
                write_pkg_meta_in_dir(&stage_dst, &pkg)?;
                atomic_swap_dir(&stage_dst, &pdir)?;
                Ok(pkg)
            })();
            if staged_res.is_err() && stage_dst.exists() {
                let _ = fs::remove_dir_all(&stage_dst);
            }
            let pkg = staged_res?;
            let note = if bound { format!("Installed language package '{pack_id}' into packages/") } else { format!("Installed unbound package '{pack_id}' — bind it to an Instance under Language Packs -> Config -> Import") };
            return Ok((pkg, None, note));
        }
        let inst = instance_service::import_instance_file(app_root, src_path)?;
        let pkg = ModPackage {
            schema_version: PACK_SCHEMA_V2.into(), id: inst.id.clone(), name: inst.display_name.clone(), author: inst.author.clone(),
            target_instance_id: inst.id.clone(), game_id: inst.id.clone(), game_key: inst.game_key.clone(), game_exe: inst.executable_name.clone(),
            server: inst.effective_server(), binding_mode: "explicit".into(), source_lang: inst.source_lang.clone(), target_lang: inst.target_lang.clone(),
            pack_version: inst.pack_version.clone(), target_game_version: String::new(), supported_game_versions: Vec::new(), use_thai_shaper: inst.target_lang.eq_ignore_ascii_case("th"),
            master_path: None, override_dir: None, fonts_dir: None, channel_url: inst.channel_url.clone(), master_sha256: None, translation_source: None, description: inst.description.clone(),
            min_hub_version: None, required_features: Vec::new(),
        };
        return Ok((pkg, Some(inst), "Imported Instance JSON".into()));
    }
    if ext != "zip" { return Err("Unsupported file type (expected .imugi.zip, .zip, or .json)".into()); }

    // 2. Zip archive: extract safely into unique staging dir and validate STRIDE allowlist
    let tmp_stage = next_pkg_stage_dir(&packages_root(app_root), ".staging_pkg");
    let res = (|| -> Result<(ModPackage, Option<GameInstance>, String), String> {
        instance_service::run_ps_unzip(src_path, &tmp_stage)?;
        instance_service::validate_extracted_tree(&tmp_stage)?;
        let find_root = |fname: &str| {
            if tmp_stage.join(fname).is_file() { Some(tmp_stage.clone()) }
            else { fs::read_dir(&tmp_stage).ok().and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.join(fname).is_file())) }
        };

        // 2A. Standalone Imugi v2 Mod Package (`pack.json` at root, STRICT target_instance binding!)
        if let Some(v2_root) = find_root(PACK_META_FILE) {
            instance_service::verify_pack_manifest(&v2_root)?;
            let raw_meta = fs::read_to_string(v2_root.join(PACK_META_FILE)).map_err(|e| e.to_string())?;
            let mut pkg: ModPackage = serde_json::from_str(crate::services::version_probe::strip_utf8_bom(&raw_meta))
                .map_err(|e| format!("Invalid pack.json: {e}"))?;
            check_hub_compatibility(pkg.min_hub_version.as_deref(), &pkg.required_features)?;
            pkg.binding_mode = "explicit".into();
            pkg.validate_strict_binding()?;
            let pdir = package_dir(app_root, &pkg.id);
            validate_pkg_rel_paths(&pdir, &pkg)?;
            let stage_dst = next_pkg_stage_dir(&packages_root(app_root), ".staging_pkg_dst");
            fs::create_dir_all(&stage_dst).map_err(|e| e.to_string())?;
            let swap_res = (|| -> Result<(), String> {
                if v2_root.join("pack").is_dir() {
                    instance_service::copy_dir_filtered(&v2_root, &v2_root.join("pack"), &stage_dst.join("pack"))?;
                }
                if let Some(ref rel) = pkg.master_path {
                    if let Ok(mp) = backup_service::safe_child_path(&stage_dst, rel) {
                        if mp.is_file() {
                            if let Ok(live_sha) = backup_service::file_sha256_hex(&mp) {
                                pkg.master_sha256 = Some(live_sha);
                            }
                        }
                    }
                }
                if let Some(u) = channel_url {
                    pkg.channel_url = Some(u.to_string());
                }
                write_pkg_meta_in_dir(&stage_dst, &pkg)?;
                atomic_swap_dir(&stage_dst, &pdir)
            })();
            if swap_res.is_err() && stage_dst.exists() {
                let _ = fs::remove_dir_all(&stage_dst);
            }
            swap_res?;
            return Ok((pkg.clone(), None, format!("Installed package '{}' (target: {} · {})", pkg.name, pkg.target_instance_id, pkg.server)));
        }

        // 2B. Legacy native `.imugi.zip` (`instance.json` at root)
        if let Some(pkg_root) = find_root(instance::INSTANCE_MANIFEST_FILE) {
            instance_service::verify_pack_manifest(&pkg_root)?;
            let incoming = instance::load_profile_file(&pkg_root.join(instance::INSTANCE_MANIFEST_FILE))?;
            let existing_games = instance::load_all_instances(app_root).unwrap_or_default();
            let matched_game = existing_games.iter()
                .find(|g| g.id.eq_ignore_ascii_case(&incoming.id))
                .or_else(|| {
                    (!crate::services::catalog_service::is_generic_exe_name(&incoming.executable_name))
                        .then(|| existing_games.iter().find(|g| g.executable_name.eq_ignore_ascii_case(&incoming.executable_name)))
                        .flatten()
                });
            let new_game = if matched_game.is_none() { Some(instance_service::import_instance_file(app_root, src_path)?) } else { None };
            let pack_id = clean_pack_slug(&format!("{}-{}", incoming.id, incoming.target_lang), &incoming.id);
            let pdir = package_dir(app_root, &pack_id);
            let stage_dst = next_pkg_stage_dir(&packages_root(app_root), ".staging_pkg_dst");
            fs::create_dir_all(&stage_dst).map_err(|e| e.to_string())?;
            let staged_res = (|| -> Result<ModPackage, String> {
                if pkg_root.join("pack").is_dir() {
                    instance_service::copy_dir_filtered(&pkg_root, &pkg_root.join("pack"), &stage_dst.join("pack"))?;
                }
                let (lcode, rel_m, thai) = incoming.effective_language_spec(None);
                let has_fonts = stage_dst.join("pack").join("fonts").is_dir();
                let gid = matched_game.map(|g| g.id.clone()).unwrap_or_else(|| incoming.id.clone());
                let pkg = ModPackage {
                    schema_version: PACK_SCHEMA_V2.into(), id: pack_id, name: format!("{} ({})", incoming.display_name, lcode.to_uppercase()),
                    author: incoming.author.clone(), target_instance_id: gid.clone(), game_id: gid, game_key: incoming.game_key.clone(),
                    game_exe: incoming.executable_name.clone(), server: incoming.effective_server(), binding_mode: "explicit".into(),
                    source_lang: incoming.source_lang.clone(), target_lang: lcode, pack_version: incoming.pack_version.clone(),
                    target_game_version: game_ver_hint.unwrap_or("").into(), supported_game_versions: Vec::new(), use_thai_shaper: thai, master_path: Some(rel_m.clone()), override_dir: None,
                    fonts_dir: if has_fonts { Some("pack/fonts".into()) } else { None }, channel_url: channel_url.map(String::from).or(incoming.channel_url.clone()),
                    master_sha256: backup_service::safe_child_path(&stage_dst, &rel_m).ok().and_then(|p| backup_service::file_sha256_hex(&p).ok()), translation_source: None, description: incoming.description.clone(),
                    min_hub_version: None, required_features: Vec::new(),
                };
                write_pkg_meta_in_dir(&stage_dst, &pkg)?;
                atomic_swap_dir(&stage_dst, &pdir)?;
                Ok(pkg)
            })();
            if staged_res.is_err() && stage_dst.exists() {
                let _ = fs::remove_dir_all(&stage_dst);
            }
            let pkg = staged_res?;
            return Ok((pkg, new_game, format!("Installed package '{}' (v{})", incoming.display_name, incoming.pack_version)));
        }

        // 2C. Direct Game Overlay Mod `.zip` (e.g. `AzurPromiliaJP_Data/.res/...` or `override/`) -> strict game match + auto-structure into v2 `pack/override/`!
        if let Some(staged_overlay) = try_stage_overlay_zip(
            app_root, &tmp_stage, src_path, target_game, channel_url, author_hint, version_hint, game_ver_hint,
        )? {
            return Ok(staged_overlay);
        }

        // 2D. Plain external `.zip` (no `pack.json` / `instance.json` / overlay tree) -> explicit if target_game, inferred if strong slug, else UNBOUND!
        let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("external-pack");
        let pack_id = clean_pack_slug(channel_url.and_then(|u| u.split('/').nth(4)).unwrap_or(stem), "external-pack");
        let pdir = package_dir(app_root, &pack_id);
        let stage_dst = next_pkg_stage_dir(&packages_root(app_root), ".staging_pkg_dst");
        let staged_res = (|| -> Result<(ModPackage, &'static str), String> {
            instance_service::copy_dir_filtered(&tmp_stage, &tmp_stage, &stage_dst.join("upstream"))?;
            let tgt = infer_lang_code(&format!("{pack_id} {stem}"));
            let master_rel = ["upstream/translation_master.json", "translation_master.json"].into_iter().find(|r| stage_dst.join(r).is_file()).map(String::from);
            let has_slug_hint = norm_tokens(&pack_id).len() >= 2;
            let (bmode, t_id, g_exe, srv) = if let Some(g) = target_game {
                ("explicit", g.id.clone(), g.executable_name.clone(), g.effective_server())
            } else if has_slug_hint {
                ("inferred", String::new(), String::new(), crate::services::external_channel::infer_server_tag(&format!("{pack_id} {}", channel_url.unwrap_or(""))))
            } else {
                ("unbound", String::new(), String::new(), "GLOBAL".into())
            };
            let pkg = ModPackage {
                schema_version: PACK_SCHEMA_V2.into(), id: pack_id.clone(), name: pack_id.replace('-', " "),
                author: author_hint.unwrap_or("external").into(), target_instance_id: t_id.clone(),
                game_id: if bmode == "inferred" { pack_id.clone() } else { t_id }, game_key: String::new(), game_exe: g_exe, server: srv,
                binding_mode: bmode.into(), source_lang: "jp".into(), target_lang: tgt.clone(),
                pack_version: version_hint.unwrap_or("1.0").into(), target_game_version: game_ver_hint.unwrap_or("").into(), supported_game_versions: Vec::new(),
                use_thai_shaper: tgt.eq_ignore_ascii_case("th"), master_path: master_rel.clone(), override_dir: None, fonts_dir: None, channel_url: channel_url.map(String::from),
                master_sha256: master_rel.as_deref().and_then(|r| backup_service::file_sha256_hex(&stage_dst.join(r)).ok()),
                translation_source: None,
                description: "External package (verified SHA-256 + allowlist)".into(),
                min_hub_version: None,
                required_features: Vec::new(),
            };
            write_pkg_meta_in_dir(&stage_dst, &pkg)?;
            atomic_swap_dir(&stage_dst, &pdir)?;
            Ok((pkg, bmode))
        })();
        if staged_res.is_err() && stage_dst.exists() {
            let _ = fs::remove_dir_all(&stage_dst);
        }
        let (pkg, bmode) = staged_res?;
        let note = if bmode == "unbound" { format!("Installed unbound package '{pack_id}' — bind it to an Instance under Language Packs -> Config -> Import") } else { format!("Installed external package '{pack_id}'") };
        Ok((pkg, None, note))
    })();
    let _ = fs::remove_dir_all(&tmp_stage);
    res
}

/// Downloads a channel package (native or external), enforces origin isolation & mandatory SHA-256, and installs into `packages/`.
#[cfg(test)]
pub fn install_package_from_channel_url(app_root: &Path, channel_url: &str) -> Result<(ModPackage, Option<GameInstance>, String), String> {
    install_package_from_channel_url_with_progress(app_root, channel_url, &mut |_, _| {})
}

/// Same as `install_package_from_channel_url` with continuous download/verify/extract progress (`0.0..=1.0`).
pub fn install_package_from_channel_url_with_progress(
    app_root: &Path,
    channel_url: &str,
    on_progress: &mut dyn FnMut(f32, &str),
) -> Result<(ModPackage, Option<GameInstance>, String), String> {
    use crate::services::{backup_service, instance_service, security};
    on_progress(0.06, "Fetching channel manifest...");
    let ch = instance_service::fetch_channel(channel_url)?;
    check_hub_compatibility(ch.min_hub_version.as_deref(), &ch.required_features)?;
    security::enforce_origin_isolation(channel_url, &ch.bundle_url)?;
    if channel_url.trim().starts_with("https://") {
        security::validate_sha256_hex(&ch.bundle_sha256)?;
    }
    on_progress(0.10, "Downloading Language Package...");
    let bytes = instance_service::read_url_bytes_with_progress(&ch.bundle_url, "120", &mut |dl| {
        let pct = (dl * 100.0).round() as u32;
        on_progress(0.10 + dl * 0.62, &format!("Downloading Language Package ({pct}%)..."));
    })?;
    let _io_guard = crate::services::addon_service::acquire_io_op_guard();
    let tmp_dir = next_pkg_stage_dir(&packages_root(app_root), ".tmp_dl");
    fs::create_dir_all(&tmp_dir).map_err(|e| e.to_string())?;
    let tmp_zip = tmp_dir.join(format!("{}.zip", clean_pack_slug(&ch.id, "pack")));
    fs::write(&tmp_zip, &bytes).map_err(|e| e.to_string())?;
    on_progress(0.76, "Verifying SHA-256 checksum...");
    let actual_sha = backup_service::file_sha256_hex(&tmp_zip)?;
    if !ch.bundle_sha256.trim().is_empty() && !actual_sha.eq_ignore_ascii_case(ch.bundle_sha256.trim()) {
        let _ = fs::remove_file(&tmp_zip);
        return Err(format!("SHA-256 mismatch! expected {} got {}", ch.bundle_sha256, actual_sha));
    }
    on_progress(0.84, "Extracting & validating package files...");
    let author = channel_url.trim().trim_start_matches("https://").split('/').nth(1);
    let res = install_package_from_file(app_root, &tmp_zip, None, Some(channel_url), author, Some(&ch.pack_version), Some(&ch.target_game_version));
    let _ = fs::remove_dir_all(&tmp_dir);
    if res.is_ok() {
        on_progress(0.97, "Finalizing package...");
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn sample_pkg(id: &str, t_id: &str, exe: &str, srv: &str, mode: &str) -> ModPackage {
        ModPackage {
            schema_version: PACK_SCHEMA_V2.into(), id: id.into(), name: id.into(), author: "dev".into(),
            target_instance_id: t_id.into(), game_id: t_id.into(), game_key: String::new(), game_exe: exe.into(),
            server: srv.into(), binding_mode: mode.into(), source_lang: "jp".into(), target_lang: "th".into(),
            pack_version: "1.0".into(), target_game_version: "100".into(), supported_game_versions: Vec::new(), use_thai_shaper: true,
            master_path: None, override_dir: None, fonts_dir: None, channel_url: None, master_sha256: None, translation_source: None, description: String::new(),
            min_hub_version: None, required_features: Vec::new(),
        }
    }

    #[test]
    fn filters_packages_strictly_by_game_exe_and_blocks_unbound() {
        let mut g = GameInstance::new_generic_template();
        g.id = "sample-game-jp".into(); g.game_key = "sample-game".into(); g.server = "JP".into();
        g.display_name = "Sample Game".into(); g.executable_name = "SampleGameJP.exe".into();

        let p_ok = sample_pkg("pack-jp", "sample-game-jp", "SampleGameJP.exe", "JP", "explicit");
        let p_inf = sample_pkg("sample-game-en-patch", "sample-game-en-patch", "", "JP", "inferred");
        let p_tw = sample_pkg("pack-tw", "sample-game-tw", "SampleGameTW.exe", "TW", "explicit");
        let p_unbound = sample_pkg("plain-mod", "", "", "GLOBAL", "unbound");

        assert!(p_ok.validate_strict_binding().is_ok());
        assert!(p_unbound.validate_strict_binding().is_err());
        assert!(p_ok.matches_game(&g) && p_inf.matches_game(&g));
        assert!(!p_tw.matches_game(&g) && !p_unbound.matches_game(&g));

        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let tmp = std::env::temp_dir().join(format!("imugi_pkg_store_{ns}"));
        save_package(&tmp, &p_ok).unwrap();
        save_package(&tmp, &p_unbound).unwrap();
        assert_eq!(packs_for_game(&tmp, &g, &load_all_packages(&tmp)).len(), 1);
        bind_package_to_instance(&tmp, "plain-mod", &g).unwrap();
        assert_eq!(packs_for_game(&tmp, &g, &load_all_packages(&tmp)).len(), 2);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn supports_multi_build_rollback_versions() {
        let mut p = sample_pkg("pack-multi", "game-jp", "GameJP.exe", "JP", "explicit");
        p.target_game_version = "3350000".into();
        p.supported_game_versions = vec!["3299062".into(), "3285000".into()];
        assert!(p.supports_game_build("3350000"), "primary build must match");
        assert!(p.supports_game_build("3299062"), "declared rollback build must match");
        assert!(p.supports_game_build("3285000"), "older declared rollback build must match");
        assert!(!p.supports_game_build("3100000"), "undeclared build must report mismatch");
        assert!(p.supports_game_build("-"), "unknown live build must not false-warn");
    }

    #[test]
    fn imports_direct_game_overlay_zip_matches_game_rejects_mismatch_and_patches_safely() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_overlay_zip_{ns}"));
        let zip_src = root.join("zip_src");
        let app_root = root.join("app");
        let game_dir = root.join("game");
        let data_dir = game_dir.join("AzurPromiliaJP_Data");
        fs::create_dir_all(zip_src.join("AzurPromiliaJP_Data/.res/raw_base_package/ManifestFiles")).unwrap();
        fs::create_dir_all(zip_src.join("AzurPromiliaJP_Data/.res/raw_base_package/BundleFiles")).unwrap();
        fs::create_dir_all(zip_src.join("AzurPromiliaJP_Data/.res/static_package/BundleFiles")).unwrap();
        fs::write(zip_src.join("README-TH.txt"), "ม็อดภาษาไทย Azur Promilia JP\nบิลด์ 3299062\n").unwrap();
        fs::write(zip_src.join("AzurPromiliaJP_Data/.res/raw_base_package/ManifestFiles/0release_raw_base_package_3299062.bytes"), b"PATCHED-MF").unwrap();
        fs::write(zip_src.join("AzurPromiliaJP_Data/.res/raw_base_package/BundleFiles/base.r"), b"PATCHED-BUNDLE").unwrap();
        fs::write(zip_src.join("AzurPromiliaJP_Data/.res/static_package/BundleFiles/dropin.r"), b"DROPIN-STATIC").unwrap();

        let mod_zip = root.join("AzurPromilia_JP_Thai_Mod_3299062.zip");
        crate::services::security::safe_zip_dir(&zip_src, &mod_zip).unwrap();

        let mut jp = GameInstance::new_generic_template();
        jp.id = "azur-promilia-jp".into();
        jp.game_key = "azur-promilia".into();
        jp.server = "JP".into();
        jp.display_name = "Azur Promilia (JP)".into();
        jp.executable_name = "TestOverlayJP.exe".into();
        jp.data_dir_name = "AzurPromiliaJP_Data".into();

        // 1. Wrong game instance MUST be rejected cleanly!
        let mut other = jp.clone();
        other.id = "other-game-jp".into();
        other.display_name = "Other Game (JP)".into();
        other.data_dir_name = "OtherGame_Data".into();
        assert!(install_package_from_file(&app_root, &mod_zip, Some(&other), None, None, None, None).is_err());

        // 2. Matching game instance imports, auto-detects build 3299062 & Thai, structures into pack/override/, and keeps README out of override/!
        let (pkg, _, msg) = install_package_from_file(&app_root, &mod_zip, Some(&jp), None, None, None, None).unwrap();
        assert_eq!(pkg.target_instance_id, "azur-promilia-jp");
        assert_eq!(pkg.target_lang, "th");
        assert_eq!(pkg.target_game_version, "3299062");
        assert_eq!(pkg.override_dir.as_deref(), Some("pack/override"));
        assert!(msg.contains("3299062"));
        let pdir = package_dir(&app_root, &pkg.id);
        assert!(pdir.join("pack/override/AzurPromiliaJP_Data/.res/raw_base_package/BundleFiles/base.r").is_file());
        assert!(pdir.join("pack/pack_manifest.json").is_file());
        assert!(pdir.join("README-TH.txt").is_file());
        assert!(!pdir.join("pack/override/README-TH.txt").exists(), "README must never be copied into game override payload");

        // 3. 4-Axis Verifier passes & packs_for_game marks ready_to_patch = true!
        let rep = crate::services::updater_service::verify_package_for_instance(&app_root, &pkg, &jp, Some("3299062"));
        assert!(rep.is_valid() && rep.build_status == "EXACT" && rep.entry_count == 3, "verify issues: {:?}", rep.issues);
        let opts = packs_for_game(&app_root, &jp, &load_all_packages(&app_root));
        assert_eq!(opts.len(), 1);
        assert!(opts[0].ready_to_patch && opts[0].override_abs.is_some());

        // 4. Patch + Restore roundtrip on mock data_dir (replaces existing file, adds drop-in, restores 100%, removes drop-in!)
        fs::create_dir_all(data_dir.join(".res/raw_base_package/ManifestFiles")).unwrap();
        fs::create_dir_all(data_dir.join(".res/raw_base_package/BundleFiles")).unwrap();
        fs::write(data_dir.join(".res/raw_base_package/ManifestFiles/0release_raw_base_package_3299062.bytes"), b"ORIG-MF").unwrap();
        fs::write(data_dir.join(".res/raw_base_package/BundleFiles/base.r"), b"ORIG-BUNDLE").unwrap();
        let bdir = root.join("backup");
        let ov_src = opts[0].override_abs.as_ref().unwrap().join(&jp.data_dir_name);
        let n = crate::services::override_service::run_override_dir_patch(&jp, &ov_src, &data_dir, &bdir, "th", "3299062", "3299062", &mut |_, _| {}).unwrap();
        assert_eq!(n, 3);
        assert_eq!(fs::read(data_dir.join(".res/raw_base_package/BundleFiles/base.r")).unwrap(), b"PATCHED-BUNDLE");
        assert!(data_dir.join(".res/static_package/BundleFiles/dropin.r").is_file());

        crate::services::backup_service::run_restore(&data_dir, &bdir, false, None, Some(("3299062", "3299062")), false).unwrap();
        assert_eq!(fs::read(data_dir.join(".res/raw_base_package/BundleFiles/base.r")).unwrap(), b"ORIG-BUNDLE");
        assert!(!data_dir.join(".res/static_package/BundleFiles/dropin.r").exists(), "drop-in bundle must be removed on restore");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn verifies_canonical_and_minimal_pack_manifest_roundtrip() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_pack_mf_test_{ns}"));
        let pdir = root.join("pack");
        fs::create_dir_all(&pdir).unwrap();
        fs::write(pdir.join("translation_master.json"), b"{\"entries\":{}}").unwrap();
        let sha = crate::services::backup_service::file_sha256_hex(&pdir.join("translation_master.json")).unwrap();
        // Minimal manifest omitting instance_id/pack_version still verifies SHA-256 safely
        let minimal = format!("{{\"schema_version\":\"imugi-pack-manifest-v1\",\"files\":{{\"pack/translation_master.json\":\"{sha}\"}}}}");
        fs::write(pdir.join("pack_manifest.json"), minimal).unwrap();
        let (ok, tot) = crate::services::instance_service::verify_pack_manifest(&root).unwrap();
        assert_eq!((ok, tot), (1, 1));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn hub_compatibility_gate_and_pack_id_dir_enforcement() {
        assert!(check_hub_compatibility(None, &[]).is_ok());
        assert!(check_hub_compatibility(Some("0.1.0"), &["v2_manifest".into(), "override_dir".into(), "addon_v1".into(), "thai_shaper_v2".into()]).is_ok());
        assert!(check_hub_compatibility(Some("99.0.0"), &[]).is_err(), "future min_hub_version must be rejected");
        assert!(check_hub_compatibility(None, &["future_unknown_feature".into()]).is_err(), "unknown required_feature must be rejected");

        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_pkg_gate_{ns}"));
        let good = sample_pkg("good-pack", "g1", "Game.exe", "JP", "explicit");
        save_package(&root, &good).unwrap();

        // Mismatched directory name vs pkg.id must be skipped on load (M8)
        let bad_dir = package_dir(&root, "spoofed-dir");
        fs::create_dir_all(&bad_dir).unwrap();
        fs::write(bad_dir.join(PACK_META_FILE), serde_json::to_string_pretty(&good).unwrap()).unwrap();

        // Future min_hub_version pack must be filtered out on load (B1)
        let mut future_pkg = sample_pkg("future-pack", "g1", "Game.exe", "JP", "explicit");
        future_pkg.min_hub_version = Some("99.0.0".into());
        save_package(&root, &future_pkg).unwrap();

        let loaded = load_all_packages(&root);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].id, "good-pack");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn overlay_build_detection_prefers_raw_base_over_default_package_and_self_heals_installed_pack() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_overlay_rawbase_{ns}"));
        let app_root = root.join("app");
        let pdir = package_dir(&app_root, "ap-jp-overlay-test");
        let ov_res = pdir.join("pack/override/AzurPromiliaJP_Data/.res");
        fs::create_dir_all(ov_res.join("default_package/ManifestFiles")).unwrap();
        fs::create_dir_all(ov_res.join("raw_base_package/ManifestFiles")).unwrap();
        fs::create_dir_all(ov_res.join("raw_streaming_package/ManifestFiles")).unwrap();
        fs::write(ov_res.join("default_package/ManifestFiles/0release_default_package_3538223.bytes"), b"DEF").unwrap();
        fs::write(ov_res.join("raw_base_package/ManifestFiles/0release_raw_base_package_35381908.bytes"), b"RAW").unwrap();
        fs::write(ov_res.join("raw_streaming_package/ManifestFiles/0release_raw_streaming_package_35381908.bytes"), b"STRM").unwrap();

        // 1. Fresh detection MUST return raw_base_package (35381908), not default_package (3538223).
        assert_eq!(detect_overlay_build_ver(&pdir.join("pack/override"), "mod-3538223-raw35381908"), "35381908");

        // 2. Existing pack.json stamped with buggy default_package (3538223) MUST self-heal to 35381908 on load.
        let mut legacy = sample_pkg("ap-jp-overlay-test", "azur-promilia-jp", "AzurPromiliaJP.exe", "JP", "explicit");
        legacy.master_path = None;
        legacy.override_dir = Some("pack/override".into());
        legacy.target_game_version = "3538223".into();
        save_package(&app_root, &legacy).unwrap();

        // 3. Genuinely old overlay pack (raw_base 3330236) MUST remain 3330236 and stay mismatched vs 35381908.
        let old_dir = package_dir(&app_root, "ap-jp-overlay-old");
        let old_res = old_dir.join("pack/override/AzurPromiliaJP_Data/.res");
        fs::create_dir_all(old_res.join("default_package/ManifestFiles")).unwrap();
        fs::create_dir_all(old_res.join("raw_base_package/ManifestFiles")).unwrap();
        fs::write(old_res.join("default_package/ManifestFiles/0release_default_package_3330100.bytes"), b"DEF").unwrap();
        fs::write(old_res.join("raw_base_package/ManifestFiles/0release_raw_base_package_3330236.bytes"), b"RAW").unwrap();
        let mut old_pkg = sample_pkg("ap-jp-overlay-old", "azur-promilia-jp", "AzurPromiliaJP.exe", "JP", "explicit");
        old_pkg.master_path = None;
        old_pkg.override_dir = Some("pack/override".into());
        old_pkg.target_game_version = "3330236".into();
        save_package(&app_root, &old_pkg).unwrap();

        let loaded = load_all_packages(&app_root);
        let healed = loaded.iter().find(|p| p.id == "ap-jp-overlay-test").unwrap();
        assert_eq!(healed.target_game_version, "35381908");
        assert!(healed.supports_game_build("35381908"));

        let still_old = loaded.iter().find(|p| p.id == "ap-jp-overlay-old").unwrap();
        assert_eq!(still_old.target_game_version, "3330236");
        assert!(!still_old.supports_game_build("35381908"));

        let _ = fs::remove_dir_all(&root);
    }
}
