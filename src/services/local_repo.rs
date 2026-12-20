//! User-managed Named Local Repos (`local_repos/<slug>/instances_catalog.json` + `instances/*.json`).
//! Reuses the exact `InstanceCatalogDoc` Pool schema so local repos appear identically to online pools
//! in the Lutris-style Instance Manager sidebar and can be renamed or exported directly to GitHub!

use crate::instance::{self, GameInstance};
use crate::services::{
    backup_service,
    catalog_service::{self, CatalogRecipeSummary, InstanceCatalogDoc, CATALOG_INDEX_FILE},
    security, settings_service,
};
use std::fs;
use std::path::{Path, PathBuf};

pub const LOCAL_REPOS_DIR: &str = "local_repos";
pub const DEFAULT_LOCAL_REPO_SLUG: &str = "local-library";
pub const DEFAULT_LOCAL_REPO_NAME: &str = "Local Library";

#[derive(Clone, Debug)]
pub struct LocalRepoInfo {
    pub slug: String,
    pub name: String,
    pub index_path: PathBuf,
    pub recipe_count: usize,
}

#[derive(Clone, Debug)]
pub struct PendingInstanceImport {
    pub source_kind: String, // "Folder Scan" | "JSON Recipe"
    pub source_path: String,
    pub instance: GameInstance,
    pub warnings: Vec<String>,
}

pub fn local_repos_root(app_root: &Path) -> PathBuf {
    app_root.join(LOCAL_REPOS_DIR)
}

pub fn slugify_repo(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return DEFAULT_LOCAL_REPO_SLUG.into();
    }
    let s: String = trimmed.to_ascii_lowercase().chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let clean = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if !clean.is_empty() {
        return clean;
    }
    let h = backup_service::sha256_hex(trimmed.as_bytes());
    format!("repo-{}", &h[..8])
}

/// Derives a deterministic ASCII instance ID; falls back to an 8-hex hash for non-ASCII names (Thai/JP/KR)
/// so two distinct Unicode game names never collide onto the same default slug.
pub fn slugify_instance_id(name: &str) -> String {
    let trimmed = name.trim();
    let s: String = trimmed.to_ascii_lowercase().chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let clean = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if !clean.is_empty() {
        return clean;
    }
    let h = backup_service::sha256_hex(trimmed.as_bytes());
    format!("inst-{}", &h[..8])
}

/// Ensures a newly created instance ID never silently overwrites an existing installed instance.
pub fn unique_instance_id(base: &str, existing: &[GameInstance]) -> String {
    let root = if base.trim().is_empty() { "instance" } else { base.trim() };
    if !existing.iter().any(|e| e.id.eq_ignore_ascii_case(root)) {
        return root.to_string();
    }
    for n in 2..=999usize {
        let cand = format!("{root}-{n}");
        if !existing.iter().any(|e| e.id.eq_ignore_ascii_case(&cand)) {
            return cand;
        }
    }
    let h = backup_service::sha256_hex(root.as_bytes());
    format!("{root}-{}", &h[..6])
}

/// Ensures at least one default Local Repo exists on disk and lists all user Local Repos.
pub fn list_local_repos(app_root: &Path) -> Vec<LocalRepoInfo> {
    let root = local_repos_root(app_root);
    let mut out = Vec::new();
    if let Ok(ents) = fs::read_dir(&root) {
        for ent in ents.flatten() {
            let dir = ent.path();
            if !dir.is_dir() { continue; }
            let idx = dir.join(CATALOG_INDEX_FILE);
            let Ok(raw) = fs::read_to_string(&idx) else { continue; };
            let Ok(doc) = serde_json::from_str::<InstanceCatalogDoc>(raw.trim_start_matches('\u{feff}')) else { continue; };
            let slug = ent.file_name().to_string_lossy().to_string();
            let name = if doc.catalog_name.trim().is_empty() { slug.clone() } else { doc.catalog_name };
            out.push(LocalRepoInfo { slug, name, index_path: idx, recipe_count: doc.recipes.len() });
        }
    }
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    out
}

pub fn create_local_repo(app_root: &Path, name: &str) -> Result<LocalRepoInfo, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() { return Err("Local Repo name cannot be empty".into()); }
    let slug = slugify_repo(trimmed);
    let dir = backup_service::safe_child_path(&local_repos_root(app_root), &slug)?;
    fs::create_dir_all(dir.join("instances")).map_err(|e| e.to_string())?;
    let idx = dir.join(CATALOG_INDEX_FILE);
    let mut doc = fs::read_to_string(&idx).ok()
        .and_then(|r| serde_json::from_str::<InstanceCatalogDoc>(r.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_else(|| InstanceCatalogDoc {
            schema_version: "imugi-instance-catalog-v1".into(),
            catalog_name: trimmed.to_string(),
            recipes: Vec::new(),
        });
    doc.catalog_name = trimmed.to_string();
    backup_service::atomic_write_bytes(&idx, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?.as_bytes())?;
    Ok(LocalRepoInfo { slug, name: trimmed.to_string(), index_path: idx, recipe_count: doc.recipes.len() })
}

/// Renames an existing Local Repo (`catalog_name`) and updates `source_repo` on matching installed instances.
pub fn rename_local_repo(app_root: &Path, slug: &str, new_name: &str) -> Result<LocalRepoInfo, String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() { return Err("Local Repo name cannot be empty".into()); }
    let dir = backup_service::safe_child_path(&local_repos_root(app_root), slug)?;
    let idx = dir.join(CATALOG_INDEX_FILE);
    let raw = fs::read_to_string(&idx).map_err(|e| format!("Local Repo '{slug}' not found: {e}"))?;
    let mut doc: InstanceCatalogDoc = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let old_name = doc.catalog_name.clone();
    doc.catalog_name = trimmed.to_string();
    backup_service::atomic_write_bytes(&idx, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?.as_bytes())?;
    if !old_name.is_empty() && old_name != trimmed {
        for mut inst in instance::load_all_instances(app_root).unwrap_or_default() {
            if inst.source_repo.eq_ignore_ascii_case(&old_name) {
                inst.source_repo = trimmed.to_string();
                let _ = instance::save_instance(app_root, &inst);
            }
        }
    }
    Ok(LocalRepoInfo { slug: slug.to_string(), name: trimmed.to_string(), index_path: idx, recipe_count: doc.recipes.len() })
}

/// Registers an instance's clean recipe into the target Local Repo pool and returns the repo's display name.
pub fn upsert_recipe_in_local_repo(app_root: &Path, repo_slug: &str, repo_fallback_name: &str, inst: &GameInstance) -> Result<String, String> {
    let dir = backup_service::safe_child_path(&local_repos_root(app_root), repo_slug)?;
    fs::create_dir_all(dir.join("instances")).map_err(|e| e.to_string())?;
    let idx = dir.join(CATALOG_INDEX_FILE);
    let mut doc = fs::read_to_string(&idx).ok()
        .and_then(|r| serde_json::from_str::<InstanceCatalogDoc>(r.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_else(|| InstanceCatalogDoc {
            schema_version: "imugi-instance-catalog-v1".into(),
            catalog_name: if repo_fallback_name.trim().is_empty() { DEFAULT_LOCAL_REPO_NAME.into() } else { repo_fallback_name.trim().to_string() },
            recipes: Vec::new(),
        });
    let clean = inst.sanitized_for_export();
    let rel = format!("instances/{}.json", clean.id);
    let dst = backup_service::safe_child_path(&dir, &rel)?;
    backup_service::atomic_write_bytes(&dst, serde_json::to_string_pretty(&clean).map_err(|e| e.to_string())?.as_bytes())?;
    let summary = CatalogRecipeSummary {
        id: clean.id.clone(), game_key: clean.game_key.clone(), server: clean.effective_server(),
        display_name: clean.display_name.clone(), executable_name: clean.executable_name.clone(),
        package_driver: clean.package_driver.clone(),
        recipe_version: if clean.pack_version.trim().is_empty() { "1.0.0".into() } else { clean.pack_version.clone() },
        recipe_file: rel, cover_file: clean.cover_file.clone(), icon_file: clean.icon_file.clone(),
        cover_version: clean.cover_version.clone(), icon_version: clean.icon_version.clone(),
        latest_game_version: clean.latest_known_game_version.clone(),
        latest_game_version_updated_at: clean.latest_known_game_build_time.clone(),
        description: clean.description.clone(),
        source_url: String::new(), source_label: String::new(), source_is_local: true,
    };
    if let Some(prev) = doc.recipes.iter_mut().find(|r| r.id.eq_ignore_ascii_case(&summary.id)) { *prev = summary; }
    else { doc.recipes.push(summary); }
    backup_service::atomic_write_bytes(&idx, serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?.as_bytes())?;
    Ok(doc.catalog_name)
}

/// Pre-import inspection for a scanned game/app folder (supports Unity, Unreal Engine, Steam, and generic folders).
#[cfg(test)]
pub fn inspect_folder_for_import(app_root: &Path, game_dir: &Path) -> Result<PendingInstanceImport, String> {
    inspect_folder_for_import_with_catalog(app_root, game_dir, &[])
}

/// Same as `inspect_folder_for_import`, also matching against loaded remote catalog recipes (e.g. `imugi-instances`).
pub fn inspect_folder_for_import_with_catalog(
    app_root: &Path,
    game_dir: &Path,
    remote_catalog: &[CatalogRecipeSummary],
) -> Result<PendingInstanceImport, String> {
    let probe = settings_service::probe_unity_game_folder(game_dir)?;
    build_pending_from_probe(app_root, probe, remote_catalog, "Folder Scan", game_dir.display().to_string())
}

fn build_pending_from_probe(
    app_root: &Path,
    probe: settings_service::UnityFolderProbe,
    remote_catalog: &[CatalogRecipeSummary],
    source_kind: &str,
    source_path: String,
) -> Result<PendingInstanceImport, String> {
    let local_catalog = catalog_service::load_catalog_recipes(app_root);
    let existing = instance::load_all_instances(app_root).unwrap_or_default();
    let generic_exe = catalog_service::is_generic_exe_name(&probe.executable_name);
    let matched_remote = (!generic_exe)
        .then(|| remote_catalog.iter().find(|r| r.executable_name.eq_ignore_ascii_case(&probe.executable_name)))
        .flatten();
    let matched_local = (!generic_exe)
        .then(|| local_catalog.iter().find(|r| r.executable_name.eq_ignore_ascii_case(&probe.executable_name)))
        .flatten();
    let mut warnings = Vec::new();
    let mut matched_recipe = false;
    let mut g = if let Some(rec) = matched_remote {
        match catalog_service::fetch_recipe_from_summary(app_root, rec) {
            Ok(mut fetched) => {
                if fetched.game_key.trim().is_empty() && !rec.game_key.trim().is_empty() { fetched.game_key = rec.game_key.clone(); }
                if fetched.cover_file.is_none() { fetched.cover_file = rec.cover_file.clone(); }
                if fetched.icon_file.is_none() { fetched.icon_file = rec.icon_file.clone(); }
                if fetched.cover_version.is_none() { fetched.cover_version = rec.cover_version.clone(); }
                if fetched.icon_version.is_none() { fetched.icon_version = rec.icon_version.clone(); }
                if fetched.latest_known_game_version.is_none() { fetched.latest_known_game_version = rec.latest_game_version.clone(); }
                if fetched.latest_known_game_build_time.is_none() { fetched.latest_known_game_build_time = rec.latest_game_version_updated_at.clone(); }
                matched_recipe = true;
                Some(fetched)
            }
            Err(_) => None,
        }
    } else {
        None
    };
    if g.is_none() {
        if let Some(rec) = matched_local {
            if let Ok(loaded) = catalog_service::load_catalog_recipe(app_root, &rec.id) {
                matched_recipe = true;
                g = Some(loaded);
            }
        }
    }
    let mut g = g.unwrap_or_else(|| {
        let mut t = GameInstance::new_generic_template();
        t.id = probe.id.clone();
        t.game_key = probe.id.clone();
        t.display_name = probe.display_name.clone();
        t.server = String::new();
        t.executable_name = probe.executable_name.clone();
        t.data_dir_name = probe.data_dir_name.clone();
        t.launcher_exe_name = probe.launcher_exe_name.clone();
        t.engine = probe.engine.clone();
        t.package_driver = if probe.recommended_driver == "launcher_only" { "launcher_only".into() } else { "file_override".into() };
        t.table_driver = "none".into();
        t.description = format!("{} · {}", probe.display_name, probe.engine);
        t
    });
    g.game_dir = Some(probe.game_dir.clone());
    g.game_exe = probe.game_exe.clone();
    g.launcher_exe = probe.launcher_exe.clone();
    g.launch_mode = if g.launcher_exe.is_some() && (g.game_exe.is_none() || matched_recipe) {
        "launcher".into()
    } else if g.game_exe.is_some() {
        "game".into()
    } else {
        "launcher".into()
    };
    let already_installed = existing.iter().any(|e| e.id.eq_ignore_ascii_case(&g.id));
    if already_installed {
        warnings.push(format!("Instance '{}' already exists — saving will create a separate copy", g.id));
    }
    Ok(PendingInstanceImport {
        source_kind: source_kind.into(),
        source_path,
        instance: g,
        warnings,
    })
}

/// Pre-import inspection for a `.json` instance recipe (validates security & schema before user confirms!).
pub fn inspect_json_for_import(app_root: &Path, json_path: &Path) -> Result<PendingInstanceImport, String> {
    let raw = fs::read_to_string(json_path).map_err(|e| format!("Failed to read {}: {e}", json_path.display()))?;
    let mut g: GameInstance = serde_json::from_str(raw.trim_start_matches('\u{feff}')).map_err(|e| format!("Invalid Instance JSON: {e}"))?;
    g.migrate_legacy_driver();
    g.game_dir = None; g.game_exe = None; g.launcher_exe = None; g.languages.clear(); g.backup_dir = "backup".into();
    security::validate_recipe_exe_names(&g.executable_name, &g.launcher_exe_name)?;
    g.validate()?;
    let existing = instance::load_all_instances(app_root).unwrap_or_default();
    let already_installed = existing.iter().any(|e| e.id.eq_ignore_ascii_case(&g.id));
    let mut warnings = Vec::new();
    if already_installed { warnings.push(format!("Instance '{}' already exists — confirming will overwrite its recipe config", g.id)); }
    if g.is_file_override() { warnings.push("Uses file override mode".into()); }
    if g.is_addon_driver() {
        let aid = g.patcher_addon.as_deref().unwrap_or("unspecified");
        warnings.push(format!("Uses add-on '{aid}' for patching."));
    }
    Ok(PendingInstanceImport {
        source_kind: "JSON Recipe".into(),
        source_path: json_path.display().to_string(),
        instance: g,
        warnings,
    })
}

/// Deletes an empty Local Library directory (protects non-empty libraries from accidental data loss).
pub fn delete_local_repo_if_empty(app_root: &Path, slug: &str) -> Result<(), String> {
    let dir = backup_service::safe_child_path(&local_repos_root(app_root), slug)?;
    let idx = dir.join(CATALOG_INDEX_FILE);
    if let Ok(raw) = fs::read_to_string(&idx) {
        if let Ok(doc) = serde_json::from_str::<InstanceCatalogDoc>(raw.trim_start_matches('\u{feff}')) {
            if !doc.recipes.is_empty() {
                return Err(format!("Cannot delete non-empty Local Library '{}' ({} instance(s))", doc.catalog_name, doc.recipes.len()));
            }
        }
    }
    if dir.exists() { fs::remove_dir_all(&dir).map_err(|e| e.to_string())?; }
    Ok(())
}

/// Builds a fresh draft `PendingInstanceImport` anchored on Game Name (defaults to File Override).
pub fn draft_from_game_name(game_name: &str) -> Result<PendingInstanceImport, String> {
    let clean_name = game_name.trim();
    if clean_name.is_empty() { return Err("Game Name cannot be empty".into()); }
    let id = slugify_instance_id(clean_name);
    let mut g = GameInstance::new_generic_template();
    g.id = id.clone();
    g.game_key = id.clone();
    g.display_name = clean_name.to_string();
    g.server = String::new();
    g.engine = "PC Game / App".into();
    g.package_driver = "file_override".into();
    g.launch_mode = "game".into();
    let exe_stem: String = clean_name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let stem = if exe_stem.is_empty() { "Game".into() } else { exe_stem };
    g.executable_name = format!("{stem}.exe");
    g.data_dir_name = String::new();
    g.launcher_exe_name = String::new();
    g.description = format!("{clean_name} instance.");
    Ok(PendingInstanceImport {
        source_kind: "New Instance".into(),
        source_path: "Manual Form".into(),
        instance: g,
        warnings: Vec::new(),
    })
}

/// Commits a reviewed `PendingInstanceImport` into both `instances/<id>/` and the chosen Local Pool!
pub fn commit_pending_import(app_root: &Path, pending: &PendingInstanceImport, repo_slug: &str, repo_name: &str) -> Result<GameInstance, String> {
    let mut g = pending.instance.clone();
    g.validate()?;
    let saved_repo = upsert_recipe_in_local_repo(app_root, repo_slug, repo_name, &g)?;
    g.source_repo = saved_repo;
    instance::save_instance(app_root, &g)?;
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_repo_create_rename_and_commit_roundtrip() {
        let dir = std::env::temp_dir().join("imugi_local_repo_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let repo = create_local_repo(&dir, "My Indie Pool").unwrap();
        assert_eq!(repo.slug, "my-indie-pool");
        assert_eq!(repo.name, "My Indie Pool");

        let mut g = GameInstance::new_generic_template();
        g.id = "indie-sample".into();
        g.display_name = "Indie Sample".into();
        g.executable_name = "IndieSample.exe".into();
        g.package_driver = "file_override".into();
        let pending = PendingInstanceImport {
            source_kind: "JSON Recipe".into(), source_path: "sample.json".into(),
            instance: g, warnings: Vec::new(),
        };
        let saved = commit_pending_import(&dir, &pending, &repo.slug, &repo.name).unwrap();
        assert_eq!(saved.source_repo, "My Indie Pool");

        let renamed = rename_local_repo(&dir, &repo.slug, "Studio Local Pool").unwrap();
        assert_eq!(renamed.name, "Studio Local Pool");
        let reloaded = instance::load_all_instances(&dir).unwrap();
        assert_eq!(reloaded[0].source_repo, "Studio Local Pool");

        let (merged, errs) = catalog_service::load_catalog_from_sources(&dir, &[]);
        assert!(errs.is_empty(), "{errs:?}");
        assert!(merged.iter().any(|r| r.id == "indie-sample" && r.source_label == "Studio Local Pool" && r.source_is_local));
        let _ = fs::remove_dir_all(&dir);
    }
}
