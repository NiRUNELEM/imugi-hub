use crate::services::settings_service::AppearanceSettings;
use rune::Color;

/// Computed live appearance colors & GPU backdrop-blur sigma derived from `AppearanceSettings`.
pub struct LiveTheme {
    pub page_bg: Color,
    pub top_bar_bg: Color,
    pub bottom_bar_bg: Color,
    pub panel_bg: Color,
    pub inset_bg: Color,
    pub button_bg: Color,
    pub button_hover_bg: Color,
    pub backdrop_scrim: Color,
    pub blur_sigma: f32,
    pub r_panel: f32,
    pub r_card: f32,
    pub r_control: f32,
    pub r_chip: f32,
    pub accent_fg: Color,
    pub accent_bg: Color,
    pub accent_solid: Color,
    pub accent_solid_hover: Color,
    pub accent_border: Color,
}

fn surface_rgb(name: &str) -> (f32, f32, f32) {
    match name {
        "midnight" => (0.04, 0.07, 0.15),
        "slate" => (0.11, 0.13, 0.18),
        "amoled" => (0.01, 0.01, 0.015),
        "nord" => (0.11, 0.14, 0.19),
        "dracula" => (0.11, 0.10, 0.16),
        "catppuccin" => (0.10, 0.10, 0.15),
        "tokyo" => (0.07, 0.08, 0.14),
        "gruvbox" => (0.13, 0.12, 0.11),
        "forest" => (0.08, 0.12, 0.11),
        "sakura" => (0.13, 0.09, 0.12),
        "graphite" => (0.09, 0.09, 0.10),
        _ => (0.06, 0.07, 0.10), // obsidian
    }
}

fn accent_rgb(name: &str) -> (f32, f32, f32) {
    if let Some(rgb) = parse_hex_rgb(name) {
        return rgb;
    }
    match name {
        "indigo" => (0.48, 0.54, 0.98),
        "violet" => (0.65, 0.50, 0.98),
        "emerald" => (0.24, 0.84, 0.56),
        "teal" => (0.18, 0.80, 0.74),
        "cyan" => (0.22, 0.82, 0.92),
        "amber" => (0.96, 0.72, 0.24),
        "coral" => (0.98, 0.52, 0.36),
        "rose" => (0.96, 0.42, 0.56),
        "crimson" => (0.92, 0.28, 0.36),
        _ => (0.38, 0.65, 0.98), // blue
    }
}

pub fn parse_hex_rgb(hex: &str) -> Option<(f32, f32, f32)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 { return None; }
    let r = u8::from_str_radix(&h[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&h[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&h[4..6], 16).ok()? as f32 / 255.0;
    Some((r, g, b))
}

pub fn rgb_to_hex(r: f32, g: f32, b: f32) -> String {
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b))
}

pub fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h = h_deg.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match (h / 60.0).floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r1 + m, g1 + m, b1 + m)
}

pub fn rgb_to_hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-5 { 0.0 } else { d / max };
    (h.rem_euclid(360.0), s, max)
}

pub fn from_appearance(a: &AppearanceSettings) -> LiveTheme {
    let (sr, sg, sb) = surface_rgb(&a.surface_theme);
    let (ar, ag, ab) = accent_rgb(&a.accent);
    let op = |v: u8| (v.min(100) as f32) / 100.0;
    let page_bg = if a.bg_mode.eq_ignore_ascii_case("color") {
        if let Some((br, bg, bb)) = parse_hex_rgb(&a.bg_color) {
            Color::p3a(br, bg, bb, 1.0)
        } else {
            Color::p3a(sr * 0.85, sg * 0.85, sb * 0.85, 1.0)
        }
    } else {
        Color::p3a(sr * 0.85, sg * 0.85, sb * 0.85, 1.0)
    };
    let panel_op = op(a.panel_opacity);
    let btn_op = (a.button_opacity.clamp(25, 100) as f32) / 100.0;
    let r = a.corner_radius.min(16) as f32;
    let r_panel = if r == 0.0 { 0.0 } else { (r * 1.2).round().min(20.0) };
    let r_card = r;
    let r_control = if r == 0.0 { 0.0 } else { (r * 0.8).round().max(2.0) };
    let r_chip = if r == 0.0 { 0.0 } else { (r * 0.5).round().max(2.0) };
    LiveTheme {
        page_bg,
        top_bar_bg: Color::p3a(sr, sg, sb, op(a.top_bar_opacity)),
        bottom_bar_bg: Color::p3a(sr * 0.85, sg * 0.85, sb * 0.85, op(a.bottom_bar_opacity)),
        panel_bg: Color::p3a(sr * 1.12, sg * 1.12, sb * 1.12, panel_op),
        inset_bg: Color::p3a(sr * 0.72, sg * 0.72, sb * 0.72, (panel_op * 0.76).clamp(0.18, 0.92)),
        button_bg: Color::p3a(
            (sr * 1.45 + 0.03).min(1.0),
            (sg * 1.45 + 0.03).min(1.0),
            (sb * 1.45 + 0.04).min(1.0),
            (btn_op * 0.90).clamp(0.18, 0.98),
        ),
        button_hover_bg: Color::p3a(
            (sr * 1.75 + 0.05).min(1.0),
            (sg * 1.75 + 0.05).min(1.0),
            (sb * 1.75 + 0.06).min(1.0),
            (btn_op * 0.98).clamp(0.26, 1.0),
        ),
        backdrop_scrim: Color::p3a(0.02, 0.02, 0.04, op(a.backdrop_dim)),
        blur_sigma: (a.backdrop_blur.min(24)) as f32,
        r_panel,
        r_card,
        r_control,
        r_chip,
        accent_fg: Color::p3a(ar, ag, ab, 1.0),
        accent_bg: Color::p3a(ar * 0.35, ag * 0.35, ab * 0.35, 0.42),
        accent_solid: Color::p3a(ar * 0.52, ag * 0.52, ab * 0.52, (0.96 * btn_op).clamp(0.32, 0.98)),
        accent_solid_hover: Color::p3a(ar * 0.64, ag * 0.64, ab * 0.64, 0.98),
        accent_border: Color::p3a(ar, ag, ab, 0.78),
    }
}

/// Builds a dark `rune_kit::Kit` whose corner radii, dialog metrics, and button surface intensities
/// scale proportionally with `a.corner_radius` and `a.button_opacity`.
pub fn kit_for_appearance(a: &AppearanceSettings) -> rune_kit::Kit {
    let mut k = rune_kit::Kit::neutral(true);
    let lt = from_appearance(a);
    let btn_op = (a.button_opacity.clamp(25, 100) as f32) / 100.0;
    k.c.bg_button_neutral = lt.button_bg;
    k.c.surface_raised = k.c.surface_raised.alpha((btn_op * 0.96).clamp(0.24, 0.98));
    k.c.surface_raised_base = k.c.surface_raised;
    let contrast_a = (0.38 + 0.62 * btn_op).clamp(0.38, 1.0);
    k.c.bg_contrast = k.c.bg_contrast.alpha(contrast_a);
    k.c.bg_icon_button_contrast = k.c.bg_icon_button_contrast.alpha(contrast_a);
    k.c.layer_03 = k.c.layer_03.alpha((0.03 + 0.11 * btn_op).clamp(0.03, 0.16));
    k.c.hover = k.c.hover.alpha((0.02 + 0.09 * btn_op).clamp(0.02, 0.12));
    k.c.pressed = k.c.pressed.alpha((0.04 + 0.12 * btn_op).clamp(0.04, 0.18));
    k.c.border_muted = k.c.border_muted.alpha((0.05 + 0.15 * btn_op).clamp(0.05, 0.22));
    let r = a.corner_radius.min(16) as f32;
    let s = r / 10.0;
    k.radius = if r == 0.0 {
        rune_kit::Radius { xs: 0.0, sm: 0.0, md: 0.0, lg: 0.0, xl: 0.0 }
    } else {
        rune_kit::Radius {
            xs: (2.0 * s).round().max(1.0),
            sm: (4.0 * s).round().max(2.0),
            md: (6.0 * s).round().max(2.0),
            lg: (8.0 * s).round().max(2.0),
            xl: (10.0 * s).round().max(2.0),
        }
    };
    k.metrics.dialog = Some(rune_kit::DialogMetrics {
        radius: lt.r_panel,
        ..rune_kit::DialogMetrics::kit(&k)
    });
    k
}
