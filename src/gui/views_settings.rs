use crate::gui::icons::svg_icon;
use crate::gui::progress;
use crate::gui::theme;
use crate::gui::views::{attach_drag_scroll, browser_tab, glass_border, inner_tab_transition, input_box, top_progress_pill};
use crate::gui::worker::short_source_label;
use crate::gui::{AppState, AppearanceSubTab, ConfirmAction, DragAxis, PendingThirdPartyAction, SettingsTab, SourcesSubTab, WorkerAction};
use crate::instance;
use crate::services::{addon_service, settings_service::APP_VERSION};
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Cx, Easing, El, ScrollSpec, SurfaceFit, TextStyle, Transition, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Slider, State, Switch};

/// App-Global Settings with Clean Left Sidebar (`General` | `Appearance` | `Sources` | `Storage` | `About`).
pub fn settings_tab(s: &AppState, cx: &Cx<AppState>, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let mut sidebar_el = col().key("settings-sidebar").min_w(136.0).gap(4.0).padding(10.0).radius(lt.r_card)
        .fill(lt.panel_bg)
        .transition(Transition::none());
    if lt.blur_sigma > 0.0 {
        sidebar_el = sidebar_el.backdrop_blur(lt.blur_sigma);
    }
    let sidebar = glass_border(
        sidebar_el,
        s, 1.0, c.border_base, None,
    )
        .child(side_item("nav-set-about", "side-pill", s.i18n.t("set-nav-about"), s.settings_tab == SettingsTab::About, |st| st.settings_tab = SettingsTab::About, &lt, k))
        .child(side_item("nav-set-general", "side-pill", s.i18n.t("set-nav-general"), s.settings_tab == SettingsTab::General, |st| st.settings_tab = SettingsTab::General, &lt, k))
        .child(side_item("nav-set-appearance", "side-pill", s.i18n.t("set-nav-appearance"), s.settings_tab == SettingsTab::Appearance, |st| st.settings_tab = SettingsTab::Appearance, &lt, k))
        .child(side_item("nav-set-sources", "side-pill", s.i18n.t("set-nav-sources"), s.settings_tab == SettingsTab::Sources, |st| st.settings_tab = SettingsTab::Sources, &lt, k))
        .child(side_item("nav-set-storage", "side-pill", s.i18n.t("set-nav-storage"), s.settings_tab == SettingsTab::Storage, |st| { st.refresh_garbage_report(); st.settings_tab = SettingsTab::Storage; }, &lt, k));

    let (sub_key, body) = match s.settings_tab {
        SettingsTab::General => ("set-tab-general", general_panel(s, &lt, k)),
        SettingsTab::Appearance => ("set-tab-appearance", appearance_panel(s, cx, &lt, k)),
        SettingsTab::Sources => ("set-tab-sources", sources_panel(s, &lt, k)),
        SettingsTab::Storage => ("set-tab-storage", storage_panel(s, &lt, k)),
        SettingsTab::About => ("set-tab-about", about_panel(s, &lt, k)),
    };

    row().w_full().max_w(1180.0).grow(1.0).shrink().min_h(0.0).items_start().gap(16.0)
        .transition(Transition::none())
        .child(sidebar)
        .child(
            attach_drag_scroll(
                col().key("settings-body-scroll").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
                s, "settings-body-scroll", DragAxis::Y,
            )
                .child(
                    col().key(sub_key).w_full().pb(16.0).gap(12.0)
                        .transition(inner_tab_transition(s))
                        .transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
                        .child(body),
                ),
        )
}

fn general_panel(s: &AppState, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let pref_switch = |key: &'static str, title: String, on: bool, cb: fn(&mut AppState)| {
        Switch::new(on)
            .label(title)
            .hide_label()
            .control_size(ControlSize::Small)
            .on_toggle(cb)
            .build(k)
            .key(key)
    };

    col().w_full().gap(12.0)
        .child(
            glass_border(
                col().w_full().padding(14.0).radius(lt.r_card).gap(4.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(text(s.i18n.t("set-startup")).font(k.ty.text_small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0))
                        .child(
                            row().key("btn-reset-settings").label(s.i18n.t("set-reset-btn"))
                                .size(26.0, 26.0).radius(lt.r_control).center()
                                .fill(lt.inset_bg).hover_fill(if !s.busy { c.hover } else { lt.inset_bg })
                                .border(1.0, c.border_muted)
                                .motion(motion::SNAPPY).press_scale(0.94).focusable(!s.busy)
                                .on_press(|st: &mut AppState| if !st.busy { st.request_confirm(ConfirmAction::ResetAppSettings); })
                                .child(svg_icon(&s.icons.rotate_ccw, 12.5, if !s.busy { c.text_muted } else { c.text_faint })),
                        ),
                )
                .child(toggle_row(
                    &s.i18n.t("set-upd-app-start-title"), &s.i18n.t("set-upd-app-start-desc"),
                    pref_switch("btn-pref-upd-app", s.i18n.t("set-upd-app-start-title"), s.settings.check_app_update_on_start, |st| st.toggle_check_app_update()),
                    false, lt, k,
                ))
                .child(toggle_row(
                    &s.i18n.t("set-upd-inst-start-title"), &s.i18n.t("set-upd-inst-start-desc"),
                    pref_switch("btn-pref-upd-inst", s.i18n.t("set-upd-inst-start-title"), s.settings.check_instance_update_on_start, |st| st.toggle_check_inst_update()),
                    false, lt, k,
                ))
                .child(toggle_row(
                    &s.i18n.t("set-upd-pack-start-title"), &s.i18n.t("set-upd-pack-start-desc"),
                    pref_switch("btn-pref-upd-pack", s.i18n.t("set-upd-pack-start-title"), s.settings.check_pack_update_on_start, |st| st.toggle_check_pack_update()),
                    false, lt, k,
                ))
                .child(toggle_row(
                    &s.i18n.t("set-auto-upd-inst-title"), &s.i18n.t("set-auto-upd-inst-desc"),
                    pref_switch("btn-pref-auto-upd-inst", s.i18n.t("set-auto-upd-inst-title"), s.settings.auto_update_instance_on_open, |st| st.toggle_auto_update_instance()),
                    false, lt, k,
                ))
                .child(toggle_row(
                    &s.i18n.t("set-auto-upd-play-title"), &s.i18n.t("set-auto-upd-play-desc"),
                    pref_switch("btn-pref-auto-upd-play", s.i18n.t("set-auto-upd-play-title"), s.settings.auto_update_and_patch_on_play, |st| st.toggle_auto_update_on_play()),
                    false, lt, k,
                ))
                .child(toggle_row(
                    &s.i18n.t("set-wiz-show-title"), &s.i18n.t("set-wiz-show-desc"),
                    pref_switch("btn-pref-overview-wizard", s.i18n.t("set-wiz-show-title"), s.settings.show_overview_wizard, |st| st.toggle_overview_wizard()),
                    false, lt, k,
                )),
        )
}

fn appearance_panel(s: &AppState, cx: &Cx<AppState>, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let a = &s.settings.appearance;
    let body_w = cx.layout_with("settings-body-scroll", |r| r[2]).unwrap_or(760.0);
    let half_card_w = ((body_w - 12.0) * 0.5).max(260.0);
    let slider_col_w = (half_card_w - 28.0 - 24.0).clamp(160.0, 440.0);
    let wheel_slider_w = (half_card_w - 28.0 - 24.0 - 68.0 - 44.0 - 20.0).clamp(110.0, 320.0);

    let is_icon_style = crate::gui::views_hub::is_icon_card_mode(a);
    let style_btns = row().center_y().gap(6.0)
        .child(
            Button::new(s.i18n.t("app-style-card")).variant(if !is_icon_style { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_hub_card_style("card")).build(k).key("btn-app-style-card"),
        )
        .child(
            Button::new(s.i18n.t("app-style-icon")).variant(if is_icon_style { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_hub_card_style("icon")).build(k).key("btn-app-style-icon"),
        );

    let mut h_btns = row().center_y().gap(6.0);
    for (h, lbl) in [
        (200u16, s.i18n.t("app-size-sm")),
        (238, s.i18n.t("app-size-md")),
        (276, s.i18n.t("app-size-lg")),
    ] {
        let on = (h == 200 && a.card_height <= 210)
            || (h == 238 && a.card_height > 210 && a.card_height <= 255)
            || (h == 276 && a.card_height > 255);
        h_btns = h_btns.child(
            Button::new(lbl).variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(move |st: &mut AppState| st.set_card_height(h)).build(k).key(format!("btn-app-h-{h}")),
        );
    }
    let mut acc_row = row().center_y().gap(6.0).flex_wrap();
    for (id, label_key, swatch) in [
        ("blue", "app-accent-blue", Color::p3a(0.38, 0.65, 0.98, 1.0)),
        ("indigo", "app-accent-indigo", Color::p3a(0.48, 0.54, 0.98, 1.0)),
        ("violet", "app-accent-violet", Color::p3a(0.65, 0.50, 0.98, 1.0)),
        ("emerald", "app-accent-emerald", Color::p3a(0.24, 0.84, 0.56, 1.0)),
        ("teal", "app-accent-teal", Color::p3a(0.18, 0.80, 0.74, 1.0)),
        ("cyan", "app-accent-cyan", Color::p3a(0.22, 0.82, 0.92, 1.0)),
        ("amber", "app-accent-amber", Color::p3a(0.96, 0.72, 0.24, 1.0)),
        ("coral", "app-accent-coral", Color::p3a(0.98, 0.52, 0.36, 1.0)),
        ("rose", "app-accent-rose", Color::p3a(0.96, 0.42, 0.56, 1.0)),
        ("crimson", "app-accent-crimson", Color::p3a(0.92, 0.28, 0.36, 1.0)),
    ] {
        let on = a.accent.eq_ignore_ascii_case(id);
        acc_row = acc_row.child(
            row().key(format!("btn-app-accent-{id}")).px(9.0).h(28.0).radius(lt.r_control).center_y().gap(6.0)
                .fill(if on { lt.accent_bg } else { c.bg_deep }).border(1.0, if on { swatch } else { c.border_base })
                .motion(motion::SNAPPY).focusable(true).on_press(move |st: &mut AppState| st.set_accent(id))
                .child(el().size(9.0, 9.0).radius(999.0).fill(swatch))
                .child(text(s.i18n.t(label_key)).font(k.ty.small_medium).color(if on { c.text_base } else { c.text_muted })),
        );
    }
    let mut surf_row = row().center_y().gap(5.0).flex_wrap();
    for (id, label, sw) in [
        ("obsidian", "Obsidian", Color::p3a(0.06, 0.07, 0.10, 1.0)),
        ("midnight", "Midnight", Color::p3a(0.04, 0.07, 0.15, 1.0)),
        ("slate", "Slate", Color::p3a(0.11, 0.13, 0.18, 1.0)),
        ("amoled", "AMOLED", Color::p3a(0.01, 0.01, 0.015, 1.0)),
        ("nord", "Nord", Color::p3a(0.11, 0.14, 0.19, 1.0)),
        ("dracula", "Dracula", Color::p3a(0.11, 0.10, 0.16, 1.0)),
        ("catppuccin", "Mocha", Color::p3a(0.10, 0.10, 0.15, 1.0)),
        ("tokyo", "Tokyo Night", Color::p3a(0.07, 0.08, 0.14, 1.0)),
        ("gruvbox", "Gruvbox", Color::p3a(0.13, 0.12, 0.11, 1.0)),
        ("forest", "Everforest", Color::p3a(0.08, 0.12, 0.11, 1.0)),
        ("sakura", "Sakura", Color::p3a(0.13, 0.09, 0.12, 1.0)),
        ("graphite", "Graphite", Color::p3a(0.09, 0.09, 0.10, 1.0)),
    ] {
        let on = a.surface_theme.eq_ignore_ascii_case(id);
        surf_row = surf_row.child(
            row().key(format!("btn-app-surf-{id}")).px(9.0).h(28.0).radius(lt.r_control).center_y().gap(6.0)
                .fill(if on { lt.accent_bg } else { c.bg_deep }).border(1.0, if on { lt.accent_border } else { c.border_base })
                .motion(motion::SNAPPY).focusable(true).on_press(move |st: &mut AppState| st.set_surface_theme(id))
                .child(el().size(9.0, 9.0).radius(999.0).fill(sw).border(1.0, c.border_strong))
                .child(text(label).font(k.ty.small_medium).color(if on { c.text_base } else { c.text_muted })),
        );
    }

    let slider_tile_w = |slot: u8, label: String, val: u8, lo: f32, hi: f32, unit: &'static str, track_w: f32| {
        let val_str = format!("{val}{unit}");
        col().grow(1.0).shrink().min_w(0.0).px(12.0).py(9.0).radius(lt.r_control).gap(6.0).fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(
                row().w_full().center_y().gap(8.0)
                    .child(text(label.clone()).font(k.ty.small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
                    .child(text(val_str.clone()).font(TextStyle { size: 11.5, weight: 700.0, ..type_::BODY.mono() }).color(lt.accent_fg)),
            )
            .child(
                Slider::new(format!("slider-app-{slot}"), val as f32)
                    .range(lo..=hi).step(1.0).width(track_w)
                    .label(label).hide_label().value_text(val_str)
                    .on_change(move |st: &mut AppState, v, done| st.set_appearance_slider(slot, v, done))
                    .build(k),
            )
    };
    let slider_tile = |slot: u8, label: String, val: u8, lo: f32, hi: f32, unit: &'static str| {
        slider_tile_w(slot, label, val, lo, hi, unit, slider_col_w)
    };

    let is_img_mode = a.bg_mode.eq_ignore_ascii_case("image");
    let bg_mode_btns = row().center_y().gap(6.0)
        .child(Button::new(s.i18n.t("app-bg-mode-color")).variant(if !is_img_mode { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_bg_mode("color")).build(k).key("btn-app-bg-mode-color"))
        .child(Button::new(s.i18n.t("app-bg-mode-image")).variant(if is_img_mode { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_bg_mode("image")).build(k).key("btn-app-bg-mode-image"));

    let bg_picker = if is_img_mode {
        let bg_default = s.i18n.t("app-bg-none");
        let bg_status = a.app_bg_path.as_deref().unwrap_or(&bg_default);
        row().w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(8.0).fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(text(s.i18n.t("app-bg-title")).font(k.ty.small_medium).color(c.text_base)).child(text(bg_status).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()))
            .child(Button::new(s.i18n.t("app-bg-pick")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickAppBackground)).build(k).key("btn-app-bg-pick"))
            .child(Button::new(s.i18n.t("app-bg-clear")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if a.app_bg_path.is_some() { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_app_background()).build(k).key("btn-app-bg-clear"))
    } else {
        let (cur_r, cur_g, cur_b) = theme::parse_hex_rgb(&a.bg_color).unwrap_or((0.06, 0.07, 0.10));
        let (cur_h, cur_s, cur_v) = theme::rgb_to_hsv(cur_r, cur_g, cur_b);
        let cur_sat = if cur_s < 0.15 { 0.55 } else { cur_s.clamp(0.25, 0.85) };
        let cur_val_pct = (cur_v * 100.0).round().clamp(4.0, 45.0);
        let cur_hex = if a.bg_color.trim().is_empty() { theme::rgb_to_hex(cur_r, cur_g, cur_b) } else { a.bg_color.clone() };
        let cur_preview = Color::p3a(cur_r, cur_g, cur_b, 1.0);

        let wheel_sz = 116.0_f32;
        let center = wheel_sz * 0.5;
        let radius = 44.0_f32;
        let dot_sz = 15.0_f32;
        let mut wheel = col().key("app-bg-color-wheel").size(wheel_sz, wheel_sz).radius(wheel_sz * 0.5)
            .fill(c.bg_deep).border(1.0, c.border_muted);
        for i in 0..18usize {
            let deg = (i as f32) * 20.0;
            let rad = (deg - 90.0).to_radians();
            let cx_p = center + radius * rad.cos() - dot_sz * 0.5;
            let cy_p = center + radius * rad.sin() - dot_sz * 0.5;
            let (nr, ng, nb) = theme::hsv_to_rgb(deg, 0.78, 0.78);
            let h_diff = ((cur_h - deg + 540.0).rem_euclid(360.0) - 180.0).abs();
            let active_node = !a.bg_color.trim().is_empty() && h_diff < 10.5;
            let apply_v = (cur_val_pct / 100.0).clamp(0.06, 0.45);
            wheel = wheel.child(
                row().key(format!("btn-bg-wheel-{i}")).label(format!("Hue {deg:.0}"))
                    .absolute(cx_p, cy_p).size(dot_sz, dot_sz).radius(dot_sz * 0.5)
                    .fill(Color::p3a(nr, ng, nb, 1.0))
                    .border(if active_node { 2.0 } else { 1.0 }, if active_node { Color::WHITE } else { Color::p3a(0.0, 0.0, 0.0, 0.45) })
                    .motion(motion::SNAPPY).focusable(true)
                    .on_press(move |st: &mut AppState| st.set_bg_hsv(deg, cur_sat, apply_v, true)),
            );
        }
        wheel = wheel.child(
            col().key("app-bg-wheel-center").absolute(center - 24.0, center - 24.0).size(48.0, 48.0).radius(24.0).center()
                .fill(cur_preview).border(1.5, lt.accent_border)
                .child(text(cur_hex.to_uppercase()).font(TextStyle { size: 8.5, weight: 700.0, ..type_::BODY.mono() }).color(c.text_base)),
        );

        let mut sw = row().center_y().gap(6.0);
        for (hex, col_sw) in [
            ("", Color::p3a(0.06, 0.07, 0.10, 1.0)),
            ("#080d1a", Color::p3a(0.03, 0.05, 0.10, 1.0)),
            ("#130c1e", Color::p3a(0.07, 0.05, 0.12, 1.0)),
            ("#091815", Color::p3a(0.04, 0.09, 0.08, 1.0)),
            ("#19110c", Color::p3a(0.10, 0.07, 0.05, 1.0)),
            ("#1b0d14", Color::p3a(0.11, 0.05, 0.08, 1.0)),
            ("#030305", Color::p3a(0.01, 0.01, 0.02, 1.0)),
        ] {
            let on = a.bg_color.eq_ignore_ascii_case(hex);
            let k_id = if hex.is_empty() { "default" } else { &hex[1..] };
            sw = sw.child(
                row().key(format!("btn-app-bgcol-{k_id}")).label(format!("Background color {k_id}")).size(24.0, 24.0).radius(999.0).center()
                    .fill(col_sw).border(if on { 2.0 } else { 1.0 }, if on { lt.accent_fg } else { c.border_strong })
                    .motion(motion::SNAPPY).focusable(true).on_press(move |st: &mut AppState| st.set_bg_color(hex)),
            );
        }

        let hue_val_f = cur_v.clamp(0.06, 0.45);
        let controls = col().grow(1.0).shrink().min_w(0.0).gap(8.0)
            .child(
                row().w_full().center_y().gap(10.0)
                    .child(text(s.i18n.t("app-bg-wheel-hue")).font(k.ty.small_medium).color(c.text_muted).w(76.0))
                    .child(
                        Slider::new("slider-app-bg-hue", cur_h.round())
                            .range(0.0..=360.0).step(1.0).width(wheel_slider_w)
                            .label(s.i18n.t("app-bg-wheel-hue")).hide_label().value_text(format!("{:.0}°", cur_h.round()))
                            .on_change(move |st: &mut AppState, v, done| st.set_bg_hsv(v, cur_sat, hue_val_f, done))
                            .build(k),
                    )
                    .child(text(format!("{:.0}°", cur_h.round())).font(TextStyle { size: 11.5, weight: 700.0, ..type_::BODY.mono() }).color(lt.accent_fg).w(44.0)),
            )
            .child(
                row().w_full().center_y().gap(10.0)
                    .child(text(s.i18n.t("app-bg-wheel-light")).font(k.ty.small_medium).color(c.text_muted).w(76.0))
                    .child(
                        Slider::new("slider-app-bg-val", cur_val_pct)
                            .range(4.0..=45.0).step(1.0).width(wheel_slider_w)
                            .label(s.i18n.t("app-bg-wheel-light")).hide_label().value_text(format!("{:.0}%", cur_val_pct))
                            .on_change(move |st: &mut AppState, v, done| st.set_bg_hsv(cur_h, cur_sat, v / 100.0, done))
                            .build(k),
                    )
                    .child(text(format!("{:.0}%", cur_val_pct)).font(TextStyle { size: 11.5, weight: 700.0, ..type_::BODY.mono() }).color(lt.accent_fg).w(44.0)),
            )
            .child(
                row().w_full().center_y().gap(10.0)
                    .child(text(s.i18n.t("app-bg-color-label")).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0))
                    .child(sw),
            );

        col().w_full().px(12.0).py(10.0).radius(lt.r_control).items_center().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(wheel)
            .child(controls.w_full())
    };

    let is_horiz = a.hub_scroll_mode.eq_ignore_ascii_case("horizontal");
    let scroll_btns = row().center_y().gap(6.0)
        .child(
            Button::new(s.i18n.t("app-scroll-vertical")).variant(if !is_horiz { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_hub_scroll_mode("vertical")).build(k).key("btn-app-scroll-vertical"),
        )
        .child(
            Button::new(s.i18n.t("app-scroll-horizontal")).variant(if is_horiz { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(|st: &mut AppState| st.set_hub_scroll_mode("horizontal")).build(k).key("btn-app-scroll-horizontal"),
        );

    let fx_tile = |slot: u8, title: String, desc: String, on: bool| {
        row().grow(1.0).shrink().min_w(0.0).px(12.0).py(9.0).radius(lt.r_control).center_y().gap(10.0)
            .fill(lt.inset_bg)
            .border(1.0, c.border_muted)
            .child(
                col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                    .child(text(title.clone()).font(k.ty.small_medium).color(c.text_base).w_full().truncate())
                    .child(text(desc).font(TextStyle { size: 10.5, ..k.ty.small }).color(c.text_muted).wrap().w_full()),
            )
            .child(
                Switch::new(on)
                    .label(title)
                    .hide_label()
                    .control_size(ControlSize::Small)
                    .on_toggle(move |st: &mut AppState| st.toggle_appearance_fx(slot))
                    .build(k)
                    .key(format!("btn-app-fx-{slot}")),
            )
    };
    let all_fx_on = a.page_transitions && a.edge_fade && a.glass_borders && a.card_hover_glow && a.animate_layout;
    let all_fx_off = !a.page_transitions && !a.edge_fade && !a.glass_borders && !a.card_hover_glow && !a.animate_layout && a.backdrop_blur == 0;

    let reset_icon_btn = |key_id: &'static str, section: u8| {
        let enabled = !s.busy;
        row().key(key_id).label(s.i18n.t("app-reset-section"))
            .size(26.0, 26.0).radius(lt.r_control).center()
            .fill(lt.inset_bg).hover_fill(if enabled { c.hover } else { lt.inset_bg })
            .border(1.0, c.border_muted)
            .motion(motion::SNAPPY).press_scale(0.94).focusable(enabled)
            .on_press(move |st: &mut AppState| if !st.busy { st.reset_appearance_section(section); })
            .child(svg_icon(&s.icons.rotate_ccw, 12.5, if enabled { c.text_muted } else { c.text_faint }))
    };

    let layout_card = glass_border(
        col().grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(9.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.t("app-grid-title")).font(k.ty.text_small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0))
                .child(reset_icon_btn("btn-app-reset-layout", 0)),
        )
        .child(row().w_full().center_y().gap(8.0).child(text(s.i18n.t("app-card-style")).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0)).child(style_btns))
        .child(row().w_full().center_y().gap(8.0).child(text(s.i18n.t("app-card-size")).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0)).child(h_btns))
        .child(row().w_full().center_y().gap(8.0).child(text(s.i18n.t("app-scroll-mode")).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0)).child(scroll_btns));

    let theme_card = glass_border(
        col().grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(9.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.t("app-theme-title")).font(k.ty.text_small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0))
                .child(reset_icon_btn("btn-app-reset-theme", 1)),
        )
        .child(
            col().w_full().gap(5.0)
                .child(text(s.i18n.t("app-accent-label")).font(k.ty.small).color(c.text_muted))
                .child(acc_row.w_full()),
        )
        .child(
            col().w_full().gap(5.0)
                .child(text(s.i18n.t("app-surface-label")).font(k.ty.small).color(c.text_muted))
                .child(surf_row.w_full()),
        );

    let bg_card = glass_border(
        col().grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(9.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.t("app-bg-mode")).font(k.ty.text_small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0))
                .child(bg_mode_btns)
                .child(reset_icon_btn("btn-app-reset-bg", 2)),
        )
        .child(bg_picker);

    let fx_card = glass_border(
        col().key("app-fx-card").grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(8.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                        .child(text(s.i18n.t("app-fx-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(s.i18n.t("app-fx-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                )
                .child(
                    row().center_y().gap(5.0)
                        .child(
                            Button::new(s.i18n.t("app-fx-preset-all"))
                                .variant(if all_fx_on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                                .control_size(ControlSize::Small)
                                .on_press(|st: &mut AppState| st.set_all_appearance_fx(true))
                                .build(k).key("btn-app-fx-all"),
                        )
                        .child(
                            Button::new(s.i18n.t("app-fx-preset-min"))
                                .variant(if all_fx_off { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                                .control_size(ControlSize::Small)
                                .on_press(|st: &mut AppState| st.set_all_appearance_fx(false))
                                .build(k).key("btn-app-fx-min"),
                        )
                        .child(reset_icon_btn("btn-app-reset-fx", 5)),
                ),
        )
        .child(fx_tile(0, s.i18n.t("app-fx-page-trans"), s.i18n.t("app-fx-page-trans-desc"), a.page_transitions))
        .child(fx_tile(1, s.i18n.t("app-fx-edge-fade"), s.i18n.t("app-fx-edge-fade-desc"), a.edge_fade))
        .child(fx_tile(2, s.i18n.t("app-fx-glass-border"), s.i18n.t("app-fx-glass-border-desc"), a.glass_borders))
        .child(fx_tile(3, s.i18n.t("app-fx-card-glow"), s.i18n.t("app-fx-card-glow-desc"), a.card_hover_glow))
        .child(fx_tile(4, s.i18n.t("app-fx-layout-reflow"), s.i18n.t("app-fx-layout-reflow-desc"), a.animate_layout));

    let app_tabs_row = row().center_y().gap(4.0)
        .child(browser_tab("btn-app-sub-theme", "app-sub-pill", s.i18n.t("app-sub-theme"), None, s.appearance_subtab == AppearanceSubTab::Theme, 34.0, lt, k, |st| st.appearance_subtab = AppearanceSubTab::Theme))
        .child(browser_tab("btn-app-sub-bg", "app-sub-pill", s.i18n.t("app-sub-bg"), None, s.appearance_subtab == AppearanceSubTab::Background, 34.0, lt, k, |st| st.appearance_subtab = AppearanceSubTab::Background))
        .child(browser_tab("btn-app-sub-surfaces", "app-sub-pill", s.i18n.t("app-sub-surfaces"), None, s.appearance_subtab == AppearanceSubTab::Surfaces, 34.0, lt, k, |st| st.appearance_subtab = AppearanceSubTab::Surfaces));
    let app_tabs_rail = col().key("app-tabs-rail").gap(0.0)
        .child(app_tabs_row)
        .child(el().key("app-tabs-underline").w_full().h(1.0).fill(c.border_muted));
    let reset_all_btn = {
        let enabled = !s.busy;
        row().key("btn-reset-appearance").px(10.0).h(28.0).radius(lt.r_control).center_y().gap(5.0)
            .fill(c.layer_02).hover_fill(if enabled { c.hover } else { c.layer_02 }).border(1.0, c.border_strong)
            .motion(motion::SNAPPY).press_scale(0.97).focusable(enabled)
            .on_press(|st: &mut AppState| if !st.busy { st.reset_appearance(); })
            .child(svg_icon(&s.icons.rotate_ccw, 12.5, if enabled { c.text_muted } else { c.text_faint }))
            .child(text(s.i18n.t("app-reset-all")).font(TextStyle { size: 11.5, weight: 600.0, ..k.ty.small_medium }).color(if enabled { c.text_base } else { c.text_faint }).pb(2.0))
    };
    let sub_bar = glass_border(
        row().key("settings-app-tab-bar").w_full().px(8.0).py(4.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(8.0)
            .fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(app_tabs_rail)
        .child(spacer())
        .child(reset_all_btn);

    let (pane_key, pane_body) = match s.appearance_subtab {
        AppearanceSubTab::Theme => (
            "app-pane-theme",
            col().w_full().gap(12.0)
                .child(row().w_full().gap(12.0).child(layout_card).child(theme_card)),
        ),
        AppearanceSubTab::Background => {
            let bg_adjust_card = glass_border(
                col().key("app-bg-adjust-card").grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(8.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                                .child(text(s.i18n.t("app-bg-adjust-title")).font(k.ty.text_small_medium).color(c.text_base))
                                .child(text(s.i18n.t("app-bg-adjust-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                        )
                        .child(reset_icon_btn("btn-app-reset-bg-adjust", 3)),
                )
                .child(slider_tile(3, s.i18n.t("app-op-backdrop"), a.backdrop_dim, 0.0, 90.0, "%"))
                .child(slider_tile(4, s.i18n.t("app-op-blur"), a.backdrop_blur, 0.0, 24.0, "pt"));
            (
                "app-pane-bg",
                row().w_full().gap(12.0)
                    .child(bg_card)
                    .child(bg_adjust_card),
            )
        }
        AppearanceSubTab::Surfaces => {
            let surface_adjust_card = glass_border(
                col().key("app-surface-adjust-card").grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(8.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                                .child(text(s.i18n.t("app-surface-adjust-title")).font(k.ty.text_small_medium).color(c.text_base))
                                .child(text(s.i18n.t("app-surface-adjust-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                        )
                        .child(reset_icon_btn("btn-app-reset-surfaces", 4)),
                )
                .child(slider_tile(0, s.i18n.t("app-op-topbar"), a.top_bar_opacity, 35.0, 100.0, "%"))
                .child(slider_tile(1, s.i18n.t("app-op-bottombar"), a.bottom_bar_opacity, 35.0, 100.0, "%"))
                .child(slider_tile(2, s.i18n.t("app-op-panels"), a.panel_opacity, 45.0, 100.0, "%"))
                .child(slider_tile(6, s.i18n.t("app-op-buttons"), a.button_opacity, 25.0, 100.0, "%"))
                .child(slider_tile(5, s.i18n.t("app-op-radius"), a.corner_radius, 0.0, 16.0, "pt"));
            (
                "app-pane-surfaces",
                row().w_full().gap(12.0)
                    .child(surface_adjust_card)
                    .child(fx_card),
            )
        }
    };

    col().w_full().gap(12.0)
        .child(sub_bar)
        .child(
            col().key(pane_key).w_full().gap(12.0)
                .transition(inner_tab_transition(s))
                .transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT)
                .child(pane_body),
        )
}

/// Central Sources Hub with sliding sub-tabs (`Instances` | `Add-ons`) and unified `HTTPS` + `LOCAL` list.
fn sources_panel(s: &AppState, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let inst_srcs = s.settings.effective_catalog_sources();
    let addon_srcs = s.settings.effective_addon_sources(&s.app_root);

    let src_tabs_row = row().center_y().gap(4.0)
        .child(browser_tab("btn-src-sub-inst", "src-sub-pill", s.i18n.t("src-tab-instances"), None, s.sources_subtab == SourcesSubTab::Instances, 34.0, lt, k, |st| st.sources_subtab = SourcesSubTab::Instances))
        .child(browser_tab("btn-src-sub-addon", "src-sub-pill", s.i18n.t("src-tab-addons"), None, s.sources_subtab == SourcesSubTab::Addons, 34.0, lt, k, |st| st.sources_subtab = SourcesSubTab::Addons));
    let src_tabs_rail = col().key("src-tabs-rail").gap(0.0)
        .child(src_tabs_row)
        .child(el().key("src-tabs-underline").w_full().h(1.0).fill(c.border_muted));
    let sub_bar = glass_border(
        row().key("settings-src-tab-bar").w_full().px(8.0).py(4.0).radius(lt.r_card).clip_rounded(lt.r_card)
            .fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(src_tabs_rail);

    let (body_key, body) = match s.sources_subtab {
        SourcesSubTab::Instances => {
            let total_src = inst_srcs.len();
            let mut merged_list = col().w_full().gap(6.0);
            if inst_srcs.is_empty() {
                merged_list = merged_list.child(text(s.i18n.t("set-src-empty")).font(k.ty.small).color(c.text_muted));
            } else {
                for (si, u) in inst_srcs.iter().enumerate() {
                    let is_online = u.starts_with("https://");
                    let safe = crate::services::security::validate_catalog_source_url(u).is_ok();
                    let (tag, tone) = if !safe { (s.i18n.t("src-badge-blocked"), c.danger) } else if is_online { ("HTTPS".to_string(), c.success) } else { (s.i18n.t("src-badge-local"), c.info) };
                    let src_lbl = short_source_label(u);
                    merged_list = merged_list.child(
                        row().key(format!("cat-src-{si}")).w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(10.0)
                            .fill(lt.inset_bg).border(1.0, c.border_muted)
                            .child(row().px(7.0).h(20.0).center().radius(lt.r_chip).fill(tone.bg).child(text(tag).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(tone.fg)))
                            .child(
                                col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                                    .child(text(src_lbl.clone()).font(k.ty.small_medium).color(c.text_base).w_full().truncate())
                                    .child(text(u.clone()).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()),
                            )
                            .child(
                                Button::new(s.i18n.t("set-remove")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                    .state(if s.busy || total_src <= 1 { State::Disabled } else { State::Rest })
                                    .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::RemoveCatalogSource { idx: si, label: src_lbl.clone() }))
                                    .build(k).key(format!("btn-rm-cat-src-{si}")),
                            ),
                    );
                }
            }

            ("src-pane-inst", glass_border(
                col().w_full().padding(14.0).radius(lt.r_card).gap(10.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                                .child(text(s.i18n.t("src-tab-instances")).font(k.ty.text_small_medium).color(c.text_base))
                                .child(text(s.i18n.tf("set-sources-count", &[("count", &s.catalog_recipes.len().to_string())])).font(k.ty.small).color(c.text_muted)),
                        )
                        .child(Button::new(s.i18n.t("pkg-refresh")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::RefreshCatalog)).build(k).key("btn-set-sync-cat")),
                )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            input_box(
                                "new-catalog-url", &s.catalog_input,
                                TextStyle { size: 11.5, ..type_::BODY.mono() },
                                s.i18n.t("set-src-url-placeholder"), s.i18n.t("set-src-url-placeholder"),
                                32.0, 10.0, lt.r_control, c.bg_deep, k,
                                |st: &mut AppState| &mut st.catalog_input,
                            ).grow(1.0).shrink(),
                        )
                        .child(Button::new(s.i18n.t("pkg-add-url")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.add_catalog_source_url()).build(k).key("btn-set-add-cat-url"))
                        .child(Button::new(s.i18n.t("set-src-local-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::AddCatalogLocalSource)).build(k).key("btn-set-add-cat-local")),
                )
                .child(merged_list))
        }
        SourcesSubTab::Addons => {
            let mut src_list = col().w_full().gap(6.0);
            if addon_srcs.is_empty() {
                src_list = src_list.child(text(s.i18n.t("set-src-empty")).font(k.ty.small).color(c.text_muted));
            } else {
                for (si, u) in addon_srcs.iter().enumerate() {
                    let is_online = u.starts_with("https://");
                    let eff = crate::services::catalog_service::resolve_source_url(&s.app_root, u);
                    let safe = crate::services::security::validate_catalog_source_url(&eff).is_ok();
                    let (tag, tone) = if !safe { (s.i18n.t("src-badge-blocked"), c.danger) } else if is_online { ("HTTPS".to_string(), c.success) } else { (s.i18n.t("src-badge-local"), c.info) };
                    let src_lbl = short_source_label(u);
                    src_list = src_list.child(
                        row().key(format!("addon-src-{si}")).w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(10.0)
                            .fill(lt.inset_bg).border(1.0, c.border_muted)
                            .child(row().px(7.0).h(20.0).center().radius(lt.r_chip).fill(tone.bg).child(text(tag).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(tone.fg)))
                            .child(
                                col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                                    .child(text(src_lbl.clone()).font(k.ty.small_medium).color(c.text_base).w_full().truncate())
                                    .child(text(u.clone()).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()),
                            )
                            .child(
                                Button::new(s.i18n.t("set-remove")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                    .state(if s.busy { State::Disabled } else { State::Rest })
                                    .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::RemoveAddonSource { idx: si, label: src_lbl.clone() }))
                                    .build(k).key(format!("btn-rm-addon-src-{si}")),
                            ),
                    );
                }
            }
            ("src-pane-addon", glass_border(
                col().w_full().padding(14.0).radius(lt.r_card).gap(10.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(text(s.i18n.t("addon-sources-sec")).font(k.ty.text_small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0))
                        .child(Button::new(s.i18n.t("pkg-refresh")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::RefreshAddonSources)).build(k).key("btn-src-sync-addons")),
                )
                .child(
                    row().w_full().center_y().gap(8.0)
                        .child(
                            input_box(
                                "addon-source-url", &s.addon_source_input,
                                TextStyle { size: 11.5, ..type_::BODY.mono() },
                                s.i18n.t("addon-src-placeholder"), s.i18n.t("addon-src-placeholder"),
                                32.0, 10.0, lt.r_control, c.bg_deep, k,
                                |st: &mut AppState| &mut st.addon_source_input,
                            ).grow(1.0).shrink(),
                        )
                        .child(Button::new(s.i18n.t("pkg-add-url")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.add_addon_source_url()).build(k).key("btn-add-addon-url"))
                        .child(Button::new(s.i18n.t("set-src-local-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.gate_third_party_action(PendingThirdPartyAction::Worker(WorkerAction::AddAddonLocalSource))).build(k).key("btn-add-addon-local")),
                )
                .child(src_list))
        }
    };

    col().w_full().gap(12.0)
        .child(sub_bar)
        .child(
            col().key(body_key).w_full().gap(12.0)
                .transition(inner_tab_transition(s))
                .transition_motion(Curve::tween(0.15, Easing::EASE_OUT), Anim::INSTANT)
                .child(body),
        )
}

fn storage_panel(s: &AppState, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let instances_dir = s.app_root.join(instance::DEFAULT_INSTANCES_DIR);
    let log_dir = s.settings.effective_log_dir(&s.app_root);
    let g = &s.garbage_report;
    let gc_cnt = g.temp_items.len() + g.excess_backup_snapshots.len();
    let gc_mb = g.reclaimable_bytes as f64 / 1_048_576.0;

    let mut cap_btns = row().center_y().gap(5.0).flex_wrap();
    for n in 1..=5usize {
        cap_btns = cap_btns.child(
            Button::new(format!("{n}")).variant(if s.settings.max_backup_versions == n { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(move |st: &mut AppState| st.set_max_backup_versions(n)).build(k).key(format!("btn-bk-cap-{n}")),
        );
    }

    let mut gc_card = glass_border(
        col().w_full().padding(14.0).radius(lt.r_card).gap(10.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(text(s.i18n.t("gc-section-title")).font(k.ty.text_small_medium).color(c.text_base))
        .child(
            row().w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(12.0).fill(lt.inset_bg).border(1.0, c.border_muted)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("bk-cap-title")).font(k.ty.small_medium).color(c.text_base).wrap().w_full())
                        .child(text(s.i18n.t("bk-cap-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                )
                .child(cap_btns),
        )
        .child(
            row().w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(12.0).fill(lt.inset_bg).border(1.0, c.border_muted)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.tf("gc-summary", &[("count", &gc_cnt.to_string()), ("mb", &format!("{gc_mb:.2}"))])).font(k.ty.small_medium).color(if gc_cnt > 0 { c.warning.fg } else { c.success.fg }).wrap().w_full())
                        .child(text(s.i18n.t("gc-safe-note")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                )
                .child(
                    Button::new(s.i18n.t("gc-clean-btn")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                        .state(if s.busy || gc_cnt == 0 { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger(WorkerAction::CleanGarbage(false))).build(k).key("btn-gc-clean"),
                ),
        );
    if g.legacy_root_backup.is_some() {
        let leg_mb = format!("{:.1}", g.legacy_bytes as f64 / 1_048_576.0);
        gc_card = gc_card.child(
            row().w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(10.0).fill(c.warning.bg).border(1.0, c.warning.border)
                .child(text(s.i18n.tf("gc-legacy-note", &[("mb", &leg_mb)])).font(k.ty.small).color(c.warning.fg).grow(1.0).shrink().min_w(0.0))
                .child(Button::new(s.i18n.t("gc-legacy-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.request_confirm(ConfirmAction::CleanLegacyBackup)).build(k).key("btn-gc-legacy")),
        );
    }

    let is_def_storage = instance::is_default_storage_root(&s.app_root);
    let stor_badge_txt = if is_def_storage {
        s.i18n.t("set-storage-default-badge")
    } else {
        s.i18n.t("set-storage-custom-badge")
    };
    let storage_loc_card = glass_border(
        col().w_full().padding(14.0).radius(lt.r_card).gap(10.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(4.0)
                        .child(
                            row().center_y().gap(8.0)
                                .child(text(s.i18n.t("set-storage-loc-title")).font(k.ty.text_small_medium).color(c.text_base))
                                .child(
                                    row().px(7.0).h(20.0).center().radius(lt.r_chip).fill(lt.inset_bg).border(1.0, c.border_base)
                                        .child(text(stor_badge_txt).font(TextStyle { size: 10.0, weight: 600.0, ..k.ty.small_medium }).color(c.text_muted)),
                                ),
                        )
                        .child(text(s.i18n.t("set-storage-loc-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                ),
        )
        .child(
            row().w_full().px(10.0).py(8.0).radius(lt.r_control).center_y().gap(8.0).flex_wrap().fill(lt.inset_bg).border(1.0, c.border_muted)
                .child(text(s.app_root.display().to_string()).font(TextStyle { size: 11.5, ..type_::BODY.mono() }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
                .child(
                    row().center_y().gap(6.0).flex_wrap()
                        .child(
                            Button::new(s.i18n.t("set-storage-change")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                                .state(if s.busy { State::Disabled } else { State::Rest })
                                .on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseStorageDir))
                                .build(k).key("btn-storage-change"),
                        )
                        .child(
                            Button::new(s.i18n.t("set-storage-reset")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                .state(if s.busy || is_def_storage { State::Disabled } else { State::Rest })
                                .on_press(|st: &mut AppState| st.request_confirm(ConfirmAction::ResetStorageDir))
                                .build(k).key("btn-storage-reset"),
                        )
                        .child(
                            Button::new(s.i18n.t("set-storage-open")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                .on_press(|st: &mut AppState| st.open_data_root())
                                .build(k).key("btn-storage-open"),
                        ),
                ),
        );

    col().w_full().gap(12.0)
        .child(storage_loc_card)
        .child(gc_card)
        .child(
            glass_border(
                col().w_full().padding(14.0).radius(lt.r_card).gap(8.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    row().w_full().center_y().gap(8.0).flex_wrap()
                        .child(text(s.i18n.t("set-storage")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(
                            Button::new(s.i18n.t("set-storage-wipe-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                                .state(if s.busy { State::Disabled } else { State::Rest })
                                .on_press(|st: &mut AppState| st.request_wipe_all_data())
                                .build(k).key("btn-storage-wipe"),
                        )
                        .child(spacer())
                        .child(
                            row().center_y().gap(6.0).flex_wrap()
                                .child(Button::new(s.i18n.t("set-reload")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.reload_instances()).build(k).key("btn-settings-reload"))
                                .child(Button::new(s.i18n.t("set-open-instances")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.open_instances_root()).build(k).key("btn-settings-open-insts"))
                                .child(Button::new(s.i18n.t("set-open-packages")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.open_packages_root()).build(k).key("btn-settings-open-pkgs"))
                                .child(Button::new(s.i18n.t("addon-open-dir")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.open_addons_root()).build(k).key("btn-open-addons-dir")),
                        ),
                )
                .child(info_row(&s.i18n.t("set-app-root"), &s.app_root.display().to_string(), lt, k))
                .child(info_row(&s.i18n.t("set-instances-dir"), &instances_dir.display().to_string(), lt, k))
                .child(info_row(&s.i18n.t("set-packages-dir"), &crate::services::package_store::packages_root(&s.app_root).display().to_string(), lt, k))
                .child(info_row(&s.i18n.t("set-nav-addons"), &addon_service::addons_root(&s.app_root).display().to_string(), lt, k))
                .child(
                    row().w_full().px(10.0).py(7.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
                        .child(text(s.i18n.t("set-log-folder")).font(k.ty.small_medium).color(c.text_muted).w(110.0))
                        .child(text(log_dir.display().to_string()).font(TextStyle { size: 11.5, ..type_::BODY.mono() }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
                        .child(Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseLogDir)).build(k).key("btn-settings-browse-log"))
                        .child(Button::new(s.i18n.t("set-open")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.open_log_folder()).build(k).key("btn-settings-open-log")),
                ),
        )
}

fn about_panel(s: &AppState, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let is_alpha = s.settings.update_channel.eq_ignore_ascii_case("alpha");
    let io_busy = s.busy || addon_service::any_addon_or_io_busy();
    let update_action_btn = if s.staged_app_update.is_some() {
        let can_restart = !io_busy;
        row().key("btn-restart-app-update").px(12.0).h(32.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(if can_restart { Color::p3a(0.14, 0.56, 0.34, 0.96) } else { c.layer_03 })
            .hover_fill(if can_restart { Color::p3a(0.18, 0.66, 0.40, 1.0) } else { c.layer_03 })
            .border(1.5, if can_restart { c.success.icon } else { c.border_muted }).motion(motion::SNAPPY).press_scale(0.97).focusable(can_restart)
            .on_press(move |st: &mut AppState| if can_restart && !st.busy && !addon_service::any_addon_or_io_busy() { st.restart_staged_app_update(); })
            .child(svg_icon(&s.icons.refresh_cw, 13.5, if can_restart { Color::WHITE } else { c.text_faint }))
            .child(text(s.i18n.t("set-upd-restart-now")).font(TextStyle { size: 12.5, weight: 700.0, ..k.ty.text_small_medium }).color(if can_restart { Color::WHITE } else { c.text_faint }).pb(3.0))
    } else if let Some(info) = s.app_update_info.as_ref().filter(|u| u.update_available) {
        let ic = info.clone();
        let can_install = !io_busy && info.sha256.is_some();
        row().key("btn-apply-app-update").px(12.0).h(32.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(if can_install { c.warning.bg } else { c.layer_03 })
            .hover_fill(if can_install { Color::p3a(0.36, 0.26, 0.08, 0.98) } else { c.layer_03 })
            .border(1.0, if can_install { c.warning.border } else { c.border_muted })
            .motion(motion::SNAPPY).press_scale(0.97).focusable(can_install)
            .on_press(move |st: &mut AppState| if can_install && !st.busy && !addon_service::any_addon_or_io_busy() { st.trigger(WorkerAction::ApplyAppUpdate(ic.clone())); })
            .child(svg_icon(&s.icons.arrow_up_circle, 14.0, if can_install { c.warning.icon } else { c.text_faint }))
            .child(text(s.i18n.tf("nav-app-update-pill", &[("ver", &info.latest_version)])).font(TextStyle { size: 12.0, weight: 700.0, ..k.ty.text_small_medium }).color(if can_install { c.warning.fg } else { c.text_faint }).pb(3.0))
    } else {
        row().key("btn-check-app-update").px(11.0).h(32.0).radius(lt.r_control).center_y().gap(6.0)
            .fill(lt.button_bg).hover_fill(lt.button_hover_bg).border(1.0, c.border_strong).hover_border(lt.accent_border)
            .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
            .on_press(|st: &mut AppState| if !st.busy { st.check_app_update_now(); })
            .child(svg_icon(&s.icons.refresh_cw, 13.5, if s.busy { c.text_faint } else { c.text_base }))
            .child(text(s.i18n.t("set-upd-check")).font(k.ty.text_small_medium).color(if s.busy { c.text_faint } else { c.text_base }).pb(3.0))
    };

    let active_sp = s.top_shell_progress();
    let mut brand_card = glass_border(
        row().key("about-brand-card").w_full().padding(16.0).radius(lt.r_card).clip_rounded(lt.r_card).center_y().gap(14.0).fill(lt.panel_bg),
        s, 1.0, c.border_base, None,
    );
    if let Some(sp) = active_sp {
        brand_card = brand_card.child(progress::progress_bg_layer(sp, lt, k));
    } else if s.staged_app_update.is_some() {
        brand_card = brand_card.child(
            el().key("about-tint-staged").absolute(0.0, 0.0).w_full().h_full()
                .fill(Color::p3a(0.16, 0.72, 0.44, 0.18)).transition(Transition::none()),
        );
    }
    let right_side = if let Some(sp) = active_sp {
        top_progress_pill(sp, lt, s, k)
    } else {
        row().center_y().gap(8.0)
            .child(
                Button::new(s.i18n.t("set-about-open-github")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
                    .on_press(|st: &mut AppState| st.open_github_repo()).build(k).key("btn-open-github"),
            )
            .child(update_action_btn)
    };
    let brand_card = brand_card
        .child(el().size(46.0, 46.0).radius(lt.r_card).pixels_fit(s.brand_icon.pixels(), SurfaceFit::Fit))
        .child(
            col().grow(1.0).shrink().min_w(0.0).gap(3.0)
                .child(
                    row().center_y().gap(8.0)
                        .child(text(s.i18n.t("app-title")).font(TextStyle { size: 16.0, weight: 700.0, ..type_::TITLE }).color(c.text_base))
                        .child(
                            row().px(8.0).h(20.0).center().radius(lt.r_chip).fill(lt.inset_bg).border(1.0, c.border_base)
                                .child(text(format!("v{APP_VERSION}")).font(TextStyle { size: 10.5, weight: 600.0, ..type_::BODY.mono() }).color(c.text_muted)),
                        ),
                )
                .child(text(s.i18n.t("set-about-tagline")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
        )
        .child(right_side);

    col().w_full().gap(12.0)
        .child(brand_card)
        .child(
            glass_border(
                row().key("about-update-card").w_full().padding(14.0).radius(lt.r_card).center_y().gap(12.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("set-upd-ch-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(s.i18n.t("set-upd-ch-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full()),
                )
                .child(
                    row().center_y().gap(6.0)
                        .child(
                            Button::new(s.i18n.t("set-upd-ch-stable")).variant(if !is_alpha { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                                .control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest })
                                .on_press(|st: &mut AppState| st.set_update_channel("stable")).build(k).key("btn-about-upd-ch-stable"),
                        )
                        .child(
                            Button::new(s.i18n.t("set-upd-ch-alpha")).variant(if is_alpha { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                                .control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest })
                                .on_press(|st: &mut AppState| st.set_update_channel("alpha")).build(k).key("btn-about-upd-ch-alpha"),
                        ),
                ),
        )
        .child(
            glass_border(
                col().w_full().padding(14.0).radius(lt.r_card).gap(6.0).fill(lt.panel_bg),
                s, 1.0, c.border_base, None,
            )
                .child(text(s.i18n.t("set-about-credits-title")).font(k.ty.text_small_medium).color(c.text_base))
                .child(info_row(&s.i18n.t("set-about-creator"), "NiRU", lt, k))
                .child(info_row(&s.i18n.t("set-about-license"), "MIT License", lt, k))
                .child(info_row(&s.i18n.t("set-about-stack"), "Rust · Rune UI · Lucide (MIT)", lt, k)),
        )
}

#[allow(clippy::too_many_arguments)]
pub fn side_item(key: &'static str, group: &'static str, label: String, active: bool, on_click: fn(&mut AppState), lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let bar = if active {
        el().key(format!("{group}-bar")).w(3.0).h(18.0).radius(2.0).fill(lt.accent_fg)
            .matched(group).matched_in_place().matched_motion(motion::REFLOW)
    } else {
        el().w(3.0).h(18.0).fill(Color::TRANSPARENT)
    };
    row().key(key).w_full().h(34.0).pl(6.0).pr(14.0).radius(lt.r_control).center_y().gap(8.0)
        .fill(if active { Color::p3a(1.0, 1.0, 1.0, 0.04) } else { Color::TRANSPARENT })
        .hover_fill(if active { Color::p3a(1.0, 1.0, 1.0, 0.055) } else { c.hover })
        .motion(motion::SNAPPY).press_scale(0.98).focusable(true).on_press(on_click)
        .child(bar)
        .child(text(label).font(TextStyle { size: 12.5, weight: 600.0, ..k.ty.text_small_medium }).color(if active { c.text_base } else { c.text_muted }))
}

fn toggle_row(title: &str, desc: &str, btn: El, indented: bool, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let r = row().w_full().py(8.0).pr(10.0).pl(if indented { 24.0 } else { 10.0 }).radius(lt.r_control).center_y().gap(12.0)
        .fill(lt.inset_bg).border(1.0, c.border_muted);
    r.child(
        col().grow(1.0).shrink().min_w(0.0).gap(2.0)
            .child(text(title.to_string()).font(k.ty.text_small_medium).color(c.text_base))
            .child(text(desc.to_string()).font(k.ty.small).color(c.text_muted).wrap().w_full()),
    )
    .child(btn)
}

fn info_row(label: &str, val: &str, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    row().w_full().px(10.0).py(7.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
        .child(text(label.to_string()).font(k.ty.small_medium).color(c.text_muted).w(110.0))
        .child(text(val.to_string()).font(TextStyle { size: 11.5, ..type_::BODY.mono() }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
}
