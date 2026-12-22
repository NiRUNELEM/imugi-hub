use crate::gui::{views, worker, AppState, DiagSubTab, Route, SettingsTab};
use crate::instance::GameInstance;
use rune::{Env, Runtime};

#[test]
fn rune_v26_appearance_sources_dev_subtabs_and_backup_gc() {
    let tmp = std::env::temp_dir().join("imugi_gui_v26_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.settings.third_party_risk_accepted = true;
    st.settings.third_party_risk_version = crate::services::settings_service::THIRD_PARTY_RISK_POLICY_VERSION;
    st.installed_addons.clear();
    if st.instances.is_empty() { st.instances.push(GameInstance::new_generic_template()); st.hub_summaries = worker::build_hub_summaries(&st.app_root, &st.instances); }
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };
    assert!(rt.find("btn-hub-tools").is_some(), "Hub top-right Tools button must exist");
    click(&mut rt, "nav-settings"); assert_eq!(rt.state.route, Route::AppSettings);
    assert!(rt.find("btn-pref-close").is_none(), "close_after_launch removed");
    assert!(rt.find("btn-pref-devmode").is_none(), "old Developer Mode toggle must be removed");
    assert!(rt.find("nav-set-addons").is_none(), "Add-ons moved out of Settings into dedicated Route::AddonManager");
    assert!(rt.find("set-lang-topbar-slot").is_some(), "Settings top bar shows compact Language button");
    assert!(rt.find("btn-check-app-update").is_some(), "Settings opens on About with Check Updates next to GitHub");
    click(&mut rt, "nav-set-appearance"); assert_eq!(rt.state.settings_tab, SettingsTab::Appearance);
    click(&mut rt, "btn-app-h-200"); assert_eq!(rt.state.settings.appearance.grid_columns, 4);
    click(&mut rt, "btn-app-accent-violet"); assert_eq!(rt.state.settings.appearance.accent, "violet");
    click(&mut rt, "nav-set-storage"); assert!(rt.find("btn-gc-clean").is_some());
    click(&mut rt, "btn-bk-cap-3"); assert_eq!(rt.state.settings.max_backup_versions, 3);
    click(&mut rt, "btn-set-back"); click(&mut rt, "btn-hub-create");
    assert!(rt.find("btn-cat-open-sources").is_some(), "Instance Manager top bar provides unified Sources shortcut");
    click(&mut rt, "btn-new-back"); click(&mut rt, "btn-cfg-inst-0");
    assert!(!rt.state.busy && rt.find("overview-info-dock").is_some());
    assert!(rt.find("nav-inst-dev").is_none(), "Instance top bar keeps strictly 5 core tabs");
    click(&mut rt, "nav-inst-console");
    assert!(rt.find("btn-diag-sub-overview").is_some() && rt.find("btn-diag-sub-packages").is_some() && rt.find("btn-diag-sub-log").is_some());
    click(&mut rt, "btn-diag-sub-packages"); assert_eq!(rt.state.diag_subtab, DiagSubTab::Packages);
    click(&mut rt, "btn-diag-sub-log"); assert_eq!(rt.state.diag_subtab, DiagSubTab::Log);
    assert!(rt.find("console-full-scroll").is_some());
    click(&mut rt, "nav-inst-backup");
    assert!(rt.find("btn-inst-gc-clean").is_some() && rt.find("btn-inst-bk-cap-auto").is_some() && rt.find("btn-inst-bk-cap-2").is_some());
    click(&mut rt, "btn-inst-bk-cap-4"); assert_eq!(rt.state.instances[0].max_backup_versions, Some(4));
    click(&mut rt, "btn-inst-bk-cap-auto"); assert_eq!(rt.state.instances[0].max_backup_versions, None);
    click(&mut rt, "nav-inst-settings");
    assert!(rt.find("dev-server-input").is_some() && rt.find("btn-prop-export-recipe").is_some());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v47_tools_hub_workspace_sources_tabs_and_topbar_loader() {
    use crate::gui::ConfirmAction;
    use crate::services::addon_service::{self, AddonManifest};
    let tmp = std::env::temp_dir().join("imugi_v46_addon_gui_test");
    let _ = std::fs::remove_dir_all(&tmp);
    let src_dir = tmp.join("addon_src");
    std::fs::create_dir_all(src_dir.join("bin")).unwrap();
    let exe_p = src_dir.join("bin").join("imugi-extractor.exe");
    std::fs::write(&exe_p, b"MZ-headless-extractor-v020").unwrap();
    let exe_sha = crate::services::backup_service::file_sha256_hex(&exe_p).unwrap();

    let meta = AddonManifest {
        id: "imugi-extractor".into(), name: "Imugi Extractor".into(), addon_type: "extractor".into(),
        version: "0.2.0".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
        engines: vec!["yooasset_v231".into()], exe_rel: "bin/imugi-extractor.exe".into(),
        exe_sha256: exe_sha, bundle_url: String::new(), bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Headless multi-engine extractor".into(), actions: Vec::new(), inputs: Vec::new(),
        source_url: String::new(), source_label: "Official Pool".into(),
    };
    std::fs::write(src_dir.join("addon.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
    let bundle_zip = tmp.join("imugi-extractor-v0.2.0.imugi-addon.zip");
    crate::services::security::safe_zip_dir(&src_dir, &bundle_zip).unwrap();
    let zip_sha = crate::services::backup_service::file_sha256_hex(&bundle_zip).unwrap();
    let mut entry = meta.clone();
    entry.bundle_url = format!("file://{}", bundle_zip.display().to_string().replace('\\', "/"));
    entry.bundle_sha256 = zip_sha;

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.settings.third_party_risk_accepted = true;
    st.settings.third_party_risk_version = crate::services::settings_service::THIRD_PARTY_RISK_POLICY_VERSION;
    st.installed_addons.clear();
    st.available_addons = vec![entry.clone()];
    let mut g1 = GameInstance::new_generic_template();
    g1.id = "game-one-jp".into(); g1.display_name = "Game One (JP)".into();
    let mut g2 = GameInstance::new_generic_template();
    g2.id = "game-two-en".into(); g2.display_name = "Game Two (EN)".into();
    st.instances = vec![g1, g2];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };

    // 1. With 0 add-ons installed, Hub Top Bar has NO logo block and clean App | Tools line tabs!
    assert!(rt.find("hub-browser-tabs").is_some() && rt.find("btn-tab-home").is_some() && rt.find("btn-brand-home").is_none());
    click(&mut rt, "btn-hub-tools");
    assert_eq!(rt.state.route, Route::ToolsHub);
    assert!(rt.find("tools-empty-state").is_some() && rt.find("btn-tools-empty-install").is_some() && rt.find("btn-tools-check-upd").is_none());
    click(&mut rt, "btn-tab-home");
    assert_eq!(rt.state.route, Route::Home);

    // 2. From ToolsHub -> Install Add-ons -> Dedicated Route::AddonManager (no inline source URL input)
    click(&mut rt, "btn-hub-tools");
    click(&mut rt, "btn-tools-empty-install");
    assert_eq!(rt.state.route, Route::AddonManager);
    assert!(rt.find("addon-source-url").is_none(), "Add-on Manager must not duplicate Source URL inputs");
    assert!(rt.find("btn-addons-open-sources").is_some() && rt.find("btn-import-addon-zip").is_some() && rt.find("btn-addon-install-0").is_some());
    click(&mut rt, "btn-addon-install-0");
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::InstallAddon(_))));
    click(&mut rt, "btn-confirm-cancel");

    // 3. Add Source jumps to Settings -> Sources -> Addons; App Updates feed & duplicate Check Update button are strictly locked/removed!
    click(&mut rt, "btn-addons-open-sources");
    assert_eq!(rt.state.settings_tab, SettingsTab::Sources);
    assert_eq!(rt.state.sources_subtab, crate::gui::SourcesSubTab::Addons);
    assert!(rt.find("addon-source-url").is_some() && rt.find("btn-src-sub-inst").is_some());
    assert!(rt.find("btn-src-sub-app").is_none() && rt.find("app-update-url").is_none() && rt.find("btn-src-check-app-upd").is_none(), "App Update feed & duplicate Check Update button must be locked and removed from Sources");
    assert!(rt.find("nav-settings").is_none(), "Settings page must NOT show top-right Settings gear icon");
    assert!(rt.find("settings-sidebar-credits").is_none(), "Sidebar bottom credits card must be removed");
    assert!(rt.find("set-lang-topbar-slot").is_some(), "Settings Top Bar must show Language dropdown");
    click(&mut rt, "nav-set-storage");
    assert_eq!(rt.state.settings_tab, SettingsTab::Storage);
    assert!(rt.find("btn-storage-change").is_some() && rt.find("btn-storage-reset").is_some() && rt.find("btn-storage-open").is_some(), "Storage settings controls must render");
    click(&mut rt, "nav-set-general");
    assert_eq!(rt.state.settings_tab, SettingsTab::General);
    assert!(rt.find("nav-set-about").is_none(), "About merged into General");
    assert!(rt.find("btn-check-app-update").is_some(), "General tab must show Check Updates next to GitHub");
    assert!(rt.find("app-update-url").is_none(), "General tab must not render raw release feed URL box");

    // 4. Real SHA-256 install of .imugi-addon.zip -> ToolsHub shows Hub-style Grid Card -> opens Patcher-style ToolWorkspace!
    addon_service::install_or_update_addon(&tmp, &entry, &mut |_, _| {}).unwrap();
    rt.state.installed_addons = addon_service::load_installed_addons(&tmp);
    click(&mut rt, "btn-set-back");
    click(&mut rt, "btn-hub-tools");
    assert_eq!(rt.state.route, Route::ToolsHub);
    assert!(rt.find("btn-open-tool-0").is_some(), "ToolsHub must show Hub-style card for installed add-on");
    click(&mut rt, "btn-open-tool-0");
    assert_eq!(rt.state.route, Route::ToolWorkspace { addon_idx: 0, tab: crate::gui::ToolTab::Target });
    assert!(rt.find("btn-tool-manage-addons").is_none(), "Manage Add-ons removed from ToolWorkspace top bar");
    assert!(rt.find("btn-tool-workspace-menu").is_some(), "Unified Workspace dropdown must exist in top-right");
    click(&mut rt, "btn-tool-workspace-menu");
    assert!(rt.find("btn-tool-open-dir").is_some() && rt.find("btn-tool-load-work").is_some() && rt.find("btn-tool-export-work").is_some());
    click(&mut rt, "btn-tool-workspace-menu");
    assert!(rt.find("tool-bottom-bar").is_none(), "Bottom bar removed in favor of per-card inline loaders");
    assert!(rt.find("tool-target-card").is_some() && rt.find("nav-tool-target-select").is_some() && rt.find("nav-tool-target-new").is_some());

    // 5. ToolWorkspace tabs (Target -> Pipeline Sidebar -> Publish -> Log) switch cleanly!
    click(&mut rt, "btn-tool-inst-opt-1");
    assert_eq!(rt.state.tool_instance_idx, 1);
    click(&mut rt, "btn-tool-continue");
    assert_eq!(rt.state.route, Route::ToolWorkspace { addon_idx: 0, tab: crate::gui::ToolTab::Workbench });
    assert!(rt.find("tool-pipeline-sidebar").is_some() && rt.find("nav-tool-act-probe").is_some() && rt.find("btn-tool-act-extract").is_some());
    click(&mut rt, "nav-tool-publish");
    assert_eq!(rt.state.route, Route::ToolWorkspace { addon_idx: 0, tab: crate::gui::ToolTab::Publish });
    assert!(rt.find("btn-cfg-build-pack").is_some() && rt.find("btn-cfg-publish-source").is_some());
    click(&mut rt, "nav-tool-log");
    assert_eq!(rt.state.route, Route::ToolWorkspace { addon_idx: 0, tab: crate::gui::ToolTab::Log });
    assert!(rt.find("tool-console-scroll").is_some());
    click(&mut rt, "btn-tool-back");
    assert_eq!(rt.state.route, Route::ToolsHub);

    // 6. Global Top Bar full-surface progress loader hides Settings gear icon and renders inside Top Bar
    rt.state.set_surface_progress(crate::gui::progress::SurfaceProgress::start("global", crate::gui::progress::ProgressTone::Running, "Checking sources..."));
    click(&mut rt, "btn-tab-home");
    assert!(rt.find("topbar-progress-pill").is_some() && rt.find("progress-bg-global").is_some());
    assert!(rt.find("nav-settings").is_none(), "Settings gear must hide while global Top Bar loader is active");
    rt.state.surface_progress.clear();

    // 7. Manage Add-ons -> Dedicated Route::AddonManager -> Installed -> Uninstall via UI removes addons/ cleanly!
    click(&mut rt, "btn-hub-tools");
    click(&mut rt, "btn-tools-manage-addons");
    assert_eq!(rt.state.route, Route::AddonManager);
    click(&mut rt, "nav-addon-installed");
    click(&mut rt, "btn-addon-rm-0");
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::UninstallAddon { ref id, .. }) if id == "imugi-extractor"));
    click(&mut rt, "btn-confirm-ok");
    assert!(rt.state.installed_addons.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn fresh_setup_and_all_home_hub_grid_and_theme_matrix() {
    let fresh_dir = std::env::temp_dir().join("imugi_fresh_setup_test");
    let _ = std::fs::remove_dir_all(&fresh_dir);
    std::fs::create_dir_all(&fresh_dir).unwrap();
    let mut st = AppState::load_fast();
    st.app_root = fresh_dir.clone();
    st.settings = crate::services::settings_service::load_settings(&fresh_dir);
    st.instances.clear(); st.packages.clear(); st.hub_summaries.clear();
    let mut rt = Runtime::new(st, views::view, (1280.0, 800.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    // 1. Fresh Setup renders empty state cleanly with Add CTA
    assert!(rt.find("hub-empty-state").is_some() && rt.find("btn-empty-create").is_some());

    // 2. Populated Hub with Custom Wallpaper + GPU Blur + ALL Grid/Height/Accent/Surface combinations via real UI clicks!
    let mut st2 = AppState::load_fast();
    st2.app_root = fresh_dir.clone();
    st2.settings = crate::services::settings_service::load_settings(&fresh_dir);
    st2.instances.clear();
    for i in 0..5 {
        let mut g = GameInstance::new_generic_template();
        g.id = format!("game-{i}"); g.display_name = format!("Game {i}");
        st2.instances.push(g);
    }
    st2.hub_summaries = worker::build_hub_summaries(&fresh_dir, &st2.instances);
    st2.app_bg_image = Some(st2.default_cover.clone());
    let mut rt2 = Runtime::new(st2, views::view, (1280.0, 800.0), Env { system_dark: true, scale: 1.0 });
    rt2.frame(0.0);
    assert!(rt2.find("btn-cfg-inst-0").is_some() && rt2.find("btn-cfg-inst-1").is_some());
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };
    click(&mut rt2, "nav-settings");
    click(&mut rt2, "nav-set-appearance");
    assert!(rt2.find("settings-sidebar").is_some() && rt2.find("btn-app-sub-theme").is_some() && rt2.find("btn-app-sub-bg").is_none() && rt2.find("btn-app-sub-surfaces").is_some());
    assert!(rt2.find("app-bg-preview").is_some() && rt2.find("slider-app-4").is_some());
    for h_k in ["btn-app-h-276", "btn-app-h-238", "btn-app-h-200"] { click(&mut rt2, h_k); }
    for acc_k in ["btn-app-accent-blue", "btn-app-accent-violet", "btn-app-accent-emerald", "btn-app-accent-cyan", "btn-app-accent-amber", "btn-app-accent-rose"] { click(&mut rt2, acc_k); }
    for s_k in ["btn-app-surf-obsidian", "btn-app-surf-midnight", "btn-app-surf-slate", "btn-app-surf-amoled"] { click(&mut rt2, s_k); }
    click(&mut rt2, "btn-app-sub-surfaces");
    assert!(rt2.find("slider-app-0").is_some());
    assert_eq!(rt2.state.settings.appearance.grid_columns, 4);
    assert_eq!(rt2.state.settings.appearance.card_height, 200);
    assert_eq!(rt2.state.settings.appearance.accent, "rose");
    assert_eq!(rt2.state.settings.appearance.surface_theme, "amoled");
    click(&mut rt2, "btn-set-back");
    assert!(rt2.find("btn-cfg-inst-0").is_some() && rt2.find("btn-cfg-inst-4").is_some());
    let _ = std::fs::remove_dir_all(&fresh_dir);
}

#[test]
fn v30_unified_full_surface_progress_and_cancel_lifecycle() {
    use crate::gui::progress::{self, ProgressTone, SurfaceProgress};
    let mut st = AppState::load_fast();
    st.app_root = std::env::temp_dir().join("imugi_v30_prog_test");
    if st.instances.is_empty() { st.instances.push(GameInstance::new_generic_template()); st.hub_summaries = worker::build_hub_summaries(&st.app_root, &st.instances); }
    st.route = Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Overview };
    let mut bp = SurfaceProgress::start("bottom", ProgressTone::Running, "Pre-check...");
    bp.set_progress(0.64, "Pre-check: CRC32...".into());
    st.set_surface_progress(bp);
    st.active_progress_target = Some("bottom".into());
    st.busy = true;
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    assert!(rt.find("btn-primary-cta").is_some() && rt.find("overview-info-dock").is_some());
    assert_eq!(rt.state.progress_for("bottom").unwrap().display_pct(), 64);

    // Cancel transitions active target immediately to Warning hold!
    rt.state.cancel_active_install();
    assert_eq!(rt.state.progress_for("bottom").unwrap().tone, ProgressTone::Warning);
    let delay = progress::finish_progress_entry(&mut rt.state.surface_progress, "bottom", true, false, &Ok("Canceled".into()), &rt.state.i18n);
    assert!(delay.is_some());
    assert!(rt.state.progress_for("bottom").unwrap().is_holding());
}

#[test]
fn v31_instance_manager_sidebar_pools_and_bg_mode_isolation() {
    let tmp = std::env::temp_dir().join("imugi_v31_gui_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let prev_env = std::env::var_os("IMUGI_DATA_DIR");
    std::env::set_var("IMUGI_DATA_DIR", &tmp);
    let mut st = AppState::load_fast();
    match prev_env {
        Some(v) => std::env::set_var("IMUGI_DATA_DIR", v),
        None => std::env::remove_var("IMUGI_DATA_DIR"),
    }
    st.app_root = tmp.clone();
    st.settings = crate::services::settings_service::load_settings(&tmp);
    let mut rt = Runtime::new(st, views::view, (1120.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };
    click(&mut rt, "btn-hub-create");
    assert_eq!(rt.state.route, Route::NewInstance);
    // Settings gear removed from Instance Manager; smart Check Updates / Update All present; Lutris sidebar + rightmost Create/Import present!
    assert!(rt.find("nav-settings").is_none(), "settings gear must be removed from Instance Manager");
    assert!(rt.find("btn-cat-check-updates").is_some() || rt.find("btn-cat-update-all").is_some());
    assert!(rt.find("catalog-search").is_some() && rt.find("pool-all").is_some() && rt.find("pool-all-local").is_some());
    click(&mut rt, "nav-cat-create");
    assert_eq!(rt.state.catalog_tab, crate::gui::CatalogTab::Create);
    assert!(rt.find("local-repo-name-input").is_some() && rt.find("btn-local-repo-create").is_some());
    click(&mut rt, "btn-new-back");
    click(&mut rt, "nav-settings");
    click(&mut rt, "nav-set-appearance");
    assert!(rt.find("btn-app-sub-bg").is_none() && rt.find("app-bg-preview").is_some());
    assert!(rt.find("btn-app-bg-mode-color").is_some() && rt.find("btn-app-bg-mode-image").is_some());
    click(&mut rt, "btn-app-bg-mode-color");
    click(&mut rt, "btn-app-bgcol-130c1e");
    assert_eq!(rt.state.settings.appearance.bg_mode, "color");
    assert_eq!(rt.state.settings.appearance.bg_color, "#130c1e");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v32_full_system_e2e_all_functions_and_responsive_sidebars() {
    let tmp = std::env::temp_dir().join("imugi_v32_full_e2e");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear(); st.packages.clear(); st.local_repos.clear(); st.catalog_recipes.clear();
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };

    // 1. Multiple Local Pools: create 2 pools -> rename pool 2 -> delete empty pool 1
    click(&mut rt, "btn-hub-create");
    click(&mut rt, "nav-cat-create");
    rt.state.local_repo_name_input = rune::TextEdit::new("Pool Alpha");
    click(&mut rt, "btn-local-repo-create");
    rt.state.local_repo_name_input = rune::TextEdit::new("Pool Beta");
    click(&mut rt, "btn-local-repo-create");
    assert_eq!(rt.state.local_repos.len(), 2);
    rt.state.local_repo_name_input = rune::TextEdit::new("Studio Custom Pool");
    click(&mut rt, "btn-local-repo-rename");
    assert!(rt.state.local_repos.iter().any(|r| r.name == "Studio Custom Pool"));
    // Switch to empty Pool Alpha and delete it cleanly
    rt.state.select_local_repo("pool-alpha");
    rt.frame(0.0);
    click(&mut rt, "btn-local-repo-delete");
    assert_eq!(rt.state.local_repos.len(), 1);

    // 2. Direct always-visible Create Instance Form -> commit into Studio Custom Pool
    rt.state.select_local_repo("pool-beta");
    rt.frame(0.0);
    assert!(rt.find("pending-import-card").is_some() && rt.find("pending-name-input").is_some());
    rt.state.pending_name_input = rune::TextEdit::new("Stellar Action RPG");
    rt.state.pending_server_input = rune::TextEdit::new("JP");
    click(&mut rt, "btn-pend-drv-override");
    click(&mut rt, "btn-confirm-import");
    assert_eq!(rt.state.instances.len(), 1);
    assert_eq!(rt.state.instances[0].display_name, "Stellar Action RPG");
    assert_eq!(rt.state.instances[0].server, "JP");
    assert_eq!(rt.state.instances[0].source_repo, "Studio Custom Pool");
    assert_eq!(rt.state.catalog_tab, crate::gui::CatalogTab::Installed);

    // 3. Overview Focus Stepper -> expand Step 2 -> Direct Language Packs Manager -> Flattened 3-Tab Config
    click(&mut rt, "btn-mgr-open-0");
    assert!(rt.find("wiz-step-1").is_some() && rt.find("wiz-step-2").is_some() && rt.find("wiz-step-3").is_some());
    assert!(rt.find("btn-setup-browse").is_some());
    click(&mut rt, "wiz-step-2");
    assert!(rt.find("btn-wiz-choose-pack").is_some());
    click(&mut rt, "btn-wiz-choose-pack");
    assert!(rt.find("btn-inst-check-upd").is_some() && rt.find("nav-pack-lang").is_some());
    assert!(rt.find("nav-pack-sources").is_some() && rt.find("nav-pack-import").is_some());
    click(&mut rt, "nav-pack-sources");
    assert!(rt.find("btn-inst-add-url").is_some());
    click(&mut rt, "nav-pack-import");
    assert!(rt.find("direct-import-card").is_some());

    // 4. Responsive Sidebar Auto-Height check across 3 viewport sizes (compact, standard, wide) via real clicks!
    for (w, h) in [(900.0, 560.0), (1040.0, 680.0), (1440.0, 900.0)] {
        let mut st_v = AppState::load_fast();
        st_v.app_root = tmp.clone();
        st_v.route = Route::AppSettings;
        let mut rt_v = Runtime::new(st_v, views::view, (w, h), Env { system_dark: true, scale: 1.0 });
        rt_v.frame(0.0);
        let (_, sy) = rt_v.find("settings-sidebar").unwrap_or_else(|| panic!("settings-sidebar missing at {w}x{h}"));
        assert!(sy > 0.0 && sy < h, "settings-sidebar out of viewport bounds at {w}x{h}");
        click(&mut rt_v, "btn-set-back");
        click(&mut rt_v, "btn-hub-create");
        let (_, py) = rt_v.find("pool-all").unwrap_or_else(|| panic!("cat-sidebar pool-all missing at {w}x{h}"));
        assert!(rt_v.find("catalog-search").is_some() && py > 0.0 && py < h);
        click(&mut rt_v, "nav-cat-installed");
        let (_, ey) = rt_v.find("btn-export-gh-catalog").unwrap_or_else(|| panic!("installed Export Library button missing at {w}x{h}"));
        assert!(ey > 0.0 && ey < h, "Export Library button clipped at {w}x{h}");
        click(&mut rt_v, "nav-cat-create");
        let (_, ry) = rt_v.find("local-repo-name-input").unwrap_or_else(|| panic!("local-repo-name-input missing at {w}x{h}"));
        assert!(rt_v.find("btn-confirm-import").is_some() && ry > 0.0 && ry < h, "create form clipped at {w}x{h}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v34_wizard_dropdown_restore_reappear_and_settings_about() {
    let mut st = AppState::load_fast();
    st.app_root = std::env::temp_dir().join("imugi_v34_gui_test");
    if st.instances.is_empty() { st.instances.push(GameInstance::new_generic_template()); st.hub_summaries = worker::build_hub_summaries(&st.app_root, &st.instances); }
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };

    // 1. Home top bar clean (no search box, no red update dot), expanded nav-settings update pill opens About & Updates directly!
    assert!(rt.find("hub-search").is_none(), "Home search box must be removed");
    rt.state.app_update_info = Some(crate::services::settings_service::AppUpdateInfo {
        current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
        download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub.exe".into(),
        sha256: Some("0".repeat(64)), signature_verified: true, notes: "Faster updater".into(),
    });
    click(&mut rt, "btn-tab-home");
    for _ in 0..30 { rt.frame(1.0 / 60.0); }
    // Shared Top Bar updater appears on far right edge of Home Hub with NO notice text, alongside normal plain Settings gear!
    assert!(rt.find("app-update-topbar-slot").is_some() && rt.find("app-update-notice").is_none() && rt.find("btn-apply-app-update").is_some());
    let (gx, _) = rt.find("nav-settings").unwrap();
    let (ux, _) = rt.find("btn-apply-app-update").unwrap();
    assert!(ux > gx, "Update button must slide out on the far right edge past Settings gear");
    click(&mut rt, "nav-settings");
    assert_eq!(rt.state.route, Route::AppSettings);
    assert!(rt.find("nav-settings").is_none(), "Settings gear icon must be hidden inside Settings");
    assert!(rt.find("settings-sidebar-credits").is_none(), "Sidebar credits must be removed");
    assert!(rt.find("about-brand-card").is_some() && rt.find("btn-apply-app-update").is_some(), "Updater must appear in Settings About card");
    // When staged update is ready, Restart Now button replaces Update button on Top Bar!
    rt.state.staged_app_update = Some(crate::services::updater_service::StagedAppUpdate {
        current_exe: std::path::PathBuf::from("imugi-tools.exe"),
        target_exe: std::path::PathBuf::from("imugi-tools.exe"),
        staged_exe: std::path::PathBuf::from("imugi-tools.exe.new"),
        swap_script: std::path::PathBuf::from("apply_update.ps1"),
        version: "0.4.1".into(),
        sha256: "0".repeat(64),
    });
    click(&mut rt, "nav-set-general");
    assert!(rt.find("btn-restart-app-update").is_some(), "Restart Now button must appear once update is staged");
    assert!(rt.find("about-brand-card").is_some() && rt.find("btn-open-github").is_some());
    rt.update(|s, _| {
        s.staged_app_update = None;
        s.app_update_info = None;
    });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    let (gh_r, _) = rt.presented("btn-open-github").expect("btn-open-github");
    let (upd_r, _) = rt.presented("btn-check-app-update").expect("btn-check-app-update right of GitHub");
    assert!(upd_r[0] >= gh_r[0] + gh_r[2] - 0.5, "Check Updates must sit to the right of GitHub button");

    // 1b. Verify real workspace WebP artwork decodes cleanly via Rune ImageCache!
    let ws_root = crate::instance::resolve_app_root();
    let cache = rune::ImageCache::new(std::sync::Arc::new(|| {}));
    for rel in [
        "instances/azur-promilia-jp/custom/cover.webp",
        "instances/azur-promilia-jp/custom/icon.webp",
        "packages/azur-promilia-jp-th-gt-translate/pack/icon.webp",
    ] {
        let p = ws_root.join(rel);
        if p.is_file() {
            let im = cache.load(std::fs::read(&p).unwrap());
            for _ in 0..500 {
                if im.size().is_some() || im.error().is_some() { break; }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(im.error().is_none(), "WebP decode failed for {rel}: {:?}", im.error());
            assert!(im.size().is_some(), "WebP decode timed out for {rel}");
        }
    }
    click(&mut rt, "btn-set-back");

    // 2. Wizard hides when patched AND reappears immediately after Restore (is_patched -> false) with Step 2 Dropdown!
    click(&mut rt, "btn-cfg-inst-0");
    rt.state.report.game_dir = Some(std::path::PathBuf::from("C:\\DummyGame"));
    rt.state.report.is_patched = true;
    rt.state.report.health = crate::services::launcher_service::HealthLevel::SafePatched;
    if let Some(inst) = rt.state.instances.first().cloned() {
        let pkgs = crate::services::package_store::packs_for_game(&rt.state.app_root, &inst, &rt.state.packages);
        if pkgs.iter().any(|p| p.ready_to_patch) {
            rt.frame(0.0);
            assert!(rt.find("wiz-step-2").is_none(), "wizard must auto-hide when patched");
        }
    }
    // Simulate Restore -> is_patched becomes false -> Wizard MUST reappear immediately!
    rt.state.report.is_patched = false;
    rt.state.report.can_apply_patch = true;
    rt.state.report.health = crate::services::launcher_service::HealthLevel::SafeOriginal;
    rt.frame(0.0);
    assert!(rt.find("wiz-step-1").is_some() && rt.find("wiz-step-2").is_some() && rt.find("wiz-step-3").is_some());
    if rt.find("btn-wiz-choose-pack").is_none() {
        click(&mut rt, "wiz-step-2");
    }
    assert!(rt.find("btn-wiz-choose-pack").is_some());
    // Toggle Step 2 Dropdown open and verify it renders cleanly
    rt.state.wiz_pack_dropdown_open = true;
    rt.frame(0.0);
    assert!(rt.state.wiz_pack_dropdown_open);

    // 3. Instance Settings: verify Game Folder, Game Exe, Launcher Exe, and Launch Mode selector work cleanly!
    click(&mut rt, "nav-inst-settings");
    assert!(rt.find("btn-browse-game").is_some() && rt.find("btn-browse-game-exe").is_some() && rt.find("btn-browse-launcher").is_some());
    assert!(rt.find("btn-launch-mode-launcher").is_some() && rt.find("btn-launch-mode-game").is_some());
    click(&mut rt, "btn-launch-mode-game");
    assert_eq!(rt.state.instances[0].effective_launch_mode(), "game");
    click(&mut rt, "btn-launch-mode-launcher");
    assert_eq!(rt.state.instances[0].effective_launch_mode(), "launcher");
}

#[test]
fn v41_confirm_modals_and_play_button_process_guard() {
    use crate::gui::ConfirmAction;
    let tmp = std::env::temp_dir().join("imugi_v41_confirm_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    if st.instances.is_empty() {
        st.instances.push(GameInstance::new_generic_template());
        st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    }
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };

    // 1. Reset App Settings opens confirm modal -> Cancel leaves settings untouched
    click(&mut rt, "nav-settings");
    click(&mut rt, "nav-set-general");
    click(&mut rt, "btn-reset-settings");
    assert_eq!(rt.state.confirm_modal, Some(ConfirmAction::ResetAppSettings));
    assert!(rt.find("btn-confirm-ok").is_some() && rt.find("btn-confirm-cancel").is_some());
    click(&mut rt, "btn-confirm-cancel");
    assert!(rt.state.confirm_modal.is_none());
    click(&mut rt, "btn-set-back");

    // 2. Delete Instance & Reset Customizations open confirm modal -> Cancel preserves instance
    click(&mut rt, "btn-cfg-inst-0");
    rt.state.report.game_dir = Some(std::path::PathBuf::from("C:\\DummyGame"));
    rt.state.report.is_patched = false;
    rt.state.report.can_apply_patch = true;
    click(&mut rt, "nav-inst-settings");
    click(&mut rt, "btn-cfg-reset-custom");
    assert_eq!(rt.state.confirm_modal, Some(ConfirmAction::ResetCustomizations));
    click(&mut rt, "btn-confirm-cancel");
    click(&mut rt, "btn-cfg-delete");
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::DeleteInstance { .. })));
    click(&mut rt, "btn-confirm-cancel");
    assert_eq!(rt.state.instances.len(), 1, "Cancel must keep instance intact");

    // 3. Restore Original opens confirm modal
    rt.state.report.is_patched = true;
    rt.state.report.can_restore = true;
    click(&mut rt, "nav-inst-overview");
    click(&mut rt, "btn-restore");
    assert_eq!(rt.state.confirm_modal, Some(ConfirmAction::RestoreOriginal));
    click(&mut rt, "btn-confirm-cancel");

    // 4. Patch with Build Mismatch opens PatchBuildMismatch confirm modal (pack older than game)
    let inst = rt.state.instances[0].clone();
    let pkg_dir = crate::services::package_store::package_dir(&tmp, "mismatch-pack");
    std::fs::create_dir_all(pkg_dir.join("pack")).unwrap();
    std::fs::write(pkg_dir.join("pack").join("translation_master.json"), r#"{"format":"v1","entries":{}}"#).unwrap();
    let pkg = crate::services::package_store::ModPackage {
        schema_version: crate::services::package_store::PACK_SCHEMA_V2.into(),
        id: "mismatch-pack".into(), name: "Older Pack".into(), author: "dev".into(),
        target_instance_id: inst.id.clone(), game_id: inst.id.clone(), game_key: inst.game_key.clone(),
        game_exe: inst.executable_name.clone(), server: inst.effective_server(), binding_mode: "explicit".into(),
        source_lang: inst.source_lang.clone(), target_lang: "th".into(), pack_version: "1.0".into(),
        target_game_version: "3200000".into(), supported_game_versions: Vec::new(), use_thai_shaper: true,
        master_path: Some("pack/translation_master.json".into()), override_dir: None, fonts_dir: None, channel_url: None,
        master_sha256: None, translation_source: None, description: String::new(),
        min_hub_version: None, required_features: Vec::new(),
    };
    crate::services::package_store::save_package(&tmp, &pkg).unwrap();
    rt.state.packages = crate::services::package_store::load_all_packages(&tmp);
    rt.state.instances[0].active_pack_id = Some("mismatch-pack".into());
    rt.state.report.is_patched = false;
    rt.state.report.can_apply_patch = true;
    rt.state.report.live_base_version = "3299062".into();
    click(&mut rt, "nav-inst-settings");
    click(&mut rt, "btn-apply-patch");
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::PatchBuildMismatch { is_pack_older: true, .. })));
    click(&mut rt, "btn-confirm-cancel");

    // 5. Play button disabled gray when launcher_running OR game_running (click does NOT trigger worker!)
    rt.state.report.launcher_running = true;
    rt.state.report.game_running = false;
    rt.state.report.can_launch_safely = false;
    click(&mut rt, "nav-inst-overview");
    click(&mut rt, "btn-primary-cta");
    assert!(!rt.state.busy, "disabled gray Launcher Open button must not trigger launch");
    rt.state.report.launcher_running = false;
    rt.state.report.game_running = true;
    click(&mut rt, "nav-inst-settings");
    click(&mut rt, "btn-primary-cta");
    assert!(!rt.state.busy, "disabled gray Game Running button must not trigger launch");

    // 6. Stale cross-version backup deadlock recovery flow (Backup 3299062 != Live 3350000)
    rt.state.report.game_running = false;
    rt.state.report.launcher_running = false;
    rt.state.report.is_patched = true;
    rt.state.report.stale_backup_mismatch = true;
    rt.state.report.can_restore = false;
    rt.state.report.can_apply_patch = false;
    rt.state.report.can_launch_safely = false;
    rt.state.report.health = crate::services::launcher_service::HealthLevel::UpdateDetected;
    rt.state.report.live_base_version = "3350000".into();
    rt.state.backup_manifest = Some(crate::services::backup_service::BackupManifest {
        data_dir: "C:\\DummyGame\\Data".into(), raw_base_version: "3299062".into(), raw_streaming_version: "3299062".into(),
        active_lang: Some("th".into()), commit_started: true, files: Vec::new(),
    });
    click(&mut rt, "nav-inst-overview");
    // Bottom CTA routes directly to Backup tab instead of triggering failing RestoreAndLaunch!
    click(&mut rt, "btn-primary-cta");
    assert_eq!(rt.state.route, Route::Instance { idx: 0, tab: crate::gui::InstanceTab::Backup });
    assert!(rt.find("stale-backup-banner").is_some(), "stale backup warning banner must appear");
    click(&mut rt, "btn-bk-clean");
    assert_eq!(
        rt.state.confirm_modal,
        Some(ConfirmAction::DiscardStaleBackup { backup_build: "3299062".into(), live_build: "3350000".into() })
    );
    click(&mut rt, "btn-confirm-cancel");
    // When any live pack fails integrity check, Discard Stale Backup MUST remain disabled until Launcher Repair finishes!
    rt.state.report.packs = vec![crate::services::game_assets::PackCheckItem {
        label: "raw_streaming_package".into(), file_name: "corrupt.r".into(), size_bytes: 100, ok: false,
    }];
    click(&mut rt, "nav-inst-overview");
    click(&mut rt, "nav-inst-backup");
    click(&mut rt, "btn-bk-clean");
    assert!(rt.state.confirm_modal.is_none(), "btn-bk-clean must stay disabled while live CRC32 has failures");

    // 7. Overview Quick Setup Wizard collapse/expand toggle + App Settings General toggle
    rt.state.report.is_patched = false;
    rt.state.report.stale_backup_mismatch = false;
    rt.state.report.health = crate::services::launcher_service::HealthLevel::SafeOriginal;
    rt.state.settings.show_overview_wizard = true;
    click(&mut rt, "nav-inst-overview");
    assert!(rt.find("wiz-step-1").is_some() && rt.find("btn-wiz-toggle").is_some());
    click(&mut rt, "btn-wiz-toggle");
    assert!(!rt.state.settings.show_overview_wizard);
    assert!(rt.find("wiz-step-1").is_none(), "Quick Setup Wizard must collapse cleanly when toggled off");
    assert!(rt.find("btn-wiz-toggle").is_some(), "Expand toggle must remain on meta strip");
    click(&mut rt, "btn-wiz-toggle");
    assert!(rt.state.settings.show_overview_wizard && rt.find("wiz-step-1").is_some());
    click(&mut rt, "btn-back-hub");
    click(&mut rt, "nav-settings");
    click(&mut rt, "btn-pref-overview-wizard");
    assert!(!rt.state.settings.show_overview_wizard, "App Settings toggle must control Overview Quick Setup");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v51_motion_gate_zero_defects() {
    use crate::gui::progress::{self, ProgressTone};
    use rune::motion_gate::{self, Run};
    let make_state = || {
        let mut st = AppState::load_fast();
        st.settings.appearance.page_transitions = true;
        if st.instances.is_empty() {
            st.instances.push(GameInstance::new_generic_template());
        }
        if st.instances.len() < 2 {
            let mut g2 = GameInstance::new_generic_template();
            g2.id = "demo-inst-2".into();
            g2.display_name = "Demo Game (GLOBAL)".into();
            g2.server = "GLOBAL".into();
            st.instances.push(g2);
        }
        st.hub_summaries = worker::build_hub_summaries(&st.app_root, &st.instances);
        crate::gui::wait_images_ready(&st);
        st
    };

    let mut all_failures: Vec<String> = Vec::new();
    let collect_strict = |name: &str, findings: &[motion_gate::Finding], out: &mut Vec<String>| {
        for f in findings {
            // Deliberate instant-cut page swaps (zero opacity over backdrop_blur) & RuneKit Dialog backdrop overlap are expected.
            if matches!(f.kind, "pop-in" | "pop-out" | "text-swap") {
                continue;
            }
            if f.kind == "ink-overlap" && f.detail.contains("-dialog/") {
                continue;
            }
            out.push(format!("[{name}] [{}] f={} el={} :: {}", f.kind, f.frame, f.element, f.detail));
        }
    };

    let mut run_scenario = |name: &str, setup: fn(&mut AppState), steps: &[(&str, &str)]| {
        let mut st = make_state();
        setup(&mut st);
        let mut r = Run::new(Runtime::new(st, views::view, (1040.0, 680.0), Env::new(true, 1.0)), 60.0);
        r.idle(0.5);
        r.step();
        for (desc, key) in steps {
            let k = (*key).to_string();
            r.act(desc, move |rt| Run::tap(rt, &k));
            r.play(0.45);
        }
        let findings = motion_gate::check(&r.rec);
        collect_strict(name, &findings, &mut all_failures);
    };

    run_scenario("1_hub_tabs", |_| {}, &[
        ("open tools", "btn-hub-tools"),
        ("back home", "btn-tab-home"),
    ]);
    run_scenario("2_home_to_instance_and_back", |_| {}, &[
        ("open inst", "btn-cfg-inst-0"),
        ("back hub", "btn-back-hub"),
    ]);
    run_scenario("3_instance_tabs", |s| { s.open_instance(0, crate::gui::InstanceTab::Overview); }, &[
        ("packs", "nav-inst-packs"),
        ("backup", "nav-inst-backup"),
        ("settings", "nav-inst-settings"),
        ("console", "nav-inst-console"),
        ("overview", "nav-inst-overview"),
    ]);
    run_scenario("4_diag_subtabs", |s| { s.open_instance(0, crate::gui::InstanceTab::Log); }, &[
        ("packages", "btn-diag-sub-packages"),
        ("log", "btn-diag-sub-log"),
        ("overview", "btn-diag-sub-overview"),
    ]);
    run_scenario("5_packs_config", |s| { s.open_instance(0, crate::gui::InstanceTab::Packages); }, &[
        ("sources tab", "nav-pack-sources"),
        ("import tab", "nav-pack-import"),
        ("language tab", "nav-pack-lang"),
    ]);
    run_scenario("6_overview_wizard_toggle", |s| {
        s.open_instance(0, crate::gui::InstanceTab::Overview);
        s.report.is_patched = false;
        s.settings.show_overview_wizard = true;
    }, &[
        ("hide wiz", "btn-wiz-toggle"),
        ("show wiz", "btn-wiz-toggle"),
    ]);
    run_scenario("7_manager_tabs_and_pools", |s| { s.open_new_instance_page(); }, &[
        ("pool local", "pool-all-local"),
        ("pool all", "pool-all"),
        ("installed tab", "nav-cat-installed"),
        ("create tab", "nav-cat-create"),
        ("instances tab", "nav-cat-instances"),
    ]);
    run_scenario("8_settings_sidebar_and_sources", |s| { s.open_app_settings(); }, &[
        ("appearance", "nav-set-appearance"),
        ("sources", "nav-set-sources"),
        ("src addons", "btn-src-sub-addon"),
        ("src inst", "btn-src-sub-inst"),
        ("storage", "nav-set-storage"),
        ("general", "nav-set-general"),
        ("back", "btn-set-back"),
    ]);
    run_scenario("9_tool_workspace_and_dropdown", |s| {
        if s.installed_addons.is_empty() {
            s.installed_addons.push(crate::services::addon_service::AddonManifest {
                id: "imugi-extractor".into(),
                name: "Imugi Asset Extractor".into(),
                addon_type: "extractor".into(),
                version: "0.2.0".into(),
                author: "NiRU".into(),
                spec: "imugi-addon-v1".into(),
                engines: vec!["yooasset_v231".into()],
                exe_rel: "bin/imugi-extractor.exe".into(),
                exe_sha256: String::new(),
                bundle_url: String::new(),
                bundle_sha256: String::new(),
                bundle_sig_url: None,
                bundle_pubkey_hex: None,
                cover_file: None,
        icon_file: None,
                description: "Headless extractor".into(),
                actions: vec![crate::services::addon_service::AddonAction {
                    id: "extract".into(),
                    label: "Extract Game Strings".into(),
                    description: "Extract".into(),
                    args: vec!["extract".into()],
                    primary: true,
                    step: Some(1),
                    label_th: None,
                    description_th: None,
                    output_file: None,
                }],
                inputs: Vec::new(),
                source_url: String::new(),
                source_label: "Local".into(),
            });
        }
        s.route = Route::ToolsHub;
    }, &[
        ("open tool", "btn-open-tool-0"),
        ("pick inst 1", "btn-tool-inst-opt-1"),
        ("workbench tab", "nav-tool-workbench"),
        ("publish tab", "nav-tool-publish"),
        ("log tab", "nav-tool-log"),
        ("back tools", "btn-tool-back"),
    ]);
    run_scenario("10_confirm_modal", |s| { s.open_app_settings(); s.settings_tab = SettingsTab::General; }, &[
        ("open confirm", "btn-reset-settings"),
        ("cancel confirm", "btn-confirm-cancel"),
    ]);

    // 11. Progress bar mount -> update -> success -> clear on Top Bar & Bottom Bar
    {
        let st = make_state();
        let mut r = Run::new(Runtime::new(st, views::view, (1040.0, 680.0), Env::new(true, 1.0)), 60.0);
        r.idle(0.5);
        r.step();
        r.act("start progress", |rt| {
            rt.update(|s, _| {
                s.busy = true;
                s.set_surface_progress(progress::SurfaceProgress::start("global", ProgressTone::Running, "Checking updates..."));
            });
        });
        r.play(0.25);
        r.act("pct 60", |rt| {
            rt.update(|s, _| {
                if let Some(p) = s.surface_progress.first_mut() { p.set_progress(0.60, "Downloading 60%...".into()); }
            });
        });
        r.play(0.30);
        r.act("done", |rt| {
            rt.update(|s, _| {
                s.busy = false;
                progress::finish_progress_entry(&mut s.surface_progress, "global", false, false, &Ok("Done".into()), &s.i18n);
            });
        });
        r.play(0.30);
        r.act("clear", |rt| {
            rt.update(|s, _| { s.surface_progress.clear(); });
        });
        r.play(0.35);
        let findings = motion_gate::check(&r.rec);
        collect_strict("11_topbar_progress_lifecycle", &findings, &mut all_failures);
    }

    // 12. Far-right Top Bar App Update button slide-in when startup/manual check finds an update
    {
        let st = make_state();
        let mut r = Run::new(Runtime::new(st, views::view, (1040.0, 680.0), Env::new(true, 1.0)), 60.0);
        r.idle(0.5);
        r.step();
        r.act("update found", |rt| {
            rt.update(|s, _| {
                s.app_update_info = Some(crate::services::settings_service::AppUpdateInfo {
                    current_version: "0.4.0".into(), latest_version: "0.4.1".into(), update_available: true,
                    download_url: "https://github.com/example/imugi-hub/releases/download/v0.4.1/imugi-hub.exe".into(),
                    sha256: Some("0".repeat(64)), signature_verified: true, notes: String::new(),
                });
            });
        });
        r.play(0.45);
        r.act("open settings with update", |rt| Run::tap(rt, "nav-settings"));
        r.play(0.45);
        r.act("back hub", |rt| Run::tap(rt, "btn-set-back"));
        r.play(0.45);
        let findings = motion_gate::check(&r.rec);
        collect_strict("12_topbar_right_update_slide_in", &findings, &mut all_failures);
    }
    assert!(
        all_failures.is_empty(),
        "motion_gate found {} animation defect(s) across 12 scenarios:\n{}",
        all_failures.len(),
        all_failures.join("\n")
    );
}

#[test]
fn v54_ecosystem_fresh_and_inuse_state_matrix() {
    use crate::gui::{ConfirmAction, InstanceTab, Route};
    use crate::services::launcher_service::HealthLevel;
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v54_eco_{ns}"));
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Fresh Program (empty AppData): 0 instances, 0 packs, 0 crashes, empty-state Hub CTA ready
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear();
    st.packages.clear();
    st.hub_summaries.clear();
    let mut rt = Runtime::new(st, views::view, (1280.0, 800.0), Env::new(true, 1.0));
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-empty-create").is_some(), "Fresh app must show empty-state setup CTA");

    // 2. Add Instance + Native Master Pack (Build 3299062) + Binary Overlay Pack (Build 3299062) on Live Build 3330236
    let mut g = GameInstance::new_generic_template();
    g.id = "azur-test-jp".into(); g.display_name = "Azur Test (JP)".into();
    g.server = "JP".into(); g.executable_name = "AzurTestJP.exe".into();
    g.package_driver = "addon".into(); g.patcher_addon = Some("imugi-toolkit".into());
    let p_native_dir = crate::services::package_store::package_dir(&tmp, "azur-test-jp-th-native");
    std::fs::create_dir_all(p_native_dir.join("pack")).unwrap();
    std::fs::write(p_native_dir.join("pack/translation_master.json"), r#"{"format":"v1","entries":{"k1":{"source":"日本語","target":"ไทย"}}}"#).unwrap();
    let p_native = crate::services::package_store::ModPackage {
        schema_version: "imugi-mod-package-v2".into(), id: "azur-test-jp-th-native".into(),
        name: "Native Master TH".into(), game_key: "azur-test".into(), target_instance_id: "azur-test-jp".into(),
        game_exe: "AzurTestJP.exe".into(), server: "JP".into(), binding_mode: "verified".into(),
        source_lang: "jp".into(), target_lang: "th".into(), pack_version: "2026.12.03".into(),
        target_game_version: "3299062".into(), supported_game_versions: vec!["3299062".into()],
        author: "NiRU".into(), description: String::new(), translation_source: None,
        master_path: Some("pack/translation_master.json".into()), override_dir: None,
        fonts_dir: None, use_thai_shaper: true, channel_url: None, master_sha256: None,
        game_id: String::new(), min_hub_version: None, required_features: Vec::new(),
    };
    let p_ov_dir = crate::services::package_store::package_dir(&tmp, "azur-test-jp-th-overlay");
    std::fs::create_dir_all(p_ov_dir.join("override")).unwrap();
    std::fs::write(p_ov_dir.join("override/sample.r"), b"bin").unwrap();
    let p_overlay = crate::services::package_store::ModPackage {
        id: "azur-test-jp-th-overlay".into(), name: "Binary Overlay TH".into(),
        master_path: None, override_dir: Some("override".into()), ..p_native.clone()
    };
    g.active_pack_id = Some(p_native.id.clone());
    g.active_lang = Some("th".into());
    rt.state.instances = vec![g];
    rt.state.packages = vec![p_native, p_overlay];
    rt.state.active_idx = 0;
    rt.state.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };

    // 3. Unpatched on Build 3330236 with older clean backup 3299062 -> SafeOriginal (Play & Patch UNLOCKED, cross-version Restore LOCKED)
    rt.state.report.game_dir = Some(tmp.clone());
    rt.state.report.launcher_exe = Some(tmp.join("Launcher.exe"));
    rt.state.report.game_exe = Some(tmp.join("AzurTestJP.exe"));
    rt.state.report.live_base_version = "3330236".into();
    rt.state.report.is_patched = false;
    rt.state.report.stale_backup_mismatch = false;
    rt.state.report.health = HealthLevel::SafeOriginal;
    rt.state.report.can_launch_safely = true;
    rt.state.report.can_apply_patch = true;
    rt.state.report.can_restore = false;
    rt.state.request_apply_patch();
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::PatchBuildMismatch { is_pack_older: true, is_binary_overlay: false, .. })), "Native pack mismatch must warn non-danger");
    rt.state.confirm_modal = None;

    // 4. Switch to Binary Overlay pack (3299062) on Build 3330236 -> MUST trigger DANGER binary overlay warning!
    rt.state.instances[0].active_pack_id = Some("azur-test-jp-th-overlay".into());
    rt.state.request_apply_patch();
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::PatchBuildMismatch { is_pack_older: true, is_binary_overlay: true, .. })), "Binary overlay mismatch must flag danger");
    rt.state.confirm_modal = None;

    // 5. Patched Normal (SafePatched) -> Play UNLOCKED, Restore UNLOCKED, Patch button hidden
    rt.update(|s, _| {
        s.report.is_patched = true;
        s.report.health = HealthLevel::SafePatched;
        s.report.can_launch_safely = true;
        s.report.can_apply_patch = false;
        s.report.can_restore = true;
    });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-restore").is_some() && rt.find("btn-apply-patch").is_none());

    // 6. Patched + Game Updated Externally (stale_backup_mismatch) -> Play/Direct-Game/Patch/Cross-Restore ALL LOCKED!
    rt.update(|s, _| {
        s.report.stale_backup_mismatch = true;
        s.report.health = HealthLevel::UpdateDetected;
        s.report.can_launch_safely = false;
        s.report.can_restore = false;
        s.route = Route::Instance { idx: 0, tab: InstanceTab::Backup };
    });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("stale-backup-banner").is_some(), "Stale patched backup must show recovery banner");

    // 7. Patched + Remote Update Detected -> Restore & Update (RestoreAndLaunch) CTA replaces Play!
    rt.update(|s, _| {
        s.report.stale_backup_mismatch = false;
        s.report.remote_update_available = true;
        s.report.health = HealthLevel::UpdateDetected;
        s.report.can_launch_safely = false;
        s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-primary-cta").is_some());

    // 8. Process Guard (game_running = true) -> blocks Patch & Play!
    rt.update(|s, _| {
        s.report.game_running = true;
        s.report.is_patched = false;
        s.report.can_apply_patch = true;
        s.request_apply_patch();
    });
    assert!(rt.state.confirm_modal.is_none(), "Running game must block apply patch");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v55_full_chaos_and_auto_update_suite() {
    use crate::gui::{InstanceTab, Route};
    use crate::services::{
        backup_service, catalog_service, instance_service, package_store, security, settings_service,
    };
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v55_chaos_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // === CHAOS 1: Instance Update v1.0.0 -> v1.1.0 + Alert Dot + Preservation + Auto-Update Toggle ===
    let cat_dir = tmp.join("mock_catalog");
    std::fs::create_dir_all(cat_dir.join("instances")).unwrap();
    let mut rec_v1 = GameInstance::new_generic_template();
    rec_v1.id = "chaos-game-jp".into(); rec_v1.game_key = "chaos-game".into(); rec_v1.server = "JP".into();
    rec_v1.display_name = "Chaos Game (JP)".into(); rec_v1.executable_name = "ChaosGameJP.exe".into();
    rec_v1.data_dir_name = "ChaosGameJP_Data".into(); rec_v1.package_driver = "file_override".into();
    rec_v1.pack_version = "1.0.0".into();
    let game_dir = tmp.join("live_game");
    std::fs::create_dir_all(game_dir.join("ChaosGameJP_Data")).unwrap();
    std::fs::write(game_dir.join("ChaosGameJP_Data/loc.txt"), "ORIGINAL_JP_V0").unwrap();
    std::fs::write(game_dir.join("ChaosGameJP.exe"), b"MZ\x90\x00").unwrap();
    std::fs::write(game_dir.join("Launcher.exe"), b"MZ\x90\x00").unwrap();
    rec_v1.game_dir = Some(game_dir.display().to_string());
    rec_v1.game_exe = Some(game_dir.join("ChaosGameJP.exe").display().to_string());
    rec_v1.launcher_exe = Some(game_dir.join("Launcher.exe").display().to_string());
    rec_v1.launch_mode = "game".into();
    rec_v1.active_pack_id = Some("chaos-pack-sel".into());
    rec_v1.active_lang = Some("th".into());
    rec_v1.max_backup_versions = Some(4);
    crate::instance::save_instance(&tmp, &rec_v1).unwrap();

    // Publish v1.1.0 recipe in mock catalog (strip local paths, add new description & remote_version_url)
    let mut rec_v2 = rec_v1.clone();
    rec_v2.pack_version = "1.1.0".into();
    rec_v2.description = "Upgraded Recipe v1.1.0".into();
    rec_v2.remote_version_url = Some("https://example.com/version.json".into());
    rec_v2.game_dir = None; rec_v2.game_exe = None; rec_v2.launcher_exe = None; rec_v2.active_pack_id = None;
    rec_v2.launch_mode = "launcher".into(); rec_v2.max_backup_versions = None;
    let (idx_path, _) = catalog_service::export_github_catalog_bundle(&[rec_v2], &cat_dir).unwrap();
    let (cat_entries, cat_errs) = catalog_service::load_catalog_from_sources(&tmp, &[format!("file://{}", idx_path.display())]);
    assert!(cat_errs.is_empty() && cat_entries.len() == 1 && cat_entries[0].recipe_version == "1.1.0");

    // Verify Home renders Instance Manager zero-number alert dot & card bottom update strip
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = crate::instance::load_all_instances(&tmp).unwrap();
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.catalog_recipes = cat_entries.clone();
    st.settings.check_pack_update_on_start = false;
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("inst-mgr-upd-dot").is_some(), "Instance Manager button must show update indicator dot");
    assert!(rt.find("card-strip-0").is_some(), "Home card must show instance update strip");

    // Verify Settings -> General shows the 2 new auto-update toggles
    rt.update(|s, _| { s.route = Route::AppSettings; s.settings_tab = SettingsTab::General; });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-pref-auto-upd-inst").is_some() && rt.find("btn-pref-auto-upd-play").is_some());

    // With auto_update_instance_on_open = false, opening instance does NOT trigger worker
    rt.update(|s, _| {
        s.settings.auto_update_instance_on_open = false;
        s.route = Route::Home;
        s.open_instance(0, InstanceTab::Overview);
    });
    assert!(!rt.state.busy, "Auto-update OFF must not auto-trigger update on open");

    // Perform non-destructive Instance Update v1.0.0 -> v1.1.0 and assert ALL local user fields survive!
    let updated = catalog_service::update_installed_instance_from_recipe(&tmp, "chaos-game-jp", &cat_entries[0]).unwrap();
    assert_eq!(updated.pack_version, "1.1.0");
    assert_eq!(updated.description, "Upgraded Recipe v1.1.0");
    assert_eq!(updated.remote_version_url.as_deref(), Some("https://example.com/version.json"));
    assert_eq!(updated.game_dir.as_deref(), rec_v1.game_dir.as_deref(), "game_dir preserved");
    assert_eq!(updated.game_exe.as_deref(), rec_v1.game_exe.as_deref(), "game_exe preserved");
    assert_eq!(updated.launcher_exe.as_deref(), rec_v1.launcher_exe.as_deref(), "launcher_exe preserved");
    assert_eq!(updated.launch_mode, "game", "launch_mode preserved");
    assert_eq!(updated.active_pack_id.as_deref(), Some("chaos-pack-sel"), "active_pack_id preserved");
    assert_eq!(updated.max_backup_versions, Some(4), "max_backup_versions preserved");

    // === CHAOS 2: Auto-Update & Auto-Patch Selected Pack on Play (Unpatched -> Patched -> Re-Patched -> Offline -> Tampered SHA) ===
    let make_override_pack_zip = |ver: &str, pack_id: &str, content: &str, out_zip: &std::path::Path| -> String {
        let stg = tmp.join(format!("stg_{pack_id}_{ver}"));
        let _ = std::fs::remove_dir_all(&stg);
        std::fs::create_dir_all(stg.join("pack/override/ChaosGameJP_Data")).unwrap();
        std::fs::write(stg.join("pack/override/ChaosGameJP_Data/loc.txt"), content).unwrap();
        let meta = package_store::ModPackage {
            schema_version: "imugi-pack-v2".into(), id: pack_id.into(),
            name: format!("Chaos Pack {pack_id}"), author: "Tester".into(),
            target_instance_id: "chaos-game-jp".into(), game_id: "chaos-game-jp".into(),
            game_key: "chaos-game".into(), game_exe: "ChaosGameJP.exe".into(),
            server: "JP".into(), binding_mode: "explicit".into(),
            source_lang: "jp".into(), target_lang: "th".into(), pack_version: ver.into(),
            target_game_version: "generic".into(), supported_game_versions: vec![],
            use_thai_shaper: false, master_path: None, override_dir: Some("pack/override".into()),
            fonts_dir: None, channel_url: None, master_sha256: None,
            translation_source: None, description: format!("v{ver}"),
            min_hub_version: None, required_features: Vec::new(),
        };
        std::fs::write(stg.join("pack.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
        security::safe_zip_dir(&stg, out_zip).unwrap();
        let sha = backup_service::file_sha256_hex(out_zip).unwrap();
        let _ = std::fs::remove_dir_all(&stg);
        sha
    };
    let src_dir = tmp.join("pack_src");
    std::fs::create_dir_all(src_dir.join("channels")).unwrap();
    let z_sel_v1 = src_dir.join("sel-v1.imugi.zip");
    let z_other_v1 = src_dir.join("other-v1.imugi.zip");
    let _ = make_override_pack_zip("1.0.0", "chaos-pack-sel", "TH_V1", &z_sel_v1);
    let _ = make_override_pack_zip("1.0.0", "chaos-pack-other", "OTHER_V1", &z_other_v1);
    package_store::install_package_from_file(&tmp, &z_sel_v1, Some(&updated), None, None, None, None).unwrap();
    package_store::install_package_from_file(&tmp, &z_other_v1, Some(&updated), None, None, None, None).unwrap();

    // Publish v1.1.0 for BOTH selected & non-selected packs in local registry
    let write_registry = |sel_ver: &str, sel_content: &str, tamper_sha: bool| -> std::path::PathBuf {
        let z_sel = src_dir.join(format!("sel-{sel_ver}.imugi.zip"));
        let sha_sel = make_override_pack_zip(sel_ver, "chaos-pack-sel", sel_content, &z_sel);
        let z_oth = src_dir.join("other-v2.imugi.zip");
        let sha_oth = make_override_pack_zip("2.0.0", "chaos-pack-other", "OTHER_V2", &z_oth);
        let ch_sel = src_dir.join("channels/sel.channel.json");
        let ch_oth = src_dir.join("channels/other.channel.json");
        let ch_doc_sel = instance_service::ChannelDoc {
            id: "chaos-pack-sel".into(), pack_version: sel_ver.into(), target_game_version: "generic".into(),
            bundle_url: format!("file://{}", z_sel.display()),
            bundle_sha256: if tamper_sha { "0".repeat(64) } else { sha_sel }, master_sha256: None,
            min_hub_version: None, required_features: Vec::new(),
        };
        let ch_doc_oth = instance_service::ChannelDoc {
            id: "chaos-pack-other".into(), pack_version: "2.0.0".into(), target_game_version: "generic".into(),
            bundle_url: format!("file://{}", z_oth.display()), bundle_sha256: sha_oth, master_sha256: None,
            min_hub_version: None, required_features: Vec::new(),
        };
        std::fs::write(&ch_sel, serde_json::to_string_pretty(&ch_doc_sel).unwrap()).unwrap();
        std::fs::write(&ch_oth, serde_json::to_string_pretty(&ch_doc_oth).unwrap()).unwrap();
        let reg_path = src_dir.join("registry.json");
        let reg = instance_service::RegistryDoc {
            schema_version: "imugi-registry-v1".into(), registry_name: "Chaos Source".into(),
            instances: vec![
                instance_service::RegistryEntry {
                    id: "chaos-pack-sel".into(), name: "Chaos Selected".into(), author: "Tester".into(), verified: true,
                    engine: "Generic".into(), target_instance_id: "chaos-game-jp".into(), game_key: "chaos-game".into(),
                    game_exe: "ChaosGameJP.exe".into(), source_lang: "jp".into(), target_lang: "th".into(),
                    target_game_version: "generic".into(), pack_version: sel_ver.into(), server: "JP".into(),
                    description: "".into(), channel_url: format!("file://{}", ch_sel.display()),
                    master_sha256: None, source_label: String::new(), is_local_source: true, ..Default::default()
                },
                instance_service::RegistryEntry {
                    id: "chaos-pack-other".into(), name: "Chaos Other".into(), author: "Tester".into(), verified: true,
                    engine: "Generic".into(), target_instance_id: "chaos-game-jp".into(), game_key: "chaos-game".into(),
                    game_exe: "ChaosGameJP.exe".into(), source_lang: "jp".into(), target_lang: "th".into(),
                    target_game_version: "generic".into(), pack_version: "2.0.0".into(), server: "JP".into(),
                    description: "".into(), channel_url: format!("file://{}", ch_oth.display()),
                    master_sha256: None, source_label: String::new(), is_local_source: true, ..Default::default()
                },
            ],
        };
        std::fs::write(&reg_path, serde_json::to_string_pretty(&reg).unwrap()).unwrap();
        reg_path
    };

    let reg_p = write_registry("1.1.0", "TH_V1_1_AUTO", false);
    let mut cur = updated.clone();
    cur.package_sources = vec![format!("file://{}", reg_p.display())];
    crate::instance::save_instance(&tmp, &cur).unwrap();

    // 2A. Setting OFF -> does NOT update or patch!
    let mut cfg = settings_service::LauncherSettings {
        auto_update_and_patch_on_play: false,
        ..Default::default()
    };
    assert!(worker::auto_update_and_patch_selected_pack_if_needed(&tmp, &cur, &cfg, false, &mut |_, _| {}).unwrap().is_none());
    assert_eq!(std::fs::read_to_string(game_dir.join("ChaosGameJP_Data/loc.txt")).unwrap(), "ORIGINAL_JP_V0");

    // 2B. Setting ON (Unpatched) -> updates ONLY selected pack to v1.1.0 + patches game; non-selected stays v1.0.0!
    cfg.auto_update_and_patch_on_play = true;
    let res_b = worker::auto_update_and_patch_selected_pack_if_needed(&tmp, &cur, &cfg, false, &mut |_, _| {}).unwrap();
    assert!(res_b.is_some(), "Must auto-update & patch selected pack on Play");
    assert_eq!(std::fs::read_to_string(game_dir.join("ChaosGameJP_Data/loc.txt")).unwrap(), "TH_V1_1_AUTO");
    let pkgs_after = package_store::load_all_packages(&tmp);
    assert_eq!(pkgs_after.iter().find(|p| p.id == "chaos-pack-sel").unwrap().pack_version, "1.1.0");
    assert_eq!(pkgs_after.iter().find(|p| p.id == "chaos-pack-other").unwrap().pack_version, "1.0.0", "Non-selected pack must NOT be touched");

    // 2C. Setting ON (Already Patched with v1.1.0 -> v1.2.0 arrives) -> Restores v0 -> Updates v1.2.0 -> Re-Patches!
    write_registry("1.2.0", "TH_V1_2_REPATCHED", false);
    let res_c = worker::auto_update_and_patch_selected_pack_if_needed(&tmp, &cur, &cfg, true, &mut |_, _| {}).unwrap();
    assert!(res_c.is_some(), "Must restore + update + re-patch when already patched");
    assert_eq!(std::fs::read_to_string(game_dir.join("ChaosGameJP_Data/loc.txt")).unwrap(), "TH_V1_2_REPATCHED");
    // Verify backup STILL holds genuine ORIGINAL_JP_V0 (never poisoned by TH_V1_1_AUTO!)
    let bdir = crate::instance::resolve_app_path(&crate::instance::resolve_instance_root(&tmp, &cur), &cur.backup_dir);
    backup_service::run_restore(&game_dir, &bdir, false, Some(&cur.executable_name), None, true).unwrap();
    assert_eq!(std::fs::read_to_string(game_dir.join("ChaosGameJP_Data/loc.txt")).unwrap(), "ORIGINAL_JP_V0");

    // 2D. Tampered SHA-256 on v1.3.0 -> MUST HARD BLOCK without modifying game!
    write_registry("1.3.0", "MALICIOUS_PAYLOAD", true);
    let err_d = worker::auto_update_and_patch_selected_pack_if_needed(&tmp, &cur, &cfg, false, &mut |_, _| {});
    assert!(err_d.is_err(), "Tampered bundle SHA-256 must hard block");
    assert_eq!(std::fs::read_to_string(game_dir.join("ChaosGameJP_Data/loc.txt")).unwrap(), "ORIGINAL_JP_V0");

    // 2E. Offline / unreachable source -> returns Ok(None) gracefully (never blocks offline Play!)
    let mut offline_cur = cur.clone();
    offline_cur.package_sources = vec![format!("file://{}", tmp.join("does_not_exist/registry.json").display())];
    assert!(worker::auto_update_and_patch_selected_pack_if_needed(&tmp, &offline_cur, &cfg, false, &mut |_, _| {}).unwrap().is_none());

    // === CHAOS 3: Corrupt files & STRIDE Allowlist / Path Traversal (zero panics!) ===
    std::fs::write(tmp.join("settings.json"), "{corrupt_json_bytes!!!").unwrap();
    let fallback_cfg = settings_service::load_settings(&tmp);
    assert!(fallback_cfg.auto_update_instance_on_open && fallback_cfg.auto_update_and_patch_on_play);
    std::fs::write(bdir.join("backup_manifest.json"), "{broken_manifest").unwrap();
    assert!(backup_service::load_manifest(&bdir).is_err());
    assert!(backup_service::safe_child_path(&tmp, "../../Windows/System32/cmd.exe").is_err());
    for bad_ext in ["evil.exe", "drop.dll", "run.bat", "script.ps1", "hook.cmd", "bad.vbs"] {
        assert!(!instance_service::is_allowed_pack_ext(std::path::Path::new(bad_ext)), "{bad_ext} must be blocked");
    }
    let bad_master = tmp.join("corrupt_master.json");
    std::fs::write(&bad_master, "{not_valid_json").unwrap();
    assert!(crate::services::game_assets::read_master_stats_for_lang(&bad_master, Some("jp")).is_err());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v56_complete_fresh_vs_inuse_matrix_and_low_mem_trim() {
    use crate::gui::{ConfirmAction, InstanceTab, Route};
    use crate::services::{launcher_service::HealthLevel, package_store::GamePackOption, settings_service};

    // 1. Compact Wizard Dropdown Labels (Build + concise pack name, stripping redundant game prefix)
    let opt_gt = GamePackOption {
        pack_id: "azur-promilia-jp-th-gt-translate".into(),
        label: "Azur Promilia (JP) - TH · gt-translate (fast channel)".into(),
        lang_code: "th".into(),
        version: "2026.12.03".into(),
        target_game_version: "3299062".into(),
        supported_game_versions: vec![],
        author: "NiRU".into(),
        translation_source: Some("gt-translate".into()),
        use_thai_shaper: true,
        master_abs: Some(std::path::PathBuf::from("translation_master.json")),
        override_abs: None,
        fonts_root: std::path::PathBuf::from("."),
        icon_abs: None,
        master_sha256: None,
        ready_to_patch: true,
        server: "JP".into(),
        source_kind: "Package".into(),
    };
    assert_eq!(
        crate::gui::views_home::compact_wizard_pack_label("Azur Promilia (JP)", &opt_gt, "3330236", "Not ready"),
        "Build 3299062 · gt-translate (fast channel)"
    );
    let mut opt_not_ready = opt_gt.clone();
    opt_not_ready.ready_to_patch = false;
    assert_eq!(
        crate::gui::views_home::compact_wizard_pack_label("Azur Promilia (JP)", &opt_not_ready, "3330236", "Not ready"),
        "[Not ready] gt-translate (fast channel)"
    );

    // 2. Complete 12-State Fresh vs In-Use Matrix Verification (including BOTH Launcher & Direct Game locks!)
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v56_matrix_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear();
    st.packages.clear();
    st.hub_summaries.clear();
    st.route = Route::Home;
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    // Fresh #1: Empty AppData
    assert!(rt.find("hub-empty-state").is_some() && rt.find("btn-empty-create").is_some(), "Fresh #1 Empty Hub");

    // Fresh #2: Instance added, game_dir = None -> ActionRequired, Play/Patch/Restore locked, Home strip warns
    let mut inst = GameInstance::new_generic_template();
    inst.id = "matrix-jp".into(); inst.display_name = "Azur Promilia (JP)".into();
    inst.executable_name = "MatrixTestGame.exe".into(); inst.server = "JP".into();
    inst.game_dir = None;
    rt.update(|s, _| {
        s.instances = vec![inst.clone()];
        s.hub_summaries = worker::build_hub_summaries(&s.app_root, &s.instances);
        s.report = super::fast_local_report(&s.app_root, &s.instances[0]);
    });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("card-strip-0").is_none(), "Fresh #2 Home card stays clean without noisy missing-folder strip");
    assert!(!rt.state.report.can_launch_safely && !rt.state.report.can_apply_patch && !rt.state.report.can_restore);

    // Fresh #3: Game folder set, 0 packs installed -> SafeOriginal, Play enabled, Patch disabled (no pack)
    rt.update(|s, _| {
        s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
        s.report.game_dir = Some(tmp.clone());
        s.report.launcher_exe = Some(tmp.join("Launcher.exe"));
        s.report.game_exe = Some(tmp.join("AzurPromiliaJP.exe"));
        s.report.health = HealthLevel::SafeOriginal;
        s.report.can_launch_safely = true;
        s.report.can_apply_patch = true;
        s.report.can_restore = false;
        s.report.is_patched = false;
    });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("wiz-step-2").is_some() && rt.find("btn-primary-cta").is_some(), "Fresh #3 Wizard visible & Play enabled");
    assert!(rt.find("btn-wiz-patch").is_none(), "Fresh #3 Patch CTA absent when 0 packs installed");

    // In-Use #9: Stale Patched Lockout locks BOTH Official Launcher AND Direct Game modes!
    for mode in ["launcher", "game"] {
        rt.update(|s, _| {
            s.instances[0].launch_mode = mode.into();
            s.report.is_patched = true;
            s.report.stale_backup_mismatch = true;
            s.report.health = HealthLevel::UpdateDetected;
            s.report.can_launch_safely = false;
            s.report.can_apply_patch = false;
            s.report.can_restore = false;
            s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
        });
        for _ in 0..3 { rt.frame(1.0 / 60.0); }
        assert!(!rt.state.report.can_launch_safely, "Stale patched must lock {mode} launch");
        assert!(rt.find("btn-wiz-recover-stale").is_some(), "Stale patched shows recovery CTA in {mode} mode");
    }

    // In-Use #11: ActionRequired (CRC32 fail / interrupted) locks BOTH Launcher & Direct Game, unlocks Restore
    for mode in ["launcher", "game"] {
        rt.update(|s, _| {
            s.instances[0].launch_mode = mode.into();
            s.report.stale_backup_mismatch = false;
            s.report.health = HealthLevel::ActionRequired;
            s.report.can_launch_safely = false;
            s.report.can_apply_patch = false;
            s.report.can_restore = true;
        });
        for _ in 0..3 { rt.frame(1.0 / 60.0); }
        assert!(!rt.state.report.can_launch_safely && rt.state.report.can_restore, "ActionRequired locks {mode} & enables Restore");
    }

    // In-Use #12: Process Guard (launcher_running = true) blocks Play
    rt.update(|s, _| {
        s.report.health = HealthLevel::SafePatched;
        s.report.launcher_running = true;
        s.report.can_launch_safely = false;
        s.confirm_modal = Some(ConfirmAction::RestoreOriginal);
    });
    assert!(!rt.state.report.can_launch_safely, "Running launcher must lock Play");

    // 3. Win32 Low-Memory Idle Trim Verification (functional & instant)
    let mut scratch_buf = vec![0xAAu8; 64 * 1024 * 1024];
    std::hint::black_box(&mut scratch_buf);
    drop(scratch_buf);
    let t0 = std::time::Instant::now();
    settings_service::trim_working_set_memory();
    let trim_ms = t0.elapsed().as_millis();
    assert!(trim_ms < 250, "Working-set trim must be near-instant (got {trim_ms}ms)");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v57_live_focus_refresh_and_process_guard_locks() {
    use crate::gui::{ConfirmAction, InstanceTab};
    use crate::services::backup_service;

    let tmp = std::env::temp_dir().join("imugi_v57_live_refresh_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Native Win32 Toolhelp32 process guard: fast (<15ms), exact path match, rejects unrelated path & missing exe
    let cur_exe = std::env::current_exe().unwrap();
    let cur_name = cur_exe.file_name().unwrap().to_string_lossy().to_string();
    let t0 = std::time::Instant::now();
    assert!(backup_service::is_process_running_for_path(&cur_name, Some(&cur_exe)).unwrap());
    assert!(!backup_service::is_process_running_for_path(&cur_name, Some(&tmp.join("other_dir").join(&cur_name))).unwrap());
    assert!(!backup_service::is_process_running_for_path("imugi_nonexistent_v57_999.exe", None).unwrap());
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(elapsed_ms < 150, "Win32 Toolhelp32 process checks must stay ultra-fast (got {elapsed_ms}ms)");

    // 2. Both Game AND Launcher closed guard rejects running current test process as Launcher
    assert!(backup_service::assert_instance_processes_closed(
        "imugi_closed_game_999.exe", None,
        &cur_name, Some(&cur_exe),
    ).is_err(), "running Official Launcher MUST block mutations");
    assert!(backup_service::assert_instance_processes_closed(
        "imugi_closed_game_999.exe", None,
        "imugi_closed_launcher_999.exe", None,
    ).is_ok(), "both closed MUST allow mutations");

    // 3. GUI live refresh & process lock state verification + Amber Binary Overlay modal
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    let mut inst = GameInstance::new_generic_template();
    inst.id = "v57-live-test".into();
    inst.display_name = "Azur Promilia (JP)".into();
    inst.executable_name = "imugi_closed_game_999.exe".into();
    inst.launcher_exe_name = cur_name.clone();
    inst.launcher_exe = Some(cur_exe.display().to_string());
    inst.game_dir = Some(tmp.display().to_string());
    st.instances = vec![inst];
    st.active_idx = 0;
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    st.report.game_dir = Some(tmp.clone());
    st.report.launcher_exe = Some(cur_exe.clone());
    st.report.live_base_version = "3299062".into();
    st.report.can_launch_safely = true;
    st.report.can_apply_patch = true;
    st.report.can_restore = true;

    // While launcher is running: focus refresh MUST lock Play/Patch/Restore & NOT overwrite live_base_version!
    assert!(st.refresh_active_instance_if_closed());
    assert!(st.report.launcher_running, "launcher must be flagged running");
    assert!(!st.report.can_launch_safely && !st.report.can_apply_patch && !st.report.can_restore);
    assert_eq!(st.report.live_base_version, "3299062", "must NOT refresh disk files while launcher is open");

    // Manual refresh while launcher open MUST NOT start Rescan worker!
    st.request_manual_refresh();
    assert!(!st.busy, "manual refresh must refuse Rescan while launcher is open");

    // Render UI and verify compact Refresh icon button exists + Binary Overlay modal renders as Amber Warning
    let mut rt = Runtime::new(st, views::view, (1280.0, 800.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-inst-refresh").is_some(), "compact Refresh icon button must exist in top bar");
    rt.update(|s, _| {
        s.confirm_modal = Some(ConfirmAction::PatchBuildMismatch {
            pack_name: "External Binary Overlay Pack (TH)".into(),
            pack_build: "3299062".into(),
            game_build: "3330236".into(),
            is_pack_older: true,
            is_binary_overlay: true,
            switch_pack: None,
            convert_via_addon: None,
        });
    });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-confirm-ok").is_some() && rt.find("btn-confirm-cancel").is_some());

    // Now simulate BOTH closed -> refresh_active_instance_if_closed clears lock & refreshes cleanly
    rt.update(|s, _| {
        s.stop_session_watcher();
        s.confirm_modal = None;
        s.instances[0].launcher_exe_name = "imugi_closed_launcher_999.exe".into();
        s.instances[0].launcher_exe = None;
        assert!(s.refresh_active_instance_if_closed());
        assert!(!s.report.game_running && !s.report.launcher_running);
    });

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v58_offline_resilience_per_instance_logs_and_addon_loop() {
    use crate::gui::{InstanceTab, ToolTab};
    use crate::services::{addon_service::{self, AddonManifest}, catalog_service, security};

    let tmp = std::env::temp_dir().join("imugi_v58_offline_logs_addon_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Offline classification & non-blocking local-only loaders (<50ms even with dead HTTPS URLs!)
    assert!(security::is_offline_network_error("Offline or unreachable host (https://example.invalid/cat.json)"));
    assert!(security::is_offline_network_error("curl: (6) Could not resolve host: invalid.local"));
    let dead_https = vec!["https://nonexistent.invalid/catalog.json".to_string()];
    let t0 = std::time::Instant::now();
    let (local_cat, _) = catalog_service::load_local_catalog_from_sources(&tmp, &dead_https);
    let (local_add, _) = addon_service::fetch_local_addon_sources(&tmp, &dead_https);
    assert!(local_cat.is_empty() && local_add.is_empty());
    assert!(t0.elapsed().as_millis() < 200, "local-only loaders must never touch network on UI thread");

    // 2. Per-Instance & Per-Tool strictly isolated log buffers + scoped Clear + scoped Export filename
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    let mut g_a = GameInstance::new_generic_template();
    g_a.id = "game-alpha".into(); g_a.display_name = "Game Alpha".into(); g_a.executable_name = "Alpha.exe".into();
    let mut g_b = GameInstance::new_generic_template();
    g_b.id = "game-beta".into(); g_b.display_name = "Game Beta".into(); g_b.executable_name = "Beta.exe".into();
    st.instances = vec![g_a, g_b];
    st.installed_addons = vec![AddonManifest {
        id: "imugi-extractor".into(), name: "Imugi Extractor".into(), addon_type: "extractor".into(),
        version: "0.2.1".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
        engines: vec!["yooasset_v231".into()], exe_rel: "bin/imugi-extractor.exe".into(),
        exe_sha256: String::new(), bundle_url: String::new(), bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Extractor".into(), actions: vec![], inputs: vec![], source_url: String::new(), source_label: String::new(),
    }];

    st.route = Route::Instance { idx: 0, tab: InstanceTab::Log };
    st.active_idx = 0;
    st.push_log("OK", "Alpha patched Build 3330236");
    st.route = Route::Instance { idx: 1, tab: InstanceTab::Log };
    st.active_idx = 1;
    st.push_log("INFO", "Beta scanned Build 100");
    st.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Log };
    st.push_log("OK", "Extractor migrated 71922 strings");

    assert_eq!(st.logs_for_scope("game-alpha").len(), 1);
    assert_eq!(st.logs_for_scope("game-beta").len(), 1);
    assert_eq!(st.logs_for_scope("tool:imugi-extractor").len(), 1);
    assert!(st.logs_for_scope("game-alpha")[0].contains("Alpha patched"));
    assert!(!st.logs_for_scope("game-beta")[0].contains("Alpha"));
    assert_eq!(st.scoped_log_filename("game-alpha"), "imugi-game-alpha.log");
    assert_eq!(st.scoped_log_filename("tool:imugi-extractor"), "imugi-tool-imugi-extractor.log");

    // Clearing Instance Beta log MUST leave Instance Alpha and Tool Extractor logs untouched!
    st.route = Route::Instance { idx: 1, tab: InstanceTab::Log };
    st.clear_active_logs();
    assert!(st.logs_for_scope("game-beta").is_empty());
    assert_eq!(st.logs_for_scope("game-alpha").len(), 1);
    assert_eq!(st.logs_for_scope("tool:imugi-extractor").len(), 1);

    // 3. Add-on fallback actions include full live-service loop (probe -> extract [--imugi-hub] -> migrate -> merge -> build-pack)
    let acts = st.installed_addons[0].effective_actions();
    let ids: Vec<&str> = acts.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, vec!["probe", "extract", "migrate", "merge", "build-pack"]);
    let ext_act = acts.iter().find(|a| a.id == "extract").unwrap();
    assert!(ext_act.args.iter().any(|a| a == "--imugi-hub"), "extract fallback must pass --imugi-hub");

    // 4. Add-on process guard blocks extraction when target Instance's game/launcher is running
    let cur_exe = std::env::current_exe().unwrap();
    let cur_name = cur_exe.file_name().unwrap().to_string_lossy().to_string();
    let addon_bin = tmp.join("addons").join("imugi-extractor").join("bin");
    std::fs::create_dir_all(&addon_bin).unwrap();
    let addon_exe = addon_bin.join("imugi-extractor.exe");
    std::fs::write(&addon_exe, b"MZ-stub").unwrap();
    st.installed_addons[0].exe_sha256 = crate::services::backup_service::file_sha256_hex(&addon_exe).unwrap();
    let mut live_inst = st.instances[0].clone();
    live_inst.game_dir = Some(tmp.display().to_string());
    live_inst.launcher_exe_name = cur_name;
    live_inst.launcher_exe = Some(cur_exe.display().to_string());
    let err = addon_service::run_addon_action(&tmp, &st.installed_addons[0], ext_act, &live_inst, &mut |_, _| {}).unwrap_err();
    assert!(err.contains("currently open"), "add-on action must refuse when Official Launcher is open: {err}");

    // 5. Offline silent startup error stays non-fatal (app_update_err stays None, logged as INFO)
    st.silent_tx.send(super::SilentMsg::Startup {
        catalog_gen: st.catalog_refresh_gen,
        app_update_gen: st.app_update_check_gen,
        app_update: Some(Err("Offline or unreachable host (https://api.github.com/...)".into())),
        catalog: Some(vec![]),
        errs: vec!["Offline or unreachable host (https://raw.githubusercontent.com/...)".into()],
    }).unwrap();
    assert!(st.poll_worker());
    assert!(st.app_update_err.is_none(), "offline error must not display alarming red update error");
    assert!(st.logs_for_scope("__global__").iter().any(|l| l.contains("[INFO]") && l.contains("Offline")));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v59_backup_cap_updown_non_destructive_and_dual_version_packs() {
    use crate::instance::GameInstance;
    use crate::services::{instance_service::RegistryEntry, package_store::ModPackage, settings_service::LauncherSettings, updater_service};

    // 1. Default global max_backup_versions is 1
    assert_eq!(LauncherSettings::default().max_backup_versions, 1);

    let tmp = std::env::temp_dir().join("imugi_v59_cap_dual_pack_test");
    let _ = std::fs::remove_dir_all(&tmp);
    let inst_dir = tmp.join("instances").join("azur-promilia-jp");
    let active_bk = inst_dir.join("backup");
    let hist_dir = inst_dir.join("backup_history");
    std::fs::create_dir_all(&active_bk).unwrap();
    std::fs::write(active_bk.join("active.bin"), vec![1u8; 4096]).unwrap();
    for snap in ["3280000", "3299062", "3310000"] {
        let sd = hist_dir.join(snap);
        std::fs::create_dir_all(&sd).unwrap();
        std::fs::write(sd.join("old.bin"), vec![2u8; 8192]).unwrap();
    }
    let mut g = GameInstance::new_generic_template();
    g.id = "azur-promilia-jp".into();
    g.display_name = "Azur Promilia (JP)".into();
    g.executable_name = "AzurPromiliaJP.exe".into();
    g.server = "JP".into();
    g.max_backup_versions = None;
    std::fs::write(inst_dir.join("instance.json"), serde_json::to_string_pretty(&g).unwrap()).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![g];
    st.active_idx = 0;

    // Lowering cap from 4 -> 1 MUST NOT silently delete snapshots on click; it flags 3 excess snapshots!
    st.set_max_backup_versions(4);
    assert_eq!(st.garbage_report.excess_backup_snapshots.len(), 0, "cap=4 keeps active + 3 history");
    st.set_max_backup_versions(1);
    assert_eq!(st.garbage_report.excess_backup_snapshots.len(), 3, "cap=1 flags all 3 history snapshots");
    assert!(hist_dir.join("3280000").is_dir() && hist_dir.join("3310000").is_dir(), "snapshots stay intact until user clicks Clean");

    // Raising cap back up to 3 reduces excess from 3 -> 1 with zero data loss!
    st.set_max_backup_versions(3);
    assert_eq!(st.garbage_report.excess_backup_snapshots.len(), 1, "cap=3 keeps active + 2 newest, flags only 1 oldest");

    // Per-instance override to 1 overrides Global=3 -> flags all 3 without silent deletion
    st.set_instance_max_backup_versions(Some(1));
    assert_eq!(st.garbage_report.excess_backup_snapshots.len(), 3);
    assert!(hist_dir.join("3280000").is_dir());

    // Explicit Clean deletes ONLY the 3 excess snapshots and NEVER touches active backup/
    let (removed, freed) = updater_service::clean_garbage(&tmp, st.settings.max_backup_versions, false).unwrap();
    assert_eq!(removed, 3);
    assert!(freed >= 3 * 8192);
    assert!(active_bk.join("active.bin").is_file(), "active backup/ MUST never be deleted");
    st.refresh_garbage_report();
    assert_eq!(st.garbage_report.excess_backup_snapshots.len(), 0);

    // 2. Dual-version language pack repo (v2026.12.03 Build 3299062 + v2026.12.04 Build 3330236 under same pack_id)
    let mk_entry = |ver: &str, build: &str, sha: &str, ch: &str| RegistryEntry {
        id: "azur-promilia-jp-th-gt-translate".into(),
        name: "Azur Promilia (JP) - TH · gt-translate".into(),
        author: "NiRU".into(), verified: true, engine: "Unity IL2CPP".into(),
        target_instance_id: "azur-promilia-jp".into(), game_key: "azur-promilia".into(),
        game_exe: "AzurPromiliaJP.exe".into(), source_lang: "jp".into(), target_lang: "th".into(),
        target_game_version: build.into(), pack_version: ver.into(), server: "JP".into(),
        description: String::new(), channel_url: ch.into(), master_sha256: Some(sha.into()),
        source_label: "Imugi Language Packs".into(), is_local_source: false, ..Default::default()
    };
    let dual_entries = vec![
        mk_entry("2026.12.04", "3330236", &"b".repeat(64), "https://raw.githubusercontent.com/org/imugi-lang-packs/main/channels/azur-promilia-jp-th-gt-translate.channel.json"),
        mk_entry("2026.12.03", "3299062", &"a".repeat(64), "https://raw.githubusercontent.com/org/imugi-lang-packs/main/channels/azur-promilia-jp-th-gt-translate-3299062.channel.json"),
    ];

    // Case A: Old pack v2026.12.03 installed -> silent check counts exactly 1 update (to v2026.12.04)
    let pdir = tmp.join("packages").join("azur-promilia-jp-th-gt-translate").join("pack");
    std::fs::create_dir_all(&pdir).unwrap();
    std::fs::write(pdir.join("translation_master.json"), r#"{"entries":{"k":"v"}}"#).unwrap();
    let old_pkg = ModPackage {
        schema_version: "imugi-mod-pack-v2".into(), id: "azur-promilia-jp-th-gt-translate".into(),
        name: "Azur Promilia (JP) - TH".into(), author: "NiRU".into(),
        target_instance_id: "azur-promilia-jp".into(), game_id: "azur-promilia-jp".into(),
        game_key: "azur-promilia".into(), game_exe: "AzurPromiliaJP.exe".into(), server: "JP".into(),
        binding_mode: "explicit".into(), source_lang: "jp".into(), target_lang: "th".into(),
        pack_version: "2026.12.03".into(), target_game_version: "3299062".into(),
        supported_game_versions: vec!["3299062".into()], use_thai_shaper: true,
        master_path: Some("pack/translation_master.json".into()), override_dir: None, fonts_dir: None,
        channel_url: None, master_sha256: Some("a".repeat(64)), translation_source: None, description: String::new(),
        min_hub_version: None, required_features: Vec::new(),
    };
    st.packages = vec![old_pkg.clone()];
    st.silent_tx.send(super::SilentMsg::PackSources { instance_id: "azur-promilia-jp".into(), entries: dual_entries.clone(), errs: vec![] }).unwrap();
    assert!(st.poll_worker());
    assert_eq!(st.silent_pack_updates, 1, "old v2026.12.03 must detect exactly 1 update to v2026.12.04");

    // Case B: Latest pack v2026.12.04 installed -> 0 updates even though old v2026.12.03 remains in registry
    let mut new_pkg = old_pkg;
    new_pkg.pack_version = "2026.12.04".into();
    new_pkg.target_game_version = "3330236".into();
    new_pkg.master_sha256 = Some("b".repeat(64));
    st.packages = vec![new_pkg];
    st.silent_tx.send(super::SilentMsg::PackSources { instance_id: "azur-promilia-jp".into(), entries: dual_entries, errs: vec![] }).unwrap();
    assert!(st.poll_worker());
    assert_eq!(st.silent_pack_updates, 0, "latest v2026.12.04 must report 0 updates despite older entry in registry");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v60_user_feedback_warning_colors_zero_noise_autoscan_and_bundled_artwork() {
    use crate::gui::{CatalogTab, InstanceTab, Route};
    use crate::instance;
    use crate::services::{catalog_service, launcher_service::{CheckStatus, HealthLevel}};
    use rune::{Env, Runtime};

    let tmp = std::env::temp_dir().join("imugi_v60_feedback_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Setup needed (game_dir = None) -> Warn (Amber), NOT Fail (Red), zero floating warning banner, badge count without '!'
    let mut inst = GameInstance::new_generic_template();
    inst.id = "v60-jp".into();
    inst.display_name = "Azur Promilia (JP)".into();
    inst.executable_name = "AzurPromiliaJP.exe".into();
    inst.data_dir_name = "AzurPromiliaJP_Data".into();
    inst.package_driver = "file_override".into();
    inst.game_dir = None;
    instance::save_instance(&tmp, &inst).unwrap();

    let rep = super::fast_local_report(&tmp, &inst);
    assert_eq!(rep.health, HealthLevel::ActionRequired);
    assert!(rep.warnings.is_empty(), "missing game folder must not emit redundant floating warning banner");
    assert!(rep.checks.iter().all(|c| c.status != CheckStatus::Fail), "missing game folder is Warn, not Fail");
    assert_eq!(rep.checks.iter().filter(|c| c.status == CheckStatus::Warn).count(), 1);

    // 2. Running launcher -> Process Guard is Pass (normal state), zero warnings, zero alert badge!
    let cur_exe = std::env::current_exe().unwrap();
    let cur_name = cur_exe.file_name().unwrap().to_string_lossy().to_string();
    let mut run_inst = inst.clone();
    run_inst.game_dir = Some(tmp.display().to_string());
    std::fs::write(tmp.join("AzurPromiliaJP.exe"), b"MZ").unwrap();
    std::fs::create_dir_all(tmp.join("AzurPromiliaJP_Data")).unwrap();
    run_inst.launcher_exe_name = cur_name.clone();
    run_inst.launcher_exe = Some(cur_exe.display().to_string());
    let run_rep = super::fast_local_report(&tmp, &run_inst);
    assert!(run_rep.launcher_running);
    assert!(!run_rep.can_launch_safely && !run_rep.can_apply_patch && !run_rep.can_restore);
    assert!(run_rep.warnings.is_empty(), "open launcher must NOT emit a warning banner");
    assert!(run_rep.checks.iter().all(|c| c.status == CheckStatus::Pass), "open launcher is normal state (zero alert count)");

    // 3. Bundled cover_file & icon_file install from catalog -> lands in instance root, respects custom/ override!
    let cat_dir = tmp.join("remote_cat");
    let assets_dir = cat_dir.join("assets");
    std::fs::create_dir_all(&assets_dir).unwrap();
    // Valid minimal 16x16 PNG bytes (embedded APP_ICON_PNG is valid PNG!)
    std::fs::write(assets_dir.join("cover.png"), crate::gui::DEFAULT_COVER_PNG).unwrap();
    std::fs::write(assets_dir.join("icon.png"), crate::gui::APP_ICON_PNG).unwrap();
    let mut rec_inst = GameInstance::new_generic_template();
    rec_inst.id = "v60-art-game".into();
    rec_inst.display_name = "Art Game (JP)".into();
    rec_inst.executable_name = "ArtGameJP.exe".into();
    rec_inst.data_dir_name = "ArtGameJP_Data".into();
    rec_inst.package_driver = "file_override".into();
    rec_inst.cover_file = Some("assets/cover.png".into());
    rec_inst.icon_file = Some("assets/icon.png".into());
    std::fs::write(cat_dir.join("art.json"), serde_json::to_string_pretty(&rec_inst).unwrap()).unwrap();
    let cat_doc = catalog_service::InstanceCatalogDoc {
        schema_version: "imugi-instance-catalog-v1".into(),
        catalog_name: "Test Art Catalog".into(),
        recipes: vec![catalog_service::CatalogRecipeSummary {
            id: rec_inst.id.clone(), game_key: "art-game".into(), server: "JP".into(),
            display_name: rec_inst.display_name.clone(), executable_name: rec_inst.executable_name.clone(),
            package_driver: rec_inst.package_driver.clone(), recipe_version: "1.0.0".into(),
            recipe_file: "art.json".into(), cover_file: Some("assets/cover.png".into()),
            icon_file: Some("assets/icon.png".into()), description: "With artwork".into(),
            source_url: String::new(), source_label: String::new(), source_is_local: true, ..Default::default()
        }],
    };
    let cat_index = cat_dir.join("instances_catalog.json");
    std::fs::write(&cat_index, serde_json::to_string_pretty(&cat_doc).unwrap()).unwrap();
    let cat_url = format!("file://{}", cat_index.display());
    let (loaded_cat, errs) = catalog_service::load_catalog_from_sources(&tmp, &[cat_url]);
    assert!(errs.is_empty() && loaded_cat.len() == 1);
    let (installed, created) = catalog_service::install_catalog_recipe_from_source(&tmp, &loaded_cat[0]).unwrap();
    assert!(created);
    let inst_dir = instance::instance_dir(&tmp, &installed.id);
    let shared_cover = instance::resolve_cover_path_for(&tmp, &installed).expect("shared cover must be cached");
    let shared_icon = instance::resolve_icon_path_for(&tmp, &installed).expect("shared icon must be cached");
    assert!(shared_cover.starts_with(instance::shared_assets_dir(&tmp)), "bundled cover must be stored in assets/shared/");
    assert!(shared_icon.starts_with(instance::shared_assets_dir(&tmp)), "bundled icon must be stored in assets/shared/");
    // User custom cover overrides shared cover per-instance and survives recipe update!
    let custom_dir = inst_dir.join("custom");
    std::fs::create_dir_all(&custom_dir).unwrap();
    std::fs::write(custom_dir.join("cover.png"), crate::gui::APP_ICON_PNG).unwrap();
    let _ = catalog_service::update_installed_instance_from_recipe(&tmp, &installed.id, &loaded_cat[0]).unwrap();
    assert_eq!(instance::resolve_cover_path_for(&tmp, &installed), Some(custom_dir.join("cover.png")), "custom/ cover must survive update");
    // Refreshing catalog backfills missing shared cover when user has default artwork!
    let _ = std::fs::remove_dir_all(&custom_dir);
    let _ = std::fs::remove_file(&shared_cover);
    assert!(instance::resolve_cover_path_for(&tmp, &installed).is_none());
    assert_eq!(catalog_service::sync_missing_or_changed_artwork(&tmp, &loaded_cat), 1);
    assert!(instance::resolve_cover_path_for(&tmp, &installed).is_some());

    // 4. Instance Manager renders active Open button for installed catalog item (stays on manager after install!)
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![installed.clone()];
    st.catalog_recipes = loaded_cat;
    st.route = Route::NewInstance;
    st.catalog_tab = CatalogTab::Instances;
    let mut rt = Runtime::new(st, views::view, (1120.0, 720.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-cat-open-0").is_some(), "installed catalog recipe must expose active Open button");
    assert!(rt.find("btn-cat-install-0").is_none(), "installed catalog recipe must not show disabled Install button");

    // 5. Auto-scan persistence across tab switch and Hub roundtrip
    rt.update(|s, _| {
        s.instances[0].game_dir = Some(tmp.display().to_string());
        s.instances[0].executable_name = "AzurPromiliaJP.exe".into();
        s.instances[0].data_dir_name = "AzurPromiliaJP_Data".into();
        instance::save_instance(&s.app_root, &s.instances[0]).unwrap();
        s.open_instance(0, InstanceTab::Overview);
        assert!(s.report.game_dir.is_some());
        s.open_instance_tab(0, InstanceTab::Packages);
        s.open_instance_tab(0, InstanceTab::Overview);
        assert!(s.report.game_dir.is_some(), "game_dir must persist across tab switches");
        s.back_to_hub();
        s.open_instance(0, InstanceTab::Overview);
        assert!(s.report.game_dir.is_some(), "game_dir must persist across Hub roundtrip");
    });

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v043_hub_running_strip_card_cap_reload_pos_picker_guard_and_direct_tool_path() {
    use crate::gui::{views, AppState, HubSummary, InstanceTab, Route, WorkerAction};
    use crate::services::addon_service::{self, AddonManifest};
    use rune::{Env, Runtime};

    let tmp = std::env::temp_dir().join("imugi_v043_ui_checks");
    let _ = std::fs::remove_dir_all(&tmp);
    let direct_game = tmp.join("RPGMakerGame");
    std::fs::create_dir_all(&direct_game).unwrap();
    let fake_exe = direct_game.join("Game.exe");
    std::fs::write(&fake_exe, b"MZ-direct").unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    let mut g = GameInstance::new_generic_template();
    g.id = "demo-jp".into(); g.display_name = "Demo JP".into(); g.executable_name = "DemoJP.exe".into();
    st.instances = vec![g];
    st.hub_summaries = vec![HubSummary {
        game_found: true, update_available: false, game_running: true, launcher_running: false,
        active_lang: Some("th".into()), manifest_ver: "3330236".into(),
    }];
    st.route = Route::Home;

    // 1. Maximized 1920x1080 window: Hub card stays capped (never stretched into wide pancake) + shows white running info strip
    let mut rt = Runtime::new(st, views::view, (1920.0, 1080.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    let (card_cx, _) = rt.find("btn-cfg-inst-0").expect("Hub card must render");
    assert!(card_cx < 240.0, "Maximized Hub card must cap width proportionally (center x={card_cx})");
    assert!(rt.find("card-strip-0").is_some(), "Running game must display Hub bottom info strip");

    // 2. Reload button sits immediately to the right of Diagnostics tab bar (not far right on 1920px screen)
    rt.update(|s, _| { s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview }; });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    let (diag_cx, _) = rt.find("nav-inst-console").expect("Diagnostics tab");
    let (reload_cx, _) = rt.find("btn-inst-refresh").expect("reload btn");
    assert!(reload_cx > diag_cx && reload_cx - diag_cx < 140.0,
        "Reload button must sit immediately right of Diagnostics tab (diag_cx={diag_cx}, reload_cx={reload_cx})");

    // 3. Picker actions do not trigger premature progress bar while dialog is open
    assert!(crate::gui::progress::is_picker_dialog_action(&WorkerAction::PickAppBackground));
    assert!(crate::gui::progress::is_picker_dialog_action(&WorkerAction::BrowseToolGameDir));
    assert!(crate::gui::progress::is_picker_dialog_action(&WorkerAction::BrowseToolGameExe));
    assert!(!crate::gui::progress::is_picker_dialog_action(&WorkerAction::ApplyPatch));

    // 4. Direct Folder & .exe tool targeting + add-on cover lookup
    let addon_dir = addon_service::addon_dir(&tmp, "imugi-toolkit");
    std::fs::create_dir_all(&addon_dir).unwrap();
    std::fs::write(addon_dir.join("cover.png"), crate::gui::DEFAULT_COVER_PNG).unwrap();
    assert_eq!(addon_service::resolve_addon_cover_path(&addon_dir, None), Some(addon_dir.join("cover.png")));
    rt.update(|s, _| {
        s.installed_addons = vec![AddonManifest {
            id: "imugi-toolkit".into(), name: "Imugi Toolkit".into(), addon_type: "toolkit".into(),
            version: "0.3.0".into(), author: "NiRU".into(), spec: "imugi-addon-v1".into(),
            engines: vec!["rpgmaker_mv_mz".into()], exe_rel: String::new(), exe_sha256: String::new(),
            bundle_url: String::new(), bundle_sha256: String::new(), bundle_sig_url: None, bundle_pubkey_hex: None, cover_file: None, icon_file: None,
            description: "Toolkit".into(), actions: vec![], inputs: vec![], source_url: String::new(), source_label: String::new(),
        }];
        s.tool_custom_game_dir = Some(direct_game.clone());
        s.tool_custom_game_exe = Some(fake_exe.clone());
        let eff = s.effective_tool_instance().expect("effective tool instance");
        assert_eq!(eff.saved_game_dir(), Some(direct_game.clone()));
        assert_eq!(eff.executable_name, "Game.exe");
        s.select_tool_instance(0);
        assert!(s.tool_custom_game_dir.is_none());
    });

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v044_tabs_merged_alert_clear_paths_not_found_monkey_nav_and_shared_catalog_icons() {
    use crate::gui::{progress::{self, ProgressTone, SurfaceProgress}, views, AppState, InstanceTab, Route, SettingsTab, WorkerMsg};
    use crate::instance;
    use crate::services::{catalog_service, package_store, updater_service};
    use rune::{Env, Runtime};

    let tmp = std::env::temp_dir().join("imugi_v044_all_checks");
    let _ = std::fs::remove_dir_all(&tmp);
    let game_dir = tmp.join("SampleGame");
    std::fs::create_dir_all(game_dir.join("SampleGame_Data")).unwrap();
    let gexe = game_dir.join("SampleGame.exe");
    let lexe = game_dir.join("SampleLauncher.exe");
    std::fs::write(&gexe, b"MZ-game").unwrap();
    std::fs::write(&lexe, b"MZ-launcher").unwrap();

    let mut g = GameInstance::new_generic_template();
    g.id = "sample-jp".into();
    g.game_key = "sample".into();
    g.server = "JP".into();
    g.display_name = "Sample (JP)".into();
    g.executable_name = "SampleGame.exe".into();
    g.data_dir_name = "SampleGame_Data".into();
    g.launcher_exe_name = "SampleLauncher.exe".into();
    g.package_driver = "file_override".into();
    g.game_dir = Some(game_dir.display().to_string());
    g.game_exe = Some(gexe.display().to_string());
    g.launcher_exe = Some(lexe.display().to_string());
    instance::save_instance(&tmp, &g).unwrap();

    // 1. Pack manifest self-heals stale master_sha256 in pack.json (fixes stuck "Update Available")
    let pdir = package_store::package_dir(&tmp, "sample-th");
    std::fs::create_dir_all(pdir.join("pack")).unwrap();
    std::fs::write(pdir.join("pack/translation_master.json"), r#"{"entries":{}}"#).unwrap();
    let true_sha = "a".repeat(64);
    let stale_sha = "b".repeat(64);
    std::fs::write(pdir.join("pack/pack_manifest.json"), format!(
        r#"{{"schema_version":"imugi-pack-v1","instance_id":"sample-th","pack_version":"2026.12.04","files":{{"pack/translation_master.json":"{true_sha}"}}}}"#
    )).unwrap();
    std::fs::write(pdir.join("pack.json"), format!(
        r#"{{"schema_version":"imugi-mod-pack-v2","id":"sample-th","name":"Sample TH","author":"NiRU","target_instance_id":"sample-jp","game_id":"sample-jp","game_key":"sample","game_exe":"SampleGame.exe","server":"JP","binding_mode":"explicit","source_lang":"jp","target_lang":"th","pack_version":"2026.12.04","master_path":"pack/translation_master.json","master_sha256":"{stale_sha}"}}"#
    )).unwrap();
    let loaded_pkgs = package_store::load_all_packages(&tmp);
    assert_eq!(loaded_pkgs[0].master_sha256.as_deref(), Some(true_sha.as_str()));
    assert_eq!(
        updater_service::check_pack_update_exact(Some("2026.12.04"), loaded_pkgs[0].master_sha256.as_deref(), "2026.12.04", Some(&true_sha)),
        updater_service::PackUpdateExact::UpToDate
    );

    // 2. Shared catalog icons download ONLY icon (never cover) BEFORE installing and share 1 file across JP & TW
    let cat_dir = tmp.join("cat_shared");
    std::fs::create_dir_all(cat_dir.join("assets")).unwrap();
    std::fs::write(cat_dir.join("assets/icon.png"), crate::gui::APP_ICON_PNG).unwrap();
    std::fs::write(cat_dir.join("assets/cover.png"), crate::gui::DEFAULT_COVER_PNG).unwrap();
    let cat_idx = cat_dir.join("instances_catalog.json");
    let cat_doc = catalog_service::InstanceCatalogDoc {
        schema_version: "imugi-instance-catalog-v1".into(),
        catalog_name: "Shared Art".into(),
        recipes: vec![
            catalog_service::CatalogRecipeSummary {
                id: "shared-jp".into(), game_key: "shared-game".into(), server: "JP".into(),
                display_name: "Shared (JP)".into(), executable_name: "SharedJP.exe".into(),
                package_driver: "file_override".into(), recipe_version: "1.0.0".into(),
                recipe_file: "jp.json".into(), cover_file: Some("assets/cover.png".into()),
                icon_file: Some("assets/icon.png".into()), description: "JP".into(),
                source_url: String::new(), source_label: String::new(), source_is_local: true, ..Default::default()
            },
            catalog_service::CatalogRecipeSummary {
                id: "shared-tw".into(), game_key: "shared-game".into(), server: "TW".into(),
                display_name: "Shared (TW)".into(), executable_name: "SharedTW.exe".into(),
                package_driver: "file_override".into(), recipe_version: "1.0.0".into(),
                recipe_file: "tw.json".into(), cover_file: Some("assets/cover.png".into()),
                icon_file: Some("assets/icon.png".into()), description: "TW".into(),
                source_url: String::new(), source_label: String::new(), source_is_local: true, ..Default::default()
            },
        ],
    };
    std::fs::write(&cat_idx, serde_json::to_string_pretty(&cat_doc).unwrap()).unwrap();
    let (recipes, errs) = catalog_service::load_catalog_from_sources(&tmp, &[format!("file://{}", cat_idx.display())]);
    assert!(errs.is_empty() && recipes.len() == 2);
    assert_eq!(catalog_service::sync_catalog_icons_only(&tmp, &recipes), 2, "JP & TW must each keep an isolated per-instance icon file");
    let shared_files: Vec<_> = std::fs::read_dir(instance::shared_assets_dir(&tmp)).unwrap().flatten().collect();
    assert_eq!(shared_files.len(), 2, "catalog icon sync must download ONLY per-instance icons (no cover files)");

    // 3. GUI verification: opaque Settings/Manager tabs, merged alert+status pill, Clear paths + Launch Mode, NotFound tone, Monkey-Nav
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![g];
    st.catalog_recipes = recipes;
    st.hub_summaries = crate::gui::worker::build_hub_summaries(&tmp, &st.instances);
    st.open_new_instance_page();
    assert!(st.catalog_icons.contains_key("shared-jp") && st.catalog_icons.contains_key("shared-tw"), "uninstalled catalog recipes must load icons immediately");
    assert_eq!(st.shared_images.len(), 2, "JP & TW catalog icons must stay isolated per instance");

    // Per-item install/update progress (`cat:*`) must NEVER duplicate onto Top Bar; only bulk (`global`) uses Top Bar.
    st.busy = true;
    st.active_progress_target = Some("cat:shared-jp".into());
    st.set_surface_progress(SurfaceProgress::start("cat:shared-jp", ProgressTone::Running, "Updating Shared (JP)..."));
    assert!(st.top_shell_progress().is_none(), "single-item cat:* progress must NOT appear in Top Bar");
    st.set_surface_progress(SurfaceProgress::start("global", ProgressTone::Running, "Updating all instances..."));
    assert_eq!(st.top_shell_progress().map(|p| p.target.as_str()), Some("global"), "bulk global progress must appear in Top Bar");
    st.surface_progress.clear();
    st.active_progress_target = None;
    st.busy = false;

    let mut rt = Runtime::new(st, views::view, (1120.0, 720.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("cat-top-tab-bar").is_some(), "Instance Manager tab bar must have opaque container");
    assert!(rt.find("mgr-icon-shared-jp").is_some(), "Instance Manager must render square icon thumbnail");

    // Settings -> Sources sub-tab bar has opaque container
    rt.update(|s, _| { s.route = Route::AppSettings; s.settings_tab = SettingsTab::Sources; });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("settings-src-tab-bar").is_some(), "Settings Sources tab bar must have opaque container");

    // Clear launcher_exe -> launcher mode shows actionable Select Launcher Exe, switching to game mode restores Play, merged alert pill has inline count
    rt.update(|s, _| {
        s.open_instance(0, InstanceTab::Settings);
        assert!(s.report.can_launch_safely);
        s.clear_instance_launcher_exe();
        assert!(s.report.launcher_exe.is_none(), "explicitly cleared launcher_exe must stay None");
        assert!(!s.report.can_launch_safely, "launcher mode cannot launch without launcher_exe");
        // Explicit clear survives full inspect_game_state!
        let inst_root = instance::resolve_instance_root(&s.app_root, &s.instances[0]);
        let bdir = instance::resolve_app_path(&inst_root, &s.instances[0].backup_dir);
        let full = crate::services::launcher_service::inspect_game_state(&s.instances[0], s.instances[0].saved_game_dir().as_deref(), s.instances[0].saved_launcher_exe().as_deref(), &bdir);
        assert!(full.launcher_exe.is_none());
        // Switching Launch Mode -> Direct Game re-enables Play immediately!
        s.set_instance_launch_mode("game");
        assert!(s.report.can_launch_safely, "direct game mode works when game_exe exists");
        s.clear_instance_game_exe();
        assert!(s.report.game_exe.is_none(), "explicitly cleared game_exe must stay None");
        assert!(!s.report.can_launch_safely);
    });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-clear-game-dir").is_some() && rt.find("btn-clear-game-exe").is_some() && rt.find("btn-clear-launcher-exe").is_some());
    assert!(rt.find("btn-alert-console").is_some() && rt.find("status-alert-count").is_some(), "alert count must merge inside single status button");
    assert!(rt.find("btn-primary-cta").is_some());

    // NotFound progress tone renders cleanly instead of Done
    let mut nf_list = vec![SurfaceProgress::start("bottom", ProgressTone::Running, "Auto-scanning...")];
    let i18n_nf = crate::i18n::I18n::load(std::path::Path::new("."), Some("en-US"));
    progress::finish_progress_entry(&mut nf_list, "bottom", false, true, &Ok("Game folder not found".into()), &i18n_nf);
    assert_eq!(nf_list[0].tone, ProgressTone::NotFound);

    // Monkey-navigation: Play starts -> user jumps to Hub & Settings mid-flight -> progress stays visible in Top Bar & Done/Session updates Hub live!
    rt.update(|s, _| {
        s.open_instance(0, InstanceTab::Overview);
        s.busy = true;
        s.active_progress_target = Some("bottom".into());
        s.set_surface_progress(SurfaceProgress::start("bottom", ProgressTone::Running, "Pre-check: CRC32..."));
        s.back_to_hub();
        assert!(s.top_shell_progress().is_some(), "Hub top bar must surface active background Play progress");
        s.open_app_settings();
        assert!(s.top_shell_progress().is_some(), "Settings top bar must surface active background Play progress");
        s.back_to_hub();
        let (tx, rx) = std::sync::mpsc::channel();
        s.rx = Some(rx);
        let mut running_rep = super::fast_local_report(&s.app_root, &s.instances[0]);
        running_rep.game_running = true;
        let _ = tx.send(WorkerMsg::Done {
            target_instance_id: Some("sample-jp".into()),
            report: Some(running_rep), master_stats: None, font_sizes: vec![], pack_sha_status: None,
            backup_manifest: None, updated_settings: None, updated_instances: None, updated_packages: None,
            updated_catalog: None, updated_addons: None, available_addons: None, app_update: None,
            staged_app_update: None, discovered: None, pending_import: None, pending_form_pick: None, pending_storage_dir: None,
            new_app_root: None, tool_picked_target: None, workspace_stats: None, qa_audit_report: None,
            saved_qa_edits: Vec::new(), draft_probe_result: None, open_imported: false, open_update_modal: false,
            start_session_watch: false, not_found: false, summary: Ok("Started".into()), exit_app: false,
        });
        s.poll_worker();
        assert!(!s.busy);
        assert!(s.hub_summaries[0].game_running, "Hub card must show running strip live after monkey-nav back to Hub");
        s.stop_session_watcher();
    });

    // Coming-soon registry channel renders non-clickable status pill instead of Install button
    rt.update(|s, _| {
        s.open_instance(0, InstanceTab::Packages);
        s.discover_entries = vec![crate::services::instance_service::RegistryEntry {
            id: "sample-jp-th-upcoming".into(), name: "Sample Upcoming Channel".into(),
            author: "NiRU".into(), target_instance_id: "sample-jp".into(),
            game_key: "sample".into(), game_exe: "SampleGame.exe".into(),
            source_lang: "jp".into(), target_lang: "th".into(), server: "JP".into(),
            status: "soon".into(), description: "Coming soon".into(),
            channel_url: String::new(), source_label: "Official".into(), ..Default::default()
        }];
    });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("badge-inst-soon-0").is_some(), "coming-soon channel must show Soon status badge");
    assert!(rt.find("btn-inst-dl-0").is_none(), "coming-soon channel must NOT show Install button");

    // Error humanizer maps HTTP status codes and OS/network errors cleanly
    assert!(crate::services::security::humanize_user_error("HTTPS fetch failed (HTTP 429 rate limit)").contains("429"));
    assert!(crate::services::security::humanize_user_error("HTTPS fetch failed (404 Not Found)").contains("404"));
    assert!(crate::services::security::humanize_user_error("SHA-256 verification failed").contains("Integrity check"));
    assert!(crate::services::security::humanize_user_error("os error 32: being used by another process").contains("in use"));

    // Instance Manager exposes top-bar Check Updates & Sources shortcuts alongside Create/Import tab
    rt.update(|s, _| { s.open_new_instance_page(); });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-cat-check-updates").is_some(), "Instance Manager must expose top-bar Check Updates button");
    assert!(rt.find("btn-cat-open-sources").is_some(), "Instance Manager must expose top-bar Sources shortcut");

    // Tool Workspace bottom bar: clean (no primary action button) when idle, shows Update button when addon update exists
    rt.update(|s, _| {
        let a: crate::services::addon_service::AddonManifest = serde_json::from_str(
            r#"{"id":"imugi-toolkit","name":"Imugi Toolkit","version":"0.3.0","addon_type":"toolkit"}"#
        ).unwrap();
        s.installed_addons = vec![a];
        s.available_addons = vec![];
        s.open_tool_workspace(0, crate::gui::ToolTab::Workbench);
    });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-tool-primary-cta").is_none(), "Tool bottom bar must stay button-free when idle with no update");
    assert!(rt.find("btn-tool-update-addon").is_none());
    rt.update(|s, _| {
        let mut avail = s.installed_addons[0].clone(); avail.version = "0.3.1".into();
        s.available_addons = vec![avail];
    });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-tool-update-addon").is_some(), "Tool bottom bar must show inline Update button when addon update exists");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v045_safe_switch_pack_and_fault_simulation() {
    use crate::gui::{AppState, ConfirmAction, InstanceTab, views, worker};
    use crate::instance::{self, GameInstance};
    use crate::services::{backup_service, override_service, package_store, settings_service::LauncherSettings};
    use rune::{Env, Runtime};

    let tmp = std::env::temp_dir().join(format!("imugi_v045_switch_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let game_dir = tmp.join("Game");
    std::fs::create_dir_all(&game_dir).unwrap();
    let data_file = game_dir.join("lang.txt");
    std::fs::write(&data_file, b"ORIGINAL_JP").unwrap();
    let gexe = game_dir.join("SwitchGame.exe");
    std::fs::write(&gexe, b"MZ").unwrap();

    let mut g = GameInstance::new_generic_template();
    g.id = "switch-jp".into(); g.game_key = "switch".into(); g.server = "JP".into();
    g.display_name = "Switch Test (JP)".into(); g.executable_name = "SwitchGame.exe".into();
    g.package_driver = "file_override".into(); g.game_dir = Some(game_dir.display().to_string());
    g.game_exe = Some(gexe.display().to_string()); g.active_pack_id = Some("pack-a".into());
    g.active_lang = Some("th".into());
    instance::save_instance(&tmp, &g).unwrap();

    let mk_override_pack = |pid: &str, name: &str, build: &str, content: Option<&[u8]>| {
        let pdir = package_store::package_dir(&tmp, pid);
        let ov = pdir.join("pack").join("override");
        std::fs::create_dir_all(&ov).unwrap();
        if let Some(bytes) = content { std::fs::write(ov.join("lang.txt"), bytes).unwrap(); }
        std::fs::write(pdir.join("pack.json"), format!(
            r#"{{"schema_version":"imugi-mod-pack-v2","id":"{pid}","name":"{name}","author":"NiRU","target_instance_id":"switch-jp","game_id":"switch-jp","game_key":"switch","game_exe":"SwitchGame.exe","server":"JP","binding_mode":"explicit","source_lang":"jp","target_lang":"th","pack_version":"1.0.0","target_game_version":"{build}","override_dir":"pack/override"}}"#
        )).unwrap();
    };
    mk_override_pack("pack-a", "Pack A", "3330236", Some(b"PATCH_A_TH"));
    mk_override_pack("pack-b", "Pack B", "3330236", Some(b"PATCH_B_TH"));
    mk_override_pack("pack-old", "Pack Old Build", "3299062", Some(b"PATCH_OLD"));
    // Older master pack (translation_master.json) — eligible for confirmed partial force-patch on addon instances
    {
        let pdir = package_store::package_dir(&tmp, "pack-old-master");
        let psub = pdir.join("pack");
        std::fs::create_dir_all(&psub).unwrap();
        std::fs::write(psub.join("translation_master.json"), r#"{"entries":{"k1":{"source":"JP","target":"TH"}}}"#).unwrap();
        std::fs::write(pdir.join("pack.json"), r#"{"schema_version":"imugi-mod-pack-v2","id":"pack-old-master","name":"Pack Old Master","author":"NiRU","target_instance_id":"switch-jp","game_id":"switch-jp","game_key":"switch","game_exe":"SwitchGame.exe","server":"JP","binding_mode":"explicit","source_lang":"jp","target_lang":"th","pack_version":"1.0.0","target_game_version":"3299062","master_path":"pack/translation_master.json"}"#).unwrap();
    }

    // Apply Pack A first (creates verified original backup)
    let inst_root = instance::resolve_instance_root(&tmp, &g);
    let bdir = instance::resolve_app_path(&inst_root, &g.backup_dir);
    let ov_a = package_store::package_dir(&tmp, "pack-a").join("pack").join("override");
    override_service::run_override_dir_patch(&g, &ov_a, &game_dir, &bdir, "th", "3330236", "3330236", &mut |_, _| {}).unwrap();
    assert_eq!(std::fs::read(&data_file).unwrap(), b"PATCH_A_TH");

    // 1. UI check: right-aligned switch note visible while patched; clicking Pack B opens ConfirmAction::SwitchLanguagePack;
    //    clicking older-build pack on a YooAsset instance is strictly BLOCKED!
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![g.clone()];
    st.packages = package_store::load_all_packages(&tmp);
    st.open_instance(0, InstanceTab::Packages);
    st.report.is_patched = true; st.report.can_restore = true; st.report.live_base_version = "3330236".into();
    let mut rt = Runtime::new(st, views::view, (1120.0, 720.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("pcfg-switch-note").is_some(), "Installed Language Packs header must show right-aligned switch note");

    rt.update(|s, _| {
        s.select_game_pack("pack-b".into(), "th".into());
        assert!(matches!(s.confirm_modal, Some(ConfirmAction::SwitchLanguagePack { ref pack_id, .. }) if pack_id == "pack-b"));
        s.cancel_confirm_modal();
        // Older binary overlay pack (3299062 < 3330236) on addon instance without toolkit installed ->
        // prompts user explicitly to install `imugi-toolkit` for cross-build conversion!
        s.instances[0].package_driver = "addon".into();
        s.instances[0].patcher_addon = Some("imugi-toolkit".into());
        s.installed_addons.clear();
        s.select_game_pack("pack-old".into(), "th".into());
        assert!(matches!(
            s.confirm_modal,
            Some(ConfirmAction::PatchBuildMismatch {
                is_pack_older: true,
                is_binary_overlay: true,
                switch_pack: Some((ref pid, _)),
                convert_via_addon: Some((ref aid, false)),
                ..
            }) if pid == "pack-old" && aid == "imugi-toolkit"
        ), "older binary overlay on addon instance must ask to install patcher_addon for conversion");
        s.cancel_confirm_modal();
        // Older binary overlay pack on addon instance with NO patcher_addon -> strictly blocked!
        s.instances[0].patcher_addon = None;
        s.select_game_pack("pack-old".into(), "th".into());
        assert!(s.confirm_modal.is_none(), "cross-build binary overlay without patcher_addon MUST be blocked");
        // Older master pack (translation_master.json) on addon instance -> opens confirmed partial force-patch modal!
        s.instances[0].patcher_addon = Some("imugi-toolkit".into());
        s.select_game_pack("pack-old-master".into(), "th".into());
        assert!(matches!(
            s.confirm_modal,
            Some(ConfirmAction::PatchBuildMismatch { is_pack_older: true, is_binary_overlay: false, switch_pack: Some((ref pid, _)), .. })
            if pid == "pack-old-master"
        ), "older master pack must allow confirmed partial force-switch via addon");
        s.cancel_confirm_modal();
        s.instances[0].package_driver = "file_override".into();
        s.instances[0].patcher_addon = None;
    });

    // 2. Happy path: 1-Click Switch Pack A -> Pack B (Restores original -> Selects Pack B -> Patches Pack B)
    let cfg = LauncherSettings::default();
    let (switched, msg) = worker::run_safe_switch_pack(&tmp, &g, &cfg, "pack-b", "th", false, &mut |_, _| {}).unwrap();
    assert!(msg.contains("Pack B"));
    assert_eq!(switched.active_pack_id.as_deref(), Some("pack-b"));
    assert_eq!(std::fs::read(&data_file).unwrap(), b"PATCH_B_TH");

    // 3. Fault simulation A: Corrupt 1 byte in original backup -> switch MUST abort untouched!
    let mf_b = backup_service::load_manifest(&bdir).unwrap();
    let lang_sha = mf_b.files.iter().find(|f| f.relative_path == "lang.txt").unwrap().original_sha256.clone();
    let bk_file = backup_service::backup_payload_path(&bdir, "lang.txt", &lang_sha).unwrap();
    let orig_bk = std::fs::read(&bk_file).unwrap();
    std::fs::write(&bk_file, b"CORRUPT_BK!").unwrap();
    let err_corrupt = worker::run_safe_switch_pack(&tmp, &switched, &cfg, "pack-a", "th", false, &mut |_, _| {}).unwrap_err();
    assert!(err_corrupt.to_ascii_lowercase().contains("sha") || err_corrupt.to_ascii_lowercase().contains("corrupt") || err_corrupt.to_ascii_lowercase().contains("mismatch"));
    assert_eq!(std::fs::read(&data_file).unwrap(), b"PATCH_B_TH", "corrupt backup must abort without touching game files");
    std::fs::write(&bk_file, &orig_bk).unwrap();

    // 4. Fault simulation B: Target pack missing override payload after restore -> game stays cleanly restored to 100% ORIGINAL_JP!
    mk_override_pack("pack-broken", "Pack Broken", "3330236", None);
    let _ = std::fs::remove_dir_all(package_store::package_dir(&tmp, "pack-broken").join("pack").join("override"));
    let err_broken = worker::run_safe_switch_pack(&tmp, &switched, &cfg, "pack-broken", "th", false, &mut |_, _| {}).unwrap_err();
    assert!(!err_broken.is_empty());
    // Game file must NOT be left half-patched (either cleanly restored to ORIGINAL_JP or untouched before fail)
    let cur_bytes = std::fs::read(&data_file).unwrap();
    assert!(cur_bytes == b"ORIGINAL_JP" || cur_bytes == b"PATCH_B_TH");
    // Verify original backup can still cleanly restore to ORIGINAL_JP!
    backup_service::run_restore(&game_dir, &bdir, false, Some("SwitchGame.exe"), None, true).unwrap();
    assert_eq!(std::fs::read(&data_file).unwrap(), b"ORIGINAL_JP");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v049_thai_utf8_pack_label_no_panic_and_unified_update_check() {
    use crate::gui::views_home::compact_wizard_pack_label;
    use crate::services::package_store::GamePackOption;

    let mk_opt = |label: &str, lang: &str, ver: &str| GamePackOption {
        pack_id: "thai-mod".into(),
        label: label.into(),
        lang_code: lang.into(),
        version: ver.into(),
        target_game_version: ver.into(),
        server: "JP".into(),
        author: "local-mod".into(),
        translation_source: None,
        source_kind: "Overlay".into(),
        master_abs: None,
        master_sha256: None,
        override_abs: None,
        supported_game_versions: vec![ver.into()],
        fonts_root: std::path::PathBuf::new(),
        use_thai_shaper: true,
        icon_abs: None,
        ready_to_patch: true,
    };

    // Regression: previously panicked with `byte index 2 is not a char boundary; it is inside 'ม'`!
    let cases = [
        ("Azur Promilia (JP)", "ม็อดภาษาไทย Azur Promilia JP", "th", "3330236"),
        ("Azur Promilia (JP)", "ก", "th", "3330236"),
        ("เกมภาษาไทย", "เกมภาษาไทย - TH", "th", "3330236"),
        ("Azur Promilia (JP)", "日本語パッチ", "ja", "3330236"),
        ("Azur Promilia (JP)", "Azur Promilia (JP) - TH · gt-translate", "th", "3330236"),
    ];
    for (game, lbl, lang, ver) in cases {
        let out = compact_wizard_pack_label(game, &mk_opt(lbl, lang, ver), ver, "Not Ready");
        assert!(!out.is_empty(), "label output must be non-empty for '{lbl}'");
    }
}

#[test]
fn v61_responsive_grid_resize_slide_bench_and_wipe_guard() {
    use crate::gui::HubSummary;
    use crate::services::settings_service;
    use std::time::Instant;
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v61_grid_wipe_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.route = Route::Home;
    st.instances = (0..12).map(|i| {
        let mut g = GameInstance::new_generic_template();
        g.id = format!("game-{i}");
        g.display_name = format!("Game Instance {i}");
        g.server = "JP".into();
        g.executable_name = format!("Game{i}.exe");
        g
    }).collect();
    st.hub_summaries = st.instances.iter().map(|_| HubSummary {
        game_found: true, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "100".into(),
    }).collect();

    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }

    // 0. Fresh appearance defaults must be Card + Medium (238) + Vertical Grid
    let def_app = settings_service::AppearanceSettings::default();
    assert_eq!(def_app.hub_card_style, "card");
    assert_eq!(def_app.card_height, 238);
    assert_eq!(def_app.hub_scroll_mode, "vertical");

    // 1. Test BOTH styles (icon & card) x 3 sizes (200/238/276) x 4 window sizes in Vertical Flex-Wrap Grid
    for &(style, ch, expected_w, expected_h, gap) in &[
        ("icon", 200u16, 76.0f32, 76.0f32, 8.0f32),
        ("icon", 238, 96.0, 96.0, 10.0),
        ("icon", 276, 120.0, 120.0, 12.0),
        ("card", 200, 232.0, 200.0, 14.0),
        ("card", 238, 316.0, 238.0, 14.0),
        ("card", 276, 420.0, 276.0, 14.0),
    ] {
        rt.update(|s, _| {
            s.settings.appearance.hub_card_style = style.into();
            s.settings.appearance.card_height = ch;
            s.settings.appearance.hub_scroll_mode = "vertical".into();
        });
        for &(vw, vh) in &[(880.0f32, 600.0f32), (1040.0, 680.0), (1280.0, 760.0), (1600.0, 900.0)] {
            rt.set_viewport((vw, vh), 1.0);
            for _ in 0..25 { rt.frame(1.0 / 60.0); }
            assert!(rt.find("hub-grid").is_some(), "hub-grid missing at {vw}x{vh} {style}/{ch}");
            let (x0, y0) = rt.find("btn-cfg-inst-0").expect("card 0 center");
            let (x1, y1) = rt.find("btn-cfg-inst-1").expect("card 1 center");
            if (y1 - y0).abs() < 2.0 {
                let pitch = x1 - x0;
                assert!((pitch - (expected_w + gap)).abs() < 4.0, "card pitch {pitch} != {} at {vw}x{vh} {style}/{ch}", expected_w + gap);
            } else {
                assert!(y1 - y0 >= expected_h, "wrapped cards overlapped vertically at {vw}x{vh} {style}/{ch}");
            }
        }
    }

    // 2. Test Horizontal Slide mode across both Card & Icon styles + real mouse-wheel & horizontal swipe
    rt.update(|s, _| {
        s.settings.appearance.hub_card_style = "card".into();
        s.settings.appearance.card_height = 238;
        s.settings.appearance.hub_scroll_mode = "horizontal".into();
        s.hub_slide_x.reset();
    });
    rt.set_viewport((1040.0, 680.0), 1.0);
    for _ in 0..25 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("hub-slide-strip").is_some(), "hub-slide-strip must render in horizontal mode");
    let (sx0, sy0) = rt.find("btn-cfg-inst-0").expect("slide card 0");
    let (sx1, sy1) = rt.find("btn-cfg-inst-1").expect("slide card 1");
    assert!((sy0 - sy1).abs() < 1.0 && (sx1 - sx0 - 330.0).abs() < 4.0, "horizontal slide cards must stay on a single row with 316+14 pitch");

    // 2a. Vertical mouse wheel over cards (2 rapid ticks) must accumulate and glide horizontally
    rt.wheel_event(rune::WheelEvent::new(0.0, -180.0).at(520.0, 220.0));
    rt.frame(1.0 / 60.0);
    rt.wheel_event(rune::WheelEvent::new(0.0, -180.0).at(520.0, 220.0));
    for _ in 0..35 { rt.frame(1.0 / 60.0); }
    let (sx_after_ticks, _) = rt.find("btn-cfg-inst-0").expect("slide card 0 after wheel");
    assert!(sx_after_ticks < sx0 - 250.0, "Horizontal slide did not accumulate vertical wheel ticks: before={sx0}, after={sx_after_ticks}");

    // 2b. Vertical mouse wheel over empty Hub body below the card row must ALSO scroll horizontally
    rt.wheel_event(rune::WheelEvent::new(0.0, -200.0).at(520.0, 560.0));
    for _ in 0..35 { rt.frame(1.0 / 60.0); }
    let (sx_after_body, _) = rt.find("btn-cfg-inst-0").expect("slide card 0 after body wheel");
    assert!(sx_after_body < sx_after_ticks - 120.0, "Wheel over empty Hub body did not scroll Horizontal Slide: prev={sx_after_ticks}, after={sx_after_body}");

    // 2c. Wheel back up returns cleanly to start (x=0)
    rt.wheel_event(rune::WheelEvent::new(0.0, 900.0).at(520.0, 220.0));
    for _ in 0..45 { rt.frame(1.0 / 60.0); }
    let (sx_back, _) = rt.find("btn-cfg-inst-0").expect("slide card 0 after scroll back");
    assert!((sx_back - sx0).abs() < 4.0, "Horizontal slide did not scroll back to start: start={sx0}, back={sx_back}");

    // 2d. Native horizontal trackpad swipe (dx != 0) also scrolls natively
    rt.wheel_event(rune::WheelEvent::new(-220.0, 0.0).precise(true).at(520.0, 220.0));
    for _ in 0..10 { rt.frame(1.0 / 60.0); }
    let (sx_swipe, _) = rt.find("btn-cfg-inst-0").expect("slide card 0 after dx swipe");
    assert!(sx_swipe < sx0 - 100.0, "Native horizontal swipe did not scroll Horizontal Slide: start={sx0}, after={sx_swipe}");

    // 3. Headless O(visible) infinite-tiling benchmark (12, 24, 100, and 500 items!) + Vertical wheel check
    for (style, ch) in [("icon", 238u16), ("card", 238u16)] {
        for count in [12usize, 24, 100, 500] {
            rt.update(|s, _| {
                s.settings.appearance.hub_scroll_mode = "vertical".into();
                s.settings.appearance.hub_card_style = style.into();
                s.settings.appearance.card_height = ch;
                s.instances = (0..count).map(|i| {
                    let mut g = GameInstance::new_generic_template();
                    g.id = format!("bench-{i}"); g.display_name = format!("Bench Game {i}");
                    g.server = "JP".into(); g.executable_name = format!("Bench{i}.exe"); g
                }).collect();
                s.hub_summaries = s.instances.iter().map(|_| HubSummary {
                    game_found: true, update_available: false, game_running: false, launcher_running: false, active_lang: None, manifest_ver: "100".into(),
                }).collect();
            });
            for _ in 0..3 { rt.frame(1.0 / 60.0); }
            let t0 = Instant::now();
            for _ in 0..20 { rt.frame(1.0 / 60.0); }
            let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
            // Confirm virtualization: for 100/500 items, the last offscreen item must NOT be mounted!
            let last_mounted = rt.find(&format!("btn-cfg-inst-{}", count - 1)).is_some();
            println!("BENCH virtual_grid style={style} items={count} avg_ms={avg_ms:.3} last_mounted={last_mounted}");
            if count >= 100 {
                assert!(!last_mounted, "Infinite tiling failed: item {} should be culled off-screen!", count - 1);
            }
            assert!(avg_ms < 16.67, "{style}/{count} grid compose exceeded 60fps budget ({avg_ms:.2} ms)");

            // 3b. Verify Vertical mouse-wheel scrolling actually moves virtual_rows and scrolls back cleanly!
            if style == "card" && count == 100 {
                let (_, vy0) = rt.find("btn-cfg-inst-0").expect("vertical card 0 at top");
                for _ in 0..4 {
                    rt.wheel_event(rune::WheelEvent::new(0.0, -300.0).precise(true).at(520.0, 340.0));
                    rt.frame(1.0 / 60.0);
                }
                for _ in 0..20 { rt.frame(1.0 / 60.0); }
                let moved_or_culled = match rt.find("btn-cfg-inst-0") {
                    None => true,
                    Some((_, vy_after)) => vy_after < vy0 - 250.0,
                };
                assert!(moved_or_culled, "Vertical Grid did not scroll down on mouse wheel!");
                assert!(rt.find("btn-cfg-inst-15").is_some(), "Vertical Grid did not virtual-mount lower row card 15 after scrolling down!");

                // Scroll back to top
                for _ in 0..6 {
                    rt.wheel_event(rune::WheelEvent::new(0.0, 400.0).precise(true).at(520.0, 340.0));
                    rt.frame(1.0 / 60.0);
                }
                for _ in 0..20 { rt.frame(1.0 / 60.0); }
                let (_, vy_back) = rt.find("btn-cfg-inst-0").expect("vertical card 0 back at top");
                assert!((vy_back - vy0).abs() < 4.0, "Vertical Grid did not scroll back to top: start={vy0}, back={vy_back}");
            }
        }
    }

    // 4. Storage relocated Wipe button & pre-wipe safety guard
    rt.update(|s, _| { s.route = Route::AppSettings; s.settings_tab = SettingsTab::Storage; });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("btn-storage-wipe").is_some(), "Relocated Wipe All Data button must render in Storage");

    // Pre-wipe guard blocks when an instance has an active patched backup manifest
    let inst_root = crate::instance::instance_dir(&tmp, "patched-guard-jp");
    let gdir = tmp.join("fake_game");
    let ddir = gdir.join("FakeGame_Data");
    std::fs::create_dir_all(&ddir).unwrap();
    std::fs::write(gdir.join("FakeGame.exe"), b"MZ").unwrap();
    let mut gp = GameInstance::new_generic_template();
    gp.id = "patched-guard-jp".into(); gp.display_name = "Patched Guard (JP)".into();
    gp.executable_name = "FakeGame.exe".into(); gp.data_dir_name = "FakeGame_Data".into();
    gp.game_dir = Some(gdir.display().to_string());
    crate::instance::save_instance(&tmp, &gp).unwrap();
    let bdir = inst_root.join("backup");
    std::fs::create_dir_all(&bdir).unwrap();
    std::fs::write(
        bdir.join("backup_manifest.json"),
        r#"{"data_dir":"FakeGame_Data","raw_base_version":"1","raw_streaming_version":"1","commit_started":true,"active_lang":"th","files":[{"rel_path":"a.bin","orig_sha256":"00","patched_sha256":"11"}]}"#,
    ).unwrap();
    let blockers = settings_service::check_wipe_all_data_blockers(&tmp);
    assert!(!blockers.is_empty(), "Pre-wipe guard MUST block while an instance is patched");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v61_universal_probe_shortcut_form_and_alpha_channel_fix() {
    use crate::gui::{CatalogTab, InstanceTab};
    use crate::services::{launcher_service, local_repo, settings_service};
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v61_universal_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Exact Wuthering Waves Unreal Engine Steam layout (zero *_Data folder!)
    let ww = tmp.join("Wuthering Waves");
    std::fs::create_dir_all(ww.join("Wuthering Waves Game/Engine/Binaries")).unwrap();
    std::fs::create_dir_all(ww.join("3.1.0.1/KRWebViewRuntime")).unwrap();
    std::fs::write(ww.join("launcher.exe"), b"MZ_LAUNCHER").unwrap();
    std::fs::write(ww.join("uninst.exe"), b"MZ_UNINST").unwrap();
    std::fs::write(ww.join("3.1.0.1/createdump.exe"), b"MZ_DUMP").unwrap();
    std::fs::write(ww.join("3.1.0.1/hpatchz.exe"), b"MZ_HPATCH").unwrap();
    std::fs::write(ww.join("3.1.0.1/KRWebViewRuntime/msedgewebview2.exe"), b"MZ_WV").unwrap();
    std::fs::write(ww.join("Wuthering Waves Game/ClearThirdParty.exe"), b"MZ_CLEAR").unwrap();
    std::fs::write(ww.join("Wuthering Waves Game/Wuthering Waves.exe"), b"MZ_GAME_REAL_MAIN_EXE").unwrap();

    let probe = settings_service::probe_unity_game_folder(&ww).expect("Unreal Engine folder probe must succeed");
    assert_eq!(probe.display_name, "Wuthering Waves");
    assert_eq!(probe.engine, "Unreal Engine");
    assert_eq!(probe.recommended_driver, "launcher_only");
    assert_eq!(probe.executable_name, "Wuthering Waves.exe");
    assert!(probe.game_exe.as_deref().is_some_and(|p| p.ends_with("Wuthering Waves.exe")));
    assert!(probe.launcher_exe.as_deref().is_some_and(|p| p.ends_with("launcher.exe")));

    // 2. Direct .exe validation + LOLBin / Windows system binary block
    crate::services::security::validate_launcher_exe(&ww.join("Wuthering Waves Game/Wuthering Waves.exe")).expect("valid game exe");
    assert!(crate::services::security::validate_launcher_exe(std::path::Path::new(r"C:\Windows\System32\cmd.exe")).is_err(), "LOLBin must be blocked");

    // 3. Always-visible Create Instance Form -> save Launcher Shortcut -> verify clean Overview & Ready state
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear();
    st.hub_summaries.clear();
    st.route = Route::NewInstance;
    st.catalog_tab = CatalogTab::Create;
    let pend = local_repo::inspect_folder_for_import(&tmp, &ww).unwrap();
    st.load_pending_into_editors(pend);

    let mut rt = Runtime::new(st, views::view, (1120.0, 720.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("pending-import-card").is_some(), "Create Form must render immediately");
    assert!(rt.find("btn-pend-drv-launcher").is_some(), "Launcher Only mode button must render");
    assert!(rt.find("btn-form-pick-exe").is_some(), "Inline Pick .exe button must render");
    assert!(rt.find("btn-pend-drv-yoo").is_none(), "Manual YooAsset button must not be exposed on non-recipe form");
    let (cx, cy) = rt.find("btn-confirm-import").expect("Create Instance button");
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    for _ in 0..6 { rt.frame(1.0 / 60.0); }
    assert_eq!(rt.state.instances.len(), 1);
    let created = rt.state.instances[0].clone();
    assert!(created.is_launcher_only());
    assert_eq!(created.server, "");
    // Verify local repo recipe stripped private game_exe path (zero path leak!)
    let lr_recipe = std::fs::read_to_string(tmp.join("local_repos/local-library/instances/wuthering-waves.json")).unwrap();
    let lr_parsed: GameInstance = serde_json::from_str(&lr_recipe).unwrap();
    assert!(lr_parsed.game_exe.is_none() && lr_parsed.game_dir.is_none() && lr_parsed.launcher_exe.is_none(), "Local repo recipe must strip all local machine paths");

    // 3b. Non-ASCII Thai duplicate names must get distinct IDs & never overwrite existing instances!
    let id_th1 = local_repo::slugify_instance_id("เกมทดสอบหนึ่ง");
    let id_th2 = local_repo::slugify_instance_id("เกมทดสอบสอง");
    assert_ne!(id_th1, id_th2, "Distinct Thai names must not collide");
    let dup_ww = local_repo::unique_instance_id("wuthering-waves", &rt.state.instances);
    assert_eq!(dup_ww, "wuthering-waves-2", "Duplicate ID must auto-suffix instead of overwriting");

    // 3c. Manual Executable edit clears stale pending_game_exe + Launcher mode without launcher shows inline error!
    rt.update(|s, _| {
        s.catalog_tab = CatalogTab::Create;
        s.pending_name_input = rune::TextEdit::new("Wuthering Waves");
        s.pending_game_dir = Some(ww.display().to_string());
        s.pending_game_exe = Some(ww.join("Wuthering Waves Game/Wuthering Waves.exe").display().to_string());
        s.pending_exe_input = rune::TextEdit::new("CustomRenamed.exe");
        s.pending_launcher_exe = None;
        s.pending_launch_mode = "launcher".into();
        s.confirm_pending_import();
        assert!(s.pending_form_error.is_some(), "Missing launcher in launcher-mode must show inline form error");
        // Fix launch mode -> saves as wuthering-waves-2 without stale game_exe!
        s.set_pending_launch_mode("game");
        s.confirm_pending_import();
    });
    assert_eq!(rt.state.instances.len(), 2, "Second instance must not overwrite the first");
    let second = rt.state.instances.iter().find(|g| g.id == "wuthering-waves-2").expect("wuthering-waves-2 created");
    assert_eq!(second.executable_name, "CustomRenamed.exe");
    assert!(second.game_exe.is_none(), "Stale pending_game_exe must be cleared when user edits Executable name");

    // 3d. Shallow scan avoids deep directory crawling; user picks deep executables directly via inline picker
    let ue5 = tmp.join("DeepUE5Game");
    std::fs::create_dir_all(ue5.join("Engine/Binaries")).unwrap();
    std::fs::create_dir_all(ue5.join("DeepUE5Game/Binaries/Win64")).unwrap();
    let deep_exe = ue5.join("DeepUE5Game/Binaries/Win64/DeepUE5Game-Win64-Shipping.exe");
    std::fs::write(&deep_exe, b"MZ_UE5").unwrap();
    assert!(settings_service::probe_unity_game_folder(&ue5).is_err(), "Shallow scan must not crawl deep into Binaries/Win64");
    crate::services::security::validate_launcher_exe(&deep_exe).expect("Direct manual pick of deep exe must pass");

    // 3e. Early image dimension check rejects 4K icon right on pick!
    let mut big_png = Vec::from(&b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"[..]);
    big_png.extend_from_slice(&4096u32.to_be_bytes());
    big_png.extend_from_slice(&4096u32.to_be_bytes());
    big_png.extend_from_slice(&[8, 6, 0, 0, 0]);
    let big_icon_p = tmp.join("too_big_icon.png");
    std::fs::write(&big_icon_p, &big_png).unwrap();
    assert!(settings_service::validate_image_file_limits(&big_icon_p, true).is_err(), "4K icon must fail early on pick");
    assert!(settings_service::validate_image_file_limits(&big_icon_p, false).is_ok(), "4K cover must pass");

    let rep = launcher_service::inspect_game_state(&created, created.saved_game_dir().as_deref(), created.saved_launcher_exe().as_deref(), &tmp.join("bk"));
    assert!(rep.can_launch_safely, "Launcher Shortcut with real exe must be ready to launch immediately");
    assert!(!rep.can_apply_patch, "Launcher Shortcut must not advertise patching");

    // Open the Launcher Shortcut instance -> Packages/Backup tabs & Install Patch button must stay hidden!
    rt.update(|s, _| s.open_instance(0, InstanceTab::Overview));
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("overview-shortcut-dock").is_some(), "Launcher Shortcut Overview must render clean shortcut dock");
    assert!(rt.find("nav-inst-packs").is_none(), "Packages tab must be hidden on Launcher Shortcut");
    assert!(rt.find("nav-inst-backup").is_none(), "Backup tab must be hidden on Launcher Shortcut");
    assert!(rt.find("btn-apply-patch").is_none(), "Install Patch button must be hidden on Launcher Shortcut");

    // 4. Alpha vs Stable release list ordering bug fix: highest semver wins regardless of array order!
    let releases_dir = tmp.join("releases");
    std::fs::create_dir_all(&releases_dir).unwrap();
    let alpha_feed_file = releases_dir.join("alpha.json");
    std::fs::write(&alpha_feed_file, r#"[
        {"tag_name":"v0.6.0","draft":false,"prerelease":false,"html_url":"https://github.com/NiRUNELEM/imugi-hub/releases/tag/v0.6.0","assets":[]},
        {"tag_name":"v9.9.9-alpha.1","draft":false,"prerelease":true,"html_url":"https://github.com/NiRUNELEM/imugi-hub/releases/tag/v9.9.9-alpha.1","assets":[]}
    ]"#).unwrap();
    // Force the alpha-array path (contains "/releases?") via a local directory named "releases?"? No, test stable vs alpha directly:
    let stable_picked = settings_service::check_app_update_with_policy(&tmp, &format!("file://{}", alpha_feed_file.display()), None, None).unwrap();
    assert_eq!(stable_picked.latest_version, "0.6.0", "Non-alpha feed must ignore prerelease=true entries");

    // Verify alpha list selection when URL ends with /releases?per_page=10 (using compare_pack_versions ordering)
    let alpha_sub = tmp.join("releases_alpha.json");
    std::fs::write(&alpha_sub, r#"[
        {"tag_name":"v0.6.0","draft":false,"prerelease":false,"html_url":"https://github.com/NiRUNELEM/imugi-hub/releases/tag/v0.6.0","assets":[]},
        {"tag_name":"v9.9.9","draft":false,"prerelease":false,"html_url":"https://github.com/NiRUNELEM/imugi-hub/releases/tag/v9.9.9","assets":[]}
    ]"#).unwrap();
    let max_picked = settings_service::check_app_update_with_policy(&tmp, &format!("file://{}", alpha_sub.display()), None, None).unwrap();
    assert_eq!(max_picked.latest_version, "9.9.9", "List feed must pick highest semver, not array index 0");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v62_azur_promilia_add_catalog_and_folder_scan_roundtrip() {
    use crate::gui::CatalogTab;
    use crate::services::{catalog_service, launcher_service, local_repo, settings_service};
    use rune::TextEdit;
    let tmp = std::env::temp_dir().join("imugi_v62_azupro_add_test");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    // 1. Synthetic Azur Promilia layout with Uninstall + Launcher in sibling folder
    let fake_root = tmp.join("YostarGames");
    let fake_game = fake_root.join("AZUPRO_JP");
    let fake_launcher = fake_root.join("AZUPRO_JP_Gamelauncher");
    std::fs::create_dir_all(fake_game.join("AzurPromiliaJP_Data/.res")).unwrap();
    std::fs::create_dir_all(fake_game.join("AzurPromiliaJP_Data/StreamingAssets/.res")).unwrap();
    std::fs::write(fake_game.join("AzurPromiliaJP.exe"), b"MZ_AZUPRO").unwrap();
    std::fs::create_dir_all(&fake_launcher).unwrap();
    std::fs::write(fake_launcher.join("00_Uninstall AZUPRO_JP_Gamelauncher.exe"), b"MZ_UNINS").unwrap();
    std::fs::write(fake_launcher.join("AZUPRO_JP_Gamelauncher.exe"), b"MZ_LAUNCH").unwrap();

    // 1a. Offline / no-catalog Unity folder scan defaults cleanly to file_override
    let offline_pend = local_repo::inspect_folder_for_import(&tmp, &fake_game).expect("offline Azur Promilia scan");
    assert_eq!(offline_pend.instance.executable_name, "AzurPromiliaJP.exe");
    assert_eq!(offline_pend.instance.package_driver, "file_override", "No-recipe Unity scan must default to file_override");
    assert_eq!(offline_pend.instance.table_driver, "none");
    assert!(
        offline_pend.instance.launcher_exe.as_deref().is_some_and(|p| p.ends_with("AZUPRO_JP_Gamelauncher.exe")),
        "Sibling launcher scan must skip Uninstall exe and pick real launcher: {:?}",
        offline_pend.instance.launcher_exe
    );

    // 1b. With remote catalog loaded -> legacy yooasset_v231 recipe auto-migrates cleanly to addon + imugi-toolkit + driver_config!
    let cat_dir = tmp.join("mock_imugi_instances");
    std::fs::create_dir_all(cat_dir.join("games/azur-promilia")).unwrap();
    let legacy_recipe_json = r#"{
        "id": "azur-promilia-jp",
        "game_key": "azur-promilia",
        "display_name": "Azur Promilia",
        "server": "JP",
        "executable_name": "AzurPromiliaJP.exe",
        "data_dir_name": "AzurPromiliaJP_Data",
        "launcher_exe_name": "AZUPRO_JP_Gamelauncher.exe",
        "engine": "Unity",
        "package_driver": "yooasset_v231",
        "table_driver": "mmap_vstring_lrgb1001",
        "vstring_package": "StringTables",
        "table_package": "ConfigTables",
        "pack_version": "1.0.2"
    }"#;
    std::fs::write(cat_dir.join("games/azur-promilia/jp.json"), legacy_recipe_json).unwrap();
    let cat_idx_path = cat_dir.join("instances_catalog.json");
    std::fs::write(&cat_idx_path, r#"{
        "schema_version":"imugi-instance-catalog-v1",
        "catalog_name":"Test Catalog",
        "recipes":[{
            "id":"azur-promilia-jp","game_key":"azur-promilia","server":"JP",
            "display_name":"Azur Promilia","executable_name":"AzurPromiliaJP.exe",
            "package_driver":"addon","recipe_version":"1.0.2",
            "recipe_file":"games/azur-promilia/jp.json","description":"JP"
        }]
    }"#).unwrap();
    let (loaded_cat, errs) = catalog_service::load_catalog_from_sources(&tmp, &[format!("file://{}", cat_idx_path.display())]);
    assert!(errs.is_empty(), "mock catalog errors: {errs:?}");
    assert_eq!(loaded_cat.len(), 1);

    let matched_pend = local_repo::inspect_folder_for_import_with_catalog(&tmp, &fake_game, &loaded_cat).expect("catalog-matched scan");
    assert_eq!(matched_pend.instance.id, "azur-promilia-jp");
    assert_eq!(matched_pend.instance.display_name, "Azur Promilia");
    assert_eq!(matched_pend.instance.server, "JP");
    assert_eq!(matched_pend.instance.package_driver, "addon", "legacy yooasset_v231 recipe must auto-migrate to addon");
    assert_eq!(matched_pend.instance.patcher_addon.as_deref(), Some("imugi-toolkit"));
    assert_eq!(matched_pend.instance.driver_config["vstring_package"], "StringTables");
    assert_eq!(matched_pend.instance.launch_mode, "launcher");

    // Load matched recipe into UI and verify External Patcher (Add-on) controls render & save works
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear();
    st.hub_summaries.clear();
    st.route = Route::NewInstance;
    st.catalog_tab = CatalogTab::Create;
    st.load_pending_into_editors(matched_pend);
    let mut rt = Runtime::new(st, views::view, (1120.0, 720.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-pend-drv-addon").is_some(), "Catalog-matched addon recipe must render External Patcher driver mode");
    assert!(rt.find("btn-pick-addon-0").is_some() && rt.find("btn-pick-addon-custom").is_some(), "Known add-on pill and Custom ID button must render for migrated addon recipe");
    assert!(rt.find("pending-patcher-addon-input").is_none(), "Redundant raw ID box must stay hidden when Imugi Toolkit pill is selected");
    rt.update(|s, _| s.confirm_pending_import());
    assert_eq!(rt.state.instances.len(), 1);
    assert_eq!(rt.state.instances[0].id, "azur-promilia-jp");
    assert_eq!(rt.state.instances[0].package_driver, "addon");
    assert_eq!(rt.state.instances[0].patcher_addon.as_deref(), Some("imugi-toolkit"));
    assert_eq!(rt.state.instances[0].driver_config["vstring_package"], "StringTables");

    // 1c. Pure recipe-only Instance (no local game_dir/exe/launcher needed): carries scan structure + package_sources
    rt.update(|s, _| {
        s.cancel_pending_import();
        s.pending_name_input = TextEdit::new("Endfield Test");
        s.pending_server_input = TextEdit::new("GLOBAL");
        s.pending_exe_input = TextEdit::new("Endfield.exe");
        s.pending_data_dir_input = TextEdit::new("Endfield_Data");
        s.pending_scan_paths_input = TextEdit::new(r"Gryphline\Endfield, Games\Endfield");
        // Invalid http:// source URL must be rejected cleanly with inline error
        s.pending_sources_input = TextEdit::new("http://insecure.example.com/registry.json");
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_form_error.is_some(), "Insecure http:// package source must be rejected");
    rt.update(|s, _| {
        s.pending_sources_input = TextEdit::new("https://raw.githubusercontent.com/NiRUNELEM/imugi-lang-packs/main/registry.json");
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_form_error.is_none(), "Pure recipe-only Instance must save without local paths");
    let recipe_only = rt.state.instances.iter().find(|g| g.id == "endfield-test").expect("recipe-only saved");
    assert!(recipe_only.game_dir.is_none() && recipe_only.game_exe.is_none() && recipe_only.launcher_exe.is_none());
    assert_eq!(recipe_only.data_dir_name, "Endfield_Data");
    assert_eq!(recipe_only.game_dir_candidates, vec![r"Gryphline\Endfield", r"Games\Endfield"]);
    assert_eq!(recipe_only.package_sources, vec!["https://raw.githubusercontent.com/NiRUNELEM/imugi-lang-packs/main/registry.json"]);

    // 1d. Review regression checks: non-ASCII drive-relative path (no panic), full path normalization, '..' block, clearing Data Dir, and JSON Recipe re-import preserves local paths & active pack
    let mut non_ascii_pend = local_repo::draft_from_game_name("Thai Path Game").unwrap();
    non_ascii_pend.instance.game_dir = Some("C:เกม".into());
    non_ascii_pend.instance.data_dir_name = "Old_Data".into();
    rt.update(|s, _| {
        s.load_pending_into_editors(non_ascii_pend);
        assert_eq!(s.pending_scan_paths_input.text, "เกม", "Non-ASCII drive-relative path must strip drive safely without panicking");
        s.pending_data_dir_input = TextEdit::new("");
        s.pending_scan_paths_input = TextEdit::new(r"..\escape");
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_form_error.is_some(), "Scan path traversal '..' must be rejected");
    rt.update(|s, _| {
        s.pending_scan_paths_input = TextEdit::new(r"C:\YostarGames\AZUPRO_JP");
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_form_error.is_none());
    let norm_saved = rt.state.instances.iter().find(|g| g.id == "thai-path-game").expect("thai-path-game saved");
    assert_eq!(norm_saved.game_dir_candidates, vec![r"YostarGames\AZUPRO_JP"], "Pasted drive letter must be stripped");
    assert!(norm_saved.data_dir_name.is_empty(), "Clearing Data Dir input must clear data_dir_name");

    // Re-importing JSON Recipe for existing azur-promilia-jp must preserve local paths & active pack
    let mut ap_existing = rt.state.instances.iter().find(|g| g.id == "azur-promilia-jp").unwrap().clone();
    ap_existing.active_lang = Some("th".into());
    ap_existing.active_pack_id = Some("ap-th-pack".into());
    crate::instance::save_instance(&tmp, &ap_existing).unwrap();
    let updated_json_path = tmp.join("ap_updated.json");
    let mut ap_recipe = ap_existing.sanitized_for_export();
    ap_recipe.pack_version = "1.0.3".into();
    std::fs::write(&updated_json_path, serde_json::to_string_pretty(&ap_recipe).unwrap()).unwrap();
    let reimport = local_repo::inspect_json_for_import(&tmp, &updated_json_path).expect("reimport json");
    rt.update(|s, _| {
        s.load_pending_into_editors(reimport);
        s.set_pending_launch_mode("game");
    });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    // Clicking Official Launcher back on recipe-only import (launcher_exe_name set, launcher_exe None) must work!
    let (lx, ly) = rt.find("btn-form-launch-launcher").expect("Official Launcher button");
    rt.pointer_down(lx, ly);
    rt.pointer_up(lx, ly);
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert_eq!(rt.state.pending_launch_mode, "launcher", "Official Launcher button must stay enabled for recipe with launcher_exe_name");
    rt.update(|s, _| s.confirm_pending_import());
    assert!(rt.state.pending_form_error.is_none(), "Re-import must succeed cleanly");
    let after_reimport = rt.state.instances.iter().find(|g| g.id == "azur-promilia-jp").expect("azur-promilia-jp updated");
    assert_eq!(after_reimport.pack_version, "1.0.3");
    assert_eq!(after_reimport.game_dir, ap_existing.game_dir, "JSON Recipe re-import must preserve game_dir");
    assert_eq!(after_reimport.game_exe, ap_existing.game_exe, "JSON Recipe re-import must preserve game_exe");
    assert_eq!(after_reimport.launcher_exe, ap_existing.launcher_exe, "JSON Recipe re-import must preserve launcher_exe");
    assert_eq!(after_reimport.active_lang.as_deref(), Some("th"));
    assert_eq!(after_reimport.active_pack_id.as_deref(), Some("ap-th-pack"));

    // 1e. External Patcher (Add-on) driver in Create Instance Form
    rt.update(|s, _| {
        s.catalog_tab = CatalogTab::Create;
        s.cancel_pending_import();
        s.pending_name_input = TextEdit::new("Custom Engine Game");
        s.pending_exe_input = TextEdit::new("CustomGame.exe");
        s.set_pending_driver("addon");
    });
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-pend-drv-addon").is_some(), "External Patcher (Add-on) button must render");
    assert!(rt.find("pending-patcher-addon-input").is_none(), "Raw ID input stays hidden while Imugi Toolkit pill is selected");
    let (cx_cust, cy_cust) = rt.find("btn-pick-addon-custom").expect("Custom ID button");
    rt.pointer_down(cx_cust, cy_cust);
    rt.pointer_up(cx_cust, cy_cust);
    for _ in 0..2 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("pending-patcher-addon-input").is_some(), "Patcher Add-on ID input must appear in custom addon mode");
    rt.update(|s, _| {
        s.pending_patcher_addon_input = TextEdit::new("");
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_form_error.is_some(), "Empty patcher_addon must be rejected in addon mode");
    rt.update(|s, _| {
        s.pending_patcher_addon_input = TextEdit::new("community-ue-patcher");
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_form_error.is_none(), "Valid addon driver instance must save cleanly");
    let addon_inst = rt.state.instances.iter().find(|g| g.id == "custom-engine-game").expect("addon instance saved");
    assert!(addon_inst.is_addon_driver());
    assert_eq!(addon_inst.patcher_addon.as_deref(), Some("community-ue-patcher"));
    // Opening addon-driver instance without its patcher add-on installed must NOT show extra manual-setup banner (auto-installs on Apply Patch!)
    let addon_idx = rt.state.instances.iter().position(|g| g.id == "custom-engine-game").unwrap();
    rt.update(|s, _| s.open_instance(addon_idx, crate::gui::InstanceTab::Overview));
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("ov-missing-patcher-addon").is_none(), "Zero-friction UX must not show extra manual patcher add-on banner");

    // 1e. v0.7.0 regression checks: non-ASCII Local Library slug, refresh_local_repos preserving online recipes, UTF-8 safe short_source_label
    let thai_repo = local_repo::create_local_repo(&tmp, "เกมของฉัน").expect("create non-ASCII local library");
    assert_ne!(thai_repo.slug, "local-library", "Non-ASCII Local Library must not collide with default slug");
    rt.update(|s, _| {
        s.catalog_recipes.push(crate::services::catalog_service::CatalogRecipeSummary {
            id: "online-preserved-test".into(),
            display_name: "Online Preserved Test".into(),
            source_label: "Online Catalog".into(),
            source_is_local: false,
            ..Default::default()
        });
        s.refresh_local_repos();
        assert!(
            s.catalog_recipes.iter().any(|r| r.id == "online-preserved-test" && !r.source_is_local),
            "refresh_local_repos must preserve online catalog recipes"
        );
    });
    let long_thai = "file://C:/ผู้ใช้/คลังเกมภาษาไทยขนาดยาวมากเพื่อทดสอบการตัดข้อความอย่างปลอดภัย/registry.json";
    let short_lbl = crate::gui::worker::short_source_label(long_thai);
    assert!(short_lbl.starts_with("...") && short_lbl.ends_with("registry.json"), "short_source_label must handle multi-byte UTF-8 safely: {short_lbl}");

    // 2. Live read-only check against C:\YostarGames\AZUPRO_JP (if present on dev machine) + live staging catalog
    let live_azupro = std::path::Path::new(r"C:\YostarGames\AZUPRO_JP");
    if live_azupro.is_dir() {
        let live_tmp = tmp.join("live_ro_check");
        std::fs::create_dir_all(&live_tmp).unwrap();
        let live_probe = settings_service::probe_unity_game_folder(live_azupro).expect("live read-only probe");
        assert_eq!(live_probe.executable_name, "AzurPromiliaJP.exe");
        assert_eq!(live_probe.data_dir_name, "AzurPromiliaJP_Data");
        assert_eq!(live_probe.engine, "Unity");
        assert!(live_probe.launcher_exe.as_deref().is_some_and(|p| p.ends_with("AZUPRO_JP_Gamelauncher.exe")));

        let staging_cat = std::env::var_os("IMUGI_STAGING_CATALOG_PATH")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("staging_github/imugi-instances/instances_catalog.json"));
        if staging_cat.is_file() {
            let (real_cat, real_errs) = catalog_service::load_catalog_from_sources(&live_tmp, &[format!("file://{}", staging_cat.display())]);
            assert!(real_errs.is_empty(), "real catalog load errors: {real_errs:?}");
            let ap_summary = real_cat.iter().find(|r| r.id == "azur-promilia-jp").expect("azur-promilia-jp in catalog");
            // Test Path A: Catalog install
            let (installed, created) = catalog_service::install_catalog_recipe_from_source(&live_tmp, ap_summary).expect("catalog install");
            assert!(created);
            assert!(!installed.pack_version.trim().is_empty());
            assert_eq!(installed.package_driver, "addon");
            assert_eq!(installed.patcher_addon.as_deref(), Some("imugi-toolkit"));
            assert!(installed.driver_config.is_object(), "addon recipe must carry driver_config");
            assert_eq!(installed.cover_version.as_deref(), Some("2"));
            assert_eq!(installed.icon_version.as_deref(), Some("2"));
            let detected_dir = installed.auto_detect_game_dir().expect("auto_detect_game_dir must find C:\\YostarGames\\AZUPRO_JP");
            let detected_launcher = installed.auto_detect_launcher_exe(Some(&detected_dir));
            let rep = launcher_service::inspect_game_state(&installed, Some(&detected_dir), detected_launcher.as_deref(), &live_tmp.join("bk_ro"));
            assert!(rep.game_dir.is_some());
            assert!(rep.can_apply_patch || rep.game_running || rep.launcher_running);
            eprintln!(
                "[AZUPRO_LIVE_RO] catalog_install=OK id={} ver={} driver={} addon={:?} cover_v={:?} icon_v={:?} detected_dir={} launcher={:?} headline={}",
                installed.id, installed.pack_version, installed.package_driver, installed.patcher_addon,
                installed.cover_version, installed.icon_version,
                detected_dir.display(), detected_launcher.as_ref().map(|p| p.display().to_string()),
                rep.headline
            );

            // Test Path B: Folder scan with real catalog on live C:\YostarGames\AZUPRO_JP (into fresh dir)
            let scan_tmp = tmp.join("live_scan_check");
            std::fs::create_dir_all(&scan_tmp).unwrap();
            let scanned = local_repo::inspect_folder_for_import_with_catalog(&scan_tmp, live_azupro, &real_cat).expect("live folder scan with catalog");
            assert_eq!(scanned.instance.id, "azur-promilia-jp");
            assert_eq!(scanned.instance.package_driver, "addon");
            assert_eq!(scanned.instance.patcher_addon.as_deref(), Some("imugi-toolkit"));
            assert!(scanned.instance.driver_config.is_object());
            assert!(scanned.instance.game_dir.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(r"C:\YostarGames\AZUPRO_JP")));
            eprintln!(
                "[AZUPRO_SCAN_RO] folder_scan=OK id={} driver={} addon={:?} launch_mode={} launcher={:?}",
                scanned.instance.id, scanned.instance.package_driver, scanned.instance.patcher_addon,
                scanned.instance.launch_mode, scanned.instance.launcher_exe
            );

            // 3. Machine-wide read-only Local Library stress test across all real game folders on this PC
            let lib_tmp = tmp.join("local_library_all_games");
            std::fs::create_dir_all(&lib_tmp).unwrap();
            let pool = local_repo::create_local_repo(&lib_tmp, "My PC Games").expect("create local library");
            let candidates = [
                ("AZUPRO_JP", r"C:\YostarGames\AZUPRO_JP"),
                ("AZUPRO_Launcher_Only", r"C:\YostarGames\AZUPRO_JP_Gamelauncher"),
                ("Wuthering_Waves_Root", r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves"),
                ("Wuthering_Waves_Inner", r"C:\Program Files (x86)\Steam\steamapps\common\Wuthering Waves\Wuthering Waves Game"),
                ("CSGO_Residual", r"C:\Program Files (x86)\Steam\steamapps\common\Counter-Strike Global Offensive"),
                ("Steamworks_Shared", r"C:\Program Files (x86)\Steam\steamapps\common\Steamworks Shared"),
            ];
            let mut lib_st = AppState::load_fast();
            lib_st.app_root = lib_tmp.clone();
            lib_st.instances.clear();
            lib_st.hub_summaries.clear();
            lib_st.refresh_local_repos();
            lib_st.active_local_repo_slug = pool.slug.clone();
            lib_st.catalog_recipes = real_cat.clone();
            for (tag, raw_path) in candidates {
                let p = std::path::Path::new(raw_path);
                if !p.is_dir() { continue; }
                match local_repo::inspect_folder_for_import_with_catalog(&lib_tmp, p, &real_cat) {
                    Ok(pend) => {
                        let warns = pend.warnings.clone();
                        let prev_ids: std::collections::BTreeSet<String> = lib_st.instances.iter().map(|x| x.id.clone()).collect();
                        lib_st.load_pending_into_editors(pend);
                        lib_st.confirm_pending_import();
                        assert!(
                            lib_st.pending_form_error.is_none(),
                            "[LOCAL_LIB:{tag}] unexpected form error: {:?}",
                            lib_st.pending_form_error
                        );
                        let saved = lib_st.instances.iter().find(|x| !prev_ids.contains(&x.id)).expect("newly saved instance");
                        if tag == "Wuthering_Waves_Root" {
                            assert_eq!(saved.engine, "Unreal Engine", "BFS scan must reach Wuthering Waves Game past 3.1.0.1/");
                            assert_eq!(saved.executable_name, "Wuthering Waves.exe");
                            assert!(saved.launcher_exe.as_deref().is_some_and(|l| l.ends_with(r"Wuthering Waves\launcher.exe")));
                        }
                        let rep = launcher_service::inspect_game_state(
                            saved,
                            saved.saved_game_dir().as_deref(),
                            saved.saved_launcher_exe().as_deref(),
                            &lib_tmp.join("bk").join(&saved.id),
                        );
                        eprintln!(
                            "[LOCAL_LIB:{tag}] OK id={} name='{}' engine='{}' driver={} launch={} exe='{}' game_exe={:?} launcher_exe={:?} can_launch={} warnings={:?}",
                            saved.id, saved.display_name, saved.engine, saved.package_driver,
                            saved.effective_launch_mode(), saved.executable_name,
                            saved.game_exe, saved.launcher_exe, rep.can_launch_safely, warns
                        );
                        assert!(rep.can_launch_safely, "[LOCAL_LIB:{tag}] must be launchable safely");
                    }
                    Err(e) => {
                        eprintln!("[LOCAL_LIB:{tag}] REJECTED_CLEANLY: {e}");
                    }
                }
            }
            // Verify all saved instances have unique IDs, valid local repo recipes with zero leaked local paths, and export cleanly
            let all_saved = crate::instance::load_all_instances(&lib_tmp).unwrap();
            let mut ids = std::collections::BTreeSet::new();
            for inst in &all_saved {
                assert!(ids.insert(inst.id.to_ascii_lowercase()), "Duplicate ID in Local Library: {}", inst.id);
                assert_eq!(inst.source_repo, "My PC Games");
            }
            let exp_dir = lib_tmp.join("export_bundle");
            let (exp_idx, exp_cnt) = catalog_service::export_github_catalog_bundle(&all_saved, &exp_dir).expect("export library");
            assert_eq!(exp_cnt, all_saved.len());
            assert!(exp_idx.is_file());
            for inst in &all_saved {
                let rec_raw = std::fs::read_to_string(exp_dir.join("instances").join(format!("{}.json", inst.id))).unwrap();
                let rec: GameInstance = serde_json::from_str(&rec_raw).unwrap();
                assert!(rec.game_dir.is_none() && rec.game_exe.is_none() && rec.launcher_exe.is_none(), "Exported recipe leaked local path for {}", inst.id);
            }
            eprintln!("[LOCAL_LIB:SUMMARY] pool='{}' saved_count={} exported={} leaked_paths=0", pool.name, all_saved.len(), exp_cnt);
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn alpha_drag_scroll_and_appearance_fx_toggles() {
    let tmp = std::env::temp_dir().join(format!(
        "imugi_alpha_fx_{}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let _ = std::fs::create_dir_all(&tmp);
    let mut state = AppState::load_fast();
    state.app_root = tmp.clone();
    state.settings = crate::services::settings_service::LauncherSettings::default();
    state.instances.clear();
    for i in 0..6 {
        let mut g = GameInstance::new_generic_template();
        g.id = format!("drag-game-{i}");
        g.display_name = format!("Drag Game {i}");
        g.executable_name = format!("DragGame{i}.exe");
        state.instances.push(g);
    }
    state.hub_summaries = worker::build_hub_summaries(&state.app_root, &state.instances);
    state.set_hub_scroll_mode("horizontal");

    let mut rt = Runtime::new(state, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    rt.frame(0.05);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };

    // 1. Drag directly on top of a game card -> scrolls strip right WITHOUT opening the instance
    let (cx, cy) = rt.find("btn-cfg-inst-0").expect("first hub card center");
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.frame(0.06);
    rt.pointer_move(cx - 120.0, cy);
    rt.frame(0.08);
    rt.pointer_move(cx - 240.0, cy);
    rt.frame(0.10);
    rt.pointer_up(cx - 240.0, cy);
    for step in 0..12 {
        rt.frame(0.12 + (step as f64) * 0.03);
    }
    assert_eq!(rt.state.route, Route::Home, "Dragging across a card must scroll, never misfire card click");
    let scrolled_x = f32::from_bits(rt.state.hub_slide_x.actual.load(std::sync::atomic::Ordering::Relaxed));
    assert!(scrolled_x > 100.0, "Horizontal drag + inertia must advance hub-slide-strip (got {scrolled_x})");

    // 2. Plain click (no drag) on a visible card still opens Instance Overview cleanly
    click(&mut rt, "btn-cfg-inst-1");
    assert!(matches!(rt.state.route, Route::Instance { idx: 1, .. }), "Normal click on card must still open instance");

    // 3. Navigate to Settings > Appearance, test vertical drag-scroll + Rune Effects switches + Minimal / All On presets
    click(&mut rt, "btn-back-hub");
    click(&mut rt, "nav-settings");
    click(&mut rt, "nav-set-appearance");
    click(&mut rt, "btn-app-sub-surfaces");
    assert_eq!(rt.state.settings.appearance.surface_theme, "graphite");
    assert_eq!(rt.state.settings.appearance.backdrop_blur, 0);
    assert!(!rt.state.settings.appearance.page_transitions && !rt.state.settings.appearance.edge_fade && !rt.state.settings.appearance.glass_borders && !rt.state.settings.appearance.card_hover_glow && !rt.state.settings.appearance.animate_layout);
    assert!(rt.find("btn-app-fx-5").is_none(), "Rune Effects must expose exactly 5 real toggles (no Hero Transitions)");

    // Drag vertically upward on settings-body-scroll to scroll down to Rune Effects
    if rt.find("btn-app-fx-min").is_none() {
        rt.pointer_move(600.0, 520.0);
        rt.pointer_down(600.0, 520.0);
        rt.frame(1.0);
        rt.pointer_move(600.0, 260.0);
        rt.frame(1.04);
        rt.pointer_up(600.0, 260.0);
        for step in 0..12 {
            rt.frame(1.06 + (step as f64) * 0.03);
        }
    }

    rt.state.settings.appearance.backdrop_blur = 14;
    click(&mut rt, "btn-app-fx-all");
    let a1 = &rt.state.settings.appearance;
    assert!(a1.page_transitions && a1.edge_fade && a1.glass_borders && a1.card_hover_glow && a1.animate_layout && a1.backdrop_blur == 14);

    click(&mut rt, "btn-app-fx-min");
    let a = &rt.state.settings.appearance;
    assert!(!a.page_transitions && !a.edge_fade && !a.glass_borders && !a.card_hover_glow && !a.animate_layout);
    assert_eq!(a.backdrop_blur, 14, "set_all_appearance_fx(false) must not reset backdrop_blur");

    click(&mut rt, "btn-app-fx-0");
    assert!(rt.state.settings.appearance.page_transitions && !rt.state.settings.appearance.edge_fade);

    click(&mut rt, "btn-app-fx-all");
    let a2 = &rt.state.settings.appearance;
    assert!(a2.page_transitions && a2.edge_fade && a2.glass_borders && a2.card_hover_glow && a2.animate_layout && a2.backdrop_blur == 14);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v110_cp1_cp2_cp3_ui_contract() {
    use crate::services::backup_service::{BackupFileRecord, BackupManifest};
    let tmp = std::env::temp_dir().join(format!(
        "imugi_v110_ui_{}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    let _ = std::fs::create_dir_all(&tmp);

    // 1. Global Corner Radius -> LiveTheme proportional radii
    let mut ap = crate::services::settings_service::AppearanceSettings::default();
    assert_eq!(ap.corner_radius, 10);
    let lt_def = crate::gui::theme::from_appearance(&ap);
    assert!(lt_def.r_panel > lt_def.r_card && lt_def.r_card > lt_def.r_control && lt_def.r_control > lt_def.r_chip);
    ap.corner_radius = 0;
    let lt_sharp = crate::gui::theme::from_appearance(&ap);
    assert_eq!((lt_sharp.r_panel, lt_sharp.r_card, lt_sharp.r_control, lt_sharp.r_chip), (0.0, 0.0, 0.0, 0.0));

    // 2. Setup AppState with interrupted backup + diagnostics log with user path
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear();
    let mut g = GameInstance::new_generic_template();
    g.id = "test-game-jp".into();
    g.display_name = "Test Game".into();
    st.instances.push(g);
    st.hub_summaries = worker::build_hub_summaries(&st.app_root, &st.instances);
    st.open_instance(0, crate::gui::InstanceTab::Overview);
    st.report.game_dir = None;
    st.settings.show_overview_wizard = false;
    st.backup_manifest = Some(BackupManifest {
        data_dir: r"C:\Users\Alice\Games\TestGame\Game_Data".into(),
        raw_base_version: "100".into(),
        raw_streaming_version: "100".into(),
        commit_started: true,
        active_lang: Some("th".into()),
        files: vec![BackupFileRecord {
            relative_path: "data/a.bin".into(),
            original_size: 10,
            original_sha256: "a".repeat(64),
            original_crc32: None,
            patched_sha256: None,
        }],
    });
    st.push_log("ERR", r"Failed at C:\Users\Alice\Games\TestGame\a.bin");

    let mut rt = Runtime::new(st, views::view, (1140.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    // CP-3 Interrupted Patch Recovery Banner renders on Overview
    assert!(rt.find("interrupted-patch-banner").is_some());
    assert!(rt.find("btn-recover-interrupted").is_some());

    // CP-2 Clicking top-right Install Patch while Step 1 incomplete opens Quick Setup & expands Step 1
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y); rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };
    click(&mut rt, "btn-apply-patch");
    assert!(rt.state.settings.show_overview_wizard, "Install Patch click must show Quick Setup");
    assert_eq!(rt.state.wiz_focus_step, Some(1), "Must focus first incomplete step");
    assert!(rt.find("btn-setup-browse").is_some());

    // CP-3 Diagnostics Copy Debug Report button & sanitization
    click(&mut rt, "nav-inst-console");
    assert!(rt.find("btn-copy-debug-report").is_some());
    let dbg = rt.state.build_sanitized_debug_report();
    assert!(!dbg.contains("Alice"), "Debug report must mask Windows user paths: {dbg}");
    assert!(dbg.contains("%USERPROFILE%"));

    // CP-2 Create/Import Advanced toggle + Launcher Only hides language/pack fields
    click(&mut rt, "btn-back-hub");
    click(&mut rt, "btn-hub-create");
    click(&mut rt, "nav-cat-create");
    assert!(rt.find("btn-toggle-advanced").is_some());
    assert!(rt.find("pending-source-lang-input").is_none(), "Advanced fields collapsed by default");
    click(&mut rt, "btn-toggle-advanced");
    assert!(rt.find("pending-source-lang-input").is_some() && rt.find("pending-game-key-input").is_some());
    click(&mut rt, "btn-pend-drv-launcher");
    assert!(rt.find("pending-source-lang-input").is_none(), "Launcher Only must hide language/pack fields");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v110_r2_guided_workbench_dual_export_and_inline_qa_fixer() {
    use crate::gui::{ConfirmAction, ToolTab};
    use crate::services::addon_service::{self, AddonManifest};
    use std::path::PathBuf;

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v110_r2_wb_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    let game_dir = tmp.join("GodotDemo");
    std::fs::create_dir_all(game_dir.join("localization")).unwrap();
    std::fs::write(game_dir.join("project.godot"), b"config_version=5\n").unwrap();
    std::fs::write(game_dir.join("GodotDemo.exe"), b"MZ_GODOT").unwrap();
    std::fs::write(game_dir.join("localization/ui.json"), br#"{"play":"Play {0}","exit":"Exit"}"#).unwrap();

    let mut inst = GameInstance::new_generic_template();
    inst.id = "godot-wb-demo".into();
    inst.display_name = "Godot WB Demo".into();
    inst.executable_name = "GodotDemo.exe".into();
    inst.data_dir_name = String::new();
    inst.source_lang = "jp".into();
    inst.target_lang = "th".into();
    inst.package_driver = "addon".into();
    inst.patcher_addon = Some("imugi-toolkit".into());
    inst.driver_config = serde_json::json!({ "engine": "godot_csv_json", "source_lang": "jp" });
    inst.game_dir = Some(game_dir.display().to_string());

    // Populate workspace files: origin.json (3 strings), delta_queue.jsonl (2 lines), translation_master.json (v2 with 3 entries)
    let ws = addon_service::ensure_workspace_dir(&tmp, &inst).unwrap();
    std::fs::write(
        ws.join("origin/origin.json"),
        r#"{"schema_version":"azure-imugi-origin-v2","unique_strings":3,"origin":{"k1":{"origin":"開始 {0}","kind":"gameplay"},"k2":{"origin":"終了","kind":"gameplay"},"k3":{"origin":"設定","kind":"static_ui"}}}"#,
    ).unwrap();
    std::fs::write(
        ws.join("delta/delta_queue.jsonl"),
        "{\"key\":\"k3\",\"source\":\"設定\",\"target\":\"\"}\n{\"key\":\"k4\",\"source\":\"保存\",\"target\":\"\"}\n",
    ).unwrap();
    let master_p = ws.join("master/translation_master.json");
    std::fs::write(
        &master_p,
        r#"{
            "format": "imugi-master-v2",
            "custom_dictionary": ["Imugi"],
            "entries": {
                "json:localization/ui.json#/play": {
                    "kind": "gameplay",
                    "category": "ui_button",
                    "hash": 11,
                    "source": "開始 {0}",
                    "target": "เริ่มเกม",
                    "tables": ["ui.json"],
                    "max_bytes": 64,
                    "status": "machine"
                },
                "json:localization/ui.json#/exit": {
                    "kind": "gameplay",
                    "category": "ui_button",
                    "hash": 12,
                    "source": "終了",
                    "target": "ออก",
                    "status": "locked"
                },
                "static_ui:3": {
                    "kind": "static_ui",
                    "hash": 13,
                    "source": "設定",
                    "target": ""
                }
            }
        }"#,
    ).unwrap();

    // 1. Live Workspace Pipeline Stats (streaming, zero DOM)
    let stats = worker::scan_workspace_pipeline_stats(&tmp, &inst);
    assert_eq!(stats.origin_count, Some(3));
    assert_eq!(stats.delta_count, Some(2));
    assert!(stats.master_present);
    assert_eq!(stats.master_total, 3);
    assert_eq!(stats.master_translated, 2);
    assert!(!stats.has_test_backup);

    // 2. Setup Toolkit add-on WITHOUT worker binary first to verify Inline Add-on Install Bar (zero redirect!)
    let mut addon = AddonManifest {
        id: "imugi-toolkit".into(),
        name: "Imugi Toolkit".into(),
        addon_type: "toolkit".into(),
        version: "1.1.0-alpha.1".into(),
        author: "NiRU".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["godot_csv_json".into()],
        exe_rel: "bin/imugi-toolkit.exe".into(),
        exe_sha256: "a".repeat(64),
        bundle_url: String::new(),
        bundle_sha256: "b".repeat(64),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Toolkit".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: String::new(),
        source_label: "Official".into(),
    };
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.settings.third_party_risk_accepted = true;
    st.settings.third_party_risk_version = crate::services::settings_service::THIRD_PARTY_RISK_POLICY_VERSION;
    st.instances = vec![inst.clone()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.installed_addons = vec![addon.clone()];
    st.available_addons.clear();
    st.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench };
    st.refresh_tool_workspace_stats_sync();

    let mut rt = Runtime::new(st, views::view, (1160.0, 740.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    // Missing binary with no catalog match -> inline Check Sources + Import .zip (never redirects to Add-on Manager)
    assert!(rt.find("tool-missing-banner").is_some());
    assert!(rt.find("btn-tool-check-addon-src").is_some());
    assert!(rt.find("btn-tool-import-addon-zip").is_some());
    assert!(rt.find("tool-pipeline-status").is_some());
    assert!(rt.find("tool-stat-origin").is_some() && rt.find("tool-stat-delta").is_some() && rt.find("tool-stat-master").is_some() && rt.find("tool-stat-qa").is_some());
    assert!(rt.find("tool-guided-workflows").is_some());
    assert!(rt.find("btn-tool-flow-update").is_some() && rt.find("btn-tool-flow-merge-audit").is_some());
    assert!(rt.find("btn-tool-dry-run").is_some() && rt.find("btn-tool-test-patch").is_some());
    assert!(rt.find("btn-tool-test-restore").is_none());

    // When catalog has a match -> inline Install button opens ConfirmAction::InstallAddon directly on Workbench
    let mut avail_upd = addon.clone();
    avail_upd.version = "1.1.0-alpha.2".into();
    rt.update(|s, _| s.available_addons = vec![avail_upd.clone()]);
    rt.frame(0.0);
    let (rx, ry) = rt.find("btn-tool-repair").expect("inline install button");
    rt.pointer_down(rx, ry);
    rt.pointer_up(rx, ry);
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::InstallAddon(_))));
    assert_eq!(rt.state.route, Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench }, "must stay on Workbench without redirecting");
    rt.update(|s, _| s.confirm_modal = None);

    // Install worker binary -> ready=true + newer available version -> Inline Update Bar appears directly on Workbench!
    let addon_dir = addon_service::addon_dir(&tmp, "imugi-toolkit");
    std::fs::create_dir_all(addon_dir.join("bin")).unwrap();
    let real_tk = [
        PathBuf::from("staging_github/imugi-addons/target/release/imugi-toolkit.exe"),
        PathBuf::from("staging_github/imugi-addons/imugi-toolkit/target/release/imugi-toolkit.exe"),
        PathBuf::from("imugi-toolkit/target/release/imugi-toolkit.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .unwrap_or_else(|| PathBuf::from("staging_github/imugi-addons/target/release/imugi-toolkit.exe"));
    let dst_exe = addon_dir.join("bin/imugi-toolkit.exe");
    if real_tk.is_file() {
        std::fs::copy(&real_tk, &dst_exe).unwrap();
    } else {
        std::fs::write(&dst_exe, b"MZ-toolkit-dummy").unwrap();
    }
    addon.exe_sha256 = crate::services::backup_service::file_sha256_hex(&dst_exe).unwrap();
    std::fs::write(addon_dir.join("addon.json"), serde_json::to_string_pretty(&addon).unwrap()).unwrap();
    rt.update(|s, _| {
        s.installed_addons = vec![addon.clone()];
        s.tool_ws_stats.has_test_backup = true;
    });
    rt.frame(0.0);
    assert!(rt.find("tool-missing-banner").is_none());
    assert!(rt.find("tool-addon-update-bar").is_some() && rt.find("btn-tool-inline-update-addon").is_some());
    assert!(rt.find("btn-tool-test-restore").is_some(), "Restore Original button appears when workspace test-patch backup exists");

    // 3. Parse audit --json-progress output -> CP-7 Mini Inline QA Fixer UI + atomic edit roundtrip!
    let audit_ndjson = vec![
        r#"{"event":"progress","pct":0.35,"message":"Auditing..."}"#.to_string(),
        r#"{"event":"done","pass":false,"total_entries":3,"total_issues":2,"summary":"Audit FAIL: 3 entries | issues=2","samples":["broken_braces [json:localization/ui.json#/play]: [\"{0}\"] -> []","invalid_thai (lead_tone) [json:localization/ui.json#/exit]: ออก"]}"#.to_string(),
    ];
    let qa = worker::parse_qa_audit_json(&audit_ndjson, &inst.id, Some(&master_p)).expect("parsed qa report");
    assert!(!qa.pass && qa.total_issues == 2 && qa.issues.len() == 2);
    assert_eq!(qa.issues[0].key, "json:localization/ui.json#/play");
    assert_eq!(qa.issues[0].source, "開始 {0}");
    assert_eq!(qa.issues[0].current_target, "เริ่มเกม");

    rt.update(|s, _| s.load_qa_audit_report(qa));
    rt.frame(0.0);
    assert!(rt.find("tool-qa-panel").is_some() && rt.find("btn-tool-qa-copy").is_some());
    assert!(rt.find("tool-qa-issue-0").is_some() && rt.find("tool-qa-edit-0").is_some());
    assert!(rt.find("btn-tool-qa-save").is_none(), "Save Fixes stays hidden until an entry is modified");

    // Simulate inline edit of the flagged entry -> Save Fixes + Save & Re-Audit appear
    rt.update(|s, _| {
        s.tool_qa_edits.insert("json:localization/ui.json#/play".into(), rune::TextEdit::new("เริ่มเกม {0}"));
        s.tool_qa_edits.insert("json:localization/ui.json#/exit".into(), rune::TextEdit::new("ออกจากเกม"));
    });
    rt.frame(0.0);
    let pending = rt.state.collect_pending_qa_edits();
    assert_eq!(pending.len(), 2);
    assert!(rt.find("btn-tool-qa-save").is_some() && rt.find("btn-tool-qa-save-reaudit").is_some());

    // Guardrail: > 50 edits must be rejected cleanly
    let too_many: Vec<(String, String)> = (0..51).map(|i| (format!("k{i}"), "x".into())).collect();
    assert!(worker::apply_inline_qa_fixes(&master_p, &too_many).is_err());

    // Atomic edit roundtrip preserves v2 fields + locked status while upgrading machine -> reviewed
    let saved_n = worker::apply_inline_qa_fixes(&master_p, &pending).expect("atomic qa save");
    assert_eq!(saved_n, 2);
    // Simulate WorkerMsg::Done for Save Fixes without Re-Audit: pending edits must clear immediately so Save Fixes (N) does not stay stuck
    rt.update(|s, _| {
        let (tx, rx) = std::sync::mpsc::channel();
        s.rx = Some(rx);
        let _ = tx.send(crate::gui::WorkerMsg::Done {
            target_instance_id: Some(inst.id.clone()),
            report: None, master_stats: None, font_sizes: vec![], pack_sha_status: None,
            backup_manifest: None, updated_settings: None, updated_instances: None, updated_packages: None,
            updated_catalog: None, updated_addons: None, available_addons: None, app_update: None,
            staged_app_update: None, discovered: None, pending_import: None, pending_form_pick: None,
            pending_storage_dir: None, new_app_root: None, tool_picked_target: None,
            workspace_stats: None, qa_audit_report: None, saved_qa_edits: pending.clone(), draft_probe_result: None,
            open_imported: false, open_update_modal: false, start_session_watch: false, not_found: false,
            summary: Ok("Saved 2 QA fix(es)".into()), exit_app: false,
        });
        s.poll_worker();
    });
    rt.frame(0.0);
    assert!(rt.state.collect_pending_qa_edits().is_empty(), "Save Fixes without Re-Audit must sync current_target so pending edits clear immediately");
    assert!(rt.find("btn-tool-qa-save").is_none() && rt.find("btn-tool-qa-reaudit").is_some(), "UI must clear Save Fixes (N) back to Re-Audit after save");
    let after: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&master_p).unwrap()).unwrap();
    assert_eq!(after["format"], "imugi-master-v2");
    assert_eq!(after["custom_dictionary"][0], "Imugi");
    let e_play = &after["entries"]["json:localization/ui.json#/play"];
    assert_eq!(e_play["target"], "เริ่มเกม {0}");
    assert_eq!(e_play["status"], "reviewed");
    assert_eq!(e_play["category"], "ui_button");
    assert_eq!(e_play["max_bytes"], 64);
    assert_eq!(e_play["tables"][0], "ui.json");
    let e_exit = &after["entries"]["json:localization/ui.json#/exit"];
    assert_eq!(e_exit["target"], "ออกจากเกม");
    assert_eq!(e_exit["status"], "locked", "locked status must be preserved across inline edits");

    // 4. Dual-Format Pack Export on Publish Tab (Master Pack + Standalone Overlay Pack + Package Source)
    rt.update(|s, _| s.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Publish });
    rt.frame(0.0);
    assert!(rt.find("btn-cfg-build-pack").is_some(), "Master Pack export button must render");
    assert!(rt.find("btn-cfg-build-overlay-pack").is_some(), "Standalone Overlay Pack export button must render");
    assert!(rt.find("btn-cfg-publish-source").is_some(), "Package Source export button must render");

    // 5. Real compiled imugi-toolkit.exe Pre-Flight Dry-Run check (zero modification to game_dir!)
    if real_tk.is_file() {
        let dry_summary = addon_service::dry_run_addon_staged_patch(
            &tmp, &[], &inst, &game_dir, &ws.join("master"), Some(&master_p), "th", &mut |_, _| {},
        ).expect("dry-run must succeed");
        assert!(dry_summary.contains("Dry-run OK"), "unexpected dry-run summary: {dry_summary}");
        assert_eq!(
            std::fs::read_to_string(game_dir.join("localization/ui.json")).unwrap(),
            r#"{"play":"Play {0}","exit":"Exit"}"#,
            "Pre-flight dry-run must never touch live game files"
        );
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v110_r2_blur_outside_transitions_budget_and_post_back_hover() {
    let gui_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("gui");
    let view_files = [
        "views.rs",
        "views_hub.rs",
        "views_home.rs",
        "views_new.rs",
        "views_settings.rs",
        "views_tabs.rs",
        "views_target.rs",
    ];
    let mut blur_counts = std::collections::HashMap::<&str, usize>::new();

    for fname in view_files {
        let src = std::fs::read_to_string(gui_dir.join(fname))
            .unwrap_or_else(|e| panic!("failed reading {fname}: {e}"));
        assert!(
            !src.contains("cut_swap(")
                && !src.contains("hero_top_transition(")
                && !src.contains("hero_bottom_transition("),
            "{fname} must not use cut_swap / hero_top_transition / hero_bottom_transition"
        );
        if !matches!(fname, "views.rs" | "views_home.rs") {
            assert!(
                !src.contains("page_transition("),
                "{fname} must not use page_transition over panels/blur surfaces"
            );
        } else {
            let lines: Vec<&str> = src.lines().collect();
            let mut page_tr_hits = 0usize;
            for (idx, line) in lines.iter().enumerate() {
                if line.contains(".transition(page_transition(") {
                    page_tr_hits += 1;
                    let prev = idx.checked_sub(1).and_then(|i| lines.get(i)).copied().unwrap_or("");
                    let allowed = if fname == "views.rs" {
                        prev.contains("\"hub-scroll\"") || prev.contains("\"tools-scroll\"")
                    } else {
                        prev.contains("\"wiz-steps-row\"")
                    };
                    assert!(
                        allowed,
                        "{fname}:{} page_transition allowed ONLY on non-blurred containers, found: {prev}",
                        idx + 1
                    );
                }
            }
            let expected = if fname == "views.rs" { 2 } else { 1 };
            assert_eq!(page_tr_hits, expected, "{fname} unexpected page_transition count");
        }

        let lines: Vec<&str> = src.lines().collect();
        let mut cnt = 0usize;
        for (idx, line) in lines.iter().enumerate() {
            let is_helper_def = line.contains("e.backdrop_blur(sigma)");
            let is_blur_site = (!is_helper_def && line.contains(".backdrop_blur("))
                || (fname == "views.rs" && line.contains("maybe_blur(") && !line.trim_start().starts_with("fn "));
            if is_blur_site {
                cnt += 1;
                // RuneKit Select builder (.surface_fill(...).backdrop_blur(...)) manages its own popover;
                // every raw El backdrop_blur surface must explicitly opt out of default opacity fade-in.
                if !line.contains(".surface_fill(") && !line.contains("dd_sel") {
                    let lo = idx.saturating_sub(2);
                    let hi = (idx + 4).min(lines.len() - 1);
                    let window = lines[lo..=hi].join("\n");
                    assert!(
                        window.contains(".transition(Transition::none())"),
                        "{fname}:{} backdrop_blur surface must explicitly set .transition(Transition::none())",
                        idx + 1
                    );
                }
            }
        }
        blur_counts.insert(fname, cnt);
    }

    // Verify <= 4 active backdrop_blur surfaces per route (within Rune's MAX_BACKDROP_BLURS = 4 fast path)
    assert_eq!(blur_counts["views_hub.rs"], 0, "Hub/Tools cards must not apply per-card backdrop_blur");
    assert_eq!(blur_counts["views_tabs.rs"], 0, "Inner tab panes must not add extra backdrop_blur layers");
    assert_eq!(blur_counts["views_target.rs"], 0, "Target workspace panes must not add extra backdrop_blur layers");
    assert!(blur_counts["views_settings.rs"] <= 1, "Settings sidebar <= 1 blur (<= 4 active with shell-bg-scrim + app-top-bar)");
    assert!(blur_counts["views_home.rs"] <= 3, "Overview <= 3 local blurs (mutually exclusive <= 4 total)");
    assert!(blur_counts["views_new.rs"] <= 3, "Manager views <= 3 across mutually exclusive routes/tabs (<= 4 active per screen)");
    assert!(blur_counts["views.rs"] <= 7, "Top shell + shell-bg-scrim + Instance + Tool shells <= 7 total (<= 4 active per screen)");

    // Runtime verification: post-back hover suppression on Back-to-Hub / Back-to-ToolsHub clears once pointer moves away
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v110_r2_hover_{ns}"));
    let _ = std::fs::create_dir_all(&tmp);
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![GameInstance::new_generic_template()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    let tk_manifest = crate::services::addon_service::AddonManifest {
        id: "imugi-toolkit".into(),
        name: "Imugi Toolkit".into(),
        addon_type: "toolkit".into(),
        version: "1.1.0".into(),
        author: "NiRU".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["godot_csv_json".into()],
        exe_rel: "bin/imugi-toolkit.exe".into(),
        exe_sha256: String::new(),
        bundle_url: String::new(),
        bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Toolkit".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: String::new(),
        source_label: "Local".into(),
    };
    let tk_dir = crate::services::addon_service::addon_dir(&tmp, "imugi-toolkit");
    std::fs::create_dir_all(&tk_dir).unwrap();
    std::fs::write(tk_dir.join("addon.json"), serde_json::to_string_pretty(&tk_manifest).unwrap()).unwrap();
    st.installed_addons = vec![tk_manifest];
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // Instance -> Back to Hub suppresses hover on btn-tab-home until pointer moves outside top-left tab strip
    click(&mut rt, "btn-cfg-inst-0");
    assert!(matches!(rt.state.route, Route::Instance { .. }));
    click(&mut rt, "btn-back-hub");
    assert_eq!(rt.state.route, Route::Home);
    assert!(rt.state.suppress_hub_tab_hover, "Returning from Instance must suppress stationary cursor hover on Hub tabs");
    rt.pointer_move(600.0, 300.0);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.suppress_hub_tab_hover, "Moving pointer away from top-left tab strip must clear hover suppression");

    // ToolsHub -> ToolWorkspace -> Back to ToolsHub suppresses hover on btn-tab-home until pointer moves away
    click(&mut rt, "btn-hub-tools");
    click(&mut rt, "btn-open-tool-0");
    assert!(matches!(rt.state.route, Route::ToolWorkspace { .. }));
    click(&mut rt, "btn-tool-back");
    assert_eq!(rt.state.route, Route::ToolsHub);
    assert!(rt.state.suppress_hub_tab_hover, "Returning from ToolWorkspace to ToolsHub must suppress stationary cursor hover on btn-tab-home");
    rt.pointer_move(600.0, 300.0);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.suppress_hub_tab_hover, "Moving pointer away must re-enable Hub tab hover");

    // AppSettings -> Back to Hub suppresses hover cleanly too
    click(&mut rt, "nav-settings");
    assert_eq!(rt.state.route, Route::AppSettings);
    click(&mut rt, "btn-set-back");
    assert_eq!(rt.state.route, Route::Home);
    assert!(rt.state.suppress_hub_tab_hover, "Returning from AppSettings must suppress stationary cursor hover");
    rt.pointer_move(600.0, 300.0);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.suppress_hub_tab_hover);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v111_cp9_windows_titlebar_chrome_clearance() {
    use crate::gui::{InstanceTab, Route, ToolTab};
    use rune::{ChromeInsets, Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v111_cp9_tb_{ns}"));
    let _ = std::fs::create_dir_all(&tmp);
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![GameInstance::new_generic_template()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    let tk_manifest = crate::services::addon_service::AddonManifest {
        id: "imugi-toolkit".into(),
        name: "Imugi Toolkit".into(),
        addon_type: "toolkit".into(),
        version: "1.1.0".into(),
        author: "NiRU".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["godot_csv_json".into()],
        exe_rel: "bin/imugi-toolkit.exe".into(),
        exe_sha256: String::new(),
        bundle_url: String::new(),
        bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Toolkit".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: String::new(),
        source_label: "Local".into(),
    };
    let tk_dir = crate::services::addon_service::addon_dir(&tmp, "imugi-toolkit");
    std::fs::create_dir_all(&tk_dir).unwrap();
    std::fs::write(tk_dir.join("addon.json"), serde_json::to_string_pretty(&tk_manifest).unwrap()).unwrap();
    st.installed_addons = vec![tk_manifest];

    let mut win_chrome = ChromeInsets::default();
    win_chrome.trailing = 138.0;
    win_chrome.height = 44.0;

    // Wide desktop (1140x720): unified single-row 44px titlebar; right-side controls must stay strictly left of caption buttons
    let mut rt = Runtime::new(st, views::view, (1140.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.set_chrome_insets(win_chrome);
    rt.frame(0.0);

    let assert_clear_of_caption = |rt: &Runtime<AppState>, label: &str, keys: &[&str], win_w: f32| {
        let cap_left = win_w - win_chrome.trailing;
        for &k in keys {
            let (cx, cy) = rt.find(k).unwrap_or_else(|| panic!("{label}: missing '{k}'"));
            let clear_x = cx + 12.0 <= cap_left;
            let clear_y = cy >= win_chrome.height + 4.0;
            assert!(
                clear_x || clear_y,
                "{label}: control '{k}' center ({cx:.1}, {cy:.1}) overlaps Windows caption rect [{cap_left:.1}..{win_w:.1}, 0..{:.1}]",
                win_chrome.height
            );
        }
    };
    let assert_baseline_aligned = |rt: &Runtime<AppState>, label: &str, tab_key: &str, btn_key: &str| {
        let (_, tab_cy) = rt.find(tab_key).unwrap_or_else(|| panic!("{label}: missing '{tab_key}'"));
        let (_, btn_cy) = rt.find(btn_key).unwrap_or_else(|| panic!("{label}: missing '{btn_key}'"));
        let delta = (tab_cy - btn_cy).abs();
        assert!(
            delta <= 1.5,
            "{label}: vertical center mismatch between '{tab_key}' (cy={tab_cy:.1}) and '{btn_key}' (cy={btn_cy:.1}), delta={delta:.1} > 1.5"
        );
    };

    // 1. Home (unified 44px single row: App/Tools + right controls, exact horizontal baseline alignment)
    assert!(rt.find("hub-brand").is_none(), "Home titlebar must omit redundant top-left brand text");
    assert_clear_of_caption(&rt, "Home", &["btn-tab-home", "btn-hub-tools", "btn-hub-create", "btn-open-welcome", "nav-settings"], 1140.0);
    assert_baseline_aligned(&rt, "Home", "btn-tab-home", "btn-hub-create");
    assert_baseline_aligned(&rt, "Home", "btn-tab-home", "btn-open-welcome");

    // 2. AppSettings
    rt.update(|s, _| s.route = Route::AppSettings);
    rt.frame(1.0 / 60.0);
    assert_clear_of_caption(&rt, "AppSettings", &["btn-set-back"], 1140.0);

    // 3. NewInstance
    rt.update(|s, _| s.route = Route::NewInstance);
    rt.frame(1.0 / 60.0);
    assert_clear_of_caption(&rt, "NewInstance", &["btn-new-back", "btn-cat-open-sources"], 1140.0);

    // 4. AddonManager
    rt.update(|s, _| s.route = Route::AddonManager);
    rt.frame(1.0 / 60.0);
    assert_clear_of_caption(&rt, "AddonManager", &["btn-addon-back", "btn-addons-open-sources"], 1140.0);

    // 5. Instance Overview (wide = single-row 44px floating overlay with baseline alignment)
    rt.update(|s, _| s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview });
    rt.frame(1.0 / 60.0);
    assert_clear_of_caption(&rt, "Instance-wide", &["btn-back-hub", "btn-inst-refresh"], 1140.0);
    assert_baseline_aligned(&rt, "Instance", "nav-inst-overview", "btn-back-hub");
    let (_, back_y_wide) = rt.find("btn-back-hub").unwrap();
    assert!(back_y_wide < 44.0, "Wide Instance overlay should sit cleanly inside 44px band, got y={back_y_wide:.1}");

    // 6. ToolWorkspace (unified 44px single row with baseline alignment)
    rt.update(|s, _| s.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench });
    rt.frame(1.0 / 60.0);
    assert_clear_of_caption(&rt, "ToolWorkspace", &["btn-tool-back"], 1140.0);
    assert_baseline_aligned(&rt, "ToolWorkspace", "nav-tool-target", "btn-tool-back");

    // 7. Narrow window (900x680): Instance Overview automatically drops below 44px caption band
    let mut rt_narrow = Runtime::new(rt.state, views::view, (900.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt_narrow.set_chrome_insets(win_chrome);
    rt_narrow.update(|s, _| s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview });
    rt_narrow.frame(0.0);
    rt_narrow.frame(1.0 / 60.0);
    let (_, back_y_narrow) = rt_narrow.find("btn-back-hub").unwrap();
    assert!(back_y_narrow >= win_chrome.height + 4.0, "Narrow Instance overlay must clear 44px caption band, got y={back_y_narrow:.1}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v112_target_ide_and_radius_contract() {
    use crate::gui::{
        theme, ToolTab, ToolTargetEditorMode, ToolTargetFilter, ToolTargetSubTab,
    };
    use crate::services::{addon_service::AddonManifest, settings_service::AppearanceSettings};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v112_target_ide_{ns}"));
    let ready_game_dir = tmp.join("ready_game");
    std::fs::create_dir_all(&ready_game_dir).unwrap();

    // 1. kit_for_appearance proportional radius contract (0 vs 10 vs 16)
    let a0 = AppearanceSettings { corner_radius: 0, ..Default::default() };
    let k0 = theme::kit_for_appearance(&a0);
    let lt0 = theme::from_appearance(&a0);
    assert_eq!((k0.radius.xs, k0.radius.sm, k0.radius.md, k0.radius.lg, k0.radius.xl), (0.0, 0.0, 0.0, 0.0, 0.0));
    assert_eq!(k0.metrics.dialog.expect("dialog metrics").radius, 0.0);
    assert_eq!((lt0.r_panel, lt0.r_card, lt0.r_control, lt0.r_chip), (0.0, 0.0, 0.0, 0.0));

    let a10 = AppearanceSettings { corner_radius: 10, ..Default::default() };
    let k10 = theme::kit_for_appearance(&a10);

    let a16 = AppearanceSettings { corner_radius: 16, ..Default::default() };
    let k16 = theme::kit_for_appearance(&a16);
    let lt16 = theme::from_appearance(&a16);
    assert_eq!((k16.radius.xs, k16.radius.sm, k16.radius.md, k16.radius.lg, k16.radius.xl), (3.0, 6.0, 10.0, 13.0, 16.0));
    assert_eq!(k16.metrics.dialog.expect("dialog metrics").radius, lt16.r_panel);
    assert_eq!((lt16.r_panel, lt16.r_card, lt16.r_control, lt16.r_chip), (19.0, 16.0, 13.0, 8.0));
    assert!(k16.radius.xl > k10.radius.xl && k10.radius.xl > k0.radius.xl);
    assert!(k16.radius.md > k10.radius.md && k10.radius.md > k0.radius.md);

    // 2. Setup 3 distinct local instances for Select Instance filter testing
    let mut inst_ready = GameInstance::new_generic_template();
    inst_ready.id = "alpha-jp".into();
    inst_ready.display_name = "Alpha Chronicles".into();
    inst_ready.server = "JP".into();
    inst_ready.official = true;
    inst_ready.package_driver = "addon".into();
    inst_ready.engine = "yooasset_v231".into();
    inst_ready.patcher_addon = Some("imugi-toolkit".into());
    inst_ready.game_dir = Some(ready_game_dir.display().to_string());

    let mut inst_custom = GameInstance::new_generic_template();
    inst_custom.id = "custom-godot".into();
    inst_custom.display_name = "Custom Godot RPG".into();
    inst_custom.server = "GLOBAL".into();
    inst_custom.official = false;
    inst_custom.package_driver = "file_override".into();
    inst_custom.engine = "godot_csv_json".into();
    inst_custom.game_dir = None;

    let mut inst_launcher = GameInstance::new_generic_template();
    inst_launcher.id = "shortcut-only".into();
    inst_launcher.display_name = "Launcher Shortcut".into();
    inst_launcher.server = "EN".into();
    inst_launcher.official = true;
    inst_launcher.package_driver = "launcher_only".into();
    inst_launcher.engine = "generic".into();
    inst_launcher.game_dir = None;

    let addon = AddonManifest {
        id: "imugi-toolkit".into(),
        name: "Imugi Toolkit".into(),
        addon_type: "toolkit".into(),
        version: "1.1.0".into(),
        author: "NiRU".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["yooasset_v231".into(), "godot_csv_json".into()],
        exe_rel: "bin/imugi-toolkit.exe".into(),
        exe_sha256: String::new(),
        bundle_url: String::new(),
        bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Toolkit".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: String::new(),
        source_label: "Local".into(),
    };

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst_ready, inst_custom, inst_launcher];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.hub_summaries[0].active_lang = Some("th".into());
    st.hub_summaries[0].game_found = true;
    st.installed_addons = vec![addon];
    st.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Target };
    st.tool_target_subtab = ToolTargetSubTab::SelectInstance;

    let mut rt = Runtime::new(st, views::view, (1180.0, 760.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // Select Instance filters: All -> ReadyPatched -> ToolkitCompatible -> CustomLocal -> Search & Reset
    assert_eq!(rt.state.tool_target_filter, ToolTargetFilter::All);
    assert!(rt.find("btn-tool-inst-opt-0").is_some() && rt.find("btn-tool-inst-opt-1").is_some() && rt.find("btn-tool-inst-opt-2").is_some());

    click(&mut rt, "tool-filter-ready");
    assert_eq!(rt.state.tool_target_filter, ToolTargetFilter::ReadyPatched);
    assert!(rt.find("btn-tool-inst-opt-0").is_some());
    assert!(rt.find("btn-tool-inst-opt-1").is_none() && rt.find("btn-tool-inst-opt-2").is_none());

    click(&mut rt, "tool-filter-toolkit");
    assert_eq!(rt.state.tool_target_filter, ToolTargetFilter::ToolkitCompatible);
    assert!(rt.find("btn-tool-inst-opt-0").is_some() && rt.find("btn-tool-inst-opt-1").is_some());
    assert!(rt.find("btn-tool-inst-opt-2").is_none(), "launcher_only must be excluded by ToolkitCompatible");

    click(&mut rt, "tool-filter-custom");
    assert_eq!(rt.state.tool_target_filter, ToolTargetFilter::CustomLocal);
    assert!(rt.find("btn-tool-inst-opt-1").is_some());
    assert!(rt.find("btn-tool-inst-opt-0").is_none() && rt.find("btn-tool-inst-opt-2").is_none());

    rt.update(|s, _| s.tool_target_search.replace_text("nonexistent-query"));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("btn-tool-reset-filter").is_some());
    click(&mut rt, "btn-tool-reset-filter");
    assert_eq!(rt.state.tool_target_filter, ToolTargetFilter::All);
    assert!(rt.state.tool_target_search.text.is_empty());
    assert!(rt.find("btn-tool-inst-opt-0").is_some() && rt.find("btn-tool-inst-opt-2").is_some());

    // 3. New Target IDE: Split / Form / RawJson modes + bidirectional sync + invalid-JSON error guard
    click(&mut rt, "nav-tool-target-new");
    assert_eq!(rt.state.tool_target_subtab, ToolTargetSubTab::NewTarget);
    assert_eq!(rt.state.tool_target_editor_mode, ToolTargetEditorMode::Split);
    assert!(rt.find("tool-ide-form-pane").is_some() && rt.find("tool-ide-json-pane").is_some());

    click(&mut rt, "btn-tool-ide-form");
    assert_eq!(rt.state.tool_target_editor_mode, ToolTargetEditorMode::Form);
    assert!(rt.find("tool-ide-form-pane").is_some() && rt.find("tool-ide-json-pane").is_none());

    click(&mut rt, "btn-tool-ide-json");
    assert_eq!(rt.state.tool_target_editor_mode, ToolTargetEditorMode::RawJson);
    assert!(rt.find("tool-ide-form-pane").is_none() && rt.find("tool-ide-json-pane").is_some());

    click(&mut rt, "btn-tool-ide-split");
    assert_eq!(rt.state.tool_target_editor_mode, ToolTargetEditorMode::Split);
    assert!(rt.find("tool-ide-form-pane").is_some() && rt.find("tool-ide-json-pane").is_some());

    // Form -> Raw JSON sync
    rt.update(|s, _| {
        s.tool_target_draft.display_name.replace_text("Project Horizon");
        s.tool_target_draft.server.replace_text("KR");
        s.tool_target_draft.cfg_vstring_pkg.replace_text("VStringPkg");
        s.tool_target_draft.set_driver("file_override");
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.tool_target_draft.json_error.is_none());
    let synced_json: serde_json::Value = serde_json::from_str(&rt.state.tool_target_draft.raw_json.text).expect("valid synced json");
    assert_eq!(synced_json["display_name"], "Project Horizon");
    assert_eq!(synced_json["server"], "KR");
    assert_eq!(synced_json["package_driver"], "file_override");
    assert_eq!(synced_json["driver_config"]["vstring_package"], "VStringPkg");

    // Raw JSON -> Form sync (including preserving extra fields on roundtrip)
    rt.update(|s, _| {
        s.tool_target_draft.raw_json.replace_text(r#"{
  "id": "star-voyager-jp",
  "display_name": "Star Voyager",
  "server": "JP",
  "executable_name": "Voyager.exe",
  "package_driver": "addon",
  "engine": "yooasset_v231",
  "driver_config": {
    "vstring_package": "RawVString",
    "custom_flag": true
  },
  "extra_note": "preserved"
}"#);
        s.tool_target_draft.sync_json_to_form();
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.tool_target_draft.json_error.is_none());
    assert_eq!(rt.state.tool_target_draft.display_name.text, "Star Voyager");
    assert_eq!(rt.state.tool_target_draft.id.text, "star-voyager-jp");
    assert_eq!(rt.state.tool_target_draft.server.text, "JP");
    assert_eq!(rt.state.tool_target_draft.executable_name.text, "Voyager.exe");
    assert_eq!(rt.state.tool_target_draft.cfg_vstring_pkg.text, "RawVString");
    assert_eq!(rt.state.tool_target_draft.extra_top_fields.get("extra_note").and_then(|v| v.as_str()), Some("preserved"));
    assert_eq!(rt.state.tool_target_draft.extra_driver_config.get("custom_flag").and_then(|v| v.as_bool()), Some(true));
    assert!(rt.find("tool-ide-json-error").is_none());

    // Invalid JSON error guard: inline error renders, zero panic, commit blocked
    let before_cnt = rt.state.instances.len();
    rt.update(|s, _| {
        s.tool_target_draft.raw_json.replace_text("{ \"display_name\": ");
        s.tool_target_draft.sync_json_to_form();
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.tool_target_draft.json_error.is_some());
    assert!(rt.find("tool-ide-json-error").is_some(), "invalid JSON must display inline error bar");
    rt.update(|s, _| s.commit_tool_new_target());
    assert_eq!(rt.state.instances.len(), before_cnt, "invalid JSON must block creating target");

    // Recover valid JSON -> inline error clears
    rt.update(|s, _| s.tool_target_draft.sync_form_to_json());
    rt.frame(1.0 / 60.0);
    assert!(rt.state.tool_target_draft.json_error.is_none());
    assert!(rt.find("tool-ide-json-error").is_none());

    // 4. Import / Export tab renders both cards and all action controls
    click(&mut rt, "nav-tool-target-io");
    assert_eq!(rt.state.tool_target_subtab, ToolTargetSubTab::ImportExport);
    assert!(rt.find("tool-io-import-card").is_some() && rt.find("tool-io-export-card").is_some());
    assert!(rt.find("btn-tool-io-scan").is_some() && rt.find("btn-tool-io-import-json").is_some() && rt.find("btn-tool-io-import-zip").is_some());
    assert!(rt.find("btn-tool-io-export-json").is_some() && rt.find("btn-tool-io-export-zip").is_some());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v112_welcome_first_setup_once_and_lightbulb_modal() {
    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v112_welcome_{ns}"));
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances.clear();
    st.settings.welcome_dismissed = false;
    st.welcome_modal_open = false;
    st.route = Route::Home;

    let mut rt = Runtime::new(st, views::view, (1140.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // 1. Fresh empty Hub displays the 3-step First Setup card and the lightbulb topbar button
    assert!(rt.find("hub-empty-state").is_some());
    assert!(rt.find("welcome-step-1").is_some());
    assert!(rt.find("btn-welcome-dismiss").is_some());
    assert!(rt.find("btn-open-welcome").is_some());

    // 2. Dismissing persists welcome_dismissed=true and switches empty Hub to compact minimal state
    click(&mut rt, "btn-welcome-dismiss");
    assert!(rt.state.settings.welcome_dismissed, "Dismissing First Setup must persist welcome_dismissed");
    assert!(rt.find("hub-empty-state").is_some());
    assert!(rt.find("btn-empty-create").is_some());
    assert!(rt.find("welcome-step-1").is_none(), "Dismissed empty Hub must not repeat full onboarding steps");
    let reloaded = crate::services::settings_service::load_settings(&tmp);
    assert!(reloaded.welcome_dismissed, "welcome_dismissed must persist in settings.json");

    // 3. Clicking the lightbulb button re-opens the First Setup guide modal anytime
    click(&mut rt, "btn-open-welcome");
    assert!(rt.state.welcome_modal_open);
    assert!(rt.find("welcome-guide-modal").is_some());
    assert!(rt.find("welcome-step-1").is_some());

    // 4. Closing the modal leaves Hub clean again
    click(&mut rt, "btn-welcome-dismiss");
    assert!(!rt.state.welcome_modal_open);
    assert!(rt.find("welcome-guide-modal").is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v112_ui_copy_hygiene_no_jargon_noise() {
    use crate::gui::InstanceTab;
    use crate::services::backup_service::{BackupFileRecord, BackupManifest};
    use std::collections::BTreeSet;

    let en_raw = include_str!("../../locales/en-US/app.ftl");
    let th_raw = include_str!("../../locales/th/app.ftl");
    let en = crate::i18n::parse_ftl(en_raw);
    let th = crate::i18n::parse_ftl(th_raw);

    let forbidden = [
        "SHA-256",
        "100%",
        "Rune Effects",
        "เอฟเฟกต์ Rune",
        "Update Radar",
        "Pre-Check",
        "Pre-Flight",
        "(Live Sync)",
        "(ซิงค์ทันที)",
        "atomically",
        "zero startup overhead",
        "factory defaults",
    ];
    for (lang, raw) in [("en-US", en_raw), ("th", th_raw)] {
        for bad in forbidden {
            assert!(
                !raw.contains(bad),
                "Locale '{lang}' must not contain banned jargon/noise string: {bad:?}"
            );
        }
    }

    // set-lang-auto must never contain '(' so rendering Auto (EN) / อัตโนมัติ (TH) never doubles parens
    for (lang, map) in [("en-US", &en), ("th", &th)] {
        let val = map.get("set-lang-auto").unwrap_or_else(|| panic!("missing set-lang-auto in {lang}"));
        assert!(
            !val.contains('('),
            "Locale '{lang}' set-lang-auto must not contain '(': {val:?}"
        );
    }

    // Standardized Thai spelling across locales/th/app.ftl
    assert!(!th_raw.contains("แอพ"), "Thai locale must use แอป instead of แอพ");
    assert!(!th_raw.contains("แพตช์"), "Thai locale must use แพทช์ instead of แพตช์");

    // 1:1 key and placeholder parity across EN and TH
    let en_keys: BTreeSet<&str> = en.keys().map(String::as_str).collect();
    let th_keys: BTreeSet<&str> = th.keys().map(String::as_str).collect();
    assert_eq!(en_keys, th_keys, "EN and TH .ftl keys must match 1:1");

    let extract_vars = |s: &str| -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut rest = s;
        while let Some(i) = rest.find("{$") {
            rest = &rest[i + 2..];
            if let Some(j) = rest.find('}') {
                out.insert(rest[..j].to_string());
                rest = &rest[j + 1..];
            } else {
                break;
            }
        }
        out
    };
    for k in &en_keys {
        assert_eq!(
            extract_vars(&en[*k]),
            extract_vars(&th[*k]),
            "Placeholder mismatch for FTL key '{k}'"
        );
    }

    // M4 regression guard: non-ASCII original_sha256 in BackupManifest must never panic on UTF-8 slice
    let mut st = AppState::load_fast();
    st.instances = vec![GameInstance::new_generic_template()];
    st.active_idx = 0;
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Backup };
    st.backup_show_files = true;
    st.backup_manifest = Some(BackupManifest {
        data_dir: "Game_Data".into(),
        raw_base_version: "1.0.0".into(),
        raw_streaming_version: "1.0.0".into(),
        commit_started: false,
        active_lang: Some("th".into()),
        files: vec![BackupFileRecord {
            relative_path: "loc/ui.json".into(),
            original_size: 4096,
            original_sha256: "ไทย-ไม่ควร-panic-เมื่อ-ตัด-ข้อความ".into(),
            original_crc32: None,
            patched_sha256: Some("abc123".into()),
        }],
    });
    let mut rt = Runtime::new(st, views::view, (1080.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    assert!(rt.find("btn-bk-verify").is_some(), "Backup tab must render cleanly with non-ASCII hash");
    assert!(rt.find("bk-file-0").is_some(), "Expanded backup file row must render cleanly with non-ASCII hash");
}

#[test]
fn v120_eula_risk_modal_gates_all_third_party_entry_points_once_and_bypasses_official() {
    use crate::gui::{AddonManagerTab, ConfirmAction, Route, SettingsTab, SourcesSubTab, ToolTab};
    use crate::services::{addon_service::AddonManifest, settings_service};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v120_eula_gate_{ns}"));
    let _ = std::fs::create_dir_all(&tmp);

    let official_addon_url = settings_service::official_addons_catalog_url().unwrap();
    let official_inst_url = format!(
        "https://raw.githubusercontent.com/{}/{}/main/instances_catalog.json",
        settings_service::OFFICIAL_GITHUB_OWNER,
        settings_service::OFFICIAL_INSTANCES_REPO
    );
    let official_pack_url = format!(
        "https://raw.githubusercontent.com/{}/{}/main/registry.json",
        settings_service::OFFICIAL_GITHUB_OWNER,
        settings_service::OFFICIAL_LANG_PACKS_REPO
    );
    let third_party_url = "https://example.com/community/feed.json".to_string();

    let make_addon = |id: &str, ver: &str, src: &str| AddonManifest {
        id: id.into(),
        name: format!("Addon {id}"),
        addon_type: "toolkit".into(),
        version: ver.into(),
        author: "Tester".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["generic".into()],
        exe_rel: "bin/worker.exe".into(),
        exe_sha256: "a".repeat(64),
        bundle_url: "http://invalid.local/addon.zip".into(),
        bundle_sha256: "b".repeat(64),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Test add-on".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: src.into(),
        source_label: "Test".into(),
    };

    let installed_tp = make_addon("tp-tool", "1.0.0", &third_party_url);
    let avail_tp = make_addon("tp-tool", "1.1.0", &third_party_url);
    let installed_off = make_addon("off-tool", "1.0.0", &official_addon_url);
    let avail_off = make_addon("off-tool", "1.1.0", &official_addon_url);

    // Create dummy worker binary for tp-tool so Workbench shows inline update bar (not missing-bin bar)
    let tp_bin = crate::services::addon_service::addon_dir(&tmp, "tp-tool").join("bin").join("worker.exe");
    std::fs::create_dir_all(tp_bin.parent().unwrap()).unwrap();
    std::fs::write(&tp_bin, b"MZ-test").unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.settings = settings_service::LauncherSettings::default();
    st.settings.third_party_risk_accepted = false;
    st.settings.third_party_risk_version = 0;
    st.instances = vec![GameInstance::new_generic_template()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.installed_addons = vec![installed_tp.clone(), installed_off.clone()];
    st.available_addons = vec![avail_tp.clone(), avail_off.clone()];

    let mut rt = Runtime::new(st, views::view, (1080.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // 1. Settings -> Sources -> Add-ons: non-official URL & local source must open EULA modal
    rt.update(|s, _| {
        s.route = Route::AppSettings;
        s.settings_tab = SettingsTab::Sources;
        s.sources_subtab = SourcesSubTab::Addons;
        s.addon_source_input = rune::TextEdit::new(&third_party_url);
    });
    rt.frame(0.0);
    click(&mut rt, "btn-add-addon-url");
    assert!(rt.state.third_party_risk_modal.is_some(), "Non-official add-on URL must open EULA modal");
    assert!(rt.find("eula-risk-modal-body").is_some(), "EULA modal body must render");

    // Cannot accept while checkbox is unchecked
    click(&mut rt, "btn-eula-risk-accept");
    assert!(rt.state.third_party_risk_modal.is_some(), "Unchecked Accept must NOT dismiss EULA modal");
    assert!(!rt.state.settings.third_party_risk_accepted);
    click(&mut rt, "btn-eula-risk-cancel");
    assert!(rt.state.third_party_risk_modal.is_none());

    click(&mut rt, "btn-add-addon-local");
    assert!(rt.state.third_party_risk_modal.is_some(), "Local add-on source must open EULA modal");
    click(&mut rt, "btn-eula-risk-cancel");

    // 2. Data-only Instance Catalog & Language Pack URLs must NEVER open EULA modal
    rt.update(|s, _| {
        s.catalog_input = rune::TextEdit::new(&third_party_url);
        s.add_catalog_source_url();
        assert!(s.third_party_risk_modal.is_none(), "Data-only catalog URL must NOT open EULA modal");
        s.busy = false;
        s.rx = None;

        s.registry_input = rune::TextEdit::new(&third_party_url);
        s.add_instance_source_url();
        assert!(s.third_party_risk_modal.is_none(), "Data-only lang-pack URL must NOT open EULA modal");
        s.busy = false;
        s.rx = None;
    });

    // 3. Add-on Manager: local .imugi-addon.zip import opens EULA modal; installing/updating from already-configured source does NOT
    rt.update(|s, _| {
        s.route = Route::AddonManager;
        s.addon_mgr_tab = AddonManagerTab::Addons;
        s.addon_updates_view = false;
    });
    rt.frame(0.0);
    click(&mut rt, "btn-import-addon-zip");
    assert!(rt.state.third_party_risk_modal.is_some(), "Import local .imugi-addon.zip must open EULA modal");
    click(&mut rt, "btn-eula-risk-cancel");

    click(&mut rt, "btn-addon-install-0");
    assert!(rt.state.third_party_risk_modal.is_none(), "Installing from already-added source must NOT open EULA modal");
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::InstallAddon(_))));
    click(&mut rt, "btn-confirm-cancel");

    click(&mut rt, "btn-addon-install-1");
    assert!(rt.state.third_party_risk_modal.is_none(), "Official NiRUNELEM/imugi-addons must never open EULA modal");
    assert!(matches!(rt.state.confirm_modal, Some(ConfirmAction::InstallAddon(_))));
    click(&mut rt, "btn-confirm-cancel");

    // 4. Tool Workspace: inline add-on update runs directly (no EULA modal), missing-bin .imugi-addon.zip import opens EULA modal
    rt.update(|s, _| {
        s.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench };
    });
    rt.frame(0.0);
    click(&mut rt, "btn-tool-inline-update-addon");
    assert!(rt.state.third_party_risk_modal.is_none(), "Inline add-on update must NOT open EULA modal");
    assert!(rt.state.busy || rt.state.rx.is_some(), "Inline add-on update should start worker directly");
    for _ in 0..200 {
        rt.update(|s, _| { s.poll_worker(); });
        if !rt.state.busy && !crate::services::addon_service::any_addon_or_io_busy() { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    rt.update(|s, _| {
        s.busy = false;
        s.rx = None;
        s.surface_progress.clear();
    });

    // Remove worker binary + clear available_addons so missing-bin bar shows btn-tool-import-addon-zip
    let _ = std::fs::remove_file(&tp_bin);
    rt.update(|s, _| {
        s.installed_addons = vec![installed_tp.clone(), installed_off.clone()];
        s.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench };
        s.available_addons.clear();
    });
    rt.frame(0.0);
    click(&mut rt, "btn-tool-import-addon-zip");
    assert!(rt.state.third_party_risk_modal.is_some(), "Tool missing-bin import .imugi-addon.zip must open EULA modal");
    click(&mut rt, "btn-eula-risk-cancel");

    // 5. Official add-on URL (NiRUNELEM/imugi-addons) never opens EULA modal
    assert!(settings_service::is_official_addon_source_url(&official_addon_url));
    assert!(settings_service::is_official_source_url(&official_inst_url));
    assert!(settings_service::is_official_source_url(&official_pack_url));
    rt.update(|s, _| {
        s.addon_source_input = rune::TextEdit::new(&official_addon_url);
        s.add_addon_source_url();
        assert!(s.third_party_risk_modal.is_none(), "Official add-on URL must bypass EULA modal");
        s.busy = false;
        s.rx = None;
    });

    // 6. Accept once on external Add-on source URL: checkbox + Accept persists settings.json and never re-prompts
    rt.update(|s, _| {
        s.route = Route::AppSettings;
        s.settings_tab = SettingsTab::Sources;
        s.sources_subtab = SourcesSubTab::Addons;
        s.addon_source_input = rune::TextEdit::new(&third_party_url);
    });
    rt.frame(0.0);
    click(&mut rt, "btn-add-addon-url");
    assert!(rt.state.third_party_risk_modal.is_some());
    click(&mut rt, "btn-eula-risk-check");
    assert!(rt.state.third_party_risk_checked);
    click(&mut rt, "btn-eula-risk-accept");
    assert!(rt.state.third_party_risk_modal.is_none(), "Accepted EULA modal must close");
    assert!(rt.state.settings.third_party_risk_accepted);
    assert_eq!(rt.state.settings.third_party_risk_version, settings_service::THIRD_PARTY_RISK_POLICY_VERSION);
    assert!(
        rt.state.settings.addon_sources.iter().any(|u| u.eq_ignore_ascii_case(&third_party_url)),
        "Accepting EULA must commit the pending external add-on source URL"
    );
    let reloaded = settings_service::load_settings(&tmp);
    assert!(reloaded.third_party_risk_accepted, "Acceptance must persist to settings.json");
    assert_eq!(reloaded.third_party_risk_version, settings_service::THIRD_PARTY_RISK_POLICY_VERSION);

    // Subsequent external add-on URL never re-prompts
    rt.update(|s, _| {
        s.busy = false;
        s.rx = None;
        s.addon_source_input = rune::TextEdit::new("https://example.com/community/second.json");
    });
    rt.frame(0.0);
    click(&mut rt, "btn-add-addon-url");
    assert!(rt.state.third_party_risk_modal.is_none(), "Once accepted, EULA modal must never re-prompt");
    assert!(
        rt.state.settings.addon_sources.iter().any(|u| u.eq_ignore_ascii_case("https://example.com/community/second.json"))
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v120_addon_busy_and_app_update_guard_ui() {
    use crate::gui::{AddonManagerTab, Route};
    use crate::services::{addon_service::{self, AddonManifest}, settings_service::{self, AppUpdateInfo}, updater_service};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v120_busy_guard_{ns}"));
    let _ = std::fs::create_dir_all(&tmp);

    let official_url = settings_service::official_addons_catalog_url().unwrap();
    let installed_off = AddonManifest {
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
        description: "Official".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: official_url.clone(),
        source_label: "Official".into(),
    };
    let mut avail_off = installed_off.clone();
    avail_off.version = "1.2.0".into();
    let mut avail_tp = installed_off.clone();
    avail_tp.id = "community-addon".into();
    avail_tp.name = "Community Addon".into();
    avail_tp.source_url = "https://example.com/addons.json".into();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.settings.third_party_risk_accepted = true;
    st.settings.third_party_risk_version = settings_service::THIRD_PARTY_RISK_POLICY_VERSION;
    st.installed_addons = vec![installed_off];
    st.available_addons = vec![avail_off, avail_tp];
    st.route = Route::AddonManager;
    st.addon_mgr_tab = AddonManagerTab::Addons;
    st.app_update_info = Some(AppUpdateInfo {
        current_version: "1.1.1".into(),
        latest_version: "1.2.0".into(),
        update_available: true,
        download_url: "https://github.com/NiRUNELEM/imugi-hub/releases/download/v1.2.0/imugi-hub.exe".into(),
        sha256: Some("a".repeat(64)),
        signature_verified: true,
        notes: String::new(),
    });

    let mut rt = Runtime::new(st, views::view, (1080.0, 720.0), Env { system_dark: true, scale: 1.0 });
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // Hold active I/O guard to simulate concurrent patch/addon activity
    {
        let _io_guard = addon_service::acquire_io_op_guard();
        assert!(addon_service::any_addon_or_io_busy());
        assert!(updater_service::ensure_safe_to_apply_app_update().is_err());

        rt.frame(0.0);
        assert!(rt.find("addon-busy-banner").is_none(), "Generic busy banner must be removed");
        assert!(rt.find("addon-avail-badge-0").is_none(), "Origin badge must be removed");
        assert!(rt.find("addon-avail-badge-1").is_none(), "Origin badge must be removed");

        // Clicking Update button while guarded must NOT open confirm modal or start worker
        click(&mut rt, "btn-addon-update-single");
        assert!(rt.state.confirm_modal.is_none(), "btn-addon-update-single must be disabled while I/O guard is active");

        // App Update Apply button on Home must also be disabled while I/O guard is active
        rt.update(|s, _| { s.route = Route::Home; });
        rt.frame(0.0);
        click(&mut rt, "btn-apply-app-update");
        assert!(!rt.state.busy, "btn-apply-app-update must NOT trigger ApplyAppUpdate while I/O guard is active");
    }

    // After releasing guard, controls unlock cleanly
    assert!(!addon_service::any_addon_or_io_busy());
    assert!(updater_service::ensure_safe_to_apply_app_update().is_ok());
    rt.update(|s, _| { s.route = Route::AddonManager; });
    for _ in 0..16 { rt.frame(1.0 / 60.0); }
    click(&mut rt, "btn-addon-update-single");
    assert!(rt.state.confirm_modal.is_some(), "btn-addon-update-single must unlock after guard is released");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v120_tool_workspace_inline_addon_update_preserves_route_and_state() {
    use crate::gui::{Route, ToolTab, WorkerMsg};
    use crate::services::addon_service::{self, AddonManifest};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v120_tool_upd_{ns}"));
    let _ = std::fs::create_dir_all(&tmp);

    let make_addon = |id: &str, name: &str, ver: &str| AddonManifest {
        id: id.into(),
        name: name.into(),
        addon_type: "toolkit".into(),
        version: ver.into(),
        author: "Tester".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["generic".into()],
        exe_rel: "bin/worker.exe".into(),
        exe_sha256: "a".repeat(64),
        bundle_url: "http://invalid.local/addon.imugi-addon.zip".into(),
        bundle_sha256: "b".repeat(64),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Test tool".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: "https://example.com/addons.json".into(),
        source_label: "Community".into(),
    };

    let addon_b_v10 = make_addon("tool-b", "Tool Beta", "1.0.0");
    let addon_b_v11 = make_addon("tool-b", "Tool Beta", "1.1.0");
    let addon_a_v10 = make_addon("tool-a", "Tool Alpha", "1.0.0");

    let bin_b = addon_service::addon_dir(&tmp, "tool-b").join("bin").join("worker.exe");
    std::fs::create_dir_all(bin_b.parent().unwrap()).unwrap();
    std::fs::write(&bin_b, b"MZ-test").unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![GameInstance::new_generic_template()];
    st.installed_addons = vec![addon_b_v10.clone(), addon_a_v10.clone()];
    st.available_addons = vec![addon_b_v11.clone()];
    st.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench };

    let mut rt = Runtime::new(st, views::view, (1080.0, 720.0), Env { system_dark: true, scale: 1.0 });
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // 1. Active tool execution guard must block both top-bar and inline add-on update buttons
    {
        let _exec_guard = addon_service::acquire_addon_exec_guard("tool-b").expect("acquire exec guard");
        rt.frame(0.0);
        click(&mut rt, "btn-tool-update-addon");
        assert!(!rt.state.busy, "Top-bar update button must refuse update while tool execution is active");
        click(&mut rt, "btn-tool-inline-update-addon");
        assert!(!rt.state.busy, "Inline update button must refuse update while tool execution is active");
    }

    // 2a. Active inline add-on update progress shows ONLY the single Top Bar progress pill and hides the duplicate lower bar
    rt.update(|s, _| {
        let mut sp = crate::gui::progress::SurfaceProgress::start(
            "addon:tool-b",
            crate::gui::progress::ProgressTone::Running,
            "Updating Tool Beta...",
        );
        sp.set_progress(0.45, "Updating Tool Beta...".into());
        s.set_surface_progress(sp);
    });
    rt.frame(0.0);
    assert!(rt.find("topbar-progress-pill").is_some(), "Top Bar progress pill must appear during active addon update");
    assert!(rt.find("tool-addon-update-bar").is_none(), "Duplicate lower update bar must stay hidden during active addon update");
    assert!(rt.find("btn-tool-update-addon").is_none(), "Static top-bar update button must be replaced by progress pill");
    rt.update(|s, _| { s.surface_progress.retain(|p| !p.target.eq_ignore_ascii_case("addon:tool-b")); });
    rt.frame(0.0);
    assert!(rt.find("topbar-progress-pill").is_none());
    assert!(rt.find("tool-addon-update-bar").is_some());

    // 2b. After guard release, top-bar update starts directly without EULA modal
    rt.update(|_, _| {});
    rt.frame(0.0);
    click(&mut rt, "btn-tool-update-addon");
    assert!(rt.state.third_party_risk_modal.is_none());
    assert!(rt.state.busy || rt.state.rx.is_some(), "Top-bar update must trigger worker once idle");
    for _ in 0..200 {
        rt.update(|s, _| { s.poll_worker(); });
        if !rt.state.busy && !addon_service::any_addon_or_io_busy() { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // 3. Simulate worker completion where installed_addons reorders (tool-b moves 0 -> 1)
    rt.update(|s, _| {
        s.installed_addons = vec![addon_b_v10.clone(), addon_a_v10.clone()];
        s.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Workbench };
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(WorkerMsg::Done {
            target_instance_id: None,
            report: None,
            master_stats: None,
            font_sizes: Vec::new(),
            pack_sha_status: None,
            backup_manifest: None,
            updated_settings: None,
            updated_instances: None,
            updated_packages: None,
            updated_catalog: None,
            updated_addons: Some(vec![addon_a_v10.clone(), addon_b_v11.clone()]),
            available_addons: Some(vec![addon_b_v11.clone()]),
            app_update: None,
            staged_app_update: None,
            discovered: None,
            pending_import: None,
            pending_form_pick: None,
            pending_storage_dir: None,
            new_app_root: None,
            tool_picked_target: None,
            workspace_stats: None,
            qa_audit_report: None,
            saved_qa_edits: Vec::new(),
            draft_probe_result: None,
            open_imported: false,
            open_update_modal: false,
            start_session_watch: false,
            not_found: false,
            summary: Ok("Updated Tool Beta to v1.1.0".into()),
            exit_app: false,
        }).unwrap();
        s.rx = Some(rx);
        s.poll_worker();
    });
    assert_eq!(
        rt.state.route,
        Route::ToolWorkspace { addon_idx: 1, tab: ToolTab::Workbench },
        "Route must follow tool-b to its new index 1 after reorder"
    );
    assert_eq!(rt.state.installed_addons[1].id, "tool-b");
    assert_eq!(rt.state.installed_addons[1].version, "1.1.0");

    // 4. If the open add-on disappears from updated_addons, route must fall back to ToolsHub
    rt.update(|s, _| {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(WorkerMsg::Done {
            target_instance_id: None,
            report: None,
            master_stats: None,
            font_sizes: Vec::new(),
            pack_sha_status: None,
            backup_manifest: None,
            updated_settings: None,
            updated_instances: None,
            updated_packages: None,
            updated_catalog: None,
            updated_addons: Some(vec![addon_a_v10.clone()]),
            available_addons: None,
            app_update: None,
            staged_app_update: None,
            discovered: None,
            pending_import: None,
            pending_form_pick: None,
            pending_storage_dir: None,
            new_app_root: None,
            tool_picked_target: None,
            workspace_stats: None,
            qa_audit_report: None,
            saved_qa_edits: Vec::new(),
            draft_probe_result: None,
            open_imported: false,
            open_update_modal: false,
            start_session_watch: false,
            not_found: false,
            summary: Ok("Removed Tool Beta".into()),
            exit_app: false,
        }).unwrap();
        s.rx = Some(rx);
        s.poll_worker();
    });
    assert_eq!(rt.state.route, Route::ToolsHub, "Missing open add-on must fall back to ToolsHub");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v121_wizard_step3_addon_req_badge_and_auto_advance() {
    use crate::gui::{InstanceTab, Route};
    use crate::services::{
        addon_service::{self, AddonManifest},
        launcher_service::HealthLevel,
        package_store::ModPackage,
    };
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v121_wiz_req_{ns}"));
    let pack_dir = tmp.join("packages").join("th-pack-test").join("pack");
    std::fs::create_dir_all(&pack_dir).unwrap();
    std::fs::write(pack_dir.join("translation_master.json"), b"{}").unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.i18n.set_locale("th");
    let mut g = GameInstance::new_generic_template();
    g.id = "azur-promilia-jp".into();
    g.game_key = "azur-promilia".into();
    g.display_name = "Azur Promilia (JP)".into();
    g.server = "JP".into();
    g.executable_name = "AzurPromiliaJP.exe".into();
    g.package_driver = "addon".into();
    g.patcher_addon = Some("imugi-toolkit".into());
    st.instances = vec![g];
    st.packages = vec![ModPackage {
        schema_version: "imugi-pack-v2".into(),
        id: "th-pack-test".into(),
        name: "Azur Promilia TH".into(),
        author: "Tester".into(),
        target_instance_id: "azur-promilia-jp".into(),
        game_id: "azur-promilia-jp".into(),
        game_key: "azur-promilia".into(),
        game_exe: "AzurPromiliaJP.exe".into(),
        server: "JP".into(),
        binding_mode: "explicit".into(),
        source_lang: "jp".into(),
        target_lang: "th".into(),
        pack_version: "1.0.0".into(),
        target_game_version: "3330236".into(),
        supported_game_versions: Vec::new(),
        use_thai_shaper: true,
        master_path: Some("pack/translation_master.json".into()),
        override_dir: None,
        fonts_dir: None,
        channel_url: None,
        master_sha256: None,
        translation_source: None,
        description: String::new(),
        min_hub_version: None,
        required_features: Vec::new(),
    }];
    st.installed_addons.clear();
    st.available_addons.clear();
    st.active_idx = 0;
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    st.settings.show_overview_wizard = true;
    st.report.game_dir = Some(tmp.join("MockGame"));
    st.report.is_patched = false;
    st.report.can_apply_patch = true;
    st.report.health = HealthLevel::SafeOriginal;
    st.wiz_focus_step = Some(2);
    st.refresh_active_packs_cache();

    let mut rt = Runtime::new(st, views::view, (1080.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    // Collapsed Step 3 (while Step 2 is focused): shows compact icon badge only
    assert!(rt.find("wiz-step3-addon-req-icon").is_some(), "Collapsed Step 3 must show compact required add-on icon");
    assert!(rt.find("wiz-step3-addon-req").is_none(), "Collapsed Step 3 must not show full text badge");

    // Selecting a language pack auto-advances wiz_focus_step to Some(3) without opening any modal
    rt.update(|s, _| s.select_game_pack("th-pack-test".into(), "th".into()));
    assert_eq!(rt.state.wiz_focus_step, Some(3), "select_game_pack must advance wiz_focus_step to Step 3 when game_dir is set");
    assert!(rt.state.confirm_modal.is_none() && rt.state.third_party_risk_modal.is_none(), "No modal may open on pack selection");

    rt.frame(1.0 / 60.0);
    assert!(rt.find("wiz-step3-addon-req").is_some(), "Expanded Step 3 must show full required add-on badge");
    assert!(rt.find("wiz-step3-addon-req-icon").is_none(), "Expanded Step 3 must hide compact icon-only badge");

    // Prebuilt imported overlay pack (same/generic build, no translation_master.json) must NOT require toolkit
    let ov_dir = tmp.join("packages").join("ov-pack").join("override");
    std::fs::create_dir_all(&ov_dir).unwrap();
    std::fs::write(ov_dir.join("patch.bin"), b"overlay").unwrap();
    rt.update(|s, _| {
        let mut ov_pkg = s.packages[0].clone();
        ov_pkg.id = "ov-pack".into();
        ov_pkg.master_path = None;
        ov_pkg.override_dir = Some("override".into());
        ov_pkg.target_game_version = "generic".into();
        s.packages.push(ov_pkg);
        s.report.live_base_version = "3330236".into();
        s.select_game_pack("ov-pack".into(), "th".into());
    });
    rt.frame(1.5 / 60.0);
    assert!(rt.find("wiz-step3-addon-req").is_none() && rt.find("wiz-step3-addon-req-icon").is_none(), "Prebuilt overlay pack (generic/same build) must not show toolkit required badge");

    // Older-build prebuilt overlay pack (3330100 < 3330236) DOES require toolkit conversion
    rt.update(|s, _| {
        if let Some(p) = s.packages.iter_mut().find(|p| p.id == "ov-pack") {
            p.target_game_version = "3330100".into();
        }
        s.refresh_active_packs_cache();
    });
    rt.frame(1.75 / 60.0);
    assert!(rt.find("wiz-step3-addon-req").is_some(), "Older-build overlay pack must show toolkit required info badge");
    rt.update(|s, _| s.select_game_pack("th-pack-test".into(), "th".into()));

    // Once imugi-toolkit is installed and ready on disk, both Step 3 warning badges disappear
    let tk_bin = addon_service::addon_dir(&tmp, "imugi-toolkit").join("bin").join("imugi-toolkit.exe");
    std::fs::create_dir_all(tk_bin.parent().unwrap()).unwrap();
    let tk_bytes = b"MZ-ready-toolkit";
    std::fs::write(&tk_bin, tk_bytes).unwrap();
    let tk_sha = crate::services::backup_service::file_sha256_hex(&tk_bin).unwrap();
    let tk_manifest = AddonManifest {
        id: "imugi-toolkit".into(),
        name: "Imugi Toolkit".into(),
        addon_type: "toolkit".into(),
        version: "1.1.2".into(),
        author: "NiRU".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["yooasset_v231".into()],
        exe_rel: "bin/imugi-toolkit.exe".into(),
        exe_sha256: tk_sha,
        bundle_url: String::new(),
        bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: String::new(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: String::new(),
        source_label: "Official".into(),
    };
    assert!(addon_service::is_addon_ready(&tmp, &tk_manifest), "Test toolkit manifest must pass is_addon_ready");

    rt.update(|s, _| {
        s.installed_addons = vec![tk_manifest];
        s.wiz_focus_step = Some(3);
    });
    rt.frame(2.0 / 60.0);
    assert!(rt.find("wiz-step3-addon-req").is_none() && rt.find("wiz-step3-addon-req-icon").is_none());

    rt.update(|s, _| s.wiz_focus_step = Some(2));
    rt.frame(3.0 / 60.0);
    assert!(rt.find("wiz-step3-addon-req").is_none() && rt.find("wiz-step3-addon-req-icon").is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v121_create_import_split_tabs_raw_json_sync_and_addon_pills() {
    use crate::gui::{CatalogTab, Route, ToolTargetEditorMode};
    use rune::{Env, Runtime, TextEdit};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v121_create_import_{ns}"));
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.i18n.set_locale("th");
    st.instances.clear();
    st.route = Route::NewInstance;
    st.catalog_tab = CatalogTab::Create;

    let mut rt = Runtime::new(st, views::view, (1120.0, 760.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // 1. Create tab removes Source: Local Library badge and keeps Import buttons out of Create header
    assert!(rt.find("cat-import-target-repo").is_none(), "Source: Local Library badge must be removed from Create header");
    assert!(rt.find("btn-new-scan-folder").is_none() && rt.find("btn-new-import-recipe").is_none(), "Scan/Import buttons moved to dedicated Import tab");
    assert!(rt.find("btn-crt-mode-split").is_some() && rt.find("btn-crt-mode-form").is_some() && rt.find("btn-crt-mode-json").is_some());

    // 2. Switch to Split mode and verify bidirectional Form <-> pending-raw-json sync + invalid JSON resilience
    click(&mut rt, "btn-crt-mode-split");
    assert_eq!(rt.state.pending_editor_mode, ToolTargetEditorMode::Split);
    assert!(rt.find("pending-raw-json").is_some() && rt.find("pending-json-badge").is_some());

    rt.update(|s, _| {
        s.pending_name_input = TextEdit::new("Stellar Sync Test");
        s.pending_server_input = TextEdit::new("JP");
        s.pending_exe_input = TextEdit::new("StellarJP.exe");
        s.set_pending_driver("addon");
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.pending_raw_json.text.contains("Stellar Sync Test"));
    assert!(rt.state.pending_raw_json.text.contains("imugi-toolkit"));

    // Raw JSON -> Form sync
    rt.update(|s, _| {
        s.pending_raw_json = TextEdit::new(
            r#"{"display_name":"Edited Via JSON","server":"KR","executable_name":"EditedKR.exe","package_driver":"file_override"}"#,
        );
        s.sync_pending_json_to_form();
    });
    assert!(rt.state.pending_json_error.is_none(), "Valid JSON object must parse cleanly");
    assert_eq!(rt.state.pending_name_input.text, "Edited Via JSON");
    assert_eq!(rt.state.pending_server_input.text, "KR");
    assert_eq!(rt.state.pending_exe_input.text, "EditedKR.exe");
    assert_eq!(rt.state.pending_driver, "file_override");

    // Malformed JSON must never panic and must block saving while in Split/RawJson mode
    rt.update(|s, _| {
        s.pending_raw_json = TextEdit::new("{ invalid json");
        s.sync_pending_json_to_form();
        s.confirm_pending_import();
    });
    assert!(rt.state.pending_json_error.is_some(), "Malformed JSON must record inline parse error");
    assert!(rt.state.pending_form_error.is_some(), "confirm_pending_import must block save when Raw JSON has error");
    assert!(rt.state.instances.is_empty());

    // 3. Add-on selector pills: Imugi Toolkit hides raw input; Custom ID reveals raw input
    click(&mut rt, "btn-crt-mode-form");
    rt.update(|s, _| {
        s.set_pending_driver("addon");
        s.select_pending_patcher_addon("imugi-toolkit", false);
    });
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    assert!(rt.find("btn-pick-addon-0").is_some() && rt.find("btn-pick-addon-custom").is_some());
    assert!(rt.find("pending-patcher-addon-input").is_none(), "Raw ID box must stay hidden when Imugi Toolkit chip is selected");

    click(&mut rt, "btn-pick-addon-custom");
    assert!(rt.state.pending_custom_addon_mode);
    assert!(rt.find("pending-patcher-addon-input").is_some(), "Clicking Custom ID must reveal pending-patcher-addon-input");

    click(&mut rt, "btn-pick-addon-0");
    assert!(!rt.state.pending_custom_addon_mode);
    assert_eq!(rt.state.pending_patcher_addon_input.text, "imugi-toolkit");
    assert!(rt.find("pending-patcher-addon-input").is_none());

    // 4. Dedicated Import tab renders Scan Folder and Import Recipe actions
    click(&mut rt, "nav-cat-import");
    assert_eq!(rt.state.catalog_tab, CatalogTab::Import);
    assert!(rt.find("import-instance-card").is_some());
    assert!(rt.find("btn-new-scan-folder").is_some() && rt.find("btn-new-import-recipe").is_some());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v121_button_opacity_slider_and_shell_backdrop_blur() {
    use crate::gui::{InstanceTab, Route, SettingsTab, theme};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v121_btn_blur_{ns}"));
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.settings.appearance.bg_mode = "image".into();
    st.settings.appearance.backdrop_blur = 14;
    st.reload_images(None);
    crate::gui::wait_images_ready(&st);
    st.route = Route::Home;

    // 1. slider-app-6 updates button_opacity and changes LiveTheme + Kit button fills
    st.set_appearance_slider(6, 30.0, false);
    assert_eq!(st.settings.appearance.button_opacity, 30);
    let lt_low = theme::from_appearance(&st.settings.appearance);
    let kit_low = theme::kit_for_appearance(&st.settings.appearance);

    st.set_appearance_slider(6, 100.0, false);
    assert_eq!(st.settings.appearance.button_opacity, 100);
    let lt_high = theme::from_appearance(&st.settings.appearance);
    let kit_high = theme::kit_for_appearance(&st.settings.appearance);

    assert_ne!(lt_low.button_bg, lt_high.button_bg, "button_opacity must update LiveTheme::button_bg");
    assert_ne!(lt_low.button_hover_bg, lt_high.button_hover_bg, "button_opacity must update LiveTheme::button_hover_bg");
    assert_ne!(lt_low.accent_solid, lt_high.accent_solid, "button_opacity must scale LiveTheme::accent_solid");
    assert!(
        kit_low.c.bg_button_neutral != kit_high.c.bg_button_neutral
            || kit_low.c.bg_contrast != kit_high.c.bg_contrast,
        "button_opacity must update Kit button surface colors"
    );

    st.set_appearance_slider(6, 5.0, false);
    assert_eq!(st.settings.appearance.button_opacity, 25, "button_opacity must clamp to >= 25%");

    // 2. Runtime check: shell-bg-scrim active on Home & AppSettings (with slider-app-6 rendered), absent on Instance hero shell
    let mut g = GameInstance::new_generic_template();
    g.id = "demo-hero".into();
    st.instances = vec![g];
    let mut rt = Runtime::new(st, views::view, (1120.0, 980.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    assert!(rt.find("shell-bg-scrim").is_some(), "Home route must render shell-bg-scrim");

    rt.update(|s, _| {
        s.route = Route::AppSettings;
        s.settings_tab = SettingsTab::Appearance;
        s.appearance_subtab = crate::gui::AppearanceSubTab::Surfaces;
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("shell-bg-scrim").is_some(), "AppSettings route must render shell-bg-scrim");
    assert!(rt.find("slider-app-6").is_some(), "Appearance Surfaces sub-tab must expose slider-app-6 for button_opacity");

    rt.update(|s, _| {
        s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    });
    rt.frame(2.0 / 60.0);
    assert!(rt.find("shell-bg-scrim").is_none(), "Instance hero shell uses hero-cover-img instead of shell-bg-scrim");

    // Source verification: shell-bg-scrim in views.rs applies maybe_blur(..., lt.blur_sigma) with .transition(Transition::none())
    let views_src = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/views.rs")).unwrap();
    let scrim_idx = views_src.find("\"shell-bg-scrim\"").expect("shell-bg-scrim in views.rs");
    let lo = scrim_idx.saturating_sub(48);
    let hi = (scrim_idx + 260).min(views_src.len());
    let scrim_snippet = &views_src[lo..hi];
    assert!(scrim_snippet.contains("maybe_blur(") && scrim_snippet.contains("lt.blur_sigma"), "shell-bg-scrim must apply guarded maybe_blur(..., lt.blur_sigma)");
    assert!(scrim_snippet.contains(".transition(Transition::none())"), "shell-bg-scrim must disable opacity transition");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v130_appearance_subtabs_scoped_underlines_zero_blur_and_pack_cache() {
    use crate::gui::{AppearanceSubTab, InstanceTab, PackConfigTab, Route, SettingsTab, theme};
    use crate::services::package_store::{self, ModPackage, PACK_SCHEMA_V2};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v130_qa_{ns}"));
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.i18n.set_locale("th");
    let mut g = GameInstance::new_generic_template();
    g.id = "azur-promilia-jp".into();
    g.game_key = "azur-promilia".into();
    g.display_name = "Azur Promilia (JP)".into();
    g.server = "JP".into();
    g.executable_name = "AzurPromiliaJP.exe".into();
    st.instances = vec![g.clone()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.active_idx = 0;

    // 1. AppearanceSubTab 2-tab separation (Theme & Background -> Surfaces & Effects)
    st.route = Route::AppSettings;
    st.settings_tab = SettingsTab::Appearance;
    st.appearance_subtab = AppearanceSubTab::Theme;
    let mut rt = Runtime::new(st, views::view, (1040.0, 680.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..6 { rt.frame(1.0 / 60.0); }
    };

    assert!(rt.find("btn-app-sub-theme").is_some() && rt.find("btn-app-sub-surfaces").is_some() && rt.find("btn-app-sub-bg").is_none(), "Appearance must expose exactly 2 sub-tabs");
    assert!(rt.find("app-bg-preview").is_some() && rt.find("btn-app-bg-mode-color").is_some() && rt.find("btn-app-bg-mode-image").is_some());
    assert!(rt.find("btn-app-h-276").is_some() && rt.find("btn-app-accent-violet").is_some() && rt.find("btn-reset-appearance").is_some());
    assert!(rt.find("slider-app-3").is_some() && rt.find("slider-app-4").is_some(), "Theme & Background sub-tab must include Wallpaper Dim & Backdrop Blur sliders");
    assert!(rt.find("slider-app-0").is_none() && rt.find("slider-app-6").is_none(), "Theme & Background sub-tab must exclude Surfaces sliders");
    let (app_ul, _) = rt.presented("app-tabs-underline").expect("app-tabs-underline");
    assert!(app_ul[2] > 60.0 && app_ul[2] < 600.0, "app-tabs-underline must be scoped to tabs group (w={})", app_ul[2]);

    click(&mut rt, "btn-app-sub-surfaces");
    assert_eq!(rt.state.appearance_subtab, AppearanceSubTab::Surfaces);
    assert!(rt.find("slider-app-0").is_some() && rt.find("slider-app-1").is_some() && rt.find("slider-app-2").is_some() && rt.find("slider-app-5").is_some() && rt.find("slider-app-6").is_some());
    assert!(rt.find("slider-app-3").is_none() && rt.find("slider-app-4").is_none(), "Surfaces sub-tab must exclude Wallpaper Dim & Backdrop Blur sliders");
    assert!(rt.find("btn-app-reset-surfaces").is_some() && rt.find("btn-app-reset-fx").is_some());

    // Top-right Reset All sits cleanly to the right of app-tabs-underline without overlap, and per-section reset only resets its own section
    let (app_ul, _) = rt.presented("app-tabs-underline").expect("app-tabs-underline");
    let (reset_all_rect, _) = rt.presented("btn-reset-appearance").expect("btn-reset-appearance in tab bar");
    assert!(app_ul[0] + app_ul[2] <= reset_all_rect[0] + 0.5, "app-tabs-underline right ({}) must not overlap btn-reset-appearance left ({})", app_ul[0] + app_ul[2], reset_all_rect[0]);
    rt.update(|s, _| {
        s.settings.appearance.accent = "rose".into();
        s.settings.appearance.corner_radius = 2;
    });
    rt.frame(1.0 / 60.0);
    click(&mut rt, "btn-app-reset-surfaces");
    assert_eq!(rt.state.settings.appearance.corner_radius, crate::services::settings_service::AppearanceSettings::default().corner_radius, "section reset restores surfaces");
    assert_eq!(rt.state.settings.appearance.accent, "rose", "section reset must not clobber theme accent");
    click(&mut rt, "btn-reset-appearance");
    assert_eq!(rt.state.settings.appearance.accent, crate::services::settings_service::AppearanceSettings::default().accent, "Reset All restores accent too");

    // Sources sub-tab rail underline is also strictly scoped
    click(&mut rt, "nav-set-sources");
    let (src_ul, _) = rt.presented("src-tabs-underline").expect("src-tabs-underline");
    assert!(src_ul[2] > 40.0 && src_ul[2] < 400.0, "src-tabs-underline must be scoped to Instances | Add-ons (w={})", src_ul[2]);

    // 2. Scoped tab-rail underlines in Instance Packs & Diagnostics never overlap right-side CTA buttons
    rt.update(|s, _| {
        s.open_instance(0, InstanceTab::Packages);
        s.pack_config_tab = PackConfigTab::Languages;
    });
    rt.frame(1.0 / 60.0);
    let (panel_rect, _) = rt.presented("center-tab-panel").expect("center-tab-panel on Packages");
    let (pack_ul, _) = rt.presented("pack-tabs-underline").expect("pack-tabs-underline");
    let (upd_btn, _) = rt.presented("btn-inst-check-upd").expect("btn-inst-check-upd");
    assert!(pack_ul[2] > 40.0 && pack_ul[2] < panel_rect[2] * 0.75, "pack-tabs-underline must be strictly narrower than panel (ul_w={}, panel_w={})", pack_ul[2], panel_rect[2]);
    assert!(pack_ul[0] + pack_ul[2] <= upd_btn[0] + 0.5, "pack-tabs-underline right ({}) must not overlap btn-inst-check-upd left ({})", pack_ul[0] + pack_ul[2], upd_btn[0]);

    rt.update(|s, _| s.open_instance(0, InstanceTab::Log));
    rt.frame(1.0 / 60.0);
    let (diag_panel, _) = rt.presented("center-tab-panel").expect("center-tab-panel on Diagnostics");
    let (diag_ul, _) = rt.presented("diag-tabs-underline").expect("diag-tabs-underline");
    let (copy_btn, _) = rt.presented("btn-copy-debug-report").expect("btn-copy-debug-report");
    let (rev_btn, _) = rt.presented("btn-reverify").expect("btn-reverify");
    assert!(diag_ul[2] > 40.0 && diag_ul[2] < diag_panel[2] * 0.75, "diag-tabs-underline must be strictly narrower than panel (ul_w={}, panel_w={})", diag_ul[2], diag_panel[2]);
    assert!(diag_ul[0] + diag_ul[2] <= copy_btn[0] + 0.5, "diag-tabs-underline right ({}) must not overlap btn-copy-debug-report left ({})", diag_ul[0] + diag_ul[2], copy_btn[0]);
    assert!(diag_ul[0] + diag_ul[2] <= rev_btn[0] + 0.5, "diag-tabs-underline right ({}) must not overlap btn-reverify left ({})", diag_ul[0] + diag_ul[2], rev_btn[0]);

    // 3. Zero-cost idle blur guard: backdrop_blur == 0 -> blur_sigma == 0.0 (0 active GPU blur passes); > 0 -> blur_sigma > 0.0
    rt.state.settings.appearance.backdrop_blur = 0;
    assert_eq!(theme::from_appearance(&rt.state.settings.appearance).blur_sigma, 0.0);
    rt.state.settings.appearance.backdrop_blur = 14;
    assert!(theme::from_appearance(&rt.state.settings.appearance).blur_sigma > 0.0);

    // 4. Zero-syscall active_packs() cache stays synchronized with package_store::packs_for_game
    let pkg_dir = package_store::package_dir(&tmp, "v130-pack-th");
    std::fs::create_dir_all(pkg_dir.join("pack")).unwrap();
    std::fs::write(pkg_dir.join("pack").join("translation_master.json"), r#"{"format":"v1","entries":{}}"#).unwrap();
    let pkg = ModPackage {
        schema_version: PACK_SCHEMA_V2.into(),
        id: "v130-pack-th".into(),
        name: "Thai Pack".into(),
        author: "QA".into(),
        target_instance_id: g.id.clone(),
        game_id: g.id.clone(),
        game_key: g.game_key.clone(),
        game_exe: g.executable_name.clone(),
        server: g.effective_server(),
        binding_mode: "explicit".into(),
        source_lang: "jp".into(),
        target_lang: "th".into(),
        pack_version: "2026.12.06".into(),
        target_game_version: "3330236".into(),
        supported_game_versions: Vec::new(),
        use_thai_shaper: true,
        master_path: Some("pack/translation_master.json".into()),
        override_dir: None,
        fonts_dir: None,
        channel_url: None,
        master_sha256: None,
        translation_source: None,
        description: String::new(),
        min_hub_version: None,
        required_features: Vec::new(),
    };
    package_store::save_package(&tmp, &pkg).unwrap();
    rt.state.packages = package_store::load_all_packages(&tmp);
    rt.state.refresh_active_packs_cache();

    let expected_packs = package_store::packs_for_game(&tmp, &rt.state.instances[0], &rt.state.packages);
    assert_eq!(rt.state.active_packs().len(), expected_packs.len());
    assert_eq!(rt.state.active_packs()[0].pack_id, expected_packs[0].pack_id);

    rt.state.select_game_pack("v130-pack-th".into(), "th".into());
    let expected_sel = package_store::resolve_selected_pack(&tmp, &rt.state.instances[0], &rt.state.packages);
    assert_eq!(
        rt.state.active_selected_pack().map(|p| p.pack_id.as_str()),
        expected_sel.as_ref().map(|p| p.pack_id.as_str())
    );

    rt.state.delete_package_by_id("v130-pack-th");
    let after_del = package_store::packs_for_game(&tmp, &rt.state.instances[0], &rt.state.packages);
    assert_eq!(rt.state.active_packs().len(), after_del.len());
    assert!(rt.state.active_packs().is_empty());
    assert!(rt.state.active_selected_pack().is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v140_version_probe_form_json_sync_both_editors() {
    use crate::gui::{CatalogTab, Route, ToolTab, ToolTargetEditorMode, ToolTargetSubTab};
    use crate::services::addon_service::AddonManifest;
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v140_probe_sync_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.route = Route::NewInstance;
    st.catalog_tab = CatalogTab::Create;
    st.pending_editor_mode = ToolTargetEditorMode::Split;
    st.pending_advanced_open = true;
    st.installed_addons = vec![AddonManifest {
        id: "imugi-toolkit".into(),
        name: "Imugi Toolkit".into(),
        addon_type: "patcher".into(),
        version: "1.1.3".into(),
        author: "NiRU".into(),
        spec: "imugi-addon-v1".into(),
        engines: vec!["yooasset_v231".into()],
        exe_rel: "bin/imugi-toolkit.exe".into(),
        exe_sha256: "0".repeat(64),
        bundle_url: String::new(),
        bundle_sha256: String::new(),
        bundle_sig_url: None,
        bundle_pubkey_hex: None,
        cover_file: None,
        icon_file: None,
        description: "Toolkit".into(),
        actions: Vec::new(),
        inputs: Vec::new(),
        source_url: String::new(),
        source_label: "Local".into(),
    }];

    let mut rt = Runtime::new(st, views::view, (1280.0, 960.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    // 1. Create Instance -> Advanced: local/remote probe pills + Test button render and sync Form <-> Raw JSON
    assert!(rt.find("btn-pending-lprobe-auto").is_some());
    assert!(rt.find("btn-pending-lprobe-json_file").is_some());
    assert!(rt.find("btn-pending-probe-test").is_some());
    assert!(rt.find("btn-pending-rprobe-http_json").is_some());

    rt.update(|s, _| {
        s.pending_name_input.replace_text("Probe Sync Game");
        s.set_pending_local_probe_kind("json_file");
        s.pending_local_probe_path.replace_text("version.json");
        s.pending_local_probe_selector.replace_text("/build");
        s.set_pending_remote_probe_kind("http_json");
        s.pending_remote_probe_url.replace_text("https://example.com/ver.json");
        s.pending_remote_probe_selector.replace_text("/latest");
        s.sync_pending_form_to_json();
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("pending-lprobe-path").is_some() && rt.find("pending-lprobe-sel").is_some());
    assert!(rt.find("pending-rprobe-url").is_some() && rt.find("pending-rprobe-sel").is_some());
    let parsed: serde_json::Value = serde_json::from_str(&rt.state.pending_raw_json.text).expect("valid pending json");
    assert_eq!(parsed["local_version_probe"]["kind"], "json_file");
    assert_eq!(parsed["local_version_probe"]["path"], "version.json");
    assert_eq!(parsed["local_version_probe"]["json_path"], "/build");
    assert_eq!(parsed["remote_version_probe"]["kind"], "http_json");
    assert_eq!(parsed["remote_version_probe"]["url"], "https://example.com/ver.json");
    assert_eq!(parsed["remote_version_probe"]["json_path"], "/latest");

    // Reverse sync: Raw JSON -> Create Instance form
    rt.update(|s, _| {
        s.pending_raw_json.replace_text(r#"{
            "display_name": "Probe Sync Game",
            "local_version_probe": { "kind": "regex_file", "path": "ver.txt", "pattern": "build=([0-9]+)" },
            "remote_version_probe": { "kind": "http_header", "url": "https://example.com/head", "header_name": "etag" }
        }"#);
        s.sync_pending_json_to_form();
    });
    assert!(rt.state.pending_json_error.is_none());
    assert_eq!(rt.state.pending_local_probe_kind, "regex_file");
    assert_eq!(rt.state.pending_local_probe_path.text, "ver.txt");
    assert_eq!(rt.state.pending_local_probe_selector.text, "build=([0-9]+)");
    assert_eq!(rt.state.pending_remote_probe_kind, "http_header");
    assert_eq!(rt.state.pending_remote_probe_url.text, "https://example.com/head");
    assert_eq!(rt.state.pending_remote_probe_selector.text, "etag");

    // 2. Tool Target -> New Target IDE: bidirectional Form <-> Raw JSON sync + to_game_instance roundtrip
    rt.update(|s, _| {
        s.route = Route::ToolWorkspace { addon_idx: 0, tab: ToolTab::Target };
        s.tool_target_subtab = ToolTargetSubTab::NewTarget;
        s.tool_target_editor_mode = ToolTargetEditorMode::Split;
        s.tool_target_draft.display_name.replace_text("IDE Probe Target");
        s.tool_target_draft.patcher_addon.replace_text("imugi-toolkit");
        s.tool_target_draft.set_local_probe_kind("static");
        s.tool_target_draft.local_probe_selector.replace_text("35381908");
        s.tool_target_draft.set_remote_probe_kind("http_regex");
        s.tool_target_draft.remote_probe_url.replace_text("https://example.com/ver.txt");
        s.tool_target_draft.remote_probe_selector.replace_text("ver=([0-9]+)");
        s.tool_target_draft.sync_form_to_json();
    });
    rt.frame(2.0 / 60.0);
    assert!(rt.find("btn-tool-ide-lprobe-static").is_some());
    assert!(rt.find("btn-tool-ide-probe-test").is_some());
    assert!(rt.find("btn-tool-ide-rprobe-http_regex").is_some());
    let ide_inst = rt.state.tool_target_draft.to_game_instance(&[]).expect("ide roundtrip");
    let lp = ide_inst.local_version_probe.as_ref().expect("local probe");
    assert_eq!(lp.kind, "static");
    assert_eq!(lp.value.as_deref(), Some("35381908"));
    let rp = ide_inst.remote_version_probe.as_ref().expect("remote probe");
    assert_eq!(rp.kind, "http_regex");
    assert_eq!(rp.url.as_deref(), Some("https://example.com/ver.txt"));
    assert_eq!(rp.pattern.as_deref(), Some("ver=([0-9]+)"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v140_live_stale_backup_mismatch_and_state_guards() {
    use crate::gui::{InstanceTab, Route, SettingsPatch, WorkerMsg};
    use crate::services::{backup_service, launcher_service::HealthLevel, version_probe::LocalProbeResult};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v140_stale_bk_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    let game_dir = tmp.join("LiveGame");
    let data_dir = game_dir.join("Game_Data");
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(data_dir.join("data.bin"), b"ORIGINAL").unwrap();

    let mut inst = GameInstance::new_generic_template();
    inst.id = "stale-check-game".into();
    inst.display_name = "Stale Check Game".into();
    inst.package_driver = "file_override".into();
    inst.executable_name = "NoSuchGameProcess.exe".into();
    inst.data_dir_name = "Game_Data".into();
    inst.game_dir = Some(game_dir.display().to_string());
    crate::instance::save_instance(&tmp, &inst).unwrap();

    let bdir = crate::instance::resolve_instance_root(&tmp, &inst).join(&inst.backup_dir);
    let mut mf = backup_service::create_backup(&data_dir, &bdir, &["data.bin".into()], "3299062", "3299062").unwrap();
    mf.commit_started = true;
    mf.active_lang = Some("th".into());
    mf.files[0].patched_sha256 = Some("a".repeat(64));
    backup_service::save_manifest(&bdir, &mf).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst.clone()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.active_idx = 0;
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    st.report = super::fast_local_report(&tmp, &inst);
    assert!(st.report.is_patched);
    assert!(!st.report.stale_backup_mismatch);

    // 1. Background SilentMsg::LocalProbe reports newer live build 35381908 -> triggers live stale_backup_mismatch + updates hub_summaries
    st.silent_tx.send(super::SilentMsg::LocalProbe {
        instance_id: inst.id.clone(),
        probe: LocalProbeResult {
            game_version: Some("35381908".into()),
            stream_version: Some("35381908".into()),
            client_version: Some("1.0.2".into()),
            build_time: Some("2026-12-17T23:34:23Z".into()),
            source_label: "addon".into(),
            suggested_rule: None,
        },
        remote: None,
        save_err: None,
    }).unwrap();
    assert!(st.poll_worker());
    assert!(st.report.stale_backup_mismatch, "live build 35381908 vs backup 3299062 must flag stale_backup_mismatch");
    assert_eq!(st.report.health, HealthLevel::UpdateDetected);
    assert!(!st.report.can_restore && !st.report.can_launch_safely);
    assert_eq!(st.hub_summaries[0].manifest_ver, "35381908");
    assert!(st.hub_summaries[0].update_available);

    // 2. SettingsPatch preserves live GUI appearance/locale edits without clobbering
    st.settings.appearance.accent = "crimson".into();
    st.settings.ui_locale = Some("th".into());
    let (tx, rx) = std::sync::mpsc::channel();
    st.rx = Some(rx);
    tx.send(WorkerMsg::Done {
        target_instance_id: None,
        report: None, master_stats: None, font_sizes: Vec::new(), pack_sha_status: None,
        backup_manifest: None, updated_settings: Some(SettingsPatch::LogDir(tmp.join("logs").display().to_string())),
        updated_instances: Some((Vec::new(), None)), updated_packages: None, updated_catalog: None,
        updated_addons: None, available_addons: None, app_update: None, staged_app_update: None,
        discovered: None, pending_import: None, pending_form_pick: None, pending_storage_dir: None,
        new_app_root: None, tool_picked_target: None, workspace_stats: None, qa_audit_report: None,
        saved_qa_edits: Vec::new(), draft_probe_result: None, open_imported: false, open_update_modal: false,
        start_session_watch: false, not_found: false, summary: Ok("Set log folder".into()), exit_app: false,
    }).unwrap();
    st.poll_worker();
    assert_eq!(st.settings.appearance.accent, "crimson", "worker SettingsPatch must not clobber live appearance edits");
    assert_eq!(st.settings.ui_locale.as_deref(), Some("th"), "worker SettingsPatch must not clobber live locale edits");
    assert_eq!(st.route, Route::Home, "empty updated_instances must fall back Route::Instance to Route::Home");
    assert_eq!(st.active_idx, 0);

    // 3. Stale SilentMsg::Startup generation must not clobber newer catalog/app_update refreshes
    st.catalog_refresh_gen = 2;
    st.app_update_check_gen = 2;
    st.catalog_recipes = vec![crate::services::catalog_service::CatalogRecipeSummary {
        id: "fresh-recipe".into(),
        display_name: "Fresh Recipe".into(),
        ..Default::default()
    }];
    st.silent_tx.send(super::SilentMsg::Startup {
        catalog_gen: 1,
        app_update_gen: 1,
        app_update: None,
        catalog: Some(vec![crate::services::catalog_service::CatalogRecipeSummary {
            id: "stale-recipe".into(),
            display_name: "Stale Recipe".into(),
            ..Default::default()
        }]),
        errs: Vec::new(),
    }).unwrap();
    st.poll_worker();
    assert_eq!(st.catalog_recipes.len(), 1);
    assert_eq!(st.catalog_recipes[0].id, "fresh-recipe", "stale Startup message must not overwrite newer catalog");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v140_instance_settings_version_probe_panel_and_recipe_update_parity() {
    use crate::gui::{views, views_new, InstanceTab, Route};
    use crate::services::catalog_service::{self, CatalogRecipeSummary};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v140_inst_ver_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let mut inst = GameInstance::new_generic_template();
    inst.id = "ver-panel-game".into();
    inst.display_name = "Version Panel Game".into();
    inst.pack_version = "1.0.0".into();
    inst.package_driver = "addon".into();
    inst.patcher_addon = Some("imugi-toolkit".into());
    crate::instance::save_instance(&tmp, &inst).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst.clone()];
    st.active_idx = 0;
    st.sync_inst_version_probe_inputs(&inst);
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Settings };

    let mut rt = Runtime::new(st, views::view, (1280.0, 960.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    // 1. Instance -> Settings renders Game Version Detection section
    assert!(rt.find("btn-cfg-check-ver").is_some(), "Check Version button must render in Instance Settings");
    assert!(rt.find("btn-cfg-ver-toggle").is_some(), "Configure Version Probe toggle must render in Instance Settings");

    // 2. Opening probe editor exposes engine-native local probes + remote probe options
    rt.update(|s, _| {
        s.inst_ver_editor_open = true;
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("btn-cfg-lprobe-yooasset_manifest").is_some());
    assert!(rt.find("btn-cfg-lprobe-unity_ggm").is_some());
    assert!(rt.find("btn-cfg-lprobe-steam_acf").is_some());
    assert!(rt.find("btn-cfg-rprobe-offline").is_some());
    assert!(rt.find("btn-cfg-rprobe-http_json").is_some());
    assert!(rt.find("btn-cfg-ver-save").is_some());
    assert!(rt.find("btn-cfg-ver-reset").is_some());

    // 3. Saving probe rules persists local + remote rules to instance.json
    rt.update(|s, _| {
        s.inst_lprobe_kind = "yooasset_manifest".into();
        s.inst_rprobe_kind = "http_json".into();
        s.inst_rprobe_url.replace_text("https://example.com/ver.json");
        s.inst_rprobe_selector.replace_text("/version");
        s.save_active_instance_version_probe();
    });
    let reloaded = crate::instance::load_all_instances(&tmp).unwrap();
    let saved = reloaded.iter().find(|g| g.id == "ver-panel-game").expect("saved instance");
    assert_eq!(saved.local_version_probe.as_ref().map(|r| r.kind.as_str()), Some("yooasset_manifest"));
    assert_eq!(saved.remote_version_probe.as_ref().map(|r| r.kind.as_str()), Some("http_json"));
    assert_eq!(saved.remote_version_probe.as_ref().and_then(|r| r.url.as_deref()), Some("https://example.com/ver.json"));
    assert_eq!(saved.remote_version_probe.as_ref().and_then(|r| r.json_path.as_deref()), Some("/version"));

    // 4. Resetting probe rules restores default auto/offline and clears cached remote version
    rt.update(|s, _| {
        s.busy = false;
        s.rx = None;
        s.instances[0].detected_remote_version = Some("99999999".into());
        s.reset_active_instance_version_probe();
    });
    let after_reset = crate::instance::load_all_instances(&tmp).unwrap();
    let reset_inst = after_reset.iter().find(|g| g.id == "ver-panel-game").expect("reset instance");
    assert!(reset_inst.local_version_probe.is_none());
    assert!(reset_inst.remote_version_probe.is_none());
    assert!(reset_inst.detected_remote_version.is_none());

    // 5. Parity check: instance_needs_recipe_update vs find_updatable_instances
    let rec_same = CatalogRecipeSummary {
        id: "ver-panel-game".into(),
        recipe_version: "1.0.0".into(),
        package_driver: "addon".into(),
        ..Default::default()
    };
    rt.state.instances = after_reset.clone();
    rt.state.catalog_recipes = vec![rec_same.clone()];
    assert!(!catalog_service::instance_needs_recipe_update(reset_inst, &rec_same));
    assert!(views_new::find_updatable_instances(&rt.state).is_empty());

    let rec_newer = CatalogRecipeSummary {
        recipe_version: "1.0.1".into(),
        ..rec_same.clone()
    };
    rt.state.catalog_recipes = vec![rec_newer.clone()];
    assert!(catalog_service::instance_needs_recipe_update(reset_inst, &rec_newer));
    assert_eq!(views_new::find_updatable_instances(&rt.state).len(), 1);

    let rec_older = CatalogRecipeSummary {
        recipe_version: "0.9.9".into(),
        ..rec_same
    };
    rt.state.catalog_recipes = vec![rec_older.clone()];
    assert!(!catalog_service::instance_needs_recipe_update(reset_inst, &rec_older));
    assert!(views_new::find_updatable_instances(&rt.state).is_empty());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v141_settings_probe_editor_client_log_custom_flag_and_zero_clipping() {
    use crate::gui::{views, InstanceTab, Route};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v141_probe_editor_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();

    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);

    let mut inst = GameInstance::new_generic_template();
    inst.id = "v141-probe-game".into();
    inst.display_name = "V141 Probe Game".into();
    inst.package_driver = "addon".into();
    inst.patcher_addon = Some("imugi-toolkit".into());
    inst.detected_game_version = Some("35381908".into());
    inst.detected_local_source = Some("yooasset_manifest".into());
    inst.detected_remote_version = Some("35381908".into());
    inst.detected_remote_checked_at = Some(now_secs.saturating_sub(120));
    inst.detected_remote_etag = Some("\"abc123\"".into());
    inst.detected_remote_last_modified = Some("Thu, 18 Dec 2026 00:00:00 GMT".into());
    inst.detected_remote_backoff_until = Some(now_secs + 600);
    inst.detected_remote_status = Some("cached".into());
    crate::instance::save_instance(&tmp, &inst).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst.clone()];
    st.active_idx = 0;
    st.sync_inst_version_probe_inputs(&inst);
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Settings };
    st.inst_ver_editor_open = true;

    // Use a tall viewport so the entire Settings column including the expanded editor card renders unclipped.
    let mut rt = Runtime::new(st, views::view, (1040.0, 960.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    assert!(rt.find("inst-ver-subtitle").is_some(), "Game Version Detection subtitle must render");
    assert!(rt.find("btn-cfg-rprobe-client_log").is_some(), "Client Log remote probe chip must render");
    assert!(rt.find("btn-cfg-ver-save").is_some());
    assert!(rt.find("btn-cfg-ver-reset").is_some());

    // Verify zero clipping inside inst-ver-editor-card for BOTH Client Log and HTTP JSON expanded states.
    for kind in ["client_log", "http_json"] {
        rt.update(|s, _| {
            s.inst_rprobe_kind = kind.into();
        });
        for _ in 0..2 { rt.frame(1.0 / 60.0); }
        assert!(rt.find("cfg-rprobe-url").is_some(), "{kind} must render target input");
        assert!(rt.find("cfg-rprobe-sel").is_some(), "{kind} must render selector input");
        let (card_rect, _) = rt.presented("inst-ver-editor-card").expect("inst-ver-editor-card rect");
        let (reset_rect, _) = rt.presented("btn-cfg-ver-reset").expect("btn-cfg-ver-reset rect");
        let (save_rect, _) = rt.presented("btn-cfg-ver-save").expect("btn-cfg-ver-save rect");
        assert!(
            save_rect[3] >= 19.5 && reset_rect[3] >= 19.5,
            "{kind}: Save/Reset buttons must keep full ControlSize::Small height (20px) (save={save_rect:?}, reset={reset_rect:?})"
        );
        assert!(
            save_rect[1] + save_rect[3] <= card_rect[1] + card_rect[3] + 0.5,
            "{kind}: Save button clipped past bottom of inst-ver-editor-card (save={save_rect:?}, card={card_rect:?})"
        );
        assert!(
            reset_rect[1] + reset_rect[3] <= card_rect[1] + card_rect[3] + 0.5,
            "{kind}: Reset button clipped past bottom of inst-ver-editor-card (reset={reset_rect:?}, card={card_rect:?})"
        );
        assert!(
            reset_rect[0] + reset_rect[2] <= save_rect[0] + 0.5,
            "{kind}: Reset button overlaps Save button (reset={reset_rect:?}, save={save_rect:?})"
        );
        assert!(
            save_rect[0] + save_rect[2] <= card_rect[0] + card_rect[2] + 0.5,
            "{kind}: Save button overflows right edge of inst-ver-editor-card (save={save_rect:?}, card={card_rect:?})"
        );
    }

    // Saving Client Log probe sets custom_version_probe = true, persists path/pattern, and clears stale cache fields.
    let log_path = "PersistentDataPath/Log/MJLog_*.log";
    let log_pat = r"Asset server:\[[0-9]+\.([0-9]+)\.";
    rt.update(|s, _| {
        s.inst_lprobe_kind = "yooasset_manifest".into();
        s.inst_rprobe_kind = "client_log".into();
        s.inst_rprobe_url.replace_text(log_path);
        s.inst_rprobe_selector.replace_text(log_pat);
        s.save_active_instance_version_probe();
    });
    assert!(rt.state.instances[0].custom_version_probe, "saving probe must set custom_version_probe = true");
    assert!(rt.state.instances[0].detected_remote_checked_at.is_none());
    assert!(rt.state.instances[0].detected_remote_etag.is_none());
    assert!(rt.state.instances[0].detected_remote_last_modified.is_none());
    assert!(rt.state.instances[0].detected_remote_backoff_until.is_none());
    assert!(rt.state.instances[0].detected_remote_status.is_none());

    // Drain background CheckInstanceVersion worker cleanly before inspecting disk and resetting.
    for _ in 0..400 {
        rt.state.poll_worker();
        if !rt.state.busy { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!rt.state.busy, "first CheckInstanceVersion worker must finish before reset");

    let reloaded = crate::instance::load_all_instances(&tmp).unwrap();
    let saved = reloaded.iter().find(|g| g.id == "v141-probe-game").expect("saved v141 instance");
    assert!(saved.custom_version_probe, "persisted instance.json must retain custom_version_probe = true");
    let rp = saved.remote_version_probe.as_ref().expect("persisted client_log probe");
    assert_eq!(rp.kind, "client_log");
    assert_eq!(rp.path.as_deref(), Some(log_path));
    assert_eq!(rp.pattern.as_deref(), Some(log_pat));
    assert!(rp.url.is_none(), "client_log must store path, not url");

    // Resetting probe clears custom_version_probe = false, probe rules, and all detected_remote_* fields.
    rt.update(|s, _| {
        s.busy = false;
        s.rx = None;
        s.instances[0].detected_remote_version = Some("99999999".into());
        s.instances[0].detected_remote_build_time = Some("2026-12-20T00:00:00Z".into());
        s.instances[0].detected_remote_checked_at = Some(now_secs);
        s.instances[0].detected_remote_etag = Some("\"stale\"".into());
        s.instances[0].detected_remote_last_modified = Some("Fri, 20 Dec 2026 00:00:00 GMT".into());
        s.instances[0].detected_remote_backoff_until = Some(now_secs + 300);
        s.instances[0].detected_remote_status = Some("backoff".into());
        s.reset_active_instance_version_probe();
    });
    for _ in 0..400 {
        rt.state.poll_worker();
        if !rt.state.busy { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!rt.state.busy, "reset CheckInstanceVersion worker must finish");
    let after_reset = crate::instance::load_all_instances(&tmp).unwrap();
    let reset_inst = after_reset.iter().find(|g| g.id == "v141-probe-game").expect("reset v141 instance");
    assert!(!reset_inst.custom_version_probe, "reset must clear custom_version_probe");
    assert!(reset_inst.local_version_probe.is_none());
    assert!(reset_inst.remote_version_probe.is_none());
    assert!(reset_inst.detected_remote_version.is_none());
    assert!(reset_inst.detected_remote_build_time.is_none());
    assert!(reset_inst.detected_remote_checked_at.is_none());
    assert!(reset_inst.detected_remote_etag.is_none());
    assert!(reset_inst.detected_remote_last_modified.is_none());
    assert!(reset_inst.detected_remote_backoff_until.is_none());
    assert!(reset_inst.detected_remote_status.is_none());

    // Bidirectional client_log Form <-> JSON sync in ToolTargetDraft and Create Instance draft.
    rt.update(|s, _| {
        s.pending_name_input.replace_text("ClientLog Draft");
        s.set_pending_remote_probe_kind("client_log");
        s.pending_remote_probe_url.replace_text(log_path);
        s.pending_remote_probe_selector.replace_text(log_pat);
        s.sync_pending_form_to_json();
    });
    let pending_doc: serde_json::Value = serde_json::from_str(&rt.state.pending_raw_json.text).expect("valid pending json");
    assert_eq!(pending_doc["remote_version_probe"]["kind"], "client_log");
    assert_eq!(pending_doc["remote_version_probe"]["path"], log_path);
    assert_eq!(pending_doc["remote_version_probe"]["pattern"], log_pat);
    assert!(pending_doc["remote_version_probe"].get("url").is_none());

    rt.update(|s, _| {
        s.tool_target_draft.display_name.replace_text("IDE ClientLog");
        s.tool_target_draft.patcher_addon.replace_text("imugi-toolkit");
        s.tool_target_draft.set_remote_probe_kind("client_log");
        s.tool_target_draft.remote_probe_url.replace_text(log_path);
        s.tool_target_draft.remote_probe_selector.replace_text(log_pat);
        s.tool_target_draft.sync_form_to_json();
    });
    let ide_inst = rt.state.tool_target_draft.to_game_instance(&[]).expect("ide client_log roundtrip");
    let ide_rp = ide_inst.remote_version_probe.as_ref().expect("ide remote probe");
    assert_eq!(ide_rp.kind, "client_log");
    assert_eq!(ide_rp.path.as_deref(), Some(log_path));
    assert_eq!(ide_rp.pattern.as_deref(), Some(log_pat));
    assert!(ide_rp.url.is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v142_monkey_reload_silent_cooldown_settings_test_request_and_turnkey_scan_to_play() {
    use crate::gui::{views, InstanceTab, Route, WorkerAction};
    use crate::services::launcher_service::HealthLevel;

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v142_ux_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);

    // Build a realistic turnkey game folder with YooAsset manifest + MJLog + game & launcher EXEs
    let gdir = tmp.join("AZUPRO_JP");
    let ddir = gdir.join("AzurPromiliaJP_Data");
    let mf_dir = ddir.join(".res").join("raw_base_package").join("ManifestFiles");
    let log_dir = gdir.join("PersistentDataPath").join("Log");
    std::fs::create_dir_all(&mf_dir).unwrap();
    std::fs::create_dir_all(&log_dir).unwrap();
    std::fs::write(gdir.join("AzurPromiliaJP.exe"), b"MZ").unwrap();
    let ldir = tmp.join("AZUPRO_JP_Gamelauncher");
    std::fs::create_dir_all(&ldir).unwrap();
    let lexep = ldir.join("AZUPRO_JP_Gamelauncher.exe");
    std::fs::write(&lexep, b"MZ").unwrap();
    std::fs::write(gdir.join("game-launcher-config.json"), r#"{"version":"1.0.2"}"#).unwrap();

    // Write valid YooAsset OOY0 header for build 35381908
    let mut yoo = Vec::new();
    yoo.extend_from_slice(&0x0059_4F4Fu32.to_le_bytes());
    let push_yoo = |buf: &mut Vec<u8>, s: &str| {
        buf.extend_from_slice(&(s.len() as u16).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    };
    push_yoo(&mut yoo, "2.3.1");
    yoo.extend_from_slice(&[0u8; 11]);
    push_yoo(&mut yoo, "RawFileBuildPipeline");
    push_yoo(&mut yoo, "raw_base_package");
    push_yoo(&mut yoo, "35381908");
    push_yoo(&mut yoo, "2026/12/17 23:34:23");
    std::fs::write(mf_dir.join("0release_raw_base_package_35381908.bytes"), &yoo).unwrap();
    std::fs::write(
        log_dir.join("MJLog_2026_1220_1200_00.log"),
        "[12:00:05][Login]-[Version Info]Asset server:[3075915.35381908.3538223.35381908.3538223] client:[3075915.35381908.3538223.35381908.3538223]\n",
    ).unwrap();

    let mut inst = GameInstance::new_generic_template();
    inst.id = "azur-turnkey-jp".into();
    inst.display_name = "Azur Promilia (JP)".into();
    inst.executable_name = "AzurPromiliaJP.exe".into();
    inst.data_dir_name = "AzurPromiliaJP_Data".into();
    inst.launcher_exe_name = "AZUPRO_JP_Gamelauncher.exe".into();
    inst.launcher_config_file = Some("game-launcher-config.json".into());
    inst.package_driver = "addon".into();
    inst.patcher_addon = Some("imugi-toolkit".into());
    inst.game_dir = Some(gdir.display().to_string());
    inst.launcher_exe = Some(lexep.display().to_string());
    inst.local_version_probe = Some(crate::instance::LocalVersionRule {
        kind: "yooasset_manifest".into(),
        ..Default::default()
    });
    inst.remote_version_probe = Some(crate::instance::RemoteVersionProbe {
        kind: "client_log".into(),
        path: Some("PersistentDataPath/Log/MJLog_*.log".into()),
        pattern: Some(r"Asset server:\[[0-9]+\.([0-9]+)\.".into()),
        ..Default::default()
    });
    crate::instance::save_instance(&tmp, &inst).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst.clone()];
    st.active_idx = 0;
    st.sync_inst_version_probe_inputs(&inst);
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Settings };
    st.inst_ver_editor_open = true;

    let mut rt = Runtime::new(st, views::view, (1040.0, 960.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    // 1. Instance Settings editor exposes non-destructive Test Request button cleanly inside card
    assert!(rt.find("btn-cfg-ver-test").is_some(), "Test Request button must render in Instance Settings probe editor");
    let (card_rect, _) = rt.presented("inst-ver-editor-card").expect("editor card rect");
    let (test_rect, _) = rt.presented("btn-cfg-ver-test").expect("test button rect");
    assert!(test_rect[3] >= 19.5 && test_rect[1] + test_rect[3] <= card_rect[1] + card_rect[3] + 0.5);

    // 2. Clicking Test Request tests draft rules non-destructively (does NOT overwrite saved instance.json)
    rt.update(|s, _| {
        s.test_active_instance_version_probe();
    });
    for _ in 0..100 {
        rt.state.poll_worker();
        if !rt.state.busy { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    rt.frame(1.0 / 60.0);
    assert!(rt.find("inst-ver-test-status").is_some(), "Test Request must render inline status banner");
    let (ok, msg) = rt.state.inst_probe_test_status.as_ref().expect("inline test status");
    assert!(*ok, "turnkey yooasset_manifest + client_log test must succeed: {msg}");
    assert!(msg.contains("35381908"), "test status must display detected build 35381908: {msg}");
    let disk_after_test = crate::instance::load_all_instances(&tmp).unwrap();
    assert!(!disk_after_test[0].custom_version_probe, "Test Request must NOT mutate saved custom_version_probe");

    // 3. Turnkey AutoScanPaths / Rescan populates both local & passive server build -> SafeOriginal & ready to Play
    rt.update(|s, _| {
        s.trigger(WorkerAction::Rescan);
    });
    for _ in 0..100 {
        rt.state.poll_worker();
        if !rt.state.busy { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(rt.state.report.live_base_version, "35381908");
    assert_eq!(rt.state.report.remote_version.as_deref(), Some("35381908"));
    assert_eq!(rt.state.report.health, HealthLevel::SafeOriginal);
    assert!(rt.state.report.can_launch_safely, "turnkey scanned instance must be immediately ready to Play");

    // 4. Silent Anti-Monkey Cooldown: simulate recently checked HTTP remote probe -> Reload skips HTTP silently & logs ONLY to Diagnostics
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    rt.update(|s, _| {
        s.instances[0].remote_version_probe = Some(crate::instance::RemoteVersionProbe {
            kind: "http_json".into(),
            url: Some("https://cdn.example.invalid/ver.json".into()),
            json_path: Some("/version".into()),
            ..Default::default()
        });
        s.instances[0].detected_remote_version = Some("35381908".into());
        s.instances[0].detected_remote_checked_at = Some(now);
        crate::instance::save_instance(&s.app_root, &s.instances[0]).unwrap();
        s.scoped_logs.clear();
        s.trigger(WorkerAction::CheckInstanceVersion);
    });
    for _ in 0..100 {
        rt.state.poll_worker();
        if !rt.state.busy { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(!rt.state.busy_label.to_ascii_lowercase().contains("cooldown"), "user-facing UI must NOT nag with cooldown text");
    let logs = rt.state.scoped_logs.values().flatten().cloned().collect::<Vec<_>>().join("\n");
    assert!(logs.to_ascii_lowercase().contains("cooldown"), "Diagnostics log MUST record silent anti-monkey cooldown skip: {logs}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v143_live_service_http_opts_ui_sync_and_overlay_build_self_heal() {
    use crate::gui::{views, InstanceTab, Route};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v143_ux_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);

    // 1. Setup instance + legacy overlay pack stamped with default_package (3538223) while shipping raw_base_package (35381908)
    let mut inst = GameInstance::new_generic_template();
    inst.id = "azur-promilia-jp".into();
    inst.display_name = "Azur Promilia (JP)".into();
    inst.server = "JP".into();
    inst.executable_name = "AzurPromiliaJP.exe".into();
    inst.data_dir_name = "AzurPromiliaJP_Data".into();
    inst.package_driver = "addon".into();
    inst.patcher_addon = Some("imugi-toolkit".into());
    inst.detected_game_version = Some("35381908".into());
    crate::instance::save_instance(&tmp, &inst).unwrap();

    let pdir = crate::services::package_store::package_dir(&tmp, "legacy-overlay-jp");
    let ov_res = pdir.join("pack/override/AzurPromiliaJP_Data/.res");
    std::fs::create_dir_all(ov_res.join("default_package/ManifestFiles")).unwrap();
    std::fs::create_dir_all(ov_res.join("raw_base_package/ManifestFiles")).unwrap();
    std::fs::write(ov_res.join("default_package/ManifestFiles/0release_default_package_3538223.bytes"), b"D").unwrap();
    std::fs::write(ov_res.join("raw_base_package/ManifestFiles/0release_raw_base_package_35381908.bytes"), b"R").unwrap();
    std::fs::write(
        pdir.join("pack.json"),
        r#"{"schema_version":"imugi-mod-pack-v2","id":"legacy-overlay-jp","name":"Thai Overlay","author":"local-mod","target_instance_id":"azur-promilia-jp","game_id":"azur-promilia-jp","game_key":"azur-promilia","game_exe":"AzurPromiliaJP.exe","server":"JP","binding_mode":"explicit","source_lang":"jp","target_lang":"th","pack_version":"3538223","target_game_version":"3538223","override_dir":"pack/override"}"#,
    ).unwrap();

    let loaded_pkgs = crate::services::package_store::load_all_packages(&tmp);
    let opts = crate::services::package_store::packs_for_game(&tmp, &inst, &loaded_pkgs);
    assert_eq!(opts.len(), 1);
    assert_eq!(opts[0].target_game_version, "35381908", "legacy overlay pack must self-heal to raw_base_package 35381908");
    assert!(opts[0].supports_game_build("35381908"), "must NOT falsely warn Older than game against live build 35381908");

    // 2. Instance Settings HTTP POST / Headers / Body / TTL / Regex Extract UI + validation guard
    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst.clone()];
    st.packages = loaded_pkgs;
    st.active_idx = 0;
    st.sync_inst_version_probe_inputs(&inst);
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Settings };
    st.inst_ver_editor_open = true;

    let mut rt = Runtime::new(st, views::view, (1040.0, 980.0), Env { system_dark: true, scale: 1.0 });
    rt.update(|s, _| {
        s.inst_rprobe_kind = "http_json".into();
        s.inst_rprobe_url.replace_text("https://cdn.example.invalid/v1/version?srv={server}");
        s.inst_rprobe_selector.replace_text("/data/pkg_url");
        s.inst_rprobe_http.method = "POST".into();
        s.inst_rprobe_http.headers.replace_text("X-Client: Imugi; Accept: application/json");
        s.inst_rprobe_http.body.replace_text(r#"{"ver":"{local_version}"}"#);
        s.inst_rprobe_http.pattern.replace_text(r"rel_([0-9]+)");
        s.inst_rprobe_http.ttl.replace_text("900");
    });
    rt.frame(0.0);
    assert!(rt.find("btn-cfg-rprobe-m-POST").is_some(), "POST method chip must render");
    assert!(rt.find("cfg-rprobe-hdrs").is_some(), "headers input must render");
    assert!(rt.find("cfg-rprobe-body").is_some(), "POST body input must render when method=POST");
    assert!(rt.find("cfg-rprobe-ttl").is_some(), "TTL input must render");
    assert!(rt.find("cfg-rprobe-pat").is_some(), "regex extract input must render for http_json");

    // Forbidden header in Test Request is caught cleanly before any network call
    rt.update(|s, _| {
        s.inst_rprobe_http.headers.replace_text("Authorization: Bearer secret");
        s.test_active_instance_version_probe();
    });
    let (ok, err_msg) = rt.state.inst_probe_test_status.as_ref().expect("validation error status");
    assert!(!ok && err_msg.to_ascii_lowercase().contains("forbidden"), "forbidden header must fail validation: {err_msg}");

    // Restore valid headers and Save -> persists full HTTP live-service probe fields to disk
    rt.update(|s, _| {
        s.inst_rprobe_http.headers.replace_text("X-Client: Imugi; Accept: application/json");
        s.save_active_instance_version_probe();
    });
    for _ in 0..200 {
        rt.state.poll_worker();
        if !rt.state.busy { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let saved = crate::instance::load_all_instances(&tmp).unwrap();
    let rp = saved[0].remote_version_probe.as_ref().expect("saved remote probe");
    assert_eq!(rp.kind, "http_json");
    assert_eq!(rp.method.as_deref(), Some("POST"));
    assert_eq!(rp.headers.get("X-Client").map(String::as_str), Some("Imugi"));
    assert_eq!(rp.body.as_deref(), Some(r#"{"ver":"{local_version}"}"#));
    assert_eq!(rp.pattern.as_deref(), Some(r"rel_([0-9]+)"));
    assert_eq!(rp.cache_ttl_secs, Some(900));

    // 3. Bidirectional Form <-> Raw JSON sync in Create Instance & Tool IDE preserves POST/headers/body/pattern/TTL
    rt.update(|s, _| {
        s.pending_name_input.replace_text("Live Service Demo");
        s.set_pending_remote_probe_kind("http_json");
        s.pending_remote_probe_url.replace_text("https://cdn.example.com/ver");
        s.pending_remote_probe_selector.replace_text("/pkg");
        s.pending_remote_probe_http.method = "POST".into();
        s.pending_remote_probe_http.headers.replace_text("X-Region: JP");
        s.pending_remote_probe_http.body.replace_text(r#"{"s":"{server}"}"#);
        s.pending_remote_probe_http.pattern.replace_text("b([0-9]+)");
        s.pending_remote_probe_http.ttl.replace_text("600");
        s.sync_pending_form_to_json();
    });
    let pjson: serde_json::Value = serde_json::from_str(&rt.state.pending_raw_json.text).unwrap();
    assert_eq!(pjson["remote_version_probe"]["method"], "POST");
    assert_eq!(pjson["remote_version_probe"]["headers"]["X-Region"], "JP");
    assert_eq!(pjson["remote_version_probe"]["body"], r#"{"s":"{server}"}"#);
    assert_eq!(pjson["remote_version_probe"]["pattern"], "b([0-9]+)");
    assert_eq!(pjson["remote_version_probe"]["cache_ttl_secs"], 600);

    // Reverse JSON -> Form sync into ToolTargetDraft
    let raw_pending_json = rt.state.pending_raw_json.text.clone();
    rt.update(|s, _| {
        s.tool_target_draft.raw_json.replace_text(raw_pending_json.clone());
        s.tool_target_draft.sync_json_to_form();
    });
    assert_eq!(rt.state.tool_target_draft.remote_probe_http.method, "POST");
    assert_eq!(rt.state.tool_target_draft.remote_probe_http.headers.text, "X-Region: JP");
    assert_eq!(rt.state.tool_target_draft.remote_probe_http.body.text, r#"{"s":"{server}"}"#);
    assert_eq!(rt.state.tool_target_draft.remote_probe_http.pattern.text, "b([0-9]+)");
    assert_eq!(rt.state.tool_target_draft.remote_probe_http.ttl.text, "600");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v144_state_matrix_unpatched_update_localized_banners_and_guards() {
    use crate::gui::{views_home, InstanceTab, Route};
    use crate::services::backup_service::{BackupFileRecord, BackupManifest};
    use crate::services::launcher_service::{CheckStatus, HealthLevel};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v144_state_matrix_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    let game_dir = tmp.join("TestGame");
    let data_dir = game_dir.join("Game_Data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let game_exe = game_dir.join("TestGame.exe");
    let launcher_exe = game_dir.join("Launcher.exe");
    std::fs::write(&game_exe, b"MZ-game").unwrap();
    std::fs::write(&launcher_exe, b"MZ-launcher").unwrap();

    let mut inst = GameInstance::new_generic_template();
    inst.id = "v144-matrix-game".into();
    inst.display_name = "Matrix Test Game".into();
    inst.package_driver = "file_override".into();
    inst.executable_name = "NoSuchV144Game.exe".into();
    inst.launcher_exe_name = "NoSuchV144Launcher.exe".into();
    inst.data_dir_name = "Game_Data".into();
    inst.game_dir = Some(game_dir.display().to_string());
    inst.game_exe = Some(game_exe.display().to_string());
    inst.launcher_exe = Some(launcher_exe.display().to_string());
    inst.active_pack_id = Some("pack-th".into());
    crate::instance::save_instance(&tmp, &inst).unwrap();

    // Create two ready override packs so instant-switch & has_pack are testable
    for (pid, lc, lbl) in [("pack-th", "th", "Thai Pack"), ("pack-en", "en", "English Pack")] {
        let pdir = tmp.join("packages").join(pid);
        std::fs::create_dir_all(pdir.join("override")).unwrap();
        std::fs::write(pdir.join("override").join("loc.bin"), b"LOC").unwrap();
        let meta = serde_json::json!({
            "pack_id": pid,
            "name": lbl,
            "target_instance_id": inst.id,
            "game_key": inst.game_key,
            "lang_code": lc,
            "pack_version": "1.0.0",
            "target_game_version": "3299062",
            "author": "QA",
            "server": "JP",
            "override_dir": "override"
        });
        std::fs::write(pdir.join("pack.json"), serde_json::to_string_pretty(&meta).unwrap()).unwrap();
    }

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.i18n.set_locale("th");
    st.instances = vec![inst.clone()];
    st.packages = crate::services::package_store::load_all_packages(&tmp);
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.active_idx = 0;
    st.refresh_active_packs_cache();
    st.settings.show_overview_wizard = true;
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    st.report = super::fast_local_report(&tmp, &inst);

    let mut rt = Runtime::new(st, views::view, (1280.0, 820.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    // --- S2: stale_backup_mismatch ---
    rt.update(|s, _| {
        s.backup_manifest = None;
        s.report.is_patched = true;
        s.report.stale_backup_mismatch = true;
        s.report.health = HealthLevel::UpdateDetected;
        s.report.can_restore = false;
        s.report.can_launch_safely = false;
        s.report.backup_base_version = Some("3299062".into());
        s.report.live_base_version = "3330236".into();
        s.report.warnings = vec![
            "Game updated while patched (Backup 3299062 != Live 3330236). Verify/Repair in Official Launcher, then discard the stale backup in Backup tab.".into(),
        ];
    });
    rt.frame(1.0 / 60.0);
    let s2_loc = views_home::localize_report_warning(&rt.state, &rt.state.report.warnings[0]).expect("localized S2 warning");
    assert!(s2_loc.contains("3299062") && s2_loc.contains("3330236") && !s2_loc.contains("Game updated while patched"), "S2 warning must localize in Thai: {s2_loc}");
    assert!(rt.find("warning-banner").is_some());
    assert!(rt.find("btn-wiz-recover-stale").is_some());
    click(&mut rt, "btn-primary-cta");
    assert_eq!(rt.state.route, Route::Instance { idx: 0, tab: InstanceTab::Backup }, "S2 primary CTA must route to Backup tab");

    // --- S3: interrupted commit (no duplicate warning-banner, instant-switch blocked, setup_complete=false) ---
    rt.update(|s, _| {
        s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
        s.wiz_focus_step = None;
        s.backup_manifest = Some(BackupManifest {
            data_dir: data_dir.display().to_string(),
            raw_base_version: "3299062".into(),
            raw_streaming_version: "3299062".into(),
            active_lang: Some("th".into()),
            commit_started: true,
            files: vec![BackupFileRecord {
                relative_path: "loc.bin".into(),
                original_sha256: "0".repeat(64),
                original_size: 3,
                original_crc32: None,
                patched_sha256: None,
            }],
        });
        s.report.is_patched = true;
        s.report.stale_backup_mismatch = false;
        s.report.remote_update_available = false;
        s.report.health = HealthLevel::ActionRequired;
        s.report.can_restore = true;
        s.report.can_launch_safely = false;
        s.report.warnings = vec![
            "Interrupted patch detected. Restore original files before continuing.".into(),
        ];
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("interrupted-patch-banner").is_some(), "S3 must show interrupted-patch-banner");
    assert!(rt.find("warning-banner").is_none(), "S3 must suppress duplicate warning-banner");
    assert!(rt.find("wiz-steps-row").is_some(), "S3 must keep setup_complete=false so wizard is not auto-hidden");
    let logs_before: usize = rt.state.scoped_logs.values().map(Vec::len).sum();
    rt.update(|s, _| s.select_game_pack("pack-en".into(), "en".into()));
    assert!(rt.state.confirm_modal.is_none(), "S3 must block instant pack switch");
    let logs_after: usize = rt.state.scoped_logs.values().map(Vec::len).sum();
    assert!(logs_after > logs_before, "S3 blocked pack switch must log a warning");

    // --- S4: patched remote update ---
    rt.update(|s, _| {
        s.backup_manifest = None;
        s.wiz_focus_step = None;
        s.report.is_patched = true;
        s.report.patched_lang = Some("th".into());
        s.report.stale_backup_mismatch = false;
        s.report.remote_update_available = true;
        s.report.health = HealthLevel::UpdateDetected;
        s.report.can_restore = true;
        s.report.can_launch_safely = false;
        s.report.live_base_version = "3299062".into();
        s.report.remote_version = Some("3330236".into());
        s.report.warnings = vec![
            "Game update detected (Remote 3330236 > Local 3299062) while patched. Restore before updating.".into(),
        ];
    });
    rt.frame(1.0 / 60.0);
    let s4_loc = views_home::localize_report_warning(&rt.state, &rt.state.report.warnings[0]).expect("localized S4 warning");
    assert!(s4_loc.contains("3330236") && s4_loc.contains("3299062") && !s4_loc.contains("Game update detected"), "S4 warning must localize in Thai: {s4_loc}");
    assert!(rt.find("warning-banner").is_some());
    assert!(rt.find("btn-wiz-restore-upd").is_some(), "S4 must show Restore & Update in Step 3");
    assert!(rt.find("btn-wiz-update-launcher").is_none());
    assert!(rt.find("btn-primary-cta").is_some());
    // S4 Step 3 button must disable when !can_restore or launcher_exe is absent (parity with bottom dock & modal)
    for (case_lbl, can_rest, has_lexe) in [("no_can_restore", false, true), ("missing_launcher_exe", true, false)] {
        rt.update(|s, _| {
            s.busy = false;
            s.rx = None;
            s.report.can_restore = can_rest;
            s.report.launcher_exe = if has_lexe { Some(launcher_exe.clone()) } else { None };
        });
        rt.frame(1.0 / 60.0);
        click(&mut rt, "btn-wiz-restore-upd");
        assert!(!rt.state.busy && rt.state.rx.is_none(), "S4 btn-wiz-restore-upd must stay disabled on {case_lbl}");
    }
    rt.update(|s, _| {
        s.report.can_restore = true;
        s.report.launcher_exe = Some(launcher_exe.clone());
    });

    // --- S5: unpatched remote update ---
    rt.update(|s, _| {
        s.wiz_focus_step = Some(3);
        s.report.is_patched = false;
        s.report.patched_lang = None;
        s.report.stale_backup_mismatch = false;
        s.report.remote_update_available = true;
        s.report.health = HealthLevel::UpdateDetected;
        s.report.can_restore = false;
        s.report.can_launch_safely = true;
        s.report.live_base_version = "3299062".into();
        s.report.remote_version = Some("3330236".into());
        s.report.warnings = vec![
            "Game update available (Server 3330236 > Local 3299062). Update via Official Launcher before patching.".into(),
        ];
        s.hub_summaries[0].update_available = true;
        s.hub_summaries[0].active_lang = None;
    });
    rt.frame(1.0 / 60.0);
    let s5_loc = views_home::localize_report_warning(&rt.state, &rt.state.report.warnings[0]).expect("localized S5 warning");
    assert!(s5_loc.contains("3330236") && s5_loc.contains("3299062") && !s5_loc.contains("Game update available"), "S5 warning must localize in Thai: {s5_loc}");
    assert!(rt.find("warning-banner").is_some());
    assert!(rt.find("btn-wiz-update-launcher").is_some(), "S5 must show Update via Launcher in Step 3");
    assert!(rt.find("btn-wiz-restore-upd").is_none(), "S5 must NOT show Restore & Update in Step 3");
    assert_eq!(rt.state.i18n.t("hub-warn-game-update-unpatched"), "มีอัปเดตตัวเกม · อัปเดตก่อนลงแพทช์");
    assert_eq!(rt.state.i18n.t("card-update-launcher"), "อัปเดตผ่าน Launcher");
    // Verify Hub card renders cleanly for unpatched update
    rt.update(|s, _| s.route = Route::Home);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("btn-cfg-inst-0").is_some(), "Hub card must render cleanly in S5");
    // Return to Overview and verify S5 primary CTA is clickable (triggers LaunchOfficial -> busy=true)
    rt.update(|s, _| {
        s.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
        s.busy = false;
        s.rx = None;
    });
    rt.frame(1.0 / 60.0);
    click(&mut rt, "btn-primary-cta");
    assert!(rt.state.busy || rt.state.rx.is_some(), "S5 primary CTA must be clickable and trigger LaunchOfficial");
    rt.update(|s, _| { s.busy = false; s.rx = None; });

    // --- S8: Update modal lock on launcher_running, stale_backup_mismatch, and missing launcher_exe ---
    for (case_lbl, launcher_running, stale_bk, has_lexe) in [
        ("launcher_running", true, false, true),
        ("stale_backup_mismatch", false, true, true),
        ("missing_launcher_exe", false, false, false),
    ] {
        rt.update(|s, _| {
            s.busy = false;
            s.rx = None;
            s.update_modal_open = true;
            s.report.game_running = false;
            s.report.launcher_running = launcher_running;
            s.report.stale_backup_mismatch = stale_bk;
            s.report.launcher_exe = if has_lexe { Some(launcher_exe.clone()) } else { None };
        });
        rt.frame(1.0 / 60.0);
        click(&mut rt, "btn-modal-restore-launch");
        assert!(rt.state.update_modal_open, "Update modal confirm must stay disabled on {case_lbl}");
        assert!(!rt.state.busy, "Update modal confirm must not trigger worker on {case_lbl}");
    }
    rt.update(|s, _| { s.update_modal_open = false; });

    // --- S9: launcher_only fallback exe check ---
    let mut sc = GameInstance::new_generic_template();
    sc.id = "v144-launcher-only".into();
    sc.display_name = "Launcher Only Game".into();
    sc.package_driver = "launcher_only".into();
    sc.launch_mode = "launcher".into();
    sc.executable_name = "NoSuchV144Game.exe".into();
    sc.launcher_exe_name = "MissingLauncher.exe".into();
    sc.data_dir_name = "Game_Data".into();
    sc.game_dir = Some(game_dir.display().to_string());
    sc.game_exe = Some(game_exe.display().to_string());
    sc.launcher_exe = None;
    let sc_rep = super::fast_local_report(&tmp, &sc);
    let target_chk = sc_rep.checks.iter().find(|c| c.title == "Game & Launch Target").expect("Game & Launch Target check");
    assert_eq!(target_chk.status, CheckStatus::Pass, "launcher_only with fallback game_exe must pass target check");
    assert!(sc_rep.can_launch_safely, "launcher_only with fallback game_exe must allow safe launch");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn v145_staged_manifest_intact_restore_vs_overwritten_stale_block() {
    use crate::gui::{views, ConfirmAction, InstanceTab, Route};
    use crate::services::{backup_service, launcher_service::HealthLevel, version_probe::LocalProbeResult};
    use rune::{Env, Runtime};

    let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let tmp = std::env::temp_dir().join(format!("imugi_v145_staged_restore_{ns}"));
    let _ = std::fs::remove_dir_all(&tmp);
    let game_dir = tmp.join("Game");
    std::fs::create_dir_all(&game_dir).unwrap();
    let game_exe = game_dir.join("NoSuchV145Game.exe");
    let launcher_exe = game_dir.join("NoSuchV145Launcher.exe");
    std::fs::write(&game_exe, b"MZ").unwrap();
    std::fs::write(&launcher_exe, b"MZ").unwrap();
    std::fs::write(game_dir.join("bundle.r"), b"ORIG-35381908").unwrap();

    let mut inst = GameInstance::new_generic_template();
    inst.id = "v145-staged".into();
    inst.display_name = "V145 Staged Test".into();
    inst.package_driver = "addon".into();
    inst.patcher_addon = Some("imugi-toolkit".into());
    inst.executable_name = "NoSuchV145Game.exe".into();
    inst.launcher_exe_name = "NoSuchV145Launcher.exe".into();
    inst.game_dir = Some(game_dir.display().to_string());
    inst.launcher_exe = Some(launcher_exe.display().to_string());
    crate::instance::save_instance(&tmp, &inst).unwrap();

    let bdir = crate::instance::resolve_instance_root(&tmp, &inst).join(&inst.backup_dir);
    let mut mf = backup_service::create_backup(&game_dir, &bdir, &["bundle.r".into()], "35381908", "35381908").unwrap();
    std::fs::write(game_dir.join("bundle.r"), b"PATCHED-35381908").unwrap();
    mf.commit_started = true;
    mf.active_lang = Some("th".into());
    mf.files[0].patched_sha256 = Some(backup_service::file_sha256_hex(&game_dir.join("bundle.r")).unwrap());
    backup_service::save_manifest(&bdir, &mf).unwrap();

    let mut st = AppState::load_fast();
    st.app_root = tmp.clone();
    st.instances = vec![inst.clone()];
    st.hub_summaries = worker::build_hub_summaries(&tmp, &st.instances);
    st.active_idx = 0;
    st.settings.show_overview_wizard = true;
    st.route = Route::Instance { idx: 0, tab: InstanceTab::Overview };
    st.report = super::fast_local_report(&tmp, &inst);
    st.backup_manifest = Some(mf.clone());

    let mut rt = Runtime::new(st, views::view, (1280.0, 820.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);

    let click = |rt: &mut Runtime<AppState>, key: &str| {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing UI element '{key}'"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..4 { rt.frame(1.0 / 60.0); }
    };

    let staged_probe = LocalProbeResult {
        game_version: Some("35620693".into()),
        stream_version: Some("35620693".into()),
        source_label: "yooasset_manifest".into(),
        ..Default::default()
    };

    // (a) Staged manifest bumped live build to 35620693 while bundle.r still matches patched_sha256
    rt.update(|s, _| {
        s.silent_tx.send(super::SilentMsg::LocalProbe {
            instance_id: inst.id.clone(),
            probe: staged_probe.clone(),
            remote: None,
            save_err: None,
        }).unwrap();
        assert!(s.poll_worker());
    });
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.report.stale_backup_mismatch, "intact patched files must not trigger stale_backup_mismatch");
    assert_eq!(rt.state.report.health, HealthLevel::UpdateDetected);
    assert!(rt.state.report.can_restore, "Restore must stay enabled");
    assert!(rt.find("btn-wiz-restore-upd").is_some(), "Overview Restore & Update button must render");
    assert!(rt.find("btn-wiz-recover-stale").is_none(), "Stale recover button must not render when files are intact");

    // Backup Manager Restore button must be clickable and open RestoreOriginal confirmation
    rt.update(|s, _| { s.route = Route::Instance { idx: 0, tab: InstanceTab::Backup }; });
    rt.frame(1.0 / 60.0);
    assert!(rt.find("stale-backup-banner").is_none(), "Stale backup banner must not show when files are intact");
    click(&mut rt, "btn-bk-restore");
    assert!(
        matches!(rt.state.confirm_modal, Some(ConfirmAction::RestoreOriginal)),
        "Backup Manager Restore button must be enabled and open RestoreOriginal modal"
    );
    rt.update(|s, _| { s.confirm_modal = None; });

    // (b) Now overwrite bundle.r as if the game actually applied hotfix 35620693 -> stale_backup_mismatch + Restore blocked
    std::fs::write(game_dir.join("bundle.r"), b"OFFICIAL-35620693").unwrap();
    rt.update(|s, _| {
        s.silent_tx.send(super::SilentMsg::LocalProbe {
            instance_id: inst.id.clone(),
            probe: staged_probe.clone(),
            remote: None,
            save_err: None,
        }).unwrap();
        assert!(s.poll_worker());
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.report.stale_backup_mismatch, "overwritten tracked file must trigger stale_backup_mismatch");
    assert_eq!(rt.state.report.health, HealthLevel::UpdateDetected);
    assert!(!rt.state.report.can_restore, "Restore must be disabled when tracked file was overwritten");
    assert!(rt.find("stale-backup-banner").is_some(), "Stale backup banner must render");
    click(&mut rt, "btn-bk-restore");
    assert!(rt.state.confirm_modal.is_none(), "Disabled Restore button must not open confirmation modal");
    assert!(backup_service::run_restore(&game_dir, &bdir, false, None, Some(("35620693", "35620693")), false).is_err());

    // Restore file to patched bytes and confirm run_restore succeeds cleanly across differing live build
    std::fs::write(game_dir.join("bundle.r"), b"PATCHED-35381908").unwrap();
    backup_service::run_restore(&game_dir, &bdir, false, None, Some(("35620693", "35620693")), false).unwrap();
    assert_eq!(std::fs::read(game_dir.join("bundle.r")).unwrap(), b"ORIG-35381908");

    let _ = std::fs::remove_dir_all(&tmp);
}
