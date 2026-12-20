use crate::gui::icons::{svg_icon, IconSet};
use crate::gui::theme::LiveTheme;
use crate::gui::WorkerAction;
use crate::i18n::I18n;
use rune::tok::type_;
use rune::{Color, Curve, Easing, El, MotionIntent, TextStyle, Transition, el, row, spacer, text};
use rune_kit::Kit;
use std::time::{Duration, Instant};

const FADE_OUT_MS: f32 = 240.0;
const FADE_OUT_DUR: Duration = Duration::from_millis(240);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressTone {
    Running,
    Reverse,
    Success,
    UpdateAvailable,
    UpToDate,
    NotFound,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
struct PendingFinish {
    tone: ProgressTone,
    label: String,
    hold_ms: u64,
}

#[derive(Clone, Debug)]
pub struct SurfaceProgress {
    pub target: String,
    pub pct: f32,
    pub target_pct: f32,
    pub tone: ProgressTone,
    pub label: String,
    pub hold_until: Option<Instant>,
    pending_finish: Option<PendingFinish>,
    started_reverse: bool,
    last_tick: Instant,
    last_target_at: Instant,
    fade_alpha: f32,
}

impl SurfaceProgress {
    pub fn start(target: impl Into<String>, tone: ProgressTone, label: impl Into<String>) -> Self {
        let now = Instant::now();
        Self {
            target: target.into(),
            pct: 0.02,
            target_pct: 0.08,
            tone,
            label: label.into(),
            hold_until: None,
            pending_finish: None,
            started_reverse: matches!(tone, ProgressTone::Reverse),
            last_tick: now,
            last_target_at: now,
            fade_alpha: 1.0,
        }
    }

    /// Sets both visual and target progress immediately (used by deterministic snapshots and tests).
    pub fn set_progress(&mut self, pct: f32, label: String) {
        let clamped = pct.clamp(0.0, 1.0);
        self.pct = clamped;
        self.target_pct = clamped;
        self.label = label;
        self.last_target_at = Instant::now();
    }

    /// Updates only the authoritative target progress so `tick(now)` glides `pct` smoothly across frames.
    pub fn set_target_progress(&mut self, pct: f32, label: String) {
        let clamped = pct.clamp(0.0, 1.0);
        self.target_pct = self.target_pct.max(clamped);
        self.label = label;
        self.last_target_at = Instant::now();
    }

    /// Queues a smooth completion sweep to 100% (or 0% for Reverse) before showing the final hold state.
    pub fn queue_finish(&mut self, tone: ProgressTone, label: String, hold_ms: u64) {
        self.target_pct = 1.0;
        self.pending_finish = Some(PendingFinish { tone, label, hold_ms });
        self.last_target_at = Instant::now();
    }

    pub fn transition_hold(&mut self, tone: ProgressTone, label: String, hold_ms: u64) {
        self.tone = tone;
        self.label = label;
        self.pending_finish = None;
        self.pct = match tone {
            ProgressTone::Success
            | ProgressTone::UpdateAvailable
            | ProgressTone::UpToDate
            | ProgressTone::NotFound
            | ProgressTone::Warning
            | ProgressTone::Error => 1.0,
            ProgressTone::Reverse => 0.0,
            ProgressTone::Running => self.pct.clamp(0.08, 1.0),
        };
        self.target_pct = self.pct;
        self.fade_alpha = 1.0;
        self.hold_until = Some(Instant::now() + Duration::from_millis(hold_ms));
    }

    /// Advances smooth visual interpolation and final fade-out on the display refresh clock.
    /// Returns `true` when visual state changed and should be presented.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32().clamp(0.0, 0.05);
        self.last_tick = now;
        let prev_pct = self.pct;
        let prev_alpha = self.fade_alpha;
        let prev_tone = self.tone;

        if self.pending_finish.is_some() {
            let rem = (1.0 - self.pct).max(0.0);
            let speed = (rem * 5.2).clamp(0.45, 1.45);
            self.pct = (self.pct + speed * dt).min(1.0);
            if self.pct >= 0.999 {
                self.pct = 1.0;
                self.target_pct = 1.0;
                if let Some(pf) = self.pending_finish.take() {
                    self.tone = pf.tone;
                    self.label = pf.label;
                    self.fade_alpha = 1.0;
                    self.hold_until = Some(now + Duration::from_millis(pf.hold_ms));
                }
            }
        } else if let Some(end) = self.hold_until {
            let rem_ms = end.saturating_duration_since(now).as_secs_f32() * 1000.0;
            if rem_ms < FADE_OUT_MS {
                let t = (rem_ms / FADE_OUT_MS).clamp(0.0, 1.0);
                self.fade_alpha = t * t * (3.0 - 2.0 * t);
            } else {
                self.fade_alpha = 1.0;
            }
        } else if self.pct < self.target_pct {
            let gap = self.target_pct - self.pct;
            let rate = (gap * 6.0).clamp(0.18, 1.25);
            self.pct = (self.pct + rate * dt).min(self.target_pct);
        } else if now.saturating_duration_since(self.last_target_at) >= Duration::from_millis(180) && self.pct < 0.92 {
            let soft_cap = (self.target_pct + 0.14).min(0.92);
            if self.pct < soft_cap {
                let crawl = ((soft_cap - self.pct) * 0.45).clamp(0.008, 0.035);
                self.pct = (self.pct + crawl * dt).min(soft_cap);
            }
        }

        (self.pct - prev_pct).abs() > 0.0001
            || (self.fade_alpha - prev_alpha).abs() > 0.001
            || self.tone != prev_tone
    }

    /// True while this bar needs frame-by-frame display-rate updates (running, sweeping to 100%, or fading out).
    pub fn needs_frame(&self, now: Instant) -> bool {
        if self.pending_finish.is_some() || self.hold_until.is_none() {
            return true;
        }
        self.hold_until.is_some_and(|end| now < end && end.saturating_duration_since(now) <= FADE_OUT_DUR)
    }

    /// Next wake delay for Rune's display-paced `Tx::wake_after(...)` scheduler.
    pub fn next_wake_delay(&self, now: Instant) -> Option<Duration> {
        if self.needs_frame(now) {
            return Some(Duration::ZERO);
        }
        let end = self.hold_until?;
        if now >= end {
            return None;
        }
        let fade_start = end.checked_sub(FADE_OUT_DUR).unwrap_or(now);
        Some(fade_start.saturating_duration_since(now))
    }

    pub fn fade_alpha(&self) -> f32 {
        self.fade_alpha.clamp(0.0, 1.0)
    }

    /// Fraction `[0.0..=1.0]` rendered across the full background surface.
    /// `Reverse` drains smoothly (`100% -> 0%`) and stays drained when settled.
    pub fn fill_fraction(&self) -> f32 {
        match self.tone {
            ProgressTone::Reverse => (1.0 - self.pct).clamp(0.0, 1.0),
            ProgressTone::Success | ProgressTone::UpdateAvailable | ProgressTone::UpToDate => if self.started_reverse { 0.0 } else { 1.0 },
            ProgressTone::NotFound | ProgressTone::Warning | ProgressTone::Error if self.is_holding() => 1.0,
            _ => self.pct.clamp(0.02, 1.0),
        }
    }

    /// Percentage shown to the user (`0..=100`); counts down during `Reverse`.
    pub fn display_pct(&self) -> u32 {
        let f = match self.tone {
            ProgressTone::Reverse => (1.0 - self.pct).clamp(0.0, 1.0),
            _ => self.pct.clamp(0.0, 1.0),
        };
        (f * 100.0).round() as u32
    }

    pub fn is_holding(&self) -> bool {
        self.hold_until.is_some()
    }

    pub fn is_finishing(&self) -> bool {
        self.pending_finish.is_some()
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        self.hold_until.is_some_and(|t| now >= t)
    }
}

pub struct TonePalette {
    pub fill: Color,
    pub edge: Color,
    pub border: Color,
    pub fg: Color,
}

pub fn palette(tone: ProgressTone, lt: &LiveTheme, k: &Kit) -> TonePalette {
    let c = &k.c;
    match tone {
        ProgressTone::Running => TonePalette {
            fill: lt.accent_bg,
            edge: lt.accent_fg,
            border: lt.accent_border,
            fg: lt.accent_fg,
        },
        ProgressTone::Reverse => TonePalette {
            fill: Color::p3a(0.86, 0.44, 0.18, 0.30),
            edge: Color::p3a(0.96, 0.58, 0.28, 0.92),
            border: Color::p3a(0.94, 0.54, 0.26, 0.78),
            fg: Color::p3a(0.98, 0.74, 0.48, 1.0),
        },
        ProgressTone::Success | ProgressTone::UpToDate => TonePalette {
            fill: Color::p3a(0.16, 0.72, 0.44, 0.30),
            edge: c.success.icon,
            border: c.success.border,
            fg: c.success.fg,
        },
        ProgressTone::UpdateAvailable => TonePalette {
            fill: Color::p3a(0.18, 0.56, 0.92, 0.32),
            edge: c.info.icon,
            border: c.info.border,
            fg: c.info.fg,
        },
        ProgressTone::NotFound | ProgressTone::Warning => TonePalette {
            fill: Color::p3a(0.88, 0.64, 0.14, 0.34),
            edge: c.warning.icon,
            border: c.warning.border,
            fg: c.warning.fg,
        },
        ProgressTone::Error => TonePalette {
            fill: Color::p3a(0.86, 0.22, 0.28, 0.36),
            edge: c.danger.icon,
            border: c.danger.border,
            fg: c.danger.fg,
        },
    }
}

/// Full-surface background progress layer placed inside any `clip_rounded(...)` row or bar.
/// Single source of truth for Bottom Bar, Instance Manager rows, Language Pack rows, and banners.
pub fn progress_bg_layer(sp: &SurfaceProgress, lt: &LiveTheme, k: &Kit) -> El {
    let pal = palette(sp.tone, lt, k);
    let fill = sp.fill_fraction();
    let alpha = sp.fade_alpha();
    let micro_tween = Curve::tween(0.075, Easing::EASE_OUT);

    let mut base = row()
        .key(format!("progress-bg-{}", sp.target))
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .motion_intent(MotionIntent::IMPULSE)
        .transition(Transition::opacity())
        .transition_motion(Curve::tween(0.14, Easing::EASE_OUT), Curve::tween(0.16, Easing::EASE_OUT));

    if fill <= 0.002 {
        base = base.child(
            el().key(format!("progress-fill-{}", sp.target))
                .w_full()
                .h_full()
                .fill(if sp.tone == ProgressTone::Success { pal.fill } else { Color::TRANSPARENT }),
        );
    } else {
        let rem = (1.0 - fill).max(0.0005);
        let mut fill_bar = row()
            .key(format!("progress-fill-{}", sp.target))
            .h_full()
            .grow(fill)
            .fill(pal.fill)
            .frame_motion(micro_tween)
            .child(spacer());
        if fill < 0.998 || !sp.is_holding() {
            fill_bar = fill_bar.child(el().w(2.5).h_full().fill(pal.edge));
        }
        base = base
            .child(fill_bar)
            .child(
                el().key(format!("progress-rem-{}", sp.target))
                    .h_full()
                    .grow(rem)
                    .fill(Color::TRANSPARENT)
                    .frame_motion(micro_tween),
            );
    }
    base.dim(alpha)
}

pub fn classify_action(action: &WorkerAction) -> (String, ProgressTone) {
    match action {
        WorkerAction::RestoreOriginal | WorkerAction::RestoreAndLaunch | WorkerAction::CleanBackup => ("bottom".into(), ProgressTone::Reverse),
        WorkerAction::LaunchOfficial | WorkerAction::Rescan | WorkerAction::AutoScanPaths | WorkerAction::ApplyPatch | WorkerAction::ApplyPatchForceAddon | WorkerAction::SwitchLanguagePack { .. } | WorkerAction::VerifyBackup
        | WorkerAction::ResetCustomizations | WorkerAction::RefreshInstanceSources => ("bottom".into(), ProgressTone::Running),
        WorkerAction::InstallCatalogRecipe(r) | WorkerAction::UpdateCatalogInstance(_, r) => (format!("cat:{}", r.id), ProgressTone::Running),
        WorkerAction::UpdateAllCatalogInstances(_) => ("global".into(), ProgressTone::Running),
        WorkerAction::InstallRegistryChannel(u) => (format!("pack:{u}"), ProgressTone::Running),
        WorkerAction::ImportPack => ("pack:import".into(), ProgressTone::Running),
        WorkerAction::InstallAddon(a) => (format!("addon:{}", a.id), ProgressTone::Running),
        WorkerAction::UpdateAllAddons(_) => ("global".into(), ProgressTone::Running),
        WorkerAction::RunAddonAction { action_id, .. } => (format!("tool-act:{action_id}"), ProgressTone::Running),
        WorkerAction::BuildModPackage => ("tool-act:build-mod-pack".into(), ProgressTone::Running),
        WorkerAction::PublishPackageSource => ("tool-act:publish-source".into(), ProgressTone::Running),
        WorkerAction::ImportWorkspaceZip | WorkerAction::ExportWorkspaceZip => ("tool-work-io".into(), ProgressTone::Running),
        WorkerAction::BrowseToolGameDir | WorkerAction::BrowseToolGameExe => ("tool".into(), ProgressTone::Running),
        WorkerAction::ProbeDraftVersion { .. } => ("probe-draft".into(), ProgressTone::Running),
        WorkerAction::UpdateInstalledPackages(_) => ("bottom".into(), ProgressTone::Running),
        WorkerAction::CleanGarbage(_) => ("global".into(), ProgressTone::Reverse),
        _ => ("global".into(), ProgressTone::Running),
    }
}

/// Resolves structured update-check summary tokens into localized UI labels, tones, and hold durations.
pub fn resolve_ok_outcome(ok: &str, i18n: &I18n) -> (ProgressTone, String, u64) {
    if let Some(rest) = ok.strip_prefix("UPD_FOUND_BOTH::") {
        let mut parts = rest.splitn(2, "::");
        let ver = parts.next().unwrap_or("");
        let cnt = parts.next().unwrap_or("1");
        (ProgressTone::UpdateAvailable, i18n.tf("upd-res-found-both", &[("ver", ver), ("count", cnt)]), 3400)
    } else if let Some(ver) = ok.strip_prefix("UPD_FOUND_VER::") {
        (ProgressTone::UpdateAvailable, i18n.tf("upd-res-found-ver", &[("ver", ver)]), 3200)
    } else if let Some(cnt) = ok.strip_prefix("UPD_FOUND_ADDON::") {
        (ProgressTone::UpdateAvailable, i18n.tf("upd-res-found-addon", &[("count", cnt)]), 3200)
    } else if let Some(cnt) = ok.strip_prefix("UPD_FOUND_N::") {
        (ProgressTone::UpdateAvailable, i18n.tf("upd-res-found-count", &[("count", cnt)]), 3200)
    } else if let Some(ver) = ok.strip_prefix("UPD_UPTODATE_VER::") {
        (ProgressTone::UpToDate, i18n.tf("upd-res-uptodate-ver", &[("ver", ver)]), 2600)
    } else if ok == "UPD_UPTODATE" {
        (ProgressTone::UpToDate, i18n.t("upd-res-uptodate"), 2600)
    } else {
        (ProgressTone::Success, ok.to_string(), 1200)
    }
}

/// Applies completion / not-found / cancel / error transition.
/// Success smoothly glides from the current visual percentage to 100% before switching to final status & holding.
pub fn finish_progress_entry(list: &mut Vec<SurfaceProgress>, target: &str, was_canceled: bool, not_found: bool, summary: &Result<String, String>, i18n: &I18n) -> Option<u64> {
    if !was_canceled && matches!(summary, Ok(ok) if ok == "Canceled") {
        list.retain(|p| !p.target.eq_ignore_ascii_case(target));
        return None;
    }
    let sp = list.iter_mut().find(|p| p.target.eq_ignore_ascii_case(target))?;
    if was_canceled {
        let lbl = match summary { Ok(ok) => ok.clone(), Err(e) => e.clone() };
        sp.transition_hold(ProgressTone::Warning, lbl, 2400);
        Some(2450)
    } else if not_found {
        let lbl = match summary { Ok(ok) => ok.clone(), Err(e) => e.clone() };
        sp.transition_hold(ProgressTone::NotFound, lbl, 2600);
        Some(2650)
    } else if let Err(err) = summary {
        sp.transition_hold(ProgressTone::Error, err.clone(), 3600);
        Some(3650)
    } else if let Ok(ok) = summary {
        let (tone, lbl, hold_ms) = resolve_ok_outcome(ok, i18n);
        sp.queue_finish(tone, lbl, hold_ms);
        Some(hold_ms + 50)
    } else { None }
}

/// Flat non-button status readout (`Done` / `Update` / `Up to date` / `Not Found` / `Failed` / `Canceled` / `%`)
/// so completed or active progress indicators never resemble clickable action buttons.
pub fn status_readout(
    sp: &SurfaceProgress,
    icons: &IconSet,
    i18n: &I18n,
    lt: &LiveTheme,
    k: &Kit,
    compact: bool,
) -> El {
    let pal = palette(sp.tone, lt, k);
    let (ico, lbl) = match sp.tone {
        ProgressTone::Running => (&icons.loader, format!("{}%", sp.display_pct())),
        ProgressTone::Reverse => (&icons.rotate_ccw, format!("{}%", sp.display_pct())),
        ProgressTone::Success => (&icons.check_circle, i18n.t("prog-done")),
        ProgressTone::UpdateAvailable => (&icons.arrow_up_circle, i18n.t("prog-update-found")),
        ProgressTone::UpToDate => (&icons.check_circle, i18n.t("prog-up-to-date")),
        ProgressTone::NotFound => (&icons.alert_triangle, i18n.t("prog-not-found")),
        ProgressTone::Warning => (
            &icons.alert_triangle,
            if sp.is_holding() { i18n.t("prog-canceled") } else { i18n.t("prog-canceling") },
        ),
        ProgressTone::Error => (&icons.alert_triangle, i18n.t("prog-failed")),
    };
    let (ico_sz, txt_sz, px_pad, h_px) = if compact { (13.0, 11.5, 6.0, 26.0) } else { (15.0, 13.0, 8.0, 36.0) };
    row()
        .px(px_pad).h(h_px).center_y().gap(6.0)
        .child(svg_icon(ico, ico_sz, pal.edge))
        .child(text(lbl).font(TextStyle { size: txt_sz, weight: 700.0, ..type_::BODY.mono() }).color(pal.fg))
}

/// Returns true for actions that open a native OS file/folder dialog first,
/// so no crawling progress bar mounts while waiting for user input.
pub fn is_picker_dialog_action(action: &WorkerAction) -> bool {
    matches!(
        action,
        WorkerAction::InspectGameFolder
            | WorkerAction::PickPendingGameDir
            | WorkerAction::PickPendingGameExe
            | WorkerAction::PickPendingLauncherExe
            | WorkerAction::PickPendingCover
            | WorkerAction::PickPendingIcon
            | WorkerAction::InspectInstanceRecipe
            | WorkerAction::ExportInstanceRecipe
            | WorkerAction::ExportInstanceRecipeById(_)
            | WorkerAction::AddCatalogLocalSource
            | WorkerAction::ExportGitHubCatalog(_)
            | WorkerAction::ImportPack
            | WorkerAction::BuildModPackage
            | WorkerAction::PublishPackageSource
            | WorkerAction::AddInstanceLocalSource
            | WorkerAction::AddAddonLocalSource
            | WorkerAction::ImportLocalAddonZip
            | WorkerAction::ImportWorkspaceZip
            | WorkerAction::ExportWorkspaceZip
            | WorkerAction::BrowseGameDir
            | WorkerAction::BrowseGameExe
            | WorkerAction::BrowseLauncherExe
            | WorkerAction::BrowseToolGameDir
            | WorkerAction::BrowseToolGameExe
            | WorkerAction::PickCoverImage
            | WorkerAction::PickInstanceIcon
            | WorkerAction::PickAppBackground
            | WorkerAction::BrowseStorageDir
            | WorkerAction::BrowseLogDir
            | WorkerAction::ExportLogs
    )
}

pub fn border_color(sp: Option<&SurfaceProgress>, default: Color, lt: &LiveTheme, k: &Kit) -> Color {
    match sp {
        Some(p) => palette(p.tone, lt, k).border,
        None => default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_drains_backwards_and_hold_expires_cleanly() {
        let mut sp = SurfaceProgress::start("bottom", ProgressTone::Reverse, "Restoring...");
        sp.set_progress(0.25, "Restoring...".into());
        assert!((sp.fill_fraction() - 0.75).abs() < 0.01);
        assert_eq!(sp.display_pct(), 75);

        sp.set_progress(0.80, "Restoring...".into());
        assert!((sp.fill_fraction() - 0.20).abs() < 0.01);
        assert_eq!(sp.display_pct(), 20);

        sp.transition_hold(ProgressTone::Warning, "Canceled".into(), 10);
        assert!(sp.is_holding());
        assert!(sp.fill_fraction() >= 0.35);
        std::thread::sleep(Duration::from_millis(20));
        assert!(sp.is_expired(Instant::now()));
    }

    #[test]
    fn smooth_finish_sweeps_gradually_from_50_to_100_without_warping() {
        let t0 = Instant::now();
        let mut sp = SurfaceProgress::start("pack:test", ProgressTone::Running, "Downloading...");
        sp.set_progress(0.50, "Downloading 50%...".into());
        sp.last_tick = t0;
        sp.queue_finish(ProgressTone::Success, "Installed cleanly".into(), 1200);

        // Immediately after finish is queued, it must STILL be at 50% Running (never warped to 100% / Done!)
        assert_eq!(sp.tone, ProgressTone::Running);
        assert_eq!(sp.display_pct(), 50);
        assert!(sp.is_finishing() && !sp.is_holding());

        // Step at 60 FPS (16.67ms per frame) and verify monotonic smooth progression
        let mut t = t0;
        let mut seen_intermediate = 0usize;
        let mut prev = sp.pct;
        for _ in 0..80 {
            t += Duration::from_micros(16_667);
            sp.tick(t);
            assert!(sp.pct >= prev - 1e-6, "progress must never move backwards");
            if sp.pct > 0.52 && sp.pct < 0.98 {
                seen_intermediate += 1;
            }
            prev = sp.pct;
            if sp.is_holding() { break; }
        }
        assert!(seen_intermediate >= 12, "expected >=12 smooth intermediate 60fps frames between 50% and 100%, got {seen_intermediate}");
        assert_eq!(sp.tone, ProgressTone::Success);
        assert_eq!(sp.display_pct(), 100);
        assert!(sp.is_holding());
        assert!((sp.fade_alpha() - 1.0).abs() < 1e-4);

        // Verify smooth fade-out during the final 240ms before expiry
        let end = sp.hold_until.unwrap();
        let mid_fade = end - Duration::from_millis(120);
        sp.tick(mid_fade);
        assert!(sp.fade_alpha() > 0.1 && sp.fade_alpha() < 0.9, "expected smooth fade alpha mid-window, got {}", sp.fade_alpha());
        assert!(sp.is_expired(end + Duration::from_millis(1)));
    }

    #[test]
    fn reverse_finish_drains_smoothly_to_zero_without_snapping_to_full() {
        let t0 = Instant::now();
        let mut sp = SurfaceProgress::start("bottom", ProgressTone::Reverse, "Restoring...");
        sp.set_progress(0.40, "Restoring...".into());
        sp.last_tick = t0;
        sp.queue_finish(ProgressTone::Success, "Restored".into(), 1000);
        let mut t = t0;
        for _ in 0..80 {
            t += Duration::from_micros(16_667);
            sp.tick(t);
            if sp.is_holding() { break; }
        }
        assert_eq!(sp.tone, ProgressTone::Success);
        assert!(sp.fill_fraction() <= 0.001, "reverse completion must not snap back to 100% fill");
    }

    #[test]
    fn update_check_outcomes_use_distinct_tones_and_bottom_routing() {
        let i18n = I18n::load(std::path::Path::new("."), Some("th"));
        let (t1, l1, ms1) = resolve_ok_outcome("UPD_FOUND_VER::v0.4.9", &i18n);
        assert_eq!(t1, ProgressTone::UpdateAvailable);
        assert!(l1.contains("v0.4.9") && ms1 >= 3000);

        let (t2, l2, _) = resolve_ok_outcome("UPD_FOUND_N::2", &i18n);
        assert_eq!(t2, ProgressTone::UpdateAvailable);
        assert!(l2.contains('2'));

        let (t_both, l_both, _) = resolve_ok_outcome("UPD_FOUND_BOTH::v0.5.0::2", &i18n);
        assert_eq!(t_both, ProgressTone::UpdateAvailable);
        assert!(l_both.contains("v0.5.0") && l_both.contains('2'));

        let (t_addon, l_addon, _) = resolve_ok_outcome("UPD_FOUND_ADDON::1", &i18n);
        assert_eq!(t_addon, ProgressTone::UpdateAvailable);
        assert!(l_addon.contains('1'));

        let (t3, l3, _) = resolve_ok_outcome("UPD_UPTODATE_VER::v0.4.9", &i18n);
        assert_eq!(t3, ProgressTone::UpToDate);
        assert!(l3.contains("v0.4.9"));

        let (t4, _, _) = resolve_ok_outcome("UPD_UPTODATE", &i18n);
        assert_eq!(t4, ProgressTone::UpToDate);

        let (tgt, _) = classify_action(&WorkerAction::RefreshInstanceSources);
        assert_eq!(tgt, "bottom", "Instance pack update check must render on bottom bar");

        let mut list = vec![SurfaceProgress::start("global", ProgressTone::Running, "Checking...")];
        let err: Result<String, String> = Err("Cannot reach server".into());
        let hold = finish_progress_entry(&mut list, "global", false, false, &err, &i18n);
        assert!(hold.is_some());
        assert_eq!(list[0].tone, ProgressTone::Error);
    }
}
