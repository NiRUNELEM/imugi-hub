use crate::gui::icons::svg_icon;
use crate::gui::theme;
use crate::gui::views::{attach_card_drag, attach_drag_scroll, glass_border, scale_transition};
use crate::gui::{AppState, DragAxis, InstanceTab, ToolTab, WorkerAction};
use crate::services::{addon_service, catalog_service, settings_service::AppearanceSettings};
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Cx, Easing, El, SurfaceFit, TextStyle, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use std::borrow::Cow;
use std::cmp::Ordering;

/// Returns true when the user selected the `Icon` card layout style.
pub fn is_icon_card_mode(a: &AppearanceSettings) -> bool {
    a.hub_card_style.eq_ignore_ascii_case("icon") || a.card_height <= 160
}

/// Shared card sizing presets separating Style (`Card` | `Icon`) from Size (`Small` | `Medium` | `Large`).
pub fn card_size_metrics(a: &AppearanceSettings) -> (f32, f32) {
    let h = a.card_height;
    if is_icon_card_mode(a) {
        let side = if h <= 210 { 76.0 } else if h <= 255 { 96.0 } else { 120.0 };
        return (side, side);
    }
    let ch = h.clamp(190, 290);
    if ch <= 210 {
        (232.0, ch as f32)
    } else if ch <= 255 {
        (316.0, ch as f32)
    } else {
        (420.0, ch as f32)
    }
}

pub fn card_grid_gap(a: &AppearanceSettings) -> f32 {
    if is_icon_card_mode(a) {
        if a.card_height <= 210 { 8.0 } else if a.card_height <= 255 { 10.0 } else { 12.0 }
    } else {
        14.0
    }
}

fn cols_for_width(avail_w: f32, card_w: f32, gap: f32) -> usize {
    (((avail_w.max(card_w) + gap) / (card_w + gap)).floor() as usize).max(1)
}

fn intro_tile(
    key: &'static str,
    icon: &rune::Image,
    title: String,
    desc: String,
    lt: &theme::LiveTheme,
    k: &Kit,
    on_click: Option<fn(&mut AppState)>,
) -> El {
    let c = &k.c;
    let mut tile = col().key(key).grow(1.0).shrink().min_w(0.0).padding(14.0).radius(lt.r_card).gap(6.0)
        .fill(lt.inset_bg).border(1.0, c.border_base)
        .child(
            row().w_full().center_y().gap(8.0)
                .child(
                    row().size(24.0, 24.0).radius(lt.r_chip).center()
                        .fill(lt.accent_bg).border(1.0, lt.accent_border)
                        .child(svg_icon(icon, 13.0, lt.accent_fg)),
                )
                .child(text(title).font(TextStyle { size: 13.0, weight: 700.0, ..k.ty.text_small_medium }).color(c.text_base).min_w(0.0).truncate()),
        )
        .child(text(desc).font(k.ty.small).color(c.text_muted).wrap().w_full());
    if let Some(cb) = on_click {
        tile = tile
            .hover_fill(c.hover)
            .hover_border(lt.accent_border)
            .motion(motion::SNAPPY)
            .press_scale(0.985)
            .focusable(true)
            .on_press(move |st: &mut AppState| if !st.busy { cb(st); });
    }
    tile
}

fn welcome_guide_content(s: &AppState, k: &Kit, in_modal: bool) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let dismiss_lbl = if in_modal {
        s.i18n.t("hub-welcome-close")
    } else {
        s.i18n.t("hub-welcome-dismiss")
    };
    col().w_full().gap(16.0)
        .child(
            row().w_full().center_y().gap(14.0)
                .child(
                    el().size(52.0, 52.0).radius(lt.r_card).clip_rounded(lt.r_card)
                        .pixels_fit(s.brand_icon.pixels(), SurfaceFit::Fit),
                )
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(4.0)
                        .child(text(s.i18n.t("hub-welcome-title")).font(TextStyle { size: 17.0, weight: 700.0, ..type_::TITLE }).color(c.text_base))
                        .child(text(s.i18n.t("hub-welcome-subtitle")).font(k.ty.text_small).color(c.text_muted).wrap().w_full()),
                ),
        )
        .child(
            row().w_full().gap(10.0)
                .child(intro_tile(
                    "welcome-step-1", &s.icons.gamepad,
                    s.i18n.t("hub-step1-title"), s.i18n.t("hub-step1-desc"),
                    &lt, k, Some(AppState::open_new_instance_page),
                ))
                .child(intro_tile(
                    "welcome-step-2", &s.icons.layers,
                    s.i18n.t("hub-step2-title"), s.i18n.t("hub-step2-desc"),
                    &lt, k, None,
                ))
                .child(intro_tile(
                    "welcome-step-3", &s.icons.play,
                    s.i18n.t("hub-step3-title"), s.i18n.t("hub-step3-desc"),
                    &lt, k, None,
                )),
        )
        .child(
            row().w_full().pt(2.0).center_y().gap(10.0)
                .child(
                    Button::new(s.i18n.t("nav-new")).variant(ButtonVariant::Contrast).control_size(ControlSize::Large)
                        .on_press(|st: &mut AppState| st.open_new_instance_page()).build(k).key("btn-empty-create"),
                )
                .child(
                    Button::new(s.i18n.t("hub-welcome-tools-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Large)
                        .on_press(|st: &mut AppState| if !st.busy { st.dismiss_welcome(); st.open_tools_hub(); }).build(k).key("btn-empty-tools"),
                )
                .child(spacer())
                .child(
                    Button::new(dismiss_lbl).variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
                        .on_press(|st: &mut AppState| st.dismiss_welcome()).build(k).key("btn-welcome-dismiss"),
                ),
        )
}

/// On-demand First Setup guide modal opened from the Hub topbar lightbulb button.
pub fn push_welcome_modal(s: &AppState, k: &Kit, layer: &mut Vec<El>) {
    if !s.welcome_modal_open {
        return;
    }
    let body = col().key("welcome-guide-modal").w_full().px(18.0).pb(18.0)
        .child(welcome_guide_content(s, k, true));
    rune_kit::Dialog::new("welcome-guide-modal", s.i18n.t("nav-welcome-guide"))
        .open(true).fit().width(760.0)
        .on_close(|st: &mut AppState| st.dismiss_welcome())
        .child(body).build(k, layer);
}

/// Level 1 App Hub — O(visible) Virtualized Infinite Tiling Grid (vertical scroll) or Horizontal Slide Strip.
/// Handles 100-1000+ instances at constant O(visible) frame cost and reflows automatically on window resize.
pub fn hub_instances_view(s: &AppState, cx: &Cx<AppState>, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);

    if s.instances.is_empty() {
        let card = if !s.settings.welcome_dismissed {
            glass_border(
                col().key("hub-empty-state").w_full().max_w(860.0).padding(28.0).radius(lt.r_panel)
                    .fill(lt.panel_bg)
                    .transition(scale_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT),
                s, 1.0, c.border_base, None,
            ).child(welcome_guide_content(s, k, false))
        } else {
            glass_border(
                col().key("hub-empty-state").w_full().max_w(440.0).padding(24.0).radius(lt.r_panel).items_center().gap(10.0)
                    .fill(lt.panel_bg)
                    .transition(scale_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT),
                s, 1.0, c.border_base, None,
            )
                .child(text(s.i18n.t("hub-empty-title")).font(TextStyle { size: 15.0, weight: 700.0, ..type_::TITLE }).color(c.text_base))
                .child(text(s.i18n.t("hub-empty-desc")).font(k.ty.small).color(c.text_muted).wrap().w_full())
                .child(
                    row().pt(4.0).child(
                        Button::new(s.i18n.t("nav-new")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                            .on_press(|st: &mut AppState| st.open_new_instance_page()).build(k).key("btn-empty-create"),
                    ),
                )
        };
        return col().w_full().items_center().py(16.0).child(card);
    }

    let (card_w, card_h) = card_size_metrics(&s.settings.appearance);
    let gap = card_grid_gap(&s.settings.appearance);
    let horiz = s.settings.appearance.hub_scroll_mode.eq_ignore_ascii_case("horizontal");
    if horiz {
        let mut strip = attach_drag_scroll(
            row().key("hub-slide-strip").w_full().scroll_x().gap(gap).pb(8.0),
            s, "hub-slide-strip", DragAxis::X,
        );
        if s.settings.appearance.animate_layout {
            strip = strip.animate_layout();
        }
        for idx in 0..s.instances.len() {
            strip = strip.child(banner_app_card(s, idx, card_w, card_h, &lt, k));
        }
        return strip;
    }

    let cols = cx
        .layout_with("hub-scroll", move |r| cols_for_width((r[2] - 44.0).max(card_w), card_w, gap))
        .unwrap_or_else(|| cols_for_width(996.0, card_w, gap));
    let row_count = s.instances.len().div_ceil(cols);
    let mut grid = col().key("hub-grid").w_full().gap(gap).growth(rune::GrowthSpec::default());
    if s.settings.appearance.animate_layout {
        grid = grid.animate_layout();
    }
    grid
        .virtual_rows(
            row_count,
            card_h,
            move |_st: &AppState, r| Cow::Owned(format!("hrow-{cols}-{r}")),
            move |st: &AppState, r| {
                let kit = theme::kit_for_appearance(&st.settings.appearance);
                let live = theme::from_appearance(&st.settings.appearance);
                let mut line = row().w_full().gap(gap);
                let start = r * cols;
                let end = (start + cols).min(st.instances.len());
                for idx in start..end {
                    line = line.child(banner_app_card(st, idx, card_w, card_h, &live, &kit));
                }
                line
            },
        )
        .virtual_overscan(1.0, 0.5)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum AlertPriority {
    Update = 1,
    Running = 2,
    Critical = 3,
}

enum CardStrip {
    Critical(String),
    Running(String),
    Update(String),
}

/// Evaluates bottom status strip for Hub cards using strict priority (`Critical > Running > Update`).
/// Unconfigured game paths no longer raise noisy warning strips so fresh installs stay calm and clean.
fn card_alert_strip(s: &AppState, idx: usize) -> Option<CardStrip> {
    let inst = &s.instances[idx];
    let sum = s.hub_summaries.get(idx);
    let mut best: Option<(AlertPriority, CardStrip)> = None;
    let mut offer = |prio: AlertPriority, strip: CardStrip| {
        if best.as_ref().is_none_or(|(p, _)| prio > *p) {
            best = Some((prio, strip));
        }
    };
    if let Some(x) = sum.filter(|x| x.update_available) {
        let key = if x.active_lang.is_some() { "hub-warn-game-update" } else { "hub-warn-game-update-unpatched" };
        offer(AlertPriority::Critical, CardStrip::Critical(s.i18n.t(key)));
    }
    if sum.is_some_and(|x| x.game_running) {
        offer(AlertPriority::Running, CardStrip::Running(s.i18n.t("card-running")));
    } else if sum.is_some_and(|x| x.launcher_running) {
        offer(AlertPriority::Running, CardStrip::Running(s.i18n.t("card-launcher-open")));
    }
    if let Some(rec) = s.catalog_recipes.iter().find(|r| r.id.eq_ignore_ascii_case(&inst.id) || r.executable_name.eq_ignore_ascii_case(&inst.executable_name)) {
        let cur_v = if inst.pack_version.trim().is_empty() { "1.0.0" } else { inst.pack_version.as_str() };
        if catalog_service::compare_pack_versions(cur_v, &rec.recipe_version) == Ordering::Less {
            offer(AlertPriority::Update, CardStrip::Update(s.i18n.tf("hub-notify-inst-update", &[("ver", &rec.recipe_version)])));
        }
    }
    best.map(|(_, s)| s)
}

fn banner_app_card(s: &AppState, idx: usize, card_w: f32, card_h: f32, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let inst = &s.instances[idx];
    let alert = card_alert_strip(s, idx);
    let cover_img = s.cover_for(&inst.id);

    let horiz = s.settings.appearance.hub_scroll_mode.eq_ignore_ascii_case("horizontal");
    let (drag_key, drag_axis) = if horiz { ("hub-slide-strip", DragAxis::X) } else { ("hub-scroll", DragAxis::Y) };
    let glow_on = s.settings.appearance.card_hover_glow;

    let icon_mode = is_icon_card_mode(&s.settings.appearance);
    if icon_mode {
        let thumb = s.instance_icons.get(&inst.id).unwrap_or(cover_img);
        let srv_tag = inst.server.trim();
        let r_ico = if lt.r_card == 0.0 { 0.0 } else { (lt.r_card * 1.4).round().min(20.0) };
        let r_ico_in = (r_ico - 1.0).max(0.0);
        let img_el = el().absolute(0.0, 0.0).w_full().h(card_h)
            .radius(r_ico_in).clip_rounded(r_ico_in)
            .pixels_fit(thumb.pixels(), SurfaceFit::Fill);
        let mut tile = col().key(format!("drawer-inst-{idx}")).w_full().h(card_h).radius(r_ico_in).fill(c.layer_01)
            .child(img_el);
        if glow_on {
            tile = tile.child(
                el().absolute(0.0, 0.0).w_full().h(card_h * 0.55)
                    .corners([r_ico_in, r_ico_in, 0.0, 0.0])
                    .gradient(Color::p3a(1.0, 1.0, 1.0, 0.14), Color::TRANSPARENT)
                    .group_opacity(0.0, 1.0),
            );
        }
        if !srv_tag.is_empty() {
            tile = tile.child(
                row().absolute(6.0, card_h - 22.0).px(5.0).h(16.0).radius(lt.r_chip).center()
                    .fill(Color::p3a(0.05, 0.06, 0.09, 0.78)).border(0.75, Color::p3a(1.0, 1.0, 1.0, 0.16))
                    .child(text(srv_tag.to_ascii_uppercase()).font(TextStyle { size: 9.5, weight: 700.0, ..type_::BODY.mono() }).color(Color::p3a(0.96, 0.97, 1.0, 0.95))),
            );
        }
        let (border_col, border_tint) = if let Some(strip) = alert {
            let (bg, ico_col, bdr, icon_img) = match strip {
                CardStrip::Critical(_) => (c.danger.bg, c.danger.icon, c.danger.border, &s.icons.alert_triangle),
                CardStrip::Update(_) => (c.info.bg, c.info.icon, c.info.border, &s.icons.arrow_up_circle),
                CardStrip::Running(_) => (
                    Color::p3a(0.12, 0.14, 0.19, 0.92),
                    Color::p3a(0.95, 0.97, 1.0, 0.96),
                    Color::p3a(0.84, 0.89, 0.96, 0.42),
                    &s.icons.gamepad,
                ),
            };
            tile = tile.child(
                row().key(format!("card-strip-{idx}")).absolute(6.0, 6.0).size(20.0, 20.0).radius(999.0).center()
                    .fill(bg).border(1.0, bdr)
                    .child(svg_icon(icon_img, 11.0, ico_col)),
            );
            (bdr, Some(bdr))
        } else {
            (c.border_base, None)
        };
        let mut card = glass_border(
            col().key(format!("btn-cfg-inst-{idx}"))
                .label(format!("Open {}", inst.display_name))
                .w(card_w).radius(r_ico),
            s, 1.0, border_col, border_tint,
        )
        .hover_border(lt.accent_border)
        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
        .on_press(move |st: &mut AppState| if !st.busy { st.open_instance(idx, InstanceTab::Overview); })
        .child(tile);
        if glow_on {
            card = card.hover_group().shadow(5.0, 16.0, Color::p3a(0.0, 0.0, 0.0, 0.34));
        }
        return attach_card_drag(card, s, drag_key, drag_axis);
    }

    let sum = s.hub_summaries.get(idx);
    let meta = if inst.is_launcher_only() {
        let srv = inst.server.trim();
        if srv.is_empty() {
            format!("{} · {}", s.i18n.t("crt-mode-launcher"), inst.executable_name)
        } else {
            format!("{} · {}", srv.to_ascii_uppercase(), inst.executable_name)
        }
    } else {
        let build_str = sum.map(|x| x.manifest_ver.as_str()).filter(|v| *v != "-" && *v != "generic").map(|v| format!(" · {}", s.i18n.tf("meta-build", &[("ver", v)]))).unwrap_or_default();
        format!("{}{build_str} · {}", inst.effective_server(), inst.executable_name)
    };
    let strip_h = if alert.is_some() { 26.0 } else { 0.0 };
    let title_h = 62.0;
    let title_y = card_h - title_h - strip_h;
    let r_card = lt.r_card;
    let r_in = (r_card - 1.0).max(0.0);
    let cover_layer = el().key(format!("hub-cover-{}", inst.id))
        .absolute(0.0, 0.0).w_full().h(title_y + 4.0)
        .corners([r_in, r_in, 0.0, 0.0]).clip_corners([r_in, r_in, 0.0, 0.0])
        .pixels_fit(cover_img.pixels(), SurfaceFit::Fill);

    let mut title_row = row()
        .key(format!("drawer-inst-{idx}")).absolute(0.0, title_y).w_full().h(title_h).px(12.0).py(8.0).center_y().gap(10.0)
        .fill(lt.panel_bg);
    if let Some(ico) = s.instance_icons.get(&inst.id) {
        let ico_el = el().key(format!("hub-ico-{}", inst.id))
            .size(38.0, 38.0).radius(lt.r_control).clip_rounded(lt.r_control).border(1.0, c.border_strong)
            .pixels_fit(ico.pixels(), SurfaceFit::Fill);
        title_row = title_row.child(ico_el);
    }
    let title_bar = title_row.child(
        col().grow(1.0).shrink().min_w(0.0).gap(2.0)
            .child(text(inst.display_name.clone()).font(TextStyle { size: 15.0, weight: 700.0, ..type_::TITLE }).color(c.text_base).w_full().truncate())
            .child(text(meta).font(k.ty.small).color(c.text_muted).w_full().truncate()),
    );

    let mut inner = col().w_full().h(card_h).radius(r_in).clip_rounded(r_in).fill(c.layer_01)
        .child(cover_layer);
    if glow_on {
        inner = inner.child(
            el().absolute(0.0, 0.0).w_full().h((title_y * 0.65).max(40.0))
                .gradient(Color::p3a(1.0, 1.0, 1.0, 0.12), Color::TRANSPARENT)
                .group_opacity(0.0, 1.0),
        );
    }
    let inner = inner.child(title_bar);

    let (inner, border_col, border_tint) = if let Some(strip) = alert {
        let (msg, bg, fg, ico_col, bdr, icon_img) = match strip {
            CardStrip::Critical(m) => (m, c.danger.bg, c.danger.fg, c.danger.icon, c.danger.border, &s.icons.alert_triangle),
            CardStrip::Update(m) => (m, c.info.bg, c.info.fg, c.info.icon, c.info.border, &s.icons.arrow_up_circle),
            CardStrip::Running(m) => (
                m,
                Color::p3a(0.14, 0.16, 0.21, 0.94),
                Color::p3a(0.95, 0.97, 1.0, 0.96),
                Color::p3a(0.95, 0.97, 1.0, 0.96),
                Color::p3a(0.84, 0.89, 0.96, 0.42),
                &s.icons.gamepad,
            ),
        };
        let inner = inner.child(
            row().key(format!("card-strip-{idx}")).absolute(0.0, card_h - strip_h).w_full().h(strip_h).px(14.0).center_y().gap(6.0)
                .fill(bg)
                .child(svg_icon(icon_img, 12.5, ico_col))
                .child(text(msg).font(TextStyle { size: 11.0, weight: 600.0, ..k.ty.small_medium }).color(fg).min_w(0.0).truncate()),
        );
        (inner, bdr, Some(bdr))
    } else {
        (inner, c.border_base, None)
    };

    let mut card = glass_border(
        col().key(format!("btn-cfg-inst-{idx}"))
            .label(format!("Open {}", inst.display_name))
            .w(card_w).radius(r_card),
        s, 1.0, border_col, border_tint,
    )
    .hover_border(lt.accent_border)
    .motion(motion::SNAPPY).press_scale(0.985).focusable(!s.busy)
    .on_press(move |st: &mut AppState| if !st.busy { st.open_instance(idx, InstanceTab::Overview); })
    .child(inner);
    if glow_on {
        card = card.hover_group().shadow(6.0, 18.0, Color::p3a(0.0, 0.0, 0.0, 0.36));
    }
    attach_card_drag(card, s, drag_key, drag_axis)
}

/// Level 1B Tools Hub — O(visible) Virtualized Infinite Tiling Grid or Horizontal Slide Strip for installed Add-ons.
pub fn hub_tools_view(s: &AppState, cx: &Cx<AppState>, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);

    if s.installed_addons.is_empty() {
        let card = glass_border(
            col().key("tools-empty-state").w_full().max_w(820.0).padding(28.0).radius(lt.r_panel).gap(18.0)
                .fill(lt.panel_bg)
                .transition(scale_transition(s)).transition_motion(Curve::tween(0.16, Easing::EASE_OUT), Anim::INSTANT),
            s, 1.0, c.border_base, None,
        )
            .child(
                row().w_full().center_y().gap(16.0)
                    .child(
                        row().size(56.0, 56.0).radius(lt.r_card).center().fill(lt.accent_bg).border(1.0, lt.accent_border)
                            .child(svg_icon(&s.icons.wrench, 26.0, lt.accent_fg)),
                    )
                    .child(
                        col().grow(1.0).shrink().min_w(0.0).gap(4.0)
                            .child(text(s.i18n.t("tools-empty-title")).font(TextStyle { size: 17.0, weight: 700.0, ..type_::TITLE }).color(c.text_base))
                            .child(text(s.i18n.t("tools-empty-desc")).font(k.ty.text_small).color(c.text_muted).wrap().w_full()),
                    ),
            )
            .child(
                row().w_full().gap(10.0)
                    .child(intro_tile(
                        "tools-cap-1", &s.icons.layers,
                        s.i18n.t("tools-cap1-title"), s.i18n.t("tools-cap1-desc"),
                        &lt, k, None,
                    ))
                    .child(intro_tile(
                        "tools-cap-2", &s.icons.check_circle,
                        s.i18n.t("tools-cap2-title"), s.i18n.t("tools-cap2-desc"),
                        &lt, k, None,
                    ))
                    .child(intro_tile(
                        "tools-cap-3", &s.icons.arrow_up_circle,
                        s.i18n.t("tools-cap3-title"), s.i18n.t("tools-cap3-desc"),
                        &lt, k, None,
                    )),
            )
            .child(
                row().w_full().pt(2.0).gap(10.0)
                    .child(
                        Button::new(s.i18n.t("tools-empty-install")).variant(ButtonVariant::Contrast).control_size(ControlSize::Large)
                            .on_press(|st: &mut AppState| st.open_addon_manager()).build(k).key("btn-tools-empty-install"),
                    )
                    .child(
                        Button::new(s.i18n.t("addon-import-zip")).variant(ButtonVariant::Outline).control_size(ControlSize::Large)
                            .state(if s.busy { rune_kit::State::Disabled } else { rune_kit::State::Rest })
                            .on_press(|st: &mut AppState| st.trigger(WorkerAction::ImportLocalAddonZip)).build(k).key("btn-tools-empty-import"),
                    ),
            );
        return col().w_full().items_center().py(16.0).child(card);
    }

    let (card_w, card_h) = card_size_metrics(&s.settings.appearance);
    let gap = card_grid_gap(&s.settings.appearance);
    let horiz = s.settings.appearance.hub_scroll_mode.eq_ignore_ascii_case("horizontal");
    if horiz {
        let mut strip = attach_drag_scroll(
            row().key("tools-slide-strip").w_full().scroll_x().gap(gap).pb(8.0),
            s, "tools-slide-strip", DragAxis::X,
        );
        if s.settings.appearance.animate_layout {
            strip = strip.animate_layout();
        }
        for ti in 0..s.installed_addons.len() {
            strip = strip.child(banner_tool_card(s, ti, card_w, card_h, &lt, k));
        }
        return strip;
    }

    let cols = cx
        .layout_with("tools-scroll", move |r| cols_for_width((r[2] - 44.0).max(card_w), card_w, gap))
        .unwrap_or_else(|| cols_for_width(996.0, card_w, gap));
    let row_count = s.installed_addons.len().div_ceil(cols);
    let mut grid = col().key("tools-grid").w_full().gap(gap).growth(rune::GrowthSpec::default());
    if s.settings.appearance.animate_layout {
        grid = grid.animate_layout();
    }
    grid
        .virtual_rows(
            row_count,
            card_h,
            move |_st: &AppState, r| Cow::Owned(format!("trow-{cols}-{r}")),
            move |st: &AppState, r| {
                let kit = theme::kit_for_appearance(&st.settings.appearance);
                let live = theme::from_appearance(&st.settings.appearance);
                let mut line = row().w_full().gap(gap);
                let start = r * cols;
                let end = (start + cols).min(st.installed_addons.len());
                for ti in start..end {
                    line = line.child(banner_tool_card(st, ti, card_w, card_h, &live, &kit));
                }
                line
            },
        )
        .virtual_overscan(1.0, 0.5)
}

fn banner_tool_card(s: &AppState, idx: usize, card_w: f32, card_h: f32, lt: &theme::LiveTheme, k: &Kit) -> El {
    let c = &k.c;
    let addon = &s.installed_addons[idx];
    let ready = addon_service::is_addon_ready(&s.app_root, addon);
    let has_upd = s.available_addons.iter()
        .find(|a| a.id.eq_ignore_ascii_case(&addon.id))
        .filter(|a| addon_service::has_addon_update(addon, a));
    let engines_s = if addon.engines.is_empty() { addon.description.clone() } else { addon.engines.join(" · ") };
    let meta = format!("v{} · {engines_s}", addon.version);

    let cover_img = s.addon_cover_for(&addon.id);
    let horiz = s.settings.appearance.hub_scroll_mode.eq_ignore_ascii_case("horizontal");
    let (drag_key, drag_axis) = if horiz { ("tools-slide-strip", DragAxis::X) } else { ("tools-scroll", DragAxis::Y) };
    let glow_on = s.settings.appearance.card_hover_glow;

    if is_icon_card_mode(&s.settings.appearance) {
        let thumb = s.addon_icons.get(&addon.id).unwrap_or(cover_img);
        let r_ico = if lt.r_card == 0.0 { 0.0 } else { (lt.r_card * 1.4).round().min(20.0) };
        let r_ico_in = (r_ico - 1.0).max(0.0);
        let img_el = el().absolute(0.0, 0.0).w_full().h(card_h)
            .radius(r_ico_in).clip_rounded(r_ico_in)
            .pixels_fit(thumb.pixels(), SurfaceFit::Fill);
        let mut tile = col().key(format!("drawer-tool-{idx}")).w_full().h(card_h).radius(r_ico_in).clip_rounded(r_ico_in).fill(c.layer_01)
            .child(img_el);
        if glow_on {
            tile = tile.child(
                el().absolute(0.0, 0.0).w_full().h(card_h * 0.55)
                    .gradient(Color::p3a(1.0, 1.0, 1.0, 0.14), Color::TRANSPARENT)
                    .group_opacity(0.0, 1.0),
            );
        }
        tile = tile.child(
            row().absolute(6.0, card_h - 22.0).px(5.0).h(16.0).radius(lt.r_chip).center()
                .fill(Color::p3a(0.05, 0.06, 0.09, 0.78)).border(0.75, Color::p3a(1.0, 1.0, 1.0, 0.16))
                .child(text(format!("v{}", addon.version)).font(TextStyle { size: 9.0, weight: 700.0, ..type_::BODY.mono() }).color(Color::p3a(0.96, 0.97, 1.0, 0.95))),
        );
        let (border_col, border_tint) = if has_upd.is_some() {
            tile = tile.child(
                row().key(format!("tool-strip-{idx}")).absolute(6.0, 6.0).size(20.0, 20.0).radius(999.0).center()
                    .fill(c.info.bg).border(1.0, c.info.border)
                    .child(svg_icon(&s.icons.arrow_up_circle, 11.0, c.info.icon)),
            );
            (c.info.border, Some(c.info.border))
        } else {
            (c.border_base, None)
        };
        let mut card = glass_border(
            col().key(format!("btn-open-tool-{idx}"))
                .label(format!("Open {}", addon.name))
                .w(card_w).radius(r_ico),
            s, 1.0, border_col, border_tint,
        )
        .hover_border(lt.accent_border)
        .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
        .on_press(move |st: &mut AppState| if !st.busy { st.open_tool_workspace(idx, ToolTab::Target); })
        .child(tile);
        if glow_on {
            card = card.hover_group().shadow(5.0, 16.0, Color::p3a(0.0, 0.0, 0.0, 0.34));
        }
        return attach_card_drag(card, s, drag_key, drag_axis);
    }

    let strip_h = if !ready || has_upd.is_some() { 26.0 } else { 0.0 };
    let title_h = 62.0;
    let title_y = card_h - title_h - strip_h;
    let r_card = lt.r_card;
    let r_in = (r_card - 1.0).max(0.0);
    let cover_layer = el().key(format!("tool-hub-cover-{}", addon.id))
        .absolute(0.0, 0.0).w_full().h(title_y + 4.0)
        .corners([r_in, r_in, 0.0, 0.0]).clip_corners([r_in, r_in, 0.0, 0.0])
        .pixels_fit(cover_img.pixels(), SurfaceFit::Fill);

    let title_bar = col()
        .key(format!("drawer-tool-{idx}")).absolute(0.0, title_y).w_full().h(title_h).px(14.0).py(10.0).gap(3.0)
        .fill(lt.panel_bg)
        .child(text(addon.name.clone()).font(TextStyle { size: 15.0, weight: 700.0, ..type_::TITLE }).color(c.text_base).w_full().truncate())
        .child(text(meta).font(k.ty.small).color(c.text_muted).w_full().truncate());

    let mut inner = col().w_full().h(card_h).radius(r_in).clip_rounded(r_in).fill(c.layer_01)
        .child(cover_layer);
    if glow_on {
        inner = inner.child(
            el().absolute(0.0, 0.0).w_full().h((title_y * 0.65).max(40.0))
                .gradient(Color::p3a(1.0, 1.0, 1.0, 0.12), Color::TRANSPARENT)
                .group_opacity(0.0, 1.0),
        );
    }
    let inner = inner.child(title_bar);

    let (inner, border_col, border_tint) = if !ready {
        let inner = inner.child(
            row().key(format!("tool-strip-{idx}")).absolute(0.0, card_h - strip_h).w_full().h(strip_h).px(14.0).center_y().gap(6.0)
                .fill(c.warning.bg)
                .child(svg_icon(&s.icons.alert_triangle, 12.5, c.warning.icon))
                .child(text(s.i18n.tf("addon-missing-bin", &[("exe", &addon.exe_rel)])).font(TextStyle { size: 11.0, weight: 600.0, ..k.ty.small_medium }).color(c.warning.fg).min_w(0.0).truncate()),
        );
        (inner, c.warning.border, Some(c.warning.border))
    } else if let Some(upd) = has_upd {
        let inner = inner.child(
            row().key(format!("tool-strip-{idx}")).absolute(0.0, card_h - strip_h).w_full().h(strip_h).px(14.0).center_y().gap(6.0)
                .fill(c.info.bg)
                .child(svg_icon(&s.icons.arrow_up_circle, 12.5, c.info.icon))
                .child(text(s.i18n.tf("nav-app-update-pill", &[("ver", &upd.version)])).font(TextStyle { size: 11.0, weight: 600.0, ..k.ty.small_medium }).color(c.info.fg).min_w(0.0).truncate()),
        );
        (inner, c.info.border, Some(c.info.border))
    } else {
        (inner, c.border_base, None)
    };

    let mut card = glass_border(
        col().key(format!("btn-open-tool-{idx}"))
            .label(format!("Open {}", addon.name))
            .w(card_w).radius(r_card),
        s, 1.0, border_col, border_tint,
    )
    .hover_border(lt.accent_border)
    .motion(motion::SNAPPY).press_scale(0.985).focusable(!s.busy)
    .on_press(move |st: &mut AppState| if !st.busy { st.open_tool_workspace(idx, ToolTab::Target); })
    .child(inner);
    if glow_on {
        card = card.hover_group().shadow(6.0, 18.0, Color::p3a(0.0, 0.0, 0.0, 0.36));
    }
    attach_card_drag(card, s, drag_key, drag_axis)
}
