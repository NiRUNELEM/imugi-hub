use crate::gui::worker::{apply_probe_to_instance, probe_instance_live, short_source_label};
use crate::instance::{self, GameInstance};
use crate::services::{
    backup_service, catalog_service::{self, CatalogRecipeSummary},
    instance_service::{self, RegistryEntry},
    launcher_service::{self, CheckStatus, HealthLevel, PreLaunchReport, SafetyCheck},
    settings_service::{self, AppUpdateInfo, LauncherSettings},
    version_probe::LocalProbeResult,
};
use rune::Waker;
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::Sender, Arc};
use std::thread;
use std::time::Duration;

pub enum SilentMsg {
    Startup {
        catalog_gen: u64,
        app_update_gen: u64,
        app_update: Option<Result<AppUpdateInfo, String>>,
        catalog: Option<Vec<CatalogRecipeSummary>>,
        errs: Vec<String>,
    },
    PackSources {
        instance_id: String,
        entries: Vec<RegistryEntry>,
        errs: Vec<String>,
    },
    AddonSources {
        addons: Vec<crate::services::addon_service::AddonManifest>,
        errs: Vec<String>,
    },
    CatalogIconsReady,
    /// Background universal version probe result; `save_err` is set when persisting `detected_*` failed.
    LocalProbe {
        instance_id: String,
        probe: LocalProbeResult,
        remote: Option<crate::services::version_probe::RemoteProbeResult>,
        save_err: Option<String>,
    },
}

pub enum SessionMsg {
    /// Live state transition while either the Game or Official Launcher is active.
    State { gen: u64, game_running: bool, launcher_running: bool },
    /// Both Game AND Official Launcher have exited — safe to refresh live game files now.
    Ended { gen: u64 },
}

/// Lightweight on-demand Process-Exit Watcher: runs ONLY while a Game/Launcher session is active
/// (or right after Launch), polls natively via Win32 Toolhelp32 (<0.4ms) every 1.2s, notifies UI
/// on live state transitions, and terminates immediately once BOTH processes close or generation changes (0% idle CPU).
#[allow(clippy::too_many_arguments)]
pub fn spawn_process_exit_watcher(
    gen: u64,
    current_gen: Arc<AtomicU64>,
    game_exe_name: String,
    game_exe_path: Option<PathBuf>,
    launcher_exe_name: String,
    launcher_exe_path: Option<PathBuf>,
    expect_startup: bool,
    active_flag: Arc<AtomicBool>,
    waker: Option<Waker>,
    tx: Sender<SessionMsg>,
) {
    thread::spawn(move || {
        struct FlagGuard {
            active_flag: Arc<AtomicBool>,
            current_gen: Arc<AtomicU64>,
            gen: u64,
        }
        impl Drop for FlagGuard {
            fn drop(&mut self) {
                if self.current_gen.load(Ordering::SeqCst) == self.gen {
                    self.active_flag.store(false, Ordering::SeqCst);
                }
            }
        }
        let _guard = FlagGuard { active_flag, current_gen: current_gen.clone(), gen };
        let wake = || { if let Some(ref w) = waker { w(); } };
        if expect_startup {
            thread::sleep(Duration::from_millis(300));
        }
        let mut seen_active = !expect_startup;
        let mut last: Option<(bool, bool)> = None;
        let mut startup_ticks = 0u32;

        loop {
            if current_gen.load(Ordering::SeqCst) != gen { break; }
            let g = backup_service::is_process_running_for_path(&game_exe_name, game_exe_path.as_deref()).unwrap_or(false);
            let l = backup_service::is_process_running_for_path(&launcher_exe_name, launcher_exe_path.as_deref()).unwrap_or(false);
            if current_gen.load(Ordering::SeqCst) != gen { break; }
            if g || l {
                seen_active = true;
                if last != Some((g, l)) {
                    last = Some((g, l));
                    if tx.send(SessionMsg::State { gen, game_running: g, launcher_running: l }).is_err() { break; }
                    wake();
                }
            } else if seen_active {
                let _ = tx.send(SessionMsg::Ended { gen });
                wake();
                break;
            } else {
                startup_ticks += 1;
                if startup_ticks >= 12 {
                    let _ = tx.send(SessionMsg::Ended { gen });
                    wake();
                    break;
                }
            }
            thread::sleep(Duration::from_millis(1200));
        }
    });
}

/// Instant local-only Instance state snapshot (<10ms, zero heavy disk scan, zero loading bar).
/// Versions come from cached `detected_*` fields; `spawn_silent_local_probe` refreshes them in the background.
/// Full safety and update check runs when the user presses Play.
pub fn fast_local_report(app_root: &Path, inst: &GameInstance) -> PreLaunchReport {
    let inst_root = instance::resolve_instance_root(app_root, inst);
    let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
    let game_dir = inst.saved_game_dir().filter(|p| inst.resolve_data_dir(p).is_ok());
    let data_dir = game_dir.as_ref().and_then(|g| inst.resolve_data_dir(g).ok());
    let game_exe = inst.resolve_game_exe(game_dir.as_deref());
    let launcher_exe = inst.saved_launcher_exe().filter(|p| p.is_file());
    let mf = backup_service::load_manifest(&bdir).ok();

    let tracked_game = inst.tracked_game_exe_name();
    let tracked_launcher = inst.tracked_launcher_exe_name();
    let game_running = backup_service::is_process_running_for_path(&tracked_game, game_exe.as_deref()).unwrap_or(false);
    let launcher_running = backup_service::is_process_running_for_path(&tracked_launcher, launcher_exe.as_deref()).unwrap_or(false);
    let has_game = game_dir.is_some() && data_dir.is_some();
    let direct_mode = inst.effective_launch_mode() == "game";
    let has_target = if direct_mode {
        game_exe.is_some() || (inst.is_launcher_only() && launcher_exe.is_some())
    } else {
        launcher_exe.is_some() || (inst.is_launcher_only() && game_exe.is_some())
    };

    let mut checks = Vec::new();
    if has_game && has_target {
        let lbl = if direct_mode { format!("Direct: {tracked_game}") } else { format!("Launcher: {tracked_launcher}") };
        checks.push(SafetyCheck { title: "Game & Launch Target".into(), detail: lbl, status: CheckStatus::Pass });
    } else if has_game {
        let missing = if direct_mode { &tracked_game } else { &tracked_launcher };
        checks.push(SafetyCheck { title: "Game & Launch Target".into(), detail: format!("Missing {missing}"), status: CheckStatus::Warn });
    } else {
        checks.push(SafetyCheck { title: "Game & Launch Target".into(), detail: "Game folder not set".into(), status: CheckStatus::Warn });
    }
    if game_running {
        checks.push(SafetyCheck { title: "Process Guard".into(), detail: format!("{tracked_game} is running (actions paused)"), status: CheckStatus::Pass });
    } else if launcher_running {
        checks.push(SafetyCheck { title: "Process Guard".into(), detail: format!("{tracked_launcher} is open (actions paused)"), status: CheckStatus::Pass });
    } else {
        checks.push(SafetyCheck {
            title: "Process Guard".into(),
            detail: format!("Idle ({tracked_game} / {tracked_launcher})"),
            status: CheckStatus::Pass,
        });
    }

    let mut report = PreLaunchReport {
        health: HealthLevel::SafeOriginal,
        headline: String::new(),
        recommendation: String::new(),
        can_launch_safely: false, can_apply_patch: false, can_restore: false,
        game_dir, data_dir, game_exe, launcher_exe, client_version: None,
        live_base_version: "-".into(), live_stream_version: "-".into(),
        remote_version: None, remote_update_available: false,
        backup_base_version: None, backup_stream_version: None, stale_backup_mismatch: false,
        backup_file_count: 0, patched_file_count: 0, is_patched: false, patched_lang: None,
        game_running, launcher_running,
        checks, packs: Vec::new(), warnings: Vec::new(),
    };
    launcher_service::finalize_report_state(inst, &mut report, mf.as_ref(), None, None);
    report
}

/// Non-blocking background version probe for one or more Instances. Runs the universal probe off the UI thread and
/// persists `detected_*` into `instance.json` ONLY when a value actually changed (re-read fresh so concurrent edits survive).
pub fn spawn_silent_local_probe(app_root: PathBuf, ids: Vec<String>, waker: Option<Waker>, tx: Sender<SilentMsg>) {
    if ids.is_empty() { return; }
    thread::spawn(move || {
        let Ok(all) = instance::load_all_instances(&app_root) else { return; };
        for id in ids {
            let Some(mut fresh) = all.iter().find(|g| g.id.eq_ignore_ascii_case(&id)).cloned() else { continue; };
            let Some(probe) = probe_instance_live(&app_root, &fresh) else { continue; };
            let mut dirty = apply_probe_to_instance(&mut fresh, &probe);
            let mut remote = None;
            if crate::services::version_probe::is_passive_client_log_probe(&fresh) {
                let gd = fresh.saved_game_dir().filter(|p| fresh.resolve_data_dir(p).is_ok())
                    .or_else(|| fresh.auto_detect_game_dir());
                let out = crate::services::version_probe::probe_remote_game_version_cached(
                    &mut fresh,
                    gd.as_deref(),
                    Some(&probe),
                    false,
                );
                dirty |= out.cache_changed;
                remote = out.result;
            }
            let save_err = if dirty {
                instance::save_instance(&app_root, &fresh).err()
            } else { None };
            let _ = tx.send(SilentMsg::LocalProbe { instance_id: fresh.id.clone(), probe, remote, save_err });
            if let Some(ref w) = waker { w(); }
        }
    });
}

/// One-shot silent startup check (fires ONCE on app boot to avoid API hammering; full error capture).
pub fn spawn_silent_startup(
    app_root: PathBuf,
    settings: LauncherSettings,
    catalog_gen: u64,
    app_update_gen: u64,
    waker: Option<Waker>,
    tx: Sender<SilentMsg>,
) {
    if !settings.check_app_update_on_start && !settings.check_instance_update_on_start { return; }
    thread::spawn(move || {
        let mut errs = Vec::new();
        let app_update = if settings.check_app_update_on_start && settings_service::is_app_update_configured() {
            let res = settings_service::check_app_update(&app_root);
            if let Err(ref e) = res { errs.push(format!("App update check: {e}")); }
            Some(res)
        } else { None };
        let catalog = if settings.check_instance_update_on_start {
            let (list, cerrs) = catalog_service::load_catalog_from_sources(&app_root, &settings.effective_catalog_sources());
            for e in cerrs { errs.push(format!("Catalog source: {e}")); }
            let _ = catalog_service::sync_catalog_icons_only(&app_root, &list);
            Some(list)
        } else { None };
        let _ = tx.send(SilentMsg::Startup { catalog_gen, app_update_gen, app_update, catalog, errs });
        if let Some(ref w) = waker { w(); }
    });
}

/// Silent pack-version check triggered only when opening an Instance (zero loading bar, zero UI lock, instance-scoped).
pub fn spawn_silent_pack_check(app_root: PathBuf, instance_id: String, urls: Vec<String>, waker: Option<Waker>, tx: Sender<SilentMsg>) {
    if urls.is_empty() { return; }
    thread::spawn(move || {
        let (mut entries, mut errs) = (Vec::new(), Vec::new());
        for raw in &urls {
            let eff = catalog_service::resolve_source_url(&app_root, raw);
            match instance_service::fetch_registry(&eff) {
                Ok(doc) => {
                    let lbl = if !doc.registry_name.trim().is_empty() { doc.registry_name } else { short_source_label(raw) };
                    let is_loc = eff.starts_with("file://");
                    for mut e in doc.instances { e.source_label = lbl.clone(); e.is_local_source = is_loc; entries.push(e); }
                }
                Err(e) => errs.push(format!("Pack source ({raw}): {e}")),
            }
        }
        let _ = tx.send(SilentMsg::PackSources { instance_id, entries, errs });
        if let Some(ref w) = waker { w(); }
    });
}

/// Non-blocking silent add-on source refresh (prevents UI main-thread freeze when offline with HTTPS add-on sources).
pub fn spawn_silent_addon_check(app_root: PathBuf, sources: Vec<String>, waker: Option<Waker>, tx: Sender<SilentMsg>) {
    if sources.is_empty() { return; }
    thread::spawn(move || {
        let (addons, errs) = crate::services::addon_service::fetch_addon_sources(&app_root, &sources);
        let _ = tx.send(SilentMsg::AddonSources { addons, errs });
        if let Some(ref w) = waker { w(); }
    });
}

/// Non-blocking icon-only prefetch for Instance Manager catalog cards (never downloads covers).
pub fn spawn_silent_catalog_icon_sync(app_root: PathBuf, recipes: Vec<CatalogRecipeSummary>, waker: Option<Waker>, tx: Sender<SilentMsg>) {
    if recipes.is_empty() { return; }
    thread::spawn(move || {
        if catalog_service::sync_catalog_icons_only(&app_root, &recipes) > 0 {
            let _ = tx.send(SilentMsg::CatalogIconsReady);
            if let Some(ref w) = waker { w(); }
        }
    });
}

fn setup_wiz_addon_req_scene(s: &mut crate::gui::AppState, focus_step: u8) {
    s.i18n.set_locale("th");
    s.reload_images(None);
    crate::gui::wait_images_ready(s);
    let snap_root = std::env::temp_dir().join("imugi_snap_wiz_addon_req");
    let mock_pack_dir = snap_root.join("packages").join("azur-promilia-jp-th-gt-translate").join("pack");
    let _ = std::fs::create_dir_all(&mock_pack_dir);
    let _ = std::fs::write(mock_pack_dir.join("translation_master.json"), b"{}");
    s.app_root = snap_root;
    if s.instances.is_empty() {
        let mut g = GameInstance::new_generic_template();
        g.id = "azur-promilia-jp".into();
        g.game_key = "azur-promilia".into();
        g.display_name = "Azur Promilia (JP)".into();
        g.server = "JP".into();
        g.executable_name = "AzurPromiliaJP.exe".into();
        g.launcher_exe_name = "AZUPRO_JP_Gamelauncher.exe".into();
        g.author = "NiRU".into();
        s.instances.push(g);
    }
    s.instances[0].package_driver = "addon".into();
    s.instances[0].patcher_addon = Some("imugi-toolkit".into());
    s.instances[0].active_pack_id = Some("azur-promilia-jp-th-gt-translate".into());
    s.instances[0].active_lang = Some("th".into());
    s.installed_addons.clear();
    s.available_addons.clear();
    s.active_idx = 0;
    s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
    s.settings.show_overview_wizard = true;
    s.wiz_pack_dropdown_open = false;
    s.wiz_focus_step = Some(focus_step);
    s.report.game_dir = Some(PathBuf::from(r"D:\Games\AZUPRO_JP"));
    s.report.game_exe = Some(PathBuf::from(r"D:\Games\AZUPRO_JP\AzurPromiliaJP.exe"));
    s.report.launcher_exe = Some(PathBuf::from(r"D:\Games\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
    s.report.live_base_version = "3330236".into();
    s.report.is_patched = false;
    s.report.game_running = false;
    s.report.launcher_running = false;
    s.report.health = HealthLevel::SafeOriginal;
    s.report.can_launch_safely = true;
    s.report.can_apply_patch = true;
    s.report.can_restore = false;
    s.report.warnings.clear();
    s.packages = vec![crate::services::package_store::ModPackage {
        schema_version: "imugi-pack-v2".into(),
        id: "azur-promilia-jp-th-gt-translate".into(),
        name: "Azur Promilia (JP) - TH · gt-translate".into(),
        author: "NiRU".into(),
        target_instance_id: s.instances[0].id.clone(),
        game_id: s.instances[0].id.clone(),
        game_key: s.instances[0].game_key.clone(),
        game_exe: s.instances[0].executable_name.clone(),
        server: s.instances[0].effective_server(),
        binding_mode: "explicit".into(),
        source_lang: "jp".into(),
        target_lang: "th".into(),
        pack_version: "2026.12.05".into(),
        target_game_version: "3330236".into(),
        supported_game_versions: vec![],
        use_thai_shaper: true,
        master_path: Some("pack/translation_master.json".into()),
        override_dir: None,
        fonts_dir: Some("pack/fonts".into()),
        channel_url: None,
        master_sha256: None,
        translation_source: Some("gt-translate".into()),
        description: "Ready for Build 3330236".into(),
        min_hub_version: None,
        required_features: Vec::new(),
    }];
    s.master_stats = Some(crate::services::game_assets::MasterStats { total: 72_665, translated: 72_665 });
    s.refresh_active_packs_cache();
}

pub type SceneEntry = (&'static str, fn(&mut crate::gui::AppState));

pub const GUI_SCENES: &[SceneEntry] = &[
    ("home-tiling", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        for (id, srv, name, exe) in [
            ("azur-promilia-cn", "CN", "Azur Promilia (CN)", "AzurPromilia.exe"),
            ("azur-promilia-tw", "TW", "Azur Promilia (TW)", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "KR", "Azur Promilia (KR)", "AzurPromiliaKR.exe"),
            ("azur-promilia-en", "GLOBAL", "Azur Promilia (Global)", "AzurPromiliaGL.exe"),
            ("azur-promilia-upd", "JP", "Azur Promilia (Update Demo)", "AzurPromiliaJP.exe"),
        ] {
            if !s.instances.iter().any(|x| x.id == id) {
                let mut g = GameInstance::new_generic_template();
                g.id = id.into(); g.server = srv.into(); g.display_name = name.into(); g.executable_name = exe.into();
                s.instances.push(g);
            }
        }
        s.hub_summaries = crate::gui::worker::build_hub_summaries(&s.app_root, &s.instances);
        if let Some(h) = s.hub_summaries.last_mut() { h.game_found = true; h.update_available = true; }
        s.app_update_info = Some(AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
            download_url: String::new(), sha256: None, signature_verified: true, notes: String::new(),
        });
        crate::gui::wait_images_ready(s);
    }),
    ("settings-appearance", |s| { s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::Appearance; s.i18n.set_locale("th"); crate::gui::wait_images_ready(s); }),
    ("settings-sources", |s| { s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::Sources; s.i18n.set_locale("th"); crate::gui::wait_images_ready(s); }),
    ("settings-storage", |s| { s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::Storage; s.refresh_garbage_report(); s.i18n.set_locale("th"); crate::gui::wait_images_ready(s); }),
    ("settings-about", |s| { s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::About; s.i18n.set_locale("th"); crate::gui::wait_images_ready(s); }),
    ("instance-overview", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview }; s.i18n.set_locale("th"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("instance-packs", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages }; s.pack_config_tab = crate::gui::PackConfigTab::Languages; s.i18n.set_locale("th"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("instance-patch-mismatch-live", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.request_apply_patch();
            crate::gui::wait_images_ready(s);
        }
    }),
    ("instance-diag", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Log }; s.i18n.set_locale("th"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("instance-packs-src", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages }; s.pack_config_tab = crate::gui::PackConfigTab::Sources; s.i18n.set_locale("th"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("instance-packs-import", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages }; s.pack_config_tab = crate::gui::PackConfigTab::Import; s.i18n.set_locale("th"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("appearance-wallpaper-blur", |s| {
        s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::Appearance; s.i18n.set_locale("th");
        s.settings.appearance.accent = "violet".into();
        s.settings.appearance.panel_opacity = 62;
        s.settings.appearance.top_bar_opacity = 68;
        s.settings.appearance.backdrop_dim = 22;
        s.settings.appearance.backdrop_blur = 14;
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("home-4col-emerald", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        s.settings.appearance.grid_columns = 4;
        s.settings.appearance.card_height = 200;
        s.settings.appearance.accent = "emerald".into();
        s.settings.appearance.surface_theme = "midnight".into();
        s.settings.appearance.panel_opacity = 72;
        s.settings.appearance.top_bar_opacity = 74;
        s.settings.appearance.backdrop_dim = 28;
        s.settings.appearance.backdrop_blur = 12;
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.reload_images(None);
        for (id, srv, name, exe) in [
            ("demo-cn", "CN", "Game (CN)", "GameCN.exe"), ("demo-tw", "TW", "Game (TW)", "GameTW.exe"),
            ("demo-kr", "KR", "Game (KR)", "GameKR.exe"), ("demo-en", "GLOBAL", "Game (Global)", "GameGL.exe"),
            ("demo-ue", "UE5", "Unreal Sample", "UESample.exe"), ("demo-gd", "PC", "Godot Sample", "Godot.exe"),
            ("demo-up", "JP", "Update Demo", "GameJP.exe"),
        ] {
            if !s.instances.iter().any(|x| x.id == id) {
                let mut g = GameInstance::new_generic_template();
                g.id = id.into(); g.server = srv.into(); g.display_name = name.into(); g.executable_name = exe.into();
                s.instances.push(g);
            }
        }
        s.hub_summaries = crate::gui::worker::build_hub_summaries(&s.app_root, &s.instances);
        if let Some(h) = s.hub_summaries.last_mut() { h.game_found = true; h.update_available = true; }
        crate::gui::wait_images_ready(s);
    }),
    ("diag-log-flex", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Log };
            s.diag_subtab = crate::gui::DiagSubTab::Log; s.i18n.set_locale("th");
            s.report = fast_local_report(&s.app_root, &s.instances[0]);
            s.report.is_patched = false; s.report.can_apply_patch = true; s.report.health = HealthLevel::SafeOriginal;
            for i in 1..=14 { s.push_log("INFO", format!("Diagnostic event line #{i} — verifying responsive full-height console")); }
            crate::gui::wait_images_ready(s);
        }
    }),
    ("fresh-setup", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        s.instances.clear(); s.packages.clear(); s.hub_summaries.clear();
        s.settings = LauncherSettings::default(); s.app_bg_image = None;
        crate::gui::wait_images_ready(s);
    }),
    ("instance-dev", |s| {
        if !s.instances.is_empty() {
            s.i18n.set_locale("th");
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.sync_inspect_active_now(); crate::gui::wait_images_ready(s);
        }
    }),
    ("instance-backup", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Backup }; s.i18n.set_locale("th"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("instance-settings", |s| {
        if !s.instances.is_empty() { s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Settings }; s.i18n.set_locale("en-US"); s.sync_inspect_active_now(); crate::gui::wait_images_ready(s); }
    }),
    ("v30-overview-dedup", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v30-bottom-precheck", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.busy = true;
            let mut sp = crate::gui::progress::SurfaceProgress::start("bottom", crate::gui::progress::ProgressTone::Running, "Checking game files & updates...");
            sp.set_progress(0.64, "Checking game files & updates...".into());
            s.set_surface_progress(sp);
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v30-bottom-restore", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Backup };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.busy = true;
            let mut sp = crate::gui::progress::SurfaceProgress::start("bottom", crate::gui::progress::ProgressTone::Reverse, "Restoring original game files...");
            sp.set_progress(0.62, "Restoring original game files...".into());
            s.set_surface_progress(sp);
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v30-bottom-error", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            let mut sp = crate::gui::progress::SurfaceProgress::start("bottom", crate::gui::progress::ProgressTone::Error, "Launch paused: Integrity mismatch detected");
            sp.pct = 0.78;
            sp.transition_hold(crate::gui::progress::ProgressTone::Error, "Launch paused: Integrity mismatch detected".into(), 60_000);
            s.set_surface_progress(sp);
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v30-catalog-progress", |s| {
        s.route = crate::gui::Route::NewInstance; s.catalog_tab = crate::gui::CatalogTab::Instances; s.i18n.set_locale("th");
        s.catalog_recipes = vec![
            CatalogRecipeSummary { id: "demo-install".into(), game_key: "azur-promilia".into(), display_name: "Azur Promilia (CN)".into(), server: "CN".into(), executable_name: "AzurPromilia.exe".into(), package_driver: "addon".into(), recipe_version: "2026.12.02".into(), description: "Downloading manifest & artwork...".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "GitHub Official".into(), source_is_local: false, ..Default::default() },
            CatalogRecipeSummary { id: "demo-cancel".into(), game_key: "ue5-rpg".into(), display_name: "Sample UE5 RPG (Global)".into(), server: "GLOBAL".into(), executable_name: "UE5Game.exe".into(), package_driver: "file_override".into(), recipe_version: "1.4.0".into(), description: "File override localization".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "Community Pool".into(), source_is_local: false, ..Default::default() },
            CatalogRecipeSummary { id: "demo-uninstall".into(), game_key: "unity-action".into(), display_name: "Sample Unity Action (JP)".into(), server: "JP".into(), executable_name: "ActionJP.exe".into(), package_driver: "addon".into(), recipe_version: "2.1.0".into(), description: "Removing cached files...".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "Community Pool".into(), source_is_local: false, ..Default::default() },
            CatalogRecipeSummary { id: "demo-idle".into(), game_key: "godot-vn".into(), display_name: "Godot Indie VN (EN/TH)".into(), server: "PC".into(), executable_name: "IndieVN.exe".into(), package_driver: "file_override".into(), recipe_version: "1.0.5".into(), description: "Ready for 1-click install".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "My Local Repo".into(), source_is_local: true, ..Default::default() },
        ];
        let mut p1 = crate::gui::progress::SurfaceProgress::start("cat:demo-install", crate::gui::progress::ProgressTone::Running, "Installing Instance & verifying files...");
        p1.set_progress(0.68, "Installing Instance & verifying files...".into());
        let mut p2 = crate::gui::progress::SurfaceProgress::start("cat:demo-cancel", crate::gui::progress::ProgressTone::Warning, "Install canceled — finishing temporary cleanup...");
        p2.pct = 0.52; p2.transition_hold(crate::gui::progress::ProgressTone::Warning, "Install canceled — finishing temporary cleanup...".into(), 60_000);
        let mut p3 = crate::gui::progress::SurfaceProgress::start("cat:demo-uninstall", crate::gui::progress::ProgressTone::Reverse, "Uninstalling Instance & removing staging files...");
        p3.set_progress(0.65, "Uninstalling Instance & removing staging files...".into());
        s.set_surface_progress(p1); s.set_surface_progress(p2); s.set_surface_progress(p3);
        crate::gui::wait_images_ready(s);
    }),
    ("v30-packs-progress", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages };
            s.pack_config_tab = crate::gui::PackConfigTab::Languages; s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.discover_entries = vec![
                RegistryEntry { id: "pack-th-live".into(), name: "Thai Localization Pack (Community v2)".into(), engine: "unity".into(), target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(), source_lang: "jp".into(), target_lang: "th".into(), pack_version: "2026.12.03".into(), target_game_version: "3299062".into(), author: "niru".into(), description: String::new(), channel_url: "https://example.com/ch-th.json".into(), master_sha256: None, verified: true, source_label: "GitHub Source".into(), is_local_source: false, ..Default::default() },
                RegistryEntry { id: "pack-en-err".into(), name: "English Clean Pack".into(), engine: "unity".into(), target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(), source_lang: "jp".into(), target_lang: "en".into(), pack_version: "2026.12.01".into(), target_game_version: "3299062".into(), author: "EN-Team".into(), description: String::new(), channel_url: "https://example.com/ch-en.json".into(), master_sha256: None, verified: true, source_label: "GitHub Source".into(), is_local_source: false, ..Default::default() },
                RegistryEntry { id: "pack-kr-idle".into(), name: "Korean Translation Pack".into(), engine: "unity".into(), target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(), source_lang: "jp".into(), target_lang: "kr".into(), pack_version: "2026.12.02".into(), target_game_version: "3299062".into(), author: "KR-Team".into(), description: String::new(), channel_url: "https://example.com/ch-kr.json".into(), master_sha256: None, verified: false, source_label: "GitHub Source".into(), is_local_source: false, ..Default::default() },
            ];
            let mut p1 = crate::gui::progress::SurfaceProgress::start("pack:https://example.com/ch-th.json", crate::gui::progress::ProgressTone::Running, "Downloading & verifying Language Package...");
            p1.set_progress(0.74, "Downloading & verifying Language Package...".into());
            let mut p2 = crate::gui::progress::SurfaceProgress::start("pack:https://example.com/ch-en.json", crate::gui::progress::ProgressTone::Error, "Integrity check failed — discarded staged download");
            p2.pct = 0.85; p2.transition_hold(crate::gui::progress::ProgressTone::Error, "Integrity check failed — discarded staged download".into(), 60_000);
            s.set_surface_progress(p1); s.set_surface_progress(p2);
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v31-mgr-sidebar-pools", |s| {
        s.route = crate::gui::Route::NewInstance; s.catalog_tab = crate::gui::CatalogTab::Instances;
        s.pool_filter = crate::gui::PoolFilter::All; s.i18n.set_locale("th");
        s.local_repos = vec![
            crate::services::local_repo::LocalRepoInfo { slug: "my-local-repo".into(), name: "My Local Repo".into(), index_path: PathBuf::new(), recipe_count: 1 },
            crate::services::local_repo::LocalRepoInfo { slug: "ue5-custom".into(), name: "Custom UE5 Pool".into(), index_path: PathBuf::new(), recipe_count: 1 },
        ];
        s.catalog_recipes = vec![
            CatalogRecipeSummary { id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), display_name: "Azur Promilia (JP)".into(), server: "JP".into(), executable_name: "AzurPromiliaJP.exe".into(), package_driver: "addon".into(), recipe_version: "2026.12.05".into(), description: "Official catalog update ready".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "Imugi Official Pool".into(), source_is_local: false, ..Default::default() },
            CatalogRecipeSummary { id: "azur-promilia-cn".into(), game_key: "azur-promilia".into(), display_name: "Azur Promilia (CN)".into(), server: "CN".into(), executable_name: "AzurPromilia.exe".into(), package_driver: "addon".into(), recipe_version: "2026.12.02".into(), description: "China server configuration".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "Community GitHub Pool".into(), source_is_local: false, ..Default::default() },
            CatalogRecipeSummary { id: "ue5-demo-rpg".into(), game_key: "ue5-rpg".into(), display_name: "Sample UE5 RPG".into(), server: "GLOBAL".into(), executable_name: "UE5RPG.exe".into(), package_driver: "file_override".into(), recipe_version: "1.2.0".into(), description: "User-created Unreal override instance".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "Custom UE5 Pool".into(), source_is_local: true, ..Default::default() },
            CatalogRecipeSummary { id: "indie-vn-th".into(), game_key: "indie-vn".into(), display_name: "Godot Indie VN".into(), server: "PC".into(), executable_name: "IndieVN.exe".into(), package_driver: "file_override".into(), recipe_version: "1.0.0".into(), description: "Personal local translation repo".into(), recipe_file: String::new(), cover_file: None, icon_file: None, source_url: String::new(), source_label: "My Local Repo".into(), source_is_local: true, ..Default::default() },
        ];
        crate::gui::wait_images_ready(s);
    }),
    ("v31-mgr-create-import", |s| {
        s.route = crate::gui::Route::NewInstance; s.catalog_tab = crate::gui::CatalogTab::Create;
        s.i18n.set_locale("th");
        s.local_repos = vec![
            crate::services::local_repo::LocalRepoInfo { slug: "my-local-repo".into(), name: "My Local Repo".into(), index_path: PathBuf::new(), recipe_count: 2 },
            crate::services::local_repo::LocalRepoInfo { slug: "ue5-custom".into(), name: "Custom UE5 Pool".into(), index_path: PathBuf::new(), recipe_count: 1 },
        ];
        s.active_local_repo_slug = "ue5-custom".into();
        s.local_repo_name_input = rune::TextEdit::new("Custom UE5 Pool");
        let mut g = GameInstance::new_generic_template();
        g.id = "stellar-rpg-global".into(); g.display_name = "Stellar Action RPG (Global)".into();
        g.server = "GLOBAL".into(); g.executable_name = "StellarRPG.exe".into();
        g.package_driver = "file_override".into(); g.game_dir = Some("D:\\Games\\StellarRPG".into());
        s.pending_import = Some(crate::services::local_repo::PendingInstanceImport {
            source_kind: "Folder Scan".into(), source_path: "D:\\Games\\StellarRPG".into(),
            instance: g,
            warnings: vec!["Driver is file_override (Experimental generic replacement)".into()],
        });
        crate::gui::wait_images_ready(s);
    }),
    ("v31-overview-clean", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v31-appearance-bg-color", |s| {
        s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::Appearance;
        s.i18n.set_locale("th");
        s.settings.appearance.bg_mode = "color".into();
        s.settings.appearance.bg_color = "#130c1e".into();
        s.settings.appearance.accent = "violet".into();
        crate::gui::wait_images_ready(s);
    }),
    ("v32-overview-wizard-ready", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v32-overview-wizard-setup", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.game_dir = None; s.report.is_patched = false; s.report.can_apply_patch = false;
            s.report.health = HealthLevel::ActionRequired; s.report.warnings.clear();
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v32-packs-direct-mgr", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages };
            s.pack_config_tab = crate::gui::PackConfigTab::Languages; s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false;
            s.discover_entries = vec![
                RegistryEntry { id: "azur-promilia-jp-en-en-niru".into(), name: "Azur Promilia (EN)".into(), engine: "unity".into(), target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(), source_lang: "jp".into(), target_lang: "en".into(), pack_version: "2026.12.05".into(), target_game_version: "3299062".into(), author: "niru".into(), description: String::new(), channel_url: "https://example.com/en.json".into(), master_sha256: None, verified: true, source_label: "GitHub Source".into(), is_local_source: false, ..Default::default() },
                RegistryEntry { id: "azur-promilia-jp-th-th-niru".into(), name: "Azur Promilia (TH)".into(), engine: "unity".into(), target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(), source_lang: "jp".into(), target_lang: "th".into(), pack_version: "2026.12.01".into(), target_game_version: "3299062".into(), author: "niru".into(), description: String::new(), channel_url: "https://example.com/th.json".into(), master_sha256: None, verified: true, source_label: "GitHub Source".into(), is_local_source: false, ..Default::default() },
                RegistryEntry { id: "azur-promilia-jp-kr-community".into(), name: "Korean Translation Pack".into(), engine: "unity".into(), target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(), source_lang: "jp".into(), target_lang: "kr".into(), pack_version: "2026.12.02".into(), target_game_version: "3299062".into(), author: "KR-Team".into(), description: String::new(), channel_url: "https://example.com/kr.json".into(), master_sha256: None, verified: false, source_label: "Community Source".into(), is_local_source: false, ..Default::default() },
            ];
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v32-packs-config-2tab", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages };
            s.pack_config_tab = crate::gui::PackConfigTab::Sources;
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            crate::gui::wait_images_ready(s);
        }
    }),
    ("v32-create-step1-pools", |s| {
        s.route = crate::gui::Route::NewInstance; s.catalog_tab = crate::gui::CatalogTab::Create;
        s.i18n.set_locale("th"); s.pending_import = None;
        s.local_repos = vec![
            crate::services::local_repo::LocalRepoInfo { slug: "built-in-library".into(), name: "Built-in Library".into(), index_path: PathBuf::new(), recipe_count: 3 },
            crate::services::local_repo::LocalRepoInfo { slug: "custom-ue5-library".into(), name: "Custom UE5 Library".into(), index_path: PathBuf::new(), recipe_count: 2 },
            crate::services::local_repo::LocalRepoInfo { slug: "indie-vn-library".into(), name: "Indie VN Library".into(), index_path: PathBuf::new(), recipe_count: 1 },
            crate::services::local_repo::LocalRepoInfo { slug: "personal-mods".into(), name: "Personal Mods".into(), index_path: PathBuf::new(), recipe_count: 0 },
        ];
        s.active_local_repo_slug = "custom-ue5-library".into();
        s.local_repo_name_input = rune::TextEdit::new("Custom UE5 Library");
        s.pending_name_input = rune::TextEdit::new("Stellar Action RPG");
        crate::gui::wait_images_ready(s);
    }),
    ("v32-create-step2-verify", |s| {
        s.route = crate::gui::Route::NewInstance; s.catalog_tab = crate::gui::CatalogTab::Create;
        s.i18n.set_locale("th");
        s.local_repos = vec![
            crate::services::local_repo::LocalRepoInfo { slug: "built-in-library".into(), name: "Built-in Library".into(), index_path: PathBuf::new(), recipe_count: 3 },
            crate::services::local_repo::LocalRepoInfo { slug: "custom-ue5-library".into(), name: "Custom UE5 Library".into(), index_path: PathBuf::new(), recipe_count: 2 },
            crate::services::local_repo::LocalRepoInfo { slug: "indie-vn-library".into(), name: "Indie VN Library".into(), index_path: PathBuf::new(), recipe_count: 1 },
        ];
        s.active_local_repo_slug = "custom-ue5-library".into();
        s.local_repo_name_input = rune::TextEdit::new("Custom UE5 Library");
        if let Ok(pend) = crate::services::local_repo::draft_from_game_name("Stellar Action RPG") {
            s.load_pending_into_editors(pend);
        }
        crate::gui::wait_images_ready(s);
    }),
    ("v33-overview-wizard-unpatched", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false; s.report.can_apply_patch = true; s.report.health = HealthLevel::SafeOriginal;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v33-overview-normal-patched", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = true; s.report.health = HealthLevel::SafePatched;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v33-home-real-art", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v34-wizard-dropdown-open", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false; s.report.can_apply_patch = true; s.report.health = HealthLevel::SafeOriginal;
            s.wiz_pack_dropdown_open = true;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v34-overview-patched", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = true; s.report.health = HealthLevel::SafePatched;
            s.wiz_pack_dropdown_open = false;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v34-packs-clean", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages };
            s.pack_config_tab = crate::gui::PackConfigTab::Languages; s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v34-settings-about", |s| {
        s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::About;
        s.i18n.set_locale("th");
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v35-open-instance-fast", |s| {
        if !s.instances.is_empty() {
            s.i18n.set_locale("th");
            s.open_instance(0, crate::gui::InstanceTab::Overview);
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v35-theme-midnight-blue-solid", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        s.settings.appearance.surface_theme = "midnight".into();
        s.settings.appearance.accent = "blue".into();
        s.settings.appearance.bg_mode = "color".into();
        s.settings.appearance.bg_color = "#080d1a".into();
        s.settings.appearance.grid_columns = 3; s.settings.appearance.card_height = 238;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v35-theme-amoled-emerald-glass", |s| {
        s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::Appearance; s.i18n.set_locale("th");
        s.settings.appearance.surface_theme = "amoled".into();
        s.settings.appearance.accent = "emerald".into();
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("instances/azur-promilia-jp/custom/cover.png".into());
        s.settings.appearance.top_bar_opacity = 58;
        s.settings.appearance.panel_opacity = 56;
        s.settings.appearance.backdrop_dim = 20;
        s.settings.appearance.backdrop_blur = 18;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v35-theme-slate-amber-home", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        s.settings.appearance.surface_theme = "slate".into();
        s.settings.appearance.accent = "amber".into();
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.top_bar_opacity = 62;
        s.settings.appearance.panel_opacity = 60;
        s.settings.appearance.backdrop_dim = 22;
        s.settings.appearance.backdrop_blur = 14;
        s.settings.appearance.grid_columns = 3; s.settings.appearance.card_height = 264;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v35-theme-obsidian-rose-solid", |s| {
        s.route = crate::gui::Route::AppSettings; s.settings_tab = crate::gui::SettingsTab::About; s.i18n.set_locale("th");
        s.settings.appearance.surface_theme = "obsidian".into();
        s.settings.appearance.accent = "rose".into();
        s.settings.appearance.bg_mode = "color".into();
        s.settings.appearance.bg_color = "#1b0d14".into();
        s.settings.appearance.top_bar_opacity = 86;
        s.settings.appearance.panel_opacity = 82;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v35-theme-violet-hero-glass", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false; s.report.can_apply_patch = true; s.report.health = HealthLevel::SafeOriginal;
            s.settings.appearance.surface_theme = "midnight".into();
            s.settings.appearance.accent = "violet".into();
            s.settings.appearance.top_bar_opacity = 54;
            s.settings.appearance.bottom_bar_opacity = 54;
            s.settings.appearance.panel_opacity = 52;
            s.settings.appearance.backdrop_blur = 18;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v35-theme-cyan-mgr-glass", |s| {
        s.route = crate::gui::Route::NewInstance; s.catalog_tab = crate::gui::CatalogTab::Instances; s.i18n.set_locale("th");
        s.settings.appearance.surface_theme = "slate".into();
        s.settings.appearance.accent = "cyan".into();
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.top_bar_opacity = 62;
        s.settings.appearance.panel_opacity = 60;
        s.settings.appearance.backdrop_dim = 26;
        s.settings.appearance.backdrop_blur = 14;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v38-home-app-update-pill", |s| {
        s.route = crate::gui::Route::Home; s.i18n.set_locale("th");
        s.app_update_info = Some(AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
            download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub-v0.4.1-windows-x64.exe".into(),
            sha256: Some("0".repeat(64)), signature_verified: true, notes: "Performance and UI polish".into(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v39-instance-settings", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Settings };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.launcher_running = true;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v39-update-modal", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = true;
            s.report.health = HealthLevel::UpdateDetected;
            s.report.live_base_version = "3299062".into();
            s.report.remote_version = Some("3301000".into());
            s.report.remote_update_available = true;
            s.report.can_launch_safely = false;
            s.update_modal_open = true;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v41-confirm-delete", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Settings };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            let inst = &s.instances[0];
            s.confirm_modal = Some(crate::gui::ConfirmAction::DeleteInstance { id: inst.id.clone(), name: inst.display_name.clone() });
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v41-confirm-mismatch", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false; s.report.can_apply_patch = true; s.report.health = HealthLevel::SafeOriginal;
            s.report.live_base_version = "3350000".into();
            s.confirm_modal = Some(crate::gui::ConfirmAction::PatchBuildMismatch {
                pack_name: "gt-translate (fast channel)".into(),
                pack_build: "3299062".into(),
                game_build: "3350000".into(),
                is_pack_older: true,
                is_binary_overlay: false,
                switch_pack: None,
                convert_via_addon: None,
            });
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v41-play-launcher-open", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.game_running = false; s.report.launcher_running = true; s.report.can_launch_safely = false;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v41-play-game-running", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.game_running = true; s.report.launcher_running = false; s.report.can_launch_safely = false;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v42-stale-backup-tab", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Backup };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = true; s.report.stale_backup_mismatch = true;
            s.report.can_restore = false; s.report.can_apply_patch = false; s.report.can_launch_safely = false;
            s.report.health = HealthLevel::UpdateDetected;
            s.report.live_base_version = "3350000".into();
            s.backup_manifest = Some(backup_service::BackupManifest {
                data_dir: "C:\\DummyGame\\Data".into(), raw_base_version: "3299062".into(), raw_streaming_version: "3299062".into(),
                active_lang: Some("th".into()), commit_started: true, files: Vec::new(),
            });
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v42-stale-backup-modal", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Backup };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = true; s.report.stale_backup_mismatch = true;
            s.report.can_restore = false; s.report.can_apply_patch = false; s.report.can_launch_safely = false;
            s.report.health = HealthLevel::UpdateDetected;
            s.report.live_base_version = "3350000".into();
            s.backup_manifest = Some(backup_service::BackupManifest {
                data_dir: "C:\\DummyGame\\Data".into(), raw_base_version: "3299062".into(), raw_streaming_version: "3299062".into(),
                active_lang: Some("th".into()), commit_started: true, files: Vec::new(),
            });
            s.confirm_modal = Some(crate::gui::ConfirmAction::DiscardStaleBackup {
                backup_build: "3299062".into(), live_build: "3350000".into(),
            });
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v43-overview-wizard-collapsed", |s| {
        if !s.instances.is_empty() {
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.i18n.set_locale("th"); s.sync_inspect_active_now();
            s.report.is_patched = false; s.report.can_apply_patch = true; s.report.health = HealthLevel::SafeOriginal;
            s.settings.show_overview_wizard = false;
            s.reload_images(None); crate::gui::wait_images_ready(s);
        }
    }),
    ("v47-hub-refined", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v47-topbar-loading", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::NewInstance;
        s.catalog_tab = crate::gui::CatalogTab::Instances;
        let mut sp = crate::gui::progress::SurfaceProgress::start("global", crate::gui::progress::ProgressTone::Success, "Loaded Instance Catalog (2 entry/entries)");
        sp.transition_hold(crate::gui::progress::ProgressTone::Success, "Loaded Instance Catalog (2 entry/entries)".into(), 60_000);
        s.set_surface_progress(sp);
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v47-topbar-running", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::NewInstance;
        s.catalog_tab = crate::gui::CatalogTab::Instances;
        s.busy = true;
        let mut sp = crate::gui::progress::SurfaceProgress::start("global", crate::gui::progress::ProgressTone::Running, "Checking Instance Catalog sources...");
        sp.set_progress(0.64, "Checking Instance Catalog sources...".into());
        s.set_surface_progress(sp);
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v47-tools-hub-cards", |s| {
        s.i18n.set_locale("th");
        s.installed_addons = crate::services::addon_service::load_installed_addons(&s.app_root);
        let (avail, _) = crate::services::addon_service::fetch_addon_sources(&s.app_root, &s.settings.effective_addon_sources(&s.app_root));
        s.available_addons = avail;
        if s.installed_addons.is_empty() {
            if let Some(a) = s.available_addons.first().cloned() { s.installed_addons.push(a); }
        }
        s.route = crate::gui::Route::ToolsHub;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v47-tool-workspace-patcher", |s| {
        s.i18n.set_locale("th");
        s.installed_addons = crate::services::addon_service::load_installed_addons(&s.app_root);
        let (avail, _) = crate::services::addon_service::fetch_addon_sources(&s.app_root, &s.settings.effective_addon_sources(&s.app_root));
        s.available_addons = avail;
        if s.installed_addons.is_empty() {
            if let Some(a) = s.available_addons.first().cloned() { s.installed_addons.push(a); }
        }
        s.tool_instance_idx = 0;
        s.route = crate::gui::Route::ToolWorkspace { addon_idx: 0, tab: crate::gui::ToolTab::Workbench };
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v47-settings-sources-tabs", |s| {
        s.i18n.set_locale("th");
        s.open_sources_subtab(crate::gui::SourcesSubTab::Addons);
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v47-settings-addons-clean", |s| {
        s.i18n.set_locale("th");
        s.open_addons_settings();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v49-settings-idle", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::About;
        s.app_update_info = None;
        s.staged_app_update = None;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v49-settings-upd-avail", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::General;
        s.staged_app_update = None;
        s.app_update_info = Some(AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
            download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub-v0.4.1-windows-x64.exe".into(),
            sha256: Some("d420c5e380ce28c05384d31d5acb9cd8ab95d95daf0e73d310950291c59316c2".into()),
            signature_verified: true,
            notes: "Browser tabs + faster updater".into(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v49-settings-upd-ready", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::General;
        s.staged_app_update = Some(crate::services::updater_service::StagedAppUpdate {
            current_exe: std::path::PathBuf::from("imugi-hub.exe"),
            target_exe: std::path::PathBuf::from("imugi-hub.exe"),
            staged_exe: std::path::PathBuf::from("imugi-hub.exe.new"),
            swap_script: std::path::PathBuf::from("apply_update.ps1"),
            version: "0.4.1".into(),
            sha256: "d420c5e380ce28c05384d31d5acb9cd8ab95d95daf0e73d310950291c59316c2".into(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v49-hub-quick-upd", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.staged_app_update = None;
        s.app_update_info = Some(AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
            download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub-v0.4.1-windows-x64.exe".into(),
            sha256: Some("d420c5e380ce28c05384d31d5acb9cd8ab95d95daf0e73d310950291c59316c2".into()),
            signature_verified: true,
            notes: "Browser tabs + faster updater".into(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v50-tools-upd-clean", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::ToolsHub;
        s.staged_app_update = None;
        s.app_update_info = Some(AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
            download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub-v0.4.1-windows-x64.exe".into(),
            sha256: Some("d420c5e380ce28c05384d31d5acb9cd8ab95d95daf0e73d310950291c59316c2".into()),
            signature_verified: true,
            notes: "Verified Release v0.4.1".into(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v50-hub-error-singleline", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        let mut sp = crate::gui::progress::SurfaceProgress::start("global", crate::gui::progress::ProgressTone::Error, "Zip extract failed: Blocked disallowed file\nAt line:16 char:39\n+ CategoryInfo: OperationStopped");
        sp.transition_hold(crate::gui::progress::ProgressTone::Error, "Zip extract failed: Blocked disallowed file\nAt line:16 char:39\n+ CategoryInfo: OperationStopped".into(), 60_000);
        s.set_surface_progress(sp);
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-alerts-home", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.instances.clear();
        let mut g1 = GameInstance::new_generic_template();
        g1.id = "azur-promilia-jp".into(); g1.display_name = "Azur Promilia (JP)".into();
        g1.server = "JP".into(); g1.executable_name = "AzurPromiliaJP.exe".into(); g1.pack_version = "1.0.0".into();
        let mut g2 = GameInstance::new_generic_template();
        g2.id = "azur-promilia-tw".into(); g2.display_name = "Azur Promilia (TW)".into();
        g2.server = "TW".into(); g2.executable_name = "AzurPromiliaTW.exe".into(); g2.pack_version = "1.0.0".into();
        let mut g3 = GameInstance::new_generic_template();
        g3.id = "azur-promilia-kr".into(); g3.display_name = "Azur Promilia (KR)".into();
        g3.server = "KR".into(); g3.executable_name = "AzurPromiliaKR.exe".into(); g3.pack_version = "1.0.0".into();
        s.instances = vec![g1, g2, g3];
        s.hub_summaries = vec![
            crate::gui::HubSummary { game_found: true, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "3330236".into() },
            crate::gui::HubSummary { game_found: true, update_available: true, game_running: false, launcher_running: false, active_lang: Some("th".into()), manifest_ver: "3330236".into() },
            crate::gui::HubSummary { game_found: false, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "-".into() },
        ];
        s.catalog_recipes = vec![CatalogRecipeSummary {
            id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), server: "JP".into(),
            display_name: "Azur Promilia (JP)".into(), executable_name: "AzurPromiliaJP.exe".into(),
            package_driver: "addon".into(), recipe_version: "1.1.0".into(),
            recipe_file: "instances/azur-promilia-jp.json".into(), cover_file: None, icon_file: None, description: "Updated v1.1.0".into(),
            source_url: String::new(), source_label: "Imugi Instances".into(), source_is_local: false, ..Default::default()
        }];
        s.app_update_info = Some(AppUpdateInfo {
            current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
            download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub-v0.4.1-windows-x64.exe".into(),
            sha256: Some("d420c5e380ce28c05384d31d5acb9cd8ab95d95daf0e73d310950291c59316c2".into()),
            signature_verified: true, notes: "Verified Ed25519 Release v0.4.1".into(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-hub-icon-grid", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.settings.appearance.hub_card_style = "icon".into();
        s.settings.appearance.card_height = 238;
        s.settings.appearance.hub_scroll_mode = "vertical".into();
        let existing_jp = s.instances.iter().find(|g| g.id.eq_ignore_ascii_case("azur-promilia-jp")).cloned();
        s.instances.clear();
        for (i, (id, name, srv, exe)) in [
            ("azur-promilia-jp", "Azur Promilia (JP)", "JP", "AzurPromiliaJP.exe"),
            ("azur-promilia-tw", "Azur Promilia (TW)", "TW", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "Azur Promilia (KR)", "KR", "AzurPromiliaKR.exe"),
            ("azur-promilia-cn", "Azur Promilia (CN)", "CN", "AzurPromiliaCN.exe"),
            ("azur-promilia-en", "Azur Promilia (GL)", "", "AzurPromiliaGL.exe"),
            ("azur-promilia-sea", "Azur Promilia (SEA)", "", "AzurPromiliaSEA.exe"),
        ].into_iter().enumerate() {
            let mut g = if i == 0 {
                existing_jp.clone().unwrap_or_else(GameInstance::new_generic_template)
            } else {
                GameInstance::new_generic_template()
            };
            g.id = id.into(); g.display_name = name.into(); g.server = srv.into(); g.executable_name = exe.into();
            s.instances.push(g);
        }
        s.hub_summaries = s.instances.iter().enumerate().map(|(i, _)| crate::gui::HubSummary {
            game_found: i != 5, update_available: i == 1, game_running: i == 2, launcher_running: false, active_lang: None, manifest_ver: "3330236".into(),
        }).collect();
        s.catalog_recipes = vec![CatalogRecipeSummary {
            id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(), server: "JP".into(),
            display_name: "Azur Promilia (JP)".into(), executable_name: "AzurPromiliaJP.exe".into(),
            package_driver: "addon".into(), recipe_version: "1.1.0".into(),
            recipe_file: "instances/azur-promilia-jp.json".into(), cover_file: None, icon_file: None, description: "Updated v1.1.0".into(),
            source_url: String::new(), source_label: "Imugi Instances".into(), source_is_local: false, ..Default::default()
        }];
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-hub-icon-sm", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.settings.appearance.hub_card_style = "icon".into();
        s.settings.appearance.card_height = 200;
        s.settings.appearance.hub_scroll_mode = "vertical".into();
        s.instances.clear();
        for (id, name, srv, exe) in [
            ("azur-promilia-jp", "Azur Promilia (JP)", "JP", "AzurPromiliaJP.exe"),
            ("azur-promilia-tw", "Azur Promilia (TW)", "TW", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "Azur Promilia (KR)", "KR", "AzurPromiliaKR.exe"),
            ("azur-promilia-cn", "Azur Promilia (CN)", "CN", "AzurPromiliaCN.exe"),
            ("azur-promilia-en", "Azur Promilia (GL)", "GL", "AzurPromiliaGL.exe"),
            ("azur-promilia-sea", "Azur Promilia (SEA)", "SEA", "AzurPromiliaSEA.exe"),
            ("azur-promilia-eu", "Azur Promilia (EU)", "EU", "AzurPromiliaEU.exe"),
            ("azur-promilia-na", "Azur Promilia (NA)", "NA", "AzurPromiliaNA.exe"),
        ] {
            let mut g = GameInstance::new_generic_template();
            g.id = id.into(); g.display_name = name.into(); g.server = srv.into(); g.executable_name = exe.into();
            s.instances.push(g);
        }
        s.hub_summaries = s.instances.iter().enumerate().map(|(i, _)| crate::gui::HubSummary {
            game_found: true, update_available: i == 1, game_running: i == 2, launcher_running: false, active_lang: None, manifest_ver: "3330236".into(),
        }).collect();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-hub-icon-lg", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.settings.appearance.hub_card_style = "icon".into();
        s.settings.appearance.card_height = 276;
        s.settings.appearance.hub_scroll_mode = "vertical".into();
        s.instances.clear();
        for (id, name, srv, exe) in [
            ("azur-promilia-jp", "Azur Promilia (JP)", "JP", "AzurPromiliaJP.exe"),
            ("azur-promilia-tw", "Azur Promilia (TW)", "TW", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "Azur Promilia (KR)", "KR", "AzurPromiliaKR.exe"),
            ("azur-promilia-cn", "Azur Promilia (CN)", "CN", "AzurPromiliaCN.exe"),
            ("azur-promilia-en", "Azur Promilia (GL)", "GL", "AzurPromiliaGL.exe"),
            ("azur-promilia-sea", "Azur Promilia (SEA)", "SEA", "AzurPromiliaSEA.exe"),
        ] {
            let mut g = GameInstance::new_generic_template();
            g.id = id.into(); g.display_name = name.into(); g.server = srv.into(); g.executable_name = exe.into();
            s.instances.push(g);
        }
        s.hub_summaries = s.instances.iter().enumerate().map(|(i, _)| crate::gui::HubSummary {
            game_found: true, update_available: i == 1, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "3330236".into(),
        }).collect();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-hub-card-sm", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.settings.appearance.hub_card_style = "card".into();
        s.settings.appearance.card_height = 200;
        s.settings.appearance.hub_scroll_mode = "vertical".into();
        s.instances.clear();
        for (id, name, srv, exe) in [
            ("azur-promilia-jp", "Azur Promilia (JP)", "JP", "AzurPromiliaJP.exe"),
            ("azur-promilia-tw", "Azur Promilia (TW)", "TW", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "Azur Promilia (KR)", "KR", "AzurPromiliaKR.exe"),
            ("azur-promilia-cn", "Azur Promilia (CN)", "CN", "AzurPromiliaCN.exe"),
        ] {
            let mut g = GameInstance::new_generic_template();
            g.id = id.into(); g.display_name = name.into(); g.server = srv.into(); g.executable_name = exe.into();
            s.instances.push(g);
        }
        s.hub_summaries = s.instances.iter().map(|_| crate::gui::HubSummary {
            game_found: true, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "3330236".into(),
        }).collect();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-hub-card-lg", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.settings.appearance.hub_card_style = "card".into();
        s.settings.appearance.card_height = 276;
        s.settings.appearance.hub_scroll_mode = "vertical".into();
        s.instances.clear();
        for (id, name, srv, exe) in [
            ("azur-promilia-jp", "Azur Promilia (JP)", "JP", "AzurPromiliaJP.exe"),
            ("azur-promilia-tw", "Azur Promilia (TW)", "TW", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "Azur Promilia (KR)", "KR", "AzurPromiliaKR.exe"),
        ] {
            let mut g = GameInstance::new_generic_template();
            g.id = id.into(); g.display_name = name.into(); g.server = srv.into(); g.executable_name = exe.into();
            s.instances.push(g);
        }
        s.hub_summaries = s.instances.iter().map(|_| crate::gui::HubSummary {
            game_found: true, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "3330236".into(),
        }).collect();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-hub-slide", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::Home;
        s.settings.appearance.card_height = 238;
        s.settings.appearance.hub_scroll_mode = "horizontal".into();
        s.instances.clear();
        for (id, name, srv, exe) in [
            ("azur-promilia-jp", "Azur Promilia (JP)", "JP", "AzurPromiliaJP.exe"),
            ("azur-promilia-tw", "Azur Promilia (TW)", "TW", "AzurPromiliaTW.exe"),
            ("azur-promilia-kr", "Azur Promilia (KR)", "KR", "AzurPromiliaKR.exe"),
            ("azur-promilia-cn", "Azur Promilia (CN)", "CN", "AzurPromiliaCN.exe"),
            ("azur-promilia-en", "Azur Promilia (GL)", "GL", "AzurPromiliaGL.exe"),
        ] {
            let mut g = GameInstance::new_generic_template();
            g.id = id.into(); g.display_name = name.into(); g.server = srv.into(); g.executable_name = exe.into();
            s.instances.push(g);
        }
        s.hub_summaries = s.instances.iter().map(|_| crate::gui::HubSummary {
            game_found: true, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "3330236".into(),
        }).collect();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-v61-create-form", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::NewInstance;
        s.catalog_tab = crate::gui::CatalogTab::Create;
        let mut g = GameInstance::new_generic_template();
        g.id = "wuthering-waves".into();
        g.game_key = "wuthering-waves".into();
        g.display_name = "Wuthering Waves".into();
        g.server = String::new();
        g.engine = "Unreal Engine".into();
        g.package_driver = "launcher_only".into();
        g.launch_mode = "game".into();
        g.executable_name = "Wuthering Waves.exe".into();
        g.data_dir_name = String::new();
        g.game_dir = Some(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves".into());
        g.game_exe = Some(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves\Wuthering Waves Game\Wuthering Waves.exe".into());
        g.launcher_exe = Some(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves\launcher.exe".into());
        s.load_pending_into_editors(crate::services::local_repo::PendingInstanceImport {
            source_kind: "Folder Scan".into(),
            source_path: r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves".into(),
            instance: g,
            warnings: Vec::new(),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-v61-shortcut-overview", |s| {
        s.i18n.set_locale("th");
        let mut g = GameInstance::new_generic_template();
        g.id = "wuthering-waves".into();
        g.game_key = "wuthering-waves".into();
        g.display_name = "Wuthering Waves".into();
        g.server = String::new();
        g.engine = "Unreal Engine".into();
        g.package_driver = "launcher_only".into();
        g.launch_mode = "game".into();
        g.executable_name = "Wuthering Waves.exe".into();
        g.data_dir_name = String::new();
        g.game_dir = Some(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves".into());
        g.game_exe = Some(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves\Wuthering Waves Game\Wuthering Waves.exe".into());
        s.instances = vec![g];
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves"));
        s.report.game_exe = Some(std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves\Wuthering Waves Game\Wuthering Waves.exe"));
        s.report.health = HealthLevel::SafeOriginal;
        s.report.can_launch_safely = true;
        s.report.can_apply_patch = false;
        s.report.warnings.clear();
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-alerts-settings-general", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::General;
        s.settings.auto_update_instance_on_open = true;
        s.settings.auto_update_and_patch_on_play = true;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-alerts-update-interlock", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() { s.instances.push(GameInstance::new_generic_template()); }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.launcher_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        s.report.live_base_version = "3299062".into();
        s.report.remote_version = Some("3330236".into());
        s.report.remote_update_available = true;
        s.report.is_patched = true;
        s.report.patched_lang = Some("th".into());
        s.report.health = HealthLevel::UpdateDetected;
        s.report.can_launch_safely = false;
        s.report.can_restore = true;
        s.report.warnings = vec!["Game update detected (Remote 3330236 > Local 3299062) while patched. Restore before updating.".into()];
        s.update_modal_open = true;
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-alerts-overlay-danger", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() { s.instances.push(GameInstance::new_generic_template()); }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.live_base_version = "3330236".into();
        s.report.is_patched = false;
        s.report.health = HealthLevel::SafeOriginal;
        s.report.can_launch_safely = true;
        s.report.can_apply_patch = true;
        s.confirm_modal = Some(crate::gui::ConfirmAction::PatchBuildMismatch {
            pack_name: "External Binary Overlay Pack (TH)".into(),
            pack_build: "3299062".into(),
            game_build: "3330236".into(),
            is_pack_older: true,
            is_binary_overlay: true,
            switch_pack: None,
            convert_via_addon: Some(("imugi-toolkit".into(), false)),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v60-setup-amber", |s| {
        s.i18n.set_locale("en-US");
        if s.instances.is_empty() { s.instances.push(GameInstance::new_generic_template()); }
        s.instances[0].game_dir = None;
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.report = fast_local_report(&s.app_root, &s.instances[0]);
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v60-launcher-open-clean", |s| {
        s.i18n.set_locale("en-US");
        if s.instances.is_empty() { s.instances.push(GameInstance::new_generic_template()); }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.launcher_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        s.report.live_base_version = "3330236".into();
        s.report.health = HealthLevel::SafePatched;
        s.report.is_patched = true;
        s.report.patched_lang = Some("th".into());
        s.report.launcher_running = true;
        s.report.can_launch_safely = false;
        s.report.can_apply_patch = false;
        s.report.can_restore = false;
        s.report.warnings.clear();
        s.report.checks = vec![
            SafetyCheck { title: "Game & Launch Target".into(), detail: "Launcher: AZUPRO_JP_Gamelauncher.exe".into(), status: CheckStatus::Pass },
            SafetyCheck { title: "Process Guard".into(), detail: "AZUPRO_JP_Gamelauncher.exe is open (actions paused)".into(), status: CheckStatus::Pass },
        ];
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("v60-mgr-installed-open", |s| {
        s.i18n.set_locale("en-US");
        s.route = crate::gui::Route::NewInstance;
        s.catalog_tab = crate::gui::CatalogTab::Instances;
        if let Some(inst) = s.instances.first().cloned() {
            s.catalog_recipes = vec![
                CatalogRecipeSummary {
                    id: inst.id.clone(), game_key: inst.game_key.clone(), server: inst.effective_server(),
                    display_name: inst.display_name.clone(), executable_name: inst.executable_name.clone(),
                    package_driver: inst.package_driver.clone(), recipe_version: if inst.pack_version.is_empty() { "1.0.1".into() } else { inst.pack_version.clone() },
                    recipe_file: "games/azur-promilia/jp.json".into(), cover_file: None, icon_file: None,
                    description: "Azur Promilia (JP) · Installed with bundled artwork".into(),
                    source_url: String::new(), source_label: "Imugi Instances".into(), source_is_local: false, ..Default::default()
                },
                CatalogRecipeSummary {
                    id: "azur-promilia-kr".into(), game_key: "azur-promilia".into(), server: "KR".into(),
                    display_name: "Azur Promilia (KR)".into(), executable_name: "AzurPromiliaKR.exe".into(),
                    package_driver: "addon".into(), recipe_version: "1.0.1".into(),
                    recipe_file: "games/azur-promilia/kr.json".into(), cover_file: None, icon_file: None,
                    description: "Azur Promilia (KR) · Ready to install".into(),
                    source_url: String::new(), source_label: "Imugi Instances".into(), source_is_local: false, ..Default::default()
                },
            ];
        }
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-alerts-packs-patched", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() {
            let mut g = GameInstance::new_generic_template();
            g.id = "azur-promilia-jp".into(); g.display_name = "Azur Promilia (JP)".into();
            g.server = "JP".into(); g.executable_name = "AzurPromiliaJP.exe".into();
            g.active_pack_id = Some("azur-promilia-jp-th-gt-translate".into());
            s.instances.push(g);
        } else {
            s.instances[0].active_pack_id = Some("azur-promilia-jp-th-gt-translate".into());
        }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Packages };
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.live_base_version = "3330236".into();
        s.report.is_patched = true;
        s.report.patched_lang = Some("th".into());
        s.report.health = HealthLevel::SafePatched;
        s.report.can_launch_safely = true;
        s.report.can_restore = true;
        s.packages = vec![
            crate::services::package_store::ModPackage {
                schema_version: "imugi-pack-v2".into(), id: "azur-promilia-jp-th-gt-translate".into(),
                name: "Azur Promilia (JP) - TH · gt-translate".into(), author: "NiRU".into(),
                target_instance_id: s.instances[0].id.clone(), game_id: s.instances[0].id.clone(),
                game_key: s.instances[0].game_key.clone(), game_exe: s.instances[0].executable_name.clone(),
                server: s.instances[0].effective_server(), binding_mode: "explicit".into(),
                source_lang: "jp".into(), target_lang: "th".into(), pack_version: "2026.12.03".into(),
                target_game_version: "3299062".into(), supported_game_versions: vec![], use_thai_shaper: true,
                master_path: Some("pack/translation_master.json".into()), override_dir: None,
                fonts_dir: Some("pack/fonts".into()), channel_url: None, master_sha256: Some("oldsha".into()),
                translation_source: Some("gt-translate".into()), description: "Selected active Thai pack".into(),
                min_hub_version: None, required_features: Vec::new(),
            },
            crate::services::package_store::ModPackage {
                schema_version: "imugi-pack-v2".into(), id: "azur-promilia-jp-th-community".into(),
                name: "Azur Promilia (JP) - TH · Community Alt".into(), author: "Community".into(),
                target_instance_id: s.instances[0].id.clone(), game_id: s.instances[0].id.clone(),
                game_key: s.instances[0].game_key.clone(), game_exe: s.instances[0].executable_name.clone(),
                server: s.instances[0].effective_server(), binding_mode: "explicit".into(),
                source_lang: "jp".into(), target_lang: "th".into(), pack_version: "1.0.0".into(),
                target_game_version: "3330236".into(), supported_game_versions: vec![], use_thai_shaper: true,
                master_path: Some("pack/translation_master.json".into()), override_dir: None,
                fonts_dir: Some("pack/fonts".into()), channel_url: None, master_sha256: Some("altold".into()),
                translation_source: Some("community".into()), description: "Secondary non-selected pack".into(),
                min_hub_version: None, required_features: Vec::new(),
            },
        ];
        s.discover_entries = vec![
            RegistryEntry {
                id: "azur-promilia-jp-th-gt-translate".into(), name: "Azur Promilia (JP) - TH · gt-translate".into(),
                author: "NiRU".into(), verified: true, engine: "Unity IL2CPP".into(),
                target_instance_id: s.instances[0].id.clone(), game_key: s.instances[0].game_key.clone(),
                game_exe: s.instances[0].executable_name.clone(), source_lang: "jp".into(), target_lang: "th".into(),
                target_game_version: "3330236".into(), pack_version: "2026.12.04".into(),
                server: s.instances[0].effective_server(), description: "Updated for Build 3330236".into(),
                channel_url: "https://example.com/gt.channel.json".into(), master_sha256: Some("newsha".into()),
                source_label: "Imugi Language Packs".into(), is_local_source: false, ..Default::default()
            },
            RegistryEntry {
                id: "azur-promilia-jp-th-community".into(), name: "Azur Promilia (JP) - TH · Community Alt".into(),
                author: "Community".into(), verified: true, engine: "Unity IL2CPP".into(),
                target_instance_id: s.instances[0].id.clone(), game_key: s.instances[0].game_key.clone(),
                game_exe: s.instances[0].executable_name.clone(), source_lang: "jp".into(), target_lang: "th".into(),
                target_game_version: "3330236".into(), pack_version: "1.1.0".into(),
                server: s.instances[0].effective_server(), description: "Community update v1.1.0".into(),
                channel_url: "https://example.com/alt.channel.json".into(), master_sha256: Some("altnew".into()),
                source_label: "Imugi Language Packs".into(), is_local_source: false, ..Default::default()
            },
        ];
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-v57-overlay-warning", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() {
            let mut g = GameInstance::new_generic_template();
            g.id = "azur-promilia-jp".into(); g.display_name = "Azur Promilia (JP)".into();
            g.server = "JP".into(); g.executable_name = "AzurPromiliaJP.exe".into();
            s.instances.push(g);
        }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.launcher_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        s.report.live_base_version = "3330236".into();
        s.report.is_patched = false;
        s.report.game_running = false;
        s.report.launcher_running = false;
        s.report.health = HealthLevel::SafeOriginal;
        s.report.can_launch_safely = true;
        s.report.can_apply_patch = true;
        s.confirm_modal = Some(crate::gui::ConfirmAction::PatchBuildMismatch {
            pack_name: "External Binary Overlay Pack (TH)".into(),
            pack_build: "3299062".into(),
            game_build: "3330236".into(),
            is_pack_older: true,
            is_binary_overlay: true,
            switch_pack: None,
            convert_via_addon: Some(("imugi-toolkit".into(), false)),
        });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-v57-playing-locked", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() {
            let mut g = GameInstance::new_generic_template();
            g.id = "azur-promilia-jp".into(); g.display_name = "Azur Promilia (JP)".into();
            g.server = "JP".into(); g.executable_name = "AzurPromiliaJP.exe".into();
            g.launcher_exe_name = "AZUPRO_JP_Gamelauncher.exe".into();
            s.instances.push(g);
        }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.settings.show_overview_wizard = false;
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.game_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP\AzurPromiliaJP.exe"));
        s.report.launcher_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        s.report.live_base_version = "3330236".into();
        s.report.is_patched = true;
        s.report.patched_lang = Some("th".into());
        s.report.game_running = true;
        s.report.launcher_running = false;
        s.report.health = HealthLevel::SafePatched;
        s.report.can_launch_safely = false;
        s.report.can_apply_patch = false;
        s.report.can_restore = false;
        s.report.warnings = vec!["AzurPromiliaJP.exe is running. Close the game before patching, restoring, or refreshing.".into()];
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-v57-launcher-wait", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() {
            let mut g = GameInstance::new_generic_template();
            g.id = "azur-promilia-jp".into(); g.display_name = "Azur Promilia (JP)".into();
            g.server = "JP".into(); g.executable_name = "AzurPromiliaJP.exe".into();
            g.launcher_exe_name = "AZUPRO_JP_Gamelauncher.exe".into();
            s.instances.push(g);
        }
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.settings.show_overview_wizard = true;
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.game_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP\AzurPromiliaJP.exe"));
        s.report.launcher_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        s.report.live_base_version = "3299062".into();
        s.report.is_patched = false;
        s.report.game_running = false;
        s.report.launcher_running = true;
        s.report.health = HealthLevel::SafeOriginal;
        s.report.can_launch_safely = false;
        s.report.can_apply_patch = false;
        s.report.can_restore = false;
        s.report.warnings = vec!["AZUPRO_JP_Gamelauncher.exe is open. Close the Official Launcher completely before patching, restoring, or refreshing.".into()];
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("demo-v57-refreshed-3330236", |s| {
        s.i18n.set_locale("th");
        if s.instances.is_empty() {
            let mut g = GameInstance::new_generic_template();
            g.id = "azur-promilia-jp".into(); g.display_name = "Azur Promilia (JP)".into();
            g.server = "JP".into(); g.executable_name = "AzurPromiliaJP.exe".into();
            g.launcher_exe_name = "AZUPRO_JP_Gamelauncher.exe".into();
            g.package_driver = "addon".into(); g.patcher_addon = Some("imugi-toolkit".into()); g.author = "NiRU".into();
            g.active_pack_id = Some("azur-promilia-jp-th-gt-translate".into());
            s.instances.push(g);
        } else {
            s.instances[0].active_pack_id = Some("azur-promilia-jp-th-gt-translate".into());
            s.instances[0].package_driver = "addon".into();
            s.instances[0].patcher_addon = Some("imugi-toolkit".into());
        }
        let mock_pack_dir = s.app_root.join("packages").join("azur-promilia-jp-th-gt-translate").join("pack");
        let _ = std::fs::create_dir_all(&mock_pack_dir);
        let _ = std::fs::write(mock_pack_dir.join("translation_master.json"), b"{}");
        s.active_idx = 0;
        s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
        s.settings.show_overview_wizard = true;
        s.report.game_dir = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP"));
        s.report.game_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP\AzurPromiliaJP.exe"));
        s.report.launcher_exe = Some(std::path::PathBuf::from(r"C:\YostarGames\AZUPRO_JP_Gamelauncher\AZUPRO_JP_Gamelauncher.exe"));
        s.report.live_base_version = "3330236".into();
        s.report.is_patched = false;
        s.report.game_running = false;
        s.report.launcher_running = false;
        s.report.health = HealthLevel::SafeOriginal;
        s.report.can_launch_safely = true;
        s.report.can_apply_patch = true;
        s.report.can_restore = false;
        s.report.warnings.clear();
        s.packages = vec![
            crate::services::package_store::ModPackage {
                schema_version: "imugi-pack-v2".into(), id: "azur-promilia-jp-th-gt-translate".into(),
                name: "Azur Promilia (JP) - TH · gt-translate (fast channel)".into(), author: "NiRU".into(),
                target_instance_id: s.instances[0].id.clone(), game_id: s.instances[0].id.clone(),
                game_key: s.instances[0].game_key.clone(), game_exe: s.instances[0].executable_name.clone(),
                server: s.instances[0].effective_server(), binding_mode: "explicit".into(),
                source_lang: "jp".into(), target_lang: "th".into(), pack_version: "2026.12.04".into(),
                target_game_version: "3330236".into(), supported_game_versions: vec![], use_thai_shaper: true,
                master_path: Some("pack/translation_master.json".into()), override_dir: None,
                fonts_dir: Some("pack/fonts".into()), channel_url: None, master_sha256: None,
                translation_source: Some("gt-translate".into()), description: "Ready for Build 3330236".into(),
                min_hub_version: None, required_features: Vec::new(),
            },
        ];
        s.master_stats = Some(crate::services::game_assets::MasterStats { total: 72_665, translated: 72_665 });
        s.reload_images(None); crate::gui::wait_images_ready(s);
    }),
    ("eula-risk-th", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::Sources;
        s.sources_subtab = crate::gui::SourcesSubTab::Addons;
        s.settings.third_party_risk_accepted = false;
        s.settings.third_party_risk_version = 0;
        s.third_party_risk_checked = false;
        s.third_party_risk_modal = Some(crate::gui::PendingThirdPartyAction::AddAddonSourceUrl(
            "https://example.com/community-addons.json".into(),
        ));
        crate::gui::wait_images_ready(s);
    }),
    ("eula-risk-en", |s| {
        s.i18n.set_locale("en-US");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::Sources;
        s.sources_subtab = crate::gui::SourcesSubTab::Addons;
        s.settings.third_party_risk_accepted = false;
        s.settings.third_party_risk_version = 0;
        s.third_party_risk_checked = true;
        s.third_party_risk_modal = Some(crate::gui::PendingThirdPartyAction::AddAddonSourceUrl(
            "https://example.com/community-addons.json".into(),
        ));
        crate::gui::wait_images_ready(s);
    }),
    ("addons-clean-th", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AddonManager;
        s.addon_mgr_tab = crate::gui::AddonManagerTab::Addons;
        s.addon_updates_view = false;
        let official_url = crate::services::settings_service::official_addons_catalog_url()
            .unwrap_or_else(|| "https://raw.githubusercontent.com/NiRUNELEM/imugi-addons/main/addons_catalog.json".into());
        let official_installed = crate::services::addon_service::AddonManifest {
            id: "imugi-toolkit".into(),
            name: "Imugi Toolkit".into(),
            addon_type: "toolkit".into(),
            version: "1.1.0".into(),
            author: "NiRU".into(),
            spec: "imugi-addon-v1".into(),
            engines: vec!["yooasset_v231".into(), "godot_csv_json".into()],
            exe_rel: "bin/imugi-toolkit.exe".into(),
            exe_sha256: "a".repeat(64),
            bundle_url: String::new(),
            bundle_sha256: String::new(),
            bundle_sig_url: None,
            bundle_pubkey_hex: None,
            cover_file: None,
            icon_file: None,
            description: "Official headless extractor and patcher toolkit".into(),
            actions: Vec::new(),
            inputs: Vec::new(),
            source_url: official_url.clone(),
            source_label: "Official Add-ons".into(),
        };
        let mut official_avail = official_installed.clone();
        official_avail.version = "1.2.0".into();
        let third_party_avail = crate::services::addon_service::AddonManifest {
            id: "community-helper".into(),
            name: "Community Font Helper".into(),
            addon_type: "toolkit".into(),
            version: "0.4.2".into(),
            author: "Community".into(),
            spec: "imugi-addon-v1".into(),
            engines: vec!["generic".into()],
            exe_rel: "bin/helper.exe".into(),
            exe_sha256: "b".repeat(64),
            bundle_url: "https://example.com/community-helper.imugi-addon.zip".into(),
            bundle_sha256: "c".repeat(64),
            bundle_sig_url: None,
            bundle_pubkey_hex: None,
            cover_file: None,
            icon_file: None,
            description: "Community font utilities (sandboxed worker)".into(),
            actions: Vec::new(),
            inputs: Vec::new(),
            source_url: "https://example.com/addons_catalog.json".into(),
            source_label: "Community Pool".into(),
        };
        s.installed_addons = vec![official_installed];
        s.available_addons = vec![official_avail, third_party_avail];
        s.busy = false;
        crate::gui::wait_images_ready(s);
    }),
    ("tool-inline-update-th", |s| {
        s.i18n.set_locale("th");
        let snap_root = std::env::temp_dir().join("imugi_snap_tool_inline_upd");
        let bin_path = crate::services::addon_service::addon_dir(&snap_root, "imugi-toolkit").join("bin").join("imugi-toolkit.exe");
        if let Some(parent) = bin_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&bin_path, b"MZ-snap");
        s.app_root = snap_root;
        if s.instances.is_empty() {
            let mut g = GameInstance::new_generic_template();
            g.id = "azur-promilia-jp".into();
            g.display_name = "Azur Promilia (JP)".into();
            g.server = "JP".into();
            g.executable_name = "AzurPromiliaJP.exe".into();
            s.instances.push(g);
        }
        let official_url = crate::services::settings_service::official_addons_catalog_url()
            .unwrap_or_else(|| "https://raw.githubusercontent.com/NiRUNELEM/imugi-addons/main/addons_catalog.json".into());
        let installed = crate::services::addon_service::AddonManifest {
            id: "imugi-toolkit".into(),
            name: "Imugi Toolkit".into(),
            addon_type: "toolkit".into(),
            version: "1.1.0".into(),
            author: "NiRU".into(),
            spec: "imugi-addon-v1".into(),
            engines: vec!["yooasset_v231".into()],
            exe_rel: "bin/imugi-toolkit.exe".into(),
            exe_sha256: "a".repeat(64),
            bundle_url: String::new(),
            bundle_sha256: String::new(),
            bundle_sig_url: None,
            bundle_pubkey_hex: None,
            cover_file: None,
            icon_file: None,
            description: "Official headless extractor and patcher toolkit".into(),
            actions: vec![
                crate::services::addon_service::AddonAction {
                    id: "extract".into(),
                    label: "Extract Game Text".into(),
                    description: "Scan game assets and write translation_origin.json".into(),
                    args: vec!["extract".into()],
                    primary: true,
                    step: Some(1),
                    label_th: Some("แตกข้อความจากตัวเกม".into()),
                    description_th: Some("สแกนไฟล์เกมและสร้าง translation_origin.json".into()),
                    output_file: None,
                },
                crate::services::addon_service::AddonAction {
                    id: "patch".into(),
                    label: "Build & Patch".into(),
                    description: "Compile translation_master.json into game files".into(),
                    args: vec!["patch".into()],
                    primary: false,
                    step: Some(2),
                    label_th: Some("ประกอบและแพทช์ภาษา".into()),
                    description_th: Some("คอมไพล์ไฟล์แปลลงในโฟลเดอร์เกม".into()),
                    output_file: None,
                },
            ],
            inputs: Vec::new(),
            source_url: official_url.clone(),
            source_label: "Official Add-ons".into(),
        };
        let mut avail = installed.clone();
        avail.version = "1.2.0".into();
        s.installed_addons = vec![installed];
        s.available_addons = vec![avail];
        s.tool_instance_idx = 0;
        s.tool_selected_action_id = "extract".into();
        s.route = crate::gui::Route::ToolWorkspace { addon_idx: 0, tab: crate::gui::ToolTab::Workbench };
        let mut sp = crate::gui::progress::SurfaceProgress::start(
            "addon:imugi-toolkit",
            crate::gui::progress::ProgressTone::Running,
            "กำลังอัปเดต Imugi Toolkit เป็น v1.2.0...",
        );
        sp.set_progress(0.62, "กำลังอัปเดต Imugi Toolkit เป็น v1.2.0...".into());
        s.set_surface_progress(sp);
        s.busy = true;
        crate::gui::wait_images_ready(s);
    }),
    ("wiz-addon-req-expanded", |s| setup_wiz_addon_req_scene(s, 3)),
    ("wiz-addon-req-collapsed", |s| setup_wiz_addon_req_scene(s, 2)),
    ("create-instance-clean", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::NewInstance;
        s.catalog_tab = crate::gui::CatalogTab::Create;
        s.pending_import = None;
        s.pending_form_error = None;
        s.pending_name_input = rune::TextEdit::new("Azur Promilia");
        s.pending_server_input = rune::TextEdit::new("JP");
        s.pending_exe_input = rune::TextEdit::new("AzurPromiliaJP.exe");
        s.pending_data_dir_input = rune::TextEdit::new("AzurPromiliaJP_Data");
        s.pending_driver = "addon".into();
        s.pending_custom_addon_mode = false;
        s.pending_patcher_addon_input = rune::TextEdit::new("imugi-toolkit");
        s.pending_editor_mode = crate::gui::ToolTargetEditorMode::Split;
        s.sync_pending_form_to_json();
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("import-instance-tab", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::NewInstance;
        s.catalog_tab = crate::gui::CatalogTab::Import;
        s.pending_form_error = None;
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("appearance-blur-buttons", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::Appearance;
        s.settings.appearance.surface_theme = "midnight".into();
        s.settings.appearance.accent = "violet".into();
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.top_bar_opacity = 68;
        s.settings.appearance.bottom_bar_opacity = 68;
        s.settings.appearance.panel_opacity = 60;
        s.settings.appearance.button_opacity = 92;
        s.settings.appearance.backdrop_dim = 20;
        s.settings.appearance.backdrop_blur = 14;
        s.settings.appearance.corner_radius = 10;
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("app-settings-theme", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::Appearance;
        s.appearance_subtab = crate::gui::AppearanceSubTab::Theme;
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.backdrop_dim = 24;
        s.settings.appearance.backdrop_blur = 0;
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("app-settings-bg", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::Appearance;
        s.appearance_subtab = crate::gui::AppearanceSubTab::Theme;
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.backdrop_dim = 24;
        s.settings.appearance.backdrop_blur = 14;
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("app-settings-surfaces", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::Appearance;
        s.appearance_subtab = crate::gui::AppearanceSubTab::Surfaces;
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.backdrop_dim = 24;
        s.settings.appearance.backdrop_blur = 0;
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("app-settings-about", |s| {
        s.i18n.set_locale("th");
        s.route = crate::gui::Route::AppSettings;
        s.settings_tab = crate::gui::SettingsTab::About;
        s.settings.appearance.bg_mode = "image".into();
        s.settings.appearance.app_bg_path = Some("assets/default_cover.png".into());
        s.settings.appearance.backdrop_dim = 24;
        s.settings.appearance.backdrop_blur = 0;
        s.reload_images(None);
        crate::gui::wait_images_ready(s);
    }),
    ("demo-update-unpatched", |s| {
        if !s.instances.is_empty() {
            s.i18n.set_locale("th");
            s.active_idx = 0;
            s.route = crate::gui::Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
            s.sync_inspect_active_now();
            s.backup_manifest = None;
            s.report.is_patched = false;
            s.report.patched_lang = None;
            s.report.stale_backup_mismatch = false;
            s.report.remote_update_available = true;
            s.report.health = HealthLevel::UpdateDetected;
            s.report.can_launch_safely = true;
            s.report.can_restore = false;
            s.report.game_running = false;
            s.report.launcher_running = false;
            if s.report.game_dir.is_none() {
                s.report.game_dir = Some(PathBuf::from("C:\\Games\\DemoGame"));
            }
            if s.report.launcher_exe.is_none() {
                s.report.launcher_exe = Some(PathBuf::from("C:\\Games\\DemoGame\\Launcher.exe"));
            }
            s.report.live_base_version = "3299062".into();
            s.report.remote_version = Some("3330236".into());
            s.report.warnings = vec![
                "Game update available (Server 3330236 > Local 3299062). Update via Official Launcher before patching.".into(),
            ];
            s.reload_images(None);
            crate::gui::wait_images_ready(s);
        }
    }),
];


#[cfg(test)]
#[path = "silent_tests.rs"]
mod silent_tests;
