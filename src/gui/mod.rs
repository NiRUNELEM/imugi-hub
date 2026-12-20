mod icons;
pub mod progress;
mod silent;
mod theme;
mod views;
mod views_home;
mod views_hub;
mod views_new;
mod views_settings;
mod views_tabs;
mod views_target;
mod worker;
pub use views_target::{ToolTargetDraft, ToolTargetEditorMode, ToolTargetFilter, ToolTargetSubTab};
pub use worker::resolve_restore_target_dir;

use crate::instance::{self, GameInstance};
use crate::services::{
    addon_service::{self, AddonManifest},
    backup_service::{self, BackupManifest},
    catalog_service::{self, CatalogRecipeSummary},
    game_assets::{self, MasterStats},
    instance_service::{self, RegistryEntry},
    launcher_service::{self, HealthLevel, PreLaunchReport},
    local_repo::{self, LocalRepoInfo, PendingInstanceImport},
    package_store::{self, ModPackage},
    security,
    settings_service::{self, AppUpdateInfo, LauncherSettings},
    updater_service::{self, GarbageReport, PackUpdateExact},
};
use rune::{App, AppSpec, Image, ImageCache, TextEdit, Tx, Waker};
use std::{collections::HashMap, fs, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::{self, Receiver, Sender}, Arc}};

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/icon.png");
pub const DEFAULT_COVER_PNG: &[u8] = include_bytes!("../../assets/default_cover.png");
pub const DEFAULT_APP_BG_JPG: &[u8] = include_bytes!("../../assets/default_bg.jpg");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstanceTab { Overview, Packages, Backup, Settings, Log }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolTab { Target, Workbench, Publish, Log }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab { General, Appearance, Sources, Storage, About }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceSubTab { Theme, Surfaces }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcesSubTab { Instances, Addons }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogTab { Instances, Installed, Create, Import }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddonManagerTab { Addons, Installed }
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PoolFilter { All, AllLocal, Group(String) }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackConfigTab { Languages, Sources, Import }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagSubTab { Overview, Packages, Log }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    ToolsHub,
    NewInstance,
    AddonManager,
    AppSettings,
    Instance { idx: usize, tab: InstanceTab },
    ToolWorkspace { addon_idx: usize, tab: ToolTab },
}

#[allow(clippy::large_enum_variant, reason = "modal enum carries InstallAddon manifest inline for direct pattern matching")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmAction {
    DeleteInstance { id: String, name: String },
    DeletePackage { pack_id: String, name: String },
    RestoreOriginal,
    CleanBackup,
    DiscardStaleBackup { backup_build: String, live_build: String },
    CleanLegacyBackup,
    ResetCustomizations,
    ResetAppSettings,
    RemoveCatalogSource { idx: usize, label: String },
    RemoveInstanceSource { idx: usize, label: String },
    RemoveAddonSource { idx: usize, label: String },
    InstallAddon(AddonManifest),
    UninstallAddon { id: String, name: String },
    PatchBuildMismatch { pack_name: String, pack_build: String, game_build: String, is_pack_older: bool, is_binary_overlay: bool, switch_pack: Option<(String, String)>, convert_via_addon: Option<(String, bool)> },
    SwitchLanguagePack { pack_id: String, lang_code: String, pack_name: String },
    ChangeStorageDir(PathBuf),
    ResetStorageDir,
    WipeAllAppData { blockers: Vec<String> },
}

#[derive(Clone, Debug)]
pub enum PendingThirdPartyAction {
    AddAddonSourceUrl(String),
    Worker(WorkerAction),
    ToolWorker(WorkerAction),
}

#[derive(Clone, Debug)]
pub struct HubSummary {
    pub game_found: bool, pub update_available: bool,
    pub game_running: bool, pub launcher_running: bool,
    pub active_lang: Option<String>, pub manifest_ver: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspacePipelineStats {
    pub target_id: String,
    pub workspace_dir: PathBuf,
    pub origin_count: Option<usize>,
    pub delta_count: Option<usize>,
    pub master_translated: usize,
    pub master_total: usize,
    pub master_present: bool,
    pub master_path: Option<PathBuf>,
    pub has_test_backup: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QaAuditIssue {
    pub raw: String,
    pub kind: String,
    pub key: String,
    pub detail: String,
    pub source: String,
    pub current_target: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QaAuditReport {
    pub target_id: String,
    pub master_path: Option<PathBuf>,
    pub pass: bool,
    pub total_entries: usize,
    pub total_issues: usize,
    pub summary: String,
    pub issues: Vec<QaAuditIssue>,
}

#[derive(Clone, Debug)]
pub enum WorkerAction {
    Rescan, CheckInstanceVersion, AutoScanPaths, LaunchOfficial, ApplyPatch, ApplyPatchForceAddon, RestoreOriginal, RestoreAndLaunch,
    SwitchLanguagePack { pack_id: String, lang_code: String, force_addon_convert: bool },
    InspectGameFolder, PickPendingGameDir, PickPendingGameExe, PickPendingLauncherExe, PickPendingCover, PickPendingIcon, InspectInstanceRecipe, ExportInstanceRecipe, ExportInstanceRecipeById(String),
    ProbeDraftVersion { instance: Box<GameInstance>, target: ProbeDraftTarget },
    RefreshCatalog, AddCatalogLocalSource, InstallCatalogRecipe(CatalogRecipeSummary),
    UpdateCatalogInstance(String, CatalogRecipeSummary), UpdateAllCatalogInstances(Vec<(String, CatalogRecipeSummary)>), ExportGitHubCatalog(Option<String>), CheckAppUpdate, ApplyAppUpdate(AppUpdateInfo),
    ImportPack, BuildModPackage, BuildStandaloneOverlayPack { addon_id: String }, PublishPackageSource,
    RefreshInstanceSources, AddInstanceLocalSource, InstallRegistryChannel(String), UpdateInstalledPackages(Vec<String>),
    VerifyBackup, CleanBackup, CleanGarbage(bool),
    ResetCustomizations,
    RefreshAddonSources, AddAddonLocalSource, ImportLocalAddonZip, InstallAddon(AddonManifest), UpdateAllAddons(Vec<AddonManifest>),
    RunAddonAction { addon_id: String, action_id: String },
    RunGameUpdateFlow { addon_id: String },
    RunMergeAndAudit { addon_id: String },
    RunQaAudit { addon_id: String },
    SaveQaFixesAndReaudit { addon_id: String, edits: Vec<(String, String)>, reaudit: bool },
    RunWorkspaceDryRun { addon_id: String },
    RunWorkspaceTestPatch { addon_id: String },
    RestoreWorkspaceTestPatch,
    ImportWorkspaceZip, ExportWorkspaceZip,
    BrowseGameDir, BrowseGameExe, BrowseLauncherExe, BrowseToolGameDir, BrowseToolGameExe,
    PickCoverImage, PickInstanceIcon, PickAppBackground,
    BrowseStorageDir, ApplyStorageDir(PathBuf), ResetStorageDir, WipeAllAppData,
    BrowseLogDir, ExportLogs,
}

#[derive(Clone, Debug)]
pub enum SettingsPatch {
    CatalogSources(Vec<String>),
    AddonSources(Vec<String>),
    AppBackground(String),
    LogDir(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeDraftTarget {
    CreateInstance,
    ToolIde,
    InstanceSettings,
}

#[derive(Clone, Debug)]
pub struct DraftProbeOutcome {
    pub target: ProbeDraftTarget,
    pub local: Option<crate::services::version_probe::LocalProbeResult>,
    pub remote: Option<crate::services::version_probe::RemoteProbeResult>,
    pub http_status: Option<u16>,
    pub error: Option<String>,
}

#[allow(clippy::large_enum_variant, reason = "single-shot worker completion channel carries full snapshot once per action")]
pub enum WorkerMsg {
    Progress(f32, String),
    DiagLog(&'static str, String),
    Done {
        target_instance_id: Option<String>,
        report: Option<PreLaunchReport>, master_stats: Option<MasterStats>, font_sizes: Vec<(String, u64)>,
        pack_sha_status: Option<(usize, usize)>, backup_manifest: Option<BackupManifest>,
        updated_settings: Option<SettingsPatch>, updated_instances: Option<(Vec<GameInstance>, Option<usize>)>,
        updated_packages: Option<Vec<ModPackage>>, updated_catalog: Option<Vec<CatalogRecipeSummary>>,
        updated_addons: Option<Vec<AddonManifest>>, available_addons: Option<Vec<AddonManifest>>,
        app_update: Option<Result<AppUpdateInfo, String>>,
        staged_app_update: Option<updater_service::StagedAppUpdate>,
        discovered: Option<Vec<RegistryEntry>>, pending_import: Option<PendingInstanceImport>,
        pending_form_pick: Option<(u8, PathBuf)>,
        pending_storage_dir: Option<PathBuf>, new_app_root: Option<PathBuf>,
        tool_picked_target: Option<(PathBuf, Option<PathBuf>)>,
        workspace_stats: Option<WorkspacePipelineStats>,
        qa_audit_report: Option<QaAuditReport>,
        saved_qa_edits: Vec<(String, String)>,
        draft_probe_result: Option<DraftProbeOutcome>,
        open_imported: bool, open_update_modal: bool, start_session_watch: bool, not_found: bool,
        summary: Result<String, String>, exit_app: bool,
    },
}

pub struct SlideScrollTrack {
    actual: std::sync::atomic::AtomicU32,
    max: std::sync::atomic::AtomicU32,
    target: std::sync::atomic::AtomicU32,
    last_clock: AtomicU64,
}

impl SlideScrollTrack {
    pub fn new() -> Self {
        Self {
            actual: std::sync::atomic::AtomicU32::new(0),
            max: std::sync::atomic::AtomicU32::new(f32::NAN.to_bits()),
            target: std::sync::atomic::AtomicU32::new(0),
            last_clock: AtomicU64::new(0),
        }
    }
    pub fn reset(&self) {
        self.actual.store(0, Ordering::Relaxed);
        self.max.store(f32::NAN.to_bits(), Ordering::Relaxed);
        self.target.store(0, Ordering::Relaxed);
        self.last_clock.store(0, Ordering::Relaxed);
    }
    pub fn sync_x(&self, offset_x: f32, max_x: f32) {
        self.actual.store(offset_x.to_bits(), Ordering::Relaxed);
        self.max.store(max_x.to_bits(), Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DragAxis {
    X,
    Y,
}

/// Lock-free 2D scroll offset/max tracker shared with `on_scroll_offset` callbacks.
pub struct ScrollTrack2D {
    pub x: std::sync::atomic::AtomicU32,
    pub y: std::sync::atomic::AtomicU32,
    pub max_x: std::sync::atomic::AtomicU32,
    pub max_y: std::sync::atomic::AtomicU32,
}

impl ScrollTrack2D {
    pub fn new() -> Self {
        Self {
            x: std::sync::atomic::AtomicU32::new(0),
            y: std::sync::atomic::AtomicU32::new(0),
            max_x: std::sync::atomic::AtomicU32::new(f32::NAN.to_bits()),
            max_y: std::sync::atomic::AtomicU32::new(f32::NAN.to_bits()),
        }
    }
    pub fn sync(&self, ox: f32, oy: f32, mx: f32, my: f32) {
        self.x.store(ox.to_bits(), Ordering::Relaxed);
        self.y.store(oy.to_bits(), Ordering::Relaxed);
        self.max_x.store(mx.to_bits(), Ordering::Relaxed);
        self.max_y.store(my.to_bits(), Ordering::Relaxed);
    }
    pub fn get(&self, axis: DragAxis) -> (f32, f32) {
        match axis {
            DragAxis::X => (f32::from_bits(self.x.load(Ordering::Relaxed)), f32::from_bits(self.max_x.load(Ordering::Relaxed))),
            DragAxis::Y => (f32::from_bits(self.y.load(Ordering::Relaxed)), f32::from_bits(self.max_y.load(Ordering::Relaxed))),
        }
    }
}

#[derive(Default)]
pub struct DragScrollGesture {
    pub start_scroll: f32,
    pub prev_delta: f32,
    pub prev_clock: f64,
    pub velocity: f32,
    pub dragged: bool,
}

pub struct AppState {
    pub app_root: PathBuf, pub settings: LauncherSettings, pub instances: Vec<GameInstance>,
    pub packages: Vec<ModPackage>, pub catalog_recipes: Vec<CatalogRecipeSummary>, pub hub_summaries: Vec<HubSummary>,
    pub installed_addons: Vec<AddonManifest>, pub available_addons: Vec<AddonManifest>,
    pub route: Route, pub settings_tab: SettingsTab, pub appearance_subtab: AppearanceSubTab, pub sources_subtab: SourcesSubTab, pub catalog_tab: CatalogTab, pub catalog_updates_view: bool, pub pool_filter: PoolFilter,
    cached_active_packs: Vec<package_store::GamePackOption>,
    cached_selected_pack: Option<package_store::GamePackOption>,
    pub addon_mgr_tab: AddonManagerTab, pub addon_updates_view: bool, pub addon_search: TextEdit,
    pub local_repos: Vec<LocalRepoInfo>, pub active_local_repo_slug: String, pub local_repo_name_input: TextEdit,
    pub pending_name_input: TextEdit, pub pending_server_input: TextEdit, pub pending_exe_input: TextEdit,
    pub pending_data_dir_input: TextEdit, pub pending_scan_paths_input: TextEdit, pub pending_sources_input: TextEdit,
    pub pending_patcher_addon_input: TextEdit,
    pub pending_source_lang_input: TextEdit, pub pending_target_lang_input: TextEdit,
    pub pending_engine_input: TextEdit, pub pending_driver_config_input: TextEdit,
    pub pending_author_input: TextEdit, pub pending_desc_input: TextEdit, pub pending_game_key_input: TextEdit,
    pub pending_local_probe_kind: String, pub pending_local_probe_path: TextEdit, pub pending_local_probe_selector: TextEdit,
    pub pending_remote_probe_kind: String, pub pending_remote_probe_url: TextEdit, pub pending_remote_probe_selector: TextEdit,
    pub pending_remote_probe_http: views_target::RemoteProbeHttpOpts,
    pub pending_probe_status: Option<(bool, String)>,
    pub pending_advanced_open: bool,
    pub pending_driver: String, pub pending_launch_mode: String,
    pub pending_game_dir: Option<String>, pub pending_game_exe: Option<String>, pub pending_launcher_exe: Option<String>,
    pub pending_cover_src: Option<PathBuf>, pub pending_icon_src: Option<PathBuf>,
    pub pending_cover_preview: Option<Image>, pub pending_icon_preview: Option<Image>,
    pub pending_editor_mode: ToolTargetEditorMode,
    pub pending_raw_json: TextEdit,
    pub pending_json_error: Option<String>,
    pub pending_custom_addon_mode: bool,
    pub pending_form_error: Option<String>,
    pub pending_import: Option<PendingInstanceImport>,
    pub pack_config_tab: PackConfigTab, pub diag_subtab: DiagSubTab, pub active_idx: usize,
    pub wiz_pack_dropdown_open: bool, pub lang_dropdown_open: bool, pub wiz_focus_step: Option<u8>,
    pub tool_instance_idx: usize, pub tool_custom_game_dir: Option<PathBuf>, pub tool_custom_game_exe: Option<PathBuf>,
    pub tool_target_subtab: ToolTargetSubTab, pub tool_target_search: TextEdit, pub tool_target_filter: ToolTargetFilter,
    pub tool_target_editor_mode: ToolTargetEditorMode, pub tool_target_draft: ToolTargetDraft,
    pub tool_workspace_menu_open: bool, pub tool_selected_action_id: String,
    pub tool_input_edits: std::collections::BTreeMap<String, TextEdit>,
    pub tool_input_values: std::collections::BTreeMap<String, String>,
    pub tool_ws_stats: WorkspacePipelineStats,
    pub tool_ws_stats_rx: Option<Receiver<WorkspacePipelineStats>>,
    pub tool_qa_report: Option<QaAuditReport>,
    pub tool_qa_edits: std::collections::BTreeMap<String, TextEdit>,
    pub catalog_search: TextEdit, pub catalog_input: TextEdit, pub addon_source_input: TextEdit,
    pub dev_server_input: TextEdit, pub registry_input: TextEdit,
    pub inst_ver_editor_open: bool,
    pub inst_lprobe_kind: String, pub inst_lprobe_path: TextEdit, pub inst_lprobe_selector: TextEdit,
    pub inst_rprobe_kind: String, pub inst_rprobe_url: TextEdit, pub inst_rprobe_selector: TextEdit,
    pub inst_rprobe_http: views_target::RemoteProbeHttpOpts,
    pub inst_probe_test_status: Option<(bool, String)>,
    pub inst_probe_last_test_at: u64,
    pub app_update_info: Option<AppUpdateInfo>, pub app_update_err: Option<String>,
    pub staged_app_update: Option<updater_service::StagedAppUpdate>,
    pub install_cancel: Arc<AtomicBool>,
    pub discover_entries: Vec<RegistryEntry>, pub silent_pack_updates: usize, pub startup_checked: bool,
    pub catalog_refresh_gen: u64, pub app_update_check_gen: u64,
    pub report: PreLaunchReport, pub backup_manifest: Option<BackupManifest>, pub backup_show_files: bool, pub backup_history_count: usize,
    pub garbage_report: GarbageReport, pub master_stats: Option<MasterStats>, pub font_sizes: Vec<(String, u64)>, pub pack_sha_status: Option<(usize, usize)>,
    pub busy: bool, pub busy_label: String, pub progress: f32,
    pub surface_progress: Vec<progress::SurfaceProgress>, pub active_progress_target: Option<String>,
    pub console_errors_only: bool, pub scoped_logs: HashMap<String, Vec<String>>, pub active_worker_log_scope: String,
    pub img_cache: ImageCache, img_waker: Arc<std::sync::RwLock<Option<Waker>>>, pub brand_icon: Image, pub default_cover: Image, pub app_bg_image: Option<Image>,
    pub icons: icons::IconSet, pub i18n: crate::i18n::I18n, pub update_modal_open: bool, pub welcome_modal_open: bool, pub confirm_modal: Option<ConfirmAction>,
    pub third_party_risk_modal: Option<PendingThirdPartyAction>, pub third_party_risk_checked: bool,
    pub instance_covers: HashMap<String, Image>, pub instance_icons: HashMap<String, Image>, pub catalog_icons: HashMap<String, Image>, pub pack_icons: HashMap<String, Image>, pub addon_covers: HashMap<String, Image>, pub addon_icons: HashMap<String, Image>,
    pub shared_images: HashMap<PathBuf, Image>,
    pub rx: Option<Receiver<WorkerMsg>>, pub silent_tx: Sender<silent::SilentMsg>, pub silent_rx: Receiver<silent::SilentMsg>, pub session_rx: Option<Receiver<silent::SessionMsg>>,
    pub session_watch_active: Arc<AtomicBool>, pub session_watch_gen: Arc<AtomicU64>, pub session_watch_instance_id: Option<String>, pub was_focused: bool, pub waker: Option<Waker>,
    pub hub_slide_x: Arc<SlideScrollTrack>,
    pub scroll_tracks: std::sync::Mutex<HashMap<&'static str, Arc<ScrollTrack2D>>>,
    pub drag_scroll: DragScrollGesture,
    pub suppress_hub_tab_hover: bool,
}

impl AppState {
    pub fn active_instance(&self) -> Option<&GameInstance> { self.instances.get(self.active_idx) }
    pub fn refresh_active_packs_cache(&mut self) {
        if let Some(cur) = self.instances.get(self.active_idx) {
            self.cached_active_packs = package_store::packs_for_game(&self.app_root, cur, &self.packages);
            self.cached_selected_pack = package_store::resolve_selected_pack(&self.app_root, cur, &self.packages);
        } else {
            self.cached_active_packs.clear();
            self.cached_selected_pack = None;
        }
    }
    pub fn active_packs(&self) -> &[package_store::GamePackOption] { &self.cached_active_packs }
    pub fn active_selected_pack(&self) -> Option<&package_store::GamePackOption> { self.cached_selected_pack.as_ref() }
    pub fn cover_for(&self, id: &str) -> &Image { self.instance_covers.get(id).unwrap_or(&self.default_cover) }
    pub fn icon_for(&self, id: &str) -> &Image { self.instance_icons.get(id).unwrap_or(&self.brand_icon) }
    pub fn manager_icon_for(&self, id: &str) -> &Image {
        self.instance_icons.get(id)
            .or_else(|| self.catalog_icons.get(id))
            .unwrap_or(&self.brand_icon)
    }
    pub fn pack_icon_for(&self, pack_id: &str) -> Option<&Image> { self.pack_icons.get(pack_id) }
    pub fn addon_cover_for(&self, id: &str) -> &Image { self.addon_covers.get(id).unwrap_or(&self.default_cover) }
    pub fn addon_icon_for(&self, id: &str) -> Option<&Image> { self.addon_icons.get(id) }

    /// Active progress displayed in the Level-1 Top Bar:
    /// - `"global"` (bulk updates, catalog refresh, app update, storage clean) always renders here.
    /// - `"bottom"` / `"tool"` surfaces here ONLY when navigated away to Hub or Settings mid-operation.
    /// - Per-item targets (`cat:*`, `inst:*`, `addon:*`, `pack:*`) stay strictly on their own item row.
    pub fn top_shell_progress(&self) -> Option<&progress::SurfaceProgress> {
        if let Some(sp) = self.progress_for("global") {
            return Some(sp);
        }
        if matches!(self.route, Route::Home | Route::ToolsHub | Route::AppSettings | Route::AddonManager) {
            if let Some(sp) = self.progress_for("bottom").or_else(|| self.progress_for("tool")) {
                if self.busy || sp.is_finishing() {
                    return Some(sp);
                }
            }
        }
        None
    }

    fn load_image_dedup(&mut self, path: &Path) -> Option<Image> {
        if let Some(img) = self.shared_images.get(path) {
            return Some(img.clone());
        }
        let bytes = fs::read(path).ok()?;
        let img = self.img_cache.load(bytes);
        self.shared_images.insert(path.to_path_buf(), img.clone());
        Some(img)
    }

    /// Resolves the active target for Add-on Tools: custom direct Folder / `.exe` if chosen, otherwise the selected Instance.
    pub fn effective_tool_instance(&self) -> Option<GameInstance> {
        if let Some(ref dir) = self.tool_custom_game_dir {
            let mut g = if let Ok(probe) = settings_service::probe_unity_game_folder(dir) {
                let mut t = GameInstance::new_generic_template();
                t.id = probe.id;
                t.game_key = t.id.clone();
                t.display_name = probe.display_name;
                t.executable_name = probe.executable_name;
                t.data_dir_name = probe.data_dir_name;
                t.launcher_exe_name = probe.launcher_exe_name;
                t.package_driver = "file_override".into();
                t.table_driver = "none".into();
                t
            } else {
                let name = dir.file_name().and_then(|n| n.to_str()).filter(|s| !s.trim().is_empty()).unwrap_or("Custom Game").to_string();
                let mut t = GameInstance::new_generic_template();
                t.id = local_repo::slugify_repo(&name);
                t.game_key = t.id.clone();
                t.display_name = name;
                t.package_driver = "file_override".into();
                t.table_driver = "none".into();
                t
            };
            g.game_dir = Some(dir.display().to_string());
            if let Some(ref exe) = self.tool_custom_game_exe {
                g.game_exe = Some(exe.display().to_string());
                if let Some(fname) = exe.file_name().and_then(|n| n.to_str()) {
                    g.executable_name = fname.to_string();
                }
            }
            return Some(g);
        }
        self.instances.get(self.tool_instance_idx).or_else(|| self.instances.first()).cloned()
    }

    pub fn select_tool_instance(&mut self, idx: usize) {
        if idx < self.instances.len() {
            self.tool_instance_idx = idx;
            self.tool_custom_game_dir = None;
            self.tool_custom_game_exe = None;
            self.tool_qa_report = None;
            self.tool_qa_edits.clear();
            self.sync_tool_inputs_for_target();
            self.refresh_tool_workspace_stats_async();
        }
    }

    pub fn sync_tool_inputs_for_target(&mut self) {
        let Some(inst) = self.effective_tool_instance() else { return; };
        let saved = addon_service::load_workspace_inputs(&self.app_root, &inst);
        self.tool_input_values = saved.clone();
        self.tool_input_edits.clear();
        if let Route::ToolWorkspace { addon_idx, .. } = self.route {
            if let Some(addon) = self.installed_addons.get(addon_idx) {
                for inp in &addon.inputs {
                    let v = saved.get(&inp.id).cloned().unwrap_or_else(|| inp.default.clone());
                    self.tool_input_values.insert(inp.id.clone(), v.clone());
                    if inp.kind == "text" {
                        self.tool_input_edits.insert(inp.id.clone(), TextEdit::new(&v));
                    }
                }
            }
        }
    }

    pub fn set_tool_input_value(&mut self, id: &str, val: String) {
        self.tool_input_values.insert(id.to_string(), val);
        self.save_current_tool_inputs();
    }

    pub fn save_current_tool_inputs(&mut self) {
        let Some(inst) = self.effective_tool_instance() else { return; };
        for (k, ed) in &self.tool_input_edits {
            self.tool_input_values.insert(k.clone(), ed.text.trim().to_string());
        }
        if !self.tool_input_values.is_empty() {
            let _ = addon_service::save_workspace_inputs(&self.app_root, &inst, &self.tool_input_values);
        }
    }

    pub fn clear_tool_custom_target(&mut self) {
        self.tool_custom_game_dir = None;
        self.tool_custom_game_exe = None;
        self.tool_qa_report = None;
        self.tool_qa_edits.clear();
        self.sync_tool_inputs_for_target();
        self.refresh_tool_workspace_stats_async();
    }

    /// Scans workspace counts (`origin.json`, `delta_queue.jsonl`, `translation_master.json`, backup) off the UI thread.
    pub fn refresh_tool_workspace_stats_async(&mut self) {
        let Some(inst) = self.effective_tool_instance() else {
            self.tool_ws_stats = WorkspacePipelineStats::default();
            self.tool_ws_stats_rx = None;
            return;
        };
        let app_root = self.app_root.clone();
        let waker = self.waker.clone();
        let (tx, rx) = mpsc::channel();
        self.tool_ws_stats_rx = Some(rx);
        std::thread::spawn(move || {
            let stats = worker::scan_workspace_pipeline_stats(&app_root, &inst);
            let _ = tx.send(stats);
            if let Some(w) = waker {
                w();
            }
        });
    }

    #[cfg(test)]
    pub fn refresh_tool_workspace_stats_sync(&mut self) {
        if let Some(inst) = self.effective_tool_instance() {
            self.tool_ws_stats = worker::scan_workspace_pipeline_stats(&self.app_root, &inst);
        } else {
            self.tool_ws_stats = WorkspacePipelineStats::default();
        }
        self.tool_ws_stats_rx = None;
    }

    pub fn load_qa_audit_report(&mut self, report: QaAuditReport) {
        self.tool_qa_edits.clear();
        for iss in report.issues.iter().take(50) {
            if !iss.key.is_empty() {
                self.tool_qa_edits
                    .entry(iss.key.clone())
                    .or_insert_with(|| TextEdit::new(&iss.current_target));
            }
        }
        self.tool_qa_report = Some(report);
    }

    pub fn copy_qa_issues_to_clipboard(&mut self) {
        let Some(ref qa) = self.tool_qa_report else { return; };
        let mut out = String::new();
        out.push_str(&qa.summary);
        out.push('\n');
        for iss in &qa.issues {
            out.push_str("- ");
            out.push_str(&iss.raw);
            out.push('\n');
        }
        match settings_service::copy_text_to_clipboard(&out) {
            Ok(()) => {
                let msg = self.i18n.t("tool-qa-copied");
                let mut sp = progress::SurfaceProgress::start("tool-act:qa-audit", progress::ProgressTone::Success, msg.clone());
                sp.transition_hold(progress::ProgressTone::Success, msg.clone(), 2000);
                self.set_surface_progress(sp);
                self.push_log("OK", msg);
            }
            Err(e) => self.push_log("ERR", format!("Copy QA issues failed: {e}")),
        }
    }

    pub fn collect_pending_qa_edits(&self) -> Vec<(String, String)> {
        let Some(ref qa) = self.tool_qa_report else { return Vec::new(); };
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for iss in qa.issues.iter().take(50) {
            if iss.key.is_empty() || !seen.insert(iss.key.as_str()) {
                continue;
            }
            if let Some(ed) = self.tool_qa_edits.get(&iss.key) {
                if ed.text != iss.current_target {
                    out.push((iss.key.clone(), ed.text.clone()));
                }
            }
        }
        out
    }

    pub fn mark_qa_edits_saved(&mut self, edits: &[(String, String)]) {
        if edits.is_empty() { return; }
        let Some(ref mut qa) = self.tool_qa_report else { return; };
        for (k, new_t) in edits {
            for iss in &mut qa.issues {
                if iss.key == *k {
                    iss.current_target = new_t.clone();
                }
            }
        }
    }

    pub fn submit_inline_qa_fixes(&mut self, addon_id: String, reaudit: bool) {
        if self.busy { return; }
        let edits = self.collect_pending_qa_edits();
        if edits.is_empty() {
            if reaudit {
                self.trigger_for_tool(WorkerAction::RunQaAudit { addon_id });
            }
            return;
        }
        self.trigger_for_tool(WorkerAction::SaveQaFixesAndReaudit { addon_id, edits, reaudit });
    }

    pub fn reload_images(&mut self, waker: Option<Waker>) {
        if let Some(w) = waker {
            if let Ok(mut guard) = self.img_waker.write() {
                *guard = Some(w.clone());
            }
            // Wake once in case bundled icon/cover decodes started in load_fast() already completed.
            w();
            self.app_bg_image = None;
            // Priority #1: start decoding the app wallpaper immediately on the worker pool before other assets.
            self.reload_app_bg();
            self.instance_covers.clear();
            self.instance_icons.clear();
            self.catalog_icons.clear();
            self.pack_icons.clear();
            self.addon_covers.clear();
            self.addon_icons.clear();
            self.shared_images.clear();
        } else {
            self.reload_app_bg();
        }
        // Prune covers for deleted instances and share decoded textures across multi-server instances.
        let live_ids: std::collections::HashSet<String> = self.instances.iter().map(|i| i.id.clone()).collect();
        self.instance_covers.retain(|id, _| live_ids.contains(id));
        let insts = self.instances.clone();
        for inst in &insts {
            if !self.instance_covers.contains_key(&inst.id) {
                if let Some(p) = instance::resolve_cover_path_for(&self.app_root, inst) {
                    if let Some(img) = self.load_image_dedup(&p) {
                        self.instance_covers.insert(inst.id.clone(), img);
                    }
                }
            }
        }
        let live_addons: std::collections::HashSet<String> = self.installed_addons.iter().map(|a| a.id.clone()).collect();
        self.addon_covers.retain(|id, _| live_addons.contains(id));
        self.addon_icons.retain(|id, _| live_addons.contains(id));
        let addons = self.installed_addons.clone();
        for addon in &addons {
            let dir = addon_service::addon_dir(&self.app_root, &addon.id);
            if !self.addon_covers.contains_key(&addon.id) {
                if let Some(p) = addon_service::resolve_addon_cover_path(&dir, addon.cover_file.as_deref()) {
                    if let Some(img) = self.load_image_dedup(&p) {
                        self.addon_covers.insert(addon.id.clone(), img);
                    }
                }
            }
            if !self.addon_icons.contains_key(&addon.id) {
                if let Some(p) = addon_service::resolve_addon_icon_path(&dir, addon.icon_file.as_deref()) {
                    if let Some(img) = self.load_image_dedup(&p) {
                        self.addon_icons.insert(addon.id.clone(), img);
                    }
                }
            }
        }
        // Instance, catalog & pack icons are loaded strictly on-demand for the active surface!
        self.ensure_active_instance_icon();
        self.ensure_manager_icons(false);
        self.ensure_active_pack_icons();
    }

    pub fn ensure_active_pack_icons(&mut self) {
        if !matches!(self.route, Route::Instance { .. }) {
            self.pack_icons.clear();
            return;
        }
        let Some(inst) = self.instances.get(self.active_idx).cloned() else { return; };
        let opts = package_store::packs_for_game(&self.app_root, &inst, &self.packages);
        let live_pids: std::collections::HashSet<&str> = opts.iter().map(|o| o.pack_id.as_str()).collect();
        self.pack_icons.retain(|k, _| live_pids.contains(k.as_str()));
        for opt in &opts {
            if !self.pack_icons.contains_key(&opt.pack_id) {
                if let Some(ref p) = opt.icon_abs {
                    if let Ok(b) = fs::read(p) { self.pack_icons.insert(opt.pack_id.clone(), self.img_cache.load(b)); }
                }
            }
        }
    }

    pub fn ensure_active_instance_icon(&mut self) {
        if matches!(self.route, Route::NewInstance) {
            return;
        }
        if matches!(self.route, Route::Home | Route::ToolWorkspace { .. }) {
            if self.route == Route::Home && !views_hub::is_icon_card_mode(&self.settings.appearance) {
                return;
            }
            let live_ids: std::collections::HashSet<String> = self.instances.iter().map(|i| i.id.clone()).collect();
            self.instance_icons.retain(|id, _| live_ids.contains(id));
            let insts = self.instances.clone();
            for inst in &insts {
                if !self.instance_icons.contains_key(&inst.id) {
                    if let Some(p) = instance::resolve_icon_path_for(&self.app_root, inst) {
                        if let Some(img) = self.load_image_dedup(&p) {
                            self.instance_icons.insert(inst.id.clone(), img);
                        }
                    }
                }
            }
            return;
        }
        if !matches!(self.route, Route::Instance { .. }) {
            self.instance_icons.clear();
            return;
        }
        if let Some(inst) = self.instances.get(self.active_idx).cloned() {
            self.instance_icons.retain(|id, _| id == &inst.id);
            if !self.instance_icons.contains_key(&inst.id) {
                if let Some(p) = instance::resolve_icon_path_for(&self.app_root, &inst) {
                    if let Some(img) = self.load_image_dedup(&p) {
                        self.instance_icons.insert(inst.id.clone(), img);
                    }
                }
            }
        }
    }

    /// Loads ONLY lightweight square icons for Instance Manager (both installed & uninstalled catalog recipes),
    /// deduplicating shared assets across servers and silently prefetching missing catalog icons without installing.
    pub fn ensure_manager_icons(&mut self, allow_remote_prefetch: bool) {
        if self.route != Route::NewInstance {
            self.catalog_icons.clear();
            return;
        }
        let insts = self.instances.clone();
        for inst in &insts {
            if !self.instance_icons.contains_key(&inst.id) {
                if let Some(p) = instance::resolve_icon_path_for(&self.app_root, inst) {
                    if let Some(img) = self.load_image_dedup(&p) {
                        self.instance_icons.insert(inst.id.clone(), img);
                    }
                }
            }
        }
        let recipes = self.catalog_recipes.clone();
        let mut missing_remote = Vec::new();
        for rec in &recipes {
            if self.catalog_icons.contains_key(&rec.id) { continue; }
            if let Some(p) = instance::resolve_shared_asset_path(&self.app_root, &rec.game_key, &rec.id, "icon", rec.icon_file.as_deref(), rec.icon_version.as_deref()) {
                if let Some(img) = self.load_image_dedup(&p) {
                    self.catalog_icons.insert(rec.id.clone(), img);
                }
            } else if rec.icon_file.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                missing_remote.push(rec.clone());
            }
        }
        if allow_remote_prefetch && !missing_remote.is_empty() && !self.busy {
            silent::spawn_silent_catalog_icon_sync(self.app_root.clone(), missing_remote, self.waker.clone(), self.silent_tx.clone());
        }
    }

    pub fn force_reload_active_art(&mut self) {
        self.instance_covers.clear();
        self.instance_icons.clear();
        self.catalog_icons.clear();
        self.addon_covers.clear();
        self.addon_icons.clear();
        self.shared_images.clear();
        self.reload_images(None);
    }

    fn reload_app_bg(&mut self) {
        // On-demand wallpaper: release GPU/RAM image immediately when in Solid Color mode!
        if !self.settings.appearance.bg_mode.eq_ignore_ascii_case("image") {
            self.app_bg_image = None;
            return;
        }
        let custom = self.settings.appearance.app_bg_path.as_deref()
            .map(|r| instance::resolve_app_path(&self.app_root, r))
            .filter(|p| p.is_file())
            .and_then(|p| fs::read(p).ok())
            .map(|b| self.img_cache.load(b));
        self.app_bg_image = custom.or_else(|| Some(self.img_cache.load(DEFAULT_APP_BG_JPG.to_vec())));
    }

    pub fn current_log_scope(&self) -> String {
        match self.route {
            Route::Instance { idx, .. } => self.instances.get(idx).or_else(|| self.active_instance())
                .map(|i| i.id.clone()).unwrap_or_else(|| "__global__".into()),
            Route::ToolWorkspace { addon_idx, .. } => self.installed_addons.get(addon_idx)
                .map(|a| format!("tool:{}", a.id)).unwrap_or_else(|| "__global__".into()),
            _ => "__global__".into(),
        }
    }

    pub fn push_log_for(&mut self, scope: &str, level: &str, msg: impl AsRef<str>) {
        let key = if scope.trim().is_empty() { "__global__" } else { scope.trim() };
        let buf = self.scoped_logs.entry(key.to_string()).or_default();
        buf.push(format!("[{}] [{}] {}", worker::timestamp_hms(), level, msg.as_ref()));
        if buf.len() > 400 { let n = buf.len() - 400; buf.drain(0..n); }
    }

    pub fn push_log(&mut self, level: &str, msg: impl AsRef<str>) {
        let scope = self.current_log_scope();
        self.push_log_for(&scope, level, msg);
    }

    pub fn logs_for_scope(&self, scope: &str) -> &[String] {
        self.scoped_logs.get(scope).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn active_logs(&self) -> &[String] {
        let scope = self.current_log_scope();
        self.scoped_logs.get(&scope).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn clear_active_logs(&mut self) {
        let scope = self.current_log_scope();
        if let Some(buf) = self.scoped_logs.get_mut(&scope) { buf.clear(); }
    }

    /// Builds a sanitized diagnostic report (app version, active instance, driver/build, add-ons, recent warn/error logs).
    pub fn build_sanitized_debug_report(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Imugi Hub v{} (channel: {})\n", settings_service::APP_VERSION, self.settings.update_channel));
        out.push_str(&format!("App Root: {}\n", self.app_root.display()));
        if let Some(inst) = self.active_instance() {
            out.push_str(&format!(
                "Instance: {} ({}) | server={} | driver={} | engine={} | patched={} | build={}\n",
                inst.display_name, inst.id, inst.effective_server(), inst.package_driver, inst.engine,
                self.report.is_patched, self.report.live_base_version
            ));
            if let Some(ref gd) = self.report.game_dir {
                out.push_str(&format!("Game Dir: {}\n", gd.display()));
            }
            if let Some(ref mf) = self.backup_manifest {
                out.push_str(&format!(
                    "Backup: build={} | files={} | commit_started={} | interrupted={}\n",
                    mf.raw_base_version, mf.files.len(), mf.commit_started, backup_service::is_interrupted_commit(mf)
                ));
            }
        }
        let addon_list: Vec<String> = self.installed_addons.iter()
            .map(|a| format!("{}@v{}", a.id, a.version))
            .collect();
        out.push_str(&format!("Add-ons: {}\n", if addon_list.is_empty() { "none".into() } else { addon_list.join(", ") }));
        let recent_issues: Vec<&String> = self.active_logs().iter()
            .filter(|ln| ln.contains("[ERR]") || ln.contains("[WARN]"))
            .rev()
            .take(30)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if !recent_issues.is_empty() {
            out.push_str("Recent Warnings/Errors:\n");
            for ln in recent_issues {
                out.push_str(ln);
                out.push('\n');
            }
        }
        backup_service::sanitize_debug_report(&out)
    }

    pub fn copy_debug_report_to_clipboard(&mut self) {
        let report = self.build_sanitized_debug_report();
        match settings_service::copy_text_to_clipboard(&report) {
            Ok(()) => {
                let msg = self.i18n.t("diag-report-copied");
                let mut sp = progress::SurfaceProgress::start("bottom", progress::ProgressTone::Success, msg.clone());
                sp.transition_hold(progress::ProgressTone::Success, msg.clone(), 2000);
                self.set_surface_progress(sp);
                self.push_log("OK", msg);
            }
            Err(e) => {
                self.push_log("ERR", format!("Copy debug report failed: {e}"));
            }
        }
    }

    pub fn scoped_log_filename(&self, scope: &str) -> String {
        if scope == "__global__" || scope.trim().is_empty() {
            "imugi-hub.log".into()
        } else {
            let safe: String = scope.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' }).collect();
            format!("imugi-{safe}.log")
        }
    }

    pub fn refresh_backup_history_count(&mut self) {
        self.backup_history_count = self.active_instance().map(|inst| {
            let inst_root = instance::resolve_instance_root(&self.app_root, inst);
            fs::read_dir(inst_root.join("backup_history"))
                .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).count())
                .unwrap_or(0)
        }).unwrap_or(0);
    }

    pub fn load_fast() -> Self {
        let app_root = instance::resolve_app_root();
        let settings = settings_service::load_settings(&app_root);
        let i18n = crate::i18n::I18n::load(&app_root, settings.ui_locale.as_deref());
        let instances = instance::load_all_instances(&app_root).unwrap_or_default();
        let packages = package_store::load_all_packages(&app_root);
        let hub_summaries = worker::build_hub_summaries(&app_root, &instances);
        let report = instances.first().map(|g| silent::fast_local_report(&app_root, g))
            .unwrap_or_else(|| worker::placeholder_report(&GameInstance::new_generic_template()));
        let img_waker: Arc<std::sync::RwLock<Option<Waker>>> = Arc::new(std::sync::RwLock::new(None));
        let waker_slot = img_waker.clone();
        let img_cache = ImageCache::new(Arc::new(move || {
            if let Ok(guard) = waker_slot.read() {
                if let Some(ref w) = *guard { w(); }
            }
        }));
        let brand_icon = img_cache.load(APP_ICON_PNG.to_vec());
        let default_cover = img_cache.load(DEFAULT_COVER_PNG.to_vec());
        let icons = icons::IconSet::load(&img_cache);
        // Load ONLY local catalog sources on UI thread (<2ms; zero offline hang). HTTPS sources load via spawn_silent_startup!
        let (catalog_recipes, _) = catalog_service::load_local_catalog_from_sources(&app_root, &settings.effective_catalog_sources());
        let installed_addons = addon_service::load_installed_addons(&app_root);
        let local_repos = local_repo::list_local_repos(&app_root);
        let active_local_repo_slug = local_repos.first().map(|r| r.slug.clone()).unwrap_or_else(|| local_repo::DEFAULT_LOCAL_REPO_SLUG.into());
        let repo_name_init = local_repos.first().map(|r| r.name.clone()).unwrap_or_else(|| local_repo::DEFAULT_LOCAL_REPO_NAME.into());
        let garbage_report = GarbageReport::default();
        let srv_init = instances.first().map(|g| g.effective_server()).unwrap_or_default();
        let (silent_tx, silent_rx) = mpsc::channel();
        let mut st = Self {
            app_root: app_root.clone(), settings, instances, packages, catalog_recipes, hub_summaries,
            installed_addons, available_addons: Vec::new(),
            route: Route::Home, settings_tab: SettingsTab::General, appearance_subtab: AppearanceSubTab::Theme, sources_subtab: SourcesSubTab::Instances, catalog_tab: CatalogTab::Instances, catalog_updates_view: false, pool_filter: PoolFilter::All,
            cached_active_packs: Vec::new(),
            cached_selected_pack: None,
            addon_mgr_tab: AddonManagerTab::Addons, addon_updates_view: false, addon_search: TextEdit::new(""),
            local_repos, active_local_repo_slug, local_repo_name_input: TextEdit::new(&repo_name_init),
            pending_name_input: TextEdit::new(""), pending_server_input: TextEdit::new(""), pending_exe_input: TextEdit::new(""),
            pending_data_dir_input: TextEdit::new(""), pending_scan_paths_input: TextEdit::new(""), pending_sources_input: TextEdit::new(""),
            pending_patcher_addon_input: TextEdit::new(""),
            pending_source_lang_input: TextEdit::new("jp"), pending_target_lang_input: TextEdit::new("th"),
            pending_engine_input: TextEdit::new("generic"), pending_driver_config_input: TextEdit::new(""),
            pending_author_input: TextEdit::new(""), pending_desc_input: TextEdit::new(""), pending_game_key_input: TextEdit::new(""),
            pending_local_probe_kind: "auto".into(), pending_local_probe_path: TextEdit::new(""), pending_local_probe_selector: TextEdit::new(""),
            pending_remote_probe_kind: "offline".into(), pending_remote_probe_url: TextEdit::new(""), pending_remote_probe_selector: TextEdit::new(""),
            pending_remote_probe_http: views_target::RemoteProbeHttpOpts::new(),
            pending_probe_status: None,
            pending_advanced_open: false,
            pending_driver: "file_override".into(), pending_launch_mode: "game".into(),
            pending_game_dir: None, pending_game_exe: None, pending_launcher_exe: None,
            pending_cover_src: None, pending_icon_src: None,
            pending_cover_preview: None, pending_icon_preview: None,
            pending_editor_mode: ToolTargetEditorMode::Form,
            pending_raw_json: TextEdit::new("{}"),
            pending_json_error: None,
            pending_custom_addon_mode: false,
            pending_form_error: None,
            pending_import: None,
            pack_config_tab: PackConfigTab::Languages, diag_subtab: DiagSubTab::Overview, active_idx: 0,
            wiz_pack_dropdown_open: false, lang_dropdown_open: false, wiz_focus_step: None,
            tool_instance_idx: 0, tool_custom_game_dir: None, tool_custom_game_exe: None,
            tool_target_subtab: ToolTargetSubTab::SelectInstance, tool_target_search: TextEdit::new(""),
            tool_target_filter: ToolTargetFilter::All, tool_target_editor_mode: ToolTargetEditorMode::Split,
            tool_target_draft: ToolTargetDraft::new(),
            tool_workspace_menu_open: false, tool_selected_action_id: String::new(),
            tool_input_edits: std::collections::BTreeMap::new(),
            tool_input_values: std::collections::BTreeMap::new(),
            tool_ws_stats: WorkspacePipelineStats::default(),
            tool_ws_stats_rx: None,
            tool_qa_report: None,
            tool_qa_edits: std::collections::BTreeMap::new(),
            catalog_search: TextEdit::new(""), catalog_input: TextEdit::new(""), addon_source_input: TextEdit::new(""),
            dev_server_input: TextEdit::new(&srv_init), registry_input: TextEdit::new(""),
            inst_ver_editor_open: false,
            inst_lprobe_kind: "auto".into(), inst_lprobe_path: TextEdit::new(""), inst_lprobe_selector: TextEdit::new(""),
            inst_rprobe_kind: "offline".into(), inst_rprobe_url: TextEdit::new(""), inst_rprobe_selector: TextEdit::new(""),
            inst_rprobe_http: views_target::RemoteProbeHttpOpts::new(),
            inst_probe_test_status: None,
            inst_probe_last_test_at: 0,
            app_update_info: None, app_update_err: None, staged_app_update: None, install_cancel: Arc::new(AtomicBool::new(false)),
            discover_entries: Vec::new(), silent_pack_updates: 0, startup_checked: false,
            catalog_refresh_gen: 0, app_update_check_gen: 0,
            report, backup_manifest: None, backup_show_files: false, backup_history_count: 0, garbage_report,
            master_stats: None, font_sizes: Vec::new(), pack_sha_status: None,
            busy: false, busy_label: "Ready".into(), progress: 0.0,
            surface_progress: Vec::new(), active_progress_target: None,
            console_errors_only: false, scoped_logs: HashMap::new(), active_worker_log_scope: "__global__".into(),
            img_cache, img_waker, brand_icon, default_cover, app_bg_image: None, icons, i18n, update_modal_open: false, welcome_modal_open: false, confirm_modal: None,
            third_party_risk_modal: None, third_party_risk_checked: false,
            instance_covers: HashMap::new(), instance_icons: HashMap::new(), catalog_icons: HashMap::new(), pack_icons: HashMap::new(), addon_covers: HashMap::new(), addon_icons: HashMap::new(),
            shared_images: HashMap::new(),
            rx: None, silent_tx, silent_rx, session_rx: None,
            session_watch_active: Arc::new(AtomicBool::new(false)), session_watch_gen: Arc::new(AtomicU64::new(0)), session_watch_instance_id: None, was_focused: true, waker: None,
            hub_slide_x: Arc::new(SlideScrollTrack::new()),
            scroll_tracks: std::sync::Mutex::new(HashMap::new()),
            drag_scroll: DragScrollGesture::default(),
            suppress_hub_tab_hover: false,
        };
        st.refresh_active_packs_cache();
        if let Some(first) = st.instances.first().cloned() {
            st.sync_inst_version_probe_inputs(&first);
        }
        st.sync_pending_form_to_json();
        st.push_log("INFO", format!("App root: {} ({} instance(s), {} package(s))", app_root.display(), st.instances.len(), st.packages.len()));
        st
    }

    pub fn open_instance(&mut self, idx: usize, tab: InstanceTab) {
        if self.busy || idx >= self.instances.len() { return; }
        let target_id = self.instances[idx].id.clone();
        if self.session_watch_instance_id.as_deref().is_some_and(|w| !w.eq_ignore_ascii_case(&target_id)) {
            self.stop_session_watcher();
        }
        self.active_idx = idx; self.pack_config_tab = PackConfigTab::Languages; self.backup_show_files = false; self.wiz_pack_dropdown_open = false; self.wiz_focus_step = None; self.confirm_modal = None;
        self.discover_entries.clear(); self.silent_pack_updates = 0;
        self.catalog_icons.clear();
        self.route = Route::Instance { idx, tab };
        self.ensure_active_instance_icon();
        self.ensure_active_pack_icons();
        let inst = self.instances[idx].clone();
        let inst_root = instance::resolve_instance_root(&self.app_root, &inst);
        let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
        self.dev_server_input = TextEdit::new(inst.effective_server());
        self.sync_inst_version_probe_inputs(&inst);
        self.inst_ver_editor_open = false;
        self.report = silent::fast_local_report(&self.app_root, &inst);
        if self.report.game_running || self.report.launcher_running {
            self.ensure_session_watcher(false);
        } else if inst.saved_game_dir().is_some() {
            silent::spawn_silent_local_probe(self.app_root.clone(), vec![inst.id.clone()], self.waker.clone(), self.silent_tx.clone());
        }
        self.backup_manifest = backup_service::load_manifest(&bdir).ok();
        self.font_sizes = worker::collect_font_sizes(&inst_root, &inst);
        self.packages = package_store::load_all_packages(&self.app_root);
        self.refresh_active_packs_cache();
        let mpath = self.active_selected_pack().and_then(|p| p.master_abs.clone())
            .unwrap_or_else(|| instance::resolve_app_path(&inst_root, &inst.effective_language_spec(None).1));
        self.master_stats = game_assets::read_master_stats_for_lang(&mpath, Some(&inst.source_lang)).ok();
        self.pack_sha_status = instance_service::verify_pack_manifest(&inst_root).ok();
        if self.settings.check_pack_update_on_start && !inst.package_sources.is_empty() {
            silent::spawn_silent_pack_check(self.app_root.clone(), inst.id.clone(), inst.package_sources.clone(), self.waker.clone(), self.silent_tx.clone());
        }
        self.refresh_backup_history_count();
        if self.settings.auto_update_instance_on_open {
            let newer = self.catalog_recipes.iter()
                .find(|r| r.matches_instance(&inst) && catalog_service::instance_needs_recipe_update(&inst, r))
                .cloned();
            if let Some(rec) = newer {
                self.push_log("INFO", format!("Auto-updating instance '{}' -> v{}", inst.display_name, rec.recipe_version));
                self.trigger(WorkerAction::UpdateCatalogInstance(inst.id.clone(), rec));
            }
        }
    }

    pub fn open_instance_tab(&mut self, idx: usize, tab: InstanceTab) {
        let is_packs = tab == InstanceTab::Packages;
        let is_backup = tab == InstanceTab::Backup;
        self.route = Route::Instance { idx, tab };
        self.wiz_pack_dropdown_open = false;
        if !is_packs { self.pack_config_tab = PackConfigTab::Languages; }
        if is_packs && !self.busy { self.packages = package_store::load_all_packages(&self.app_root); self.refresh_active_packs_cache(); self.ensure_active_pack_icons(); }
        if is_backup { self.refresh_garbage_report(); self.refresh_backup_history_count(); }
    }

    fn save_active_inst(&mut self, inst: GameInstance) -> bool {
        match instance::save_instance(&self.app_root, &inst) {
            Ok(_) => { self.instances[self.active_idx] = inst; self.refresh_active_packs_cache(); true }
            Err(e) => { self.push_log("ERR", &e); false }
        }
    }
    pub fn back_to_hub(&mut self) {
        // Keep active session watcher alive while game/launcher is running so Hub cards update live.
        if !self.session_watch_active.load(Ordering::SeqCst) {
            self.stop_session_watcher();
        }
        self.wiz_pack_dropdown_open = false;
        self.lang_dropdown_open = false;
        self.confirm_modal = None;
        self.discover_entries.clear();
        self.master_stats = None;
        self.backup_manifest = None;
        self.catalog_icons.clear();
        self.pack_icons.clear();
        self.hub_slide_x.reset();
        self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
        settings_service::trim_working_set_memory();
        self.suppress_hub_tab_hover = !matches!(self.route, Route::Home | Route::ToolsHub);
        self.route = Route::Home;
        self.ensure_active_instance_icon();
    }
    pub fn dismiss_welcome(&mut self) {
        self.welcome_modal_open = false;
        if !self.settings.welcome_dismissed {
            self.settings.welcome_dismissed = true;
            self.save_settings_now();
        }
    }
    pub fn open_welcome_modal(&mut self) {
        self.welcome_modal_open = true;
    }
    pub fn open_new_instance_page(&mut self) {
        self.welcome_modal_open = false;
        if !self.settings.welcome_dismissed {
            self.settings.welcome_dismissed = true;
            self.save_settings_now();
        }
        self.wiz_pack_dropdown_open = false;
        self.catalog_updates_view = false;
        self.route = Route::NewInstance;
        self.ensure_manager_icons(true);
    }
    fn sync_addon_sources_on_open(&mut self) {
        if self.busy { return; }
        let was_empty = self.available_addons.is_empty();
        let srcs = self.settings.effective_addon_sources(&self.app_root);
        let (local_found, _) = addon_service::fetch_local_addon_sources(&self.app_root, &srcs);
        for item in local_found {
            if let Some(existing) = self.available_addons.iter_mut().find(|a| a.id.eq_ignore_ascii_case(&item.id)) {
                *existing = item;
            } else {
                self.available_addons.push(item);
            }
        }
        if was_empty && srcs.iter().any(|u| u.trim().starts_with("https://")) {
            silent::spawn_silent_addon_check(self.app_root.clone(), srcs, self.waker.clone(), self.silent_tx.clone());
        }
    }
    pub fn open_addon_manager(&mut self) {
        self.wiz_pack_dropdown_open = false;
        self.addon_updates_view = false;
        self.installed_addons = addon_service::load_installed_addons(&self.app_root);
        self.route = Route::AddonManager;
        self.sync_addon_sources_on_open();
    }
    pub fn focus_patch_setup_or_apply(&mut self, idx: usize) {
        if self.busy || self.report.game_running || self.report.launcher_running { return; }
        let has_game = self.report.game_dir.is_some();
        let has_pack = self.instances.get(idx)
            .and_then(|g| package_store::resolve_selected_pack(&self.app_root, g, &self.packages))
            .is_some_and(|p| p.ready_to_patch);
        if !has_game || !has_pack {
            self.route = Route::Instance { idx, tab: InstanceTab::Overview };
            if !self.settings.show_overview_wizard {
                self.settings.show_overview_wizard = true;
                self.save_settings_now();
            }
            self.wiz_focus_step = Some(if !has_game { 1 } else { 2 });
        } else if self.report.can_apply_patch {
            self.request_apply_patch();
        }
    }
    pub fn open_app_settings(&mut self) {
        self.wiz_pack_dropdown_open = false;
        self.refresh_garbage_report();
        if self.route == Route::AppSettings {
            self.suppress_hub_tab_hover = true;
            self.route = Route::Home;
        } else {
            self.route = Route::AppSettings;
        }
    }
    pub fn restart_staged_app_update(&mut self) {
        if let Err(e) = updater_service::ensure_safe_to_apply_app_update() {
            self.push_log("WARN", &e);
            return;
        }
        let Some(staged) = self.staged_app_update.clone() else { return; };
        match updater_service::launch_staged_update(&staged) {
            Ok(()) => std::process::exit(0),
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn open_tools_hub(&mut self) {
        self.welcome_modal_open = false;
        self.wiz_pack_dropdown_open = false;
        self.hub_slide_x.reset();
        self.installed_addons = addon_service::load_installed_addons(&self.app_root);
        self.reload_images(None);
        self.suppress_hub_tab_hover = !matches!(self.route, Route::Home | Route::ToolsHub);
        self.route = Route::ToolsHub;
    }
    pub fn open_tool_workspace(&mut self, addon_idx: usize, tab: ToolTab) {
        if addon_idx >= self.installed_addons.len() { return; }
        self.wiz_pack_dropdown_open = false;
        self.hub_slide_x.reset();
        if self.tool_instance_idx >= self.instances.len() { self.tool_instance_idx = 0; }
        self.tool_workspace_menu_open = false;
        self.route = Route::ToolWorkspace { addon_idx, tab };
        self.ensure_active_instance_icon();
        self.sync_tool_inputs_for_target();
        self.refresh_tool_workspace_stats_async();
        self.sync_addon_sources_on_open();
    }
    pub fn open_tool_by_id(&mut self, addon_id: &str) {
        self.installed_addons = addon_service::load_installed_addons(&self.app_root);
        self.reload_images(None);
        if let Some(idx) = self.installed_addons.iter().position(|a| a.id.eq_ignore_ascii_case(addon_id)) {
            self.open_tool_workspace(idx, ToolTab::Workbench);
        } else {
            self.open_tools_hub();
        }
    }
    pub fn open_sources_subtab(&mut self, sub: SourcesSubTab) {
        self.wiz_pack_dropdown_open = false;
        self.sources_subtab = sub;
        self.settings_tab = SettingsTab::Sources;
        self.route = Route::AppSettings;
    }
    pub fn open_addons_settings(&mut self) {
        self.open_addon_manager();
    }
    pub fn has_accepted_third_party_risk(&self) -> bool {
        self.settings.third_party_risk_accepted
            && self.settings.third_party_risk_version >= settings_service::THIRD_PARTY_RISK_POLICY_VERSION
    }
    pub fn gate_third_party_action(&mut self, action: PendingThirdPartyAction) {
        if self.busy { return; }
        if self.has_accepted_third_party_risk() {
            self.execute_third_party_action(action);
        } else {
            self.third_party_risk_checked = false;
            self.third_party_risk_modal = Some(action);
        }
    }
    pub fn toggle_third_party_risk_checked(&mut self) {
        self.third_party_risk_checked = !self.third_party_risk_checked;
    }
    pub fn cancel_third_party_risk_modal(&mut self) {
        self.third_party_risk_modal = None;
        self.third_party_risk_checked = false;
    }
    pub fn accept_third_party_risk_modal(&mut self) {
        if !self.third_party_risk_checked { return; }
        let Some(action) = self.third_party_risk_modal.take() else { return; };
        self.third_party_risk_checked = false;
        self.settings.third_party_risk_accepted = true;
        self.settings.third_party_risk_version = settings_service::THIRD_PARTY_RISK_POLICY_VERSION;
        self.save_settings_now();
        self.execute_third_party_action(action);
    }
    fn execute_third_party_action(&mut self, action: PendingThirdPartyAction) {
        match action {
            PendingThirdPartyAction::AddAddonSourceUrl(u) => self.commit_addon_source_url(u),
            PendingThirdPartyAction::Worker(w) => self.trigger(w),
            PendingThirdPartyAction::ToolWorker(w) => self.trigger_for_tool(w),
        }
    }
    fn commit_addon_source_url(&mut self, u: String) {
        let mut srcs = self.settings.effective_addon_sources(&self.app_root);
        if !srcs.iter().any(|x| x.eq_ignore_ascii_case(&u)) { srcs.push(u); }
        self.settings.addon_sources = srcs;
        self.addon_source_input = TextEdit::new("");
        self.save_settings_now();
        self.trigger(WorkerAction::RefreshAddonSources);
    }
    pub fn add_addon_source_url(&mut self) {
        let u = self.addon_source_input.text.trim().to_string();
        if let Err(e) = security::validate_catalog_source_url(&u) { self.push_log("ERR", e); return; }
        if settings_service::is_official_addon_source_url(&u) {
            self.commit_addon_source_url(u);
        } else {
            self.gate_third_party_action(PendingThirdPartyAction::AddAddonSourceUrl(u));
        }
    }
    pub fn remove_addon_source(&mut self, idx: usize) {
        let mut srcs = self.settings.effective_addon_sources(&self.app_root);
        if idx < srcs.len() { srcs.remove(idx); }
        self.settings.addon_sources = srcs;
        self.save_settings_now();
        self.trigger(WorkerAction::RefreshAddonSources);
    }
    pub fn uninstall_addon_by_id(&mut self, id: &str) {
        if self.busy || addon_service::any_addon_or_io_busy() || addon_service::is_addon_busy(id) { return; }
        match addon_service::uninstall_addon(&self.app_root, id) {
            Ok(()) => {
                self.installed_addons = addon_service::load_installed_addons(&self.app_root);
                if matches!(self.route, Route::ToolWorkspace { .. }) {
                    self.route = Route::ToolsHub;
                }
                self.push_log("OK", format!("Uninstalled add-on '{id}'"));
            }
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn github_repo_url(&self) -> String {
        settings_service::official_hub_repo_url()
    }
    pub fn open_github_repo(&mut self) {
        let u = self.github_repo_url();
        if let Err(e) = settings_service::open_https_url(&u) { self.push_log("ERR", &e); }
    }
    pub fn switch_ui_locale(&mut self, code: &str) { self.lang_dropdown_open = false; if self.i18n.set_locale(code) { self.settings.ui_locale = Some(self.i18n.active.clone()); self.save_settings_now(); } }
    #[allow(dead_code)]
    pub fn set_ui_locale_auto(&mut self) { self.lang_dropdown_open = false; self.settings.ui_locale = None; self.i18n.set_locale(crate::i18n::detect_os_locale()); self.save_settings_now(); }
    pub fn refresh_garbage_report(&mut self) { self.garbage_report = updater_service::scan_garbage(&self.app_root, self.settings.max_backup_versions); }

    pub fn set_card_height(&mut self, h: u16) {
        let clamped = h.clamp(190, 290);
        self.settings.appearance.card_height = clamped;
        self.settings.appearance.grid_columns = if clamped <= 210 { 4 } else if clamped <= 255 { 3 } else { 2 };
        self.save_settings_now();
    }
    pub fn set_hub_card_style(&mut self, style: &str) {
        self.settings.appearance.hub_card_style = if style.eq_ignore_ascii_case("icon") { "icon".into() } else { "card".into() };
        self.save_settings_now();
        self.ensure_active_instance_icon();
    }
    pub fn set_hub_scroll_mode(&mut self, mode: &str) {
        self.settings.appearance.hub_scroll_mode = if mode.eq_ignore_ascii_case("horizontal") { "horizontal".into() } else { "vertical".into() };
        self.hub_slide_x.reset();
        self.save_settings_now();
    }
    /// Translates vertical mouse wheel ticks (`ev.dy`) into smooth horizontal glide on `key`
    /// with zero view rebuilds (`tx.live_only()`), while leaving native horizontal trackpad swipes untouched.
    pub fn wheel_slide_x(&self, key: &'static str, ev: rune::WheelEvent, tx: &mut Tx) -> bool {
        if ev.dy == 0.0 || ev.dx.abs() >= ev.dy.abs() {
            return false;
        }
        let now = tx.clock();
        let prev_clock = f64::from_bits(self.hub_slide_x.last_clock.load(Ordering::Relaxed));
        let actual = f32::from_bits(self.hub_slide_x.actual.load(Ordering::Relaxed));
        let target = f32::from_bits(self.hub_slide_x.target.load(Ordering::Relaxed));
        let base = if now > 0.0 && (now - prev_clock).abs() < 0.35 { target } else { actual };
        let max_x = f32::from_bits(self.hub_slide_x.max.load(Ordering::Relaxed));
        let raw = base - ev.dy;
        let next = if max_x.is_finite() { raw.clamp(0.0, max_x.max(0.0)) } else { raw.max(0.0) };
        self.hub_slide_x.target.store(next.to_bits(), Ordering::Relaxed);
        self.hub_slide_x.last_clock.store(now.to_bits(), Ordering::Relaxed);
        tx.live_only();
        if ev.precise {
            tx.scroll_to_x(key, next);
        } else {
            tx.scroll_to(key, next, 0.0);
        }
        true
    }
    pub fn scroll_track(&self, key: &'static str) -> Arc<ScrollTrack2D> {
        let mut map = self.scroll_tracks.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(key).or_insert_with(|| Arc::new(ScrollTrack2D::new())).clone()
    }
    /// Touch-like click-and-drag scrolling with critically-damped Spring inertia and zero view rebuilds.
    pub fn drag_scroll(&mut self, key: &'static str, axis: DragAxis, d: &mut rune::Drag, tx: &mut Tx) {
        tx.live_only();
        let is_hub_x = axis == DragAxis::X && matches!(key, "hub-slide-strip" | "tools-slide-strip" | "tool-target-card");
        let (cur_pos, max_pos) = if is_hub_x {
            (
                f32::from_bits(self.hub_slide_x.actual.load(Ordering::Relaxed)),
                f32::from_bits(self.hub_slide_x.max.load(Ordering::Relaxed)),
            )
        } else {
            self.scroll_track(key).get(axis)
        };
        let clamp_scroll = |v: f32| -> f32 {
            if max_pos.is_finite() { v.clamp(0.0, max_pos.max(0.0)) } else { v.max(0.0) }
        };
        let (delta, cross) = match axis { DragAxis::X => (d.dx, d.dy), DragAxis::Y => (d.dy, d.dx) };
        let now = tx.clock();
        match d.phase {
            rune::Phase::Down => {
                self.drag_scroll = DragScrollGesture {
                    start_scroll: cur_pos.max(0.0),
                    prev_delta: 0.0,
                    prev_clock: now,
                    velocity: 0.0,
                    dragged: false,
                };
            }
            rune::Phase::Move => {
                if !self.drag_scroll.dragged && (delta.abs() < 4.0 || delta.abs() < cross.abs() * 0.75) {
                    return;
                }
                self.drag_scroll.dragged = true;
                let dt = (now - self.drag_scroll.prev_clock) as f32;
                if (0.004..0.25).contains(&dt) {
                    let inst_v = -(delta - self.drag_scroll.prev_delta) / dt;
                    self.drag_scroll.velocity = self.drag_scroll.velocity * 0.45 + inst_v * 0.55;
                    self.drag_scroll.prev_delta = delta;
                    self.drag_scroll.prev_clock = now;
                }
                let next = clamp_scroll(self.drag_scroll.start_scroll - delta);
                match axis {
                    DragAxis::X => {
                        if is_hub_x {
                            self.hub_slide_x.target.store(next.to_bits(), Ordering::Relaxed);
                            self.hub_slide_x.last_clock.store(now.to_bits(), Ordering::Relaxed);
                        }
                        tx.scroll_to_instant(key, next, 0.0);
                    }
                    DragAxis::Y => {
                        tx.scroll_to_instant(key, 0.0, next);
                    }
                }
            }
            rune::Phase::Up => {
                let was_dragged = self.drag_scroll.dragged;
                let fresh = (now - self.drag_scroll.prev_clock).abs() <= 0.09;
                let vel = if was_dragged && fresh && !d.cancelled() {
                    self.drag_scroll.velocity.clamp(-2800.0, 2800.0)
                } else {
                    0.0
                };
                let start = self.drag_scroll.start_scroll;
                self.drag_scroll.dragged = false;
                self.drag_scroll.velocity = 0.0;
                if was_dragged && vel.abs() > 80.0 {
                    let cur_now = clamp_scroll(start - delta);
                    let throw = vel * 0.24;
                    let target = clamp_scroll(cur_now + throw);
                    let dist = (target - cur_now).abs();
                    if dist > 2.0 {
                        let dur = (0.32 + (dist / 1200.0) * 0.26).clamp(0.32, 0.58);
                        let spring = rune::Spring::new(dur, 0.0);
                        match axis {
                            DragAxis::X => {
                                if is_hub_x {
                                    self.hub_slide_x.target.store(target.to_bits(), Ordering::Relaxed);
                                    self.hub_slide_x.last_clock.store(now.to_bits(), Ordering::Relaxed);
                                }
                                tx.scroll_to_with(key, target, 0.0, spring);
                            }
                            DragAxis::Y => {
                                tx.scroll_to_with(key, 0.0, target, spring);
                            }
                        }
                    }
                }
            }
        }
    }
    pub fn toggle_appearance_fx(&mut self, slot: u8) {
        let a = &mut self.settings.appearance;
        match slot {
            0 => a.page_transitions = !a.page_transitions,
            1 => a.edge_fade = !a.edge_fade,
            2 => a.glass_borders = !a.glass_borders,
            3 => a.card_hover_glow = !a.card_hover_glow,
            _ => a.animate_layout = !a.animate_layout,
        }
        self.save_settings_now();
    }
    pub fn set_all_appearance_fx(&mut self, enabled: bool) {
        let a = &mut self.settings.appearance;
        a.page_transitions = enabled;
        a.edge_fade = enabled;
        a.glass_borders = enabled;
        a.card_hover_glow = enabled;
        a.animate_layout = enabled;
        self.save_settings_now();
    }
    pub fn set_accent(&mut self, name: &str) { self.settings.appearance.accent = name.to_string(); self.save_settings_now(); }
    pub fn set_surface_theme(&mut self, name: &str) { self.settings.appearance.surface_theme = name.to_string(); self.save_settings_now(); }
    pub fn set_appearance_slider(&mut self, slot: u8, val: f32, commit: bool) {
        let a = &mut self.settings.appearance;
        match slot {
            0 => a.top_bar_opacity = val.round().clamp(35.0, 100.0) as u8,
            1 => a.bottom_bar_opacity = val.round().clamp(35.0, 100.0) as u8,
            2 => a.panel_opacity = val.round().clamp(45.0, 100.0) as u8,
            3 => a.backdrop_dim = val.round().clamp(0.0, 90.0) as u8,
            4 => a.backdrop_blur = val.round().clamp(0.0, 24.0) as u8,
            5 => {
                a.corner_radius = val.round().clamp(0.0, 16.0) as u8;
                settings_service::apply_window_corner_preference(a.corner_radius);
            }
            _ => a.button_opacity = val.round().clamp(25.0, 100.0) as u8,
        }
        if commit { self.save_settings_now(); }
    }
    pub fn clear_app_background(&mut self) {
        self.settings.appearance.app_bg_path = None;
        self.settings.appearance.bg_mode = "image".into();
        self.reload_app_bg();
        self.save_settings_now();
    }
    pub fn reset_appearance(&mut self) {
        self.settings.appearance = crate::services::settings_service::AppearanceSettings::default();
        settings_service::apply_window_corner_preference(self.settings.appearance.corner_radius);
        self.reload_app_bg();
        self.save_settings_now();
        self.push_log("INFO", "Appearance reset to default");
    }
    pub fn reset_appearance_section(&mut self, section: u8) {
        let def = crate::services::settings_service::AppearanceSettings::default();
        let a = &mut self.settings.appearance;
        match section {
            0 => {
                a.hub_card_style = def.hub_card_style;
                a.card_height = def.card_height;
                a.hub_scroll_mode = def.hub_scroll_mode;
            }
            1 => {
                a.accent = def.accent;
                a.surface_theme = def.surface_theme;
            }
            2 => {
                a.bg_mode = def.bg_mode;
                a.bg_color = def.bg_color;
                a.app_bg_path = def.app_bg_path;
                self.reload_app_bg();
            }
            3 => {
                a.backdrop_dim = def.backdrop_dim;
                a.backdrop_blur = def.backdrop_blur;
            }
            4 => {
                a.top_bar_opacity = def.top_bar_opacity;
                a.bottom_bar_opacity = def.bottom_bar_opacity;
                a.panel_opacity = def.panel_opacity;
                a.button_opacity = def.button_opacity;
                a.corner_radius = def.corner_radius;
                settings_service::apply_window_corner_preference(self.settings.appearance.corner_radius);
            }
            5 => {
                a.page_transitions = def.page_transitions;
                a.edge_fade = def.edge_fade;
                a.glass_borders = def.glass_borders;
                a.card_hover_glow = def.card_hover_glow;
                a.animate_layout = def.animate_layout;
            }
            _ => return,
        }
        self.save_settings_now();
    }
    pub fn set_bg_mode(&mut self, mode: &str) {
        self.settings.appearance.bg_mode = if mode.eq_ignore_ascii_case("image") { "image".into() } else { "color".into() };
        self.reload_app_bg();
        self.save_settings_now();
    }
    pub fn set_bg_color(&mut self, hex: &str) {
        self.settings.appearance.bg_mode = "color".into();
        self.settings.appearance.bg_color = hex.to_string();
        self.app_bg_image = None;
        self.save_settings_now();
    }
    pub fn set_bg_hsv(&mut self, hue_deg: f32, sat: f32, val: f32, commit: bool) {
        let (r, g, b) = theme::hsv_to_rgb(hue_deg, sat, val);
        self.settings.appearance.bg_mode = "color".into();
        self.settings.appearance.bg_color = theme::rgb_to_hex(r, g, b);
        self.app_bg_image = None;
        if commit { self.save_settings_now(); }
    }
    pub fn refresh_local_repos(&mut self) {
        self.local_repos = local_repo::list_local_repos(&self.app_root);
        let (local_cat, _) = catalog_service::load_local_catalog_from_sources(&self.app_root, &self.settings.effective_catalog_sources());
        let mut merged: Vec<CatalogRecipeSummary> = self.catalog_recipes.iter().filter(|r| !r.source_is_local).cloned().collect();
        for rec in local_cat {
            if !merged.iter().any(|e| e.id.eq_ignore_ascii_case(&rec.id) && e.source_label.eq_ignore_ascii_case(&rec.source_label)) {
                merged.push(rec);
            }
        }
        self.catalog_recipes = merged;
    }
    pub fn select_local_repo(&mut self, slug: &str) {
        self.active_local_repo_slug = slug.to_string();
        if let Some(r) = self.local_repos.iter().find(|x| x.slug == slug) { self.local_repo_name_input = TextEdit::new(&r.name); }
    }
    pub fn create_local_repo_now(&mut self) {
        let name = self.local_repo_name_input.text.trim().to_string();
        match local_repo::create_local_repo(&self.app_root, &name) {
            Ok(info) => {
                self.active_local_repo_slug = info.slug.clone();
                self.refresh_local_repos();
                self.push_log("OK", format!("Created Local Repo '{}'", info.name));
            }
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn rename_active_local_repo(&mut self) {
        let new_name = self.local_repo_name_input.text.trim().to_string();
        let slug = self.active_local_repo_slug.clone();
        match local_repo::rename_local_repo(&self.app_root, &slug, &new_name) {
            Ok(info) => {
                self.instances = instance::load_all_instances(&self.app_root).unwrap_or_default();
                self.refresh_active_packs_cache();
                self.refresh_local_repos();
                self.push_log("OK", format!("Renamed Local Repo -> '{}'", info.name));
            }
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn delete_active_local_repo(&mut self) {
        let slug = self.active_local_repo_slug.clone();
        match local_repo::delete_local_repo_if_empty(&self.app_root, &slug) {
            Ok(()) => {
                self.refresh_local_repos();
                self.active_local_repo_slug = self.local_repos.first().map(|r| r.slug.clone()).unwrap_or_else(|| local_repo::DEFAULT_LOCAL_REPO_SLUG.into());
                self.push_log("OK", format!("Deleted empty Local Library '{slug}'"));
            }
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn load_pending_into_editors(&mut self, pend: PendingInstanceImport) {
        self.pending_name_input = TextEdit::new(&pend.instance.display_name);
        self.pending_server_input = TextEdit::new(&pend.instance.server);
        self.pending_exe_input = TextEdit::new(&pend.instance.executable_name);
        self.pending_data_dir_input = TextEdit::new(&pend.instance.data_dir_name);
        let scan_hint = if !pend.instance.game_dir_candidates.is_empty() {
            pend.instance.game_dir_candidates.join(", ")
        } else if let Some(ref gd) = pend.instance.game_dir {
            strip_windows_drive_prefix(gd).to_string()
        } else {
            String::new()
        };
        self.pending_scan_paths_input = TextEdit::new(&scan_hint);
        self.pending_sources_input = TextEdit::new(pend.instance.package_sources.join(", "));
        let aid_raw = pend.instance.patcher_addon.as_deref().unwrap_or("").trim();
        self.pending_patcher_addon_input = TextEdit::new(aid_raw);
        self.pending_custom_addon_mode = !aid_raw.is_empty()
            && !aid_raw.eq_ignore_ascii_case("imugi-toolkit")
            && !self.installed_addons.iter().any(|a| a.id.eq_ignore_ascii_case(aid_raw))
            && !self.available_addons.iter().any(|a| a.id.eq_ignore_ascii_case(aid_raw));
        self.pending_source_lang_input = TextEdit::new(if pend.instance.source_lang.trim().is_empty() { "jp" } else { &pend.instance.source_lang });
        self.pending_target_lang_input = TextEdit::new(if pend.instance.target_lang.trim().is_empty() { "th" } else { &pend.instance.target_lang });
        self.pending_engine_input = TextEdit::new(if pend.instance.engine.trim().is_empty() { "generic" } else { &pend.instance.engine });
        let dcfg = if pend.instance.driver_config.is_null() {
            String::new()
        } else {
            serde_json::to_string(&pend.instance.driver_config).unwrap_or_default()
        };
        self.pending_driver_config_input = TextEdit::new(&dcfg);
        self.pending_author_input = TextEdit::new(&pend.instance.author);
        self.pending_desc_input = TextEdit::new(&pend.instance.description);
        self.pending_game_key_input = TextEdit::new(&pend.instance.game_key);
        let (lk, lp, ls) = views_target::split_local_probe_rule(pend.instance.local_version_probe.as_ref());
        self.pending_local_probe_kind = lk;
        self.pending_local_probe_path = TextEdit::new(&lp);
        self.pending_local_probe_selector = TextEdit::new(&ls);
        let (rk, ru, rs) = views_target::split_remote_probe_rule(
            pend.instance.remote_version_probe.as_ref(),
            pend.instance.remote_version_url.as_deref(),
            pend.instance.remote_version_json_path.as_deref(),
        );
        self.pending_remote_probe_kind = rk;
        self.pending_remote_probe_url = TextEdit::new(&ru);
        self.pending_remote_probe_selector = TextEdit::new(&rs);
        self.pending_remote_probe_http.load_from_rule(pend.instance.remote_version_probe.as_ref());
        self.pending_probe_status = pend.instance.detected_game_version.as_deref()
            .filter(|v| !v.trim().is_empty())
            .map(|v| (true, format!("Build {v}")));
        self.pending_advanced_open = pend.source_kind == "JSON Recipe";
        self.pending_driver = pend.instance.package_driver.clone();
        self.pending_launch_mode = pend.instance.effective_launch_mode().into();
        self.pending_game_dir = pend.instance.game_dir.clone();
        self.pending_game_exe = pend.instance.game_exe.clone();
        self.pending_launcher_exe = pend.instance.launcher_exe.clone();
        self.pending_form_error = None;
        if matches!(self.route, Route::ToolWorkspace { .. }) {
            self.tool_target_draft.load_from_instance(&pend.instance);
            self.tool_target_subtab = ToolTargetSubTab::NewTarget;
        }
        self.pending_import = Some(pend);
        self.catalog_tab = CatalogTab::Create;
        self.catalog_updates_view = false;
        self.sync_pending_form_to_json();
    }

    pub fn commit_tool_new_target(&mut self) {
        if self.busy { return; }
        self.tool_target_draft.form_error = None;
        let existing = instance::load_all_instances(&self.app_root).unwrap_or_default();
        let inst = match self.tool_target_draft.to_game_instance(&existing) {
            Ok(g) => g,
            Err(e) => {
                self.tool_target_draft.form_error = Some(e.clone());
                self.push_log("ERR", &e);
                return;
            }
        };
        let pending = PendingInstanceImport {
            source_kind: "Target IDE".into(),
            source_path: inst.game_dir.clone().unwrap_or_default(),
            instance: inst,
            warnings: Vec::new(),
        };
        let slug = self.active_local_repo_slug.clone();
        let repo_name = self.local_repos.iter().find(|r| r.slug == slug).map(|r| r.name.clone())
            .unwrap_or_else(|| local_repo::DEFAULT_LOCAL_REPO_NAME.into());
        match local_repo::commit_pending_import(&self.app_root, &pending, &slug, &repo_name) {
            Ok(saved) => {
                let saved_id = saved.id.clone();
                let saved_name = saved.display_name.clone();
                self.instances = instance::load_all_instances(&self.app_root).unwrap_or_default();
                self.refresh_active_packs_cache();
                self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
                self.refresh_local_repos();
                self.force_reload_active_art();
                if let Some(new_idx) = self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(&saved_id)) {
                    self.select_tool_instance(new_idx);
                }
                self.tool_target_draft.reset();
                self.tool_target_subtab = ToolTargetSubTab::SelectInstance;
                self.push_log("OK", format!("Created target instance '{saved_name}' ({saved_id})"));
            }
            Err(e) => {
                self.tool_target_draft.form_error = Some(e.clone());
                self.push_log("ERR", &e);
            }
        }
    }
    pub fn select_pending_patcher_addon(&mut self, addon_id: &str, custom_mode: bool) {
        self.pending_custom_addon_mode = custom_mode;
        self.pending_form_error = None;
        if !custom_mode {
            self.pending_patcher_addon_input = TextEdit::new(addon_id);
            if let Some(ref mut p) = self.pending_import {
                let trimmed = addon_id.trim();
                p.instance.patcher_addon = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
        }
        self.sync_pending_form_to_json();
    }
    pub fn sync_pending_form_to_json(&mut self) {
        let mut obj = serde_json::Map::new();
        let name = self.pending_name_input.text.trim();
        let id_val = if let Some(ref p) = self.pending_import {
            if p.source_kind == "JSON Recipe" && !p.instance.id.trim().is_empty() {
                p.instance.id.clone()
            } else if !name.is_empty() {
                local_repo::slugify_instance_id(name)
            } else {
                p.instance.id.clone()
            }
        } else if !name.is_empty() {
            local_repo::slugify_instance_id(name)
        } else {
            String::new()
        };
        obj.insert("id".into(), serde_json::Value::String(id_val));
        obj.insert("display_name".into(), serde_json::Value::String(name.to_string()));
        let gk = self.pending_game_key_input.text.trim();
        if !gk.is_empty() {
            obj.insert("game_key".into(), serde_json::Value::String(local_repo::slugify_instance_id(gk)));
        }
        obj.insert("server".into(), serde_json::Value::String(self.pending_server_input.text.trim().to_ascii_uppercase()));
        obj.insert("package_driver".into(), serde_json::Value::String(self.pending_driver.clone()));
        let pa = self.pending_patcher_addon_input.text.trim();
        if self.pending_driver == "addon" && !pa.is_empty() {
            obj.insert("patcher_addon".into(), serde_json::Value::String(pa.to_string()));
        }
        let eng = self.pending_engine_input.text.trim();
        obj.insert("engine".into(), serde_json::Value::String(if eng.is_empty() { "generic".into() } else { eng.to_string() }));
        let src_l = self.pending_source_lang_input.text.trim().to_ascii_lowercase();
        let tgt_l = self.pending_target_lang_input.text.trim().to_ascii_lowercase();
        obj.insert("source_lang".into(), serde_json::Value::String(if src_l.is_empty() { "jp".into() } else { src_l }));
        obj.insert("target_lang".into(), serde_json::Value::String(if tgt_l.is_empty() { "th".into() } else { tgt_l }));
        obj.insert("executable_name".into(), serde_json::Value::String(self.pending_exe_input.text.trim().to_string()));
        obj.insert("data_dir_name".into(), serde_json::Value::String(self.pending_data_dir_input.text.trim().to_string()));
        obj.insert("launch_mode".into(), serde_json::Value::String(self.pending_launch_mode.clone()));
        if let Some(gd) = self.pending_game_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert("game_dir".into(), serde_json::Value::String(gd.to_string()));
        }
        if let Some(ge) = self.pending_game_exe.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert("game_exe".into(), serde_json::Value::String(ge.to_string()));
        }
        if let Some(le) = self.pending_launcher_exe.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            obj.insert("launcher_exe".into(), serde_json::Value::String(le.to_string()));
        }
        let scan_cands: Vec<serde_json::Value> = self.pending_scan_paths_input.text
            .split(',')
            .map(strip_windows_drive_prefix)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::Value::String(s.to_string()))
            .collect();
        if !scan_cands.is_empty() {
            obj.insert("game_dir_candidates".into(), serde_json::Value::Array(scan_cands));
        }
        if self.pending_driver != "launcher_only" {
            let srcs: Vec<serde_json::Value> = self.pending_sources_input.text
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| serde_json::Value::String(s.to_string()))
                .collect();
            if !srcs.is_empty() {
                obj.insert("package_sources".into(), serde_json::Value::Array(srcs));
            }
        }
        let dcfg_raw = self.pending_driver_config_input.text.trim();
        if !dcfg_raw.is_empty() {
            if let Ok(v @ serde_json::Value::Object(_)) = serde_json::from_str::<serde_json::Value>(dcfg_raw) {
                obj.insert("driver_config".into(), v);
            }
        }
        let author = self.pending_author_input.text.trim();
        if !author.is_empty() {
            obj.insert("author".into(), serde_json::Value::String(author.to_string()));
        }
        let desc = self.pending_desc_input.text.trim();
        if !desc.is_empty() {
            obj.insert("description".into(), serde_json::Value::String(desc.to_string()));
        }
        if let Some(lp) = views_target::build_local_probe_rule(
            &self.pending_local_probe_kind,
            &self.pending_local_probe_path.text,
            &self.pending_local_probe_selector.text,
        ) {
            if let Ok(v) = serde_json::to_value(&lp) {
                obj.insert("local_version_probe".into(), v);
            }
        }
        if let Some(rp) = views_target::build_remote_probe_rule(
            &self.pending_remote_probe_kind,
            &self.pending_remote_probe_url.text,
            &self.pending_remote_probe_selector.text,
            &self.pending_remote_probe_http,
        ) {
            if let Ok(v) = serde_json::to_value(&rp) {
                obj.insert("remote_version_probe".into(), v);
            }
        }
        if let Ok(pretty) = serde_json::to_string_pretty(&serde_json::Value::Object(obj)) {
            if self.pending_raw_json.text != pretty {
                self.pending_raw_json.replace_text(pretty);
            }
        }
        self.pending_json_error = None;
    }
    pub fn sync_pending_json_to_form(&mut self) {
        let parsed: serde_json::Value = match serde_json::from_str(&self.pending_raw_json.text) {
            Ok(v) => v,
            Err(e) => {
                self.pending_json_error = Some(e.to_string());
                return;
            }
        };
        let Some(obj) = parsed.as_object() else {
            self.pending_json_error = Some("Root JSON value must be an object { ... }".into());
            return;
        };
        if let Some(dc) = obj.get("driver_config") {
            if !dc.is_object() && !dc.is_null() {
                self.pending_json_error = Some("driver_config must be a JSON object or null".into());
                return;
            }
        }
        let mut base = match serde_json::to_value(GameInstance::new_generic_template()) {
            Ok(v) => v,
            Err(e) => {
                self.pending_json_error = Some(e.to_string());
                return;
            }
        };
        if let Some(base_map) = base.as_object_mut() {
            for (k, v) in obj {
                base_map.insert(k.clone(), v.clone());
            }
        }
        let merged = match serde_json::from_value::<GameInstance>(base) {
            Ok(g) => g,
            Err(e) => {
                self.pending_json_error = Some(e.to_string());
                return;
            }
        };
        fn set_ed(ed: &mut TextEdit, v: &str) {
            if ed.text != v {
                ed.replace_text(v);
            }
        }
        let str_opt = |k: &str| obj.get(k).and_then(|v| v.as_str());
        set_ed(&mut self.pending_name_input, str_opt("display_name").unwrap_or(""));
        set_ed(&mut self.pending_server_input, str_opt("server").unwrap_or(""));
        set_ed(&mut self.pending_exe_input, str_opt("executable_name").unwrap_or(""));
        set_ed(&mut self.pending_data_dir_input, str_opt("data_dir_name").unwrap_or(""));
        self.pending_game_dir = str_opt("game_dir").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        self.pending_game_exe = str_opt("game_exe").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        self.pending_launcher_exe = str_opt("launcher_exe").map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        if let Some(drv) = str_opt("package_driver").map(str::trim).filter(|s| !s.is_empty()) {
            self.pending_driver = drv.to_string();
        }
        if let Some(lm) = str_opt("launch_mode").map(str::trim).filter(|s| !s.is_empty()) {
            self.pending_launch_mode = if lm.eq_ignore_ascii_case("launcher") { "launcher".into() } else { "game".into() };
        }
        let addon_val = str_opt("patcher_addon").unwrap_or("");
        set_ed(&mut self.pending_patcher_addon_input, addon_val);
        let aid_trimmed = addon_val.trim();
        if !aid_trimmed.is_empty() {
            let known = aid_trimmed.eq_ignore_ascii_case("imugi-toolkit")
                || self.installed_addons.iter().any(|a| a.id.eq_ignore_ascii_case(aid_trimmed))
                || self.available_addons.iter().any(|a| a.id.eq_ignore_ascii_case(aid_trimmed));
            self.pending_custom_addon_mode = !known;
        }
        set_ed(&mut self.pending_source_lang_input, str_opt("source_lang").filter(|s| !s.trim().is_empty()).unwrap_or("jp"));
        set_ed(&mut self.pending_target_lang_input, str_opt("target_lang").filter(|s| !s.trim().is_empty()).unwrap_or("th"));
        set_ed(&mut self.pending_engine_input, str_opt("engine").filter(|s| !s.trim().is_empty()).unwrap_or("generic"));
        let dcfg_str = match obj.get("driver_config") {
            Some(v) if !v.is_null() => serde_json::to_string(v).unwrap_or_default(),
            _ => String::new(),
        };
        set_ed(&mut self.pending_driver_config_input, &dcfg_str);
        let scan_str = if obj.contains_key("game_dir_candidates") {
            merged.game_dir_candidates.join(", ")
        } else {
            String::new()
        };
        set_ed(&mut self.pending_scan_paths_input, &scan_str);
        let srcs_str = if obj.contains_key("package_sources") {
            merged.package_sources.join(", ")
        } else {
            String::new()
        };
        set_ed(&mut self.pending_sources_input, &srcs_str);
        set_ed(&mut self.pending_author_input, str_opt("author").unwrap_or(""));
        set_ed(&mut self.pending_desc_input, str_opt("description").unwrap_or(""));
        set_ed(&mut self.pending_game_key_input, str_opt("game_key").unwrap_or(""));
        let (lk, lp, ls) = views_target::split_local_probe_rule(merged.local_version_probe.as_ref());
        self.pending_local_probe_kind = lk;
        set_ed(&mut self.pending_local_probe_path, &lp);
        set_ed(&mut self.pending_local_probe_selector, &ls);
        let (rk, ru, rs) = views_target::split_remote_probe_rule(
            merged.remote_version_probe.as_ref(),
            merged.remote_version_url.as_deref(),
            merged.remote_version_json_path.as_deref(),
        );
        self.pending_remote_probe_kind = rk;
        set_ed(&mut self.pending_remote_probe_url, &ru);
        set_ed(&mut self.pending_remote_probe_selector, &rs);
        self.pending_remote_probe_http.load_from_rule(merged.remote_version_probe.as_ref());
        if let Some(ref mut p) = self.pending_import {
            if let Ok(mut p_val) = serde_json::to_value(&p.instance) {
                if let Some(p_map) = p_val.as_object_mut() {
                    for (k, v) in obj {
                        p_map.insert(k.clone(), v.clone());
                    }
                    if let Ok(updated_inst) = serde_json::from_value::<GameInstance>(p_val) {
                        p.instance = updated_inst;
                    }
                }
            }
        }
        self.pending_json_error = None;
        self.pending_form_error = None;
    }
    pub fn set_pending_local_probe_kind(&mut self, kind: &str) {
        self.pending_local_probe_kind = kind.to_string();
        self.pending_probe_status = None;
        self.pending_form_error = None;
        self.sync_pending_form_to_json();
    }
    pub fn set_pending_remote_probe_kind(&mut self, kind: &str) {
        self.pending_remote_probe_kind = kind.to_string();
        self.pending_probe_status = None;
        self.pending_form_error = None;
        self.sync_pending_form_to_json();
    }
    pub fn probe_pending_draft_version(&mut self) {
        if self.busy { return; }
        let mut g = self.pending_import.as_ref().map(|p| p.instance.clone()).unwrap_or_else(GameInstance::new_generic_template);
        let name = self.pending_name_input.text.trim();
        if !name.is_empty() { g.display_name = name.to_string(); }
        let exe = self.pending_exe_input.text.trim();
        if !exe.is_empty() { g.executable_name = exe.to_string(); }
        g.data_dir_name = self.pending_data_dir_input.text.trim().to_string();
        g.game_dir = self.pending_game_dir.clone();
        g.game_exe = self.pending_game_exe.clone();
        g.launcher_exe = self.pending_launcher_exe.clone();
        g.package_driver = self.pending_driver.clone();
        let pa = self.pending_patcher_addon_input.text.trim();
        g.patcher_addon = (self.pending_driver == "addon" && !pa.is_empty()).then(|| pa.to_string());
        g.local_version_probe = views_target::build_local_probe_rule(
            &self.pending_local_probe_kind, &self.pending_local_probe_path.text, &self.pending_local_probe_selector.text,
        );
        g.remote_version_probe = views_target::build_remote_probe_rule(
            &self.pending_remote_probe_kind, &self.pending_remote_probe_url.text, &self.pending_remote_probe_selector.text, &self.pending_remote_probe_http,
        );
        self.trigger_with_instance(WorkerAction::ProbeDraftVersion { instance: Box::new(g), target: ProbeDraftTarget::CreateInstance }, None);
    }
    pub fn probe_tool_draft_version(&mut self) {
        if self.busy { return; }
        let g = self.tool_target_draft.build_probe_instance();
        self.trigger_with_instance(WorkerAction::ProbeDraftVersion { instance: Box::new(g), target: ProbeDraftTarget::ToolIde }, None);
    }
    pub fn set_pending_driver(&mut self, driver: &str) {
        self.pending_driver = driver.to_string();
        self.pending_form_error = None;
        if driver == "addon" && self.pending_patcher_addon_input.text.trim().is_empty() {
            self.pending_patcher_addon_input = TextEdit::new("imugi-toolkit");
            self.pending_custom_addon_mode = false;
        }
        if let Some(ref mut p) = self.pending_import {
            p.instance.package_driver = driver.to_string();
            p.instance.table_driver = "none".into();
            if driver == "addon" {
                let pa = self.pending_patcher_addon_input.text.trim();
                if !pa.is_empty() {
                    p.instance.patcher_addon = Some(pa.to_string());
                }
            }
        }
        self.sync_pending_form_to_json();
    }
    pub fn set_pending_launch_mode(&mut self, mode: &str) {
        let next = if mode.eq_ignore_ascii_case("launcher") { "launcher" } else { "game" };
        self.pending_launch_mode = next.into();
        self.pending_form_error = None;
        if let Some(ref mut p) = self.pending_import {
            p.instance.launch_mode = next.into();
        }
        self.sync_pending_form_to_json();
    }
    pub fn clear_pending_launcher(&mut self) {
        self.pending_launcher_exe = None;
        self.pending_launch_mode = "game".into();
        self.pending_form_error = None;
        if let Some(ref mut p) = self.pending_import {
            p.instance.launcher_exe = None;
            p.instance.launcher_exe_name.clear();
            p.instance.launch_mode = "game".into();
        }
        self.sync_pending_form_to_json();
    }
    pub fn clear_pending_cover(&mut self) { self.pending_cover_src = None; self.pending_cover_preview = None; self.pending_form_error = None; }
    pub fn clear_pending_icon(&mut self) { self.pending_icon_src = None; self.pending_icon_preview = None; self.pending_form_error = None; }
    pub fn confirm_pending_import(&mut self) {
        self.pending_form_error = None;
        if self.pending_editor_mode != ToolTargetEditorMode::Form {
            if let Some(ref je) = self.pending_json_error {
                let msg = format!("Invalid JSON: {je}");
                self.pending_form_error = Some(msg.clone());
                self.push_log("ERR", msg);
                return;
            }
        }
        let edited_name = self.pending_name_input.text.trim().to_string();
        if edited_name.is_empty() {
            let msg = "Game / App Name cannot be empty".to_string();
            self.pending_form_error = Some(msg.clone());
            self.push_log("ERR", msg);
            return;
        }
        let mut pending = if let Some(p) = self.pending_import.clone() {
            p
        } else {
            match local_repo::draft_from_game_name(&edited_name) {
                Ok(p) => p,
                Err(e) => {
                    self.pending_form_error = Some(e.clone());
                    self.push_log("ERR", &e);
                    return;
                }
            }
        };
        let orig_name = pending.instance.display_name.clone();
        pending.instance.display_name = edited_name.clone();
        let existing = instance::load_all_instances(&self.app_root).unwrap_or_default();
        if pending.source_kind != "JSON Recipe" {
            let base_id = if pending.source_kind == "New Instance" || !edited_name.eq_ignore_ascii_case(&orig_name) {
                local_repo::slugify_instance_id(&edited_name)
            } else {
                pending.instance.id.clone()
            };
            let unique_id = local_repo::unique_instance_id(&base_id, &existing);
            pending.instance.id = unique_id.clone();
            if pending.instance.game_key.trim().is_empty() || pending.source_kind == "New Instance" || !edited_name.eq_ignore_ascii_case(&orig_name) {
                pending.instance.game_key = unique_id;
            }
        }
        pending.instance.server = self.pending_server_input.text.trim().to_ascii_uppercase();
        let edited_exe = self.pending_exe_input.text.trim().to_string();
        if !edited_exe.is_empty() {
            pending.instance.executable_name = edited_exe.clone();
        }
        let edited_data_dir = self.pending_data_dir_input.text.trim().to_string();
        pending.instance.data_dir_name = edited_data_dir;
        if pending.instance.data_dir_name.is_empty()
            && !edited_exe.is_empty()
            && self.pending_driver == "generic_unity"
        {
            let stem = edited_exe.trim_end_matches(".exe").trim_end_matches(".EXE");
            if !stem.is_empty() { pending.instance.data_dir_name = format!("{stem}_Data"); }
        }
        let mut scan_cands = Vec::new();
        for part in self.pending_scan_paths_input.text.split(',') {
            let rel = strip_windows_drive_prefix(part).to_string();
            if rel.is_empty() { continue; }
            if std::path::Path::new(&rel).components().any(|c| matches!(c, std::path::Component::ParentDir)) {
                let msg = format!("Scan path cannot contain '..': {rel}");
                self.pending_form_error = Some(msg.clone());
                self.push_log("ERR", msg);
                return;
            }
            if !scan_cands.iter().any(|x: &String| x.eq_ignore_ascii_case(&rel)) {
                scan_cands.push(rel);
            }
        }
        pending.instance.game_dir_candidates = scan_cands;
        let mut pkg_sources = Vec::new();
        for part in self.pending_sources_input.text.split(',') {
            let u = part.trim().to_string();
            if u.is_empty() { continue; }
            if let Err(e) = security::validate_catalog_source_url(&u) {
                self.pending_form_error = Some(e.clone());
                self.push_log("ERR", &e);
                return;
            }
            if !pkg_sources.iter().any(|x: &String| x.eq_ignore_ascii_case(&u)) {
                pkg_sources.push(u);
            }
        }
        pending.instance.package_sources = if self.pending_driver == "launcher_only" { Vec::new() } else { pkg_sources };
        pending.instance.package_driver = self.pending_driver.clone();
        pending.instance.table_driver = "none".into();
        let edited_addon = self.pending_patcher_addon_input.text.trim().to_string();
        pending.instance.patcher_addon = if self.pending_driver == "addon" && !edited_addon.is_empty() { Some(edited_addon) } else { None };
        let src_l = self.pending_source_lang_input.text.trim().to_ascii_lowercase();
        if !src_l.is_empty() { pending.instance.source_lang = src_l; }
        let tgt_l = self.pending_target_lang_input.text.trim().to_ascii_lowercase();
        if !tgt_l.is_empty() { pending.instance.target_lang = tgt_l; }
        let eng = self.pending_engine_input.text.trim().to_string();
        if !eng.is_empty() { pending.instance.engine = eng; }
        let dcfg_raw = self.pending_driver_config_input.text.trim();
        if dcfg_raw.is_empty() {
            pending.instance.driver_config = serde_json::Value::Null;
        } else {
            match serde_json::from_str::<serde_json::Value>(dcfg_raw) {
                Ok(v) => pending.instance.driver_config = v,
                Err(e) => {
                    let msg = format!("Invalid driver_config JSON: {e}");
                    self.pending_form_error = Some(msg.clone());
                    self.push_log("ERR", msg);
                    return;
                }
            }
        }
        pending.instance.author = self.pending_author_input.text.trim().to_string();
        pending.instance.description = self.pending_desc_input.text.trim().to_string();
        let edited_gk = self.pending_game_key_input.text.trim().to_string();
        if !edited_gk.is_empty() {
            pending.instance.game_key = local_repo::slugify_instance_id(&edited_gk);
        }
        pending.instance.local_version_probe = views_target::build_local_probe_rule(
            &self.pending_local_probe_kind, &self.pending_local_probe_path.text, &self.pending_local_probe_selector.text,
        );
        pending.instance.remote_version_probe = views_target::build_remote_probe_rule(
            &self.pending_remote_probe_kind, &self.pending_remote_probe_url.text, &self.pending_remote_probe_selector.text, &self.pending_remote_probe_http,
        );
        pending.instance.launch_mode = self.pending_launch_mode.clone();
        pending.instance.game_dir = self.pending_game_dir.clone();
        // Keep full game_exe path ONLY when its filename still matches the edited Executable field.
        let resolved_game_exe = match (&self.pending_game_exe, edited_exe.is_empty()) {
            (Some(ge), false) => {
                let fname = std::path::Path::new(ge).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if fname.eq_ignore_ascii_case(&edited_exe) {
                    Some(ge.clone())
                } else {
                    self.pending_game_dir.as_deref()
                        .map(|d| std::path::Path::new(d).join(&edited_exe))
                        .filter(|p| p.is_file())
                        .map(|p| p.display().to_string())
                }
            }
            (Some(ge), true) => Some(ge.clone()),
            (None, _) => None,
        };
        pending.instance.game_exe = resolved_game_exe;
        if let Some(ref le) = self.pending_launcher_exe {
            pending.instance.launcher_exe = Some(le.clone());
            if let Some(fnm) = std::path::Path::new(le).file_name().map(|n| n.to_string_lossy().to_string()) {
                pending.instance.launcher_exe_name = fnm;
            }
        } else {
            pending.instance.launcher_exe = None;
        }
        if pending.source_kind == "JSON Recipe" {
            if let Some(prev) = existing.iter().find(|e| e.id.eq_ignore_ascii_case(&pending.instance.id)) {
                if pending.instance.game_dir.is_none() { pending.instance.game_dir = prev.game_dir.clone(); }
                if pending.instance.game_exe.is_none() { pending.instance.game_exe = prev.game_exe.clone(); }
                if pending.instance.launcher_exe.is_none() { pending.instance.launcher_exe = prev.launcher_exe.clone(); }
                pending.instance.active_lang = prev.active_lang.clone();
                pending.instance.active_pack_id = prev.active_pack_id.clone();
                if !prev.backup_dir.trim().is_empty() { pending.instance.backup_dir = prev.backup_dir.clone(); }
            }
        }
        if pending.instance.effective_launch_mode() == "launcher"
            && pending.instance.launcher_exe.is_none()
            && pending.instance.launcher_exe_name.trim().is_empty()
        {
            let msg = "Select a Launcher .exe or switch Launch Target to Game .exe".to_string();
            self.pending_form_error = Some(msg.clone());
            self.push_log("ERR", msg);
            return;
        }
        for exe in [pending.instance.game_exe.as_deref(), pending.instance.launcher_exe.as_deref()].into_iter().flatten() {
            let p = std::path::Path::new(exe);
            if p.exists() {
                if let Err(e) = security::validate_launcher_exe(p) {
                    self.pending_form_error = Some(e.clone());
                    self.push_log("ERR", &e);
                    return;
                }
            }
        }
        if let Err(e) = security::validate_recipe_exe_names(&pending.instance.executable_name, &pending.instance.launcher_exe_name) {
            self.pending_form_error = Some(e.clone());
            self.push_log("ERR", &e);
            return;
        }
        if let Err(e) = pending.instance.validate() {
            self.pending_form_error = Some(e.clone());
            self.push_log("ERR", &e);
            return;
        }
        let slug = self.active_local_repo_slug.clone();
        let repo_name = self.local_repos.iter().find(|r| r.slug == slug).map(|r| r.name.clone())
            .or_else(|| { let t = self.local_repo_name_input.text.trim().to_string(); (!t.is_empty()).then_some(t) })
            .unwrap_or_else(|| local_repo::DEFAULT_LOCAL_REPO_NAME.into());
        match local_repo::commit_pending_import(&self.app_root, &pending, &slug, &repo_name) {
            Ok(g) => {
                let custom_dir = instance::resolve_instance_root(&self.app_root, &g).join("custom");
                if let Some(ref cp) = self.pending_cover_src {
                    if let Err(e) = settings_service::validate_and_import_image(cp, &custom_dir, "cover", false) {
                        self.push_log("WARN", format!("Cover skipped: {e}"));
                    }
                }
                if let Some(ref ip) = self.pending_icon_src {
                    if let Err(e) = settings_service::validate_and_import_image(ip, &custom_dir, "icon", true) {
                        self.push_log("WARN", format!("Icon skipped: {e}"));
                    }
                }
                self.cancel_pending_import();
                self.instances = instance::load_all_instances(&self.app_root).unwrap_or_default();
                self.refresh_active_packs_cache();
                self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
                self.refresh_local_repos();
                self.force_reload_active_art();
                self.push_log("OK", format!("Saved '{}' into Local Library '{}'", g.display_name, g.source_repo));
                self.catalog_tab = CatalogTab::Installed;
                self.pool_filter = PoolFilter::Group(g.source_repo);
            }
            Err(e) => {
                self.pending_form_error = Some(e.clone());
                self.push_log("ERR", &e);
            }
        }
    }
    pub fn cancel_pending_import(&mut self) {
        self.pending_import = None;
        self.pending_name_input = TextEdit::new("");
        self.pending_server_input = TextEdit::new("");
        self.pending_exe_input = TextEdit::new("");
        self.pending_data_dir_input = TextEdit::new("");
        self.pending_scan_paths_input = TextEdit::new("");
        self.pending_sources_input = TextEdit::new("");
        self.pending_patcher_addon_input = TextEdit::new("");
        self.pending_source_lang_input = TextEdit::new("jp");
        self.pending_target_lang_input = TextEdit::new("th");
        self.pending_engine_input = TextEdit::new("generic");
        self.pending_driver_config_input = TextEdit::new("");
        self.pending_author_input = TextEdit::new("");
        self.pending_desc_input = TextEdit::new("");
        self.pending_game_key_input = TextEdit::new("");
        self.pending_local_probe_kind = "auto".into();
        self.pending_local_probe_path = TextEdit::new("");
        self.pending_local_probe_selector = TextEdit::new("");
        self.pending_remote_probe_kind = "offline".into();
        self.pending_remote_probe_url = TextEdit::new("");
        self.pending_remote_probe_selector = TextEdit::new("");
        self.pending_remote_probe_http.reset();
        self.pending_probe_status = None;
        self.pending_advanced_open = false;
        self.pending_driver = "file_override".into();
        self.pending_launch_mode = "game".into();
        self.pending_game_dir = None;
        self.pending_game_exe = None;
        self.pending_launcher_exe = None;
        self.pending_cover_src = None;
        self.pending_icon_src = None;
        self.pending_cover_preview = None;
        self.pending_icon_preview = None;
        self.pending_custom_addon_mode = false;
        self.pending_json_error = None;
        self.pending_form_error = None;
        self.sync_pending_form_to_json();
    }
    pub fn set_max_backup_versions(&mut self, n: usize) {
        self.settings.max_backup_versions = n.clamp(1, 5);
        self.save_settings_now();
        self.refresh_garbage_report();
        self.refresh_backup_history_count();
    }
    pub fn set_instance_max_backup_versions(&mut self, val: Option<usize>) {
        if self.busy { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        inst.max_backup_versions = val.map(|n| n.clamp(1, 5));
        if self.save_active_inst(inst) {
            self.refresh_garbage_report();
            self.refresh_backup_history_count();
        }
    }

    fn commit_catalog_source_url(&mut self, u: String) {
        let mut srcs = self.settings.effective_catalog_sources();
        if !srcs.iter().any(|x| x.eq_ignore_ascii_case(&u)) { srcs.push(u); }
        self.settings.catalog_sources = srcs; self.settings.catalog_source_url = None;
        self.catalog_refresh_gen = self.catalog_refresh_gen.wrapping_add(1);
        self.catalog_input = TextEdit::new(""); self.save_settings_now(); self.trigger(WorkerAction::RefreshCatalog);
    }
    pub fn add_catalog_source_url(&mut self) {
        let u = self.catalog_input.text.trim().to_string();
        if let Err(e) = security::validate_catalog_source_url(&u) { self.push_log("ERR", e); return; }
        self.commit_catalog_source_url(u);
    }
    pub fn start_install_catalog_recipe(&mut self, recipe: CatalogRecipeSummary) {
        if self.busy { return; }
        self.install_cancel.store(false, Ordering::SeqCst); self.trigger(WorkerAction::InstallCatalogRecipe(recipe));
    }
    pub fn start_update_catalog_instance(&mut self, id: String, recipe: CatalogRecipeSummary) {
        if self.busy { return; }
        self.install_cancel.store(false, Ordering::SeqCst); self.trigger(WorkerAction::UpdateCatalogInstance(id, recipe));
    }
    pub fn progress_for(&self, target: &str) -> Option<&progress::SurfaceProgress> {
        self.surface_progress.iter().find(|p| p.target.eq_ignore_ascii_case(target))
    }

    pub fn set_surface_progress(&mut self, sp: progress::SurfaceProgress) {
        self.surface_progress.retain(|p| !p.target.eq_ignore_ascii_case(&sp.target));
        self.surface_progress.push(sp);
    }

    pub fn cancel_active_install(&mut self) {
        self.install_cancel.store(true, Ordering::SeqCst);
        self.busy_label = "Canceling & cleaning up...".into();
        if let Some(ref tgt) = self.active_progress_target {
            if let Some(sp) = self.surface_progress.iter_mut().find(|p| p.target.eq_ignore_ascii_case(tgt)) {
                sp.tone = progress::ProgressTone::Warning;
                sp.label = self.busy_label.clone();
            }
        }
    }
    pub fn remove_catalog_source(&mut self, idx: usize) {
        let mut srcs = self.settings.effective_catalog_sources();
        if idx < srcs.len() { srcs.remove(idx); }
        self.settings.catalog_sources = srcs; self.settings.catalog_source_url = None;
        self.catalog_refresh_gen = self.catalog_refresh_gen.wrapping_add(1);
        self.save_settings_now(); self.trigger(WorkerAction::RefreshCatalog);
    }
    pub fn reset_app_settings(&mut self) {
        if self.busy { return; }
        match settings_service::reset_to_defaults(&self.app_root) {
            Ok(cfg) => {
                self.settings = cfg; self.i18n = crate::i18n::I18n::load(&self.app_root, None);
                self.catalog_refresh_gen = self.catalog_refresh_gen.wrapping_add(1);
                self.app_update_check_gen = self.app_update_check_gen.wrapping_add(1);
                settings_service::apply_window_corner_preference(self.settings.appearance.corner_radius);
                self.catalog_input = TextEdit::new(""); self.app_update_info = None; self.app_update_err = None; self.staged_app_update = None;
                self.app_bg_image = None; self.refresh_garbage_report();
                self.push_log("OK", "Reset app settings to defaults"); self.trigger(WorkerAction::RefreshCatalog);
            }
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn check_app_update_now(&mut self) { self.trigger(WorkerAction::CheckAppUpdate); }

    fn commit_instance_source_url(&mut self, url: String) {
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        if !inst.package_sources.contains(&url) { inst.package_sources.push(url); self.save_active_inst(inst); }
        self.registry_input = TextEdit::new(""); self.trigger(WorkerAction::RefreshInstanceSources);
    }
    pub fn add_instance_source_url(&mut self) {
        let url = self.registry_input.text.trim().to_string();
        if let Err(e) = security::validate_catalog_source_url(&url) { self.push_log("ERR", e); return; }
        self.commit_instance_source_url(url);
    }
    pub fn remove_instance_source(&mut self, idx: usize) {
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        if idx < inst.package_sources.len() { inst.package_sources.remove(idx); self.save_active_inst(inst); self.discover_entries.clear(); if !self.busy { self.trigger(WorkerAction::RefreshInstanceSources); } }
    }
    pub fn bind_package_to_game(&mut self, pack_id: &str, inst_idx: usize) {
        if self.busy { return; }
        let Some(game) = self.instances.get(inst_idx).cloned() else { return; };
        match package_store::bind_package_to_instance(&self.app_root, pack_id, &game) {
            Ok(pkg) => { self.packages = package_store::load_all_packages(&self.app_root); self.refresh_active_packs_cache(); self.push_log("OK", format!("Bound '{}' -> {}", pkg.name, game.display_name)); }
            Err(e) => self.push_log("ERR", &e),
        }
    }
    pub fn apply_dev_server(&mut self) {
        if self.busy || self.report.is_patched { return; }
        let srv = self.dev_server_input.text.trim().to_ascii_uppercase();
        if srv.is_empty() { self.push_log("ERR", "Server tag cannot be empty"); return; }
        if let Some(mut inst) = self.active_instance().cloned() {
            inst.server = srv.clone();
            if self.save_active_inst(inst) { self.dev_server_input = TextEdit::new(&srv); self.push_log("OK", format!("Updated server tag -> {srv}")); }
        }
    }
    pub fn sync_inst_version_probe_inputs(&mut self, inst: &GameInstance) {
        let (lk, lp, ls) = views_target::split_local_probe_rule(inst.local_version_probe.as_ref());
        let (rk, ru, rs) = views_target::split_remote_probe_rule(
            inst.remote_version_probe.as_ref(),
            inst.remote_version_url.as_deref(),
            inst.remote_version_json_path.as_deref(),
        );
        self.inst_lprobe_kind = lk;
        self.inst_lprobe_path = TextEdit::new(lp);
        self.inst_lprobe_selector = TextEdit::new(ls);
        self.inst_rprobe_kind = rk;
        self.inst_rprobe_url = TextEdit::new(ru);
        self.inst_rprobe_selector = TextEdit::new(rs);
        self.inst_rprobe_http.load_from_rule(inst.remote_version_probe.as_ref());
        self.inst_probe_test_status = None;
    }
    pub fn test_active_instance_version_probe(&mut self) {
        if self.busy { return; }
        let Some(mut draft) = self.active_instance().cloned() else { return; };
        draft.local_version_probe = views_target::build_local_probe_rule(
            &self.inst_lprobe_kind,
            &self.inst_lprobe_path.text,
            &self.inst_lprobe_selector.text,
        );
        draft.remote_version_probe = views_target::build_remote_probe_rule(
            &self.inst_rprobe_kind,
            &self.inst_rprobe_url.text,
            &self.inst_rprobe_selector.text,
            &self.inst_rprobe_http,
        );
        if !draft.has_remote_version_check() {
            draft.remote_version_url = None;
            draft.remote_version_json_path = None;
        }
        if let Err(e) = draft.validate() {
            self.inst_probe_test_status = Some((false, e.clone()));
            self.push_log("WARN", format!("Version probe test validation failed: {e}"));
            return;
        }
        // Silent 5s anti-monkey debounce on HTTP test requests (logged to Diagnostics only, zero UI nag)
        let is_http_remote = draft.has_remote_version_check()
            && !crate::services::version_probe::is_passive_client_log_probe(&draft);
        if is_http_remote {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            const TEST_DEBOUNCE_SECS: u64 = 5;
            if now >= self.inst_probe_last_test_at && now - self.inst_probe_last_test_at < TEST_DEBOUNCE_SECS {
                let left = TEST_DEBOUNCE_SECS - (now - self.inst_probe_last_test_at);
                self.push_log("INFO", format!("Probe test request skipped (debounce {left}s remaining)"));
                return;
            }
            self.inst_probe_last_test_at = now;
        }
        self.inst_probe_test_status = None;
        self.trigger_with_instance(
            WorkerAction::ProbeDraftVersion { instance: Box::new(draft), target: ProbeDraftTarget::InstanceSettings },
            None,
        );
    }
    pub fn save_active_instance_version_probe(&mut self) {
        if self.busy { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        inst.local_version_probe = views_target::build_local_probe_rule(
            &self.inst_lprobe_kind,
            &self.inst_lprobe_path.text,
            &self.inst_lprobe_selector.text,
        );
        inst.remote_version_probe = views_target::build_remote_probe_rule(
            &self.inst_rprobe_kind,
            &self.inst_rprobe_url.text,
            &self.inst_rprobe_selector.text,
            &self.inst_rprobe_http,
        );
        inst.custom_version_probe = true;
        inst.detected_remote_checked_at = None;
        inst.detected_remote_etag = None;
        inst.detected_remote_last_modified = None;
        inst.detected_remote_backoff_until = None;
        inst.detected_remote_status = None;
        if !inst.has_remote_version_check() {
            inst.remote_version_url = None;
            inst.remote_version_json_path = None;
            inst.detected_remote_version = None;
            inst.detected_remote_build_time = None;
        }
        if let Err(e) = inst.validate() {
            self.push_log("ERR", format!("Invalid version probe config: {e}"));
            return;
        }
        if self.save_active_inst(inst.clone()) {
            self.sync_inst_version_probe_inputs(&inst);
            self.push_log("OK", "Saved game version probe configuration");
            self.trigger(WorkerAction::CheckInstanceVersion);
        }
    }
    pub fn reset_active_instance_version_probe(&mut self) {
        if self.busy { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        inst.custom_version_probe = false;
        inst.local_version_probe = None;
        inst.remote_version_probe = None;
        inst.remote_version_url = None;
        inst.remote_version_json_path = None;
        let _ = worker::clear_detected_remote_state(&mut inst);
        if self.save_active_inst(inst.clone()) {
            self.sync_inst_version_probe_inputs(&inst);
            self.push_log("OK", "Reset game version probe to Auto / Local-only");
            self.trigger(WorkerAction::CheckInstanceVersion);
        }
    }
    pub fn select_game_pack(&mut self, pack_id: String, lang_code: String) {
        if self.busy || self.report.game_running || self.report.launcher_running { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        if inst.active_pack_id.as_deref().is_some_and(|cur| cur.eq_ignore_ascii_case(&pack_id)) {
            if !self.report.is_patched && self.report.game_dir.is_some() {
                self.wiz_focus_step = Some(3);
            }
            return;
        }
        if self.report.is_patched {
            if !self.report.can_restore || self.report.stale_backup_mismatch || self.report.health == HealthLevel::UpdateDetected {
                self.push_log("WARN", "Cannot switch pack while backup/update state requires restore first");
                return;
            }
            let opts = package_store::packs_for_game(&self.app_root, &inst, &self.packages);
            let Some(opt) = opts.into_iter().find(|o| o.pack_id.eq_ignore_ascii_case(&pack_id)) else { return; };
            if !opt.ready_to_patch {
                self.push_log("WARN", format!("Package '{}' is not ready to patch", opt.label));
                return;
            }
            let live_ver = self.report.live_base_version.trim();
            let is_binary_overlay = opt.override_abs.is_some() && opt.master_abs.is_none();
            let addon_convert = inst
                .is_addon_driver()
                .then(|| inst.patcher_addon.as_deref().map(str::trim).filter(|s| !s.is_empty()))
                .flatten()
                .map(|aid| (aid.to_string(), self.installed_addons.iter().any(|a| a.id.eq_ignore_ascii_case(aid))));
            let can_force_cross_build = !is_binary_overlay && opt.master_abs.is_some() && inst.is_addon_driver();
            if !inst.is_file_override()
                && !matches!(live_ver, "" | "-" | "?" | "..." | "generic" | "override" | "addon")
                && !opt.supports_game_build(live_ver)
            {
                if can_force_cross_build || (is_binary_overlay && addon_convert.is_some()) {
                    let is_pack_older = launcher_service::is_remote_newer(live_ver, opt.target_game_version.trim());
                    self.request_confirm(ConfirmAction::PatchBuildMismatch {
                        pack_name: opt.label,
                        pack_build: opt.target_game_version,
                        game_build: live_ver.to_string(),
                        is_pack_older,
                        is_binary_overlay,
                        switch_pack: Some((pack_id, lang_code)),
                        convert_via_addon: if is_binary_overlay { addon_convert } else { None },
                    });
                    return;
                }
                self.push_log("WARN", format!(
                    "Blocked switch to overlay pack '{}' (Build {} != Live Build {}).",
                    opt.label, opt.target_game_version, live_ver
                ));
                return;
            }
            self.request_confirm(ConfirmAction::SwitchLanguagePack {
                pack_id,
                lang_code,
                pack_name: opt.label,
            });
            return;
        }
        inst.active_pack_id = Some(pack_id); inst.active_lang = Some(lang_code);
        let src_lang = inst.source_lang.clone();
        let mpath = package_store::resolve_selected_pack(&self.app_root, &inst, &self.packages).and_then(|p| p.master_abs);
        if self.save_active_inst(inst) {
            self.master_stats = mpath.and_then(|p| game_assets::read_master_stats_for_lang(&p, Some(&src_lang)).ok());
            if self.report.game_dir.is_some() {
                self.wiz_focus_step = Some(3);
            }
        }
    }
    pub fn sync_inspect_active_now(&mut self) {
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        let inst_root = instance::resolve_instance_root(&self.app_root, &inst);
        let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
        self.dev_server_input = TextEdit::new(inst.effective_server());
        self.sync_inst_version_probe_inputs(&inst);
        let probed = worker::probe_instance_live(&self.app_root, &inst);
        if let Some(ref p) = probed {
            let _ = worker::apply_probe_to_instance(&mut inst, p);
        }
        let remote = if crate::services::version_probe::is_passive_client_log_probe(&inst) {
            let gd = inst.saved_game_dir().filter(|p| inst.resolve_data_dir(p).is_ok());
            crate::services::version_probe::probe_remote_game_version_with_context(&inst, gd.as_deref(), probed.as_ref())
        } else {
            None
        };
        if let Some(cur) = self.instances.get_mut(self.active_idx) {
            cur.detected_game_version = inst.detected_game_version.clone();
            cur.detected_stream_version = inst.detected_stream_version.clone();
            cur.detected_client_version = inst.detected_client_version.clone();
            cur.detected_local_source = inst.detected_local_source.clone();
            if let Some(ref r) = remote {
                cur.detected_remote_version = Some(r.version.clone());
            }
        }
        self.report = launcher_service::inspect_game_state_with_probes(
            &inst,
            inst.saved_game_dir().as_deref(),
            inst.saved_launcher_exe().as_deref(),
            &bdir,
            probed.as_ref(),
            remote.as_ref(),
            &mut |_, _| {},
        );
        self.backup_manifest = backup_service::load_manifest(&bdir).ok();
        let mpath = package_store::resolve_selected_pack(&self.app_root, &inst, &self.packages).and_then(|p| p.master_abs)
            .unwrap_or_else(|| instance::resolve_app_path(&inst_root, &inst.effective_language_spec(None).1));
        self.master_stats = game_assets::read_master_stats_for_lang(&mpath, Some(&inst.source_lang)).ok();
        self.font_sizes = worker::collect_font_sizes(&inst_root, &inst);
        self.pack_sha_status = instance_service::verify_pack_manifest(&inst_root).ok();
        self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
        self.refresh_garbage_report(); self.busy = false; self.progress = 1.0; self.busy_label = self.report.headline.clone();
    }
    pub fn save_settings_now(&mut self) { if let Err(e) = settings_service::save_settings(&self.app_root, &self.settings) { self.push_log("ERR", format!("Save settings failed: {e}")); } }
    pub fn toggle_check_app_update(&mut self) { self.settings.check_app_update_on_start = !self.settings.check_app_update_on_start; self.save_settings_now(); }
    pub fn toggle_check_inst_update(&mut self) { self.settings.check_instance_update_on_start = !self.settings.check_instance_update_on_start; self.save_settings_now(); }
    pub fn toggle_check_pack_update(&mut self) { self.settings.check_pack_update_on_start = !self.settings.check_pack_update_on_start; self.save_settings_now(); }
    pub fn toggle_auto_update_instance(&mut self) { self.settings.auto_update_instance_on_open = !self.settings.auto_update_instance_on_open; self.save_settings_now(); }
    pub fn toggle_auto_update_on_play(&mut self) { self.settings.auto_update_and_patch_on_play = !self.settings.auto_update_and_patch_on_play; self.save_settings_now(); }
    pub fn toggle_overview_wizard(&mut self) { self.settings.show_overview_wizard = !self.settings.show_overview_wizard; self.save_settings_now(); }
    pub fn set_update_channel(&mut self, ch: &str) {
        let next = if ch.eq_ignore_ascii_case("alpha") { "alpha" } else { "stable" };
        if self.settings.update_channel.eq_ignore_ascii_case(next) { return; }
        self.settings.update_channel = next.into();
        self.app_update_check_gen = self.app_update_check_gen.wrapping_add(1);
        self.app_update_info = None;
        self.staged_app_update = None;
        self.save_settings_now();
        self.push_log("INFO", format!("Switched update channel to {next}"));
        if !self.busy {
            self.check_app_update_now();
        }
    }
    pub fn request_confirm(&mut self, action: ConfirmAction) {
        if self.busy { return; }
        match &action {
            ConfirmAction::InstallAddon(a) => {
                if addon_service::any_addon_or_io_busy() || addon_service::is_addon_busy(&a.id) {
                    return;
                }
            }
            ConfirmAction::UninstallAddon { id, .. }
                if addon_service::any_addon_or_io_busy() || addon_service::is_addon_busy(id) =>
            {
                return;
            }
            _ => {}
        }
        self.confirm_modal = Some(action);
    }
    pub fn cancel_confirm_modal(&mut self) {
        self.confirm_modal = None;
    }
    pub fn accept_confirm_modal(&mut self) {
        let Some(act) = self.confirm_modal.take() else { return; };
        if self.busy { return; }
        match act {
            ConfirmAction::DeleteInstance { id, .. } => self.delete_instance_by_id(&id),
            ConfirmAction::DeletePackage { pack_id, .. } => self.delete_package_by_id(&pack_id),
            ConfirmAction::RestoreOriginal => self.trigger(WorkerAction::RestoreOriginal),
            ConfirmAction::CleanBackup | ConfirmAction::DiscardStaleBackup { .. } => self.trigger(WorkerAction::CleanBackup),
            ConfirmAction::CleanLegacyBackup => self.trigger(WorkerAction::CleanGarbage(true)),
            ConfirmAction::ResetCustomizations => self.trigger(WorkerAction::ResetCustomizations),
            ConfirmAction::ResetAppSettings => self.reset_app_settings(),
            ConfirmAction::RemoveCatalogSource { idx, .. } => self.remove_catalog_source(idx),
            ConfirmAction::RemoveInstanceSource { idx, .. } => self.remove_instance_source(idx),
            ConfirmAction::RemoveAddonSource { idx, .. } => self.remove_addon_source(idx),
            ConfirmAction::InstallAddon(a) => self.trigger(WorkerAction::InstallAddon(a)),
            ConfirmAction::UninstallAddon { id, .. } => self.uninstall_addon_by_id(&id),
            ConfirmAction::PatchBuildMismatch { is_binary_overlay, switch_pack, convert_via_addon, .. } => {
                if is_binary_overlay && convert_via_addon.is_none() {
                    return;
                }
                let force_convert = is_binary_overlay && convert_via_addon.is_some();
                if let Some((pack_id, lang_code)) = switch_pack {
                    self.trigger(WorkerAction::SwitchLanguagePack { pack_id, lang_code, force_addon_convert: force_convert });
                } else if force_convert {
                    self.trigger(WorkerAction::ApplyPatchForceAddon);
                } else {
                    self.trigger(WorkerAction::ApplyPatch);
                }
            }
            ConfirmAction::SwitchLanguagePack { pack_id, lang_code, .. } => self.trigger(WorkerAction::SwitchLanguagePack { pack_id, lang_code, force_addon_convert: false }),
            ConfirmAction::ChangeStorageDir(new_dir) => self.trigger(WorkerAction::ApplyStorageDir(new_dir)),
            ConfirmAction::ResetStorageDir => self.trigger(WorkerAction::ResetStorageDir),
            ConfirmAction::WipeAllAppData { blockers } => {
                if blockers.is_empty() {
                    self.trigger(WorkerAction::WipeAllAppData);
                }
            }
        }
    }
    pub fn request_wipe_all_data(&mut self) {
        let mut blockers = Vec::new();
        if self.busy {
            blockers.push("A background task is currently running".into());
        }
        blockers.extend(settings_service::check_wipe_all_data_blockers(&self.app_root));
        self.confirm_modal = Some(ConfirmAction::WipeAllAppData { blockers });
    }
    pub fn request_apply_patch(&mut self) {
        if self.busy || self.report.game_running || self.report.launcher_running || !self.report.can_apply_patch { return; }
        if let Some(inst) = self.active_instance() {
            if let Some(pack) = package_store::resolve_selected_pack(&self.app_root, inst, &self.packages) {
                let live_ver = self.report.live_base_version.trim();
                if !pack.supports_game_build(live_ver) {
                    let is_pack_older = launcher_service::is_remote_newer(live_ver, pack.target_game_version.trim());
                    let is_binary_overlay = pack.override_abs.is_some() && pack.master_abs.is_none();
                    let convert_via_addon = if is_binary_overlay && inst.is_addon_driver() {
                        inst.patcher_addon
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|aid| (aid.to_string(), self.installed_addons.iter().any(|a| a.id.eq_ignore_ascii_case(aid))))
                    } else {
                        None
                    };
                    self.confirm_modal = Some(ConfirmAction::PatchBuildMismatch {
                        pack_name: pack.label,
                        pack_build: pack.target_game_version,
                        game_build: live_ver.to_string(),
                        is_pack_older,
                        is_binary_overlay,
                        switch_pack: None,
                        convert_via_addon,
                    });
                    return;
                }
            }
        }
        self.trigger(WorkerAction::ApplyPatch);
    }

    pub fn delete_instance_by_id(&mut self, id: &str) {
        if self.busy { return; }
        match instance_service::delete_instance_checked(&self.app_root, id) {
            Ok(removed_pkgs) => {
                self.instances = instance::load_all_instances(&self.app_root).unwrap_or_default();
                self.packages = package_store::load_all_packages(&self.app_root);
                self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances); self.active_idx = 0;
                self.refresh_active_packs_cache();
                if self.tool_instance_idx >= self.instances.len() { self.tool_instance_idx = 0; }
                if matches!(self.route, Route::Instance { .. }) { self.route = Route::Home; }
                let msg = if removed_pkgs > 0 {
                    format!("Removed instance '{id}' and {removed_pkgs} bound language pack(s)")
                } else {
                    format!("Removed instance '{id}'")
                };
                let mut sp = progress::SurfaceProgress::start("global", progress::ProgressTone::Reverse, msg.clone());
                sp.queue_finish(progress::ProgressTone::Success, msg.clone(), 1000);
                self.set_surface_progress(sp);
                self.push_log("OK", msg);
            }
            Err(e) => {
                let mut sp = progress::SurfaceProgress::start(format!("inst:{id}"), progress::ProgressTone::Error, e.clone());
                sp.transition_hold(progress::ProgressTone::Error, e.clone(), 2800);
                self.set_surface_progress(sp);
                self.push_log("ERR", &e);
            }
        }
    }
    pub fn delete_package_by_id(&mut self, pack_id: &str) {
        if self.busy { return; }
        if self.report.is_patched {
            let active_pack_id = self.active_instance()
                .and_then(|cur| package_store::resolve_selected_pack(&self.app_root, cur, &self.packages))
                .map(|p| p.pack_id);
            if active_pack_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(pack_id)) {
                let msg = "Restore original files before removing the currently active patched pack.".to_string();
                let mut sp = progress::SurfaceProgress::start(format!("pack-rm:{pack_id}"), progress::ProgressTone::Warning, msg.clone());
                sp.transition_hold(progress::ProgressTone::Warning, msg.clone(), 2800);
                self.set_surface_progress(sp);
                self.push_log("WARN", &msg);
                return;
            }
        }
        match package_store::delete_package(&self.app_root, pack_id) {
            Ok(()) => {
                self.packages = package_store::load_all_packages(&self.app_root);
                self.refresh_active_packs_cache();
                let msg = format!("Removed package '{pack_id}'");
                let mut sp = progress::SurfaceProgress::start("bottom", progress::ProgressTone::Reverse, msg.clone());
                sp.queue_finish(progress::ProgressTone::Success, msg.clone(), 1000);
                self.set_surface_progress(sp);
                self.push_log("OK", msg);
            }
            Err(e) => {
                let mut sp = progress::SurfaceProgress::start(format!("pack-rm:{pack_id}"), progress::ProgressTone::Error, e.clone());
                sp.transition_hold(progress::ProgressTone::Error, e.clone(), 2800);
                self.set_surface_progress(sp);
                self.push_log("ERR", &e);
            }
        }
    }
    pub fn reset_instance_paths(&mut self) {
        if self.busy { return; }
        self.trigger(WorkerAction::AutoScanPaths);
    }
    pub fn clear_instance_game_dir(&mut self) {
        if self.busy || self.report.is_patched { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        inst.game_dir = None;
        inst.game_exe = None;
        inst.launcher_exe = None;
        if self.save_active_inst(inst) {
            if let Some(cur) = self.active_instance().cloned() {
                self.report = silent::fast_local_report(&self.app_root, &cur);
            }
            self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
            self.push_log("INFO", "Cleared game folder and executable paths");
        }
    }
    pub fn clear_instance_game_exe(&mut self) {
        if self.busy { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        // Empty string marks explicit user clear so rescan does not silently re-derive game_dir/executable_name.
        inst.game_exe = Some(String::new());
        if self.save_active_inst(inst) {
            if let Some(cur) = self.active_instance().cloned() {
                self.report = silent::fast_local_report(&self.app_root, &cur);
            }
            self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
            self.push_log("INFO", "Cleared game executable path");
        }
    }
    pub fn clear_instance_launcher_exe(&mut self) {
        if self.busy { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        inst.launcher_exe = Some(String::new());
        if self.save_active_inst(inst) {
            if let Some(cur) = self.active_instance().cloned() {
                self.report = silent::fast_local_report(&self.app_root, &cur);
            }
            self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
            self.push_log("INFO", "Cleared official launcher executable path");
        }
    }
    pub fn set_instance_launch_mode(&mut self, mode: &str) {
        if self.busy { return; }
        let Some(mut inst) = self.active_instance().cloned() else { return; };
        inst.launch_mode = if mode.eq_ignore_ascii_case("game") { "game".into() } else { "launcher".into() };
        if self.save_active_inst(inst) {
            if let Some(cur) = self.active_instance() { self.report = silent::fast_local_report(&self.app_root, cur); }
        }
    }
    pub fn reload_instances(&mut self) {
        if self.busy { return; }
        if let Ok(all) = instance::load_all_instances(&self.app_root) {
            self.instances = all; self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
            if self.active_idx >= self.instances.len() { self.active_idx = 0; }
        }
        self.packages = package_store::load_all_packages(&self.app_root);
        self.refresh_active_packs_cache();
        self.installed_addons = addon_service::load_installed_addons(&self.app_root);
        self.refresh_garbage_report();
    }
    fn open_dir_checked(&mut self, dir: &Path, create: bool) {
        if create { let _ = fs::create_dir_all(dir); }
        if let Err(e) = settings_service::open_folder_in_explorer(dir) { self.push_log("ERR", &e); }
    }
    pub fn open_instance_folder(&mut self) { if let Some(cur) = self.active_instance() { let d = instance::resolve_instance_root(&self.app_root, cur); self.open_dir_checked(&d, true); } }
    pub fn open_active_game_folder(&mut self) { if let Some(d) = self.report.game_dir.clone() { self.open_dir_checked(&d, false); } }
    pub fn open_tool_instance_folder(&mut self) { if let Some(cur) = self.effective_tool_instance() { let d = addon_service::ensure_workspace_dir(&self.app_root, &cur).unwrap_or_else(|_| instance::resolve_instance_root(&self.app_root, &cur)); self.open_dir_checked(&d, true); } }
    pub fn open_backup_folder(&mut self) { if let Some(cur) = self.active_instance() { let d = instance::resolve_app_path(&instance::resolve_instance_root(&self.app_root, cur), &cur.backup_dir); self.open_dir_checked(&d, true); } }
    pub fn open_data_root(&mut self) { let d = self.app_root.clone(); self.open_dir_checked(&d, true); }
    pub fn open_instances_root(&mut self) { self.open_dir_checked(&self.app_root.join(instance::DEFAULT_INSTANCES_DIR), true); }
    pub fn open_packages_root(&mut self) { self.open_dir_checked(&package_store::packages_root(&self.app_root), true); }
    pub fn open_addons_root(&mut self) { self.open_dir_checked(&addon_service::addons_root(&self.app_root), true); }
    pub fn open_log_folder(&mut self) { let d = self.settings.effective_log_dir(&self.app_root); self.open_dir_checked(&d, true); }

    pub fn switch_active_storage_root(&mut self, new_root: PathBuf) {
        self.app_root = new_root;
        self.settings = settings_service::load_settings(&self.app_root);
        self.i18n = crate::i18n::I18n::load(&self.app_root, self.settings.ui_locale.as_deref());
        self.instances = instance::load_all_instances(&self.app_root).unwrap_or_default();
        self.packages = package_store::load_all_packages(&self.app_root);
        self.refresh_active_packs_cache();
        self.installed_addons = addon_service::load_installed_addons(&self.app_root);
        self.local_repos = local_repo::list_local_repos(&self.app_root);
        self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
        let (cats, _) = catalog_service::load_local_catalog_from_sources(&self.app_root, &self.settings.effective_catalog_sources());
        self.catalog_recipes = cats;
        self.catalog_refresh_gen = self.catalog_refresh_gen.wrapping_add(1);
        self.app_update_check_gen = self.app_update_check_gen.wrapping_add(1);
        self.active_idx = 0;
        self.refresh_active_packs_cache();
        self.tool_instance_idx = 0;
        self.instance_covers.clear();
        self.instance_icons.clear();
        self.catalog_icons.clear();
        self.pack_icons.clear();
        self.addon_covers.clear();
        self.addon_icons.clear();
        self.shared_images.clear();
        self.app_bg_image = None;
        self.reload_images(None);
        self.refresh_garbage_report();
    }

    /// Applies immediate UI locks whenever either Game or Official Launcher is detected running.
    fn apply_live_process_lock(&mut self, game_running: bool, launcher_running: bool) {
        self.report.game_running = game_running;
        self.report.launcher_running = launcher_running;
        if game_running || launcher_running {
            self.report.can_launch_safely = false;
            self.report.can_apply_patch = false;
            self.report.can_restore = false;
            let (tracked_game, tracked_launcher) = self.active_instance()
                .map(|i| (i.tracked_game_exe_name(), i.tracked_launcher_exe_name()))
                .unwrap_or_else(|| ("Game".into(), "Launcher".into()));
            self.report.warnings.retain(|w| !w.contains("is running. Close the game") && !w.contains("is open. Close the Official Launcher"));
            if let Some(chk) = self.report.checks.iter_mut().find(|c| c.title == "Process Guard") {
                chk.status = launcher_service::CheckStatus::Pass;
                chk.detail = if game_running { format!("{tracked_game} is running (actions paused)") } else { format!("{tracked_launcher} is open (actions paused)") };
            }
        }
    }

    /// Invalidates any active Process-Exit Watcher (called when switching to a different Instance).
    pub fn stop_session_watcher(&mut self) {
        self.session_watch_gen.fetch_add(1, Ordering::SeqCst);
        self.session_watch_active.store(false, Ordering::SeqCst);
        self.session_watch_instance_id = None;
        self.session_rx = None;
    }

    /// Spawns at most one lightweight Process-Exit Watcher for the active Instance (0% CPU once closed).
    pub fn ensure_session_watcher(&mut self, expect_startup: bool) {
        let id = self.active_instance().map(|i| i.id.clone());
        self.ensure_session_watcher_for(id.as_deref(), expect_startup);
    }

    pub fn ensure_session_watcher_for(&mut self, target_id: Option<&str>, expect_startup: bool) {
        let Some(inst) = target_id
            .and_then(|id| self.instances.iter().find(|g| g.id.eq_ignore_ascii_case(id)).cloned())
            .or_else(|| self.active_instance().cloned())
        else { return; };
        if self.session_watch_active.swap(true, Ordering::SeqCst) { return; }
        let gen = self.session_watch_gen.fetch_add(1, Ordering::SeqCst) + 1;
        self.session_watch_instance_id = Some(inst.id.clone());
        let gdir = inst.saved_game_dir();
        let game_exe_path = inst.resolve_game_exe(gdir.as_deref());
        let launcher_exe_path = inst.saved_launcher_exe();
        let (tx, rx) = mpsc::channel();
        self.session_rx = Some(rx);
        silent::spawn_process_exit_watcher(
            gen,
            self.session_watch_gen.clone(),
            inst.tracked_game_exe_name(),
            game_exe_path,
            inst.tracked_launcher_exe_name(),
            launcher_exe_path,
            expect_startup,
            self.session_watch_active.clone(),
            self.waker.clone(),
            tx,
        );
    }

    /// Fast Window-Focus / Process-Exit live refresh:
    /// 1. Checks BOTH Game & Official Launcher via native Win32 Toolhelp32 (<0.4ms).
    /// 2. If either is active -> locks Play/Patch/Restore/Refresh live, spawns exit watcher, does NOT touch game files.
    /// 3. If BOTH are closed -> refreshes build/manifest/backup state (<5ms) and trims Working Set RAM.
    pub fn refresh_active_instance_if_closed(&mut self) -> bool {
        if self.busy { return false; }
        let Some(inst) = self.active_instance().cloned() else { return false; };
        let gdir = inst.saved_game_dir();
        let game_exe = inst.resolve_game_exe(gdir.as_deref());
        let launcher_exe = inst.saved_launcher_exe();
        let game_running = backup_service::is_process_running_for_path(&inst.tracked_game_exe_name(), game_exe.as_deref()).unwrap_or(false);
        let launcher_running = backup_service::is_process_running_for_path(&inst.tracked_launcher_exe_name(), launcher_exe.as_deref()).unwrap_or(false);
        if game_running || launcher_running {
            let changed = self.report.game_running != game_running || self.report.launcher_running != launcher_running
                || self.report.can_launch_safely || self.report.can_apply_patch || self.report.can_restore;
            self.apply_live_process_lock(game_running, launcher_running);
            self.ensure_session_watcher(false);
            return changed;
        }
        let prev_ver = self.report.live_base_version.clone();
        let prev_active = self.report.game_running || self.report.launcher_running;
        let inst_root = instance::resolve_instance_root(&self.app_root, &inst);
        let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
        self.report = silent::fast_local_report(&self.app_root, &inst);
        self.backup_manifest = backup_service::load_manifest(&bdir).ok();
        let mpath = package_store::resolve_selected_pack(&self.app_root, &inst, &self.packages).and_then(|p| p.master_abs)
            .unwrap_or_else(|| instance::resolve_app_path(&inst_root, &inst.effective_language_spec(None).1));
        self.master_stats = game_assets::read_master_stats_for_lang(&mpath, Some(&inst.source_lang)).ok();
        self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
        if prev_ver != self.report.live_base_version && self.report.live_base_version != "-" {
            self.push_log("INFO", format!("Live refresh detected game build {} -> {}", prev_ver, self.report.live_base_version));
        } else if prev_active {
            self.push_log("INFO", "Game and Official Launcher closed — status refreshed");
        }
        if inst.saved_game_dir().is_some() {
            silent::spawn_silent_local_probe(self.app_root.clone(), vec![inst.id.clone()], self.waker.clone(), self.silent_tx.clone());
        }
        settings_service::trim_working_set_memory();
        true
    }

    /// Manual Refresh button handler: enforces process guard first (<0.4ms); scans only when BOTH game & launcher are closed.
    pub fn request_manual_refresh(&mut self) {
        if self.busy { return; }
        if let Some(inst) = self.active_instance().cloned() {
            let gdir = inst.saved_game_dir();
            let game_exe = inst.resolve_game_exe(gdir.as_deref());
            let launcher_exe = inst.saved_launcher_exe();
            let game_running = backup_service::is_process_running_for_path(&inst.tracked_game_exe_name(), game_exe.as_deref()).unwrap_or(false);
            let launcher_running = backup_service::is_process_running_for_path(&inst.tracked_launcher_exe_name(), launcher_exe.as_deref()).unwrap_or(false);
            if game_running || launcher_running {
                self.apply_live_process_lock(game_running, launcher_running);
                self.ensure_session_watcher(false);
                self.push_log("WARN", "Refresh paused while Game or Official Launcher is open — will auto-refresh once closed");
                return;
            }
        }
        self.trigger(WorkerAction::Rescan);
    }

    pub fn trigger(&mut self, action: WorkerAction) {
        let target = self.active_instance().cloned();
        self.trigger_with_instance(action, target);
    }

    pub fn trigger_for_tool(&mut self, action: WorkerAction) {
        self.save_current_tool_inputs();
        let target = self.effective_tool_instance();
        self.trigger_with_instance(action, target);
    }

    pub fn trigger_for_tool_unbound(&mut self, action: WorkerAction) {
        self.save_current_tool_inputs();
        self.trigger_with_instance(action, None);
    }

    fn trigger_with_instance(&mut self, action: WorkerAction, target_inst: Option<GameInstance>) {
        if self.busy { return; }
        match &action {
            WorkerAction::RefreshCatalog
            | WorkerAction::AddCatalogLocalSource
            | WorkerAction::UpdateAllCatalogInstances(_) => {
                self.catalog_refresh_gen = self.catalog_refresh_gen.wrapping_add(1);
            }
            WorkerAction::CheckAppUpdate => {
                self.app_update_check_gen = self.app_update_check_gen.wrapping_add(1);
            }
            _ => {}
        }
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        self.busy = true; self.progress = 0.08;
        self.busy_label = match &action {
            WorkerAction::Rescan => "Scanning game files...",
            WorkerAction::CheckInstanceVersion => "Checking game version...",
            WorkerAction::AutoScanPaths => "Auto-scanning drives & registry...",
            WorkerAction::LaunchOfficial => "Checking game files...",
            WorkerAction::ApplyPatch => "Backing up & applying language patch...",
            WorkerAction::ApplyPatchForceAddon => "Converting overlay & applying language patch...",
            WorkerAction::SwitchLanguagePack { .. } => "Restoring original & switching language pack...",
            WorkerAction::RestoreOriginal | WorkerAction::RestoreAndLaunch => "Restoring original files...",
            WorkerAction::RefreshCatalog | WorkerAction::AddCatalogLocalSource => "Loading Instance Catalog...",
            WorkerAction::InstallCatalogRecipe(_) | WorkerAction::UpdateCatalogInstance(_, _) => "Updating Instance...",
            WorkerAction::ExportGitHubCatalog(_) => "Exporting GitHub Catalog...",
            WorkerAction::CheckAppUpdate => "Checking app updates...",
            WorkerAction::RefreshInstanceSources => "Checking package sources...",
            WorkerAction::VerifyBackup | WorkerAction::CleanBackup | WorkerAction::CleanGarbage(_) => "Cleaning & verifying storage...",
            WorkerAction::ImportPack | WorkerAction::InstallRegistryChannel(_) => "Installing language package...",
            WorkerAction::RefreshAddonSources | WorkerAction::AddAddonLocalSource => "Checking add-on sources...",
            WorkerAction::InstallAddon(_) | WorkerAction::UpdateAllAddons(_) | WorkerAction::ImportLocalAddonZip => "Installing add-on (.imugi-addon.zip)...",
            WorkerAction::RunAddonAction { .. } => "Running add-on action...",
            WorkerAction::RunGameUpdateFlow { .. } => "Running Game Update Flow (Extract -> Migrate)...",
            WorkerAction::RunMergeAndAudit { .. } => "Merging delta & running QA audit...",
            WorkerAction::RunQaAudit { .. } => "Running QA audit...",
            WorkerAction::SaveQaFixesAndReaudit { reaudit: true, .. } => "Saving QA fixes & re-auditing...",
            WorkerAction::SaveQaFixesAndReaudit { reaudit: false, .. } => "Saving QA fixes...",
            WorkerAction::RunWorkspaceDryRun { .. } => "Running patch dry run...",
            WorkerAction::RunWorkspaceTestPatch { .. } => "Applying workspace test-patch...",
            WorkerAction::RestoreWorkspaceTestPatch => "Restoring original files from backup...",
            WorkerAction::BuildStandaloneOverlayPack { .. } => "Building Standalone Overlay Pack...",
            WorkerAction::ProbeDraftVersion { .. } => "Probing game version...",
            _ => "Working...",
        }.into();
        let scope = match (&self.route, &action) {
            (Route::ToolWorkspace { addon_idx, .. }, _) => self.installed_addons.get(*addon_idx)
                .map(|a| format!("tool:{}", a.id)).unwrap_or_else(|| "__global__".into()),
            (_, WorkerAction::RunAddonAction { addon_id, .. })
            | (_, WorkerAction::RunGameUpdateFlow { addon_id })
            | (_, WorkerAction::RunMergeAndAudit { addon_id })
            | (_, WorkerAction::RunQaAudit { addon_id })
            | (_, WorkerAction::SaveQaFixesAndReaudit { addon_id, .. })
            | (_, WorkerAction::RunWorkspaceDryRun { addon_id })
            | (_, WorkerAction::RunWorkspaceTestPatch { addon_id })
            | (_, WorkerAction::BuildStandaloneOverlayPack { addon_id }) => format!("tool:{addon_id}"),
            _ => target_inst.as_ref().map(|i| i.id.clone()).unwrap_or_else(|| self.current_log_scope()),
        };
        self.active_worker_log_scope = scope.clone();
        self.push_log_for(&scope, "TASK", self.busy_label.clone());
        let logs_snapshot = self.logs_for_scope(&scope).to_vec();
        let export_name = self.scoped_log_filename(&scope);
        let (tgt, tone) = match &action {
            WorkerAction::RunGameUpdateFlow { .. } => ("tool-act:game-update-flow".into(), progress::ProgressTone::Running),
            WorkerAction::RunMergeAndAudit { .. } => ("tool-act:merge-audit".into(), progress::ProgressTone::Running),
            WorkerAction::RunQaAudit { .. } | WorkerAction::SaveQaFixesAndReaudit { .. } => ("tool-act:qa-audit".into(), progress::ProgressTone::Running),
            WorkerAction::RunWorkspaceDryRun { .. } => ("tool-act:dry-run".into(), progress::ProgressTone::Running),
            WorkerAction::RunWorkspaceTestPatch { .. } => ("tool-act:test-patch".into(), progress::ProgressTone::Running),
            WorkerAction::RestoreWorkspaceTestPatch => ("tool-act:test-patch".into(), progress::ProgressTone::Reverse),
            WorkerAction::BuildStandaloneOverlayPack { .. } => ("tool-act:build-overlay-pack".into(), progress::ProgressTone::Running),
            _ => progress::classify_action(&action),
        };
        let is_picker = matches!(action, WorkerAction::BuildStandaloneOverlayPack { .. })
            || progress::is_picker_dialog_action(&action);
        // Never mount a crawling progress bar while waiting for a native OS file/folder picker dialog;
        // mount lazily only if real work emits Progress or after selection completes.
        if !is_picker {
            self.set_surface_progress(progress::SurfaceProgress::start(tgt.clone(), tone, self.busy_label.clone()));
        }
        self.active_progress_target = Some(tgt);
        self.rx = Some(rx);
        worker::spawn_worker(action, target_inst, self.app_root.clone(), self.settings.clone(), self.catalog_recipes.clone(), logs_snapshot, export_name, self.install_cancel.clone(), self.waker.clone(), tx);
    }

    pub fn poll_worker_with_tx(&mut self, tx: &mut Tx) -> bool {
        let changed = self.poll_worker();
        let now = std::time::Instant::now();
        if let Some(delay) = self.surface_progress.iter().filter_map(|p| p.next_wake_delay(now)).min() {
            tx.wake_after(delay);
        }
        changed
    }

    pub fn poll_worker(&mut self) -> bool {
        let (mut changed, mut finished, mut should_exit) = (false, false, false);
        let mut start_watch_after: Option<Option<String>> = None;
        let now = std::time::Instant::now();
        for sp in &mut self.surface_progress {
            if sp.tick(now) { changed = true; }
        }
        let before = self.surface_progress.len();
        self.surface_progress.retain(|p| !p.is_expired(now));
        if self.surface_progress.len() != before { changed = true; }

        // 1. Drain lightweight Process-Exit Watcher notifications (generation-guarded against instance switches)
        let cur_gen = self.session_watch_gen.load(Ordering::SeqCst);
        let mut sess_msgs = Vec::new();
        if let Some(ref srx) = self.session_rx { while let Ok(m) = srx.try_recv() { sess_msgs.push(m); } }
        for sm in sess_msgs {
            match sm {
                silent::SessionMsg::State { gen, game_running, launcher_running } if gen == cur_gen => {
                    if let Some(ref wid) = self.session_watch_instance_id {
                        if let Some(widx) = self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(wid)) {
                            if let Some(hs) = self.hub_summaries.get_mut(widx) {
                                hs.game_running = game_running;
                                hs.launcher_running = launcher_running;
                            }
                        }
                        if self.active_instance().is_some_and(|a| a.id.eq_ignore_ascii_case(wid)) {
                            self.apply_live_process_lock(game_running, launcher_running);
                        }
                    } else {
                        self.apply_live_process_lock(game_running, launcher_running);
                    }
                    changed = true;
                }
                silent::SessionMsg::Ended { gen } if gen == cur_gen => {
                    self.session_rx = None;
                    let wid = self.session_watch_instance_id.take();
                    self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
                    if wid.as_deref().is_none_or(|id| self.active_instance().is_some_and(|a| a.id.eq_ignore_ascii_case(id))) {
                        let _ = self.refresh_active_instance_if_closed();
                    } else if let Some(id) = wid {
                        silent::spawn_silent_local_probe(self.app_root.clone(), vec![id], self.waker.clone(), self.silent_tx.clone());
                    }
                    changed = true;
                }
                _ => {}
            }
        }

        // 2. Window-Focus return edge (unfocused -> focused): wait until BOTH game & launcher exit, then auto-refresh (<5ms)
        if !self.busy {
            let now_focused = settings_service::is_app_window_foreground();
            if !self.was_focused && now_focused {
                self.was_focused = true;
                if matches!(self.route, Route::Instance { .. }) {
                    if self.refresh_active_instance_if_closed() { changed = true; }
                } else if self.route == Route::Home {
                    self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
                    let probe_ids: Vec<String> = self.instances.iter()
                        .filter(|g| g.saved_game_dir().is_some())
                        .map(|g| g.id.clone())
                        .collect();
                    if !probe_ids.is_empty() {
                        silent::spawn_silent_local_probe(self.app_root.clone(), probe_ids, self.waker.clone(), self.silent_tx.clone());
                    }
                    changed = true;
                }
            } else {
                self.was_focused = now_focused;
            }
        }

        if let Some(ref rx_ws) = self.tool_ws_stats_rx {
            let mut latest_ws = None;
            while let Ok(st_ws) = rx_ws.try_recv() {
                latest_ws = Some(st_ws);
            }
            if let Some(st_ws) = latest_ws {
                self.tool_ws_stats = st_ws;
                self.tool_ws_stats_rx = None;
                changed = true;
            }
        }

        let mut s_msgs = Vec::new();
        while let Ok(m) = self.silent_rx.try_recv() { s_msgs.push(m); }
        for sm in s_msgs {
            changed = true;
            match sm {
                silent::SilentMsg::Startup { catalog_gen, app_update_gen, app_update, catalog, errs } => {
                    if app_update_gen == self.app_update_check_gen {
                        if let Some(upd) = app_update {
                            match upd {
                                Ok(i) => { self.app_update_info = Some(i); self.app_update_err = None; }
                                Err(e) => {
                                    if !security::is_offline_network_error(&e) && !settings_service::is_no_alpha_release_error(&e) {
                                        self.app_update_err = Some(e);
                                    }
                                }
                            }
                        }
                    }
                    if catalog_gen == self.catalog_refresh_gen {
                        if let Some(cat) = catalog {
                            if !cat.is_empty() {
                                self.catalog_recipes = cat;
                                self.catalog_icons.clear();
                                if self.route == Route::NewInstance { self.ensure_manager_icons(false); }
                            }
                        }
                    }
                    for e in errs {
                        let lvl = if security::is_offline_network_error(&e) { "INFO" } else { "WARN" };
                        self.push_log_for("__global__", lvl, e);
                    }
                }
                silent::SilentMsg::PackSources { instance_id, entries, errs } => {
                    for e in errs {
                        let lvl = if security::is_offline_network_error(&e) { "INFO" } else { "WARN" };
                        self.push_log_for(&instance_id, lvl, e);
                    }
                    if let Some(cur) = self.active_instance().filter(|c| c.id.eq_ignore_ascii_case(&instance_id)) {
                        let opts = package_store::packs_for_game(&self.app_root, cur, &self.packages);
                        self.silent_pack_updates = opts.iter().filter(|o| {
                            entries.iter()
                                .filter(|e| !e.is_coming_soon() && e.matches_game(cur) && e.id.eq_ignore_ascii_case(&o.pack_id))
                                .max_by(|a, b| catalog_service::compare_pack_versions(&a.pack_version, &b.pack_version))
                                .is_some_and(|e| matches!(
                                    updater_service::check_pack_update_exact(Some(&o.version), o.master_sha256.as_deref(), &e.pack_version, e.master_sha256.as_deref()),
                                    PackUpdateExact::UpdateAvailable | PackUpdateExact::ContentChangedSameVersion
                                ))
                        }).count();
                        self.discover_entries = entries;
                    }
                }
                silent::SilentMsg::AddonSources { addons, errs } => {
                    if !addons.is_empty() { self.available_addons = addons; }
                    for e in errs {
                        let lvl = if security::is_offline_network_error(&e) { "INFO" } else { "WARN" };
                        self.push_log_for("__global__", lvl, e);
                    }
                }
                silent::SilentMsg::CatalogIconsReady => {
                    self.ensure_manager_icons(false);
                }
                silent::SilentMsg::LocalProbe { instance_id, probe, remote, save_err } => {
                    if let Some(err) = save_err {
                        self.push_log_for(&instance_id, "WARN", format!("Persist detected version failed: {err}"));
                    }
                    if let Some(ti) = self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(&instance_id)) {
                        let _ = worker::apply_probe_to_instance(&mut self.instances[ti], &probe);
                        if let Some(ref rem) = remote {
                            self.instances[ti].detected_remote_version = Some(rem.version.clone());
                            self.instances[ti].detected_remote_build_time = rem.build_time.clone();
                            self.instances[ti].detected_remote_checked_at = Some(
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0),
                            );
                            self.instances[ti].detected_remote_status = Some(rem.source_label.clone());
                        }
                        if let Some(hs) = self.hub_summaries.get_mut(ti) {
                            if let Some(v) = probe.game_version.as_deref().filter(|v| launcher_service::is_valid_version_tag(v)) {
                                hs.manifest_ver = v.to_string();
                            }
                        }
                        let is_active = self.active_instance().is_some_and(|a| a.id.eq_ignore_ascii_case(&instance_id));
                        if is_active {
                            let inst_cl = self.instances[ti].clone();
                            let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&self.app_root, &inst_cl), &inst_cl.backup_dir);
                            let mf = backup_service::load_manifest(&bdir).ok();
                            let prev_ver = self.report.live_base_version.clone();
                            launcher_service::finalize_report_state(&inst_cl, &mut self.report, mf.as_ref(), Some(&probe), remote.as_ref());
                            self.backup_manifest = mf;
                            if let Some(hs) = self.hub_summaries.get_mut(ti) {
                                hs.update_available = self.report.health == HealthLevel::UpdateDetected || self.report.remote_update_available;
                                if launcher_service::is_valid_version_tag(&self.report.live_base_version) {
                                    hs.manifest_ver = self.report.live_base_version.clone();
                                }
                            }
                            if prev_ver != self.report.live_base_version && launcher_service::is_valid_version_tag(&self.report.live_base_version) {
                                self.push_log_for(&instance_id, "INFO", format!("Probed game build: {} ({})", self.report.live_base_version, probe.source_label));
                            }
                        } else {
                            let inst_cl = self.instances[ti].clone();
                            let mut tmp_rep = silent::fast_local_report(&self.app_root, &inst_cl);
                            let bdir = instance::resolve_app_path(&instance::resolve_instance_root(&self.app_root, &inst_cl), &inst_cl.backup_dir);
                            let mf = backup_service::load_manifest(&bdir).ok();
                            launcher_service::finalize_report_state(&inst_cl, &mut tmp_rep, mf.as_ref(), Some(&probe), remote.as_ref());
                            if let Some(hs) = self.hub_summaries.get_mut(ti) {
                                hs.update_available = tmp_rep.health == HealthLevel::UpdateDetected || tmp_rep.remote_update_available;
                                if launcher_service::is_valid_version_tag(&tmp_rep.live_base_version) {
                                    hs.manifest_ver = tmp_rep.live_base_version;
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut drained = Vec::new();
        if let Some(ref rx) = self.rx { while let Ok(m) = rx.try_recv() { drained.push(m); } }
        let worker_scope = self.active_worker_log_scope.clone();
        for msg in drained {
            changed = true;
            match msg {
                WorkerMsg::Progress(p, line) => {
                    self.progress = p.clamp(0.0, 1.0); self.busy_label = line.clone();
                    if let Some(ref tgt) = self.active_progress_target {
                        if let Some(sp) = self.surface_progress.iter_mut().find(|x| x.target.eq_ignore_ascii_case(tgt)) {
                            sp.set_target_progress(self.progress, line.clone());
                        } else {
                            let mut sp = progress::SurfaceProgress::start(tgt.clone(), progress::ProgressTone::Running, line.clone());
                            sp.set_target_progress(self.progress, line.clone());
                            self.set_surface_progress(sp);
                        }
                    }
                    self.push_log_for(&worker_scope, "STEP", line);
                }
                WorkerMsg::DiagLog(lvl, line) => {
                    self.push_log_for(&worker_scope, lvl, line);
                }
                WorkerMsg::Done {
                    target_instance_id,
                    report, master_stats, font_sizes, pack_sha_status, backup_manifest, updated_settings,
                    updated_instances, updated_packages, updated_catalog, updated_addons, available_addons,
                    app_update, staged_app_update, discovered, pending_import, pending_form_pick,
                    pending_storage_dir, new_app_root, tool_picked_target,
                    workspace_stats, qa_audit_report, saved_qa_edits, draft_probe_result,
                    open_imported, open_update_modal, start_session_watch, not_found, summary, exit_app,
                } => {
                    if let Some(nr) = new_app_root { self.switch_active_storage_root(nr); }
                    if let Some(pdir) = pending_storage_dir { self.confirm_modal = Some(ConfirmAction::ChangeStorageDir(pdir)); }
                    if let Some((tdir, texe)) = tool_picked_target {
                        if matches!(self.route, Route::ToolWorkspace { tab: ToolTab::Target, .. })
                            && self.tool_target_subtab == ToolTargetSubTab::NewTarget
                        {
                            self.tool_target_draft.game_dir.replace_text(tdir.display().to_string());
                            if let Ok(probe) = settings_service::probe_unity_game_folder(&tdir) {
                                if self.tool_target_draft.display_name.text.trim().is_empty() {
                                    self.tool_target_draft.display_name.replace_text(&probe.display_name);
                                }
                                if self.tool_target_draft.id.text.trim().is_empty() {
                                    self.tool_target_draft.id.replace_text(&probe.id);
                                }
                                if self.tool_target_draft.executable_name.text.trim().is_empty() {
                                    self.tool_target_draft.executable_name.replace_text(&probe.executable_name);
                                }
                                if self.tool_target_draft.data_dir_name.text.trim().is_empty() {
                                    self.tool_target_draft.data_dir_name.replace_text(&probe.data_dir_name);
                                }
                            } else if self.tool_target_draft.display_name.text.trim().is_empty() {
                                if let Some(fname) = tdir.file_name().and_then(|n| n.to_str()).filter(|s| !s.trim().is_empty()) {
                                    self.tool_target_draft.display_name.replace_text(fname);
                                }
                            }
                            if let Some(ref exe) = texe {
                                if let Some(fname) = exe.file_name().and_then(|n| n.to_str()) {
                                    self.tool_target_draft.executable_name.replace_text(fname);
                                }
                            }
                            self.tool_target_draft.sync_form_to_json();
                        } else {
                            self.tool_custom_game_dir = Some(tdir);
                            self.tool_custom_game_exe = texe;
                            self.tool_qa_report = None;
                            self.tool_qa_edits.clear();
                            self.sync_tool_inputs_for_target();
                            self.refresh_tool_workspace_stats_async();
                        }
                    }
                    if let Some(ws) = workspace_stats {
                        self.tool_ws_stats = ws;
                    }
                    if let Some(qa) = qa_audit_report {
                        self.load_qa_audit_report(qa);
                    } else if !saved_qa_edits.is_empty() {
                        self.mark_qa_edits_saved(&saved_qa_edits);
                    }
                    if let Some(dpr) = draft_probe_result {
                        let status = views_target::format_draft_probe_outcome(&self.i18n, &dpr);
                        match dpr.target {
                            ProbeDraftTarget::ToolIde => {
                                if self.tool_target_draft.local_probe_kind.eq_ignore_ascii_case("auto") {
                                    if let Some(rule) = dpr.local.as_ref().and_then(|l| l.suggested_rule.as_ref()) {
                                        let (lk, lp, ls) = views_target::split_local_probe_rule(Some(rule));
                                        self.tool_target_draft.local_probe_kind = lk;
                                        self.tool_target_draft.local_probe_path.replace_text(&lp);
                                        self.tool_target_draft.local_probe_selector.replace_text(&ls);
                                        self.tool_target_draft.sync_form_to_json();
                                    }
                                }
                                self.tool_target_draft.probe_status = Some(status);
                            }
                            ProbeDraftTarget::CreateInstance => {
                                if self.pending_local_probe_kind.eq_ignore_ascii_case("auto") {
                                    if let Some(rule) = dpr.local.as_ref().and_then(|l| l.suggested_rule.as_ref()) {
                                        let (lk, lp, ls) = views_target::split_local_probe_rule(Some(rule));
                                        self.pending_local_probe_kind = lk;
                                        self.pending_local_probe_path.replace_text(&lp);
                                        self.pending_local_probe_selector.replace_text(&ls);
                                        self.sync_pending_form_to_json();
                                    }
                                }
                                self.pending_probe_status = Some(status);
                            }
                            ProbeDraftTarget::InstanceSettings => {
                                self.inst_probe_test_status = Some(status);
                            }
                        }
                    }
                    let art_or_inst_changed = updated_settings.is_some() || updated_instances.is_some() || updated_addons.is_some() || updated_catalog.is_some()
                        || summary.as_ref().is_ok_and(|s| s.contains("cover") || s.contains("icon") || s.contains("background") || s.contains("Reset custom") || s.contains("Restored default artwork"));
                    let packs_cache_dirty = updated_packages.is_some() || updated_instances.is_some() || open_update_modal;
                    if let Some(patch) = updated_settings {
                        match patch {
                            SettingsPatch::CatalogSources(srcs) => {
                                self.settings.catalog_sources = srcs;
                                self.settings.catalog_source_url = None;
                            }
                            SettingsPatch::AddonSources(srcs) => {
                                self.settings.addon_sources = srcs;
                            }
                            SettingsPatch::AppBackground(rel) => {
                                self.settings.appearance.app_bg_path = Some(rel);
                                self.settings.appearance.bg_mode = "image".into();
                            }
                            SettingsPatch::LogDir(dir) => {
                                self.settings.log_dir = Some(dir);
                            }
                        }
                        self.save_settings_now();
                    }
                    if let Some(pkgs) = updated_packages { self.packages = pkgs; }
                    if let Some(cat) = updated_catalog {
                        self.catalog_refresh_gen = self.catalog_refresh_gen.wrapping_add(1);
                        self.catalog_recipes = cat;
                    }
                    if let Some(add) = updated_addons {
                        let open_tool_addon_id = if let Route::ToolWorkspace { addon_idx, .. } = self.route {
                            self.installed_addons.get(addon_idx).map(|a| a.id.clone())
                        } else {
                            None
                        };
                        self.installed_addons = add;
                        if let (Some(aid), Route::ToolWorkspace { tab, .. }) = (open_tool_addon_id, self.route) {
                            if let Some(new_idx) = self.installed_addons.iter().position(|a| a.id.eq_ignore_ascii_case(&aid)) {
                                self.route = Route::ToolWorkspace { addon_idx: new_idx, tab };
                                self.sync_tool_inputs_for_target();
                                self.refresh_tool_workspace_stats_async();
                            } else {
                                self.route = Route::ToolsHub;
                            }
                        }
                    }
                    if let Some(avail) = available_addons { self.available_addons = avail; }
                    if let Some(pend) = pending_import { self.load_pending_into_editors(pend); }
                    if let Some((slot, path)) = pending_form_pick {
                        self.pending_form_error = None;
                        match slot {
                            0 => {
                                self.pending_launcher_exe = Some(path.display().to_string());
                                if self.pending_game_dir.is_none() {
                                    self.pending_game_dir = path.parent().map(|p| p.display().to_string());
                                }
                                self.pending_launch_mode = "launcher".into();
                                self.sync_pending_form_to_json();
                            }
                            1 => {
                                self.pending_cover_preview = self.load_image_dedup(&path);
                                self.pending_cover_src = Some(path);
                            }
                            2 => {
                                self.pending_icon_preview = self.load_image_dedup(&path);
                                self.pending_icon_src = Some(path);
                            }
                            3 => {
                                // Inline Game Folder picker: updates folder only (fills Name only if still empty)
                                self.pending_game_dir = Some(path.display().to_string());
                                if self.pending_name_input.text.trim().is_empty() {
                                    if let Some(fname) = path.file_name().and_then(|n| n.to_str()).filter(|s| !s.trim().is_empty()) {
                                        self.pending_name_input = TextEdit::new(fname);
                                    }
                                }
                                self.sync_pending_form_to_json();
                            }
                            4 => {
                                // Inline Game Executable picker: updates executable only (never overwrites custom Name/Driver/Launcher!)
                                self.pending_game_exe = Some(path.display().to_string());
                                if let Some(fname) = path.file_name().map(|n| n.to_string_lossy().to_string()) {
                                    self.pending_exe_input = TextEdit::new(&fname);
                                }
                                if self.pending_game_dir.is_none() {
                                    self.pending_game_dir = path.parent().map(|p| p.display().to_string());
                                }
                                if self.pending_name_input.text.trim().is_empty() {
                                    if let Some(stem) = path.file_stem().and_then(|n| n.to_str()).filter(|s| !s.trim().is_empty()) {
                                        self.pending_name_input = TextEdit::new(stem);
                                    }
                                }
                                self.sync_pending_form_to_json();
                            }
                            _ => {}
                        }
                    }
                    if let Err(ref e) = summary {
                        if self.route == Route::NewInstance && matches!(self.catalog_tab, CatalogTab::Create | CatalogTab::Import) {
                            self.pending_form_error = Some(security::humanize_user_error(e));
                        }
                    }
                    if let Some(upd) = app_update {
                        self.app_update_check_gen = self.app_update_check_gen.wrapping_add(1);
                        match upd {
                            Ok(i) => { self.app_update_info = Some(i); self.app_update_err = None; }
                            Err(e) if settings_service::is_no_alpha_release_error(&e) => { self.app_update_info = None; self.app_update_err = None; }
                            Err(e) => { self.app_update_err = Some(e); }
                        }
                    }
                    if let Some(staged) = staged_app_update { self.staged_app_update = Some(staged); }
                    if let Some((all, focus)) = updated_instances {
                        let prev_active_id = self.active_instance().map(|g| g.id.clone());
                        let prev_tool_id = self.instances.get(self.tool_instance_idx).map(|g| g.id.clone());
                        self.instances = all;
                        if self.instances.is_empty() {
                            self.active_idx = 0;
                            self.tool_instance_idx = 0;
                            if matches!(self.route, Route::Instance { .. }) {
                                self.route = Route::Home;
                            }
                        } else {
                            let next_active = focus
                                .filter(|&i| i < self.instances.len())
                                .or_else(|| {
                                    prev_active_id
                                        .as_deref()
                                        .and_then(|id| self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(id)))
                                })
                                .unwrap_or_else(|| self.active_idx.min(self.instances.len() - 1));
                            self.active_idx = next_active;
                            self.tool_instance_idx = prev_tool_id
                                .as_deref()
                                .and_then(|id| self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(id)))
                                .unwrap_or_else(|| self.tool_instance_idx.min(self.instances.len() - 1));
                            if open_imported && focus.is_some() {
                                self.route = Route::Instance { idx: self.active_idx, tab: InstanceTab::Overview };
                            } else if let Route::Instance { tab, .. } = self.route {
                                self.route = Route::Instance { idx: self.active_idx, tab };
                            }
                        }
                    }
                    self.hub_summaries = worker::build_hub_summaries(&self.app_root, &self.instances);
                    if let Some(list) = discovered { self.discover_entries = list; }
                    let mut rep_running = false;
                    if let Some(rep) = report {
                        let upd = rep.health == HealthLevel::UpdateDetected || rep.remote_update_available;
                        rep_running = rep.game_running || rep.launcher_running;
                        let target_idx = target_instance_id.as_deref()
                            .and_then(|id| self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(id)))
                            .or(Some(self.active_idx));
                        if let Some(ti) = target_idx {
                            if let Some(h) = self.hub_summaries.get_mut(ti) {
                                h.update_available = upd;
                                h.game_running = rep.game_running;
                                h.launcher_running = rep.launcher_running;
                                if launcher_service::is_valid_version_tag(&rep.live_base_version) {
                                    h.manifest_ver = rep.live_base_version.clone();
                                }
                            }
                        }
                        let matches_active = target_instance_id.as_deref()
                            .is_none_or(|id| self.active_instance().is_some_and(|a| a.id.eq_ignore_ascii_case(id)));
                        if matches_active {
                            self.report = rep;
                            self.backup_manifest = backup_manifest;
                            self.master_stats = master_stats;
                            self.font_sizes = font_sizes;
                            self.pack_sha_status = pack_sha_status;
                        }
                    }
                    if open_update_modal {
                        if let Some(ref tid) = target_instance_id {
                            if let Some(ti) = self.instances.iter().position(|g| g.id.eq_ignore_ascii_case(tid)) {
                                self.active_idx = ti;
                            }
                        }
                        self.update_modal_open = true;
                    }
                    if packs_cache_dirty { self.refresh_active_packs_cache(); }
                    if art_or_inst_changed { self.force_reload_active_art(); }
                    if matches!(self.route, Route::AppSettings | Route::Instance { tab: InstanceTab::Backup, .. }) { self.refresh_garbage_report(); self.refresh_backup_history_count(); }
                    self.busy = false; self.progress = 1.0; self.busy_label = self.report.headline.clone();
                    let (summary, not_found) = match summary {
                        Ok(ref ok) if ok.starts_with("UPD_NO_ALPHA::") => {
                            let ver = ok.trim_start_matches("UPD_NO_ALPHA::");
                            (Ok(self.i18n.tf("upd-no-alpha", &[("ver", ver)])), true)
                        }
                        other => (other, not_found),
                    };
                    let was_canceled = self.install_cancel.swap(false, Ordering::SeqCst);
                    if let Some(tgt) = self.active_progress_target.take() {
                        let ui_summary = summary.clone().map_err(|e| security::humanize_user_error(&e));
                        if self.surface_progress.iter().any(|p| p.target.eq_ignore_ascii_case(&tgt)) {
                            let _ = progress::finish_progress_entry(&mut self.surface_progress, &tgt, was_canceled, not_found, &ui_summary, &self.i18n);
                        } else if not_found {
                            let lbl = match &ui_summary { Ok(ok) => ok.clone(), Err(e) => e.clone() };
                            let mut sp = progress::SurfaceProgress::start(tgt, progress::ProgressTone::NotFound, lbl.clone());
                            sp.transition_hold(progress::ProgressTone::NotFound, lbl, 2600);
                            self.set_surface_progress(sp);
                        } else if let Err(ref err) = ui_summary {
                            let mut sp = progress::SurfaceProgress::start(tgt, progress::ProgressTone::Error, err.clone());
                            sp.transition_hold(progress::ProgressTone::Error, err.clone(), 3600);
                            self.set_surface_progress(sp);
                        } else if let Ok(ref ok) = ui_summary {
                            if ok != "Canceled" {
                                let (tone, lbl, hold_ms) = progress::resolve_ok_outcome(ok, &self.i18n);
                                let mut sp = progress::SurfaceProgress::start(tgt, tone, lbl.clone());
                                sp.transition_hold(tone, lbl, hold_ms);
                                self.set_surface_progress(sp);
                            }
                        }
                    }
                    match summary {
                        Ok(ok) => {
                            let (_, log_msg, _) = progress::resolve_ok_outcome(&ok, &self.i18n);
                            self.push_log_for(&worker_scope, if not_found { "WARN" } else { "OK" }, &log_msg);
                        }
                        Err(err) => self.push_log_for(&worker_scope, "ERR", &err),
                    }
                    if start_session_watch || rep_running {
                        start_watch_after = Some(target_instance_id);
                    }
                    should_exit = exit_app; finished = true;
                }
            }
        }
        if finished { self.rx = None; }
        if let Some(watch_id) = start_watch_after { self.ensure_session_watcher_for(watch_id.as_deref(), true); }
        if should_exit { std::process::exit(0); }
        changed
    }
}

fn configure_thai_fonts(tx: &mut Tx) { tx.set_font_families("\"Leelawadee UI\", \"Noto Sans Thai\", \"Segoe UI\", Inter", "Consolas, ui-monospace"); }

pub(crate) fn wait_images_ready(s: &AppState) {
    for _ in 0..500 {
        if s.brand_icon.size().is_some() && s.default_cover.size().is_some() && s.icons.all_ready()
            && s.app_bg_image.as_ref().is_none_or(|im| im.size().is_some() || im.error().is_some())
            && s.instance_covers.values().all(|im| im.size().is_some() || im.error().is_some())
            && s.instance_icons.values().all(|im| im.size().is_some() || im.error().is_some())
            && s.catalog_icons.values().all(|im| im.size().is_some() || im.error().is_some())
            && s.pack_icons.values().all(|im| im.size().is_some() || im.error().is_some())
            && s.addon_covers.values().all(|im| im.size().is_some() || im.error().is_some())
            && s.addon_icons.values().all(|im| im.size().is_some() || im.error().is_some()) { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Bounded pre-warm before Frame 1 so the wallpaper, core icons, and first-screen Hub cards
/// are 100% decoded on entry (zero blank/grey pop-in) without ever blocking on huge or off-screen assets.
fn prewarm_initial_hub_images(s: &AppState, max_wait_ms: u64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(max_wait_ms);
    let ready = |im: &Image| im.size().is_some() || im.error().is_some();
    while std::time::Instant::now() < deadline {
        let first_cards_ready = s.instances.iter().take(6).all(|inst| {
            s.instance_covers.get(&inst.id).is_none_or(ready)
                && s.instance_icons.get(&inst.id).is_none_or(ready)
        });
        if ready(&s.brand_icon)
            && ready(&s.default_cover)
            && s.icons.all_ready()
            && s.app_bg_image.as_ref().is_none_or(ready)
            && first_cards_ready
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn strip_windows_drive_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    let rest = match trimmed.split_once(':') {
        Some((drive, tail)) if drive.len() == 1 && drive.bytes().all(|b| b.is_ascii_alphabetic()) => tail,
        _ => trimmed,
    };
    rest.trim_start_matches(['\\', '/'])
}

pub fn run_gui() {
    if !std::env::args().any(|a| a == "--snap") {
        rune::prewarm_gpu();
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let app_root = instance::resolve_app_root();
        let log_dir = app_root.join("logs");
        let _ = fs::create_dir_all(&log_dir);
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let loc = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "unknown".into());
        let msg = info.payload().downcast_ref::<&str>().copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("panic");
        let entry = format!("[{ts}] PANIC at {loc}: {msg}\n");
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log_dir.join("crash.log")) {
            use std::io::Write;
            let _ = f.write_all(entry.as_bytes());
        }
        default_hook(info);
    }));
    let _ = rune::set_app_icon(APP_ICON_PNG.to_vec());
    let mut spec = AppSpec::<AppState>::new("Imugi Hub", (1040.0, 680.0), AppState::load_fast, views::view);
    spec.min_size = Some((960.0, 640.0));
    spec.scenes = silent::GUI_SCENES;
    spec.setup = Some(|s: &mut AppState, waker| {
        s.reload_images(Some(waker.clone())); s.waker = Some(waker.clone());
        let is_snap = std::env::args().any(|a| a == "--snap");
        if is_snap {
            wait_images_ready(s);
        } else {
            prewarm_initial_hub_images(s, 90);
            if !s.startup_checked {
                s.startup_checked = true;
                updater_service::cleanup_old_update_artifacts(&s.app_root);
                silent::spawn_silent_startup(
                    s.app_root.clone(),
                    s.settings.clone(),
                    s.catalog_refresh_gen,
                    s.app_update_check_gen,
                    Some(waker.clone()),
                    s.silent_tx.clone(),
                );
                let probe_ids: Vec<String> = s.instances.iter()
                    .filter(|g| g.saved_game_dir().is_some())
                    .map(|g| g.id.clone())
                    .collect();
                if !probe_ids.is_empty() {
                    silent::spawn_silent_local_probe(s.app_root.clone(), probe_ids, Some(waker), s.silent_tx.clone());
                }
            }
        }
    });
    spec.poll = Some(|s: &mut AppState, _, tx: &mut Tx| s.poll_worker_with_tx(tx));
    let app = App::new(spec)
        .titlebar(rune::Titlebar::new(44.0))
        .vsync(true)
        .prewarm_effects(rune::PrewarmEffects::BACKDROP_BLUR)
        .on_rest(|_s, _tx| {
            // Trim working set only while unfocused so active foreground UI never page-faults or stutters.
            if !settings_service::is_app_window_foreground() {
                settings_service::trim_working_set_memory();
            }
            false
        });
    let handle = app.handle();
    app.on_ready(move |_| {
        handle.update(|s, tx| {
            settings_service::apply_window_corner_preference(s.settings.appearance.corner_radius);
            configure_thai_fonts(tx);
            tx.instant();
        });
    }).run();
}
