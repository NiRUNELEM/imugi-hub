//! Data-driven Instance Recipe Catalog (`catalog/instances_catalog.json` + `catalog/instances/*.json`)
//! and Translator v2 Mod Package Builder (`pack.json` with mandatory Target-Instance binding).

use crate::instance::{self, GameInstance};
use crate::services::{
    backup_service, external_channel, instance_service,
    package_store::{self, ModPackage, PACK_META_FILE, PACK_SCHEMA_V2},
    security, settings_service,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_CATALOG_DIR: &str = "catalog";
pub const CATALOG_INDEX_FILE: &str = "instances_catalog.json";

fn default_recipe_ver() -> String { "1.0.0".into() }

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct CatalogRecipeSummary {
    pub id: String,
    #[serde(default)]
    pub game_key: String,
    #[serde(default)]
    pub server: String,
    pub display_name: String,
    #[serde(default)]
    pub executable_name: String,
    #[serde(default)]
    pub package_driver: String,
    #[serde(default = "default_recipe_ver")]
    pub recipe_version: String,
    #[serde(default)]
    pub recipe_file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_version: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing)]
    pub source_url: String,
    #[serde(default, skip_serializing)]
    pub source_label: String,
    #[serde(default, skip_serializing)]
    pub source_is_local: bool,
}

pub(crate) fn is_generic_exe_name(exe: &str) -> bool {
    let low = exe.trim().to_ascii_lowercase();
    matches!(
        low.as_str(),
        "game.exe" | "nw.exe" | "client.exe" | "launcher.exe" | "start.exe" | "app.exe" | "main.exe" | "play.exe"
    )
}

impl CatalogRecipeSummary {
    /// True when this recipe describes the installed instance (same id first; falls back to unique non-generic executable + server).
    pub fn matches_instance(&self, inst: &GameInstance) -> bool {
        if self.id.eq_ignore_ascii_case(&inst.id) {
            return true;
        }
        let exe = self.executable_name.trim();
        if exe.is_empty() || is_generic_exe_name(exe) || !exe.eq_ignore_ascii_case(inst.executable_name.trim()) {
            return false;
        }
        let r_srv = self.server.trim().to_ascii_uppercase();
        let i_srv = inst.effective_server();
        r_srv.is_empty() || r_srv == "GLOBAL" || i_srv == "GLOBAL" || r_srv == i_srv
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct InstanceCatalogDoc {
    #[serde(default)]
    pub schema_version: String,
    #[serde(default)]
    pub catalog_name: String,
    #[serde(default)]
    pub recipes: Vec<CatalogRecipeSummary>,
}

/// Resolves a package/catalog source path (relative paths resolve against `app_root` as `file://...`).
pub fn resolve_source_url(app_root: &Path, raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with("https://") || t.starts_with("file://") {
        t.to_string()
    } else {
        format!("file://{}", instance::resolve_app_path(app_root, t).display())
    }
}

/// Loads ONLY local (`file://` or relative) catalog sources synchronously (<2ms, zero network I/O on UI thread).
pub fn load_local_catalog_from_sources(app_root: &Path, sources: &[String]) -> (Vec<CatalogRecipeSummary>, Vec<String>) {
    let local_only: Vec<String> = sources
        .iter()
        .filter(|s| !s.trim().starts_with("https://") && !s.trim().starts_with("http://"))
        .cloned()
        .collect();
    load_catalog_from_sources(app_root, &local_only)
}

/// Loads and merges Instance recipes from ALL configured sources (local `catalog/`, local git repos, HTTPS GitHub repos).
/// When the same recipe `id` appears in multiple sources, keeps the highest `recipe_version`.
pub fn load_catalog_from_sources(app_root: &Path, sources: &[String]) -> (Vec<CatalogRecipeSummary>, Vec<String>) {
    let mut by_id: Vec<CatalogRecipeSummary> = Vec::new();
    let mut errs = Vec::new();
    let mut eff_sources: Vec<String> = if sources.is_empty() {
        vec![settings_service::DEFAULT_CATALOG_SOURCE.into()]
    } else {
        sources.to_vec()
    };
    for lr in crate::services::local_repo::list_local_repos(app_root) {
        let u = format!("file://{}", lr.index_path.display());
        if !eff_sources.iter().any(|x| x.eq_ignore_ascii_case(&u)) { eff_sources.push(u); }
    }
    for raw in eff_sources {
        if raw == settings_service::DEFAULT_CATALOG_SOURCE && !instance::resolve_app_path(app_root, &raw).is_file() { continue; }
        if let Err(e) = security::validate_catalog_source_url(&raw) { errs.push(format!("{raw}: {e}")); continue; }
        let eff = resolve_source_url(app_root, &raw);
        let is_local = eff.starts_with("file://");
        let bytes = match instance_service::read_url_bytes_capped(&eff, "10", security::MAX_REMOTE_META_BYTES) {
            Ok(b) => b,
            Err(e) => { errs.push(format!("{raw}: {e}")); continue; }
        };
        let text = String::from_utf8_lossy(&bytes);
        let clean = text.trim_start_matches('\u{feff}');
        let doc: InstanceCatalogDoc = match serde_json::from_str::<InstanceCatalogDoc>(clean) {
            Ok(d) if !d.recipes.is_empty() => d,
            Ok(d) if d.schema_version == "imugi-instance-catalog-v1" => d,
            _ => match serde_json::from_str::<GameInstance>(clean) {
                Ok(mut g) if !g.id.trim().is_empty() && !g.executable_name.trim().is_empty() => {
                    g.migrate_legacy_driver();
                    InstanceCatalogDoc {
                        schema_version: "single-instance".into(),
                        catalog_name: if g.author.trim().is_empty() { g.display_name.clone() } else { format!("{} ({})", g.display_name, g.author) },
                        recipes: vec![CatalogRecipeSummary {
                            id: g.id.clone(), game_key: g.game_key.clone(), server: g.effective_server(),
                            display_name: g.display_name.clone(), executable_name: g.executable_name.clone(),
                            package_driver: g.package_driver.clone(),
                            recipe_version: if g.pack_version.trim().is_empty() { "1.0.0".into() } else { g.pack_version.clone() },
                            recipe_file: eff.clone(), cover_file: g.cover_file.clone(), icon_file: g.icon_file.clone(),
                            cover_version: g.cover_version.clone(), icon_version: g.icon_version.clone(),
                            description: g.description.clone(),
                            source_url: eff.clone(), source_label: String::new(), source_is_local: is_local,
                        }],
                    }
                }
                _ => { errs.push(format!("{raw}: Invalid catalog or instance JSON")); continue; }
            },
        };
        let lbl = if !doc.catalog_name.trim().is_empty() { doc.catalog_name } else { raw.clone() };
        for mut r in doc.recipes {
            if r.package_driver == "yooasset_v231" { r.package_driver = "addon".into(); }
            if r.recipe_version.trim().is_empty() { r.recipe_version = "1.0.0".into(); }
            r.source_url = eff.clone();
            r.source_label = lbl.clone();
            r.source_is_local = is_local;
            if let Some(prev) = by_id.iter_mut().find(|x| x.id.eq_ignore_ascii_case(&r.id)) {
                if compare_pack_versions(&prev.recipe_version, &r.recipe_version) == std::cmp::Ordering::Less {
                    *prev = r;
                }
            } else {
                by_id.push(r);
            }
        }
    }
    (by_id, errs)
}

pub(crate) fn fetch_recipe_from_summary(app_root: &Path, recipe: &CatalogRecipeSummary) -> Result<GameInstance, String> {
    if recipe.source_url.trim().is_empty() {
        return load_catalog_recipe(app_root, &recipe.id);
    }
    let base_eff = recipe.source_url.replace('\\', "/");
    let raw_ref = recipe.recipe_file.trim();
    if base_eff.starts_with("https://") {
        let absolute = raw_ref.starts_with("https://") || raw_ref.starts_with("http://") || raw_ref.starts_with("file://");
        if absolute && url_host(raw_ref) != url_host(&base_eff) {
            return Err(format!("Blocked cross-host recipe URL: {raw_ref}"));
        }
        if !absolute && raw_ref.replace('\\', "/").split('/').any(|seg| seg == "..") {
            return Err(format!("Blocked recipe path traversal: {raw_ref}"));
        }
    }
    let recipe_url = if raw_ref.starts_with("https://") || raw_ref.starts_with("file://") {
        raw_ref.to_string()
    } else {
        let parent = base_eff.rsplit_once('/').map(|(p, _)| p).unwrap_or(&base_eff);
        format!("{parent}/{}", raw_ref.trim_start_matches('/'))
    };
    security::enforce_origin_isolation(&base_eff, &recipe_url)?;
    let bytes = instance_service::read_url_bytes_capped(&recipe_url, "10", security::MAX_REMOTE_META_BYTES)?;
    let clean = String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_string();
    let mut parsed: GameInstance = serde_json::from_str(&clean).map_err(|e| format!("Invalid recipe JSON: {e}"))?;
    parsed.migrate_legacy_driver();
    parsed.game_dir = None; parsed.game_exe = None; parsed.launcher_exe = None; parsed.languages.clear();
    parsed.backup_dir = "backup".into();
    parsed.custom_version_probe = false;
    parsed.detected_local_source = None;
    parsed.clear_remote_probe_cache();
    if parsed.pack_version.trim().is_empty() { parsed.pack_version = recipe.recipe_version.clone(); }
    security::validate_recipe_exe_names(&parsed.executable_name, &parsed.launcher_exe_name)?;
    parsed.validate()?;
    if base_eff.starts_with("https://") {
        for src in &parsed.package_sources {
            if !src.trim().is_empty() {
                security::enforce_origin_isolation(&base_eff, src)?;
            }
        }
        for opt in [
            parsed.channel_url.as_deref(),
            parsed.remote_catalog_url.as_deref(),
            parsed.remote_version_url.as_deref(),
            parsed.remote_version_probe.as_ref().and_then(|p| p.url.as_deref()),
        ] {
            if let Some(u) = opt.map(str::trim).filter(|s| !s.is_empty()) {
                security::enforce_origin_isolation(&base_eff, u)?;
            }
        }
    }
    Ok(parsed)
}

fn url_host(u: &str) -> String {
    let rest = u.trim().strip_prefix("https://").unwrap_or("");
    rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase()
}

pub(crate) fn resolve_catalog_asset_url(app_root: &Path, source_url: &str, raw_ref: &str) -> Result<String, String> {
    let trimmed = raw_ref.trim();
    if trimmed.is_empty() { return Err("Empty asset path".into()); }
    if source_url.trim().is_empty() {
        let p = backup_service::safe_child_path(&catalog_root(app_root), trimmed)?;
        return Ok(format!("file://{}", p.display()));
    }
    let base_eff = source_url.replace('\\', "/");
    if base_eff.starts_with("https://") {
        let absolute = trimmed.starts_with("https://") || trimmed.starts_with("http://") || trimmed.starts_with("file://");
        if absolute && url_host(trimmed) != url_host(&base_eff) {
            return Err(format!("Blocked cross-host artwork URL: {trimmed}"));
        }
        if !absolute && trimmed.replace('\\', "/").split('/').any(|seg| seg == "..") {
            return Err(format!("Blocked artwork path traversal: {trimmed}"));
        }
    }
    let asset_url = if trimmed.starts_with("https://") || trimmed.starts_with("file://") {
        trimmed.to_string()
    } else {
        let parent = base_eff.rsplit_once('/').map(|(p, _)| p).unwrap_or(&base_eff);
        format!("{parent}/{}", trimmed.trim_start_matches('/'))
    };
    security::enforce_origin_isolation(&base_eff, &asset_url)?;
    Ok(asset_url)
}

#[allow(clippy::too_many_arguments)]
fn sync_shared_asset(
    app_root: &Path,
    source_url: &str,
    game_key: &str,
    instance_id: &str,
    role: &str,
    raw_ref: &str,
    asset_ver: Option<&str>,
    is_icon: bool,
    force_refresh: bool,
) -> bool {
    if !force_refresh && instance::resolve_shared_asset_path(app_root, game_key, instance_id, role, Some(raw_ref), asset_ver).is_some() {
        return false;
    }
    let stem = instance::shared_asset_stem(game_key, instance_id, role, raw_ref, asset_ver);
    let shared_dir = instance::shared_assets_dir(app_root);
    if let Ok(url) = resolve_catalog_asset_url(app_root, source_url, raw_ref) {
        let cap = if is_icon { settings_service::ICON_MAX_BYTES } else { settings_service::BG_MAX_BYTES } as u64;
        if let Ok(bytes) = instance_service::read_url_bytes_capped(&url, "20", cap) {
            if settings_service::validate_and_import_image_bytes(&bytes, &shared_dir, &stem, is_icon).is_ok() {
                instance::prune_old_shared_asset_versions(app_root, game_key, instance_id, role, &stem);
                return true;
            }
        }
    }
    false
}

/// Downloads ONLY lightweight catalog icons into `<app_root>/assets/shared/` (never downloads covers),
/// keyed per-instance + `icon_version` so unchanged icons skip download while bumped versions refresh immediately.
pub fn sync_catalog_icons_only(app_root: &Path, recipes: &[CatalogRecipeSummary]) -> usize {
    let mut seen_stems = BTreeSet::new();
    let mut downloaded = 0usize;
    for rec in recipes {
        let Some(icon_ref) = rec.icon_file.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let stem = instance::shared_asset_stem(&rec.game_key, &rec.id, "icon", icon_ref, rec.icon_version.as_deref());
        if !seen_stems.insert(stem) { continue; }
        if sync_shared_asset(app_root, &rec.source_url, &rec.game_key, &rec.id, "icon", icon_ref, rec.icon_version.as_deref(), true, false) {
            downloaded += 1;
        }
    }
    downloaded
}

/// Downloads and validates optional bundled cover/icon artwork per instance (`assets/shared/<instance_id>-...`).
/// Skips downloading any role whose path + version already exist on disk; never overwrites per-instance `custom/`.
fn sync_bundled_instance_artwork(app_root: &Path, recipe: &CatalogRecipeSummary, inst: &GameInstance, force_refresh: bool) -> bool {
    let cover_ref = recipe.cover_file.as_deref().filter(|s| !s.trim().is_empty())
        .or_else(|| inst.cover_file.as_deref().filter(|s| !s.trim().is_empty()));
    let icon_ref = recipe.icon_file.as_deref().filter(|s| !s.trim().is_empty())
        .or_else(|| inst.icon_file.as_deref().filter(|s| !s.trim().is_empty()));
    let cover_ver = recipe.cover_version.as_deref().or(inst.cover_version.as_deref());
    let icon_ver = recipe.icon_version.as_deref().or(inst.icon_version.as_deref());
    let gkey = if !inst.game_key.trim().is_empty() { inst.game_key.as_str() } else { recipe.game_key.as_str() };
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let mut updated_any = false;
    for (asset_ref, asset_ver, role, is_icon) in [
        (cover_ref, cover_ver, "cover", false),
        (icon_ref, icon_ver, "icon", true),
    ] {
        if let Some(raw) = asset_ref {
            if sync_shared_asset(app_root, &recipe.source_url, gkey, &inst.id, role, raw, asset_ver, is_icon, force_refresh) {
                instance::purge_legacy_pack_artwork(&inst_root, role);
                updated_any = true;
            }
        }
    }
    updated_any
}

/// Backfills or updates versioned cover/icon artwork for installed instances when missing or when path/version changes.
/// Never overwrites per-instance `custom/` artwork and skips downloading unchanged assets.
pub fn sync_missing_or_changed_artwork(app_root: &Path, recipes: &[CatalogRecipeSummary]) -> usize {
    let Ok(all) = instance::load_all_instances(app_root) else { return 0; };
    let mut synced = 0usize;
    for mut inst in all {
        let Some(rec) = recipes.iter().find(|r| r.matches_instance(&inst)) else {
            continue;
        };
        if rec.cover_file.is_none() && rec.icon_file.is_none() { continue; }
        let gkey = if !inst.game_key.trim().is_empty() { inst.game_key.clone() } else { rec.game_key.clone() };
        let missing_cover = rec.cover_file.is_some()
            && instance::resolve_shared_asset_path(app_root, &gkey, &inst.id, "cover", rec.cover_file.as_deref(), rec.cover_version.as_deref()).is_none();
        let missing_icon = rec.icon_file.is_some()
            && instance::resolve_shared_asset_path(app_root, &gkey, &inst.id, "icon", rec.icon_file.as_deref(), rec.icon_version.as_deref()).is_none();
        let cover_changed = rec.cover_file.is_some() && (rec.cover_file != inst.cover_file || rec.cover_version != inst.cover_version);
        let icon_changed = rec.icon_file.is_some() && (rec.icon_file != inst.icon_file || rec.icon_version != inst.icon_version);
        if missing_cover || missing_icon || cover_changed || icon_changed {
            let downloaded = sync_bundled_instance_artwork(app_root, rec, &inst, false);
            let cover_ready = rec.cover_file.is_some()
                && instance::resolve_shared_asset_path(app_root, &gkey, &inst.id, "cover", rec.cover_file.as_deref(), rec.cover_version.as_deref()).is_some();
            let icon_ready = rec.icon_file.is_some()
                && instance::resolve_shared_asset_path(app_root, &gkey, &inst.id, "icon", rec.icon_file.as_deref(), rec.icon_version.as_deref()).is_some();
            let inst_root = instance::resolve_instance_root(app_root, &inst);
            let mut updated_meta = false;
            if cover_ready && (cover_changed || missing_cover) {
                if inst.cover_file != rec.cover_file || inst.cover_version != rec.cover_version {
                    inst.cover_file = rec.cover_file.clone();
                    inst.cover_version = rec.cover_version.clone();
                    updated_meta = true;
                }
                instance::purge_legacy_pack_artwork(&inst_root, "cover");
            }
            if icon_ready && (icon_changed || missing_icon) {
                if inst.icon_file != rec.icon_file || inst.icon_version != rec.icon_version {
                    inst.icon_file = rec.icon_file.clone();
                    inst.icon_version = rec.icon_version.clone();
                    updated_meta = true;
                }
                instance::purge_legacy_pack_artwork(&inst_root, "icon");
            }
            if downloaded || updated_meta {
                if inst.game_key.trim().is_empty() && !rec.game_key.trim().is_empty() {
                    inst.game_key = rec.game_key.clone();
                    updated_meta = true;
                }
                if updated_meta {
                    let _ = instance::save_instance(app_root, &inst);
                }
                synced += 1;
            }
        }
    }
    synced
}

/// Installs a recipe from its configured Catalog Source (Lutris-style: clean config, zero local paths, zero bundled packs).
pub fn install_catalog_recipe_from_source(app_root: &Path, recipe: &CatalogRecipeSummary) -> Result<(GameInstance, bool), String> {
    let mut g = fetch_recipe_from_summary(app_root, recipe)?;
    if g.game_key.trim().is_empty() && !recipe.game_key.trim().is_empty() { g.game_key = recipe.game_key.clone(); }
    if !recipe.source_label.trim().is_empty() { g.source_repo = recipe.source_label.clone(); }
    if recipe.cover_file.as_deref().is_some_and(|s| !s.trim().is_empty()) { g.cover_file = recipe.cover_file.clone(); }
    if recipe.icon_file.as_deref().is_some_and(|s| !s.trim().is_empty()) { g.icon_file = recipe.icon_file.clone(); }
    if recipe.cover_version.is_some() { g.cover_version = recipe.cover_version.clone(); }
    if recipe.icon_version.is_some() { g.icon_version = recipe.icon_version.clone(); }
    let existing = instance::load_all_instances(app_root).unwrap_or_default();
    if let Some(dup) = existing.iter().find(|e| {
        recipe.matches_instance(e)
            || e.id.eq_ignore_ascii_case(&g.id)
            || (!g.executable_name.trim().is_empty()
                && !is_generic_exe_name(&g.executable_name)
                && e.executable_name.eq_ignore_ascii_case(&g.executable_name)
                && (e.effective_server() == g.effective_server() || e.effective_server() == "GLOBAL" || g.effective_server() == "GLOBAL"))
    }) {
        return Ok((dup.clone(), false));
    }
    instance::save_instance(app_root, &g)?;
    sync_bundled_instance_artwork(app_root, recipe, &g, false);
    Ok((g, true))
}

/// Updates an installed Instance's recipe rules/version from Catalog while strictly preserving machine-local paths,
/// active pack, and user `custom/` artwork. Only re-downloads cover/icon when their path or version actually changed.
pub fn update_installed_instance_from_recipe(app_root: &Path, existing_id: &str, recipe: &CatalogRecipeSummary) -> Result<GameInstance, String> {
    let all = instance::load_all_instances(app_root).unwrap_or_default();
    let cur = all.into_iter().find(|e| e.id.eq_ignore_ascii_case(existing_id))
        .ok_or_else(|| format!("Installed instance '{existing_id}' not found"))?;
    let mut fresh = fetch_recipe_from_summary(app_root, recipe)?;
    fresh.id = cur.id.clone();
    fresh.game_dir = cur.game_dir.clone();
    fresh.game_exe = cur.game_exe.clone();
    fresh.launcher_exe = cur.launcher_exe.clone();
    fresh.launch_mode = cur.launch_mode.clone();
    fresh.active_lang = cur.active_lang.clone();
    fresh.active_pack_id = cur.active_pack_id.clone();
    fresh.custom_version_probe = cur.custom_version_probe;
    if cur.custom_version_probe {
        fresh.local_version_probe = cur.local_version_probe.clone();
        fresh.remote_version_probe = cur.remote_version_probe.clone();
        fresh.remote_version_url = cur.remote_version_url.clone();
        fresh.remote_version_json_path = cur.remote_version_json_path.clone();
    }
    fresh.detected_game_version = cur.detected_game_version.clone();
    fresh.detected_stream_version = cur.detected_stream_version.clone();
    fresh.detected_client_version = cur.detected_client_version.clone();
    fresh.detected_game_build_time = cur.detected_game_build_time.clone();
    fresh.detected_local_source = cur.detected_local_source.clone();
    if fresh.has_remote_version_check() && fresh.remote_probe_config_eq(&cur) {
        fresh.copy_remote_probe_cache_from(&cur);
    } else {
        fresh.clear_remote_probe_cache();
    }
    if !cur.backup_dir.trim().is_empty() { fresh.backup_dir = cur.backup_dir.clone(); }
    fresh.max_backup_versions = cur.max_backup_versions;
    for s in cur.package_sources {
        if !fresh.package_sources.iter().any(|x| x.eq_ignore_ascii_case(&s)) { fresh.package_sources.push(s); }
    }
    fresh.pack_version = recipe.recipe_version.clone();
    if !recipe.source_label.trim().is_empty() { fresh.source_repo = recipe.source_label.clone(); }
    else if !cur.source_repo.is_empty() { fresh.source_repo = cur.source_repo; }
    if fresh.game_key.trim().is_empty() && !recipe.game_key.trim().is_empty() { fresh.game_key = recipe.game_key.clone(); }
    if recipe.cover_file.as_deref().is_some_and(|s| !s.trim().is_empty()) { fresh.cover_file = recipe.cover_file.clone(); }
    if recipe.icon_file.as_deref().is_some_and(|s| !s.trim().is_empty()) { fresh.icon_file = recipe.icon_file.clone(); }
    if recipe.cover_version.is_some() { fresh.cover_version = recipe.cover_version.clone(); }
    if recipe.icon_version.is_some() { fresh.icon_version = recipe.icon_version.clone(); }
    fresh.validate()?;
    instance::save_instance(app_root, &fresh)?;
    // Only force-refresh if the recipe did not declare explicit asset versions (backward-compatible).
    let force = fresh.cover_version.is_none() && fresh.icon_version.is_none();
    sync_bundled_instance_artwork(app_root, recipe, &fresh, force);
    let inst_root = instance::resolve_instance_root(app_root, &fresh);
    if instance::resolve_shared_asset_path(app_root, &fresh.game_key, &fresh.id, "cover", fresh.cover_file.as_deref(), fresh.cover_version.as_deref()).is_some() {
        instance::purge_legacy_pack_artwork(&inst_root, "cover");
    }
    if instance::resolve_shared_asset_path(app_root, &fresh.game_key, &fresh.id, "icon", fresh.icon_file.as_deref(), fresh.icon_version.as_deref()).is_some() {
        instance::purge_legacy_pack_artwork(&inst_root, "icon");
    }
    Ok(fresh)
}

/// Exports clean, shareable `instances_catalog.json` + `instances/*.json` bundle ready to push directly to a GitHub Source repo.
pub fn export_github_catalog_bundle(instances: &[GameInstance], dst_dir: &Path) -> Result<(PathBuf, usize), String> {
    let inst_dir = dst_dir.join("instances");
    fs::create_dir_all(&inst_dir).map_err(|e| e.to_string())?;
    let mut recipes = Vec::new();
    for g in instances {
        let clean = g.sanitized_for_export();
        let rel = format!("instances/{}.json", clean.id);
        let json = serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?;
        backup_service::atomic_write_bytes(&dst_dir.join(&rel), json.as_bytes())?;
        recipes.push(CatalogRecipeSummary {
            id: clean.id.clone(), game_key: clean.game_key.clone(), server: clean.effective_server(),
            display_name: clean.display_name.clone(), executable_name: clean.executable_name.clone(),
            package_driver: clean.package_driver.clone(),
            recipe_version: if clean.pack_version.trim().is_empty() { "1.0.0".into() } else { clean.pack_version.clone() },
            recipe_file: rel, cover_file: clean.cover_file.clone(), icon_file: clean.icon_file.clone(),
            cover_version: clean.cover_version.clone(), icon_version: clean.icon_version.clone(),
            description: clean.description.clone(), source_url: String::new(), source_label: String::new(), source_is_local: true,
        });
    }
    let doc = InstanceCatalogDoc {
        schema_version: "imugi-instance-catalog-v1".into(),
        catalog_name: "Custom Instance Catalog".into(),
        recipes,
    };
    let index_path = dst_dir.join(CATALOG_INDEX_FILE);
    backup_service::atomic_write_bytes(&index_path, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?.as_bytes())?;
    Ok((index_path, doc.recipes.len()))
}

/// Single Source of Truth check shared by `RefreshCatalog` and `find_updatable_instances`.
pub fn instance_needs_recipe_update(inst: &GameInstance, rec: &CatalogRecipeSummary) -> bool {
    let cur_v = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.as_str() };
    compare_pack_versions(cur_v, &rec.recipe_version) == std::cmp::Ordering::Less
}

/// Compares version strings numerically by dot/dash tokens (e.g. `2026.12.02 > 2026.12.01`, `1.10.0 > 1.2.0`,
/// `0.4.0 == v0.4.0 == 0.4`, and pre-releases `0.4.0-rc1 < 0.4.0`).
pub fn compare_pack_versions(installed: &str, candidate: &str) -> std::cmp::Ordering {
    fn split_ver(s: &str) -> (Vec<u64>, Option<&str>) {
        let clean = s.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = clean.split_once('-').map(|(c, p)| (c, Some(p))).unwrap_or((clean, None));
        let nums: Vec<u64> = core
            .split(|c: char| !c.is_ascii_digit())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<u64>().ok())
            .collect();
        (nums, pre)
    }
    let ((a, a_pre), (b, b_pre)) = (split_ver(installed), split_ver(candidate));
    if a.is_empty() && b.is_empty() {
        return installed.trim().cmp(candidate.trim());
    }
    let n = a.len().max(b.len());
    for i in 0..n {
        let ord = a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0));
        if ord != std::cmp::Ordering::Equal { return ord; }
    }
    match (a_pre, b_pre) {
        (None, None) => std::cmp::Ordering::Equal,
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(x), Some(y)) => {
            let xt: Vec<&str> = x.split('.').collect();
            let yt: Vec<&str> = y.split('.').collect();
            for i in 0..xt.len().max(yt.len()) {
                match (xt.get(i), yt.get(i)) {
                    (None, Some(_)) => return std::cmp::Ordering::Less,
                    (Some(_), None) => return std::cmp::Ordering::Greater,
                    (Some(a_tok), Some(b_tok)) => {
                        let ord = match (a_tok.parse::<u64>(), b_tok.parse::<u64>()) {
                            (Ok(an), Ok(bn)) => an.cmp(&bn),
                            _ => a_tok.cmp(b_tok),
                        };
                        if ord != std::cmp::Ordering::Equal { return ord; }
                    }
                    (None, None) => {}
                }
            }
            std::cmp::Ordering::Equal
        }
    }
}

pub fn catalog_root(app_root: &Path) -> PathBuf { app_root.join(DEFAULT_CATALOG_DIR) }

/// Loads all Instance Recipes dynamically from `catalog/instances_catalog.json` plus any extra `catalog/instances/*.json`.
pub fn load_catalog_recipes(app_root: &Path) -> Vec<CatalogRecipeSummary> {
    let root = catalog_root(app_root);
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    if let Ok(raw) = fs::read_to_string(root.join(CATALOG_INDEX_FILE)) {
        if let Ok(doc) = serde_json::from_str::<InstanceCatalogDoc>(raw.trim_start_matches('\u{feff}')) {
            let lbl = if doc.catalog_name.trim().is_empty() { "Built-in Catalog".into() } else { doc.catalog_name };
            for mut r in doc.recipes {
                if r.source_label.is_empty() { r.source_label = lbl.clone(); }
                if seen.insert(r.id.to_ascii_lowercase()) { out.push(r); }
            }
        }
    }
    if let Ok(ents) = fs::read_dir(root.join("instances")) {
        for ent in ents.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                if let Ok(g) = instance::load_profile_file(&p) {
                    if seen.insert(g.id.to_ascii_lowercase()) {
                        let rel = format!("instances/{}", p.file_name().unwrap_or_default().to_string_lossy());
                        out.push(CatalogRecipeSummary {
                            id: g.id.clone(), game_key: g.game_key.clone(), server: g.effective_server(),
                            display_name: g.display_name.clone(), executable_name: g.executable_name.clone(),
                            package_driver: g.package_driver.clone(),
                            recipe_version: if g.pack_version.trim().is_empty() { "1.0.0".into() } else { g.pack_version.clone() },
                            recipe_file: rel, cover_file: g.cover_file.clone(), icon_file: g.icon_file.clone(),
                            cover_version: g.cover_version.clone(), icon_version: g.icon_version.clone(),
                            description: g.description.clone(),
                            source_url: String::new(), source_label: "Built-in Catalog".into(), source_is_local: true,
                        });
                    }
                }
            }
        }
    }
    out
}

/// Loads one full `GameInstance` recipe from `catalog/` by its recipe `id`.
pub fn load_catalog_recipe(app_root: &Path, recipe_id: &str) -> Result<GameInstance, String> {
    let root = catalog_root(app_root);
    let path = if let Some(entry) = load_catalog_recipes(app_root).into_iter().find(|r| r.id.eq_ignore_ascii_case(recipe_id)) {
        if !entry.recipe_file.trim().is_empty() { backup_service::safe_child_path(&root, &entry.recipe_file)? }
        else { backup_service::safe_child_path(&root.join("instances"), &format!("{}.json", entry.id))? }
    } else {
        let direct = backup_service::safe_child_path(&root.join("instances"), &format!("{recipe_id}.json"))?;
        if !direct.is_file() { return Err(format!("Catalog recipe '{recipe_id}' not found under catalog/")); }
        direct
    };
    let mut g = instance::load_profile_file(&path)?;
    g.game_dir = None; g.game_exe = None; g.launcher_exe = None; g.languages.clear(); g.backup_dir = "backup".into();
    security::validate_recipe_exe_names(&g.executable_name, &g.launcher_exe_name)?;
    g.validate()?;
    Ok(g)
}

/// Matches a scanned game executable (e.g. `AzurPromiliaTW.exe`) against the external Instance Catalog.
pub fn match_catalog_recipe_by_exe(app_root: &Path, exe_name: &str) -> Option<GameInstance> {
    let want = exe_name.trim();
    if want.is_empty() || is_generic_exe_name(want) { return None; }
    load_catalog_recipes(app_root).into_iter()
        .find(|e| e.executable_name.eq_ignore_ascii_case(want))
        .and_then(|e| load_catalog_recipe(app_root, &e.id).ok())
}

/// Installs an Instance from `catalog/` (Lutris-style: config + auto-scan paths, zero bundled packs).
/// Prevents duplicating an already installed instance with the same `id` or unique `executable_name`.
pub fn install_catalog_recipe(app_root: &Path, recipe_id: &str) -> Result<(GameInstance, bool), String> {
    let mut g = load_catalog_recipe(app_root, recipe_id)?;
    let existing = instance::load_all_instances(app_root).unwrap_or_default();
    if let Some(dup) = existing.iter().find(|e| {
        e.id.eq_ignore_ascii_case(&g.id)
            || (!g.executable_name.trim().is_empty()
                && !is_generic_exe_name(&g.executable_name)
                && e.executable_name.eq_ignore_ascii_case(&g.executable_name)
                && (e.effective_server() == g.effective_server() || e.effective_server() == "GLOBAL" || g.effective_server() == "GLOBAL"))
    }) {
        return Ok((dup.clone(), false));
    }
    if let Some(gd) = g.auto_detect_game_dir() {
        g.game_dir = Some(gd.display().to_string());
        if let Some(le) = g.auto_detect_launcher_exe(Some(&gd)) {
            if security::validate_launcher_exe(&le).is_ok() {
                g.launcher_exe = Some(le.display().to_string());
            }
        }
    }
    instance::save_instance(app_root, &g)?;
    Ok((g, true))
}

/// Scans a local Unity folder, auto-matches against `catalog/` for full patch driver config,
/// or creates an honest Read-Only `generic_unity` Launcher Instance if unrecognized.
pub fn init_instance_from_folder(
    app_root: &Path,
    game_dir: &Path,
    id_override: Option<&str>,
    name_override: Option<&str>,
    server_override: Option<&str>,
) -> Result<(GameInstance, bool, bool), String> {
    let probe = settings_service::probe_unity_game_folder(game_dir)?;
    let existing = instance::load_all_instances(app_root).unwrap_or_default();
    if id_override.is_none() {
        if let Some(dup) = existing.iter().find(|e| {
            e.game_dir.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(&probe.game_dir))
                || (!is_generic_exe_name(&probe.executable_name) && e.executable_name.eq_ignore_ascii_case(&probe.executable_name))
        }) {
            return Ok((dup.clone(), false, dup.is_addon_driver()));
        }
    }

    let (mut g, matched_catalog) = if let Some(mut rec) = match_catalog_recipe_by_exe(app_root, &probe.executable_name) {
        rec.game_dir = Some(probe.game_dir.clone());
        rec.launcher_exe = probe.launcher_exe.clone().filter(|p| security::validate_launcher_exe(Path::new(p)).is_ok())
            .or_else(|| rec.auto_detect_launcher_exe(Some(game_dir)).map(|p| p.display().to_string()));
        (rec, true)
    } else {
        let mut gen = GameInstance::new_generic_template();
        gen.id = probe.id.clone();
        gen.display_name = probe.display_name.clone();
        gen.executable_name = probe.executable_name.clone();
        gen.data_dir_name = probe.data_dir_name.clone();
        gen.launcher_exe_name = probe.launcher_exe_name.clone();
        gen.game_dir = Some(probe.game_dir.clone());
        gen.launcher_exe = probe.launcher_exe.clone().filter(|p| security::validate_launcher_exe(Path::new(p)).is_ok());
        gen.server = external_channel::infer_server_tag(&format!("{} {}", gen.executable_name, gen.id));
        gen.package_driver = "generic_unity".into();
        gen.table_driver = "none".into();
        (gen, false)
    };

    if let Some(id) = id_override.filter(|s| !s.trim().is_empty()) { g.id = id.trim().to_string(); }
    if let Some(nm) = name_override.filter(|s| !s.trim().is_empty()) { g.display_name = nm.trim().to_string(); }
    if let Some(sv) = server_override.filter(|s| !s.trim().is_empty()) { g.server = sv.trim().to_ascii_uppercase(); }
    g.validate()?;
    instance::save_instance(app_root, &g)?;
    Ok((g, true, matched_catalog))
}

/// Translator Tool: builds a standalone v2 Mod Package `.imugi.zip` bound strictly to ONE target Game Instance.
/// Contains ONLY `pack.json` (mandatory `target_instance_id` + `game_exe` + `server`), `pack/translation_master.json`,
/// optional `pack/fonts/*`, and SHA-256 `pack/pack_manifest.json` — ZERO `instance.json` or local paths!
pub fn build_mod_package_zip(
    app_root: &Path,
    inst: &GameInstance,
    lang_code: Option<&str>,
    author_override: Option<&str>,
    version_override: Option<&str>,
    target_game_ver: &str,
    dst_zip: &Path,
) -> Result<(PathBuf, String, ModPackage), String> {
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let (mut lcode, rel_master, mut thai) = inst.effective_language_spec(lang_code);
    let direct_master = instance::resolve_app_path(&inst_root, &rel_master);
    let sel_mod_pkg = (!direct_master.is_file()).then(|| {
        let all_pkgs = package_store::load_all_packages(app_root);
        let opt = package_store::resolve_selected_pack(app_root, inst, &all_pkgs)?;
        let full = all_pkgs.into_iter().find(|p| p.id.eq_ignore_ascii_case(&opt.pack_id));
        Some((opt, full))
    }).flatten();
    let (src_master, fonts_base) = if direct_master.is_file() {
        (direct_master, inst_root.clone())
    } else if let Some((ref sp, _)) = sel_mod_pkg {
        lcode = sp.lang_code.clone();
        thai = sp.use_thai_shaper;
        let mp = sp.master_abs.clone().ok_or_else(|| format!("Selected package '{}' missing translation_master.json", sp.label))?;
        (mp, sp.fonts_root.clone())
    } else {
        return Err(format!("Master translation file not found: {}", direct_master.display()));
    };

    let stage = inst_root.join(".staging_build_pack");
    if stage.exists() { let _ = fs::remove_dir_all(&stage); }
    fs::create_dir_all(stage.join("pack")).map_err(|e| e.to_string())?;

    let build_res = (|| -> Result<(PathBuf, String, ModPackage), String> {
        fs::copy(&src_master, stage.join("pack").join("translation_master.json"))
            .map_err(|e| format!("Copy master failed: {e}"))?;
        let src_fonts = fonts_base.join("pack").join("fonts");
        let has_fonts = if src_fonts.is_dir() && fs::read_dir(&src_fonts).ok().is_some_and(|mut r| r.next().is_some()) {
            instance_service::copy_dir_filtered(&fonts_base, &src_fonts, &stage.join("pack").join("fonts"))?;
            true
        } else {
            false
        };
        if let Some(icon_src) = package_store::resolve_pack_icon_path(&fonts_base) {
            if let Some(ext) = icon_src.extension().and_then(|e| e.to_str()) {
                let _ = fs::copy(&icon_src, stage.join("pack").join(format!("icon.{}", ext.to_ascii_lowercase())));
            }
        }

        let src_pkg = sel_mod_pkg.as_ref().and_then(|(_, f)| f.as_ref());
        let ver = version_override.filter(|s| !s.trim().is_empty())
            .or_else(|| src_pkg.map(|p| p.pack_version.as_str()).filter(|s| !s.trim().is_empty()))
            .or_else(|| (!inst.pack_version.trim().is_empty()).then_some(inst.pack_version.as_str()))
            .unwrap_or("1.0.0");
        let author = author_override.filter(|s| !s.trim().is_empty())
            .or_else(|| src_pkg.map(|p| p.author.as_str()).filter(|s| !s.trim().is_empty()))
            .or_else(|| (!inst.author.trim().is_empty()).then_some(inst.author.as_str()))
            .unwrap_or("community");
        let pack_id = src_pkg.map(|p| p.id.clone()).filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| package_store::clean_pack_slug(&format!("{}-{}-{}", inst.id, lcode, author), &inst.id));
        let pack_name = src_pkg.map(|p| p.name.clone()).filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("{} ({})", inst.display_name, lcode.to_uppercase()));
        let pack_desc = src_pkg.map(|p| p.description.clone()).filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| inst.description.clone());
        let pack_ts = src_pkg.and_then(|p| p.translation_source.clone());

        let m_sha = backup_service::file_sha256_hex(&src_master).ok();
        let pkg = ModPackage {
            schema_version: PACK_SCHEMA_V2.into(),
            id: pack_id,
            name: pack_name,
            author: author.to_string(),
            target_instance_id: inst.id.clone(),
            game_id: inst.id.clone(),
            game_key: if inst.game_key.is_empty() { inst.id.clone() } else { inst.game_key.clone() },
            game_exe: inst.executable_name.clone(),
            server: inst.effective_server(),
            binding_mode: "explicit".into(),
            source_lang: inst.source_lang.clone(),
            target_lang: lcode,
            pack_version: ver.to_string(),
            target_game_version: target_game_ver.trim().to_string(),
            supported_game_versions: src_pkg.map(|p| p.supported_game_versions.clone()).unwrap_or_default(),
            use_thai_shaper: thai,
            master_path: Some("pack/translation_master.json".into()),
            override_dir: None,
            fonts_dir: if has_fonts { Some("pack/fonts".into()) } else { None },
            channel_url: inst.channel_url.clone().filter(|u| u.trim().starts_with("https://")),
            master_sha256: m_sha,
            translation_source: pack_ts,
            description: pack_desc,
            min_hub_version: None,
            required_features: Vec::new(),
        };
        pkg.validate_strict_binding()?;

        backup_service::atomic_write_bytes(
            &stage.join(PACK_META_FILE),
            serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?.as_bytes(),
        )?;
        instance_service::build_pack_manifest(&stage, inst, target_game_ver)?;
        security::safe_zip_dir(&stage, dst_zip)?;
        let sha = backup_service::file_sha256_hex(dst_zip)?;
        Ok((dst_zip.to_path_buf(), sha, pkg))
    })();
    let _ = fs::remove_dir_all(&stage);
    build_res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn catalog_matches_exe_and_builds_strict_v2_mod_package() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_catalog_test_{ns}"));
        let cat_inst = root.join("catalog/instances");
        fs::create_dir_all(&cat_inst).unwrap();

        let mut rec = GameInstance::new_generic_template();
        rec.id = "demo-game-tw".into(); rec.game_key = "demo-game".into(); rec.server = "TW".into();
        rec.display_name = "Demo Game (TW)".into(); rec.executable_name = "DemoGameTW.exe".into();
        rec.data_dir_name = "DemoGameTW_Data".into(); rec.package_driver = "addon".into();
        rec.table_driver = "none".into(); rec.patcher_addon = Some("imugi-toolkit".into());
        rec.driver_config = serde_json::json!({ "engine": "yooasset_v231", "vstring_package": "raw_base_package" });
        fs::write(cat_inst.join("demo-game-tw.json"), serde_json::to_string_pretty(&rec).unwrap()).unwrap();

        let matched = match_catalog_recipe_by_exe(&root, "DemoGameTW.exe").expect("catalog exe match");
        assert_eq!(matched.patcher_addon.as_deref(), Some("imugi-toolkit"));
        assert_eq!(matched.driver_config["vstring_package"], "raw_base_package");

        let (installed, created) = install_catalog_recipe(&root, "demo-game-tw").unwrap();
        assert!(created && installed.id == "demo-game-tw");
        let (_, created2) = install_catalog_recipe(&root, "demo-game-tw").unwrap();
        assert!(!created2, "must not duplicate existing instance");

        // Translator build-pack -> strict v2 standalone .imugi.zip (no instance.json!)
        let inst_dir = instance::instance_dir(&root, "demo-game-tw");
        fs::create_dir_all(inst_dir.join("pack")).unwrap();
        fs::write(inst_dir.join("pack/translation_master.json"), r#"{"format":"v1","entries":{"k":"v"}}"#).unwrap();
        let zip_out = root.join("demo-tw-th.imugi.zip");
        let (_, sha, built) = build_mod_package_zip(&root, &installed, Some("th"), Some("tester"), Some("2.0.0"), "999", &zip_out).unwrap();
        assert_eq!(sha.len(), 64);
        assert_eq!(built.target_instance_id, "demo-game-tw");
        assert_eq!(built.game_exe, "DemoGameTW.exe");
        assert_eq!(built.server, "TW");

        // Import v2 zip into a clean root -> succeeds with explicit binding and creates ZERO duplicate games
        let root2 = std::env::temp_dir().join(format!("imugi_catalog_imp_{ns}"));
        let (imp, new_g, _) = package_store::install_package_from_file(&root2, &zip_out, None, None, None, None, None).unwrap();
        assert!(new_g.is_none());
        assert_eq!(imp.target_instance_id, "demo-game-tw");
        assert_eq!(imp.binding_mode, "explicit");
        assert!(imp.matches_game(&installed));
        // GitHub Catalog bundle export + multi-source reload + non-destructive instance recipe update
        let gh_dir = root.join("gh_export");
        let mut up_inst = installed.clone();
        up_inst.pack_version = "1.2.0".into(); up_inst.game_dir = Some("C:\\MyLocalGame".into());
        let (idx_p, cnt) = export_github_catalog_bundle(&[up_inst.clone()], &gh_dir).unwrap();
        assert_eq!(cnt, 1);
        let (merged, errs) = load_catalog_from_sources(&root, &[format!("file://{}", idx_p.display())]);
        assert!(errs.is_empty() && merged.len() == 1 && merged[0].recipe_version == "1.2.0");
        instance::save_instance(&root, &up_inst).unwrap();
        let updated = update_installed_instance_from_recipe(&root, &installed.id, &merged[0]).unwrap();
        assert_eq!(updated.game_dir.as_deref(), Some("C:\\MyLocalGame"));
        assert_eq!(updated.pack_version, "1.2.0");
        let single_p = gh_dir.join("instances").join(format!("{}.json", installed.id));
        let (s_loaded, s_errs) = load_catalog_from_sources(&root, &[format!("file://{}", single_p.display())]);
        assert!(s_errs.is_empty() && s_loaded.len() == 1 && s_loaded[0].id == installed.id);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&root2);
    }

    #[test]
    fn fetch_recipe_blocks_cross_host_and_traversal_recipe_file() {
        let root = std::env::temp_dir();
        let cross_host = CatalogRecipeSummary {
            id: "evil".into(),
            source_url: "https://raw.githubusercontent.com/org/repo/main/instances_catalog.json".into(),
            recipe_file: "https://evil.example/evil.json".into(),
            ..Default::default()
        };
        let err = fetch_recipe_from_summary(&root, &cross_host).unwrap_err();
        assert!(err.contains("cross-host"), "got: {err}");

        let trav = CatalogRecipeSummary {
            id: "trav".into(),
            source_url: "https://raw.githubusercontent.com/org/repo/main/instances_catalog.json".into(),
            recipe_file: "../../secret.json".into(),
            ..Default::default()
        };
        let err2 = fetch_recipe_from_summary(&root, &trav).unwrap_err();
        assert!(err2.contains("traversal"), "got: {err2}");
    }

    #[test]
    fn update_installed_instance_preserves_client_detected_versions_and_keeps_catalog_static() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_cat_ver_prop_{ns}"));
        let gh_dir = root.join("gh_cat");
        let mut cur = GameInstance::new_generic_template();
        cur.id = "azur-demo-jp".into();
        cur.executable_name = "AzurDemoJP.exe".into();
        cur.game_dir = Some(r"D:\Games\AzurDemo".into());
        cur.pack_version = "1.1.0".into();
        cur.detected_game_version = Some("3330236".into());
        cur.detected_stream_version = Some("3330236".into());
        cur.detected_client_version = Some("1.0.2".into());
        cur.detected_game_build_time = Some("2026-12-05T10:00:00Z".into());
        instance::save_instance(&root, &cur).unwrap();

        let mut rec = cur.clone();
        rec.pack_version = "1.1.1".into();
        rec.local_version_probe = Some(crate::instance::LocalVersionRule {
            kind: "yooasset_manifest".into(),
            ..Default::default()
        });
        let (idx_p, _) = export_github_catalog_bundle(&[rec], &gh_dir).unwrap();
        let (merged, errs) = load_catalog_from_sources(&root, &[format!("file://{}", idx_p.display())]);
        assert!(errs.is_empty() && merged.len() == 1);
        assert!(instance_needs_recipe_update(&cur, &merged[0]));

        let updated = update_installed_instance_from_recipe(&root, &cur.id, &merged[0]).unwrap();
        assert_eq!(updated.pack_version, "1.1.1");
        assert!(!instance_needs_recipe_update(&updated, &merged[0]));
        assert_eq!(updated.local_version_probe.as_ref().map(|r| r.kind.as_str()), Some("yooasset_manifest"));
        assert_eq!(updated.detected_game_version.as_deref(), Some("3330236"), "detected_game_version must be preserved");
        assert_eq!(updated.detected_stream_version.as_deref(), Some("3330236"));
        assert_eq!(updated.detected_client_version.as_deref(), Some("1.0.2"));
        assert_eq!(updated.detected_game_build_time.as_deref(), Some("2026-12-05T10:00:00Z"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recipe_update_adopts_probes_unless_custom_version_probe_is_true() {
        let ns = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("imugi_cat_custom_probe_{ns}"));
        let gh_dir = root.join("gh_cat");

        let mut base_cur = GameInstance::new_generic_template();
        base_cur.id = "azur-custom-test".into();
        base_cur.executable_name = "AzurCustom.exe".into();
        base_cur.pack_version = "1.1.1".into();
        base_cur.detected_local_source = Some("yooasset_manifest".into());
        base_cur.detected_remote_version = Some("35380000".into());
        base_cur.detected_remote_checked_at = Some(1_700_000_000);
        base_cur.detected_remote_etag = Some("\"old-etag\"".into());
        base_cur.local_version_probe = Some(crate::instance::LocalVersionRule {
            kind: "pe_version".into(),
            ..Default::default()
        });
        base_cur.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://old.example.com/v.json".into()),
            ..Default::default()
        });

        let mut rec = base_cur.clone();
        rec.pack_version = "1.1.2".into();
        rec.local_version_probe = Some(crate::instance::LocalVersionRule {
            kind: "yooasset_manifest".into(),
            ..Default::default()
        });
        rec.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "client_log".into(),
            path: Some("PersistentDataPath/Log/MJLog_*.log".into()),
            pattern: Some(r"Asset server:\[[0-9]+\.([0-9]+)\.".into()),
            ..Default::default()
        });
        let (idx_p, _) = export_github_catalog_bundle(&[rec], &gh_dir).unwrap();
        let (merged, errs) = load_catalog_from_sources(&root, &[format!("file://{}", idx_p.display())]);
        assert!(errs.is_empty() && merged.len() == 1);

        // Case 1: custom_version_probe == false -> adopts recipe probes & clears stale remote cache
        base_cur.custom_version_probe = false;
        instance::save_instance(&root, &base_cur).unwrap();
        let adopted = update_installed_instance_from_recipe(&root, &base_cur.id, &merged[0]).unwrap();
        assert!(!adopted.custom_version_probe);
        assert_eq!(adopted.local_version_probe.as_ref().map(|r| r.kind.as_str()), Some("yooasset_manifest"));
        assert_eq!(adopted.remote_version_probe.as_ref().map(|r| r.kind.as_str()), Some("client_log"));
        assert_eq!(adopted.detected_local_source.as_deref(), Some("yooasset_manifest"));
        assert!(adopted.detected_remote_version.is_none(), "remote cache must clear when remote probe changed");
        assert!(adopted.detected_remote_etag.is_none());

        // Case 2: custom_version_probe == true -> preserves user's probes and matching remote cache
        base_cur.custom_version_probe = true;
        instance::save_instance(&root, &base_cur).unwrap();
        let preserved = update_installed_instance_from_recipe(&root, &base_cur.id, &merged[0]).unwrap();
        assert!(preserved.custom_version_probe);
        assert_eq!(preserved.local_version_probe.as_ref().map(|r| r.kind.as_str()), Some("pe_version"));
        assert_eq!(preserved.remote_version_probe.as_ref().map(|r| r.kind.as_str()), Some("http_json"));
        assert_eq!(preserved.detected_remote_version.as_deref(), Some("35380000"));
        assert_eq!(preserved.detected_remote_etag.as_deref(), Some("\"old-etag\""));
        assert_eq!(preserved.detected_local_source.as_deref(), Some("yooasset_manifest"));

        let _ = fs::remove_dir_all(&root);
    }
}
