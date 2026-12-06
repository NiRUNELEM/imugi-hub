use crate::gui::progress::{self, ProgressTone, SurfaceProgress};
use crate::gui::theme::{self, LiveTheme};
use crate::gui::views::{attach_drag_scroll, browser_tab, glass_border, inner_tab_transition, input_box, scale_transition};
use crate::gui::{AddonManagerTab, AppState, CatalogTab, ConfirmAction, DragAxis, InstanceTab, PendingThirdPartyAction, PoolFilter, WorkerAction};
use crate::instance::GameInstance;
use crate::services::addon_service::{self, AddonManifest};
use crate::services::catalog_service::{self, CatalogRecipeSummary};
use crate::services::local_repo::DEFAULT_LOCAL_REPO_NAME;
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Easing, El, ScrollSpec, SurfaceFit, TextStyle, Transition, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit, State};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Instance Manager:
/// - Standalone Updates page when `s.catalog_updates_view == true` (no top tab bar).
/// - Standard view: `[ Instances | Installed ]` left, `[ + Create / Import ]` right.
pub fn new_instance_view(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let updates = find_updatable_instances(s);

    if s.catalog_updates_view {
        return attach_drag_scroll(
            col().key("cat-updates-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
            s, "cat-updates-scroll", DragAxis::Y,
        )
            .child(
                col().key("cat-list-updates").w_full().pb(14.0)
                    .transition(inner_tab_transition(s))
                    .transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT)
                    .child(updates_list_panel(s, &updates, &lt, k)),
            );
    }

    let tab_btn = |key: &'static str, label: String, tab: CatalogTab| {
        browser_tab(key, "cat-tab-pill", label, None, s.catalog_tab == tab, 34.0, &lt, k, move |st: &mut AppState| st.catalog_tab = tab)
    };

    let create_tab = browser_tab(
        "nav-cat-create", "cat-create-pill", format!("+ {}", s.i18n.t("cat-nav-my")),
        None, s.catalog_tab == CatalogTab::CreateImport, 34.0, &lt, k,
        |st: &mut AppState| st.catalog_tab = CatalogTab::CreateImport,
    );

    let top_tabs = glass_border(
        row().key("cat-top-tab-bar").w_full().px(8.0).py(4.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(4.0)
            .fill(lt.panel_bg).backdrop_blur(lt.blur_sigma)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(tab_btn("nav-cat-instances", s.i18n.t("cat-nav-instances"), CatalogTab::Instances))
        .child(tab_btn("nav-cat-installed", s.i18n.t("cat-nav-installed"), CatalogTab::Installed))
        .child(spacer())
        .child(create_tab);

    let body = if s.catalog_tab == CatalogTab::CreateImport {
        col().key("cat-view-create").w_full().grow(1.0).shrink().min_h(0.0)
            .transition(Transition::none())
            .child(create_import_panel(s, &lt, k))
    } else {
        let q = s.catalog_search.text.trim().to_ascii_lowercase();
        let sidebar = pool_sidebar(s, &lt, k);
        let (sub_key, list_content) = match s.catalog_tab {
            CatalogTab::Instances => ("cat-list-instances", catalog_list_panel(s, &q, &lt, k)),
            CatalogTab::Installed => ("cat-list-installed", installed_list_panel(s, &q, &lt, k)),
            CatalogTab::CreateImport => unreachable!(),
        };
        row().key("cat-view-browse").w_full().grow(1.0).shrink().min_h(0.0).gap(14.0)
            .transition(Transition::none())
            .child(sidebar)
            .child(
                attach_drag_scroll(
                    col().key("cat-body-scroll").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
                    s, "cat-body-scroll", DragAxis::Y,
                )
                    .child(
                        col().key(sub_key).w_full().pb(14.0)
                            .transition(inner_tab_transition(s))
                            .transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT)
                            .child(list_content),
                    ),
            )
    };

    col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0).transition(Transition::none()).child(top_tabs).child(body)
}

pub fn find_updatable_instances(s: &AppState) -> Vec<(&GameInstance, &CatalogRecipeSummary)> {
    let mut out = Vec::new();
    for inst in &s.instances {
        if let Some(rec) = s.catalog_recipes.iter().find(|r| r.matches_instance(inst)) {
            let cur_v = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.as_str() };
            if catalog_service::compare_pack_versions(cur_v, &rec.recipe_version) == Ordering::Less {
                out.push((inst, rec));
            }
        }
    }
    out
}

pub fn find_updatable_addons(s: &AppState) -> Vec<(&AddonManifest, &AddonManifest)> {
    let mut out = Vec::new();
    for inst in &s.installed_addons {
        if let Some(avail) = s.available_addons.iter().find(|a| a.id.eq_ignore_ascii_case(&inst.id) && addon_service::has_addon_update(inst, a)) {
            out.push((inst, avail));
        }
    }
    out
}

/// Dedicated `Add-on Manager` page (`Route::AddonManager`):
/// Mirrors Instance Manager layout (`Add-ons | Installed` left, `+ Import .zip` right, standalone Updates page when > 1 updates).
pub fn addon_manager_view(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let updates = find_updatable_addons(s);
    let global_busy = s.busy || addon_service::any_addon_or_io_busy();

    if s.addon_updates_view {
        let mut list = col().w_full().gap(10.0);
        if updates.is_empty() {
            list = list.child(
                glass_border(
                    col().w_full().py(32.0).px(20.0).radius(lt.r_card).center().fill(lt.panel_bg)
                        .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
                    s, 1.0, c.border_base, None,
                )
                    .child(text(s.i18n.t("addon-no-updates")).font(k.ty.text_small_medium).color(c.text_muted)),
            );
        } else {
            for (ui, (inst, avail)) in updates.iter().enumerate() {
                let sp = s.progress_for(&format!("addon:{}", avail.id));
                let avail_cl = (*avail).clone();
                let row_busy = global_busy || addon_service::is_addon_busy(&avail.id);
                let (sub_txt, sub_col) = if let Some(p) = sp {
                    (p.label.clone(), progress::palette(p.tone, &lt, k).fg)
                } else {
                    (format!("v{} -> v{} · {}", inst.version, avail.version, avail.source_label), c.warning.fg)
                };
                let mut fg = row().key(format!("addon-upd-fg-{ui}")).w_full().padding(12.0).center_y().gap(12.0);
                if let Some(ico) = s.addon_icon_for(&inst.id) {
                    fg = fg.child(
                        el().size(42.0, 42.0).radius(lt.r_control).clip_rounded(lt.r_control)
                            .border(1.0, c.border_strong).pixels_fit(ico.pixels(), SurfaceFit::Fill),
                    );
                }
                fg = fg.child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(inst.name.clone()).font(k.ty.text_small_medium).color(c.text_base).w_full().truncate())
                        .child(text(sub_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(sub_col).w_full().truncate()),
                );
                if let Some(p) = sp {
                    fg = fg.child(progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true));
                } else {
                    fg = fg.child(
                        Button::new(s.i18n.tf("btn-update-ver", &[("ver", &avail.version)])).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                            .state(if row_busy { State::Disabled } else { State::Rest })
                            .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::InstallAddon(avail_cl.clone())))
                            .build(k).key(format!("btn-addon-upd-row-{ui}")),
                    );
                }
                let mut card = glass_border(
                    col().key(format!("addon-upd-row-{ui}")).w_full().radius(lt.r_card).clip_rounded(lt.r_card).fill(lt.panel_bg),
                    s, 1.0, progress::border_color(sp, c.warning.border, &lt, k), Some(c.warning.border),
                );
                if let Some(p) = sp { card = card.child(progress::progress_bg_layer(p, &lt, k)); }
                list = list.child(card.child(fg));
            }
        }
        return attach_drag_scroll(
            col().key("addon-updates-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
            s, "addon-updates-scroll", DragAxis::Y,
        )
            .child(
                col().key("addon-list-updates").w_full().pb(14.0)
                    .transition(inner_tab_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT)
                    .child(list),
            );
    }

    let tab_btn = |key: &'static str, label: String, tab: AddonManagerTab| {
        browser_tab(key, "addon-tab-pill", label, None, s.addon_mgr_tab == tab, 34.0, &lt, k, move |st: &mut AppState| st.addon_mgr_tab = tab)
    };

    let top_tabs = glass_border(
        row().key("addon-top-tab-bar").w_full().px(8.0).py(4.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(4.0)
            .fill(lt.panel_bg).backdrop_blur(lt.blur_sigma)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(tab_btn("nav-addon-catalog", s.i18n.t("addon-tab-catalog"), AddonManagerTab::Addons))
        .child(tab_btn("nav-addon-installed", s.i18n.t("cat-nav-installed"), AddonManagerTab::Installed))
        .child(spacer())
        .child(
            input_box(
                "addon-search-input", &s.addon_search,
                TextStyle { size: 12.0, ..k.ty.text_small },
                s.i18n.t("addon-search-placeholder"), s.i18n.t("addon-search-placeholder"),
                30.0, 10.0, lt.r_control, c.bg_deep, k,
                |st: &mut AppState| &mut st.addon_search,
            ).w(220.0),
        )
        .child(
            Button::new(format!("+ {}", s.i18n.t("addon-import-zip"))).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                .state(if global_busy { State::Disabled } else { State::Rest })
                .on_press(|st: &mut AppState| st.gate_third_party_action(PendingThirdPartyAction::Worker(WorkerAction::ImportLocalAddonZip)))
                .build(k).key("btn-import-addon-zip"),
        );

    let q = s.addon_search.text.trim().to_ascii_lowercase();
    let (pane_key, list_el) = match s.addon_mgr_tab {
        AddonManagerTab::Addons => {
            let filtered: Vec<_> = s.available_addons.iter().enumerate()
                .filter(|(_, a)| q.is_empty() || a.name.to_ascii_lowercase().contains(&q) || a.id.to_ascii_lowercase().contains(&q) || a.description.to_ascii_lowercase().contains(&q))
                .collect();
            let mut list = col().w_full().gap(10.0);
            if filtered.is_empty() {
                list = list.child(
                    glass_border(
                        col().w_full().py(32.0).px(20.0).radius(lt.r_card).center().fill(lt.panel_bg)
                            .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
                        s, 1.0, c.border_base, None,
                    )
                        .child(text(s.i18n.t("addon-available-empty")).font(k.ty.text_small_medium).color(c.text_muted)),
                );
            } else {
                for (ai, addon) in filtered {
                    let installed = s.installed_addons.iter().find(|i| i.id.eq_ignore_ascii_case(&addon.id));
                    let has_upd = installed.is_some_and(|i| addon_service::has_addon_update(i, addon));
                    let sp = s.progress_for(&format!("addon:{}", addon.id));
                    let author_s = if addon.author.trim().is_empty() { String::new() } else { format!(" · {}", addon.author) };
                    let meta = format!("v{}{author_s} · {}", addon.version, addon.source_label);
                    let (sub_txt, sub_col) = if let Some(p) = sp {
                        (p.label.clone(), progress::palette(p.tone, &lt, k).fg)
                    } else {
                        (meta, c.text_muted)
                    };
                    let addon_cl = addon.clone();
                    let row_busy = global_busy || addon_service::is_addon_busy(&addon.id);
                    let mut fg = row().key(format!("addon-avail-fg-{ai}")).w_full().padding(12.0).center_y().gap(12.0);
                    if let Some(ico) = s.addon_icon_for(&addon.id) {
                        fg = fg.child(
                            el().size(42.0, 42.0).radius(lt.r_control).clip_rounded(lt.r_control)
                                .border(1.0, c.border_strong).pixels_fit(ico.pixels(), SurfaceFit::Fill),
                        );
                    }
                    fg = fg.child(
                        col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                            .child(text(addon.name.clone()).font(k.ty.text_small_medium).color(c.text_base).w_full().truncate())
                            .child(text(sub_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(sub_col).w_full().truncate())
                            .child(text(addon.description.clone()).font(TextStyle { size: 11.0, ..k.ty.small }).color(c.text_faint).wrap().w_full()),
                    );
                    if let Some(p) = sp {
                        fg = fg.child(progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true));
                    } else if has_upd {
                        fg = fg.child(
                            Button::new(s.i18n.tf("btn-update-ver", &[("ver", &addon.version)]))
                                .variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                                .state(if row_busy { State::Disabled } else { State::Rest })
                                .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::InstallAddon(addon_cl.clone())))
                                .build(k).key(format!("btn-addon-install-{ai}")),
                        );
                    } else if let Some(inst_a) = installed {
                        let aid = inst_a.id.clone();
                        fg = fg.child(
                            Button::new(s.i18n.t("addon-open-tool")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                                .state(if s.busy { State::Disabled } else { State::Rest })
                                .on_press(move |st: &mut AppState| st.open_tool_by_id(&aid))
                                .build(k).key(format!("btn-addon-open-cat-{ai}")),
                        );
                    } else {
                        fg = fg.child(
                            Button::new(s.i18n.t("addon-install")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                                .state(if row_busy { State::Disabled } else { State::Rest })
                                .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::InstallAddon(addon_cl.clone())))
                                .build(k).key(format!("btn-addon-install-{ai}")),
                        );
                    }
                    let def_bdr = if has_upd { c.warning.border } else { c.border_base };
                    let mut item = glass_border(
                        col().key(format!("addon-avail-{ai}")).w_full().radius(lt.r_card).clip_rounded(lt.r_card).fill(lt.panel_bg),
                        s, 1.0, progress::border_color(sp, def_bdr, &lt, k), has_upd.then_some(c.warning.border),
                    );
                    if let Some(p) = sp { item = item.child(progress::progress_bg_layer(p, &lt, k)); }
                    list = list.child(item.child(fg));
                }
            }
            ("addon-list-catalog", list)
        }
        AddonManagerTab::Installed => {
            let filtered: Vec<_> = s.installed_addons.iter().enumerate()
                .filter(|(_, a)| q.is_empty() || a.name.to_ascii_lowercase().contains(&q) || a.id.to_ascii_lowercase().contains(&q) || a.description.to_ascii_lowercase().contains(&q))
                .collect();
            let mut list = col().w_full().gap(10.0);
            if filtered.is_empty() {
                list = list.child(
                    glass_border(
                        col().w_full().py(32.0).px(20.0).radius(lt.r_card).center().fill(lt.panel_bg)
                            .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
                        s, 1.0, c.border_base, None,
                    )
                        .child(text(s.i18n.t("addon-installed-empty")).font(k.ty.text_small_medium).color(c.text_muted)),
                );
            } else {
                for (ai, addon) in filtered {
                    let sp = s.progress_for(&format!("addon:{}", addon.id));
                    let ready = addon_service::is_addon_ready(&s.app_root, addon);
                    let avail_upd = s.available_addons.iter()
                        .find(|a| a.id.eq_ignore_ascii_case(&addon.id) && addon_service::has_addon_update(addon, a));
                    let engines_s = if addon.engines.is_empty() { String::new() } else { format!(" · {}", addon.engines.join(", ")) };
                    let author_s = if addon.author.trim().is_empty() { String::new() } else { format!(" · {}", addon.author) };
                    let meta = format!("v{}{author_s}{engines_s}", addon.version);
                    let (sub_txt, sub_col) = if let Some(p) = sp {
                        (p.label.clone(), progress::palette(p.tone, &lt, k).fg)
                    } else if !ready {
                        (s.i18n.tf("addon-missing-bin", &[("exe", &addon.exe_rel)]), c.warning.fg)
                    } else {
                        (meta, c.text_muted)
                    };
                    let row_busy = global_busy || addon_service::is_addon_busy(&addon.id);
                    let mut fg = row().key(format!("addon-inst-fg-{ai}")).w_full().padding(12.0).center_y().gap(12.0);
                    if let Some(ico) = s.addon_icon_for(&addon.id) {
                        fg = fg.child(
                            el().key(format!("addon-inst-icon-{ai}")).size(42.0, 42.0).radius(lt.r_control).clip_rounded(lt.r_control)
                                .border(1.0, c.border_strong).pixels_fit(ico.pixels(), SurfaceFit::Fill),
                        );
                    }
                    fg = fg.child(
                        col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                            .child(text(addon.name.clone()).font(k.ty.text_small_medium).color(c.text_base).w_full().truncate())
                            .child(text(sub_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(sub_col).w_full().truncate())
                            .child(text(addon.description.clone()).font(TextStyle { size: 11.0, ..k.ty.small }).color(c.text_faint).wrap().w_full()),
                    );
                    if let Some(p) = sp {
                        fg = fg.child(progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true));
                    } else {
                        if let Some(upd) = avail_upd {
                            let upd_cl = upd.clone();
                            fg = fg.child(
                                Button::new(s.i18n.tf("btn-update-ver", &[("ver", &upd.version)]))
                                    .variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                                    .state(if row_busy { State::Disabled } else { State::Rest })
                                    .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::InstallAddon(upd_cl.clone())))
                                    .build(k).key(format!("btn-addon-upd-{ai}")),
                            );
                        }
                        if ready {
                            let aid = addon.id.clone();
                            fg = fg.child(
                                Button::new(s.i18n.t("addon-open-tool")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                                    .state(if s.busy { State::Disabled } else { State::Rest })
                                    .on_press(move |st: &mut AppState| st.open_tool_by_id(&aid))
                                    .build(k).key(format!("btn-addon-open-{ai}")),
                            );
                        }
                        let (aid_rm, aname_rm) = (addon.id.clone(), addon.name.clone());
                        fg = fg.child(
                            Button::new(s.i18n.t("addon-uninstall")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                .state(if row_busy { State::Disabled } else { State::Rest })
                                .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::UninstallAddon { id: aid_rm.clone(), name: aname_rm.clone() }))
                                .build(k).key(format!("btn-addon-rm-{ai}")),
                        );
                    }
                    let mut item = glass_border(
                        col().key(format!("addon-inst-{ai}")).w_full().radius(lt.r_card).clip_rounded(lt.r_card).fill(lt.panel_bg),
                        s, 1.0, progress::border_color(sp, c.border_base, &lt, k), None,
                    );
                    if let Some(p) = sp { item = item.child(progress::progress_bg_layer(p, &lt, k)); }
                    list = list.child(item.child(fg));
                }
            }
            ("addon-list-installed", list)
        }
    };

    col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0)
        .transition(Transition::none())
        .child(top_tabs)
        .child(
        attach_drag_scroll(
            col().key("addon-body-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
            s, "addon-body-scroll", DragAxis::Y,
        )
            .child(
                col().key(pane_key).w_full().pb(14.0)
                    .transition(inner_tab_transition(s))
                    .transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT)
                    .child(list_el),
            ),
    )
}

fn instance_group_info(s: &AppState, inst: &GameInstance) -> (String, bool) {
    if !inst.source_repo.trim().is_empty() {
        let is_loc = s.local_repos.iter().any(|r| r.name.eq_ignore_ascii_case(&inst.source_repo))
            || s.catalog_recipes.iter().find(|r| r.source_label.eq_ignore_ascii_case(&inst.source_repo)).is_none_or(|r| r.source_is_local);
        return (inst.source_repo.clone(), is_loc);
    }
    if let Some(rec) = s.catalog_recipes.iter().find(|r| r.matches_instance(inst)) {
        return (if rec.source_label.is_empty() { DEFAULT_LOCAL_REPO_NAME.into() } else { rec.source_label.clone() }, rec.source_is_local);
    }
    (DEFAULT_LOCAL_REPO_NAME.into(), true)
}

fn matches_pool(filter: &PoolFilter, label: &str, is_local: bool) -> bool {
    match filter {
        PoolFilter::All => true,
        PoolFilter::AllLocal => is_local,
        PoolFilter::Group(want) => label.eq_ignore_ascii_case(want),
    }
}

/// Lutris-style Left Sidebar: Search box + `All` + `LOCAL LIBRARIES` + `ONLINE SOURCES`.
fn pool_sidebar(s: &AppState, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let mut local_groups: BTreeMap<String, ()> = BTreeMap::new();
    let mut online_groups: BTreeMap<String, ()> = BTreeMap::new();
    for lr in &s.local_repos { local_groups.insert(lr.name.clone(), ()); }

    let mut tally = |lbl: String, is_loc: bool| {
        if is_loc { local_groups.insert(lbl, ()); }
        else { online_groups.insert(lbl, ()); }
    };
    match s.catalog_tab {
        CatalogTab::Instances => {
            for r in &s.catalog_recipes {
                let lbl = if r.source_label.is_empty() { DEFAULT_LOCAL_REPO_NAME.into() } else { r.source_label.clone() };
                tally(lbl, r.source_is_local);
            }
        }
        CatalogTab::Installed => {
            for inst in &s.instances { let (lbl, is_loc) = instance_group_info(s, inst); tally(lbl, is_loc); }
        }
        CatalogTab::CreateImport => {}
    }

    let pool_row = |key: String, label: String, target: PoolFilter| {
        let active = s.pool_filter == target;
        let bar = if active {
            el().key("pool-active-bar").w(3.0).h(16.0).radius(2.0).fill(lt.accent_fg)
                .matched("pool-pill").matched_in_place().matched_motion(motion::REFLOW)
        } else {
            el().w(3.0).h(16.0).fill(Color::TRANSPARENT)
        };
        row().key(key).w_full().h(32.0).pl(6.0).pr(10.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(if active { Color::p3a(1.0, 1.0, 1.0, 0.04) } else { Color::TRANSPARENT })
            .hover_fill(if active { Color::p3a(1.0, 1.0, 1.0, 0.055) } else { c.hover })
            .motion(motion::SNAPPY).press_scale(0.985).focusable(true)
            .on_press(move |st: &mut AppState| st.pool_filter = target.clone())
            .child(bar)
            .child(text(label).font(TextStyle { size: 12.0, weight: 600.0, ..k.ty.small_medium }).color(if active { c.text_base } else { c.text_muted }).grow(1.0).shrink().min_w(0.0).truncate())
    };

    let mut scroll_list = attach_drag_scroll(
        col().key("cat-pool-sidebar-scroll").w_full().grow(1.0).shrink().min_h(0.0).gap(4.0).scroll(ScrollSpec { stick_bottom: false }),
        s, "cat-pool-sidebar-scroll", DragAxis::Y,
    )
        .child(pool_row("pool-all".into(), s.i18n.t("cat-pool-all"), PoolFilter::All))
        .child(Divider::horizontal().build(k).key("pool-div-local"))
        .child(text(s.i18n.t("cat-pool-sec-local")).key("pool-hdr-local").font(TextStyle { size: 10.0, weight: 700.0, ..k.ty.small_medium }).color(c.text_faint).px(6.0))
        .child(pool_row("pool-all-local".into(), s.i18n.t("cat-pool-all-local"), PoolFilter::AllLocal));

    let item_tr = if s.settings.appearance.page_transitions {
        Transition::opacity()
    } else {
        Transition::none()
    };
    let item_delay = if s.settings.appearance.page_transitions { 0.08 } else { 0.0 };
    for (name, _cnt) in local_groups {
        let row_key = format!("pool-loc-{name}");
        scroll_list = scroll_list.child(
            pool_row(row_key, name.clone(), PoolFilter::Group(name))
                .transition(item_tr).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
                .enter_delay(item_delay),
        );
    }
    scroll_list = scroll_list
        .child(Divider::horizontal().build(k).key("pool-div-online"))
        .child(text(s.i18n.t("cat-pool-sec-online")).key("pool-hdr-online").font(TextStyle { size: 10.0, weight: 700.0, ..k.ty.small_medium }).color(c.text_faint).px(6.0));
    if online_groups.is_empty() {
        scroll_list = scroll_list.child(
            text(s.i18n.t("cat-pool-empty-online")).key("pool-empty-online").font(k.ty.small).color(c.text_faint).px(8.0)
                .transition(item_tr).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
                .enter_delay(item_delay),
        );
    } else {
        for (name, _cnt) in online_groups {
            let row_key = format!("pool-on-{name}");
            scroll_list = scroll_list.child(
                pool_row(row_key, name.clone(), PoolFilter::Group(name))
                    .transition(item_tr).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
                    .enter_delay(item_delay),
            );
        }
    }

    glass_border(
        col().key("cat-sidebar").w(232.0).h_full().min_h(0.0).padding(10.0).radius(lt.r_card).gap(8.0)
            .fill(lt.panel_bg).backdrop_blur(lt.blur_sigma)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(
            input_box(
                "catalog-search", &s.catalog_search,
                TextStyle { size: 12.0, ..k.ty.text_small },
                s.i18n.t("cat-search-placeholder"), s.i18n.t("cat-search-placeholder"),
                32.0, 10.0, lt.r_control, c.bg_deep, k,
                |st: &mut AppState| &mut st.catalog_search,
            ).w_full(),
        )
        .child(scroll_list)
}

/// Instance Manager square icon-only thumbnail.
fn full_logo_thumb(s: &AppState, id: &str, lt: &LiveTheme, k: &Kit) -> El {
    let img = s.manager_icon_for(id);
    col().key(format!("mgr-icon-{id}")).size(52.0, 52.0).radius(lt.r_control).clip_rounded(lt.r_control)
        .fill(k.c.bg_deep).border(1.0, k.c.border_muted)
        .child(el().absolute(0.0, 0.0).w_full().h_full().pixels_fit(img.pixels(), SurfaceFit::Fill))
}

fn instance_title_row(name: &str, server: &str, lt: &LiveTheme, k: &Kit) -> El {
    let srv = server.trim().to_ascii_uppercase();
    let mut r = row().center_y().gap(6.0)
        .child(text(name.to_string()).font(k.ty.text_small_medium).color(k.c.text_base).shrink().min_w(0.0).truncate());
    if !srv.is_empty() && !name.to_ascii_uppercase().contains(&format!("({srv})")) {
        r = r.child(
            row().px(5.0).h(17.0).center().radius(lt.r_chip).fill(k.c.layer_03).border(1.0, k.c.border_muted)
                .child(text(srv).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(k.c.text_muted)),
        );
    }
    r
}

fn row_progress_cta(s: &AppState, sp: &SurfaceProgress, allow_cancel: bool, lt: &LiveTheme, k: &Kit) -> El {
    let mut box_r = row().center_y().gap(8.0).child(
        progress::status_readout(sp, &s.icons, &s.i18n, lt, k, true).key(format!("cat-pct-{}", sp.target)),
    );
    if allow_cancel && sp.tone == ProgressTone::Running && !sp.is_holding() && !sp.is_finishing() {
        box_r = box_r.child(
            Button::new(s.i18n.t("new-cancel-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                .on_press(|st: &mut AppState| st.cancel_active_install()).build(k).key("btn-cat-cancel"),
        );
    }
    box_r
}

fn catalog_list_panel(s: &AppState, q: &str, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let filtered: Vec<_> = s.catalog_recipes.iter().enumerate()
        .filter(|(_, r)| {
            let lbl = if r.source_label.is_empty() { DEFAULT_LOCAL_REPO_NAME } else { r.source_label.as_str() };
            matches_pool(&s.pool_filter, lbl, r.source_is_local)
                && (q.is_empty() || r.display_name.to_ascii_lowercase().contains(q) || r.id.to_ascii_lowercase().contains(q) || r.server.to_ascii_lowercase().contains(q) || r.executable_name.to_ascii_lowercase().contains(q))
        })
        .collect();
    if filtered.is_empty() {
        return glass_border(
            col().w_full().py(32.0).px(20.0).radius(lt.r_card).center().fill(lt.panel_bg)
                .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
            s, 1.0, c.border_base, None,
        )
            .child(text(s.i18n.t("new-empty")).font(k.ty.text_small_medium).color(c.text_muted));
    }

    let mut list = col().w_full().gap(10.0);
    for (ci, rec) in filtered {
        let matched_idx = s.instances.iter().position(|g| rec.matches_instance(g));
        let matched_inst = matched_idx.map(|i| &s.instances[i]);
        let sp = s.progress_for(&format!("cat:{}", rec.id));
        let has_update = matched_inst.is_some_and(|g| {
            let cur_v = if g.pack_version.trim().is_empty() { "1.0.0" } else { g.pack_version.as_str() };
            catalog_service::compare_pack_versions(cur_v, &rec.recipe_version) == Ordering::Less
        });
        let rec_clone = rec.clone();
        let src_tag = if rec.source_label.is_empty() { DEFAULT_LOCAL_REPO_NAME } else { rec.source_label.as_str() };
        let meta = format!("v{} · {} · {}", rec.recipe_version, rec.executable_name, src_tag);
        let thumb_id = matched_inst.map(|g| g.id.as_str()).unwrap_or(&rec.id);

        let cta = if let Some(p) = sp {
            row_progress_cta(s, p, true, lt, k)
        } else if let Some(inst) = matched_inst.filter(|_| has_update) {
            let id = inst.id.clone();
            Button::new(s.i18n.tf("btn-update-ver", &[("ver", &rec.recipe_version)]))
                .variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| st.start_update_catalog_instance(id.clone(), rec_clone.clone()))
                .build(k).key(format!("btn-cat-upd-{ci}"))
        } else if let Some(inst_idx) = matched_idx {
            Button::new(s.i18n.t("cat-open-btn"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| st.open_instance(inst_idx, InstanceTab::Overview))
                .build(k).key(format!("btn-cat-open-{ci}"))
        } else {
            Button::new(s.i18n.t("new-install-btn"))
                .variant(ButtonVariant::Contrast)
                .control_size(ControlSize::Regular)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| st.start_install_catalog_recipe(rec_clone.clone()))
                .build(k).key(format!("btn-cat-install-{ci}"))
        };

        let (sub_txt, sub_col) = if let Some(p) = sp { (p.label.clone(), progress::palette(p.tone, lt, k).fg) } else { (rec.description.clone(), c.text_faint) };
        let default_border = if has_update { c.warning.border } else { c.border_base };
        let mut card = glass_border(
            col().key(format!("cat-recipe-{ci}")).w_full().radius(lt.r_card).clip_rounded(lt.r_card).fill(lt.panel_bg),
            s, 1.0, progress::border_color(sp, default_border, lt, k), has_update.then_some(c.warning.border),
        );
        if let Some(p) = sp { card = card.child(progress::progress_bg_layer(p, lt, k)); }
        card = card.child(
            row().key(format!("cat-recipe-fg-{ci}")).w_full().padding(12.0).center_y().gap(14.0)
                .child(full_logo_thumb(s, thumb_id, lt, k))
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(instance_title_row(&rec.display_name, &rec.server, lt, k))
                        .child(text(meta).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate())
                        .child(text(sub_txt).font(k.ty.small_medium).color(sub_col).w_full().truncate()),
                )
                .child(cta),
        );
        list = list.child(card);
    }
    list
}

fn updates_list_panel(s: &AppState, updates: &[(&GameInstance, &CatalogRecipeSummary)], lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    if updates.is_empty() {
        return glass_border(
            col().w_full().py(32.0).px(20.0).radius(lt.r_card).center().fill(lt.panel_bg)
                .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
            s, 1.0, c.border_base, None,
        )
            .child(text(s.i18n.t("cat-no-updates")).font(k.ty.text_small_medium).color(c.text_muted));
    }
    let mut list = col().w_full().gap(10.0);
    for (ui, (inst, rec)) in updates.iter().enumerate() {
        let id = inst.id.clone();
        let rec_c = (*rec).clone();
        let cur_v = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.as_str() };
        let sp = s.progress_for(&format!("cat:{}", rec.id));
        let cta = if let Some(p) = sp {
            row_progress_cta(s, p, true, lt, k)
        } else {
            Button::new(s.i18n.tf("btn-update-ver", &[("ver", &rec.recipe_version)])).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| st.start_update_catalog_instance(id.clone(), rec_c.clone()))
                .build(k).key(format!("btn-upd-inst-{ui}"))
        };
        let (sub_txt, sub_col) = if let Some(p) = sp { (p.label.clone(), progress::palette(p.tone, lt, k).fg) } else { (format!("v{cur_v} -> v{} · {}", rec.recipe_version, rec.source_label), c.warning.fg) };
        let mut card = glass_border(
            col().key(format!("cat-upd-row-{ui}")).w_full().radius(lt.r_card).clip_rounded(lt.r_card).fill(lt.panel_bg),
            s, 1.0, progress::border_color(sp, c.warning.border, lt, k), Some(c.warning.border),
        );
        if let Some(p) = sp { card = card.child(progress::progress_bg_layer(p, lt, k)); }
        card = card.child(
            row().key(format!("cat-upd-fg-{ui}")).w_full().padding(12.0).center_y().gap(14.0)
                .child(full_logo_thumb(s, &inst.id, lt, k))
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(instance_title_row(&inst.display_name, &inst.effective_server(), lt, k))
                        .child(text(sub_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(sub_col).w_full().truncate()),
                )
                .child(cta),
        );
        list = list.child(card);
    }
    list
}

fn installed_list_panel(s: &AppState, q: &str, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let filtered: Vec<_> = s.instances.iter().enumerate()
        .filter(|(_, g)| {
            let (lbl, is_loc) = instance_group_info(s, g);
            matches_pool(&s.pool_filter, &lbl, is_loc)
                && (q.is_empty() || g.display_name.to_ascii_lowercase().contains(q) || g.id.to_ascii_lowercase().contains(q) || g.executable_name.to_ascii_lowercase().contains(q))
        })
        .collect();
    let export_filter = match &s.pool_filter {
        PoolFilter::Group(name) => Some(name.clone()),
        _ => None,
    };
    let export_cnt = filtered.len().to_string();
    let mut col_out = col().w_full().gap(10.0)
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.tf("cat-installed-count", &[("count", &export_cnt)])).font(k.ty.small_medium).color(c.text_muted))
                .child(spacer())
                .child(
                    Button::new(s.i18n.tf("cat-export-library-n", &[("count", &export_cnt)]))
                        .variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy || filtered.is_empty() { State::Disabled } else { State::Rest })
                        .on_press(move |st: &mut AppState| st.trigger(WorkerAction::ExportGitHubCatalog(export_filter.clone())))
                        .build(k).key("btn-export-gh-catalog"),
                ),
        );
    if filtered.is_empty() {
        return col_out.child(
            glass_border(
                col().w_full().py(32.0).px(20.0).radius(lt.r_card).center().fill(lt.panel_bg)
                    .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
                s, 1.0, c.border_base, None,
            )
                .child(text(s.i18n.t("new-empty")).font(k.ty.text_small_medium).color(c.text_muted)),
        );
    }

    for (idx, inst) in filtered {
        let id_exp = inst.id.clone();
        let id_del = inst.id.clone();
        let name_del = inst.display_name.clone();
        let sp = s.progress_for(&format!("inst:{}", inst.id));
        let patched = s.hub_summaries.get(idx).is_some_and(|x| x.active_lang.is_some());
        let ver = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.as_str() };
        let (grp, _) = instance_group_info(s, inst);
        let meta = format!("v{} · {} · {}", ver, inst.executable_name, grp);
        let (sub_txt, sub_col) = if let Some(p) = sp { (p.label.clone(), progress::palette(p.tone, lt, k).fg) } else { (meta, c.text_muted) };

        let mut card = glass_border(
            col().key(format!("inst-mgr-row-{idx}")).w_full().radius(lt.r_card).clip_rounded(lt.r_card).fill(lt.panel_bg),
            s, 1.0, progress::border_color(sp, c.border_base, lt, k), None,
        );
        if let Some(p) = sp { card = card.child(progress::progress_bg_layer(p, lt, k)); }

        let mut fg = row().key(format!("inst-mgr-fg-{idx}")).w_full().padding(12.0).center_y().gap(12.0)
            .child(full_logo_thumb(s, &inst.id, lt, k))
            .child(
                col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                    .child(instance_title_row(&inst.display_name, &inst.effective_server(), lt, k))
                    .child(text(sub_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(sub_col).w_full().truncate()),
            );
        if let Some(p) = sp {
            fg = fg.child(row_progress_cta(s, p, false, lt, k));
        } else {
            fg = fg
                .child(Button::new(s.i18n.t("cat-open-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(move |st: &mut AppState| st.open_instance(idx, InstanceTab::Overview)).build(k).key(format!("btn-mgr-open-{idx}")))
                .child(Button::new(s.i18n.t("prop-export-recipe")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(move |st: &mut AppState| st.trigger(WorkerAction::ExportInstanceRecipeById(id_exp.clone()))).build(k).key(format!("btn-mgr-exp-{idx}")))
                .child(Button::new(s.i18n.t("cfg-delete")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy || patched { State::Disabled } else { State::Rest }).on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::DeleteInstance { id: id_del.clone(), name: name_del.clone() })).build(k).key(format!("btn-mgr-del-{idx}")));
        }
        col_out = col_out.child(card.child(fg));
    }
    col_out
}

/// Dedicated `Create / Import` Tab (`Basic + Advanced`):
/// Left = Local Library structure management; Right = 4 Basic rows + collapsible Advanced (auto-expanded on JSON import).
fn create_import_panel(s: &AppState, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let active_repo = s.local_repos.iter().find(|r| r.slug == s.active_local_repo_slug);
    let active_repo_name = active_repo.map(|r| r.name.clone())
        .or_else(|| { let t = s.local_repo_name_input.text.trim().to_string(); (!t.is_empty()).then_some(t) })
        .unwrap_or_else(|| DEFAULT_LOCAL_REPO_NAME.into());
    let can_del_pool = active_repo.is_some_and(|r| r.recipe_count == 0);

    let mut pool_list = attach_drag_scroll(
        col().key("local-repo-pool-scroll").w_full().grow(1.0).shrink().min_h(0.0).gap(4.0).scroll(ScrollSpec { stick_bottom: false }),
        s, "local-repo-pool-scroll", DragAxis::Y,
    );
    if s.local_repos.is_empty() {
        pool_list = pool_list.child(text(DEFAULT_LOCAL_REPO_NAME).font(k.ty.small).color(c.text_muted).px(6.0));
    } else {
        for (ri, r) in s.local_repos.iter().enumerate() {
            let on = r.slug == s.active_local_repo_slug;
            let slug = r.slug.clone();
            let bar = if on {
                el().key("local-repo-active-bar").w(3.0).h(16.0).radius(2.0).fill(lt.accent_fg)
                    .matched("local-repo-pill").matched_in_place().matched_motion(motion::REFLOW)
            } else {
                el().w(3.0).h(16.0).fill(Color::TRANSPARENT)
            };
            pool_list = pool_list.child(
                row().key(format!("local-repo-item-{ri}")).w_full().h(32.0).pl(6.0).pr(10.0).radius(lt.r_control).center_y().gap(7.0)
                    .fill(if on { Color::p3a(1.0, 1.0, 1.0, 0.04) } else { Color::TRANSPARENT })
                    .hover_fill(if on { Color::p3a(1.0, 1.0, 1.0, 0.055) } else { c.hover })
                    .motion(motion::SNAPPY).press_scale(0.985).focusable(true)
                    .on_press(move |st: &mut AppState| st.select_local_repo(&slug))
                    .child(bar)
                    .child(text(r.name.clone()).font(TextStyle { size: 12.0, weight: 600.0, ..k.ty.small_medium }).color(if on { c.text_base } else { c.text_muted }).grow(1.0).shrink().min_w(0.0).truncate()),
            );
        }
    }

    let repo_panel = glass_border(
        col().key("local-repo-sidebar").w(260.0).h_full().min_h(0.0).padding(12.0).radius(lt.r_card).gap(8.0)
            .fill(lt.panel_bg).backdrop_blur(lt.blur_sigma)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(text(s.i18n.t("cat-repo-title")).font(k.ty.text_small_medium).color(c.text_base))
        .child(
            input_box(
                "local-repo-name-input", &s.local_repo_name_input,
                TextStyle { size: 12.0, ..k.ty.text_small },
                s.i18n.t("cat-repo-placeholder"), s.i18n.t("cat-repo-placeholder"),
                32.0, 10.0, lt.r_control, c.bg_deep, k,
                |st: &mut AppState| &mut st.local_repo_name_input,
            ).w_full(),
        )
        .child(
            row().w_full().gap(6.0).flex_wrap()
                .child(Button::new(s.i18n.t("cat-repo-create")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.create_local_repo_now()).build(k).key("btn-local-repo-create"))
                .child(Button::new(s.i18n.t("cat-repo-rename")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.local_repos.is_empty() { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.rename_active_local_repo()).build(k).key("btn-local-repo-rename"))
                .child(Button::new(s.i18n.t("cat-repo-delete")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if can_del_pool { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.delete_active_local_repo()).build(k).key("btn-local-repo-delete")),
        )
        .child(Divider::horizontal().build(k))
        .child(pool_list);

    let driver = s.pending_driver.as_str();
    let is_launcher_only = driver == "launcher_only";
    let is_override = driver == "file_override";
    let is_addon = driver == "addon";
    let launch_via_launcher = s.pending_launch_mode.eq_ignore_ascii_case("launcher");
    let can_create = !s.busy && !s.pending_name_input.text.trim().is_empty();

    let form_row = |label: String, field: El| {
        row().w_full().px(10.0).py(7.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(text(label).font(k.ty.small_medium).color(c.text_muted).w(126.0))
            .child(field)
    };

    let game_dir_txt = s.pending_game_dir.as_deref()
        .filter(|v| !v.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| s.i18n.t("crt-path-unset"));
    let launcher_txt = s.pending_launcher_exe.as_deref()
        .filter(|v| !v.trim().is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| s.i18n.t("crt-optional-unset"));
    let cover_lbl = s.pending_cover_src.as_ref()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| s.i18n.t("crt-pick-cover"));
    let icon_lbl = s.pending_icon_src.as_ref()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| s.i18n.t("crt-pick-icon"));

    let form_header = col().w_full().gap(8.0)
        .child(
            row().w_full().center_y().gap(8.0).flex_wrap()
                .child(text(s.i18n.t("cat-import-title")).font(k.ty.text_small_medium).color(c.text_base))
                .child(
                    row().px(9.0).h(22.0).center().radius(999.0).fill(lt.accent_bg).border(1.0, lt.accent_border).shrink().min_w(0.0)
                        .child(text(s.i18n.tf("cat-import-target-repo", &[("repo", &active_repo_name)])).font(TextStyle { size: 10.5, weight: 700.0, ..k.ty.small_medium }).color(lt.accent_fg).min_w(0.0).truncate()),
                )
                .child(spacer())
                .child(
                    Button::new(s.i18n.t("crt-opt1-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger(WorkerAction::InspectGameFolder))
                        .build(k).key("btn-new-scan-folder"),
                )
                .child(
                    Button::new(s.i18n.t("crt-opt3-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger(WorkerAction::InspectInstanceRecipe))
                        .build(k).key("btn-new-import-recipe"),
                ),
        )
        .child(text(s.i18n.t("crt-form-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full())
        .child(Divider::horizontal().build(k));

    // Basic Row 4: Artwork with live Cover/Icon thumbnail previews
    let mut artwork_row = row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0).flex_wrap();
    if let Some(ref cp) = s.pending_cover_preview {
        artwork_row = artwork_row.child(
            el().key("pending-cover-thumb").size(60.0, 34.0).radius(lt.r_chip).clip_rounded(lt.r_chip)
                .border(1.0, lt.accent_border).pixels_fit(cp.pixels(), SurfaceFit::Fill),
        );
    }
    artwork_row = artwork_row
        .child(Button::new(cover_lbl).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickPendingCover)).build(k).key("btn-form-pick-cover"))
        .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).state(if s.pending_cover_src.is_some() { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_pending_cover()).build(k).key("btn-form-clear-cover"));
    if let Some(ref ip) = s.pending_icon_preview {
        artwork_row = artwork_row.child(
            el().key("pending-icon-thumb").size(34.0, 34.0).radius(lt.r_chip).clip_rounded(lt.r_chip)
                .border(1.0, lt.accent_border).pixels_fit(ip.pixels(), SurfaceFit::Fit),
        );
    }
    artwork_row = artwork_row
        .child(Button::new(icon_lbl).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickPendingIcon)).build(k).key("btn-form-pick-icon"))
        .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).state(if s.pending_icon_src.is_some() { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_pending_icon()).build(k).key("btn-form-clear-icon"));

    // 4 Basic Rows
    let mut form = attach_drag_scroll(
        col().key("create-form-scroll").w_full().grow(1.0).shrink().min_h(0.0).gap(8.0).scroll(ScrollSpec { stick_bottom: false }),
        s, "create-form-scroll", DragAxis::Y,
    )
        .child(form_row(
            s.i18n.t("crt-field-mode"),
            row().center_y().gap(6.0).flex_wrap()
                .child(Button::new(s.i18n.t("crt-mode-override")).variant(if is_override { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_driver("file_override")).build(k).key("btn-pend-drv-override"))
                .child(Button::new(s.i18n.t("crt-mode-addon")).variant(if is_addon { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_driver("addon")).build(k).key("btn-pend-drv-addon"))
                .child(Button::new(s.i18n.t("crt-mode-launcher")).variant(if is_launcher_only { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_driver("launcher_only")).build(k).key("btn-pend-drv-launcher")),
        ));
    if is_addon {
        let mut addon_col = col().grow(1.0).shrink().min_w(0.0).gap(6.0);
        if !s.installed_addons.is_empty() {
            let mut chips = row().w_full().center_y().gap(5.0).flex_wrap();
            let cur_aid = s.pending_patcher_addon_input.text.trim();
            for (ai, ad) in s.installed_addons.iter().enumerate() {
                let sel = cur_aid.eq_ignore_ascii_case(&ad.id);
                let aid = ad.id.clone();
                chips = chips.child(
                    Button::new(ad.name.clone())
                        .variant(if sel { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                        .control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| st.pending_patcher_addon_input = rune::TextEdit::new(&aid))
                        .build(k).key(format!("btn-pick-addon-{ai}")),
                );
            }
            addon_col = addon_col.child(chips);
        }
        addon_col = addon_col.child(
            input_box("pending-patcher-addon-input", &s.pending_patcher_addon_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-patcher-addon"), s.i18n.t("crt-patcher-addon-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_patcher_addon_input).w_full(),
        );
        form = form.child(form_row(s.i18n.t("crt-field-patcher-addon"), addon_col));
    }
    form = form
        .child(form_row(
            s.i18n.t("crt-field-name"),
            row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                .child(input_box("pending-name-input", &s.pending_name_input, TextStyle { size: 12.0, ..k.ty.text_small }, s.i18n.t("tool-ide-field-name"), s.i18n.t("cat-create-name-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_name_input).grow(1.0).shrink())
                .child(input_box("pending-server-input", &s.pending_server_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("tool-ide-field-server"), s.i18n.t("crt-server-placeholder"), 30.0, 8.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_server_input).w(176.0)),
        ))
        .child(form_row(
            s.i18n.t("crt-field-folder"),
            col().grow(1.0).shrink().min_w(0.0).gap(6.0)
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(text(game_dir_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(if s.pending_game_dir.is_some() { c.text_base } else { c.text_faint }).grow(1.0).shrink().min_w(0.0).truncate())
                        .child(Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickPendingGameDir)).build(k).key("btn-form-browse-dir")),
                )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(input_box("pending-exe-input", &s.pending_exe_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-exe"), "Game.exe", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_exe_input).grow(1.0).shrink())
                        .child(Button::new(s.i18n.t("crt-pick-short")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickPendingGameExe)).build(k).key("btn-form-pick-exe")),
                ),
        ))
        .child(form_row(s.i18n.t("crt-field-artwork"), artwork_row));

    // Collapsible Advanced section toggle
    let adv_lbl = if s.pending_advanced_open {
        s.i18n.t("crt-adv-hide")
    } else {
        s.i18n.t("crt-adv-show")
    };
    form = form.child(
        row().key("btn-toggle-advanced").w_full().px(10.0).h(32.0).radius(lt.r_control).center_y().gap(8.0)
            .fill(Color::TRANSPARENT).hover_fill(c.hover).border(1.0, c.border_muted)
            .motion(motion::SNAPPY).focusable(true)
            .on_press(|st: &mut AppState| st.pending_advanced_open = !st.pending_advanced_open)
            .child(text(adv_lbl).font(k.ty.small_medium).color(c.text_base))
            .child(spacer())
            .child(crate::gui::icons::svg_icon(&s.icons.chevron_down, 13.0, c.text_muted)),
    );

    if s.pending_advanced_open {
        let mut adv = col().key("pending-advanced-fields").w_full().gap(8.0)
            .child(form_row(
                s.i18n.t("crt-field-launch-via"),
                row().center_y().gap(6.0)
                    .child(Button::new(s.i18n.t("crt-launch-game")).variant(if !launch_via_launcher { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_launch_mode("game")).build(k).key("btn-form-launch-game"))
                    .child(Button::new(s.i18n.t("crt-launch-launcher")).variant(if launch_via_launcher { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).state(if s.pending_launcher_exe.is_some() || launch_via_launcher || s.pending_import.as_ref().is_some_and(|p| !p.instance.launcher_exe_name.trim().is_empty()) { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.set_pending_launch_mode("launcher")).build(k).key("btn-form-launch-launcher")),
            ))
            .child(form_row(
                s.i18n.t("crt-field-launcher"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(6.0)
                    .child(text(launcher_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(if s.pending_launcher_exe.is_some() { c.text_base } else { c.text_faint }).grow(1.0).shrink().min_w(0.0).truncate())
                    .child(Button::new(s.i18n.t("crt-pick-short")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickPendingLauncherExe)).build(k).key("btn-form-pick-launcher"))
                    .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).state(if s.pending_launcher_exe.is_some() { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_pending_launcher()).build(k).key("btn-form-clear-launcher")),
            ));
        if !is_launcher_only {
            // Source / Target Language
            adv = adv.child(form_row(
                s.i18n.t("crt-field-langs"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                    .child(input_box("pending-source-lang-input", &s.pending_source_lang_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-src-lang-label"), "jp", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_source_lang_input).grow(1.0).shrink())
                    .child(text("->").font(k.ty.small_medium).color(c.text_muted))
                    .child(input_box("pending-target-lang-input", &s.pending_target_lang_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-tgt-lang-label"), "th", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_target_lang_input).grow(1.0).shrink()),
            ));
            // Engine / driver_config & Package Sources
            adv = adv
                .child(form_row(
                    s.i18n.t("crt-field-engine"),
                    row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                        .child(input_box("pending-engine-input", &s.pending_engine_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-engine-label"), "Unity / generic", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_engine_input).w(180.0))
                        .child(input_box("pending-driver-config-input", &s.pending_driver_config_input, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-driver-config-placeholder"), s.i18n.t("crt-driver-config-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_driver_config_input).grow(1.0).shrink()),
                ))
                .child(form_row(
                    s.i18n.t("crt-field-sources"),
                    input_box("pending-sources-input", &s.pending_sources_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-sources"), s.i18n.t("crt-sources-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_sources_input).grow(1.0).shrink(),
                ));
        }

        adv = adv
            .child(form_row(
                s.i18n.t("crt-field-scan"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                    .child(input_box("pending-scan-paths-input", &s.pending_scan_paths_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-scan"), s.i18n.t("crt-scan-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_scan_paths_input).grow(1.0).shrink())
                    .child(input_box("pending-data-dir-input", &s.pending_data_dir_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("tool-ide-field-datadir"), s.i18n.t("crt-datadir-placeholder"), 30.0, 8.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_data_dir_input).w(176.0)),
            ))
            .child(form_row(
                s.i18n.t("crt-field-meta"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                    .child(input_box("pending-author-input", &s.pending_author_input, TextStyle { size: 11.5, ..k.ty.text_small }, s.i18n.t("crt-author-placeholder"), s.i18n.t("crt-author-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_author_input).w(150.0))
                    .child(input_box("pending-desc-input", &s.pending_desc_input, TextStyle { size: 11.5, ..k.ty.text_small }, s.i18n.t("crt-desc-placeholder"), s.i18n.t("crt-desc-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_desc_input).grow(1.0).shrink()),
            ))
            .child(form_row(
                s.i18n.t("crt-field-game-key"),
                input_box("pending-game-key-input", &s.pending_game_key_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-game-key"), s.i18n.t("crt-game-key-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_game_key_input).grow(1.0).shrink(),
            ));
        form = form.child(adv);
    }

    if let Some(ref pend) = s.pending_import {
        let info_txt = format!("{} · {} ({})", pend.source_kind, pend.instance.engine, pend.source_path);
        form = form.child(
            row().w_full().px(10.0).py(7.0).radius(lt.r_control).fill(c.info.bg).border(1.0, c.info.border)
                .child(text(info_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.info.fg).w_full().truncate()),
        );
        for w in &pend.warnings {
            form = form.child(
                row().w_full().px(10.0).py(7.0).radius(lt.r_control).fill(c.warning.bg).border(1.0, c.warning.border)
                    .child(text(w.clone()).font(k.ty.small).color(c.warning.fg).wrap().w_full()),
            );
        }
    }

    if let Some(ref err) = s.pending_form_error {
        form = form.child(
            row().key("pending-form-error").w_full().px(10.0).py(7.0).radius(lt.r_control).fill(c.danger.bg).border(1.0, c.danger.border)
                .child(text(err.clone()).font(k.ty.small_medium).color(c.danger.fg).wrap().w_full()),
        );
    }

    let footer = row().w_full().pt(4.0).center_y().gap(8.0)
        .child(spacer())
        .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.cancel_pending_import()).build(k).key("btn-cancel-import"))
        .child(Button::new(s.i18n.t("cat-import-confirm")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).state(if can_create { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.confirm_pending_import()).build(k).key("btn-confirm-import"));

    let right = glass_border(
        col().key("pending-import-card").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).padding(14.0).radius(lt.r_card).gap(8.0)
            .fill(lt.panel_bg).backdrop_blur(lt.blur_sigma)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(form_header)
        .child(form)
        .child(Divider::horizontal().build(k))
        .child(footer);

    row().w_full().grow(1.0).shrink().min_h(0.0).gap(14.0).transition(Transition::none()).child(repo_panel).child(right)
}
