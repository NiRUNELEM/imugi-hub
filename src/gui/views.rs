use crate::gui::icons::svg_icon;
use crate::gui::progress::{self, SurfaceProgress};
use crate::gui::theme::{self, LiveTheme};
use crate::gui::views_home::{overview_tab, packs_tab, push_confirm_modal, push_third_party_risk_modal, push_update_warning_modal};
use crate::gui::views_hub::{hub_instances_view, hub_tools_view, push_welcome_modal};
use crate::gui::views_new::{addon_manager_view, find_updatable_addons, find_updatable_instances, new_instance_view};
use crate::gui::views_settings::settings_tab;
use crate::gui::views_tabs::{backup_tab, console_tab, instance_settings_tab, tool_log_tab, tool_publish_tab, tool_target_tab, tool_workbench_tab};
use crate::gui::{AppState, ConfirmAction, DragAxis, InstanceTab, Route, SourcesSubTab, ToolTab, WorkerAction};
use crate::services::{addon_service, launcher_service::{CheckStatus, HealthLevel}, package_store};
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Cx, Easing, Edge, El, ScrollFade, ScrollSpec, SurfaceFit, TextStyle, Transition, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

pub fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    let k = theme::kit_for_appearance(&s.settings.appearance);
    let lt = theme::from_appearance(&s.settings.appearance);
    let mut layer = Vec::new();
    let route_el = match s.route {
        Route::Home | Route::ToolsHub | Route::NewInstance | Route::AddonManager | Route::AppSettings => top_shell(s, cx, &k, &mut layer),
        Route::Instance { idx, tab } => instance_hero_shell(s, cx, idx, tab, &k, &mut layer),
        Route::ToolWorkspace { addon_idx, tab } => tool_workspace_shell(s, cx, addon_idx, tab, &k, &mut layer),
    };
    let mut root = col().key("app-root-shell").w_full().h_full().fill(lt.page_bg).clip_rounded(0.0);
    if s.suppress_hub_tab_hover {
        root = root.on_pointer_move(move |st: &mut AppState, p| {
            if p.y > 44.0 || p.x > 300.0 {
                st.suppress_hub_tab_hover = false;
            }
        });
    }
    if matches!(s.route, Route::Home | Route::ToolsHub | Route::NewInstance | Route::AddonManager | Route::AppSettings)
        && s.settings.appearance.bg_mode.eq_ignore_ascii_case("image")
    {
        if let Some(ref bg) = s.app_bg_image {
            root = root
                .child(
                    el().key("shell-bg-img").absolute(0.0, 0.0).w_full().h_full().clip_rounded(0.0)
                        .transition(Transition::none())
                        .pixels_fit(bg.pixels(), SurfaceFit::Fill),
                )
                .child(
                    maybe_blur(
                        el().key("shell-bg-scrim").absolute(0.0, 0.0).w_full().h_full()
                            .fill(lt.backdrop_scrim)
                            .transition(Transition::none()),
                        lt.blur_sigma,
                    ),
                );
        }
    }
    let base = root
        .child(route_el)
        .hover_motion_within(Curve::tween(0.10, Easing::EASE_OUT), Curve::tween(0.14, Easing::EASE_OUT));
    push_welcome_modal(s, &k, &mut layer);
    push_update_warning_modal(s, &k, &mut layer);
    push_confirm_modal(s, &k, &mut layer);
    push_third_party_risk_modal(s, &k, &mut layer);
    rune_kit::root(base, layer)
}

pub(crate) fn page_transition(s: &AppState) -> Transition {
    // Pure slide for non-blurred page containers; never place above backdrop_blur ancestors.
    if s.settings.appearance.page_transitions {
        Transition::offset(0.0, 6.0)
    } else {
        Transition::none()
    }
}

pub(crate) fn inner_tab_transition(s: &AppState) -> Transition {
    if s.settings.appearance.page_transitions {
        Transition::blur_replace()
    } else {
        Transition::none()
    }
}

pub(crate) fn roll_transition(s: &AppState) -> Transition {
    if s.settings.appearance.page_transitions {
        Transition::roll(Edge::Top)
    } else {
        Transition::none()
    }
}

pub(crate) fn scale_transition(s: &AppState) -> Transition {
    if s.settings.appearance.page_transitions {
        Transition::scale(0.96)
    } else {
        Transition::none()
    }
}

/// Attaches scroll-offset tracking, optional soft edge feathering (`edge_fade`), and always-on
/// click-and-drag scrolling with spring inertia to any scrollable viewport.
pub(crate) fn attach_drag_scroll(mut e: El, s: &AppState, key: &'static str, axis: DragAxis) -> El {
    let track = s.scroll_track(key);
    let hub_x = (axis == DragAxis::X && matches!(key, "hub-slide-strip" | "tools-slide-strip"))
        .then(|| s.hub_slide_x.clone());
    e = e.on_scroll_offset(move |pos| {
        track.sync(pos.offset[0], pos.offset[1], pos.max[0], pos.max[1]);
        if let Some(ref hx) = hub_x {
            hx.sync_x(pos.offset[0], pos.max[0]);
        }
    });
    if s.settings.appearance.edge_fade {
        let fade = if axis == DragAxis::X { 34.0 } else { 18.0 };
        e = e.scroll_fade(ScrollFade::feather(fade));
    }
    e.on_drag(move |st: &mut AppState, d, tx| st.drag_scroll(key, axis, d, tx))
}

/// Lets users grab directly on top of clickable cards to drag-scroll their parent viewport;
/// Rune automatically suppresses `on_press` only when pointer travel exceeds click slop.
pub(crate) fn attach_card_drag(e: El, _s: &AppState, key: &'static str, axis: DragAxis) -> El {
    e.on_drag(move |st: &mut AppState, d, tx| st.drag_scroll(key, axis, d, tx))
}

/// Applies `backdrop_blur` only when `sigma > 0.0` so zero-blur themes emit zero GPU blur passes.
fn maybe_blur(e: El, sigma: f32) -> El {
    if sigma > 0.0 { e.backdrop_blur(sigma) } else { e }
}

/// Applies a top-lit specular `border_gradient` when `glass_borders` is enabled, or a flat border otherwise.
pub(crate) fn glass_border(e: El, s: &AppState, width: f32, fallback: Color, top_tint: Option<Color>) -> El {
    if s.settings.appearance.glass_borders {
        let top = top_tint.unwrap_or(Color::p3a(1.0, 1.0, 1.0, 0.22));
        let bottom = Color::p3a(1.0, 1.0, 1.0, 0.05);
        e.border_gradient(width, top, bottom)
    } else {
        e.border(width, fallback)
    }
}

/// Vertically centered single-line input wrapper matching `rune-kit::TextInput` geometry so text
/// sits dead-center inside fixed-height fields instead of pinned to the top border.
#[allow(clippy::too_many_arguments)]
pub(crate) fn input_box<F: Fn(&mut AppState) -> &mut rune::TextEdit + 'static>(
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
                .on_edit(on_edit),
        )
}

/// Reusable zero-shift minimal line tab: constant weight 600 (0.0px shift), 2.5px bottom accent bar
/// flush with the divider, and a subtle active surface when rendered at 44px in shell top bars.
#[allow(clippy::too_many_arguments)]
pub(crate) fn browser_tab<F: Fn(&mut AppState) + 'static>(
    key: &'static str,
    group: &'static str,
    label: String,
    icon: Option<&rune::Image>,
    active: bool,
    height: f32,
    lt: &LiveTheme,
    k: &Kit,
    on_press: F,
) -> El {
    let c = &k.c;
    let is_top_bar = (height - 44.0).abs() < 0.5;
    let mut inner = row().grow(1.0).px(if is_top_bar { 14.0 } else { 13.0 }).center_y().gap(6.5);
    if let Some(ico) = icon {
        inner = inner.child(svg_icon(ico, 14.5, if active { lt.accent_fg } else { c.text_muted }));
    }
    inner = inner.child(
        text(label)
            .font(TextStyle { size: 13.0, weight: 600.0, ..k.ty.text_small_medium })
            .color(if active { c.text_base } else { c.text_muted }),
    );
    let bar = if active {
        el().key(format!("{group}-line"))
            .matched(group).matched_in_place().matched_motion(motion::REFLOW)
            .w_full().h(2.5).radius(if is_top_bar { 0.0 } else { 2.0 }).fill(lt.accent_fg)
    } else {
        el().w_full().h(2.5).fill(Color::TRANSPARENT)
    };
    let active_fill = if is_top_bar { Color::p3a(1.0, 1.0, 1.0, 0.06) } else { Color::TRANSPARENT };
    let mut tab = col().key(key).h(height);
    tab = if is_top_bar {
        let r_tab = lt.r_control.min(8.0);
        tab.corners([r_tab, r_tab, 0.0, 0.0])
    } else {
        tab.radius(lt.r_chip)
    };
    tab = tab
        .fill(if active { active_fill } else { Color::TRANSPARENT })
        .hover_fill(if active { active_fill } else { Color::p3a(1.0, 1.0, 1.0, 0.045) })
        .motion(motion::SNAPPY).press_scale(0.985).focusable(true)
        .on_press(on_press);
    if is_top_bar {
        tab = tab.child(el().w_full().h(2.5).fill(Color::TRANSPARENT));
    }
    tab.child(inner).child(bar)
}

/// Inline status label + flat percentage/result readout rendered inside the Top Bar (or About brand card) when a global task runs.
pub(crate) fn top_progress_pill(sp: &SurfaceProgress, lt: &LiveTheme, s: &AppState, k: &Kit) -> El {
    let pal = progress::palette(sp.tone, lt, k);
    let single_line = sp.label.lines().next().unwrap_or("").trim().to_string();
    row()
        .key("topbar-progress-pill")
        .grow(1.0).shrink().center_y().gap(8.0)
        .transition(Transition::none())
        .child(spacer())
        .child(
            text(single_line)
                .font(TextStyle { size: 12.0, weight: 600.0, ..k.ty.small_medium })
                .color(pal.fg)
                .shrink()
                .truncate(),
        )
        .child(progress::status_readout(sp, &s.icons, &s.i18n, lt, k, true))
}

/// Shared right-edge App-Update button reused identically in both Settings (with Check button when idle)
/// and Home/ToolsHub (slides in cleanly from the far right when an update is available, zero text clutter,
/// and auto-restarts once staged).
fn app_update_topbar_slot(s: &AppState, lt: &LiveTheme, k: &Kit, glass_bg: Color, show_check_when_idle: bool) -> Option<El> {
    let c = &k.c;
    let slide_from_right = |e: El| {
        e.transition(Transition::none())
    };
    let io_busy = s.busy || addon_service::any_addon_or_io_busy();
    if s.staged_app_update.is_some() {
        let can_restart = !io_busy;
        return Some(slide_from_right(
            row().key("app-update-topbar-slot").center_y().child(
                row().key("btn-restart-app-update").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(if can_restart { Color::p3a(0.14, 0.56, 0.34, 0.96) } else { c.layer_03 })
                    .hover_fill(if can_restart { Color::p3a(0.18, 0.66, 0.40, 1.0) } else { c.layer_03 })
                    .border(1.5, if can_restart { c.success.icon } else { c.border_muted }).motion(motion::SNAPPY).press_scale(0.97).focusable(can_restart)
                    .on_press(move |st: &mut AppState| if can_restart && !st.busy && !addon_service::any_addon_or_io_busy() { st.restart_staged_app_update(); })
                    .child(svg_icon(&s.icons.refresh_cw, 13.5, if can_restart { Color::WHITE } else { c.text_faint }))
                    .child(text(s.i18n.t("set-upd-restart-now")).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if can_restart { Color::WHITE } else { c.text_faint })),
            ),
        ));
    }

    if let Some(info) = s.app_update_info.as_ref().filter(|u| u.update_available) {
        let ic = info.clone();
        let can_install = !io_busy && info.sha256.is_some();
        return Some(slide_from_right(
            row().key("app-update-topbar-slot").center_y().child(
                row().key("btn-apply-app-update").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(if can_install { c.warning.bg } else { c.layer_03 })
                    .hover_fill(if can_install { Color::p3a(0.36, 0.26, 0.08, 0.98) } else { c.layer_03 })
                    .border(1.0, if can_install { c.warning.border } else { c.border_muted })
                    .hover_border(if can_install { c.warning.icon } else { c.border_muted })
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(can_install)
                    .on_press(move |st: &mut AppState| if can_install && !st.busy && !addon_service::any_addon_or_io_busy() { st.trigger(WorkerAction::ApplyAppUpdate(ic.clone())); })
                    .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if can_install { c.warning.icon } else { c.text_faint }))
                    .child(text(s.i18n.tf("nav-app-update-pill", &[("ver", &info.latest_version)])).font(TextStyle { size: 12.0, weight: 700.0, ..k.ty.text_small_medium }).color(if can_install { c.warning.fg } else { c.text_faint })),
            ),
        ));
    }

    if !show_check_when_idle {
        return None;
    }

    Some(
        row().key("app-update-topbar-slot").center_y().transition(Transition::none()).child(
            row().key("btn-check-app-update").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                .on_press(|st: &mut AppState| if !st.busy { st.check_app_update_now(); })
                .child(svg_icon(&s.icons.refresh_cw, 13.5, if s.busy { c.text_faint } else { c.text_base }))
                .child(text(s.i18n.t("set-upd-check")).font(k.ty.text_small_medium).color(if s.busy { c.text_faint } else { c.text_base })),
        ),
    )
}

/// Level 1 Shell (Home Hub, Tools Hub, Instance Manager, App Settings) with full-surface Top Bar progress loader.
fn top_shell(s: &AppState, cx: &mut Cx<AppState>, k: &Kit, layer: &mut Vec<El>) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let global_sp = s.top_shell_progress();
    let glass_bg = lt.button_bg;
    let guide_btn = row()
        .key("btn-open-welcome").label(s.i18n.t("nav-welcome-guide")).size(30.0, 30.0).center().radius(lt.r_control)
        .fill(if s.welcome_modal_open { lt.accent_bg } else { glass_bg })
        .hover_fill(if s.welcome_modal_open { lt.accent_bg } else { lt.button_hover_bg })
        .border(1.0, if s.welcome_modal_open { lt.accent_border } else { c.border_strong }).hover_border(lt.accent_border)
        .motion(motion::SNAPPY).press_scale(0.96).focusable(true)
        .on_press(|st: &mut AppState| st.open_welcome_modal())
        .child(svg_icon(&s.icons.lightbulb, 15.5, if s.welcome_modal_open { lt.accent_fg } else { c.text_muted }));
    let gear_btn = row()
        .key("nav-settings").label(s.i18n.t("nav-settings")).size(30.0, 30.0).center().radius(lt.r_control)
        .fill(glass_bg).hover_fill(lt.button_hover_bg)
        .border(1.0, c.border_strong).hover_border(lt.accent_border)
        .motion(motion::SNAPPY).press_scale(0.96).focusable(true)
        .on_press(|st: &mut AppState| st.open_app_settings())
        .child(svg_icon(&s.icons.settings, 15.5, c.text_muted));

    let ci = cx.chrome_insets();
    let mut top_bar_inner = row().key("top-bar-inner").w_full().h_full()
        .pl(16.0 + ci.leading).pr(14.0 + ci.trailing).center_y().gap(10.0)
        .window_drag().transition(Transition::none());

    match s.route {
        Route::Home | Route::ToolsHub => {
            let on_tools = s.route == Route::ToolsHub;
            let mut tab_home = browser_tab(
                "btn-tab-home", "hub-browser-tab", s.i18n.t("hub-title"),
                Some(&s.icons.layout_grid), !on_tools, 44.0, &lt, k,
                |st: &mut AppState| if !st.busy { st.back_to_hub(); },
            );
            let mut tab_tools = browser_tab(
                "btn-hub-tools", "hub-browser-tab", s.i18n.t("nav-tools"),
                Some(&s.icons.wrench), on_tools, 44.0, &lt, k,
                |st: &mut AppState| if !st.busy { st.open_tools_hub(); },
            );
            if s.suppress_hub_tab_hover {
                let active_fill = Color::p3a(1.0, 1.0, 1.0, 0.06);
                tab_home = tab_home
                    .hover_fill(if !on_tools { active_fill } else { Color::TRANSPARENT })
                    .on_hover_change(|st: &mut AppState, inside, _| {
                        if !inside {
                            st.suppress_hub_tab_hover = false;
                        }
                    });
                tab_tools = tab_tools.hover_fill(if on_tools { active_fill } else { Color::TRANSPARENT });
            }
            let top_tabs = row().key("hub-browser-tabs").h(44.0).gap(4.0)
                .transition(Transition::none())
                .child(tab_home)
                .child(tab_tools);

            top_bar_inner = top_bar_inner.child(top_tabs);

            if let Some(sp) = global_sp {
                top_bar_inner = top_bar_inner.child(top_progress_pill(sp, &lt, s, k));
            } else {
                let primary_btn = if on_tools {
                    let has_addon_upd = !find_updatable_addons(s).is_empty();
                    let mut btn = row().key("btn-tools-manage-addons").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(lt.accent_solid).hover_fill(lt.accent_solid_hover)
                        .border(1.0, if has_addon_upd { c.warning.icon } else { lt.accent_border })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .transition(Transition::none())
                        .on_press(|st: &mut AppState| if !st.busy { st.open_addon_manager(); })
                        .child(text(s.i18n.t("addon-manage")).font(TextStyle { size: 12.5, weight: 600.0, ..k.ty.text_small_medium }).color(Color::WHITE));
                    if has_addon_upd {
                        btn = btn.child(el().key("addon-mgr-upd-dot").size(7.0, 7.0).radius(3.5).fill(c.warning.icon));
                    }
                    btn
                } else {
                    let has_inst_upd = !find_updatable_instances(s).is_empty();
                    let mut btn = row().key("btn-hub-create").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.5)
                        .fill(lt.accent_solid).hover_fill(lt.accent_solid_hover)
                        .border(1.0, if has_inst_upd { c.warning.icon } else { lt.accent_border })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .transition(Transition::none())
                        .on_press(|st: &mut AppState| if !st.busy { st.open_new_instance_page(); })
                        .child(svg_icon(&s.icons.layers, 14.0, Color::WHITE))
                        .child(text(s.i18n.t("nav-new")).font(TextStyle { size: 12.5, weight: 600.0, ..k.ty.text_small_medium }).color(Color::WHITE));
                    if has_inst_upd {
                        btn = btn.child(el().key("inst-mgr-upd-dot").size(7.0, 7.0).radius(3.5).fill(c.warning.icon));
                    }
                    btn
                };
                let mut right_cluster = row().key("hub-right-cluster").grow(1.0).shrink().center_y().gap(8.0)
                    .transition(Transition::none())
                    .child(spacer())
                    .child(primary_btn.frame_motion(motion::REFLOW))
                    .child(guide_btn.frame_motion(motion::REFLOW))
                    .child(gear_btn.frame_motion(motion::REFLOW));
                if let Some(upd_slot) = app_update_topbar_slot(s, &lt, k, glass_bg, false) {
                    right_cluster = right_cluster.child(upd_slot);
                }
                top_bar_inner = top_bar_inner.child(right_cluster);
            }
        }
        Route::NewInstance => {
            let updates = find_updatable_instances(s);
            let upd_pairs: Vec<_> = updates.iter().map(|(i, r)| (i.id.clone(), (*r).clone())).collect();
            let in_upd_page = s.catalog_updates_view;
            let bar_title = if in_upd_page { s.i18n.t("cat-nav-updates") } else { s.i18n.t("new-title") };
            top_bar_inner = top_bar_inner.child(
                row().key("new-bar-left").center_y().gap(10.0)
                    .transition(Transition::none())
                    .child(
                        row().key("btn-new-back").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                            .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                            .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
                            .on_press(move |st: &mut AppState| {
                                if st.catalog_updates_view {
                                    st.catalog_updates_view = false;
                                } else {
                                    st.back_to_hub();
                                }
                            })
                            .child(svg_icon(&s.icons.arrow_left, 14.0, c.text_base))
                            .child(text(s.i18n.t("nav-back")).font(k.ty.text_small_medium).color(c.text_base)),
                    )
                    .child(text(bar_title).font(TextStyle { size: 15.5, weight: 700.0, ..type_::TITLE }).color(c.text_base)),
            );
            if let Some(sp) = global_sp {
                top_bar_inner = top_bar_inner.child(top_progress_pill(sp, &lt, s, k));
            } else if in_upd_page {
                let cnt = upd_pairs.len().to_string();
                let can_all = !s.busy && !upd_pairs.is_empty();
                let upd_all_btn = row().key("btn-cat-update-all").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(if can_all { lt.accent_solid } else { c.layer_03 })
                    .hover_fill(if can_all { lt.accent_solid_hover } else { c.layer_03 })
                    .border(1.0, if can_all { lt.accent_border } else { c.border_muted })
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(can_all)
                    .on_press(move |st: &mut AppState| if can_all && !st.busy { st.trigger(WorkerAction::UpdateAllCatalogInstances(upd_pairs.clone())); })
                    .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if can_all { Color::WHITE } else { c.text_faint }))
                    .child(text(s.i18n.tf("cat-update-all", &[("count", &cnt)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if can_all { Color::WHITE } else { c.text_faint }));
                top_bar_inner = top_bar_inner
                    .child(el().key("new-bar-spacer").grow(1.0).transition(Transition::none()))
                    .child(upd_all_btn.transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT));
            } else {
                let sources_btn = row().key("btn-cat-open-sources").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                    .transition(Transition::none())
                    .on_press(|st: &mut AppState| if !st.busy { st.open_sources_subtab(SourcesSubTab::Instances); })
                    .child(text(s.i18n.t("set-nav-sources")).font(k.ty.text_small_medium).color(if s.busy { c.text_faint } else { c.text_base }));
                let right_action = if upd_pairs.len() == 1 {
                    let (inst_id, rec) = upd_pairs[0].clone();
                    let name = updates[0].0.display_name.clone();
                    row().key("btn-cat-update-single").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(if s.busy { c.layer_03 } else { lt.accent_solid })
                        .hover_fill(if s.busy { c.layer_03 } else { lt.accent_solid_hover })
                        .border(1.0, if s.busy { c.border_muted } else { lt.accent_border })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .on_press(move |st: &mut AppState| if !st.busy { st.start_update_catalog_instance(inst_id.clone(), rec.clone()); })
                        .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if s.busy { c.text_faint } else { Color::WHITE }))
                        .child(text(s.i18n.tf("mgr-update-one", &[("name", &name)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if s.busy { c.text_faint } else { Color::WHITE }))
                } else if upd_pairs.len() > 1 {
                    let cnt = upd_pairs.len().to_string();
                    row().key("btn-cat-open-updates").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(if s.busy { c.layer_03 } else { lt.accent_solid })
                        .hover_fill(if s.busy { c.layer_03 } else { lt.accent_solid_hover })
                        .border(1.0, if s.busy { c.border_muted } else { lt.accent_border })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .on_press(|st: &mut AppState| if !st.busy { st.catalog_updates_view = true; })
                        .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if s.busy { c.text_faint } else { Color::WHITE }))
                        .child(text(s.i18n.tf("mgr-updates-count", &[("count", &cnt)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if s.busy { c.text_faint } else { Color::WHITE }))
                } else {
                    row().key("btn-cat-check-updates").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .on_press(|st: &mut AppState| if !st.busy { st.trigger(WorkerAction::RefreshCatalog); })
                        .child(svg_icon(&s.icons.refresh_cw, 13.5, if s.busy { c.text_faint } else { c.text_base }))
                        .child(text(s.i18n.t("cat-check-updates")).font(k.ty.text_small_medium).color(if s.busy { c.text_faint } else { c.text_base }))
                };
                top_bar_inner = top_bar_inner
                    .child(el().key("new-bar-spacer").grow(1.0).transition(Transition::none()))
                    .child(sources_btn)
                    .child(right_action.transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT));
            }
        }
        Route::AddonManager => {
            let updates = find_updatable_addons(s);
            let upd_list: Vec<_> = updates.iter().map(|(_, a)| (*a).clone()).collect();
            let in_upd_page = s.addon_updates_view;
            let bar_title = if in_upd_page { s.i18n.t("cat-nav-updates") } else { s.i18n.t("addon-mgr-title") };
            top_bar_inner = top_bar_inner.child(
                row().key("addon-bar-left").center_y().gap(10.0)
                    .transition(Transition::none())
                    .child(
                        row().key("btn-addon-back").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                            .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                            .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
                            .on_press(|st: &mut AppState| {
                                if st.addon_updates_view {
                                    st.addon_updates_view = false;
                                } else {
                                    st.open_tools_hub();
                                }
                            })
                            .child(svg_icon(&s.icons.arrow_left, 14.0, c.text_base))
                            .child(text(s.i18n.t("nav-back")).font(k.ty.text_small_medium).color(c.text_base)),
                    )
                    .child(text(bar_title).font(TextStyle { size: 15.5, weight: 700.0, ..type_::TITLE }).color(c.text_base)),
            );
            let addon_busy = s.busy || addon_service::any_addon_or_io_busy();
            if let Some(sp) = global_sp {
                top_bar_inner = top_bar_inner.child(top_progress_pill(sp, &lt, s, k));
            } else if in_upd_page {
                let cnt = upd_list.len().to_string();
                let can_all = !addon_busy && !upd_list.is_empty();
                let upd_all_btn = row().key("btn-addon-update-all").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(if can_all { lt.accent_solid } else { c.layer_03 })
                    .hover_fill(if can_all { lt.accent_solid_hover } else { c.layer_03 })
                    .border(1.0, if can_all { lt.accent_border } else { c.border_muted })
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(can_all)
                    .on_press(move |st: &mut AppState| if can_all && !st.busy && !addon_service::any_addon_or_io_busy() {
                        st.trigger(WorkerAction::UpdateAllAddons(upd_list.clone()));
                    })
                    .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if can_all { Color::WHITE } else { c.text_faint }))
                    .child(text(s.i18n.tf("cat-update-all", &[("count", &cnt)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if can_all { Color::WHITE } else { c.text_faint }));
                top_bar_inner = top_bar_inner
                    .child(el().key("addon-bar-spacer").grow(1.0).transition(Transition::none()))
                    .child(upd_all_btn.transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT));
            } else {
                let sources_btn = row().key("btn-addons-open-sources").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                    .transition(Transition::none())
                    .on_press(|st: &mut AppState| if !st.busy { st.open_sources_subtab(SourcesSubTab::Addons); })
                    .child(text(s.i18n.t("set-nav-sources")).font(k.ty.text_small_medium).color(if s.busy { c.text_faint } else { c.text_base }));
                let right_action = if upd_list.len() == 1 {
                    let upd = upd_list[0].clone();
                    let name = upd.name.clone();
                    let single_busy = addon_busy || addon_service::is_addon_busy(&upd.id);
                    row().key("btn-addon-update-single").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(if single_busy { c.layer_03 } else { lt.accent_solid })
                        .hover_fill(if single_busy { c.layer_03 } else { lt.accent_solid_hover })
                        .border(1.0, if single_busy { c.border_muted } else { lt.accent_border })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!single_busy)
                        .on_press(move |st: &mut AppState| if !single_busy && !st.busy { st.request_confirm(ConfirmAction::InstallAddon(upd.clone())); })
                        .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if single_busy { c.text_faint } else { Color::WHITE }))
                        .child(text(s.i18n.tf("mgr-update-one", &[("name", &name)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if single_busy { c.text_faint } else { Color::WHITE }))
                } else if upd_list.len() > 1 {
                    let cnt = upd_list.len().to_string();
                    row().key("btn-addon-open-updates").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(if s.busy { c.layer_03 } else { lt.accent_solid })
                        .hover_fill(if s.busy { c.layer_03 } else { lt.accent_solid_hover })
                        .border(1.0, if s.busy { c.border_muted } else { lt.accent_border })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .on_press(|st: &mut AppState| if !st.busy { st.addon_updates_view = true; })
                        .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if s.busy { c.text_faint } else { Color::WHITE }))
                        .child(text(s.i18n.tf("mgr-updates-count", &[("count", &cnt)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if s.busy { c.text_faint } else { Color::WHITE }))
                } else {
                    row().key("btn-addon-check-updates").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                        .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                        .on_press(|st: &mut AppState| if !st.busy { st.trigger(WorkerAction::RefreshAddonSources); })
                        .child(svg_icon(&s.icons.refresh_cw, 13.5, if s.busy { c.text_faint } else { c.text_base }))
                        .child(text(s.i18n.t("cat-check-updates")).font(k.ty.text_small_medium).color(if s.busy { c.text_faint } else { c.text_base }))
                };
                top_bar_inner = top_bar_inner
                    .child(el().key("addon-bar-spacer").grow(1.0).transition(Transition::none()))
                    .child(sources_btn)
                    .child(right_action.transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT));
            }
        }
        _ => {
            top_bar_inner = top_bar_inner.child(
                row().key("set-bar-left").center_y().gap(10.0)
                    .transition(Transition::none())
                    .child(
                        row().key("btn-set-back").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                            .fill(glass_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
                            .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
                            .on_press(|st: &mut AppState| st.back_to_hub())
                            .child(svg_icon(&s.icons.arrow_left, 14.0, c.text_base))
                            .child(text(s.i18n.t("nav-back")).font(k.ty.text_small_medium).color(c.text_base)),
                    )
                    .child(text(s.i18n.t("set-title")).font(TextStyle { size: 15.5, weight: 700.0, ..type_::TITLE }).color(c.text_base)),
            );
            let on_about = matches!(s.settings_tab, crate::gui::SettingsTab::General | crate::gui::SettingsTab::About);
            if let Some(sp) = global_sp.filter(|_| !on_about) {
                top_bar_inner = top_bar_inner.child(top_progress_pill(sp, &lt, s, k));
            } else {
                top_bar_inner = top_bar_inner.child(el().key("set-bar-spacer").grow(1.0).transition(Transition::none()));
                if !on_about {
                    if let Some(upd_slot) = app_update_topbar_slot(s, &lt, k, glass_bg, false) {
                        top_bar_inner = top_bar_inner.child(upd_slot);
                    }
                }
                let cur_lang_lbl = s.i18n.available.iter()
                    .find(|loc| loc.code.eq_ignore_ascii_case(&s.i18n.active))
                    .map(|loc| loc.name.clone())
                    .unwrap_or_else(|| s.i18n.active.to_uppercase());
                let lang_trigger = row().key("set-lang-topbar-slot").px(10.0).h(28.0).radius(lt.r_control).center_y().gap(6.0)
                    .transition(Transition::none())
                    .fill(if s.lang_dropdown_open { lt.accent_bg } else { glass_bg })
                    .hover_fill(lt.button_hover_bg)
                    .border(1.0, if s.lang_dropdown_open { lt.accent_border } else { c.border_strong })
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
                    .on_press(|st: &mut AppState| st.lang_dropdown_open = !st.lang_dropdown_open)
                    .child(text(cur_lang_lbl).font(k.ty.small_medium).color(c.text_base))
                    .child(svg_icon(&s.icons.chevron_down, 12.5, c.text_muted));
                top_bar_inner = top_bar_inner.child(lang_trigger);

                if s.lang_dropdown_open {
                    let mut menu_box = glass_border(
                        col().key("set-lang-popover").min_w(116.0).padding(5.0).radius(lt.r_card).gap(2.0)
                            .fill(c.layer_01)
                            .shadow(8.0, 22.0, Color::p3a(0.0, 0.0, 0.0, 0.42))
                            .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
                        s, 1.0, c.border_strong, None,
                    );
                    for loc in &s.i18n.available {
                        let active = loc.code.eq_ignore_ascii_case(&s.i18n.active);
                        let code = loc.code.clone();
                        menu_box = menu_box.child(
                            row().key(format!("btn-lang-{}", loc.code)).w_full().px(9.0).h(28.0).radius(lt.r_chip).center_y().gap(8.0)
                                .fill(if active { lt.accent_bg } else { Color::TRANSPARENT })
                                .hover_fill(if active { lt.accent_bg } else { c.hover })
                                .motion(motion::SNAPPY).press_scale(0.98).focusable(true)
                                .on_press(move |st: &mut AppState| st.switch_ui_locale(&code))
                                .child(text(loc.name.clone()).font(k.ty.small_medium).color(if active { c.text_base } else { c.text_muted }).grow(1.0).shrink())
                                .child(if active { el().size(6.0, 6.0).radius(999.0).fill(lt.accent_fg) } else { el().size(6.0, 6.0) }),
                        );
                    }
                    let right_pad = (cx.chrome_insets().trailing + 14.0).max(16.0);
                    layer.push(
                        el().key("set-lang-backdrop").absolute(0.0, 0.0).w_full().h_full().fill(Color::TRANSPARENT)
                            .on_press(|st: &mut AppState| st.lang_dropdown_open = false),
                    );
                    layer.push(
                        row().absolute(0.0, 46.0).w_full().pr(right_pad)
                            .child(spacer())
                            .child(menu_box),
                    );
                }
            }
        }
    }

    let on_settings_about = s.route == Route::AppSettings && matches!(s.settings_tab, crate::gui::SettingsTab::General | crate::gui::SettingsTab::About);
    let show_upd_chrome = matches!(s.route, Route::Home | Route::ToolsHub | Route::AppSettings) && !on_settings_about;
    let has_staged = show_upd_chrome && s.staged_app_update.is_some();

    let mut top_bar = maybe_blur(
        col().key("app-top-bar").w_full().h(44.0).clip_rounded(0.0)
            .fill(lt.top_bar_bg)
            .transition(Transition::none()),
        lt.blur_sigma,
    );
    if let Some(sp) = global_sp.filter(|_| !on_settings_about) {
        top_bar = top_bar.child(progress::progress_bg_layer(sp, &lt, k));
    } else if has_staged {
        top_bar = top_bar.child(
            el().key("top-bar-tint-staged").absolute(0.0, 0.0).w_full().h_full()
                .fill(Color::p3a(0.16, 0.72, 0.44, 0.18)).transition(Transition::none()),
        );
    }
    top_bar = top_bar.child(top_bar_inner);
    let default_div = if has_staged { c.success.border } else { c.border_muted };
    let top_divider = el().key("app-top-divider").w_full().h(1.0)
        .fill(progress::border_color(global_sp, default_div, &lt, k))
        .transition(Transition::none());

    let hub_horiz = s.settings.appearance.hub_scroll_mode.eq_ignore_ascii_case("horizontal");
    let body_area = match s.route {
        Route::AppSettings => col().key("body-settings").w_full().grow(1.0).shrink().min_h(0.0).padding(22.0)
            .transition(Transition::none())
            .child(col().key("page-settings").w_full().grow(1.0).shrink().min_h(0.0).items_center().transition(Transition::none()).child(settings_tab(s, cx, k))),
        Route::NewInstance => col().key("body-new").w_full().grow(1.0).shrink().min_h(0.0).padding(22.0)
            .transition(Transition::none())
            .child(col().key("page-new").w_full().grow(1.0).shrink().min_h(0.0).transition(Transition::none()).child(new_instance_view(s, k))),
        Route::AddonManager => col().key("body-addons").w_full().grow(1.0).shrink().min_h(0.0).padding(22.0)
            .transition(Transition::none())
            .child(col().key("page-addons").w_full().grow(1.0).shrink().min_h(0.0).transition(Transition::none()).child(addon_manager_view(s, k))),
        Route::ToolsHub => {
            let mut pane = col().key("tools-scroll").w_full().grow(1.0).shrink().min_h(0.0).padding(22.0)
                .transition(page_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT);
            if hub_horiz {
                pane = pane.on_wheel(|st: &mut AppState, ev, tx| st.wheel_slide_x("tools-slide-strip", ev, tx));
            } else {
                pane = attach_drag_scroll(pane.scroll(ScrollSpec { stick_bottom: false }), s, "tools-scroll", DragAxis::Y);
            }
            pane.child(col().key("page-tools-hub").w_full().transition(Transition::none()).child(hub_tools_view(s, cx, k)))
        }
        _ => {
            let mut pane = col().key("hub-scroll").w_full().grow(1.0).shrink().min_h(0.0).padding(22.0)
                .transition(page_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT);
            if hub_horiz {
                pane = pane.on_wheel(|st: &mut AppState, ev, tx| st.wheel_slide_x("hub-slide-strip", ev, tx));
            } else {
                pane = attach_drag_scroll(pane.scroll(ScrollSpec { stick_bottom: false }), s, "hub-scroll", DragAxis::Y);
            }
            pane.child(col().key("page-home").w_full().transition(Transition::none()).child(hub_instances_view(s, cx, k)))
        }
    };

    // Paint body first and pin top-bar chrome above it without transition layers so backdrop_blur samples wallpaper on frame 0.
    col().key("shell-top").w_full().h_full().clip_rounded(0.0)
        .transition(Transition::none())
        .child(col().key("shell-top-body").w_full().h_full().pt(45.0).transition(Transition::none()).child(body_area))
        .child(col().key("shell-top-chrome").absolute(0.0, 0.0).w_full().transition(Transition::none()).child(top_bar).child(top_divider))
}

/// Level 2 Shell (Instance): Full-Bleed HD Cover + Frosted Top Bar + Center Stage + Frosted Bottom Bar.
fn instance_hero_shell(s: &AppState, cx: &Cx<AppState>, idx: usize, active_tab: InstanceTab, k: &Kit, layer: &mut Vec<El>) -> El {
    let ci = cx.chrome_insets();
    let win_w = cx.layout_with("app-root-shell", |r| r[2]).unwrap_or(1140.0);
    let narrow_chrome = ci.trailing > 0.0 && win_w < 1040.0;
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let inst = s.instances.get(idx);
    let title = inst.map(|p| p.display_name.clone()).unwrap_or_else(|| "Instance".into());
    let server_tag = inst.map(|p| p.effective_server()).unwrap_or_else(|| "GLOBAL".into());
    let exe_name = inst.map(|p| p.executable_name.as_str()).unwrap_or("");
    let src_tag = inst.map(|p| p.source_lang.to_uppercase()).unwrap_or_else(|| "JP".into());
    let patched_tag = s.report.patched_lang.as_deref()
        .or_else(|| inst.map(|p| p.target_lang.as_str()))
        .unwrap_or("TH")
        .to_uppercase();

    let session_active = s.report.game_running || s.report.launcher_running;
    let has_fail = s.report.checks.iter().any(|ch| ch.status == CheckStatus::Fail)
        || s.report.packs.iter().any(|p| !p.ok);
    let unconfigured_only = s.report.game_dir.is_none() && !has_fail && !s.report.stale_backup_mismatch;
    let is_shortcut = inst.is_some_and(|g| g.is_launcher_only());
    let (badge_label, status_col, status_icon) = if s.busy {
        (s.i18n.t("status-scanning"), c.info, &s.icons.loader)
    } else if is_shortcut {
        if s.report.can_launch_safely {
            (s.i18n.t("crt-status-ready"), c.success, &s.icons.check_circle)
        } else if session_active {
            (s.i18n.t("card-running"), c.info, &s.icons.gamepad)
        } else {
            (s.i18n.t("status-setup-needed"), c.warning, &s.icons.info_circle)
        }
    } else if unconfigured_only {
        (s.i18n.tf("status-original", &[("lang", &src_tag)]), c.info, &s.icons.info_circle)
    } else {
        match s.report.health {
            HealthLevel::SafePatched => (s.i18n.tf("status-patched", &[("lang", &patched_tag)]), c.success, &s.icons.check_circle),
            HealthLevel::SafeOriginal => (s.i18n.tf("status-original", &[("lang", &src_tag)]), c.info, &s.icons.info_circle),
            HealthLevel::UpdateDetected => (s.i18n.t("status-update-ready"), c.warning, &s.icons.arrow_up_circle),
            HealthLevel::ActionRequired => (s.i18n.t("status-setup-needed"), if has_fail { c.danger } else { c.warning }, &s.icons.alert_triangle),
        }
    };

    let alert_checks = if unconfigured_only || is_shortcut {
        0
    } else {
        s.report.checks.iter().filter(|ch| ch.status != CheckStatus::Pass).count()
    };
    let cover_img = inst.map(|g| s.cover_for(&g.id)).unwrap_or(&s.default_cover);
    let icon_img = inst.map(|g| s.icon_for(&g.id)).unwrap_or(&s.brand_icon);
    let subtitle = if is_shortcut {
        let srv_raw = inst.map(|g| g.server.trim()).unwrap_or("");
        if srv_raw.is_empty() {
            format!("{} · {exe_name}", s.i18n.t("crt-mode-launcher"))
        } else {
            format!("{} · {} · {exe_name}", srv_raw.to_ascii_uppercase(), s.i18n.t("crt-mode-launcher"))
        }
    } else {
        s.i18n.tf("hero-subtitle", &[("server", &server_tag), ("ver", &s.report.live_base_version), ("exe", exe_name)])
    };

    let top_tab = |key: &'static str, label: String, tab: InstanceTab| {
        browser_tab(key, "inst-tab-pill", label, None, active_tab == tab, 44.0, &lt, k, move |st: &mut AppState| st.open_instance_tab(idx, tab))
    };

    let mut tab_group = row()
        .key("inst-tab-bar").h(44.0).gap(2.0)
        .transition(Transition::none())
        .child(top_tab("nav-inst-overview", s.i18n.t("ws-overview"), InstanceTab::Overview));
    if !is_shortcut {
        tab_group = tab_group
            .child(top_tab("nav-inst-packs", s.i18n.t("ws-packs"), InstanceTab::Packages))
            .child(top_tab("nav-inst-backup", s.i18n.t("ws-backup"), InstanceTab::Backup));
    }
    tab_group = tab_group
        .child(top_tab("nav-inst-settings", s.i18n.t("ws-settings"), InstanceTab::Settings))
        .child(top_tab("nav-inst-console", s.i18n.t("ws-console"), InstanceTab::Log));

    let sel_pack = inst.and_then(|g| package_store::resolve_selected_pack(&s.app_root, g, &s.packages));
    let sel_lang = sel_pack.as_ref().map(|p| p.lang_code.to_uppercase()).unwrap_or_else(|| patched_tag.clone());
    let can_refresh = !s.busy && !session_active;
    let can_restore = !s.busy && !session_active && s.report.can_restore;
    let has_game = s.report.game_dir.is_some();
    let has_pack = sel_pack.as_ref().is_some_and(|p| p.ready_to_patch);
    let can_patch = !s.busy && !session_active && s.report.can_apply_patch && has_pack;
    let can_guide_patch = !s.busy && !session_active && (can_patch || !has_game || !has_pack);
    let glass_bg = lt.button_bg;

    let refresh_btn = row().key("btn-inst-refresh").label(s.i18n.t("pkg-refresh")).size(30.0, 30.0).radius(lt.r_control).center()
        .fill(if can_refresh { glass_bg } else { c.layer_03 })
        .hover_fill(if can_refresh { lt.button_hover_bg } else { c.layer_03 })
        .border(1.0, if can_refresh { c.border_strong } else { c.border_muted })
        .hover_border(if can_refresh { lt.accent_border } else { c.border_muted })
        .motion(motion::SNAPPY).press_scale(0.95).focusable(can_refresh)
        .on_press(move |st: &mut AppState| if can_refresh && !st.busy { st.request_manual_refresh(); })
        .child(svg_icon(&s.icons.refresh_cw, 14.5, if can_refresh { c.text_base } else { c.text_faint }));

    let (hero_pl, hero_pr) = if narrow_chrome {
        (16.0, 16.0)
    } else {
        (16.0 + ci.leading, 14.0 + ci.trailing)
    };
    let mut top_row = row()
        .w_full().h(44.0).pl(hero_pl).pr(hero_pr).center_y().gap(10.0).window_drag()
        .transition(Transition::none())
        .child(
            row().key("btn-back-hub").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                .fill(glass_bg).hover_fill(lt.button_hover_bg)
                .border(1.0, c.border_strong).hover_border(lt.accent_border)
                .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
                .on_press(|st: &mut AppState| st.back_to_hub())
                .child(svg_icon(&s.icons.arrow_left, 14.0, c.text_base))
                .child(text(s.i18n.t("nav-back")).font(k.ty.text_small_medium).color(c.text_base)),
        )
        .child(tab_group)
        .child(refresh_btn)
        .child(spacer());

    // Single merged Status + Alert button (opens Diagnostics; avoids duplicate warning icons side by side).
    let show_alert_cnt = alert_checks > 0 && !s.busy;
    let merged_ico = if show_alert_cnt { &s.icons.alert_triangle } else { status_icon };
    let merged_ico_col = if show_alert_cnt {
        if has_fail { c.danger.icon } else { c.warning.icon }
    } else {
        status_col.icon
    };
    let merged_lbl = if show_alert_cnt {
        format!("{badge_label} · {}", s.i18n.tf("hero-check-failed", &[("count", &alert_checks.to_string())]))
    } else {
        badge_label.clone()
    };
    let status_sub = if show_alert_cnt {
        text(s.i18n.tf("hero-check-failed", &[("count", &alert_checks.to_string())])).key("status-alert-count")
    } else {
        text(s.i18n.t("ws-console"))
    };
    let status_pill = col().key("btn-alert-console").label(merged_lbl).px(10.0).py(4.0).gap(2.0).radius(lt.r_control)
        .hover_fill(lt.button_hover_bg)
        .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
        .on_press(move |st: &mut AppState| st.open_instance_tab(idx, InstanceTab::Log))
        .child(
            row().center_y().gap(6.0)
                .child(svg_icon(merged_ico, 14.0, merged_ico_col))
                .child(
                    text(badge_label.clone()).key(format!("status-lbl-{badge_label}"))
                        .font(TextStyle { size: 13.0, weight: 700.0, ..k.ty.small_medium }).color(status_col.fg)
                        .transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT),
                ),
        )
        .child(status_sub.font(k.ty.small_medium).color(c.text_muted));

    let patch_or_restore_btn = if s.report.is_patched {
        row().key("btn-restore").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(if can_restore { glass_bg } else { c.layer_03 })
            .hover_fill(if can_restore { lt.button_hover_bg } else { c.layer_03 })
            .border(1.0, if can_restore { c.border_strong } else { c.border_muted })
            .motion(motion::SNAPPY).press_scale(0.97).focusable(can_restore)
            .transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
            .on_press(move |st: &mut AppState| if can_restore && !st.busy { st.request_confirm(ConfirmAction::RestoreOriginal); })
            .child(svg_icon(&s.icons.rotate_ccw, 14.0, if can_restore { c.text_base } else { c.text_faint }))
            .child(text(s.i18n.t("dock-restore-orig")).font(k.ty.text_small_medium).color(if can_restore { c.text_base } else { c.text_faint }))
    } else {
        row().key("btn-apply-patch").px(12.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(if can_patch { lt.accent_solid } else { glass_bg })
            .hover_fill(if can_patch { lt.accent_solid_hover } else if can_guide_patch { lt.button_hover_bg } else { glass_bg })
            .border(if can_patch { 1.5 } else { 1.0 }, if can_patch { lt.accent_border } else if can_guide_patch { c.border_strong } else { c.border_muted })
            .hover_border(if can_guide_patch { lt.accent_border } else { c.border_muted })
            .motion(motion::SNAPPY).press_scale(0.97).focusable(can_guide_patch)
            .transition(roll_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
            .on_press(move |st: &mut AppState| if can_guide_patch && !st.busy { st.focus_patch_setup_or_apply(idx); })
            .child(text(s.i18n.tf("dock-install-patch", &[("lang", &sel_lang)])).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if can_patch { Color::WHITE } else if can_guide_patch { c.text_base } else { c.text_faint }))
    };

    if !is_shortcut {
        top_row = top_row.child(patch_or_restore_btn);
    }
    let mut top_overlay = maybe_blur(
        col()
            .key("hero-top-overlay")
            .w_full().fill(lt.top_bar_bg)
            .transition(Transition::none()),
        lt.blur_sigma,
    );
    if narrow_chrome {
        top_overlay = top_overlay.child(el().w_full().h(ci.height).window_drag().transition(Transition::none()));
    }
    top_overlay = top_overlay
        .child(top_row)
        .child(el().w_full().h(1.0).fill(c.border_muted));

    let bottom_sp = s.progress_for("bottom");
    let update_prep_ok = !s.busy && !session_active && s.report.can_restore && s.report.launcher_exe.is_some();
    let hero_play_btn = if let Some(sp) = bottom_sp {
        progress::status_readout(sp, &s.icons, &s.i18n, &lt, k, false).key("btn-primary-cta")
    } else if s.busy {
        row().key("btn-primary-cta").px(20.0).h(40.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(c.layer_03).border(1.0, c.border_muted)
            .child(text(s.i18n.t("card-busy")).font(TextStyle { size: 13.0, weight: 600.0, ..k.ty.text_small_medium }).color(c.text_faint))
    } else if s.report.game_dir.is_none() {
        Button::new(s.i18n.t("dock-select-game-dir")).variant(ButtonVariant::Submit).control_size(ControlSize::Large)
            .on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseGameDir)).build(k).key("btn-primary-cta")
    } else if s.report.game_running || s.report.launcher_running {
        let lbl = if s.report.game_running { s.i18n.t("card-running") } else { s.i18n.t("card-launcher-open") };
        row().key("btn-primary-cta").px(18.0).h(40.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(c.layer_03).border(1.0, c.border_muted)
            .child(svg_icon(&s.icons.gamepad, 14.0, c.text_faint))
            .child(text(lbl).font(TextStyle { size: 13.0, weight: 600.0, ..k.ty.text_small_medium }).color(c.text_faint))
    } else if s.report.stale_backup_mismatch {
        row().key("btn-primary-cta").px(18.0).h(40.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(c.warning.bg).hover_fill(Color::p3a(0.32, 0.23, 0.08, 1.0))
            .border(1.0, c.warning.border).motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
            .on_press(move |st: &mut AppState| if !st.busy { st.open_instance_tab(idx, InstanceTab::Backup); })
            .child(svg_icon(&s.icons.alert_triangle, 14.5, c.warning.icon))
            .child(text(s.i18n.t("card-recover-stale-bk")).font(TextStyle { size: 13.0, weight: 700.0, ..k.ty.text_small_medium }).color(c.warning.fg))
    } else if s.report.health == HealthLevel::UpdateDetected && s.report.is_patched {
        row().key("btn-primary-cta").px(18.0).h(40.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(if update_prep_ok { c.warning.bg } else { c.layer_03 })
            .hover_fill(if update_prep_ok { Color::p3a(0.32, 0.23, 0.08, 1.0) } else { c.layer_03 })
            .border(1.0, if update_prep_ok { c.warning.border } else { c.border_muted })
            .motion(motion::SNAPPY).press_scale(0.97).focusable(update_prep_ok)
            .on_press(move |st: &mut AppState| if update_prep_ok && !st.busy { st.trigger(WorkerAction::RestoreAndLaunch); })
            .child(svg_icon(&s.icons.rotate_ccw, 14.5, if update_prep_ok { c.warning.icon } else { c.text_faint }))
            .child(text(s.i18n.t("card-restore-update")).font(TextStyle { size: 13.0, weight: 700.0, ..k.ty.text_small_medium }).color(if update_prep_ok { c.warning.fg } else { c.text_faint }))
    } else if s.report.health == HealthLevel::UpdateDetected {
        let launch_upd_ok = s.report.can_launch_safely && !s.busy;
        row().key("btn-primary-cta").px(18.0).h(40.0).radius(lt.r_control).center_y().gap(7.0)
            .fill(if launch_upd_ok { c.warning.bg } else { c.layer_03 })
            .hover_fill(if launch_upd_ok { Color::p3a(0.32, 0.23, 0.08, 1.0) } else { c.layer_03 })
            .border(1.0, if launch_upd_ok { c.warning.border } else { c.border_muted })
            .motion(motion::SNAPPY).press_scale(0.97).focusable(launch_upd_ok)
            .on_press(move |st: &mut AppState| if launch_upd_ok && !st.busy { st.trigger(WorkerAction::LaunchOfficial); })
            .child(svg_icon(&s.icons.arrow_up_circle, 14.5, if launch_upd_ok { c.warning.icon } else { c.text_faint }))
            .child(text(s.i18n.t("card-update-launcher")).font(TextStyle { size: 13.0, weight: 700.0, ..k.ty.text_small_medium }).color(if launch_upd_ok { c.warning.fg } else { c.text_faint }))
    } else if !s.report.can_launch_safely {
        let direct_mode = inst.is_some_and(|g| g.effective_launch_mode() == "game");
        let missing_game_exe = direct_mode && s.report.game_exe.is_none() && !has_fail;
        let missing_launcher_exe = !direct_mode && s.report.launcher_exe.is_none() && !has_fail;
        if missing_game_exe {
            Button::new(s.i18n.t("dock-select-game-exe")).variant(ButtonVariant::Submit).control_size(ControlSize::Large)
                .on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseGameExe)).build(k).key("btn-primary-cta")
        } else if missing_launcher_exe {
            Button::new(s.i18n.t("dock-select-launcher-exe")).variant(ButtonVariant::Submit).control_size(ControlSize::Large)
                .on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseLauncherExe)).build(k).key("btn-primary-cta")
        } else {
            row().key("btn-primary-cta").px(18.0).h(40.0).radius(lt.r_control).center_y().gap(7.0)
                .fill(c.layer_03).border(1.0, c.border_muted)
                .child(text(s.i18n.t("card-not-ready")).font(TextStyle { size: 13.0, weight: 600.0, ..k.ty.text_small_medium }).color(c.text_faint))
        }
    } else {
        row().key("btn-primary-cta").px(24.0).h(40.0).radius(lt.r_control).center_y().gap(8.0)
            .fill(c.bg_contrast).hover_fill(Color::p3a(0.92, 0.94, 0.98, c.bg_contrast.a))
            .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
            .on_press(|st: &mut AppState| if !st.busy { st.trigger(WorkerAction::LaunchOfficial); })
            .child(svg_icon(&s.icons.play, 13.5, c.bg_base))
            .child(text(s.i18n.t("card-play")).font(TextStyle { size: 13.5, weight: 700.0, ..k.ty.text_small_medium }).color(c.bg_base))
    };

    let (bottom_meta, meta_color) = if let Some(sp) = bottom_sp {
        (sp.label.clone(), progress::palette(sp.tone, &lt, k).fg)
    } else {
        (subtitle, c.text_muted)
    };
    let top_border_col = progress::border_color(bottom_sp, c.border_muted, &lt, k);

    let mut bottom_bar = maybe_blur(
        col().key("launcher-bottom-bar").w_full().clip_rounded(0.0)
            .fill(lt.bottom_bar_bg)
            .transition(Transition::none()),
        lt.blur_sigma,
    );
    if let Some(sp) = bottom_sp {
        bottom_bar = bottom_bar.child(progress::progress_bg_layer(sp, &lt, k));
    }
    let hero_icon_el = el().key("hero-app-icon").size(44.0, 44.0).radius(lt.r_control).clip_rounded(lt.r_control)
        .pixels_fit(icon_img.pixels(), SurfaceFit::Fit);
    bottom_bar = bottom_bar
        .child(el().key("bottom-bar-div").w_full().h(1.0).fill(top_border_col))
        .child(
            row().key("bottom-bar-fg").w_full().px(22.0).py(14.0).center_y().gap(12.0)
                .child(hero_icon_el)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(title).font(TextStyle { size: 19.0, weight: 700.0, ..type_::TITLE }).color(c.text_base).w_full().truncate())
                        .child(text(bottom_meta).font(k.ty.small_medium).color(meta_color).w_full().truncate()),
                )
                .child(status_pill)
                .child(hero_play_btn),
        );

    let center_stage = match active_tab {
        InstanceTab::Overview => col().key("tab-overview").w_full().grow(1.0).shrink().min_h(0.0).px(44.0).py(12.0)
            .transition(Transition::none())
            .child(overview_tab(s, k, layer)),
        tab => {
            let (tab_key, inner) = match tab {
                InstanceTab::Packages => ("tab-packs", packs_tab(s, k)),
                InstanceTab::Backup => ("tab-backup", backup_tab(s, k)),
                InstanceTab::Settings => ("tab-settings", instance_settings_tab(s, k)),
                InstanceTab::Log => ("tab-console", console_tab(s, k)),
                InstanceTab::Overview => ("tab-overview", overview_tab(s, k, layer)),
            };
            let is_flex_panel = matches!(tab, InstanceTab::Log | InstanceTab::Packages);
            let tab_body = if is_flex_panel {
                inner
            } else {
                attach_drag_scroll(
                    col().key("center-tab-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
                    s, "center-tab-scroll", DragAxis::Y,
                ).child(inner)
            };
            let panel = glass_border(
                maybe_blur(
                    col().key("center-tab-panel").w_full().grow(1.0).shrink().min_h(0.0).padding(22.0).radius(lt.r_panel)
                        .fill(lt.panel_bg)
                        .transition(Transition::none()),
                    lt.blur_sigma,
                ),
                s, 1.0, c.border_strong, None,
            ).child(
                col().key(tab_key).w_full().grow(1.0).shrink().min_h(0.0)
                    .transition(inner_tab_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
                    .child(tab_body),
            );
            col().key("center-tab-wrap").w_full().grow(1.0).shrink().min_h(0.0).px(38.0).py(10.0)
                .transition(Transition::none())
                .child(panel)
        }
    };

    let hero_cover_el = el().key("hero-cover-img").absolute(0.0, 0.0).w_full().h_full().clip_rounded(0.0)
        .transition(Transition::none())
        .pixels_fit(cover_img.pixels(), SurfaceFit::Fill);
    col().key("hero-banner").w_full().h_full().clip_rounded(0.0)
        .transition(Transition::none())
        .child(hero_cover_el)
        .child(col().key("hero-content-fg").w_full().h_full().transition(Transition::none()).child(top_overlay).child(center_stage).child(bottom_bar))
}

/// Level 2 Shell (Add-on Tool): Edge-to-Edge Flat Workspace (docked top bar + full-bleed canvas, zero floating card wrapper).
fn tool_workspace_shell(s: &AppState, cx: &mut Cx<AppState>, addon_idx: usize, active_tab: ToolTab, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(addon) = s.installed_addons.get(addon_idx) else {
        return top_shell(s, cx, k, layer);
    };
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let sel_inst = s.effective_tool_instance();
    let cover_img = s.addon_covers.get(&addon.id)
        .or_else(|| sel_inst.as_ref().and_then(|g| s.instance_covers.get(&g.id)))
        .unwrap_or(&s.default_cover);
    let ready = addon_service::is_addon_ready(&s.app_root, addon);
    let has_game_dir = sel_inst.as_ref().and_then(|g| g.saved_game_dir()).filter(|p| p.is_dir()).is_some();

    let effective_tab = if active_tab == ToolTab::Publish && !addon.is_extractor() { ToolTab::Workbench } else { active_tab };
    let top_tab = |key: &'static str, label: String, tab: ToolTab| {
        browser_tab(key, "tool-tab-pill", label, None, effective_tab == tab, 44.0, &lt, k, move |st: &mut AppState| st.open_tool_workspace(addon_idx, tab))
    };

    let mut tab_group = row()
        .key("tool-tab-bar").h(44.0).gap(2.0)
        .transition(Transition::none())
        .child(top_tab("nav-tool-target", s.i18n.t("tool-tab-target"), ToolTab::Target))
        .child(top_tab("nav-tool-workbench", s.i18n.t("tool-tab-workbench"), ToolTab::Workbench));
    if addon.is_extractor() {
        tab_group = tab_group.child(top_tab("nav-tool-publish", s.i18n.t("tool-tab-publish"), ToolTab::Publish));
    }
    tab_group = tab_group.child(top_tab("nav-tool-log", s.i18n.t("tool-tab-log"), ToolTab::Log));

    let has_target = sel_inst.is_some();
    let work_io_sp = s.progress_for("tool-work-io");
    let avail_upd = s.available_addons.iter()
        .find(|a| a.id.eq_ignore_ascii_case(&addon.id))
        .filter(|a| addon_service::has_addon_update(addon, a))
        .cloned();
    let _ = (ready, has_game_dir);

    let addon_sp = s.progress_for(&format!("addon:{}", addon.id));
    let addon_busy = s.busy || addon_service::is_addon_busy(&addon.id) || addon_service::any_addon_or_io_busy();

    let ci = cx.chrome_insets();
    let mut top_bar_row = row().w_full().h(44.0).pl(16.0 + ci.leading).pr(14.0 + ci.trailing).center_y().gap(10.0).window_drag()
        .child(
            row().key("btn-tool-back").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                .fill(lt.button_bg).hover_fill(lt.button_hover_bg)
                .border(1.0, c.border_strong).hover_border(lt.accent_border)
                .motion(motion::SNAPPY).press_scale(0.97).focusable(true)
                .on_press(|st: &mut AppState| st.open_tools_hub())
                .child(svg_icon(&s.icons.arrow_left, 14.0, c.text_base))
                .child(text(s.i18n.t("nav-back")).font(k.ty.text_small_medium).color(c.text_base)),
        )
        .child(tab_group);

    if let Some(sp) = addon_sp {
        top_bar_row = top_bar_row.child(top_progress_pill(sp, &lt, s, k));
    } else {
        let mut top_right = row().center_y().gap(6.0);
        if let Some(sp) = work_io_sp {
            top_right = top_right.child(progress::status_readout(sp, &s.icons, &s.i18n, &lt, k, true).key("tool-work-io-status"));
        }
        if let Some(upd) = avail_upd {
            let lbl = s.i18n.tf("btn-update-ver", &[("ver", &upd.version)]);
            top_right = top_right.child(
                row().key("btn-tool-update-addon").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(5.0)
                    .fill(if addon_busy { c.layer_03 } else { c.warning.bg })
                    .hover_fill(if addon_busy { c.layer_03 } else { Color::p3a(0.36, 0.26, 0.08, 0.98) })
                    .border(1.0, if addon_busy { c.border_muted } else { c.warning.border })
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(!addon_busy)
                    .on_press(move |st: &mut AppState| if !addon_busy && !st.busy && !addon_service::is_addon_busy(&upd.id) && !addon_service::any_addon_or_io_busy() {
                        st.trigger_for_tool(WorkerAction::InstallAddon(upd.clone()));
                    })
                    .child(svg_icon(&s.icons.arrow_up_circle, 13.5, if addon_busy { c.text_faint } else { c.warning.icon }))
                    .child(text(lbl).font(k.ty.small_medium).color(if addon_busy { c.text_faint } else { c.warning.fg })),
            );
        }
        top_right = top_right
            .child(
                row().key("btn-tool-workspace-menu").px(11.0).h(30.0).radius(lt.r_control).center_y().gap(6.0)
                    .fill(if s.tool_workspace_menu_open { lt.accent_bg } else { lt.button_bg })
                    .hover_fill(if s.tool_workspace_menu_open { lt.accent_bg } else { lt.button_hover_bg })
                    .border(1.0, if s.tool_workspace_menu_open { lt.accent_border } else { c.border_strong })
                    .hover_border(lt.accent_border)
                    .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy && has_target)
                    .on_press(move |st: &mut AppState| if !st.busy && has_target { st.tool_workspace_menu_open = !st.tool_workspace_menu_open; })
                    .child(text(s.i18n.t("tool-workspace-menu")).font(k.ty.text_small_medium).color(if has_target { c.text_base } else { c.text_faint }))
                    .child(svg_icon(&s.icons.chevron_down, 13.0, if has_target { c.text_muted } else { c.text_faint })),
            );
        top_bar_row = top_bar_row.child(spacer()).child(top_right);
    }

    let mut top_bar = maybe_blur(
        col().key("tool-top-bar").w_full().clip_rounded(0.0)
            .fill(lt.top_bar_bg)
            .transition(Transition::none()),
        lt.blur_sigma,
    );
    if let Some(sp) = addon_sp {
        top_bar = top_bar.child(progress::progress_bg_layer(sp, &lt, k));
    }
    let top_bar = top_bar
        .child(top_bar_row)
        .child(el().w_full().h(1.0).fill(c.border_muted));

    let (tab_key, inner, is_flex, edge_to_edge) = match effective_tab {
        ToolTab::Target => ("tab-tool-target", tool_target_tab(s, addon, addon_idx, k), false, false),
        ToolTab::Workbench => ("tab-tool-workbench", tool_workbench_tab(s, addon, addon_idx, k), true, true),
        ToolTab::Publish => ("tab-tool-publish", tool_publish_tab(s, k), false, false),
        ToolTab::Log => ("tab-tool-log", tool_log_tab(s, k), true, false),
    };
    let mut canvas = maybe_blur(
        col().key("tool-workspace-canvas").w_full().grow(1.0).shrink().min_h(0.0)
            .fill(lt.panel_bg)
            .transition(Transition::none()),
        lt.blur_sigma,
    );
    if !edge_to_edge {
        canvas = canvas.padding(20.0);
    }
    let tool_body = if edge_to_edge || is_flex {
        inner
    } else {
        attach_drag_scroll(
            col().key("tool-canvas-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
            s, "tool-canvas-scroll", DragAxis::Y,
        ).child(inner)
    };
    canvas = canvas.child(
        col().key(tab_key).w_full().grow(1.0).shrink().min_h(0.0)
            .transition(inner_tab_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
            .child(tool_body),
    );

    let tool_cover_el = el().key("tool-cover-img").absolute(0.0, 0.0).w_full().h_full().clip_rounded(0.0)
        .transition(Transition::none())
        .pixels_fit(cover_img.pixels(), SurfaceFit::Fill);
    let mut hero = col().key("tool-hero-banner").w_full().h_full().clip_rounded(0.0)
        .transition(Transition::none())
        .child(tool_cover_el)
        .child(el().key("tool-cover-scrim").absolute(0.0, 0.0).w_full().h_full().fill(Color::p3a(0.04, 0.06, 0.10, 0.42)).transition(Transition::none()))
        .child(col().key("tool-content-fg").w_full().h_full().transition(Transition::none()).child(top_bar).child(canvas));

    if s.tool_workspace_menu_open && has_target {
        let ws_path_lbl = sel_inst
            .as_ref()
            .map(|inst| addon_service::workspace_dir(&s.app_root, inst).display().to_string())
            .unwrap_or_default();
        let menu_item = |key_id: &'static str, lbl: String, on_click: fn(&mut AppState)| {
            row().key(key_id).w_full().px(10.0).h(32.0).radius(lt.r_chip).center_y()
                .hover_fill(c.hover).motion(motion::SNAPPY).press_scale(0.98).focusable(!s.busy)
                .on_press(move |st: &mut AppState| {
                    st.tool_workspace_menu_open = false;
                    if !st.busy { on_click(st); }
                })
                .child(text(lbl).font(k.ty.small_medium).color(c.text_base))
        };
        let menu_box = glass_border(
            col().key("tool-workspace-popover").w(236.0).padding(6.0).radius(lt.r_card).gap(3.0)
                .fill(c.layer_01)
                .shadow(8.0, 22.0, Color::p3a(0.0, 0.0, 0.0, 0.40))
                .transition(scale_transition(s)).transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Anim::INSTANT),
            s, 1.0, c.border_strong, None,
        )
            .child(
                col().w_full().px(8.0).py(5.0).gap(1.0)
                    .child(text(s.i18n.t("tool-workspace-dir-label")).font(TextStyle { size: 10.0, weight: 600.0, ..k.ty.small_medium }).color(c.text_muted))
                    .child(text(ws_path_lbl).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).w_full().truncate()),
            )
            .child(rune_kit::Divider::horizontal().build(k))
            .child(menu_item("btn-tool-open-dir", s.i18n.t("tool-open-workspace"), |st| st.open_tool_instance_folder()))
            .child(menu_item("btn-tool-load-work", s.i18n.t("tool-load-work"), |st| st.trigger_for_tool(WorkerAction::ImportWorkspaceZip)))
            .child(menu_item("btn-tool-export-work", s.i18n.t("tool-export-work"), |st| st.trigger_for_tool(WorkerAction::ExportWorkspaceZip)));
        hero = hero
            .child(
                el().key("tool-popover-backdrop").absolute(0.0, 0.0).w_full().h_full().fill(Color::TRANSPARENT)
                    .on_press(|st: &mut AppState| st.tool_workspace_menu_open = false),
            )
            .child(
                row().absolute(0.0, 45.0).w_full().pr(16.0)
                    .child(spacer())
                    .child(menu_box),
            );
    }
    hero
}
