use crate::gui::theme;
use crate::gui::views::{attach_drag_scroll, browser_tab, inner_tab_transition, input_box};
pub use super::views_target::tool_target_tab;
use crate::gui::{AppState, ConfirmAction, DiagSubTab, DragAxis, PendingThirdPartyAction, Route, ToolTab, WorkerAction};
use crate::instance;
use crate::services::{addon_service::{self, AddonManifest}, launcher_service::CheckStatus};
use rune::tok::{motion, type_};
use rune::{Anim, Color, Curve, Easing, El, ScrollSpec, SurfaceFit, TextStyle, col, el, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Divider, Kit, State, Switch};

/// Tab 3 — Clean Backup Manager with Version Cap (1..5), Garbage Collector, and Collapsible File List.
pub fn backup_tab(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let Some(inst) = s.active_instance() else { return col().w_full(); };
    let inst_root = instance::resolve_instance_root(&s.app_root, inst);
    let bdir = instance::resolve_app_path(&inst_root, &inst.backup_dir);
    let session_active = s.report.game_running || s.report.launcher_running;
    let can_restore = !s.busy && !session_active && s.report.can_restore;
    let has_backup = s.backup_manifest.is_some();
    let stale_bk = s.report.stale_backup_mismatch;
    let crc_failed = s.report.packs.iter().any(|p| !p.ok);
    let can_clean = !s.busy && !session_active && has_backup && (!s.report.is_patched || (stale_bk && !crc_failed));
    let clean_lbl = if stale_bk { s.i18n.t("bk-discard-stale") } else { s.i18n.t("bk-clean") };
    let clean_var = if stale_bk { ButtonVariant::Contrast } else { ButtonVariant::Outline };
    let bk_ver = s.backup_manifest.as_ref().map(|m| m.raw_base_version.clone()).unwrap_or_else(|| "-".into());
    let live_ver = s.report.live_base_version.clone();
    let clean_action = if stale_bk {
        ConfirmAction::DiscardStaleBackup { backup_build: bk_ver.clone(), live_build: live_ver.clone() }
    } else {
        ConfirmAction::CleanBackup
    };
    let hist_cnt = s.backup_history_count;

    let eff_cap = inst.effective_max_backup_versions(s.settings.max_backup_versions);
    let mut cap_btns = row().center_y().gap(4.0).flex_wrap().child(
        Button::new(s.i18n.tf("bk-cap-follow", &[("n", &s.settings.max_backup_versions.to_string())]))
            .variant(if inst.max_backup_versions.is_none() { ButtonVariant::Contrast } else { ButtonVariant::Outline })
            .control_size(ControlSize::Small)
            .on_press(|st: &mut AppState| st.set_instance_max_backup_versions(None)).build(k).key("btn-inst-bk-cap-auto"),
    );
    for n in 1..=5usize {
        cap_btns = cap_btns.child(
            Button::new(format!("{n}")).variant(if inst.max_backup_versions == Some(n) { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                .control_size(ControlSize::Small).on_press(move |st: &mut AppState| st.set_instance_max_backup_versions(Some(n))).build(k).key(format!("btn-inst-bk-cap-{n}")),
        );
    }

    let g = &s.garbage_report;
    let gc_cnt = g.temp_items.len() + g.excess_backup_snapshots.len();
    let gc_mb = g.reclaimable_bytes as f64 / 1_048_576.0;

    let mut root = col().w_full().gap(14.0)
        .child(
            row().w_full().center_y().gap(8.0).flex_wrap()
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("bk-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(bdir.display().to_string()).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).w_full().truncate()),
                )
                .child(
                    row().center_y().gap(6.0).flex_wrap()
                        .child(Button::new(s.i18n.t("dock-restore-orig")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular).state(if can_restore { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.request_confirm(ConfirmAction::RestoreOriginal)).build(k).key("btn-bk-restore"))
                        .child(Button::new(s.i18n.t("bk-verify")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if !s.busy && has_backup { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.trigger(WorkerAction::VerifyBackup)).build(k).key("btn-bk-verify"))
                        .child(Button::new(s.i18n.t("bk-open")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.open_backup_folder()).build(k).key("btn-bk-open"))
                        .child(Button::new(clean_lbl).variant(clean_var).control_size(ControlSize::Regular).state(if can_clean { State::Rest } else { State::Disabled }).on_press(move |st: &mut AppState| st.request_confirm(clean_action.clone())).build(k).key("btn-bk-clean")),
                ),
        );
    if stale_bk {
        root = root.child(
            col().key("stale-backup-banner").w_full().padding(12.0).radius(lt.r_control).gap(4.0).fill(c.warning.bg).border(1.0, c.warning.border)
                .child(text(s.i18n.tf("bk-stale-banner-title", &[("bk_ver", &bk_ver), ("live_ver", &live_ver)])).font(k.ty.small_medium).color(c.warning.fg).wrap().w_full())
                .child(text(s.i18n.t("bk-stale-banner-desc")).font(k.ty.small).color(c.text_base).wrap().w_full()),
        );
    }
    root = root.child(
            col().w_full().gap(8.0)
                .child(
                    row().w_full().px(12.0).py(9.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
                        .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(text(s.i18n.t("bk-inst-cap-title")).font(k.ty.small_medium).color(c.text_base)).child(text(s.i18n.tf("bk-hist-count", &[("count", &hist_cnt.to_string()), ("cap", &eff_cap.to_string())])).font(k.ty.small).color(c.text_muted).wrap().w_full()))
                        .child(cap_btns),
                )
                .child(
                    row().w_full().px(12.0).py(9.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
                        .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(text(s.i18n.t("gc-section-title")).font(k.ty.small_medium).color(c.text_base)).child(text(s.i18n.tf("gc-summary", &[("count", &gc_cnt.to_string()), ("mb", &format!("{gc_mb:.2}"))])).font(k.ty.small).color(if gc_cnt > 0 { c.warning.fg } else { c.success.fg })))
                        .child(Button::new(s.i18n.t("gc-clean-btn")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy || gc_cnt == 0 { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::CleanGarbage(false))).build(k).key("btn-inst-gc-clean")),
                ),
        );

    let Some(ref mf) = s.backup_manifest else {
        return root.child(
            col().w_full().padding(16.0).radius(lt.r_control).fill(lt.inset_bg).border(1.0, c.border_muted)
                .child(text(s.i18n.t("bk-empty")).font(k.ty.small).color(c.text_muted)),
        );
    };

    let total_mb: f64 = mf.files.iter().map(|f| f.original_size as f64).sum::<f64>() / 1_048_576.0;
    let patched_cnt = mf.files.iter().filter(|f| f.patched_sha256.is_some()).count();
    let toggle_lbl = if s.backup_show_files { s.i18n.t("bk-hide-files") } else { s.i18n.tf("bk-show-files", &[("count", &mf.files.len().to_string())]) };
    root = root.child(
        row().w_full().px(12.0).py(10.0).radius(lt.r_control).center_y().gap(10.0).fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(
                col().grow(1.0).shrink().gap(2.0)
                    .child(text(s.i18n.tf("bk-build-summary", &[("base", &mf.raw_base_version), ("stream", &mf.raw_streaming_version)])).font(k.ty.text_small_medium).color(c.text_base))
                    .child(text(s.i18n.tf("bk-files-summary", &[("files", &mf.files.len().to_string()), ("mb", &format!("{total_mb:.1}")), ("patched", &patched_cnt.to_string())])).font(k.ty.small).color(if patched_cnt > 0 { c.success.fg } else { c.info.fg })),
            )
            .child(Button::new(toggle_lbl).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.backup_show_files = !st.backup_show_files).build(k).key("btn-bk-toggle-files")),
    );

    if s.backup_show_files {
        let mut flist = col().w_full().padding(10.0).radius(lt.r_control).gap(4.0).fill(c.bg_deep).border(1.0, c.border_muted);
        for (bi, f) in mf.files.iter().enumerate() {
            let sha_short: String = f.original_sha256.chars().take(12).collect();
            let is_p = f.patched_sha256.is_some();
            flist = flist.child(
                row().key(format!("bk-file-{bi}")).w_full().py(3.0).center_y().gap(10.0)
                    .child(text(f.relative_path.clone()).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
                    .child(text(format!("{:.2} MB", f.original_size as f64 / 1_048_576.0)).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted))
                    .child(text(sha_short).font(TextStyle { size: 10.5, ..type_::BODY.mono() }).color(c.text_faint))
                    .child(text(if is_p { s.i18n.t("bk-state-patched") } else { s.i18n.t("bk-state-original") }).font(k.ty.small_medium).color(if is_p { c.success.fg } else { c.text_muted })),
            );
        }
        root = root.child(flist);
    }
    root
}

fn format_relative_age(i18n: &crate::i18n::I18n, checked_at: u64, now_secs: u64) -> String {
    let elapsed = now_secs.saturating_sub(checked_at);
    if elapsed < 60 {
        i18n.t("cfg-ver-checked-now")
    } else if elapsed < 3600 {
        let mins = (elapsed / 60).max(1);
        i18n.tf("cfg-ver-checked-ago", &[("age", &format!("{mins}m"))])
    } else if elapsed < 86400 {
        let hrs = (elapsed / 3600).max(1);
        i18n.tf("cfg-ver-checked-ago", &[("age", &format!("{hrs}h"))])
    } else {
        let days = (elapsed / 86400).max(1);
        i18n.tf("cfg-ver-checked-ago", &[("age", &format!("{days}d"))])
    }
}

/// Tab 4 — Clean Player Instance Settings (Artwork/Icon, Local Paths, Danger Zone).
pub fn instance_settings_tab(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let mut root = col().key("inst-settings-root").w_full().gap(16.0).pb(28.0);
    let Some(inst) = s.active_instance() else { return root; };
    let cur_srv = inst.effective_server();
    let cover_img = s.cover_for(&inst.id);
    let icon_img = s.icon_for(&inst.id);
    let locked_patched = s.busy || s.report.is_patched;

    root = root.child(
        col().w_full().gap(10.0)
            .child(
                row().w_full().center_y().gap(8.0)
                    .child(text(s.i18n.t("cfg-artwork-title")).font(k.ty.text_small_medium).color(c.text_base))
                    .child(spacer())
                    .child(Button::new(s.i18n.t("cfg-reset-custom")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.request_confirm(ConfirmAction::ResetCustomizations)).build(k).key("btn-cfg-reset-custom")),
            )
            .child(
                row().w_full().center_y().gap(16.0)
                    .child(
                        row().grow(1.0).shrink().center_y().gap(12.0)
                            .child(el().size(42.0, 42.0).radius(lt.r_control).clip_rounded(lt.r_control).border(1.0, c.border_strong).pixels_fit(icon_img.pixels(), SurfaceFit::Fit))
                            .child(col().grow(1.0).shrink().gap(1.0).child(text(s.i18n.t("cfg-icon-label")).font(k.ty.small_medium).color(c.text_base)).child(text(s.i18n.t("cfg-icon-hint")).font(k.ty.small).color(c.text_muted)))
                            .child(Button::new(s.i18n.t("cfg-set-icon")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickInstanceIcon)).build(k).key("btn-cfg-icon")),
                    )
                    .child(el().w(1.0).h(36.0).fill(c.border_muted))
                    .child(
                        row().grow(1.0).shrink().center_y().gap(12.0)
                            .child(el().size(74.0, 42.0).radius(lt.r_chip).clip_rounded(lt.r_chip).border(1.0, c.border_strong).pixels_fit(cover_img.pixels(), SurfaceFit::Fill))
                            .child(col().grow(1.0).shrink().gap(1.0).child(text(s.i18n.t("cfg-cover-label")).font(k.ty.small_medium).color(c.text_base)).child(text(s.i18n.t("cfg-cover-hint")).font(k.ty.small).color(c.text_muted)))
                            .child(Button::new(s.i18n.t("cfg-set-cover")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::PickCoverImage)).build(k).key("btn-cfg-cover")),
                    ),
            ),
    );
    root = root.child(Divider::horizontal().build(k));

    let not_set = s.i18n.t("cfg-not-set");
    let gdir = s.report.game_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| not_set.clone());
    let gexe = s.report.game_exe.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| format!("{} ({not_set})", inst.tracked_game_exe_name()));
    let lexe = s.report.launcher_exe.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| format!("{} ({not_set})", inst.tracked_launcher_exe_name()));
    let direct_mode = inst.effective_launch_mode() == "game";
    let launch_target_missing = if direct_mode {
        s.report.game_exe.is_none() && !(inst.is_launcher_only() && s.report.launcher_exe.is_some())
    } else {
        s.report.launcher_exe.is_none() && !(inst.is_launcher_only() && s.report.game_exe.is_some())
    };
    let proc_pill = |running: bool, lbl_on: String, lbl_off: String| {
        let pal = if running { c.info } else { c.success };
        row().px(8.0).h(22.0).radius(999.0).center().fill(if running { pal.bg } else { c.layer_03 }).border(1.0, if running { pal.border } else { c.border_muted })
            .child(text(if running { lbl_on } else { lbl_off }).font(TextStyle { size: 10.5, weight: 600.0, ..k.ty.small_medium }).color(if running { pal.fg } else { c.text_muted }))
    };
    let can_clear_dir = !locked_patched && (s.report.game_dir.is_some() || inst.saved_game_dir().is_some());
    let can_clear_gexe = !s.busy && (s.report.game_exe.is_some() || inst.saved_game_exe().is_some());
    let can_clear_lexe = !s.busy && (s.report.launcher_exe.is_some() || inst.saved_launcher_exe().is_some());
    let paths_col = col().w_full().gap(8.0)
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.t("ov-step1-paths")).font(k.ty.text_small_medium).color(c.text_base))
                .child(spacer())
                .child(Button::new(s.i18n.t("cfg-autoscan")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.reset_instance_paths()).build(k).key("btn-reset-paths"))
                .child(Button::new(s.i18n.t("ws-open-inst-dir")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(|st: &mut AppState| st.open_instance_folder()).build(k).key("btn-open-inst-dir")),
        )
        .child(flat_path_row(
            &s.i18n.t("cfg-path-game-dir"), &gdir, None,
            row().center_y().gap(6.0)
                .child(Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseGameDir)).build(k).key("btn-browse-game"))
                .child(Button::new(s.i18n.t("cfg-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).state(if can_clear_dir { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_instance_game_dir()).build(k).key("btn-clear-game-dir")),
            k,
        ))
        .child(flat_path_row(
            &s.i18n.t("cfg-path-game-exe"), &gexe,
            Some(proc_pill(s.report.game_running, s.i18n.t("cfg-proc-running"), s.i18n.t("cfg-proc-idle"))),
            row().center_y().gap(6.0)
                .child(Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseGameExe)).build(k).key("btn-browse-game-exe"))
                .child(Button::new(s.i18n.t("cfg-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).state(if can_clear_gexe { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_instance_game_exe()).build(k).key("btn-clear-game-exe")),
            k,
        ))
        .child(flat_path_row(
            &s.i18n.t("cfg-path-launcher-exe"), &lexe,
            Some(proc_pill(s.report.launcher_running, s.i18n.t("cfg-proc-open"), s.i18n.t("cfg-proc-idle"))),
            row().center_y().gap(6.0)
                .child(Button::new(s.i18n.t("set-browse")).variant(ButtonVariant::Outline).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::BrowseLauncherExe)).build(k).key("btn-browse-launcher"))
                .child(Button::new(s.i18n.t("cfg-clear")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).state(if can_clear_lexe { State::Rest } else { State::Disabled }).on_press(|st: &mut AppState| st.clear_instance_launcher_exe()).build(k).key("btn-clear-launcher-exe")),
            k,
        ));
    root = root.child(
        paths_col
            .child(
                row().w_full().pt(4.0).center_y().gap(10.0)
                    .child(
                        col().grow(1.0).shrink().gap(1.0)
                            .child(text(s.i18n.t("cfg-launch-mode-title")).font(k.ty.small_medium).color(c.text_base))
                            .child(text(if launch_target_missing { s.i18n.t("cfg-launch-mode-missing") } else { s.i18n.t("cfg-launch-mode-desc") }).font(k.ty.small).color(if launch_target_missing { c.warning.fg } else { c.text_muted })),
                    )
                    .child(
                        row().center_y().gap(6.0)
                            .child(Button::new(s.i18n.t("cfg-launch-mode-launcher")).variant(if !direct_mode { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.set_instance_launch_mode("launcher")).build(k).key("btn-launch-mode-launcher"))
                            .child(Button::new(s.i18n.t("cfg-launch-mode-game")).variant(if direct_mode { ButtonVariant::Contrast } else { ButtonVariant::Outline }).control_size(ControlSize::Small).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.set_instance_launch_mode("game")).build(k).key("btn-launch-mode-game")),
                    ),
            ),
    );

    let can_delete = !locked_patched;
    let (del_id, del_name) = (inst.id.clone(), inst.display_name.clone());
    let ver_local_txt = {
        let base_line = s.i18n.tf("cfg-ver-local-line", &[("ver", &s.report.live_base_version)]);
        let local_with_src = match inst.detected_local_source.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(src) if crate::services::launcher_service::is_valid_version_tag(&s.report.live_base_version) => {
                format!("{base_line} ({src})")
            }
            _ => base_line,
        };
        let mut parts = vec![local_with_src];
        if crate::services::launcher_service::is_valid_version_tag(&s.report.live_stream_version)
            && !s.report.live_stream_version.eq_ignore_ascii_case(&s.report.live_base_version)
        {
            parts.push(format!("Stream {}", s.report.live_stream_version));
        }
        if let Some(ref cv) = s.report.client_version {
            if !cv.eq_ignore_ascii_case(&s.report.live_base_version) {
                parts.push(format!("Client {cv}"));
            }
        }
        parts.join(" · ")
    };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let remote_kind = inst.remote_version_probe.as_ref()
        .map(|p| p.kind.trim().to_ascii_lowercase())
        .unwrap_or_default();
    let is_client_log = remote_kind == "client_log";
    let remote_ver = s.report.remote_version.as_deref()
        .or(inst.detected_remote_version.as_deref())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let ver_remote_txt = if !inst.has_remote_version_check() {
        s.i18n.t("cfg-ver-offline-label")
    } else {
        let mut rparts = Vec::new();
        if let Some(rv) = remote_ver {
            rparts.push(s.i18n.tf("cfg-ver-remote-line", &[("ver", rv)]));
        }
        if is_client_log {
            rparts.push(s.i18n.t("cfg-ver-client-log-label"));
        }
        if let Some(checked) = inst.detected_remote_checked_at.filter(|&t| t > 0) {
            rparts.push(format_relative_age(&s.i18n, checked, now_secs));
        }
        if rparts.is_empty() {
            s.i18n.t("cfg-ver-remote-pending")
        } else {
            rparts.join(" · ")
        }
    };
    let ver_toggle_lbl = if s.inst_ver_editor_open {
        s.i18n.t("cfg-ver-config-hide")
    } else {
        s.i18n.t("cfg-ver-config-show")
    };
    let mut ver_section = col().key("inst-ver-section").w_full().gap(8.0)
        .child(
            row().w_full().center_y().gap(8.0).flex_wrap()
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("cfg-ver-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(
                            text(format!("{ver_local_txt} · {ver_remote_txt}"))
                                .key("inst-ver-subtitle")
                                .font(TextStyle { size: 11.0, ..type_::BODY.mono() })
                                .color(if s.report.stale_backup_mismatch || s.report.remote_update_available { c.warning.fg } else { c.text_muted })
                                .wrap().w_full(),
                        ),
                )
                .child(
                    Button::new(s.i18n.t("cfg-ver-check-btn"))
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .state(if s.busy || s.report.game_running || s.report.launcher_running { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger(WorkerAction::CheckInstanceVersion))
                        .build(k).key("btn-cfg-check-ver"),
                )
                .child(
                    Button::new(ver_toggle_lbl)
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .on_press(|st: &mut AppState| st.inst_ver_editor_open = !st.inst_ver_editor_open)
                        .build(k).key("btn-cfg-ver-toggle"),
                ),
        );
    if s.inst_ver_editor_open {
        let mut lp_chips = row().w_full().center_y().gap(5.0).flex_wrap();
        for (val, lbl_key) in super::views_target::LOCAL_PROBE_KINDS {
            let on = s.inst_lprobe_kind.eq_ignore_ascii_case(val);
            let v_str = *val;
            lp_chips = lp_chips.child(
                Button::new(s.i18n.t(lbl_key))
                    .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| st.inst_lprobe_kind = v_str.to_string())
                    .build(k).key(format!("btn-cfg-lprobe-{val}")),
            );
        }
        let mut lp_col = col().w_full().gap(6.0)
            .child(text(s.i18n.t("crt-field-local-probe")).font(k.ty.small_medium).color(c.text_muted))
            .child(lp_chips);
        match s.inst_lprobe_kind.as_str() {
            "json_file" => {
                lp_col = lp_col.child(
                    row().w_full().gap(6.0)
                        .child(input_box("cfg-lprobe-path", &s.inst_lprobe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_path).grow(1.0).shrink().min_w(0.0))
                        .child(input_box("cfg-lprobe-sel", &s.inst_lprobe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-pointer-ph"), s.i18n.t("crt-probe-pointer-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_selector).grow(1.0).shrink().min_w(0.0)),
                ).child(text(s.i18n.t("crt-probe-roots-hint")).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
            }
            "regex_file" => {
                lp_col = lp_col.child(
                    row().w_full().gap(6.0)
                        .child(input_box("cfg-lprobe-path", &s.inst_lprobe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_path).grow(1.0).shrink().min_w(0.0))
                        .child(input_box("cfg-lprobe-sel", &s.inst_lprobe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-pattern-ph"), s.i18n.t("crt-probe-pattern-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_selector).grow(1.0).shrink().min_w(0.0)),
                ).child(text(s.i18n.t("crt-probe-roots-hint")).font(TextStyle { size: 10.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
            }
            "pe_version" | "file_sha256" => {
                lp_col = lp_col.child(
                    input_box("cfg-lprobe-path", &s.inst_lprobe_path, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-path-ph"), s.i18n.t("crt-probe-path-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_path).w_full(),
                );
            }
            "static" => {
                lp_col = lp_col.child(
                    input_box("cfg-lprobe-sel", &s.inst_lprobe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-value-ph"), s.i18n.t("crt-probe-value-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_selector).w_full(),
                );
            }
            "steam_acf" => {
                lp_col = lp_col.child(
                    input_box("cfg-lprobe-sel", &s.inst_lprobe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, s.i18n.t("crt-probe-appid-ph"), s.i18n.t("crt-probe-appid-ph"), 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_lprobe_selector).w_full(),
                );
            }
            _ => {}
        }

        let mut rp_chips = row().w_full().center_y().gap(5.0).flex_wrap();
        for (val, lbl_key) in super::views_target::REMOTE_PROBE_KINDS {
            let on = s.inst_rprobe_kind.eq_ignore_ascii_case(val);
            let v_str = *val;
            rp_chips = rp_chips.child(
                Button::new(s.i18n.t(lbl_key))
                    .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Outline })
                    .control_size(ControlSize::Small)
                    .on_press(move |st: &mut AppState| st.inst_rprobe_kind = v_str.to_string())
                    .build(k).key(format!("btn-cfg-rprobe-{val}")),
            );
        }
        let mut rp_col = col().w_full().gap(6.0)
            .child(text(s.i18n.t("crt-field-remote-probe")).font(k.ty.small_medium).color(c.text_muted))
            .child(rp_chips);
        if !matches!(s.inst_rprobe_kind.as_str(), "offline" | "none" | "") {
            let (target_ph, sel_ph) = super::views_target::remote_probe_placeholders(&s.i18n, &s.inst_rprobe_kind);
            rp_col = rp_col.child(
                row().w_full().gap(6.0)
                    .child(input_box("cfg-rprobe-url", &s.inst_rprobe_url, TextStyle { size: 11.0, ..type_::BODY.mono() }, target_ph.clone(), target_ph, 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_rprobe_url).grow(1.0).shrink().min_w(0.0))
                    .child(input_box("cfg-rprobe-sel", &s.inst_rprobe_selector, TextStyle { size: 11.0, ..type_::BODY.mono() }, sel_ph.clone(), sel_ph, 30.0, 9.0, lt.r_control, c.bg_deep, k, |st| &mut st.inst_rprobe_selector).grow(1.0).shrink().min_w(0.0)),
            );
            if let Some(extra) = super::views_target::remote_probe_extra_ui(
                s, k, &lt, &s.inst_rprobe_kind, &s.inst_rprobe_http,
                super::views_target::RemoteProbeUiTarget::InstanceSettings, c.bg_deep,
            ) {
                rp_col = rp_col.child(extra);
            }
        }

        let mut editor_card = col().key("inst-ver-editor-card").w_full().padding(12.0).radius(lt.r_control).gap(10.0)
            .fill(lt.inset_bg).border(1.0, c.border_muted)
            .child(lp_col)
            .child(rp_col);
        if let Some((ok, ref msg)) = s.inst_probe_test_status {
            editor_card = editor_card.child(
                row().key("inst-ver-test-status").w_full().px(10.0).py(6.0).radius(lt.r_control)
                    .fill(if ok { c.success.bg } else { c.warning.bg })
                    .border(1.0, if ok { c.success.border } else { c.warning.border })
                    .child(
                        text(msg.clone())
                            .font(TextStyle { size: 11.0, ..type_::BODY.mono() })
                            .color(if ok { c.success.fg } else { c.warning.fg })
                            .wrap().w_full(),
                    ),
            );
        }
        editor_card = editor_card.child(
            row().w_full().pt(4.0).center_y().gap(8.0).flex_wrap()
                .child(
                    Button::new(s.i18n.t("cfg-ver-test-btn"))
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.test_active_instance_version_probe())
                        .build(k).key("btn-cfg-ver-test"),
                )
                .child(spacer())
                .child(
                    Button::new(s.i18n.t("cfg-ver-reset-btn"))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.reset_active_instance_version_probe())
                        .build(k).key("btn-cfg-ver-reset"),
                )
                .child(
                    Button::new(s.i18n.t("cfg-ver-save-btn"))
                        .variant(ButtonVariant::Contrast)
                        .control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.save_active_instance_version_probe())
                        .build(k).key("btn-cfg-ver-save"),
                ),
        );
        ver_section = ver_section.child(editor_card);
    }

    root.child(Divider::horizontal().build(k))
        .child(ver_section)
        .child(Divider::horizontal().build(k))
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.t("prop-server-label")).font(k.ty.small_medium).color(c.text_muted).w(108.0))
                .child(
                    input_box(
                        "dev-server-input", &s.dev_server_input,
                        TextStyle { size: 11.5, ..type_::BODY.mono() },
                        s.i18n.t("prop-server-label"), "JP / CN / SEA / GLOBAL",
                        30.0, 8.0, lt.r_control, c.bg_deep, k,
                        |st: &mut AppState| &mut st.dev_server_input,
                    ).w(160.0),
                )
                .child(
                    Button::new(s.i18n.t("dev-srv-save")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if locked_patched { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.apply_dev_server()).build(k).key("btn-dev-save-srv"),
                )
                .child(spacer())
                .child(
                    Button::new(s.i18n.t("prop-export-recipe")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger(WorkerAction::ExportInstanceRecipe)).build(k).key("btn-prop-export-recipe"),
                ),
        )
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(format!("ID: {} · {} · {}", inst.id, cur_srv, inst.package_driver)).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_faint))
                .child(spacer())
                .child(
                    row().key("btn-cfg-delete").px(12.0).h(30.0).radius(lt.r_control).center()
                        .fill(if can_delete { c.danger.bg } else { c.layer_03 })
                        .hover_fill(if can_delete { Color::p3a(0.36, 0.11, 0.14, 1.0) } else { c.layer_03 })
                        .border(1.0, if can_delete { c.danger.border } else { c.border_muted })
                        .motion(motion::SNAPPY).press_scale(0.97).focusable(can_delete)
                        .on_press(move |st: &mut AppState| if can_delete { st.request_confirm(ConfirmAction::DeleteInstance { id: del_id.clone(), name: del_name.clone() }); })
                        .child(text(s.i18n.t("cfg-delete")).font(k.ty.small_medium).color(if can_delete { c.danger.fg } else { c.text_faint })),
                ),
        )
}

/// Tab 5 — Diagnostics split cleanly into 3 sub-tabs (`Overview` | `Packages` | `Live Log` full-height flex).
pub fn console_tab(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let passed = s.report.packs.iter().filter(|p| p.ok).count();
    let total = s.report.packs.len();

    let tabs_row = row().center_y().gap(3.0)
        .child(browser_tab("btn-diag-sub-overview", "diag-sub-pill", s.i18n.t("diag-sub-overview"), None, s.diag_subtab == DiagSubTab::Overview, 34.0, &lt, k, |st| st.diag_subtab = DiagSubTab::Overview))
        .child(browser_tab("btn-diag-sub-packages", "diag-sub-pill", s.i18n.t("diag-sub-packages"), None, s.diag_subtab == DiagSubTab::Packages, 34.0, &lt, k, |st| st.diag_subtab = DiagSubTab::Packages))
        .child(browser_tab("btn-diag-sub-log", "diag-sub-pill", s.i18n.t("diag-sub-log"), None, s.diag_subtab == DiagSubTab::Log, 34.0, &lt, k, |st| st.diag_subtab = DiagSubTab::Log));
    let tabs_rail = col().key("diag-tabs-rail").gap(0.0)
        .child(tabs_row)
        .child(el().key("diag-tabs-underline").w_full().h(1.0).fill(c.border_muted));
    let right_buttons = row().gap(6.0)
        .child(Button::new(s.i18n.t("diag-copy-report")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.copy_debug_report_to_clipboard()).build(k).key("btn-copy-debug-report"))
        .child(Button::new(s.i18n.t("int-reverify")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy || s.report.game_running || s.report.launcher_running { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.request_manual_refresh()).build(k).key("btn-reverify"));
    let sub_bar = row().w_full().center_y().gap(8.0)
        .child(tabs_rail)
        .child(spacer())
        .child(right_buttons);

    let (pane_key, body, is_scroll) = match s.diag_subtab {
        DiagSubTab::Overview => {
            let mut checks_list = col().w_full().gap(6.0)
                .child(text(s.i18n.t("ov-checks-title")).font(k.ty.text_small_medium).color(c.text_base));
            for chk in &s.report.checks {
                let (tag, col_role) = match chk.status {
                    CheckStatus::Pass => (s.i18n.t("diag-status-pass"), c.success),
                    CheckStatus::Warn => (s.i18n.t("diag-status-warn"), c.warning),
                    CheckStatus::Fail => (s.i18n.t("diag-status-fail"), c.danger),
                };
                checks_list = checks_list.child(
                    row().w_full().px(10.0).py(7.0).radius(lt.r_control).center_y().gap(10.0)
                        .fill(lt.inset_bg).border(1.0, c.border_muted)
                        .child(row().px(7.0).h(20.0).center().radius(lt.r_chip).fill(col_role.bg).child(text(tag).font(TextStyle { size: 9.5, weight: 700.0, ..k.ty.small_medium }).color(col_role.fg)))
                        .child(text(chk.title.clone()).font(k.ty.small_medium).color(c.text_base).w(180.0))
                        .child(text(chk.detail.clone()).font(k.ty.small).color(c.text_muted).grow(1.0).shrink().min_w(0.0).wrap()),
                );
            }
            ("diag-pane-overview", checks_list, true)
        }
        DiagSubTab::Packages => {
            let mut table_list = col().w_full().gap(6.0)
                .child(text(format!("{} ({passed}/{total})", s.i18n.t("int-title"))).font(k.ty.text_small_medium).color(c.text_base));
            if s.report.packs.is_empty() { table_list = table_list.child(text(s.i18n.t("int-empty")).font(k.ty.small).color(c.text_muted)); }
            for (idx, p) in s.report.packs.iter().enumerate() {
                let st = if p.ok { c.success } else { c.danger };
                table_list = table_list.child(
                    row().key(format!("pack-{idx}")).w_full().px(10.0).py(7.0).radius(lt.r_control).center_y().gap(10.0)
                        .fill(lt.inset_bg).border(1.0, c.border_muted)
                        .child(text(p.label.clone()).font(k.ty.small).color(c.text_base).w(190.0))
                        .child(text(p.file_name.clone()).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).grow(1.0).shrink().min_w(0.0).truncate())
                        .child(text(format!("{:.2} MB", p.size_bytes as f64 / 1_048_576.0)).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted))
                        .child(text(if p.ok { s.i18n.t("diag-pkg-ok") } else { s.i18n.t("diag-pkg-mismatch") }).font(k.ty.small_medium).color(st.fg)),
                );
            }
            ("diag-pane-packages", table_list, true)
        }
        DiagSubTab::Log => {
            let active_logs = s.active_logs();
            let filtered: Vec<&String> = active_logs.iter().filter(|ln| !s.console_errors_only || ln.contains("[ERR]") || ln.contains("[WARN]")).collect();
            let log_txt = if filtered.is_empty() { s.i18n.t("con-empty") } else { filtered.into_iter().cloned().collect::<Vec<_>>().join("\n") };
            let log_pane = col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0)
                .child(
                    row().w_full().center_y().gap(8.0).flex_wrap()
                        .child(text(s.i18n.tf("con-title", &[("count", &active_logs.len().to_string())])).font(k.ty.text_small_medium).color(c.text_base))
                        .child(spacer())
                        .child(Button::new(if s.console_errors_only { s.i18n.t("con-show-errors") } else { s.i18n.t("con-show-all") }).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.console_errors_only = !st.console_errors_only).build(k).key("btn-log-filter"))
                        .child(Button::new(s.i18n.t("con-export")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger(WorkerAction::ExportLogs)).build(k).key("btn-log-export"))
                        .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.clear_active_logs()).build(k).key("btn-log-clear")),
                )
                .child(
                    attach_drag_scroll(
                        col().key("console-full-scroll").w_full().grow(1.0).shrink().min_h(160.0).padding(12.0).radius(lt.r_control)
                            .fill(c.bg_deep).border(1.0, c.border_muted).scroll(ScrollSpec { stick_bottom: true }),
                        s, "console-full-scroll", DragAxis::Y,
                    )
                        .child(text(log_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).wrap().w_full()),
                );
            ("diag-pane-log", log_pane, false)
        }
    };

    let pane = if is_scroll {
        attach_drag_scroll(
            col().key(pane_key).w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }),
            s, pane_key, DragAxis::Y,
        )
            .transition(inner_tab_transition(s)).transition_motion(Curve::tween(0.15, Easing::EASE_OUT), Anim::INSTANT)
            .child(body)
    } else {
        col().key(pane_key).w_full().grow(1.0).shrink().min_h(0.0)
            .transition(inner_tab_transition(s)).transition_motion(Curve::tween(0.15, Easing::EASE_OUT), Anim::INSTANT)
            .child(body)
    };

    col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0).child(sub_bar).child(pane)
}

fn flat_path_row(label: &str, value: &str, badge: Option<El>, btn: El, k: &Kit) -> El {
    let c = &k.c;
    let mut r = row().w_full().py(4.0).center_y().gap(10.0)
        .child(text(label).font(k.ty.small_medium).color(c.text_muted).w(108.0))
        .child(text(value).font(TextStyle { size: 11.5, ..type_::BODY.mono() }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate());
    if let Some(b) = badge { r = r.child(b); }
    r.child(btn)
}

fn fmt_file_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub(super) fn inst_display_label(inst: &crate::instance::GameInstance) -> String {
    let srv = inst.effective_server();
    if srv.is_empty() || inst.display_name.contains(&format!("({srv})")) {
        inst.display_name.clone()
    } else {
        format!("{} ({srv})", inst.display_name)
    }
}

fn strip_step_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 2 {
        let rest = &trimmed[digits..];
        if let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            return after.trim_start();
        }
    }
    trimmed
}

/// Renders an action card with its own built-in animated progress backdrop and inline status readout.
fn inline_loader_card(
    sp: Option<&crate::gui::progress::SurfaceProgress>,
    _s: &AppState,
    lt: &theme::LiveTheme,
    k: &Kit,
    highlighted: bool,
    fill_row_width: bool,
    body: El,
) -> El {
    let c = &k.c;
    let border_col = crate::gui::progress::border_color(
        sp,
        if highlighted { lt.accent_border } else { c.border_muted },
        lt,
        k,
    );
    let mut card = col().radius(lt.r_control).clip_rounded(lt.r_control)
        .fill(c.bg_deep).border(1.0, border_col);
    card = if fill_row_width {
        card.grow(1.0).shrink().min_w(0.0)
    } else {
        card.w_full().min_w(0.0)
    };
    if let Some(p) = sp {
        card = card.child(crate::gui::progress::progress_bg_layer(p, lt, k));
    }
    card.child(body.padding(12.0))
}

/// Tool Workspace Tab 2 — Sidebar Stepper + Detail Stage (100% Data-Driven from `addon.json` with Per-Item Inline Loaders).
pub fn tool_workbench_tab(s: &AppState, addon: &AddonManifest, addon_idx: usize, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let is_th = s.i18n.active.starts_with("th");
    let ready = addon_service::is_addon_ready(&s.app_root, addon);
    let sel_inst = s.effective_tool_instance();
    let has_game_dir = sel_inst.as_ref().and_then(|g| g.saved_game_dir()).filter(|p| p.is_dir()).is_some();
    let avail_match = s.available_addons.iter().find(|a| a.id.eq_ignore_ascii_case(&addon.id));
    let ws_dir = sel_inst.as_ref().map(|inst| addon_service::workspace_dir(&s.app_root, inst));

    let all_actions = addon.effective_actions();
    let active_act = all_actions
        .iter()
        .find(|a| a.id == s.tool_selected_action_id)
        .or_else(|| all_actions.iter().find(|a| a.primary))
        .or_else(|| all_actions.first());

    let mut step_list = attach_drag_scroll(
        col().key("tool-pipeline-steps-scroll").w_full().grow(1.0).shrink().min_h(0.0).gap(4.0).scroll(ScrollSpec { stick_bottom: false }),
        s, "tool-pipeline-steps-scroll", DragAxis::Y,
    );

    let mut step_n = 0u8;
    for act in &all_actions {
        let is_active = active_act.is_some_and(|a| a.id == act.id);
        let sp = s.progress_for(&format!("tool-act:{}", act.id));
        let out_ok = act.output_file.as_deref().and_then(|rel| {
            let ws = ws_dir.as_ref()?;
            let p = crate::services::backup_service::safe_child_path(ws, &rel.replace('/', "\\")).ok()?;
            std::fs::metadata(&p).ok().filter(|m| m.is_file() && m.len() > 0)
        }).is_some();
        let badge = if act.id == "probe" {
            "00".to_string()
        } else {
            step_n += 1;
            format!("{:02}", act.step.unwrap_or(step_n))
        };
        let aid_sel = act.id.clone();
        let dot_col = if let Some(active_sp) = sp {
            crate::gui::progress::palette(active_sp.tone, &lt, k).edge
        } else if out_ok {
            c.success.fg
        } else {
            c.border_strong
        };
        step_list = step_list.child(
            row().key(format!("nav-tool-act-{}", act.id)).w_full().px(8.0).h(34.0).radius(lt.r_control).center_y().gap(8.0)
                .fill(if is_active { lt.accent_bg } else { Color::TRANSPARENT })
                .hover_fill(if is_active { lt.accent_bg } else { c.hover })
                .border(1.0, if is_active { lt.accent_border } else { Color::TRANSPARENT })
                .motion(motion::SNAPPY).press_scale(0.98).focusable(true)
                .on_press(move |st: &mut AppState| st.tool_selected_action_id = aid_sel.clone())
                .child(text(badge).font(TextStyle { size: 10.0, weight: 700.0, ..type_::BODY.mono() }).color(if is_active { lt.accent_fg } else { c.text_muted }))
                .child(text(strip_step_prefix(act.localized_label(is_th)).to_string()).font(k.ty.small_medium).color(if is_active { lt.accent_fg } else { c.text_base }).grow(1.0).shrink().min_w(0.0).truncate())
                .child(row().w(6.0).h(6.0).radius(3.0).fill(dot_col)),
        );
    }

    let target_name = sel_inst.as_ref().map(inst_display_label).unwrap_or_else(|| s.i18n.t("tool-no-instances"));
    let sidebar = col().key("tool-pipeline-sidebar").w(220.0).h_full().min_h(0.0).padding(12.0).gap(6.0)
        .child(
            row().w_full().px(4.0).py(4.0).center_y().gap(6.0)
                .child(text(target_name).font(k.ty.small_medium).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
                .child(
                    Button::new(s.i18n.t("tool-change-target")).variant(ButtonVariant::Ghost).control_size(ControlSize::Small)
                        .on_press(move |st: &mut AppState| st.open_tool_workspace(addon_idx, ToolTab::Target))
                        .build(k).key("btn-tool-change-target"),
                ),
        )
        .child(Divider::horizontal().build(k))
        .child(step_list);

    let mut stage = col().w_full().gap(12.0);
    let addon_sp = s.progress_for(&format!("addon:{}", addon.id));
    let addon_guard_busy = s.busy || addon_service::any_addon_or_io_busy() || addon_service::is_addon_busy(&addon.id);
    if !ready {
        let right_ctls = if let Some(p) = addon_sp {
            crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-tool-repair")
        } else if let Some(avail) = avail_match {
            let av_cl = avail.clone();
            Button::new(s.i18n.t("addon-install")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                .state(if addon_guard_busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| st.request_confirm(ConfirmAction::InstallAddon(av_cl.clone())))
                .build(k).key("btn-tool-repair")
        } else {
            row().center_y().gap(6.0).flex_wrap()
                .child(
                    Button::new(s.i18n.t("tool-addon-check-src")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::RefreshAddonSources))
                        .build(k).key("btn-tool-check-addon-src"),
                )
                .child(
                    Button::new(s.i18n.t("addon-import-zip")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                        .state(if addon_guard_busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.gate_third_party_action(PendingThirdPartyAction::ToolWorker(WorkerAction::ImportLocalAddonZip)))
                        .build(k).key("btn-tool-import-addon-zip"),
                )
        };
        stage = stage.child(
            inline_loader_card(
                addon_sp, s, &lt, k, false, false,
                row().key("tool-missing-banner").w_full().center_y().gap(10.0)
                    .child(text(s.i18n.tf("addon-missing-bin", &[("exe", &addon.exe_rel)])).font(k.ty.small_medium).color(c.warning.fg).wrap().grow(1.0).shrink().min_w(0.0))
                    .child(right_ctls),
            ),
        );
    } else if addon_sp.is_none() {
        if let Some(avail) = avail_match.filter(|av| addon_service::has_addon_update(addon, av)) {
            let av_cl = avail.clone();
            let upd_ctl = Button::new(s.i18n.t("tool-addon-upd-btn")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                .state(if addon_guard_busy { State::Disabled } else { State::Rest })
                .on_press(move |st: &mut AppState| {
                    if !addon_guard_busy && !st.busy && !addon_service::is_addon_busy(&av_cl.id) && !addon_service::any_addon_or_io_busy() {
                        st.trigger_for_tool(WorkerAction::InstallAddon(av_cl.clone()));
                    }
                })
                .build(k).key("btn-tool-inline-update-addon");
            stage = stage.child(
                inline_loader_card(
                    None, s, &lt, k, true, false,
                    row().key("tool-addon-update-bar").w_full().center_y().gap(10.0)
                        .child(
                            text(s.i18n.tf("tool-addon-upd-title", &[("name", &addon.name), ("cur", &addon.version), ("next", &avail.version)]))
                                .font(k.ty.small_medium).color(c.info.fg).wrap().grow(1.0).shrink().min_w(0.0),
                        )
                        .child(upd_ctl),
                ),
            );
        }
    }

    // Live Workspace Pipeline Status (reads cached async stats — zero blocking file I/O in view)
    if addon.is_extractor() && sel_inst.is_some() {
        let ws_st = &s.tool_ws_stats;
        let cur_tid = sel_inst.as_ref().map(|g| g.id.as_str()).unwrap_or("");
        let stats_match = !ws_st.target_id.is_empty() && ws_st.target_id.eq_ignore_ascii_case(cur_tid);
        let origin_val = if stats_match {
            ws_st.origin_count.map(|n| format!("{n}")).unwrap_or_else(|| s.i18n.t("tool-stat-missing"))
        } else {
            "...".into()
        };
        let delta_val = if stats_match {
            ws_st.delta_count.map(|n| format!("{n}")).unwrap_or_else(|| s.i18n.t("tool-stat-missing"))
        } else {
            "...".into()
        };
        let (master_val, master_col) = if stats_match && ws_st.master_present {
            let pct = if ws_st.master_total > 0 {
                (ws_st.master_translated as f64 * 100.0 / ws_st.master_total as f64).round() as usize
            } else {
                0
            };
            (format!("{}/{} ({pct}%)", ws_st.master_translated, ws_st.master_total), c.success.fg)
        } else if stats_match {
            (s.i18n.t("tool-stat-missing"), c.text_muted)
        } else {
            ("...".into(), c.text_muted)
        };
        let qa_match = s.tool_qa_report.as_ref().filter(|q| q.target_id.eq_ignore_ascii_case(cur_tid));
        let (qa_val, qa_col) = match qa_match {
            Some(q) if q.pass => (s.i18n.t("tool-stat-pass"), c.success.fg),
            Some(q) => (s.i18n.tf("tool-stat-fail", &[("count", &q.total_issues.to_string())]), c.danger.fg),
            None => (s.i18n.t("tool-stat-not-run"), c.text_muted),
        };
        let stat_tile = |key_id: &'static str, lbl: String, val: String, val_col: Color| {
            col().key(key_id).grow(1.0).shrink().min_w(110.0).px(10.0).py(7.0).radius(lt.r_control).gap(2.0)
                .fill(lt.inset_bg).border(1.0, c.border_muted)
                .child(text(lbl).font(TextStyle { size: 10.0, weight: 600.0, ..k.ty.small_medium }).color(c.text_muted).truncate())
                .child(text(val).font(TextStyle { size: 12.0, weight: 700.0, ..type_::BODY.mono() }).color(val_col).truncate())
        };
        stage = stage.child(
            row().key("tool-pipeline-status").w_full().center_y().gap(8.0).flex_wrap()
                .child(stat_tile("tool-stat-origin", s.i18n.t("tool-stat-origin"), origin_val, if stats_match && ws_st.origin_count.is_some() { c.text_base } else { c.text_muted }))
                .child(stat_tile("tool-stat-delta", s.i18n.t("tool-stat-delta"), delta_val, if stats_match && ws_st.delta_count.is_some() { c.info.fg } else { c.text_muted }))
                .child(stat_tile("tool-stat-master", s.i18n.t("tool-stat-master"), master_val, master_col))
                .child(stat_tile("tool-stat-qa", s.i18n.t("tool-stat-qa"), qa_val, qa_col))
                .child(
                    Button::new(s.i18n.t("tool-stat-refresh")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(|st: &mut AppState| st.refresh_tool_workspace_stats_async())
                        .build(k).key("btn-tool-refresh-stats"),
                ),
        );

        // One-Click Guided Workflows (Game Update Flow, Merge + QA Audit, Dry-Run, Test-Patch + Restore)
        let has_master = stats_match && ws_st.master_present;
        let has_test_bk = stats_match && ws_st.has_test_backup;
        let upd_sp = s.progress_for("tool-act:game-update-flow");
        let ma_sp = s.progress_for("tool-act:merge-audit");
        let dry_sp = s.progress_for("tool-act:dry-run");
        let tp_sp = s.progress_for("tool-act:test-patch");
        let (aid_u, aid_m, aid_d, aid_t) = (addon.id.clone(), addon.id.clone(), addon.id.clone(), addon.id.clone());

        let flow_card = |sp: Option<&crate::gui::progress::SurfaceProgress>, title: String, desc: String, btn: El| {
            let sub_txt = sp.map(|p| p.label.clone()).unwrap_or(desc);
            let sub_col = sp.map(|p| crate::gui::progress::palette(p.tone, &lt, k).fg).unwrap_or(c.text_muted);
            inline_loader_card(
                sp, s, &lt, k, false, true,
                row().w_full().center_y().gap(8.0)
                    .child(
                        col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                            .child(text(title).font(k.ty.small_medium).color(c.text_base).truncate())
                            .child(text(sub_txt).font(k.ty.small).color(sub_col).wrap().w_full()),
                    )
                    .child(btn),
            )
        };

        let btn_upd = if let Some(p) = upd_sp {
            crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-tool-flow-update")
        } else {
            Button::new(s.i18n.t("addon-run-action")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                .state(if !s.busy && ready && has_game_dir { State::Rest } else { State::Disabled })
                .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::RunGameUpdateFlow { addon_id: aid_u.clone() }))
                .build(k).key("btn-tool-flow-update")
        };
        let btn_ma = if let Some(p) = ma_sp {
            crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-tool-flow-merge-audit")
        } else {
            Button::new(s.i18n.t("addon-run-action")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                .state(if !s.busy && ready && (has_master || ws_st.delta_count.unwrap_or(0) > 0) { State::Rest } else { State::Disabled })
                .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::RunMergeAndAudit { addon_id: aid_m.clone() }))
                .build(k).key("btn-tool-flow-merge-audit")
        };
        let btn_dry = if let Some(p) = dry_sp {
            crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-tool-dry-run")
        } else {
            Button::new(s.i18n.t("addon-run-action")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                .state(if !s.busy && ready && has_game_dir && has_master { State::Rest } else { State::Disabled })
                .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::RunWorkspaceDryRun { addon_id: aid_d.clone() }))
                .build(k).key("btn-tool-dry-run")
        };
        let btn_tp = if let Some(p) = tp_sp {
            crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-tool-test-patch")
        } else {
            let mut tp_btns = row().center_y().gap(6.0).child(
                Button::new(s.i18n.t("tool-test-patch")).variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                    .state(if !s.busy && ready && has_game_dir && has_master { State::Rest } else { State::Disabled })
                    .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::RunWorkspaceTestPatch { addon_id: aid_t.clone() }))
                    .build(k).key("btn-tool-test-patch"),
            );
            if has_test_bk {
                tp_btns = tp_btns.child(
                    Button::new(s.i18n.t("tool-test-restore")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if !s.busy && has_game_dir { State::Rest } else { State::Disabled })
                        .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::RestoreWorkspaceTestPatch))
                        .build(k).key("btn-tool-test-restore"),
                );
            }
            tp_btns
        };

        stage = stage.child(
            col().key("tool-guided-workflows").w_full().gap(8.0)
                .child(text(s.i18n.t("tool-flow-title")).font(TextStyle { size: 11.0, weight: 600.0, ..k.ty.small_medium }).color(c.text_muted))
                .child(
                    row().w_full().gap(8.0)
                        .child(flow_card(upd_sp, s.i18n.t("tool-flow-update"), s.i18n.t("tool-flow-update-desc"), btn_upd))
                        .child(flow_card(ma_sp, s.i18n.t("tool-flow-merge-audit"), s.i18n.t("tool-flow-merge-audit-desc"), btn_ma)),
                )
                .child(
                    row().w_full().gap(8.0)
                        .child(flow_card(dry_sp, s.i18n.t("tool-dry-run"), s.i18n.t("tool-dry-run-desc"), btn_dry))
                        .child(flow_card(tp_sp, s.i18n.t("tool-test-patch"), s.i18n.t("tool-test-patch-desc"), btn_tp)),
                ),
        );
    }

    if let Some(act) = active_act {
        let needs_game = act.args.iter().any(|a| a.contains("{game_dir}"));
        let enabled = !s.busy && ready && sel_inst.is_some() && (!needs_game || has_game_dir);
        let (aid_p, act_id) = (addon.id.clone(), act.id.clone());
        let sp = s.progress_for(&format!("tool-act:{}", act.id));
        let out_size = act.output_file.as_deref().and_then(|rel| {
            let ws = ws_dir.as_ref()?;
            let p = crate::services::backup_service::safe_child_path(ws, &rel.replace('/', "\\")).ok()?;
            std::fs::metadata(&p).ok().filter(|m| m.is_file() && m.len() > 0).map(|m| m.len())
        });
        let right_ctl = if let Some(p) = sp {
            crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, false)
                .key(format!("btn-tool-act-{}", act.id))
        } else {
            Button::new(s.i18n.t("addon-run-action")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
                .state(if enabled { State::Rest } else { State::Disabled })
                .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::RunAddonAction { addon_id: aid_p.clone(), action_id: act_id.clone() }))
                .build(k).key(format!("btn-tool-act-{}", act.id))
        };
        let desc_txt = if let Some(p) = sp { p.label.clone() } else { act.localized_description(is_th).to_string() };
        let desc_col = if let Some(p) = sp { crate::gui::progress::palette(p.tone, &lt, k).fg } else { c.text_muted };
        let mut detail_body = col().w_full().gap(10.0)
            .child(
                row().w_full().center_y().gap(10.0)
                    .child(text(strip_step_prefix(act.localized_label(is_th)).to_string()).font(TextStyle { size: 16.0, weight: 700.0, ..type_::TITLE }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate())
                    .child(right_ctl),
            )
            .child(text(desc_txt).font(k.ty.text_small).color(desc_col).wrap().w_full());
        if let Some(rel) = act.output_file.as_deref() {
            let st_txt = match out_size {
                Some(b) => format!("{rel} ({})", fmt_file_bytes(b)),
                None => format!("{rel} · {}", s.i18n.t("tool-stat-missing")),
            };
            detail_body = detail_body.child(
                text(st_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(if out_size.is_some() { c.success.fg } else { c.text_muted }).truncate(),
            );
        }
        stage = stage.child(inline_loader_card(sp, s, &lt, k, true, false, detail_body));
    }

    // Generic Declarative Inputs Card (driven by addon.json `inputs`, wraps cleanly on narrow viewports)
    if !addon.inputs.is_empty() {
        let mut inputs_row = row().key("tool-addon-inputs").w_full().padding(12.0).radius(lt.r_control).center_y().gap(14.0).flex_wrap()
            .fill(lt.inset_bg).border(1.0, c.border_muted);
        for inp in &addon.inputs {
            let lbl = inp.localized_label(is_th).to_string();
            let id_cl = inp.id.clone();
            let cur_val = s.tool_input_values.get(&inp.id).cloned().unwrap_or_else(|| inp.default.clone());
            let ctrl: El = match inp.kind.as_str() {
                "select" if !inp.options.is_empty() => {
                    let mut opts = row().center_y().gap(4.0).flex_wrap();
                    for opt in &inp.options {
                        let active = cur_val.eq_ignore_ascii_case(opt);
                        let (oid, oval) = (id_cl.clone(), opt.clone());
                        opts = opts.child(
                            row().px(8.0).h(26.0).radius(lt.r_chip).center()
                                .fill(if active { lt.accent_bg } else { c.layer_02 })
                                .hover_fill(if active { lt.accent_bg } else { c.hover })
                                .border(1.0, if active { lt.accent_border } else { c.border_muted })
                                .motion(motion::SNAPPY).press_scale(0.97).focusable(!s.busy)
                                .on_press(move |st: &mut AppState| if !st.busy { st.set_tool_input_value(&oid, oval.clone()); })
                                .child(text(opt.clone()).font(k.ty.small_medium).color(if active { lt.accent_fg } else { c.text_base })),
                        );
                    }
                    opts
                }
                "toggle" => {
                    let on = matches!(cur_val.to_ascii_lowercase().as_str(), "true" | "1" | "on" | "yes");
                    let oid = id_cl.clone();
                    Switch::new(on)
                        .label(lbl.clone())
                        .hide_label()
                        .control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_toggle(move |st: &mut AppState| {
                            if !st.busy {
                                st.set_tool_input_value(&oid, if on { "false".into() } else { "true".into() });
                            }
                        })
                        .build(k)
                        .key(format!("tool-inp-toggle-{}", inp.id))
                }
                _ => {
                    if let Some(ed) = s.tool_input_edits.get(&inp.id) {
                        let ph = inp.placeholder.as_deref().unwrap_or(&inp.default);
                        let oid = id_cl.clone();
                        input_box(
                            format!("tool-inp-{}", inp.id), ed,
                            TextStyle { size: 11.5, ..type_::BODY.mono() },
                            lbl.clone(), ph, 28.0, 8.0, lt.r_chip, c.layer_02, k,
                            move |st: &mut AppState| st.tool_input_edits.entry(oid.clone()).or_insert_with(|| rune::TextEdit::new("")),
                        ).w(150.0)
                    } else {
                        text(cur_val).font(TextStyle { size: 11.5, ..type_::BODY.mono() }).color(c.text_muted)
                    }
                }
            };
            inputs_row = inputs_row.child(
                col().gap(3.0)
                    .child(text(lbl).font(TextStyle { size: 10.5, weight: 600.0, ..k.ty.small_medium }).color(c.text_muted))
                    .child(ctrl),
            );
        }
        stage = stage.child(inputs_row);
    }

    // CP-7 Mini Inline QA Fixer & Parsed QA Audit Issue List (up to 50 flagged entries)
    let cur_tid_qa = sel_inst.as_ref().map(|g| g.id.as_str()).unwrap_or("");
    if let Some(qa) = s.tool_qa_report.as_ref().filter(|q| q.target_id.is_empty() || q.target_id.eq_ignore_ascii_case(cur_tid_qa)) {
        let qa_sp = s.progress_for("tool-act:qa-audit");
        let pending_cnt = s.collect_pending_qa_edits().len();
        let (aid_s, aid_sr, aid_ra) = (addon.id.clone(), addon.id.clone(), addon.id.clone());
        let badge_role = if qa.pass { c.success } else { c.danger };
        let badge_txt = if qa.pass {
            s.i18n.t("tool-stat-pass")
        } else {
            s.i18n.tf("tool-stat-fail", &[("count", &qa.total_issues.to_string())])
        };

        let mut qa_hdr_btns = row().center_y().gap(6.0).flex_wrap()
            .child(
                Button::new(s.i18n.t("tool-qa-copy")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .on_press(|st: &mut AppState| st.copy_qa_issues_to_clipboard())
                    .build(k).key("btn-tool-qa-copy"),
            );
        if pending_cnt > 0 {
            qa_hdr_btns = qa_hdr_btns
                .child(
                    Button::new(s.i18n.tf("tool-qa-save", &[("count", &pending_cnt.to_string())]))
                        .variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if s.busy { State::Disabled } else { State::Rest })
                        .on_press(move |st: &mut AppState| st.submit_inline_qa_fixes(aid_s.clone(), false))
                        .build(k).key("btn-tool-qa-save"),
                )
                .child(
                    Button::new(s.i18n.t("tool-qa-save-reaudit"))
                        .variant(ButtonVariant::Contrast).control_size(ControlSize::Small)
                        .state(if s.busy || !ready { State::Disabled } else { State::Rest })
                        .on_press(move |st: &mut AppState| st.submit_inline_qa_fixes(aid_sr.clone(), true))
                        .build(k).key("btn-tool-qa-save-reaudit"),
                );
        } else {
            qa_hdr_btns = qa_hdr_btns.child(
                Button::new(s.i18n.t("tool-qa-reaudit")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                    .state(if s.busy || !ready { State::Disabled } else { State::Rest })
                    .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::RunQaAudit { addon_id: aid_ra.clone() }))
                    .build(k).key("btn-tool-qa-reaudit"),
            );
        }

        let mut qa_body = col().key("tool-qa-panel").w_full().gap(8.0)
            .child(
                row().w_full().center_y().gap(8.0).flex_wrap()
                    .child(row().px(7.0).h(20.0).radius(lt.r_chip).center().fill(badge_role.bg).border(1.0, badge_role.border)
                        .child(text(badge_txt).font(TextStyle { size: 10.0, weight: 700.0, ..k.ty.small_medium }).color(badge_role.fg)))
                    .child(text(s.i18n.t("tool-qa-title")).font(k.ty.text_small_medium).color(c.text_base))
                    .child(spacer())
                    .child(qa_hdr_btns),
            )
            .child(text(qa.summary.clone()).key("tool-qa-summary").font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).wrap().w_full());

        if qa.issues.is_empty() && qa.pass {
            qa_body = qa_body.child(
                row().key("tool-qa-clean").w_full().px(10.0).py(8.0).radius(lt.r_control).fill(c.success.bg).border(1.0, c.success.border)
                    .child(text(s.i18n.t("tool-qa-clean")).font(k.ty.small_medium).color(c.success.fg)),
            );
        } else {
            let ph_txt = s.i18n.t("tool-qa-target-ph");
            let src_lbl = s.i18n.t("tool-qa-source");
            for (idx, iss) in qa.issues.iter().take(50).enumerate() {
                let mut item = col().key(format!("tool-qa-issue-{idx}")).w_full().px(10.0).py(8.0).radius(lt.r_control).gap(5.0)
                    .fill(lt.inset_bg).border(1.0, c.border_muted)
                    .child(
                        row().w_full().center_y().gap(6.0).flex_wrap()
                            .child(row().px(6.0).h(18.0).radius(lt.r_chip).center().fill(c.warning.bg).border(1.0, c.warning.border)
                                .child(text(iss.kind.clone()).font(TextStyle { size: 9.5, weight: 700.0, ..type_::BODY.mono() }).color(c.warning.fg)))
                            .child(text(if iss.key.is_empty() { iss.raw.clone() } else { iss.key.clone() }).font(TextStyle { size: 11.0, weight: 600.0, ..type_::BODY.mono() }).color(c.text_base).grow(1.0).shrink().min_w(0.0).truncate()),
                    );
                if !iss.detail.is_empty() {
                    item = item.child(text(iss.detail.clone()).font(k.ty.small).color(c.text_muted).wrap().w_full());
                }
                if !iss.source.is_empty() {
                    item = item.child(text(format!("{src_lbl}: {}", iss.source)).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_faint).wrap().w_full());
                }
                if !iss.key.is_empty() {
                    if let Some(ed) = s.tool_qa_edits.get(&iss.key) {
                        let k_cl = iss.key.clone();
                        item = item.child(
                            input_box(
                                format!("tool-qa-edit-{idx}"), ed,
                                TextStyle { size: 11.5, ..type_::BODY.mono() },
                                iss.key.clone(), &ph_txt, 28.0, 8.0, lt.r_chip, c.bg_deep, k,
                                move |st: &mut AppState| st.tool_qa_edits.entry(k_cl.clone()).or_insert_with(|| rune::TextEdit::new("")),
                            ).w_full(),
                        );
                    }
                }
                qa_body = qa_body.child(item);
            }
        }
        stage = stage.child(inline_loader_card(qa_sp, s, &lt, k, !qa.pass, false, qa_body));
    }

    row().w_full().grow(1.0).shrink().min_h(0.0).gap(0.0)
        .child(sidebar)
        .child(el().w(1.0).h_full().fill(c.border_muted))
        .child(
            attach_drag_scroll(
                col().key("tool-stage-scroll").grow(1.0).shrink().min_w(0.0).h_full().min_h(0.0).padding(20.0).scroll(ScrollSpec { stick_bottom: false }),
                s, "tool-stage-scroll", DragAxis::Y,
            )
                .child(stage),
        )
}

/// Tool Workspace Tab 3 — Build `.imugi.zip` & Publish Online Pack Source with Inline Loaders.
pub fn tool_publish_tab(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let lt = theme::from_appearance(&s.settings.appearance);
    let sel_inst = s.effective_tool_instance();
    let can_pack = !s.busy && sel_inst.is_some();
    let (target_name, master_status, master_ok) = if let Some(ref inst) = sel_inst {
        let (_, master_p) = crate::gui::worker::resolve_workspace_master_path(&s.app_root, inst);
        let sz = std::fs::metadata(&master_p)
            .ok()
            .filter(|m| m.is_file() && m.len() > 0)
            .map(|m| m.len());
        let st = match sz {
            Some(b) => s.i18n.tf("tool-pub-master-ready", &[("size", &fmt_file_bytes(b))]),
            None => s.i18n.t("tool-pub-master-missing"),
        };
        (inst_display_label(inst), st, sz.is_some())
    } else {
        (s.i18n.t("tool-no-instances"), s.i18n.t("tool-pub-master-missing"), false)
    };

    let active_addon = match s.route {
        Route::ToolWorkspace { addon_idx, .. } => s.installed_addons.get(addon_idx),
        _ => None,
    };
    let has_game_dir = sel_inst.as_ref().and_then(|g| g.saved_game_dir()).filter(|p| p.is_dir()).is_some();
    let addon_ready = active_addon.is_some_and(|a| addon_service::is_addon_ready(&s.app_root, a));
    let can_overlay = can_pack && master_ok && has_game_dir && addon_ready;

    let build_sp = s.progress_for("tool-act:build-mod-pack");
    let overlay_sp = s.progress_for("tool-act:build-overlay-pack");
    let pub_sp = s.progress_for("tool-act:publish-source");

    let build_ctl = if let Some(p) = build_sp {
        crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-cfg-build-pack")
    } else {
        Button::new(s.i18n.t("cfg-build-pack")).variant(ButtonVariant::Contrast).control_size(ControlSize::Regular)
            .state(if can_pack { State::Rest } else { State::Disabled })
            .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::BuildModPackage)).build(k).key("btn-cfg-build-pack")
    };
    let overlay_addon_id = active_addon.map(|a| a.id.clone()).unwrap_or_default();
    let overlay_ctl = if let Some(p) = overlay_sp {
        crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-cfg-build-overlay-pack")
    } else {
        Button::new(s.i18n.t("cfg-build-overlay-pack")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
            .state(if can_overlay { State::Rest } else { State::Disabled })
            .on_press(move |st: &mut AppState| st.trigger_for_tool(WorkerAction::BuildStandaloneOverlayPack { addon_id: overlay_addon_id.clone() }))
            .build(k).key("btn-cfg-build-overlay-pack")
    };
    let pub_ctl = if let Some(p) = pub_sp {
        crate::gui::progress::status_readout(p, &s.icons, &s.i18n, &lt, k, true).key("btn-cfg-publish-source")
    } else {
        Button::new(s.i18n.t("cfg-publish-source")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular)
            .state(if can_pack { State::Rest } else { State::Disabled })
            .on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::PublishPackageSource)).build(k).key("btn-cfg-publish-source")
    };

    col().w_full().gap(10.0)
        .child(
            row().w_full().padding(12.0).radius(lt.r_control).center_y().gap(10.0)
                .fill(c.bg_deep).border(1.0, if master_ok { c.success.border } else { c.border_strong })
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(format!("{}: {}", s.i18n.t("tool-pub-target-label"), target_name)).font(k.ty.text_small_medium).color(c.text_base).truncate())
                        .child(text(master_status).font(k.ty.small).color(if master_ok { c.success.fg } else { c.warning.fg }).truncate()),
                )
                .child(
                    Button::new(s.i18n.t("tool-open-workspace")).variant(ButtonVariant::Outline).control_size(ControlSize::Small)
                        .state(if sel_inst.is_some() { State::Rest } else { State::Disabled })
                        .on_press(|st: &mut AppState| st.open_tool_instance_folder())
                        .build(k).key("btn-pub-open-dir"),
                ),
        )
        .child(inline_loader_card(
            build_sp, s, &lt, k, true, false,
            row().w_full().center_y().gap(12.0)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("dev-pack-zip-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(if let Some(p) = build_sp { p.label.clone() } else { s.i18n.t("dev-pack-zip-desc") }).font(k.ty.small).color(if let Some(p) = build_sp { crate::gui::progress::palette(p.tone, &lt, k).fg } else { c.text_muted }).wrap().w_full()),
                )
                .child(build_ctl),
        ))
        .child(inline_loader_card(
            overlay_sp, s, &lt, k, false, false,
            row().w_full().center_y().gap(12.0)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("dev-overlay-zip-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(if let Some(p) = overlay_sp { p.label.clone() } else { s.i18n.t("dev-overlay-zip-desc") }).font(k.ty.small).color(if let Some(p) = overlay_sp { crate::gui::progress::palette(p.tone, &lt, k).fg } else { c.text_muted }).wrap().w_full()),
                )
                .child(overlay_ctl),
        ))
        .child(inline_loader_card(
            pub_sp, s, &lt, k, false, false,
            row().w_full().center_y().gap(12.0)
                .child(
                    col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                        .child(text(s.i18n.t("dev-pack-src-title")).font(k.ty.text_small_medium).color(c.text_base))
                        .child(text(if let Some(p) = pub_sp { p.label.clone() } else { s.i18n.t("dev-pack-src-desc") }).font(k.ty.small).color(if let Some(p) = pub_sp { crate::gui::progress::palette(p.tone, &lt, k).fg } else { c.text_muted }).wrap().w_full()),
                )
                .child(pub_ctl),
        ))
}

/// Tool Workspace Tab 3 — Full-Height Execution Console for Add-on Output (strictly isolated per add-on).
pub fn tool_log_tab(s: &AppState, k: &Kit) -> El {
    let c = &k.c;
    let active_logs = s.active_logs();
    let filtered: Vec<&String> = active_logs.iter().filter(|ln| !s.console_errors_only || ln.contains("[ERR]") || ln.contains("[WARN]")).collect();
    let log_txt = if filtered.is_empty() { s.i18n.t("con-empty") } else { filtered.into_iter().cloned().collect::<Vec<_>>().join("\n") };
    col().w_full().grow(1.0).shrink().min_h(0.0).gap(12.0)
        .child(
            row().w_full().center_y().gap(8.0)
                .child(text(s.i18n.tf("con-title", &[("count", &active_logs.len().to_string())])).font(k.ty.text_small_medium).color(c.text_base))
                .child(spacer())
                .child(Button::new(if s.console_errors_only { s.i18n.t("con-show-errors") } else { s.i18n.t("con-show-all") }).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.console_errors_only = !st.console_errors_only).build(k).key("btn-tool-log-filter"))
                .child(Button::new(s.i18n.t("con-export")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).state(if s.busy { State::Disabled } else { State::Rest }).on_press(|st: &mut AppState| st.trigger_for_tool(WorkerAction::ExportLogs)).build(k).key("btn-tool-log-export"))
                .child(Button::new(s.i18n.t("con-clear")).variant(ButtonVariant::Outline).control_size(ControlSize::Regular).on_press(|st: &mut AppState| st.clear_active_logs()).build(k).key("btn-tool-log-clear")),
        )
        .child(
            attach_drag_scroll(
                col().key("tool-console-scroll").w_full().grow(1.0).shrink().min_h(160.0).padding(12.0).radius(theme::from_appearance(&s.settings.appearance).r_control)
                    .fill(c.bg_deep).border(1.0, c.border_muted).scroll(ScrollSpec { stick_bottom: true }),
                s, "tool-console-scroll", DragAxis::Y,
            )
                .child(text(log_txt).font(TextStyle { size: 11.0, ..type_::BODY.mono() }).color(c.text_muted).wrap().w_full()),
        )
}
