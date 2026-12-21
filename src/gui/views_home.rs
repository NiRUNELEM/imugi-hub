use crate::gui::icons::svg_icon;
use crate::gui::progress;
use crate::gui::theme;
use crate::gui::views::{attach_drag_scroll, browser_tab, glass_border, inner_tab_transition, input_box, page_transition};
use crate::gui::worker::short_source_label;
use crate::gui::{AppState, ConfirmAction, DragAxis, InstanceTab, PackConfigTab, WorkerAction};
use crate::services::backup_service;
use crate::services::catalog_service;
use crate::services::instance_service;
use crate::services::launcher_service::HealthLevel;
use crate::services::local_repo::DEFAULT_LOCAL_REPO_NAME;
use crate::services::package_store;
use crate::services::updater_service::{self, PackUpdateExact};
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Easing, El, ScrollSpec, SurfaceFit, TextStyle, Transition, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Placement, Select, SelectAppearance, State};

/// Builds a compact dropdown label for the Overview Wizard (only Build number + concise pack name,
/// stripping redundant Instance name prefixes so labels never clip awkwardly).
pub(crate) fn compact_wizard_pack_label(
    game_display_name: &str,
    opt: &package_store::GamePackOption,
    live_ver: &str,
    not_ready_lbl: &str,
) -> String {
    let mut short = opt.label.trim().to_string();
    let gname = game_display_name.trim();
    if !gname.is_empty() && short.get(..gname.len()).is_some_and(|p| p.eq_ignore_ascii_case(gname)) {
        short = short[gname.len()..].trim_start_matches([' ', '-', '·', ':', '/', '|']).trim().to_string();
    }
    let lang_up = opt.lang_code.trim().to_ascii_uppercase();
    if !lang_up.is_empty() && short.get(..lang_up.len()).is_some_and(|p| p.eq_ignore_ascii_case(&lang_up)) {
        let rest = &short[lang_up.len()..];
        if rest.starts_with([' ', '-', '·', ':']) {
            let trimmed = rest.trim_start_matches([' ', '-', '·', ':']).trim();
            if !trimmed.is_empty() { short = trimmed.to_string(); }
        }
    }
    if short.is_empty() { short = opt.label.trim().to_string(); }

    if !opt.ready_to_patch {
        return format!("[{not_ready_lbl}] {short}");
    }
    let tgt_b = opt.target_game_version.trim();
    if !tgt_b.is_empty() && !tgt_b.eq_ignore_ascii_case("generic") {
        let _ = live_ver;
        format!("Build {tgt_b} · {short}")
    } else if !lang_up.is_empty() {
        format!("{lang_up} · {short}")
    } else {
        short
    }
}

/// Translates raw English `PreLaunchReport::warnings` into the active UI locale.
/// Suppresses the interrupted-patch warning when `interrupted-patch-banner` is already rendered.
pub(crate) fn localize_report_warning(s: &AppState, raw: &str) -> Option<String> {
    if raw.starts_with("Game updated while patched") {
        let bk = s.report.backup_base_version.as_deref().unwrap_or("-");
        Some(s.i18n.tf("warn-game-updated-patched", &[("bk_ver", bk), ("live_ver", &s.report.live_base_version)]))
    } else if raw.starts_with("Interrupted patch detected") {
        if s.backup_manifest.as_ref().is_some_and(backup_service::is_interrupted_commit) {
            None
        } else {
            Some(s.i18n.t("warn-interrupted-patch"))
        }
    } else if raw.starts_with("Game update detected (Remote") {
        let rem = s.report.remote_version.as_deref().unwrap_or("?");
        Some(s.i18n.tf("warn-remote-update-patched", &[("remote", rem), ("local", &s.report.live_base_version)]))
    } else if raw.starts_with("Game update available (Server") {
        let rem = s.report.remote_version.as_deref().unwrap_or("?");
        Some(s.i18n.tf("warn-remote-update-unpatched", &[("remote", rem), ("local", &s.report.live_base_version)]))
    } else if raw.starts_with("Launch target (") {
        let exe = raw
            .strip_prefix("Launch target (")
            .and_then(|rest| rest.split_once(')'))
            .map(|(e, _)| e.to_string())
            .unwrap_or_else(|| {
                s.active_instance()
                    .map(|c| if c.effective_launch_mode() == "game" { c.tracked_game_exe_name() } else { c.tracked_launcher_exe_name() })
                    .unwrap_or_default()
            });
        Some(s.i18n.tf("warn-missing-launch-target", &[("exe", &exe)]))
    } else {
        Some(raw.to_string())
    }
}

/// Tab 1 — Interactive 3-Step Setup & Status Wizard + Clean Non-Redundant Credits Strip (zero % bar, zero backup count).
pub fn overview_tab(s: &AppState, k: &Kit, layer: &mut Vec<El>) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let Some(cur) = s.active_instance() else { return col().w_full(); };
    let idx = s.active_idx;
    let mut root = col().w_full().h_full().gap(10.0).transition(Transition::none());

    if s.backup_manifest.as_ref().is_some_and(backup_service::is_interrupted_commit) {
        let session_active = s.report.game_running || s.report.launcher_running;
        let can_recover = !s.busy && !session_active;
        root = root.child(
            glass_border(
                row().key("interrupted-patch-banner").w_full().px(14.0).py(10.0).radius(lt.r_card).center_y().gap(12.0)
                    .fill(c.danger.bg),
                s, 1.0, c.danger.border, Some(c.danger.border),
            )
                .child(svg_icon(&s.icons.alert_triangle, 16.0, c.danger.icon))
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("ov-interrupted-title")).font(k.ty.text_small_medium).color(c.danger.fg).wrap().w_full())
                        .child(text(s.i18n.t("ov-interrupted-desc")).font(k.ty.small).color(c.text_base).wrap().w_full()),
                )
                .child(
                    Button::new(s.i18n.t("ov-interrupted-recover")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                        .state(if can_recover { State::Rest } else { State::Disabled })
                        .on_press(|st: &mut AppState| if !st.busy { st.trigger(WorkerAction::RestoreOriginal); })
                        .build(k).key("btn-recover-interrupted"),
                ),
        );
    }

    let localized_warnings: Vec<String> = s.report.warnings.iter()
        .filter_map(|w| localize_report_warning(s, w))
        .collect();
    if !localized_warnings.is_empty() {
        let mut warn_box = col().key("warning-banner").w_full().px(12.0).py(9.0).radius(lt.r_card).gap(4.0)
            .fill(c.warning.bg).border(1.0, c.warning.border);
        for w in localized_warnings {
            warn_box = warn_box.child(text(w).font(k.ty.text_small).color(c.warning.fg).wrap().w_full());
        }
        root = root.child(warn_box);
    }

    // Clean minimal Overview dock for Launcher Shortcut instances (no irrelevant 3-step Translation Patch Wizard)
    if cur.is_launcher_only() {
        let target_exe = if cur.effective_launch_mode() == "game" {
            s.report.game_exe.as_ref().or(s.report.launcher_exe.as_ref())
        } else {
            s.report.launcher_exe.as_ref().or(s.report.game_exe.as_ref())
        };
        let target_txt = target_exe.map(|p| p.display().to_string()).unwrap_or_else(|| s.i18n.t("crt-path-unset"));
        let has_dir = s.report.game_dir.as_ref().is_some_and(|p| p.is_dir());
        let mut shortcut_el = row().key("overview-shortcut-dock").w_full().px(14.0).py(11.0).radius(lt.r_card).center_y().gap(10.0)
            .fill(lt.panel_bg)
            .transition(Transition::none());
        if lt.blur_sigma > 0.0 {
            shortcut_el = shortcut_el.backdrop_blur(lt.blur_sigma);
        }
        let shortcut_dock = glass_border(
            shortcut_el,
            s, 1.0, c.border_base, None,
        )
            .child(
                col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                    .child(text(s.i18n.t("crt-mode-launcher")).font(k.ty.small_medium).color(c.text_base))
                    .child(text(target_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()),
            )
            .child(
                Button::new(s.i18n.t("crt-open-folder")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .state(if has_dir { State::Rest } else { State::Disabled })
                    .on_press(|st: &mut AppState| st.open_active_game_folder())
                    .build(k).key("btn-shortcut-open-dir"),
            )
            .child(
                Button::new(s.i18n.t("ws-settings")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| st.open_instance_tab(idx, InstanceTab::Settings))
                    .build(k).key("btn-shortcut-settings"),
            );
        return root
            .child(el().key("overview-top-spacer").grow(1.0))
            .child(col().key("overview-info-dock").w_full().pb(6.0).transition(Transition::none()).child(shortcut_dock));
    }

    let has_game = s.report.game_dir.is_some();
    let opts = s.active_packs();
    let sel_pack = s.active_selected_pack();
    let sel_id = sel_pack.map(|p| p.pack_id.as_str()).unwrap_or("");
    let has_pack = sel_pack.is_some_and(|p| p.ready_to_patch);
    let sel_lang = sel_pack.map(|p| p.lang_code.to_uppercase()).unwrap_or_else(|| cur.target_lang.to_uppercase());
    let session_active = s.report.game_running || s.report.launcher_running;
    let can_patch = !s.busy && !session_active && s.report.can_apply_patch && has_pack;
    let setup_complete = has_game && has_pack && s.report.is_patched && s.report.health == HealthLevel::SafePatched;

    // Clean, non-redundant Instance metadata footer (no redundant % bar or backup count)
    let src_name = if cur.source_repo.trim().is_empty() { DEFAULT_LOCAL_REPO_NAME } else { cur.source_repo.as_str() };
    let author = if cur.author.trim().is_empty() { "-" } else { cur.author.as_str() };
    let drv_owned = if cur.is_addon_driver() {
        format!("addon:{}", cur.patcher_addon.as_deref().unwrap_or("-"))
    } else if cur.is_file_override() {
        "file_override".into()
    } else {
        cur.package_driver.clone()
    };
    let meta_line = s.i18n.tf("wiz-meta-line", &[("source", src_name), ("author", author), ("driver", &drv_owned)]);
    let trans_tail = match sel_pack {
        Some(p) => {
            let pa = if p.author.trim().is_empty() { "-" } else { p.author.as_str() };
            let ts = p.translation_source.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(|v| format!(" · {v}")).unwrap_or_default();
            let cnt = match s.master_stats.as_ref().filter(|m| m.total > 0) {
                Some(ms) => format!(" · {}", s.i18n.tf("ov-cov-bar-label", &[("done", &ms.translated.to_string()), ("total", &ms.total.to_string())])),
                None => String::new(),
            };
            format!("{}{ts}{cnt}", s.i18n.tf("ov-translator-line", &[("author", pa), ("bld", "")]))
        }
        None => cur.description.trim().to_string(),
    };
    let mut meta_el = row().key("overview-meta-strip").w_full().px(14.0).py(10.0).radius(lt.r_card).center_y().gap(10.0)
        .fill(lt.panel_bg)
        .transition(Transition::none());
    if lt.blur_sigma > 0.0 {
        meta_el = meta_el.backdrop_blur(lt.blur_sigma);
    }
    let mut meta_strip = glass_border(
        meta_el,
        s, 1.0, c.border_base, None,
    )
        .child(text(meta_line).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0).truncate());
    if !trans_tail.is_empty() {
        meta_strip = meta_strip.child(text(trans_tail).font(k.ty.small_medium).color(c.text_base).shrink().min_w(0.0).truncate());
    }
    if !setup_complete {
        let wiz_lbl = if s.settings.show_overview_wizard { s.i18n.t("wiz-hide-btn") } else { s.i18n.t("wiz-show-btn") };
        meta_strip = meta_strip.child(
            Button::new(wiz_lbl).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.toggle_overview_wizard())
                .build(k).key("btn-wiz-toggle"),
        );
    }

    // Hide Wizard automatically when patched, OR when the user collapsed/disabled Overview Quick Setup.
    if setup_complete || !s.settings.show_overview_wizard {
        return root
            .child(el().key("overview-top-spacer").grow(1.0))
            .child(col().key("overview-info-dock").w_full().pb(6.0).transition(Transition::none()).child(meta_strip));
    }

    // Horizontal Focus Stepper: auto-focuses urgent Step 3 recovery or first incomplete step; user can click any step to expand.
    let step3_urgent = s.report.stale_backup_mismatch || (s.report.health == HealthLevel::UpdateDetected && s.report.is_patched);
    let focus_step = s.wiz_focus_step.unwrap_or(
        if step3_urgent { 3 } else if !has_game { 1 } else if !has_pack { 2 } else { 3 },
    );

    let live_ver_cmp = s.report.live_base_version.trim();
    let pack_needs_addon = sel_pack.is_some_and(|p| {
        let is_prebuilt_overlay = p.override_abs.is_some() && p.master_abs.is_none();
        if !is_prebuilt_overlay {
            true
        } else {
            let pb = p.target_game_version.trim();
            let concrete = |v: &str| {
                !v.is_empty() && v != "-" && !v.eq_ignore_ascii_case("generic") && !v.eq_ignore_ascii_case("unknown")
            };
            concrete(pb)
                && concrete(live_ver_cmp)
                && !p.supported_game_versions.iter().any(|v| v.eq_ignore_ascii_case(live_ver_cmp))
                && catalog_service::compare_pack_versions(pb, live_ver_cmp) == std::cmp::Ordering::Less
        }
    });
    let missing_addon_name = if cur.is_addon_driver() && pack_needs_addon {
        cur.patcher_addon
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .and_then(|req_id| {
                let addon_ready = s.installed_addons.iter().any(|a| {
                    a.id.eq_ignore_ascii_case(req_id)
                        && crate::services::addon_service::is_addon_ready(&s.app_root, a)
                });
                if addon_ready {
                    None
                } else {
                    let addon_name = s
                        .available_addons
                        .iter()
                        .chain(s.installed_addons.iter())
                        .find(|a| a.id.eq_ignore_ascii_case(req_id))
                        .map(|a| a.name.clone())
                        .filter(|n| !n.trim().is_empty())
                        .unwrap_or_else(|| {
                            if req_id.eq_ignore_ascii_case("imugi-toolkit") {
                                "Imugi Toolkit".to_string()
                            } else {
                                req_id.to_string()
                            }
                        });
                    Some(addon_name)
                }
            })
    } else {
        None
    };

    let step_card = |step_num: u8, key: &'static str, title: String, done: bool, summary: String, top_right: Option<El>, action: Option<El>| {
        let focused = focus_step == step_num;
        let (ico, ico_col, bdr) = if done {
            (&s.icons.check_circle, c.success.icon, c.success.border)
        } else if focused {
            (&s.icons.info_circle, lt.accent_fg, lt.accent_border)
        } else {
            (&s.icons.info_circle, c.text_faint, c.border_strong)
        };
        let mut hdr = row().w_full().center_y().gap(6.0)
            .child(svg_icon(ico, 14.0, ico_col))
            .child(
                text(title)
                    .font(TextStyle { size: 11.5, weight: 700.0, ..k.ty.small_medium })
                    .color(if done { c.success.fg } else if focused { lt.accent_fg } else { c.text_muted })
                    .grow(1.0).shrink().min_w(0.0).truncate(),
            );
        if let Some(tr) = top_right {
            hdr = hdr.child(tr);
        }
        let mut card = glass_border(
            col().key(key)
                .grow(if focused { 2.1 } else { 1.0 }).shrink().min_w(0.0)
                .padding(12.0).radius(lt.r_card).clip_rounded(lt.r_card).gap(6.0)
                .fill(lt.panel_bg),
            s, 1.0, bdr, if done || focused { Some(bdr) } else { None },
        )
            .motion(motion::SNAPPY).focusable(!focused)
            .on_press(move |st: &mut AppState| st.wiz_focus_step = Some(step_num))
            .child(hdr);
        if !summary.is_empty() {
            card = card.child(text(summary).font(k.ty.small).color(if focused { c.text_base } else { c.text_muted }).w_full().truncate());
        }
        if focused {
            if let Some(act) = action { card = card.child(act); }
        }
        card
    };

    // Step 1: Game Folder
    let folder_name = s.report.game_dir.as_ref()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| s.i18n.t("ov-missing-game"));
    let step1_act = Some(
        row().gap(6.0).flex_wrap()
            .child(Button::new(s.i18n.t("cfg-autoscan")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.reset_instance_paths()).build(k).key("btn-setup-autoscan"))
            .child(Button::new(s.i18n.t("set-browse")).variant(if has_game { ButtonVariant::Outline } else { ButtonVariant::Contrast }).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseGameDir)).build(k).key("btn-setup-browse")),
    );
    let step1 = step_card(1, "wiz-step-1", s.i18n.t("wiz-step1-title"), has_game, folder_name, None, step1_act);

    // Step 2: Language Pack — concise summary (no translator/count duplication with meta_strip) + responsive Select
    let step2_summary = if focus_step == 2 {
        String::new()
    } else {
        sel_pack.map(|p| p.label.clone()).unwrap_or_else(|| s.i18n.t("ov-no-pack-title"))
    };
    let live_ver = s.report.live_base_version.trim();
    let mut dd_labels: Vec<String> = Vec::new();
    let mut dd_entries: Vec<(String, String, String, bool)> = Vec::new();
    let mut cur_dd_label: Option<String> = None;
    for opt in opts {
        let lbl = compact_wizard_pack_label(&cur.display_name, opt, live_ver, &s.i18n.t("wiz-pack-not-ready"));
        if opt.pack_id.eq_ignore_ascii_case(sel_id) { cur_dd_label = Some(lbl.clone()); }
        dd_entries.push((lbl.clone(), opt.pack_id.clone(), opt.lang_code.clone(), opt.ready_to_patch));
        dd_labels.push(lbl);
    }
    if dd_labels.is_empty() {
        dd_labels.push(s.i18n.t("wiz-pack-empty-option"));
    }
    let dd_choose_map = dd_entries.clone();
    let mut dd_sel = Select::new("wiz-pack-select", &dd_labels)
        .appearance(SelectAppearance::Field).fill()
        .placement(Placement::Top)
        .label(s.i18n.t("wiz-step2-title"))
        .placeholder(s.i18n.t("wiz-pack-empty-option"))
        .current(cur_dd_label.as_deref())
        .open(s.wiz_pack_dropdown_open && !opts.is_empty())
        .surface_fill(lt.panel_bg)
        .state(if s.busy || s.report.is_patched || opts.is_empty() { State::Disabled } else { State::Rest })
        .on_toggle(|st: &mut AppState| st.wiz_pack_dropdown_open = !st.wiz_pack_dropdown_open)
        .on_close(|st: &mut AppState| st.wiz_pack_dropdown_open = false)
        .on_choose(move |st: &mut AppState, chosen: &str, _| {
            st.wiz_pack_dropdown_open = false;
            if let Some((_, pid, lc, ready)) = dd_choose_map.iter().find(|(l, _, _, _)| l == chosen) {
                if *ready {
                    st.select_game_pack(pid.clone(), lc.clone());
                } else {
                    st.push_log("WARN", format!("Package '{pid}' is not ready to patch"));
                    st.open_instance_tab(idx, InstanceTab::Packages);
                }
            } else {
                st.open_instance_tab(idx, InstanceTab::Packages);
            }
        });
    if lt.blur_sigma > 0.0 {
        dd_sel = dd_sel.backdrop_blur(lt.blur_sigma);
    }
    let dd_el = dd_sel.build(k, layer);
    let manage_btn = Button::new(s.i18n.t("wiz-manage-packs"))
        .variant(if opts.is_empty() { ButtonVariant::Contrast } else { ButtonVariant::Outline })
        .control_size(ControlSize::Small)
        .on_press(move |st: &mut AppState| st.open_instance_tab(idx, InstanceTab::Packages))
        .build(k).key("btn-wiz-choose-pack");
    let step2_act = Some(row().w_full().center_y().gap(6.0).flex_wrap().child(col().grow(1.0).shrink().min_w(180.0).child(dd_el)).child(manage_btn));
    let step2 = step_card(2, "wiz-step-2", s.i18n.t("wiz-step2-title"), has_pack, step2_summary, None, step2_act);

    // Step 3: Patch & Play
    let (s3_done, s3_detail, s3_act) = if s.report.stale_backup_mismatch {
        let act = Button::new(s.i18n.t("card-recover-stale-bk")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
            .state(if s.busy { State::Disabled } else { State::Rest })
            .on_press(move |st: &mut AppState| st.open_instance_tab(idx, InstanceTab::Backup)).build(k).key("btn-wiz-recover-stale");
        (false, s.i18n.t("hub-warn-game-update"), Some(act))
    } else if s.report.health == HealthLevel::UpdateDetected && s.report.is_patched {
        let act = Button::new(s.i18n.t("card-restore-update")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
            .state(if s.busy || session_active || !s.report.can_restore || s.report.launcher_exe.is_none() { State::Disabled } else { State::Rest })
            .on_press(|st: &mut AppState| st.trigger(WorkerAction::RestoreAndLaunch)).build(k).key("btn-wiz-restore-upd");
        (false, s.i18n.t("hub-warn-game-update"), Some(act))
    } else if s.report.health == HealthLevel::UpdateDetected {
        let act = Button::new(s.i18n.t("card-update-launcher")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
            .state(if s.report.can_launch_safely && !s.busy && !session_active { State::Rest } else { State::Disabled })
            .on_press(|st: &mut AppState| st.trigger(WorkerAction::LaunchOfficial)).build(k).key("btn-wiz-update-launcher");
        (false, s.i18n.t("hub-warn-game-update-unpatched"), Some(act))
    } else if can_patch {
        let act = Button::new(s.i18n.tf("dock-install-patch", &[("lang", &sel_lang)])).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
            .on_press(|st: &mut AppState| st.request_apply_patch()).build(k).key("btn-wiz-patch");
        (false, s.i18n.tf("status-original", &[("lang", &cur.source_lang.to_uppercase())]), Some(act))
    } else {
        (false, s.i18n.t("wiz-waiting"), None)
    };
    let s3_top_right = missing_addon_name.map(|addon_name| {
        if focus_step == 3 {
            row()
                .key("wiz-step3-addon-req")
                .px(7.0).h(20.0).radius(lt.r_chip).center_y().gap(4.5)
                .fill(c.info.bg).border(1.0, c.info.border)
                .child(svg_icon(&s.icons.wrench, 11.0, c.info.icon))
                .child(
                    text(s.i18n.tf("wiz-addon-req-full", &[("addon", &addon_name)]))
                        .font(TextStyle { size: 10.0, weight: 700.0, ..k.ty.small_medium })
                        .color(c.info.fg)
                        .truncate(),
                )
        } else {
            row()
                .key("wiz-step3-addon-req-icon")
                .size(20.0, 20.0).radius(lt.r_chip).center()
                .fill(c.info.bg).border(1.0, c.info.border)
                .help(s.i18n.tf("wiz-addon-req-tip", &[("addon", &addon_name)]))
                .child(svg_icon(&s.icons.wrench, 11.5, c.info.icon))
        }
    });
    let step3 = step_card(3, "wiz-step-3", s.i18n.t("wiz-step3-title"), s3_done, s3_detail, s3_top_right, s3_act);

    let mut steps_row = row().key("wiz-steps-row").w_full().gap(10.0)
        .transition(page_transition(s)).transition_motion(Curve::tween(0.15, Easing::EASE_OUT), Anim::INSTANT)
        .child(step1).child(step2).child(step3);
    if s.settings.appearance.animate_layout {
        steps_row = steps_row.animate_layout();
    }

    root.child(el().key("overview-top-spacer").grow(1.0))
        .child(steps_row)
        .child(col().key("overview-info-dock").w_full().pb(6.0).transition(Transition::none()).child(meta_strip))
}

/// Tab 2 — Unified Language Pack Manager with Diagnostics-style inline tabs:
/// Left-to-right: `Language` | `Source` | `Import`, with `Check Updates` / `Update All` on the far right.
pub fn packs_tab(s: &AppState, k: &Kit) -> El {
    let Some(cur) = s.active_instance() else { return col().w_full(); };
    let opts = s.active_packs();
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let locked = s.report.is_patched;
    let selected = s.active_selected_pack();
    let selected_id = selected.map(|p| p.pack_id.as_str()).unwrap_or("");

    let matching_src: Vec<_> = s.discover_entries.iter().enumerate()
        .filter(|(_, e)| e.matches_game(cur))
        .collect();

    // Collect update URLs ONLY for installed packs (exact pack_id match + highest version across sources!)
    let best_matching_src = |pack_id: &str| {
        matching_src.iter()
            .filter(|(_, e)| e.id.eq_ignore_ascii_case(pack_id))
            .max_by(|(_, a), (_, b)| catalog_service::compare_pack_versions(&a.pack_version, &b.pack_version))
            .map(|(_, e)| *e)
    };
    let mut installed_update_urls: Vec<String> = Vec::new();
    for opt in opts {
        if let Some(e) = best_matching_src(&opt.pack_id) {
            let st = updater_service::check_pack_update_exact(Some(&opt.version), opt.master_sha256.as_deref(), &e.pack_version, e.master_sha256.as_deref());
            if matches!(st, PackUpdateExact::UpdateAvailable | PackUpdateExact::ContentChangedSameVersion) && (e.channel_url.starts_with("https://") || e.channel_url.starts_with("file://")) {
                installed_update_urls.push(e.channel_url.clone());
            }
        }
    }

    let pack_update_cta = if !installed_update_urls.is_empty() {
        let upd_cnt = installed_update_urls.len().to_string();
        let urls = installed_update_urls.clone();
        let enabled = !s.busy && !locked;
        row().key("btn-inst-update-installed").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(if enabled { lt.accent_solid } else { c.layer_03 })
            .hover_fill(if enabled { lt.accent_solid_hover } else { c.layer_03 })
            .border(1.0, if enabled { lt.accent_border } else { c.border_muted })
            .motion(motion::SNAPPY).focusable(enabled)
            .on_press(move |st: &mut AppState| if enabled && !st.busy { st.trigger(WorkerAction::UpdateInstalledPackages(urls.clone())); })
            .child(svg_icon(&s.icons.arrow_up_circle, 13.5, if enabled { Color::WHITE } else { c.text_faint }))
            .child(text(s.i18n.tf("cat-update-all", &[("count", &upd_cnt)])).font(TextStyle { size: 12.0, weight: 600.0, ..k.ty.small_medium }).color(if enabled { Color::WHITE } else { c.text_faint }))
    } else {
        let enabled = !s.busy;
        row().key("btn-inst-check-upd").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(c.layer_02).hover_fill(if enabled { c.hover } else { c.layer_02 }).border(1.0, c.border_strong)
            .motion(motion::SNAPPY).focusable(enabled)
            .on_press(move |st: &mut AppState| if enabled && !st.busy { st.trigger(WorkerAction::RefreshInstanceSources); })
            .child(svg_icon(&s.icons.rotate_ccw, 13.0, if enabled { c.text_base } else { c.text_faint }))
            .child(text(s.i18n.t("pkg-check-updates")).font(TextStyle { size: 12.0, weight: 600.0, ..k.ty.small_medium }).color(if enabled { c.text_base } else { c.text_faint }))
    };

    let tabs_row = row().center_y().gap(3.0)
        .child(browser_tab("nav-pack-lang", "pack-sub-pill", s.i18n.t("pcfg-tab-language"), None, s.pack_config_tab == PackConfigTab::Languages, 34.0, &lt, k, |st| st.pack_config_tab = PackConfigTab::Languages))
        .child(browser_tab("nav-pack-sources", "pack-sub-pill", s.i18n.t("pcfg-tab-source"), None, s.pack_config_tab == PackConfigTab::Sources, 34.0, &lt, k, |st| st.pack_config_tab = PackConfigTab::Sources))
        .child(browser_tab("nav-pack-import", "pack-sub-pill", s.i18n.t("pcfg-tab-import"), None, s.pack_config_tab == PackConfigTab::Import, 34.0, &lt, k, |st| st.pack_config_tab = PackConfigTab::Import));
    let tabs_rail = col().key("pack-tabs-rail").gap(0.0)
        .child(tabs_row)
        .child(el().key("pack-tabs-underline").w_full().h(1.0).fill(c.border_muted));
    let sub_bar = row().w_full().center_y().gap(8.0)
        .child(tabs_rail)
        .child(spacer())
        .child(pack_update_cta);

    let (pane_key, body) = match s.pack_config_tab {
        PackConfigTab::Languages => {
            let mut installed_hdr = row().w_full().center_y().gap(10.0)
                .child(text(format!("{} ({})", s.i18n.t("pcfg-installed-sec"), opts.len())).font(k.ty.small_medium).color(c.text_base))
                .child(spacer());
            if s.report.is_patched {
                installed_hdr = installed_hdr.child(
                    text(s.i18n.t("pcfg-switch-note")).key("pcfg-switch-note")
                        .font(TextStyle { size: 11.0, weight: 600.0, ..k.ty.small_medium })
                        .color(c.warning.fg),
                );
            }
            let mut installed_group = col().key("pack-group-installed").w_full().gap(8.0)
                .child(installed_hdr);

            if opts.is_empty() {
                installed_group = installed_group.child(text(s.i18n.t("ov-no-matching-packs")).font(k.ty.small).color(c.text_muted));
            } else {
                for (pi, opt) in opts.iter().enumerate() {
                    let is_sel = opt.pack_id.eq_ignore_ascii_case(selected_id);
                    let (pid, lcode, pid_rm, pname_rm) = (opt.pack_id.clone(), opt.lang_code.clone(), opt.pack_id.clone(), opt.label.clone());
                    // Allow removing any non-active pack even while patched; protect only the active patched pack.
                    let can_rm = !s.busy && !(locked && is_sel) && opt.source_kind != "Built-in";
                    let matched_src = best_matching_src(&opt.pack_id);
                    let upd_status = matched_src.map(|e| updater_service::check_pack_update_exact(Some(&opt.version), opt.master_sha256.as_deref(), &e.pack_version, e.master_sha256.as_deref()));
                    let has_upd = matches!(upd_status, Some(PackUpdateExact::UpdateAvailable | PackUpdateExact::ContentChangedSameVersion));
                    let upd_url = matched_src.map(|e| e.channel_url.clone()).filter(|u| (u.starts_with("https://") || u.starts_with("file://")) && !u.contains('<'));
                    let installed_ch_url = s.packages.iter()
                        .find(|p| p.id.eq_ignore_ascii_case(&opt.pack_id))
                        .and_then(|p| p.channel_url.as_deref());
                    let sp = upd_url.as_deref().and_then(|u| s.progress_for(&format!("pack:{u}")))
                        .or_else(|| installed_ch_url.and_then(|u| s.progress_for(&format!("pack:{u}"))))
                        .or_else(|| matching_src.iter()
                            .filter(|(_, e)| e.id.eq_ignore_ascii_case(&opt.pack_id))
                            .find_map(|(_, e)| s.progress_for(&format!("pack:{}", e.channel_url))))
                        .or_else(|| s.progress_for(&format!("pack-rm:{}", opt.pack_id)));

                    let ts = opt.translation_source.as_deref().map(str::trim)
                        .filter(|v| !v.is_empty() && !opt.label.to_ascii_lowercase().contains(&v.to_ascii_lowercase()))
                        .map(|v| format!(" · {v}")).unwrap_or_default();
                    let bld = if opt.target_game_version.is_empty() { String::new() } else { format!(" · {}", s.i18n.tf("meta-build", &[("ver", &opt.target_game_version)])) };
                    let meta = format!("{} · {}{ts} · v{}{bld}", opt.server, s.i18n.tf("meta-by-author", &[("author", &opt.author)]), opt.version);
                    let (sub_txt, sub_col) = if let Some(p) = sp { (p.label.clone(), progress::palette(p.tone, &lt, k).fg) } else { (meta, c.text_muted) };
                    let live_ver = s.report.live_base_version.trim();
                    let pack_bld = opt.target_game_version.trim();
                    let build_mismatch = if !opt.supports_game_build(live_ver) {
                        if crate::services::launcher_service::is_remote_newer(live_ver, pack_bld) {
                            Some(s.i18n.tf("pkg-build-older", &[("ver", pack_bld)]))
                        } else {
                            Some(s.i18n.tf("pkg-build-newer", &[("ver", pack_bld)]))
                        }
                    } else { None };

                    let is_binary_overlay = opt.override_abs.is_some() && opt.master_abs.is_none();
                    let can_force_cross_build = cur.is_addon_driver()
                        && (opt.master_abs.is_some()
                            || (is_binary_overlay && cur.patcher_addon.as_deref().is_some_and(|s| !s.trim().is_empty())));
                    let can_instant_switch = s.report.is_patched && !is_sel && !s.busy
                        && !s.report.game_running && !s.report.launcher_running
                        && s.report.can_restore && !s.report.stale_backup_mismatch
                        && s.report.health == HealthLevel::SafePatched
                        && opt.ready_to_patch
                        && (cur.is_file_override() || opt.supports_game_build(live_ver) || can_force_cross_build);
                    let pack_clickable = !s.busy && ((!locked) || can_instant_switch);

                    let mut pack_left = row().key(format!("btn-pack-{pi}")).grow(1.0).shrink().center_y().gap(10.0)
                        .motion(motion::SNAPPY).focusable(pack_clickable)
                        .on_press(move |st: &mut AppState| st.select_game_pack(pid.clone(), lcode.clone()));
                    if let Some(p_ico) = s.pack_icon_for(&opt.pack_id) {
                        pack_left = pack_left.child(
                            el().key(format!("pack-logo-{pi}")).size(44.0, 44.0).radius(lt.r_control).clip_rounded(lt.r_control)
                                .border(1.0, if is_sel { lt.accent_border } else { c.border_strong })
                                .pixels_fit(p_ico.pixels(), SurfaceFit::Fill),
                        );
                    }
                    pack_left = pack_left
                        .child(
                            row().px(8.0).h(22.0).center().radius(lt.r_chip).fill(if is_sel { lt.accent_solid } else { c.layer_03 })
                                .child(text(opt.lang_code.to_uppercase()).font(TextStyle { size: 10.5, weight: 700.0, ..k.ty.small_medium }).color(if is_sel { Color::WHITE } else { c.text_base })),
                        )
                        .child(
                            col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                                .child(text(opt.label.clone()).font(k.ty.text_small_medium).color(if is_sel { lt.accent_fg } else { c.text_base }).w_full().truncate())
                                .child(text(sub_txt).font(k.ty.small).color(sub_col).w_full().truncate()),
                        );
                    let mut fg = row().key(format!("installed-pack-fg-{pi}")).w_full().px(10.0).py(9.0).center_y().gap(10.0).child(pack_left);

                    if let Some(p) = sp {
                        fg = fg.child(progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true));
                    } else {
                        if has_upd {
                            if let (Some(e), Some(u)) = (matched_src, upd_url) {
                                fg = fg.child(
                                    Button::new(s.i18n.tf("btn-update-ver", &[("ver", &e.pack_version)])).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                                        .state(if s.busy || (is_sel && locked) { State::Disabled } else { State::Rest })
                                        .on_press(move |st: &mut AppState| st.trigger(WorkerAction::InstallRegistryChannel(u.clone())))
                                        .build(k).key(format!("btn-pack-upd-{pi}")),
                                );
                            }
                        } else if matches!(upd_status, Some(PackUpdateExact::UpToDate)) {
                            fg = fg.child(
                                row().px(8.0).h(22.0).center().radius(999.0).fill(c.success.bg).border(1.0, c.success.border)
                                    .child(text(s.i18n.t("pkg-status-uptodate")).font(TextStyle { size: 10.5, weight: 700.0, ..k.ty.small_medium }).color(c.success.fg)),
                            );
                        }
                        if let Some(bm) = build_mismatch {
                            fg = fg.child(
                                row().px(8.0).h(22.0).center().radius(999.0).fill(c.warning.bg).border(1.0, c.warning.border)
                                    .child(text(bm).font(TextStyle { size: 10.5, weight: 600.0, ..k.ty.small_medium }).color(c.warning.fg)),
                            );
                        }
                        if !opt.ready_to_patch {
                            fg = fg.child(text(s.i18n.t("pkg-external-format")).font(k.ty.small).color(c.warning.fg));
                        }
                        let is_in_use = locked && is_sel;
                        fg = fg.child(
                            Button::new(if is_in_use { s.i18n.t("pkg-in-use") } else { s.i18n.t("set-remove") }).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                                .state(if can_rm { State::Rest } else { State::Disabled })
                                .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::DeletePackage { pack_id: pid_rm.clone(), name: pname_rm.clone() }))
                                .build(k).key(format!("btn-inst-rm-pkg-{pi}")),
                        );
                    }

                    let def_bdr = if is_sel { lt.accent_border } else if has_upd { c.warning.border } else { c.border_muted };
                    let mut card = col().key(format!("installed-pack-row-{pi}")).w_full().radius(lt.r_control).clip_rounded(lt.r_control)
                        .fill(if is_sel { lt.accent_bg } else { lt.inset_bg })
                        .border(1.0, progress::border_color(sp, def_bdr, &lt, k));
                    if let Some(p) = sp { card = card.child(progress::progress_bg_layer(p, &lt, k)); }
                    installed_group = installed_group.child(card.child(fg));
                }
            }

            let mut lang_root = col().w_full().gap(12.0).child(installed_group);

            // Group available catalog entries clearly by source_label (order-preserving)
            let uninstalled_src: Vec<_> = matching_src.into_iter().filter(|(_, e)| {
                !opts.iter().any(|o| o.pack_id.eq_ignore_ascii_case(&e.id))
            }).collect();
            if !uninstalled_src.is_empty() {
                let mut groups: Vec<(String, Vec<(usize, &crate::services::instance_service::RegistryEntry)>)> = Vec::new();
                for (ei, e) in uninstalled_src {
                    let grp_name = if e.source_label.trim().is_empty() { s.i18n.t("pcfg-available-title") } else { e.source_label.clone() };
                    if let Some((_, list)) = groups.iter_mut().find(|(g, _)| g.eq_ignore_ascii_case(&grp_name)) {
                        list.push((ei, e));
                    } else {
                        groups.push((grp_name, vec![(ei, e)]));
                    }
                }
                for (gi, (grp_name, items)) in groups.into_iter().enumerate() {
                    let mut cat_group = col().key(format!("pack-group-catalog-{gi}")).w_full().pt(4.0).gap(8.0)
                        .child(
                            row().w_full().center_y().gap(8.0)
                                .child(text(s.i18n.tf("pcfg-catalog-group", &[("source", &grp_name)])).font(k.ty.small_medium).color(c.text_base))
                                .child(
                                    row().px(7.0).h(18.0).center().radius(999.0).fill(c.layer_03)
                                        .child(text(items.len().to_string()).font(TextStyle { size: 10.0, weight: 700.0, ..k.ty.small_medium }).color(c.text_muted)),
                                ),
                        );
                    for (ei, e) in items {
                        let is_soon = e.is_coming_soon();
                        let ch_url = e.channel_url.clone();
                        let can_fetch = !is_soon && !s.busy && (ch_url.starts_with("https://") || ch_url.starts_with("file://")) && !ch_url.contains('<');
                        let sp = if is_soon { None } else { s.progress_for(&format!("pack:{ch_url}")) };
                        let by_auth = s.i18n.tf("meta-by-author", &[("author", &e.author)]);
                        let meta = if is_soon {
                            let base = format!("{by_auth} · {} -> {}", e.source_lang.to_uppercase(), e.target_lang.to_uppercase());
                            if e.description.trim().is_empty() { base } else { format!("{base} · {}", e.description.trim()) }
                        } else {
                            let bld_v = if e.target_game_version.is_empty() { "-" } else { &e.target_game_version };
                            format!("{by_auth} · {} -> {} · v{} · {}", e.source_lang.to_uppercase(), e.target_lang.to_uppercase(), e.pack_version, s.i18n.tf("meta-build", &[("ver", bld_v)]))
                        };
                        let (sub_txt, sub_col) = if let Some(p) = sp { (p.label.clone(), progress::palette(p.tone, &lt, k).fg) } else { (meta, c.text_muted) };
                        let mut fg = row().key(format!("inst-src-fg-{ei}")).w_full().px(12.0).py(10.0).center_y().gap(10.0)
                            .child(
                                col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                                    .child(text(e.name.clone()).font(k.ty.small_medium).color(if is_soon { c.text_muted } else { c.text_base }).w_full().truncate())
                                    .child(text(sub_txt).font(k.ty.small).color(sub_col).w_full().truncate()),
                            );
                        if let Some(p) = sp {
                            fg = fg.child(progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true));
                        } else if is_soon {
                            fg = fg.child(
                                row().key(format!("badge-inst-soon-{ei}")).px(10.0).h(26.0).center().radius(999.0)
                                    .fill(c.layer_03).border(1.0, c.border_muted)
                                    .child(text(s.i18n.t("pkg-status-soon")).font(TextStyle { size: 11.0, weight: 700.0, ..k.ty.small_medium }).color(c.text_muted)),
                            );
                        } else {
                            fg = fg.child(
                                Button::new(s.i18n.t("pkg-install")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                                    .state(if can_fetch { State::Rest } else { State::Disabled })
                                    .on_press(move |st: &mut AppState| st.trigger(WorkerAction::InstallRegistryChannel(ch_url.clone())))
                                    .build(k).key(format!("btn-inst-dl-{ei}")),
                            );
                        }
                        let mut card = col().key(format!("inst-src-entry-{ei}")).w_full().radius(lt.r_control).clip_rounded(lt.r_control)
                            .fill(lt.inset_bg).border(1.0, progress::border_color(sp, c.border_muted, &lt, k));
                        if let Some(p) = sp { card = card.child(progress::progress_bg_layer(p, &lt, k)); }
                        cat_group = cat_group.child(card.child(fg));
                    }
                    lang_root = lang_root.child(cat_group);
                }
            }
            ("packs-pane-languages", lang_root)
        }
        PackConfigTab::Sources => {
            let mut merged_list = col().w_full().gap(6.0);
            if cur.package_sources.is_empty() {
                merged_list = merged_list.child(text(s.i18n.t("set-src-empty")).font(k.ty.small).color(c.text_muted));
            } else {
                for (si, u) in cur.package_sources.iter().enumerate() {
                    let is_on = u.starts_with("https://");
                    let src_lbl = short_source_label(u);
                    merged_list = merged_list.child(
                        row().key(format!("inst-src-row-{si}")).w_full().px(11.0).py(8.0).radius(lt.r_control).center_y().gap(10.0)
                            .fill(lt.inset_bg).border(1.0, c.border_muted)
                            .child(row().px(7.0).h(20.0).center().radius(lt.r_chip).fill(if is_on { c.success.bg } else { c.info.bg }).child(text(if is_on { "HTTPS".to_string() } else { s.i18n.t("src-badge-local") }).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(if is_on { c.success.fg } else { c.info.fg })))
                            .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(text(src_lbl.clone()).font(k.ty.small_medium).color(c.text_base).w_full().truncate()).child(text(u.clone()).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()))
                            .child(Button::new(s.i18n.t("set-remove")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::RemoveInstanceSource { idx: si, label: src_lbl.clone() })).build(k).key(format!("btn-inst-rm-src-{si}"))),
                    );
                }
            }

            ("pcfg-pane-sources", col().w_full().gap(10.0)
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            input_box(
                                "inst-source-url", &s.registry_input,
                                TextStyle { size: 11.5, ..type_::BODY.mono() },
                                s.i18n.t("pcfg-tab-source"), s.i18n.t("pcfg-url-placeholder"),
                                34.0, 10.0, lt.r_control, c.bg_deep, k,
                                |st: &mut AppState| &mut st.registry_input,
                            ).grow(1.0).shrink(),
                        )
                        .child(Button::new(s.i18n.t("pkg-add-url")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.add_instance_source_url()).build(k).key("btn-inst-add-url"))
                        .child(Button::new(s.i18n.t("set-src-local-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::AddInstanceLocalSource)).build(k).key("btn-inst-add-local-src")),
                )
                .child(merged_list))
        }
        PackConfigTab::Import => {
            let unbound: Vec<_> = s.packages.iter().filter(|p| p.is_unbound()).collect();
            let import_sp = s.progress_for("pack:import");
            let (imp_desc, imp_col) = if let Some(p) = import_sp {
                (p.label.clone(), progress::palette(p.tone, &lt, k).fg)
            } else {
                (s.i18n.t("pkg-local-import-desc"), c.text_muted)
            };
            let mut imp_fg = row().key("direct-import-fg").w_full().padding(14.0).center_y().gap(12.0)
                .child(
                    col().grow(1.0).shrink().gap(3.0)
                        .child(text(s.i18n.t("pkg-local-import-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(imp_desc).font(k.ty.small).color(imp_col).wrap().w_full()),
                );
            if let Some(p) = import_sp {
                imp_fg = imp_fg.child(progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true));
            } else {
                imp_fg = imp_fg
                    .child(
                        Button::new(s.i18n.t("ov-import-pack")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                            .state(if s.busy { State::Disabled } else { State::Rest })
                            .on_press(|st: &mut AppState| st.trigger(WorkerAction::ImportPack)).build(k).key("btn-ov-import-pack"),
                    )
                    .child(
                        Button::new(s.i18n.t("set-open-packages")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                            .on_press(|st: &mut AppState| st.open_packages_root()).build(k).key("btn-pcfg-open-pkgs"),
                    );
            }
            let mut import_card = col().key("direct-import-card").w_full().radius(lt.r_card).clip_rounded(lt.r_card)
                .fill(lt.inset_bg).border(1.0, progress::border_color(import_sp, lt.accent_border, &lt, k));
            if let Some(p) = import_sp {
                import_card = import_card.child(progress::progress_bg_layer(p, &lt, k));
            }
            import_card = import_card.child(imp_fg);

            let fmt_card = |tag: &'static str, title: String, desc: String| {
                col().grow(1.0).shrink().min_w(0.0).padding(11.0).radius(lt.r_control).gap(5.0).fill(lt.inset_bg).border(1.0, c.border_muted)
                    .child(
                        row().w_full().center_y().gap(6.0)
                            .child(row().px(6.0).h(18.0).center().radius(lt.r_chip).fill(lt.accent_bg).child(text(tag).font(TextStyle { size: 9.5, weight: 700.0, ..type_::BODY.mono() }).color(lt.accent_fg)))
                            .child(text(title).font(k.ty.small_medium).color(c.text_base).shrink().min_w(0.0).truncate()),
                    )
                    .child(text(desc).font(TextStyle { size: 11.0, ..k.ty.small }).color(c.text_muted).wrap().w_full())
            };
            let mut panel = col().w_full().gap(12.0)
                .child(import_card)
                .child(
                    col().w_full().gap(8.0)
                        .child(text(s.i18n.t("pcfg-fmt-title")).font(k.ty.small_medium).color(c.text_muted))
                        .child(
                            row().w_full().gap(8.0)
                                .child(fmt_card("V2", s.i18n.t("pcfg-fmt-v2-title"), s.i18n.t("pcfg-fmt-v2-desc")))
                                .child(fmt_card("ZIP", s.i18n.t("pcfg-fmt-overlay-title"), s.i18n.tf("pcfg-fmt-overlay-desc", &[("data_dir", &cur.data_dir_name)])))
                                .child(fmt_card("JSON", s.i18n.t("pcfg-fmt-json-title"), s.i18n.t("pcfg-fmt-json-desc"))),
                        ),
                );
            if !unbound.is_empty() {
                let active_idx = s.active_idx;
                for (ui, pkg) in unbound.iter().enumerate() {
                    let pid = pkg.id.clone();
                    panel = panel.child(
                        row().key(format!("unbound-pkg-{ui}")).w_full().px(11.0).py(8.0).radius(lt.r_control).center_y().gap(8.0)
                            .fill(c.warning.bg).border(1.0, c.warning.border)
                            .child(text(format!("{} ({})", pkg.name, s.i18n.t("pkg-unbound"))).font(k.ty.small_medium).color(c.warning.fg).grow(1.0).shrink())
                            .child(
                                Button::new(s.i18n.tf("pkg-bind-to", &[("game", &cur.display_name)])).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                                    .state(if s.busy { State::Disabled } else { State::Rest })
                                    .on_press(move |st: &mut AppState| st.bind_package_to_game(&pid, active_idx)).build(k).key(format!("btn-bind-unbound-{ui}")),
                            ),
                    );
                }
            }
            ("pcfg-pane-import", panel)
        }
    };

    col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0)
        .child(sub_bar)
        .child(
            attach_drag_scroll(
                col().key("packs-list-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
                s, "packs-list-scroll", DragAxis::Y,
            ).child(
                col().key(pane_key).w_full().gap(10.0)
                    .transition(inner_tab_transition(s)).transition_motion(Curve::tween(0.15, Easing::EASE_OUT), Anim::INSTANT)
                    .child(body),
            ),
        )
}

/// Update-Safety Interlock Modal (prevents official updater from running on patched files).
pub fn push_update_warning_modal(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.update_modal_open { return; }
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let lang = s.report.patched_lang.as_deref().unwrap_or("TH").to_uppercase();
    let local_v = s.report.live_base_version.clone();
    let remote_v = s.report.remote_version.as_deref().map(str::to_string).unwrap_or_else(|| s.i18n.t("ver-newer"));
    let status_line = s.i18n.tf("modal-update-desc", &[("lang", &lang), ("local", &local_v), ("remote", &remote_v)]);

    let body = col().w_full().px(16.0).pb(16.0).gap(12.0)
        .child(
            glass_border(
                row().w_full().padding(12.0).radius(lt.r_control).gap(10.0).fill(c.warning.bg),
                s, 1.0, c.warning.border, Some(c.warning.border),
            )
                .child(svg_icon(&s.icons.alert_triangle, 16.0, c.warning.icon))
                .child(
                    col().grow(1.0).shrink().gap(4.0)
                        .child(text(status_line).font(k.ty.text_small_medium).color(c.warning.fg).wrap().w_full())
                        .child(text(s.i18n.t("modal-update-body")).font(k.ty.small).color(c.text_base).wrap().w_full()),
                ),
        )
        .child(
            row().w_full().gap(8.0)
                .child(spacer())
                .child(
                    Button::new(s.i18n.t("modal-cancel")).variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
                        .on_press(|st: &mut AppState| st.update_modal_open = false).build(k).key("btn-modal-cancel"),
                )
                .child(
                    Button::new(s.i18n.t("modal-restore-launch")).variant(ButtonVariant::Submit).control_size(ControlSize::Regular)
                        .state(if s.busy || s.report.game_running || s.report.launcher_running || s.report.stale_backup_mismatch || s.report.launcher_exe.is_none() { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| { st.update_modal_open = false; st.trigger(WorkerAction::RestoreAndLaunch); })
                        .build(k).key("btn-modal-restore-launch"),
                ),
        );

    rune_kit::Dialog::new("update-interlock", s.i18n.t("modal-update-title"))
        .open(true).fit().width(500.0)
        .on_close(|st: &mut AppState| st.update_modal_open = false)
        .child(body).build(k, layer);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfirmTone { Info, Warning, Danger }

/// Unified Confirmation Dialog for destructive, warning, and informational actions (single non-redundant callout box).
pub fn push_confirm_modal(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    let Some(ref action) = s.confirm_modal else { return; };
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let (title, msg, ok_lbl, tone) = match action {
        ConfirmAction::DeleteInstance { id, name } => {
            let pcnt = instance_service::count_exclusive_packages(&s.app_root, id).to_string();
            (
                s.i18n.t("cfm-del-inst-title"),
                s.i18n.tf("cfm-del-inst-body", &[("name", name), ("packs", &pcnt)]),
                s.i18n.t("cfm-del-inst-ok"), ConfirmTone::Danger,
            )
        }
        ConfirmAction::DeletePackage { name, .. } => (
            s.i18n.t("cfm-del-pkg-title"),
            s.i18n.tf("cfm-del-pkg-body", &[("name", name)]),
            s.i18n.t("cfm-del-pkg-ok"), ConfirmTone::Danger,
        ),
        ConfirmAction::RestoreOriginal => (
            s.i18n.t("cfm-restore-title"),
            s.i18n.t("cfm-restore-body"),
            s.i18n.t("cfm-restore-ok"), ConfirmTone::Warning,
        ),
        ConfirmAction::CleanBackup => (
            s.i18n.t("cfm-clean-bk-title"),
            s.i18n.t("cfm-clean-bk-body"),
            s.i18n.t("cfm-clean-bk-ok"), ConfirmTone::Danger,
        ),
        ConfirmAction::DiscardStaleBackup { backup_build, live_build } => (
            s.i18n.t("cfm-discard-stale-title"),
            s.i18n.tf("cfm-discard-stale-body", &[("bk_ver", backup_build), ("live_ver", live_build)]),
            s.i18n.t("cfm-discard-stale-ok"), ConfirmTone::Warning,
        ),
        ConfirmAction::CleanLegacyBackup => (
            s.i18n.t("cfm-clean-legacy-title"),
            s.i18n.t("cfm-clean-legacy-body"),
            s.i18n.t("cfm-clean-legacy-ok"), ConfirmTone::Danger,
        ),
        ConfirmAction::ResetCustomizations => (
            s.i18n.t("cfm-reset-custom-title"),
            s.i18n.t("cfm-reset-custom-body"),
            s.i18n.t("cfm-reset-custom-ok"), ConfirmTone::Danger,
        ),
        ConfirmAction::ResetAppSettings => (
            s.i18n.t("cfm-reset-set-title"),
            s.i18n.t("cfm-reset-set-body"),
            s.i18n.t("cfm-reset-set-ok"), ConfirmTone::Danger,
        ),
        ConfirmAction::RemoveCatalogSource { label, .. } => (
            s.i18n.t("cfm-rm-cat-src-title"),
            s.i18n.tf("cfm-rm-cat-src-body", &[("name", label)]),
            s.i18n.t("set-remove"), ConfirmTone::Danger,
        ),
        ConfirmAction::RemoveInstanceSource { label, .. } => (
            s.i18n.t("cfm-rm-inst-src-title"),
            s.i18n.tf("cfm-rm-inst-src-body", &[("name", label)]),
            s.i18n.t("set-remove"), ConfirmTone::Danger,
        ),
        ConfirmAction::RemoveAddonSource { label, .. } => (
            s.i18n.t("cfm-rm-addon-src-title"),
            s.i18n.tf("cfm-rm-addon-src-body", &[("name", label)]),
            s.i18n.t("set-remove"), ConfirmTone::Danger,
        ),
        ConfirmAction::InstallAddon(addon) => (
            s.i18n.t("cfm-install-addon-title"),
            s.i18n.tf("cfm-install-addon-body", &[
                ("name", &addon.name),
                ("ver", &addon.version),
            ]),
            s.i18n.t("cfm-install-addon-ok"), ConfirmTone::Info,
        ),
        ConfirmAction::UninstallAddon { name, .. } => (
            s.i18n.t("cfm-uninst-addon-title"),
            s.i18n.tf("cfm-uninst-addon-body", &[("name", name)]),
            s.i18n.t("cfm-uninst-addon-ok"), ConfirmTone::Danger,
        ),
        ConfirmAction::PatchBuildMismatch { pack_name, pack_build, game_build, is_pack_older, is_binary_overlay, convert_via_addon, .. } => {
            if *is_binary_overlay {
                match convert_via_addon {
                    Some((addon_id, true)) => (
                        s.i18n.t("cfm-mismatch-title"),
                        s.i18n.tf("cfm-mismatch-overlay-convert", &[("pack", pack_name), ("pack_ver", pack_build), ("game_ver", game_build), ("addon", addon_id)]),
                        s.i18n.t("cfm-mismatch-convert-ok"),
                        ConfirmTone::Warning,
                    ),
                    Some((addon_id, false)) => (
                        s.i18n.t("cfm-mismatch-title"),
                        s.i18n.tf("cfm-mismatch-overlay-install-addon", &[("pack", pack_name), ("pack_ver", pack_build), ("game_ver", game_build), ("addon", addon_id)]),
                        s.i18n.t("cfm-mismatch-install-ok"),
                        ConfirmTone::Warning,
                    ),
                    None => (
                        s.i18n.t("cfm-mismatch-title"),
                        s.i18n.tf("cfm-mismatch-overlay", &[("pack", pack_name), ("pack_ver", pack_build), ("game_ver", game_build)]),
                        s.i18n.t("cfm-mismatch-ok"),
                        ConfirmTone::Danger,
                    ),
                }
            } else {
                (
                    s.i18n.t("cfm-mismatch-title"),
                    s.i18n.tf(
                        if *is_pack_older { "cfm-mismatch-older" } else { "cfm-mismatch-newer" },
                        &[("pack", pack_name), ("pack_ver", pack_build), ("game_ver", game_build)],
                    ),
                    s.i18n.t("cfm-mismatch-ok"),
                    ConfirmTone::Warning,
                )
            }
        }
        ConfirmAction::SwitchLanguagePack { pack_name, .. } => (
            s.i18n.t("cfm-switch-pack-title"),
            s.i18n.tf("cfm-switch-pack-body", &[("name", pack_name)]),
            s.i18n.t("cfm-switch-pack-ok"), ConfirmTone::Warning,
        ),
        ConfirmAction::ChangeStorageDir(new_dir) => (
            s.i18n.t("cfm-storage-change-title"),
            s.i18n.tf("cfm-storage-change-body", &[("path", &new_dir.display().to_string())]),
            s.i18n.t("cfm-storage-change-ok"), ConfirmTone::Info,
        ),
        ConfirmAction::ResetStorageDir => (
            s.i18n.t("cfm-storage-reset-title"),
            s.i18n.t("cfm-storage-reset-body"),
            s.i18n.t("cfm-storage-reset-ok"), ConfirmTone::Warning,
        ),
        ConfirmAction::WipeAllAppData { blockers } => {
            if blockers.is_empty() {
                (
                    s.i18n.t("cfm-wipe-title"),
                    s.i18n.t("cfm-wipe-body"),
                    s.i18n.t("cfm-wipe-ok"), ConfirmTone::Danger,
                )
            } else {
                let list = blockers.iter().map(|b| format!("- {b}")).collect::<Vec<_>>().join("\n");
                (
                    s.i18n.t("cfm-wipe-blocked-title"),
                    s.i18n.tf("cfm-wipe-blocked-body", &[("list", &list)]),
                    s.i18n.t("cfm-wipe-ok"), ConfirmTone::Warning,
                )
            }
        }
    };
    let ok_blocked = matches!(
        s.confirm_modal.as_ref(),
        Some(ConfirmAction::WipeAllAppData { blockers }) if !blockers.is_empty()
    ) || matches!(
        s.confirm_modal.as_ref(),
        Some(ConfirmAction::PatchBuildMismatch { is_binary_overlay: true, convert_via_addon: None, .. })
    );
    let (pal, ico) = match tone {
        ConfirmTone::Info => (c.info, &s.icons.info_circle),
        ConfirmTone::Warning => (c.warning, &s.icons.alert_triangle),
        ConfirmTone::Danger => (c.danger, &s.icons.alert_triangle),
    };
    let ok_disabled = s.busy || ok_blocked;
    let ok_btn = if tone == ConfirmTone::Danger {
        row().key("btn-confirm-ok").px(14.0).h(32.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(if ok_disabled { c.layer_03 } else { c.danger.bg })
            .hover_fill(if ok_disabled { c.layer_03 } else { Color::p3a(0.36, 0.11, 0.14, 1.0) })
            .border(1.0, if ok_disabled { c.border_muted } else { c.danger.border })
            .motion(motion::SNAPPY).focusable(!ok_disabled)
            .on_press(|st: &mut AppState| st.accept_confirm_modal())
            .child(text(ok_lbl).font(TextStyle { size: 12.5, weight: 600.0, ..k.ty.text_small_medium }).color(if ok_disabled { c.text_faint } else { c.danger.fg }))
    } else {
        Button::new(ok_lbl).variant(ButtonVariant::Submit).control_size(ControlSize::Regular)
            .state(if ok_disabled { State::Disabled } else { State::Rest })
            .on_press(|st: &mut AppState| st.accept_confirm_modal())
            .build(k).key("btn-confirm-ok")
    };

    let body = col().w_full().px(16.0).pb(16.0).gap(12.0)
        .child(
            glass_border(
                row().w_full().padding(12.0).radius(lt.r_control).gap(10.0).fill(pal.bg),
                s, 1.0, pal.border, Some(pal.border),
            )
                .child(svg_icon(ico, 16.0, pal.icon))
                .child(text(msg).font(k.ty.small).color(c.text_base).wrap().grow(1.0).shrink()),
        )
        .child(
            row().w_full().gap(8.0)
                .child(spacer())
                .child(
                    Button::new(s.i18n.t("modal-cancel")).variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
                        .on_press(|st: &mut AppState| st.cancel_confirm_modal()).build(k).key("btn-confirm-cancel"),
                )
                .child(ok_btn),
        );

    rune_kit::Dialog::new("confirm-action-modal", title)
        .open(true).fit().width(480.0)
        .on_close(|st: &mut AppState| st.cancel_confirm_modal())
        .child(body).build(k, layer);
}

pub fn push_third_party_risk_modal(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if s.third_party_risk_modal.is_none() { return; }
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let checked = s.third_party_risk_checked;

    let bullet = |txt: String| {
        row().w_full().gap(8.0)
            .child(el().mt(5.0).size(5.0, 5.0).radius(2.5).fill(c.warning.icon))
            .child(text(txt).font(k.ty.small).color(c.text_base).wrap().grow(1.0).shrink().min_w(0.0))
    };

    let check_box = row()
        .size(18.0, 18.0).center().radius(lt.r_chip.min(5.0))
        .fill(if checked { lt.accent_solid } else { c.bg_deep })
        .border(1.5, if checked { lt.accent_border } else { c.border_strong });
    let check_box = if checked {
        check_box.child(svg_icon(&s.icons.check_circle, 13.0, Color::WHITE))
    } else {
        check_box
    };

    let checkbox_row = row()
        .key("btn-eula-risk-check").w_full().px(12.0).py(10.0).radius(lt.r_control).center_y().gap(10.0)
        .fill(if checked { lt.accent_bg } else { lt.inset_bg })
        .hover_fill(if checked { lt.accent_bg } else { c.hover })
        .border(1.0, if checked { lt.accent_border } else { c.border_strong })
        .motion(motion::SNAPPY).focusable(true)
        .on_press(|st: &mut AppState| st.toggle_third_party_risk_checked())
        .child(check_box)
        .child(text(s.i18n.t("eula-risk-checkbox")).font(k.ty.small_medium).color(c.text_base).wrap().grow(1.0).shrink().min_w(0.0));

    let accept_btn = Button::new(s.i18n.t("eula-risk-accept"))
        .variant(ButtonVariant::Submit).control_size(ControlSize::Regular)
        .state(if checked { State::Rest } else { State::Disabled })
        .on_press(|st: &mut AppState| st.accept_third_party_risk_modal())
        .build(k).key("btn-eula-risk-accept");

    let body = col().key("eula-risk-modal-body").w_full().px(18.0).pb(18.0).gap(12.0)
        .child(
            glass_border(
                col().w_full().padding(14.0).radius(lt.r_control).gap(10.0).fill(c.warning.bg),
                s, 1.0, c.warning.border, Some(c.warning.border),
            )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(svg_icon(&s.icons.alert_triangle, 16.0, c.warning.icon))
                        .child(text(s.i18n.t("eula-risk-lead")).font(k.ty.text_small_medium).color(c.warning.fg).wrap().grow(1.0).shrink().min_w(0.0)),
                )
                .child(bullet(s.i18n.t("eula-risk-point-sandbox")))
                .child(bullet(s.i18n.t("eula-risk-point-unverified")))
                .child(bullet(s.i18n.t("eula-risk-point-responsibility"))),
        )
        .child(checkbox_row)
        .child(
            row().w_full().gap(8.0)
                .child(spacer())
                .child(
                    Button::new(s.i18n.t("modal-cancel")).variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
                        .on_press(|st: &mut AppState| st.cancel_third_party_risk_modal()).build(k).key("btn-eula-risk-cancel"),
                )
                .child(accept_btn),
        );

    rune_kit::Dialog::new("third-party-risk-modal", s.i18n.t("eula-risk-title"))
        .open(true).fit().width(520.0)
        .on_close(|st: &mut AppState| st.cancel_third_party_risk_modal())
        .child(body).build(k, layer);
}
