use crate::gui::progress::{self, ProgressTone, SurfaceProgress};
use crate::gui::theme::{self, LiveTheme};
use crate::gui::views::{attach_drag_scroll, browser_tab, glass_border, inner_tab_transition, input_box, scale_transition};
use crate::gui::{AddonManagerTab, AppState, CatalogTab, ConfirmAction, DragAxis, InstanceTab, PendingThirdPartyAction, PoolFilter, ToolTargetEditorMode, WorkerAction};
use crate::instance::GameInstance;
use crate::services::addon_service::{self, AddonManifest};
use crate::services::catalog_service::{self, CatalogRecipeSummary};
use crate::services::local_repo::DEFAULT_LOCAL_REPO_NAME;
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Easing, El, ScrollSpec, SurfaceFit, TextStyle, Transition, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit, State};
use std::collections::BTreeMap;

/// Instance Manager:
/// - Standalone Updates page when `s.catalog_updates_view == true` (no top tab bar).
/// - Standard view: `[ Instances | Installed ]` left, `[ + Create | Import ]` right.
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

    let tab_btn = |key: &'static str, group: &'static str, label: String, tab: CatalogTab| {
        browser_tab(key, group, label, None, s.catalog_tab == tab, 34.0, &lt, k, move |st: &mut AppState| st.catalog_tab = tab)
    };

    let top_tabs = glass_border(
        row().key("cat-top-tab-bar").w_full().px(8.0).py(4.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(4.0)
            .fill(lt.panel_bg).backdrop_blur(lt.blur_sigma)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(tab_btn("nav-cat-instances", "cat-tab-pill", s.i18n.t("cat-nav-instances"), CatalogTab::Instances))
        .child(tab_btn("nav-cat-installed", "cat-tab-pill", s.i18n.t("cat-nav-installed"), CatalogTab::Installed))
        .child(spacer())
        .child(tab_btn("nav-cat-create", "cat-create-pill", format!("+ {}", s.i18n.t("cat-nav-create")), CatalogTab::Create))
        .child(tab_btn("nav-cat-import", "cat-create-pill", s.i18n.t("cat-nav-import"), CatalogTab::Import));

    let body = match s.catalog_tab {
        CatalogTab::Create => col().key("cat-view-create").w_full().grow(1.0).shrink().min_h(0.0)
            .transition(Transition::none())
            .child(create_instance_panel(s, &lt, k)),
        CatalogTab::Import => col().key("cat-view-import").w_full().grow(1.0).shrink().min_h(0.0)
            .transition(Transition::none())
            .child(import_instance_panel(s, &lt, k)),
        CatalogTab::Instances | CatalogTab::Installed => {
            let q = s.catalog_search.text.trim().to_ascii_lowercase();
            let sidebar = pool_sidebar(s, &lt, k);
            let (sub_key, list_content) = if s.catalog_tab == CatalogTab::Instances {
                ("cat-list-instances", catalog_list_panel(s, &q, &lt, k))
            } else {
                ("cat-list-installed", installed_list_panel(s, &q, &lt, k))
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
        }
    };

    col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0).transition(Transition::none()).child(top_tabs).child(body)
}

pub fn find_updatable_instances(s: &AppState) -> Vec<(&GameInstance, &CatalogRecipeSummary)> {
    let mut out = Vec::new();
    for inst in &s.instances {
        if let Some(rec) = s.catalog_recipes.iter().find(|r| r.matches_instance(inst)) {
            if catalog_service::instance_needs_recipe_update(inst, rec) {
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
        CatalogTab::Create | CatalogTab::Import => {}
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
        let has_update = matched_inst.is_some_and(|g| catalog_service::instance_needs_recipe_update(g, rec));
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

#[allow(clippy::too_many_arguments)]
fn pending_input_box<F: Fn(&mut AppState) -> &mut rune::TextEdit + 'static>(
    key: impl Into<String>,
    edit: &rune::TextEdit,
    style: TextStyle,
    label: impl Into<String>,
    placeholder: impl Into<String>,
    height: f32,
    px_pad: f32,
    radius: f32,
    fill: Color,
    k: &Kit,
    on_edit: F,
) -> El {
    let c = &k.c;
    row()
        .h(height).px(px_pad).center_y().radius(radius).clip_rounded(radius)
        .fill(fill).border(1.0, c.border_base)
        .child(
            rune::text_input(edit, style)
                .key(key)
                .single_line()
                .label(label.into())
                .placeholder(placeholder.into(), c.text_faint)
                .color(c.text_base)
                .grow(1.0).shrink().min_w(0.0)
                .on_edit(on_edit)
                .on_input_change(|st: &mut AppState, _| st.sync_pending_form_to_json()),
        )
}

/// Shared Local Library structure sidebar for both `Create` and `Import` tabs.
fn local_repo_sidebar(s: &AppState, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let active_repo = s.local_repos.iter().find(|r| r.slug == s.active_local_repo_slug);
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

    glass_border(
        col().key("local-repo-sidebar").w(260.0).h_full().min_h(0.0).padding(12.0).radius(lt.r_card).gap(8.0)
            .fill(lt.panel_bg)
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
        .child(pool_list)
}

/// Dedicated `Create` Tab (`Split | Form | RawJson` with clean Add-on pills and live bidirectional JSON sync).
fn create_instance_panel(s: &AppState, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let repo_panel = local_repo_sidebar(s, lt, k);
    let mode = s.pending_editor_mode;
    let is_split = mode == ToolTargetEditorMode::Split;
    let json_ok = s.pending_json_error.is_none();

    let driver = s.pending_driver.as_str();
    let is_launcher_only = driver == "launcher_only";
    let is_override = driver == "file_override";
    let is_addon = driver == "addon";
    let launch_via_launcher = s.pending_launch_mode.eq_ignore_ascii_case("launcher");
    let can_create = !s.busy
        && (mode == ToolTargetEditorMode::Form || json_ok)
        && !s.pending_name_input.text.trim().is_empty();

    let lbl_w = if is_split { 96.0 } else { 126.0 };
    let form_row = |label: String, field: El| {
        row().w_full().px(10.0).py(7.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(text(label).font(k.ty.small_medium).color(c.text_muted).w(lbl_w))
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

    let mode_btn = |key_id: &'static str, lbl: String, target: ToolTargetEditorMode| {
        Button::new(lbl)
            .variant(if mode == target { ButtonVariant::Contrast } else { ButtonVariant::Outline })
            .control_size(ControlSize::Small)
            .on_press(move |st: &mut AppState| {
                if st.pending_editor_mode == ToolTargetEditorMode::Form && st.pending_json_error.is_none() && target != ToolTargetEditorMode::Form {
                    st.sync_pending_form_to_json();
                }
                st.pending_editor_mode = target;
            })
            .build(k).key(key_id)
    };

    let mut hdr_row = row().w_full().center_y().gap(8.0).flex_wrap()
        .child(text(s.i18n.t("crt-create-title")).font(k.ty.text_small_medium).color(c.text_base));
    if mode != ToolTargetEditorMode::Form {
        let status_role = if json_ok { c.success } else { c.danger };
        let status_lbl = if json_ok { s.i18n.t("tool-ide-json-valid") } else { s.i18n.t("tool-ide-json-invalid") };
        hdr_row = hdr_row.child(
            row().key("pending-json-badge").px(8.0).h(22.0).radius(999.0).center_y().gap(5.0).shrink().min_w(0.0)
                .fill(status_role.bg).border(1.0, status_role.border)
                .child(el().w(6.0).h(6.0).radius(999.0).fill(status_role.fg))
                .child(text(status_lbl).font(TextStyle { size: 10.5, weight: 600.0, ..type_::BODY.mono() }).color(status_role.fg).shrink().min_w(0.0).truncate()),
        );
    }
    hdr_row = hdr_row
        .child(spacer())
        .child(
            row().center_y().gap(4.0)
                .child(mode_btn("btn-crt-mode-split", s.i18n.t("tool-ide-mode-split"), ToolTargetEditorMode::Split))
                .child(mode_btn("btn-crt-mode-form", s.i18n.t("tool-ide-mode-form"), ToolTargetEditorMode::Form))
                .child(mode_btn("btn-crt-mode-json", s.i18n.t("tool-ide-mode-json"), ToolTargetEditorMode::RawJson)),
        );

    let form_header = col().w_full().gap(6.0)
        .child(hdr_row)
        .child(text(s.i18n.t("crt-create-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full())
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
        col().key("create-form-scroll").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).gap(8.0).scroll(ScrollSpec { stick_bottom: false }),
        s, "create-form-scroll", DragAxis::Y,
    )
        .child(form_row(
            s.i18n.t("crt-field-mode"),
            row().grow(1.0).shrink().min_w(0.0).center_y().gap(6.0).flex_wrap()
                .child(Button::new(s.i18n.t("crt-mode-override")).variant(if is_override { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_driver("file_override")).build(k).key("btn-pend-drv-override"))
                .child(Button::new(s.i18n.t("crt-mode-addon")).variant(if is_addon { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_driver("addon")).build(k).key("btn-pend-drv-addon"))
                .child(Button::new(s.i18n.t("crt-mode-launcher")).variant(if is_launcher_only { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_pending_driver("launcher_only")).build(k).key("btn-pend-drv-launcher")),
        ));
    if is_addon {
        let mut known_addons: Vec<(String, String, bool)> = Vec::new();
        for ad in &s.installed_addons {
            if !known_addons.iter().any(|(id, _, _)| id.eq_ignore_ascii_case(&ad.id)) {
                known_addons.push((ad.id.clone(), ad.name.clone(), true));
            }
        }
        for ad in &s.available_addons {
            if !known_addons.iter().any(|(id, _, _)| id.eq_ignore_ascii_case(&ad.id)) {
                known_addons.push((ad.id.clone(), ad.name.clone(), false));
            }
        }
        if !known_addons.iter().any(|(id, _, _)| id.eq_ignore_ascii_case("imugi-toolkit")) {
            known_addons.insert(0, ("imugi-toolkit".to_string(), "Imugi Toolkit".to_string(), false));
        }

        let cur_aid = s.pending_patcher_addon_input.text.trim();
        let matches_known = known_addons.iter().any(|(id, _, _)| cur_aid.eq_ignore_ascii_case(id));
        let show_custom_input = s.pending_custom_addon_mode || (!cur_aid.is_empty() && !matches_known);

        let mut chips = row().w_full().center_y().gap(6.0).flex_wrap();
        for (ai, (id, name, _is_installed)) in known_addons.iter().enumerate() {
            let sel = !s.pending_custom_addon_mode && cur_aid.eq_ignore_ascii_case(id);
            let aid = id.clone();
            chips = chips.child(
                Button::new(name.clone())
                    .variant(if sel { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| st.select_pending_patcher_addon(&aid, false))
                    .build(k).key(format!("btn-pick-addon-{ai}")),
            );
        }
        chips = chips.child(
            Button::new(s.i18n.t("crt-addon-custom"))
                .variant(if show_custom_input { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small)
                .on_press(|st: &mut AppState| st.select_pending_patcher_addon("", true))
                .build(k).key("btn-pick-addon-custom"),
        );

        let mut addon_col = col().grow(1.0).shrink().min_w(0.0).gap(6.0).child(chips);
        if show_custom_input {
            addon_col = addon_col.child(
                pending_input_box("pending-patcher-addon-input", &s.pending_patcher_addon_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-patcher-addon"), s.i18n.t("crt-patcher-addon-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_patcher_addon_input).w_full(),
            );
        }
        form = form.child(form_row(s.i18n.t("crt-field-patcher-addon"), addon_col));
    }

    let srv_w = if is_split { 88.0 } else { 176.0 };
    form = form
        .child(form_row(
            s.i18n.t("crt-field-name"),
            row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                .child(pending_input_box("pending-name-input", &s.pending_name_input, TextStyle { size: 12.0, ..k.ty.text_small }, s.i18n.t("tool-ide-field-name"), s.i18n.t("cat-create-name-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_name_input).grow(1.0).shrink())
                .child(pending_input_box("pending-server-input", &s.pending_server_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("tool-ide-field-server"), s.i18n.t("crt-server-placeholder"), 30.0, 8.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_server_input).w(srv_w)),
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
                        .child(pending_input_box("pending-exe-input", &s.pending_exe_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-exe"), "Game.exe", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_exe_input).grow(1.0).shrink())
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
        let eng_w = if is_split { 100.0 } else { 180.0 };
        let ddir_w = if is_split { 104.0 } else { 176.0 };
        let auth_w = if is_split { 100.0 } else { 150.0 };
        let mut adv = col().key("pending-advanced-fields").w_full().gap(8.0)
            .child(form_row(
                s.i18n.t("crt-field-launch-via"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(6.0).flex_wrap()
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
            adv = adv.child(form_row(
                s.i18n.t("crt-field-langs"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                    .child(pending_input_box("pending-source-lang-input", &s.pending_source_lang_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-src-lang-label"), "jp", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_source_lang_input).grow(1.0).shrink())
                    .child(text("->").font(k.ty.small_medium).color(c.text_muted))
                    .child(pending_input_box("pending-target-lang-input", &s.pending_target_lang_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-tgt-lang-label"), "th", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_target_lang_input).grow(1.0).shrink()),
            ));
            adv = adv
                .child(form_row(
                    s.i18n.t("crt-field-engine"),
                    row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                        .child(pending_input_box("pending-engine-input", &s.pending_engine_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-engine-label"), "Unity / generic", 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_engine_input).w(eng_w))
                        .child(pending_input_box("pending-driver-config-input", &s.pending_driver_config_input, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-driver-config-placeholder"), s.i18n.t("crt-driver-config-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_driver_config_input).grow(1.0).shrink()),
                ))
                .child(form_row(
                    s.i18n.t("crt-field-sources"),
                    pending_input_box("pending-sources-input", &s.pending_sources_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-sources"), s.i18n.t("crt-sources-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_sources_input).grow(1.0).shrink(),
                ));
        }

        adv = adv
            .child(form_row(
                s.i18n.t("crt-field-scan"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                    .child(pending_input_box("pending-scan-paths-input", &s.pending_scan_paths_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-scan"), s.i18n.t("crt-scan-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_scan_paths_input).grow(1.0).shrink())
                    .child(pending_input_box("pending-data-dir-input", &s.pending_data_dir_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("tool-ide-field-datadir"), s.i18n.t("crt-datadir-placeholder"), 30.0, 8.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_data_dir_input).w(ddir_w)),
            ))
            .child(form_row(
                s.i18n.t("crt-field-meta"),
                row().grow(1.0).shrink().min_w(0.0).center_y().gap(8.0)
                    .child(pending_input_box("pending-author-input", &s.pending_author_input, TextStyle { size: 11.5, ..k.ty.text_small }, s.i18n.t("crt-author-placeholder"), s.i18n.t("crt-author-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_author_input).w(auth_w))
                    .child(pending_input_box("pending-desc-input", &s.pending_desc_input, TextStyle { size: 11.5, ..k.ty.text_small }, s.i18n.t("crt-desc-placeholder"), s.i18n.t("crt-desc-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_desc_input).grow(1.0).shrink()),
            ))
            .child(form_row(
                s.i18n.t("crt-field-game-key"),
                pending_input_box("pending-game-key-input", &s.pending_game_key_input, TextStyle { size: 11.5, ..type_::BODY.mono() }, s.i18n.t("crt-field-game-key"), s.i18n.t("crt-game-key-placeholder"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_game_key_input).grow(1.0).shrink(),
            ));

        // Local Version Probe + Live Test / Auto-Detect
        let mut lp_chips = row().w_full().center_y().gap(5.0).flex_wrap();
        for (val, lbl_key) in crate::gui::views_target::LOCAL_PROBE_KINDS {
            let on = s.pending_local_probe_kind.eq_ignore_ascii_case(val);
            let v_str = *val;
            lp_chips = lp_chips.child(
                Button::new(s.i18n.t(lbl_key))
                    .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| st.set_pending_local_probe_kind(v_str))
                    .build(k).key(format!("btn-pending-lprobe-{val}")),
            );
        }
        lp_chips = lp_chips.child(
            Button::new(s.i18n.t("crt-probe-test-btn"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .state(if s.busy { State::Disabled } else { State::Rest })
                .on_press(|st: &mut AppState| st.probe_pending_draft_version())
                .build(k).key("btn-pending-probe-test"),
        );
        let mut lp_box = col().grow(1.0).shrink().min_w(0.0).gap(6.0).child(lp_chips);
        match s.pending_local_probe_kind.as_str() {
            "json_file" => {
                lp_box = lp_box.child(
                    row().w_full().gap(6.0)
                        .child(pending_input_box("pending-lprobe-path", &s.pending_local_probe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_path).grow(1.0).shrink())
                        .child(pending_input_box("pending-lprobe-sel", &s.pending_local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-pointer-ph"), s.i18n.t("crt-probe-pointer-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_selector).grow(1.0).shrink()),
                ).child(text(s.i18n.t("crt-probe-roots-hint")).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
            }
            "regex_file" => {
                lp_box = lp_box.child(
                    row().w_full().gap(6.0)
                        .child(pending_input_box("pending-lprobe-path", &s.pending_local_probe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_path).grow(1.0).shrink())
                        .child(pending_input_box("pending-lprobe-sel", &s.pending_local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-pattern-ph"), s.i18n.t("crt-probe-pattern-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_selector).grow(1.0).shrink()),
                ).child(text(s.i18n.t("crt-probe-roots-hint")).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
            }
            "pe_version" | "file_sha256" => {
                lp_box = lp_box.child(
                    pending_input_box("pending-lprobe-path", &s.pending_local_probe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_path).w_full(),
                );
            }
            "static" => {
                lp_box = lp_box.child(
                    pending_input_box("pending-lprobe-sel", &s.pending_local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-value-ph"), s.i18n.t("crt-probe-value-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_selector).w_full(),
                );
            }
            "steam_acf" => {
                lp_box = lp_box.child(
                    pending_input_box("pending-lprobe-sel", &s.pending_local_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-appid-ph"), s.i18n.t("crt-probe-appid-ph"), 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_local_probe_selector).w_full(),
                );
            }
            _ => {}
        }
        if let Some((ok, ref msg)) = s.pending_probe_status {
            let role = if ok { c.success } else { c.warning };
            lp_box = lp_box.child(
                row().key("pending-probe-status").w_full().px(8.0).py(5.0).radius(lt.r_control)
                    .fill(role.bg).border(1.0, role.border)
                    .child(text(msg.clone()).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(role.fg).w_full().truncate()),
            );
        }

        // Server / Upstream Check
        let mut rp_chips = row().w_full().center_y().gap(5.0).flex_wrap();
        for (val, lbl_key) in crate::gui::views_target::REMOTE_PROBE_KINDS {
            let on = s.pending_remote_probe_kind.eq_ignore_ascii_case(val);
            let v_str = *val;
            rp_chips = rp_chips.child(
                Button::new(s.i18n.t(lbl_key))
                    .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| st.set_pending_remote_probe_kind(v_str))
                    .build(k).key(format!("btn-pending-rprobe-{val}")),
            );
        }
        let mut rp_box = col().grow(1.0).shrink().min_w(0.0).gap(6.0).child(rp_chips);
        if !matches!(s.pending_remote_probe_kind.as_str(), "offline" | "none" | "") {
            let (target_ph, sel_ph) = crate::gui::views_target::remote_probe_placeholders(&s.i18n, &s.pending_remote_probe_kind);
            rp_box = rp_box.child(
                row().w_full().gap(6.0)
                    .child(pending_input_box("pending-rprobe-url", &s.pending_remote_probe_url, TextStyle { size: 11.0, ..type_::BODY.mono() }, target_ph.clone(), target_ph, 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_remote_probe_url).grow(1.0).shrink().min_w(0.0))
                    .child(pending_input_box("pending-rprobe-sel", &s.pending_remote_probe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, sel_ph.clone(), sel_ph, 30.0, 9.0, lt.r_control, c.layer_01, k, |st: &mut AppState| &mut st.pending_remote_probe_selector).grow(1.0).shrink().min_w(0.0)),
            );
            if let Some(extra) = crate::gui::views_target::remote_probe_extra_ui(
                s, k, lt, &s.pending_remote_probe_kind, &s.pending_remote_probe_http,
                crate::gui::views_target::RemoteProbeUiTarget::CreateInstance, c.layer_01,
            ) {
                rp_box = rp_box.child(extra);
            }
        }

        adv = adv
            .child(form_row(s.i18n.t("crt-field-local-probe"), lp_box))
            .child(form_row(s.i18n.t("crt-field-remote-probe"), rp_box));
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

    let build_json_pane = || {
        let line_cnt = s.pending_raw_json.text.lines().count().max(1);
        let mut jp = col().key("pending-json-pane").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).padding(10.0).radius(lt.r_control).gap(6.0)
            .fill(Color::p3a(0.045, 0.052, 0.075, 0.96))
            .border(1.0, if json_ok { c.border_muted } else { c.danger.border })
            .child(
                row().w_full().center_y().gap(8.0)
                    .child(text(s.i18n.t("tool-ide-json-title")).font(TextStyle { size: 11.5, weight: 600.0, ..type_::BODY.mono() }).color(c.text_base))
                    .child(spacer())
                    .child(text(s.i18n.tf("tool-ide-lines", &[("count", &line_cnt.to_string())])).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_faint)),
            )
            .child(
                col().key("pending-json-scroll").w_full().grow(1.0).shrink().min_h(0.0).padding(10.0).radius(lt.r_control)
                    .fill(Color::p3a(0.025, 0.030, 0.045, 0.98))
                    .border(1.0, if json_ok { c.border_muted } else { c.danger.border })
                    .scroll(ScrollSpec { stick_bottom: false })
                    .child(
                        rune::text_input(&s.pending_raw_json, TextStyle { size: 11.5, ..type_::BODY.mono() })
                            .key("pending-raw-json")
                            .label(s.i18n.t("tool-ide-json-title"))
                            .placeholder("{ }", c.text_faint)
                            .color(c.text_base)
                            .line_home_end(true)
                            .reveal_caret_on_focus(true)
                            .w_full().min_h(220.0)
                            .on_edit(|st: &mut AppState| &mut st.pending_raw_json)
                            .on_input_change(|st: &mut AppState, _| st.sync_pending_json_to_form())
                            .on_submit(|st: &mut AppState, _| {
                                st.pending_raw_json.insert("\n");
                                st.sync_pending_json_to_form();
                            }),
                    ),
            );
        if let Some(ref jerr) = s.pending_json_error {
            jp = jp.child(
                row().key("pending-json-error").w_full().px(10.0).py(6.0).radius(lt.r_control)
                    .fill(c.danger.bg).border(1.0, c.danger.border)
                    .child(text(jerr.clone()).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.danger.fg).wrap().w_full()),
            );
        }
        jp
    };

    let editor_body = match mode {
        ToolTargetEditorMode::Split => row().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0)
            .child(form)
            .child(build_json_pane()),
        ToolTargetEditorMode::Form => col().w_full().grow(1.0).shrink().min_h(0.0)
            .child(form),
        ToolTargetEditorMode::RawJson => col().w_full().grow(1.0).shrink().min_h(0.0)
            .child(build_json_pane()),
    };

    let footer = row().w_full().pt(4.0).center_y().gap(8.0)
        .child(spacer())
        .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.cancel_pending_import()).build(k).key("btn-cancel-import"))
        .child(Button::new(s.i18n.t("cat-import-confirm")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).state(if can_create { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.confirm_pending_import()).build(k).key("btn-confirm-import"));

    let mut right = glass_border(
        col().key("pending-import-card").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).padding(14.0).radius(lt.r_card).gap(8.0)
            .fill(lt.panel_bg)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(form_header)
        .child(editor_body);

    if let Some(ref err) = s.pending_form_error {
        right = right.child(
            row().key("pending-form-error").w_full().px(10.0).py(7.0).radius(lt.r_control).fill(c.danger.bg).border(1.0, c.danger.border)
                .child(text(err.clone()).font(k.ty.small_medium).color(c.danger.fg).wrap().w_full()),
        );
    }

    right = right
        .child(Divider::horizontal().build(k))
        .child(footer);

    row().w_full().grow(1.0).shrink().min_h(0.0).gap(14.0).transition(Transition::none()).child(repo_panel).child(right)
}

/// Dedicated `Import` Tab: Local Library selector on the left + two clean import action cards on the right.
fn import_instance_panel(s: &AppState, lt: &LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let repo_panel = local_repo_sidebar(s, lt, k);

    let action_card = |card_key: &'static str, highlighted: bool, title: String, desc: String, cta: El| {
        row().key(card_key).w_full().padding(14.0).radius(lt.r_control).center_y().gap(14.0)
            .fill(lt.inset_bg)
            .border(1.0, if highlighted { lt.accent_border } else { c.border_muted })
            .child(
                col().grow(1.0).shrink().min_w(0.0).gap(3.0)
                    .child(text(title).font(k.ty.text_small_medium).color(c.text_base))
                    .child(text(desc).font(k.ty.small).color(c.text_muted).wrap().w_full()),
            )
            .child(cta)
    };

    let scan_btn = Button::new(s.i18n.t("crt-opt1-btn"))
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .state(if s.busy { State::Disabled } else { State::Rest })
        .on_press(|st: &mut AppState| st.trigger(WorkerAction::InspectGameFolder))
        .build(k).key("btn-new-scan-folder");

    let json_btn = Button::new(s.i18n.t("crt-opt3-btn"))
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .state(if s.busy { State::Disabled } else { State::Rest })
        .on_press(|st: &mut AppState| st.trigger(WorkerAction::InspectInstanceRecipe))
        .build(k).key("btn-new-import-recipe");

    let mut right = glass_border(
        col().key("import-instance-card").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).padding(16.0).radius(lt.r_card).gap(12.0)
            .fill(lt.panel_bg)
            .transition(Transition::none()),
        s, 1.0, c.border_base, None,
    )
        .child(
            col().w_full().gap(4.0)
                .child(text(s.i18n.t("crt-import-tab-title")).font(k.ty.text_small_medium).color(c.text_base))
                .child(text(s.i18n.t("crt-import-tab-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
        )
        .child(Divider::horizontal().build(k))
        .child(action_card(
            "import-scan-card",
            true,
            s.i18n.t("crt-import-scan-title"),
            s.i18n.t("crt-import-scan-desc"),
            scan_btn,
        ))
        .child(action_card(
            "import-json-card",
            false,
            s.i18n.t("crt-import-json-title"),
            s.i18n.t("crt-import-json-desc"),
            json_btn,
        ));

    if let Some(ref err) = s.pending_form_error {
        right = right.child(
            row().key("pending-form-error").w_full().px(10.0).py(7.0).radius(lt.r_control).fill(c.danger.bg).border(1.0, c.danger.border)
                .child(text(err.clone()).font(k.ty.small_medium).color(c.danger.fg).wrap().w_full()),
        );
    }

    row().w_full().grow(1.0).shrink().min_h(0.0).gap(14.0).transition(Transition::none()).child(repo_panel).child(right)
}
