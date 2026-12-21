use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc};
use std::thread;
use std::time::Duration;

use eframe::egui::{
    self, Color32, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText,
    Stroke, ViewportCommand, WidgetInfo, WidgetType,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::tray::{SystemTray, TrayAction};
use crate::types::{
    DiscordConnectionState, SpotifyConnectionState, StatusSnapshot, TwitchConnectionState,
    UiCommand, UiTheme, WorkerEvent,
};
use crate::ui::a11y::{accessible_button, pill_badge, primary_button, status_dot_row};
use crate::ui::icons::{
    paint_nav_icon, paint_sidebar_toggle_icon, NavIcon, DISCORD_BLURPLE, TWITCH_PURPLE,
};
use crate::ui::state::{AppView, UiState};
use crate::ui::theme::{apply_theme_and_zoom, compact_card_frame, muted_caption, AppPalette};
use crate::ui::views;

/// Root `eframe::App` shell running strictly on the main OS thread.
///
/// Communicates with the background Tokio worker exclusively via non-blocking channels.
pub struct CommunityPlaylistApp {
    state: UiState,
    cmd_tx: mpsc::Sender<UiCommand>,
    event_rx: std_mpsc::Receiver<WorkerEvent>,
    status_rx: watch::Receiver<StatusSnapshot>,
    cancel: CancellationToken,
    force_quit: Arc<AtomicBool>,
    wm_close_posted: Arc<AtomicBool>,
    on_exit_done: Arc<AtomicBool>,
    ui_thread_id: u32,
    tray: Option<SystemTray>,
    tray_action_rx: Option<std_mpsc::Receiver<TrayAction>>,
}

impl CommunityPlaylistApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cmd_tx: mpsc::Sender<UiCommand>,
        event_rx: std_mpsc::Receiver<WorkerEvent>,
        status_rx: watch::Receiver<StatusSnapshot>,
        cancel: CancellationToken,
        force_quit: Arc<AtomicBool>,
        tray: Option<SystemTray>,
    ) -> Self {
        let state = UiState::default();
        apply_theme_and_zoom(&cc.egui_ctx, state.settings.ui_theme, 100);

        let _ = cmd_tx.try_send(UiCommand::LoadBootstrap);

        let ui_thread_id = win_native::current_thread_id();
        let wm_close_posted = Arc::new(AtomicBool::new(false));
        let on_exit_done = Arc::new(AtomicBool::new(false));

        // Single dedicated tray watcher thread polls `MenuEvent` / `TrayIconEvent`
        // even when the main window is hidden (`Visible(false)`).
        // On Tray -> Quit it routes through the exact same force-quit state, wakes a
        // hidden Win32 HWND without stealing focus (`SW_SHOWNOACTIVATE` + `RedrawWindow`),
        // and posts a native `WM_CLOSE` so `eframe` exits identically to clicking window X.
        let tray_action_rx = tray.as_ref().map(|t| {
            let (tx, rx) = std_mpsc::channel();
            let ids = t.menu_ids();
            let ctx = cc.egui_ctx.clone();
            let cmd_tx_watch = cmd_tx.clone();
            let cancel_watch = cancel.clone();
            let force_quit_watch = force_quit.clone();
            let wm_close_watch = wm_close_posted.clone();
            let on_exit_watch = on_exit_done.clone();

            let _ = thread::Builder::new()
                .name("cpm-tray-watch".to_string())
                .spawn(move || {
                    while !force_quit_watch.load(Ordering::SeqCst) && !cancel_watch.is_cancelled()
                    {
                        if let Some(action) = ids.try_poll() {
                            match action {
                                TrayAction::Quit => {
                                    tracing::info!("tray Quit clicked; initiating force exit");
                                    initiate_force_quit(
                                        &force_quit_watch,
                                        &wm_close_watch,
                                        &cmd_tx_watch,
                                        &cancel_watch,
                                        &ctx,
                                        ui_thread_id,
                                    );
                                    let _ = tx.send(TrayAction::Quit);

                                    // Wait briefly for `eframe::App::on_exit` to finish cleanly.
                                    // If Windows still stalls a hidden GL window event loop after 2s,
                                    // exit cleanly instead of leaving a ghost process in Task Manager.
                                    let deadline = std::time::Instant::now()
                                        + Duration::from_millis(2000);
                                    while std::time::Instant::now() < deadline {
                                        if on_exit_watch.load(Ordering::SeqCst) {
                                            return;
                                        }
                                        thread::sleep(Duration::from_millis(50));
                                    }
                                    if !on_exit_watch.load(Ordering::SeqCst) {
                                        tracing::warn!(
                                            "eframe event loop did not exit within 2s after tray Quit; forcing process exit"
                                        );
                                        std::process::exit(0);
                                    }
                                    return;
                                }
                                TrayAction::ShowWindow | TrayAction::OpenApprovals => {
                                    let _ = tx.send(action);
                                    win_native::restore_main_window(ui_thread_id);
                                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                                    ctx.request_repaint();
                                }
                                other => {
                                    let _ = tx.send(other);
                                    ctx.request_repaint();
                                }
                            }
                        } else {
                            thread::sleep(Duration::from_millis(60));
                        }
                    }
                });
            rx
        });

        Self {
            state,
            cmd_tx,
            event_rx,
            status_rx,
            cancel,
            force_quit,
            wm_close_posted,
            on_exit_done,
            ui_thread_id,
            tray,
            tray_action_rx,
        }
    }

    fn send_cmd(&self, cmd: UiCommand) {
        let _ = self.cmd_tx.try_send(cmd);
    }

    fn drain_worker_events(&mut self) {
        if self.status_rx.has_changed().unwrap_or(false) {
            self.state.status = self.status_rx.borrow_and_update().clone();
        }

        while let Ok(evt) = self.event_rx.try_recv() {
            match evt {
                WorkerEvent::BootstrapLoaded(Ok(boot)) => {
                    let boot = *boot;
                    self.state.settings = boot.settings;
                    self.state.routing_rules = boot.routing_rules;
                    self.state.playlists = boot.playlists;
                    self.state.pending_approvals = boot.pending_approvals;
                    self.state.history_rows = boot.history;
                    self.state.history_total = boot.history_total;
                    self.state.sync_states = boot.sync_states;
                    self.state.db_path = boot.db_path;
                    self.state.data_dir = boot.data_dir;
                    self.state.setup_needed = boot.setup_needed;
                    self.state.settings_dirty = false;

                    if !self.state.bootstrap_loaded && boot.setup_needed {
                        self.state.active_view = AppView::SetupWizard;
                    }
                    self.state.bootstrap_loaded = true;
                }
                WorkerEvent::BootstrapLoaded(Err(err)) => {
                    self.state
                        .push_toast("error", format!("Failed to load database: {err}"));
                }
                WorkerEvent::StatusChanged(snap) => {
                    self.state.status = snap;
                }
                WorkerEvent::SettingsSaved(Ok(saved)) => {
                    let edited_while_saving = self.state.settings_dirty_since.is_some();
                    self.state.auto_save_in_flight = false;
                    if !edited_while_saving {
                        self.state.settings = *saved;
                        self.state.settings_dirty = false;
                        self.state.settings_dirty_since = None;
                        self.state.last_auto_save_msg = Some("Saved ✓".to_string());
                    } else {
                        // Keep the user's newer edits and let the next debounce cycle save them.
                        self.state.settings_dirty = true;
                    }
                }
                WorkerEvent::SettingsSaved(Err(err)) => {
                    self.state.auto_save_in_flight = false;
                    self.state.last_auto_save_msg = None;
                    self.state
                        .push_toast("error", format!("Save failed: {err}"));
                }
                WorkerEvent::SpotifyTestResult(res) => {
                    self.state.spotify_test_status = Some(res);
                }
                WorkerEvent::DiscordTestResult(res) => {
                    self.state.discord_test_status = Some(res);
                }
                WorkerEvent::TwitchTestResult(res) => {
                    self.state.twitch_test_status = Some(res);
                }
                WorkerEvent::TwitchLoginCode {
                    user_code,
                    verification_uri,
                } => {
                    self.state.twitch_login_starting = false;
                    self.state.twitch_login_error = None;
                    self.state.twitch_login_pending = Some((user_code, verification_uri));
                }
                WorkerEvent::TwitchLoginFinished(res) => {
                    self.state.twitch_login_starting = false;
                    self.state.twitch_login_pending = None;
                    match res {
                        Ok(channel_login) => {
                            self.state.twitch_login_error = None;
                            self.state.push_toast(
                                "info",
                                format!("Signed in as Broadcaster #{channel_login}."),
                            );
                            self.send_cmd(UiCommand::LoadBootstrap);
                            self.send_cmd(UiCommand::ReloadConfig);
                        }
                        Err(err) => {
                            self.state.twitch_login_error = Some(err.clone());
                            self.state.push_toast("warn", err);
                        }
                    }
                }
                WorkerEvent::TwitchBotLoginCode { verification_uri } => {
                    self.state.twitch_bot_login_starting = false;
                    self.state.twitch_bot_login_error = None;
                    self.state.twitch_bot_login_pending = Some(verification_uri);
                }
                WorkerEvent::TwitchBotLoginFinished(res) => {
                    self.state.twitch_bot_login_starting = false;
                    self.state.twitch_bot_login_pending = None;
                    match res {
                        Ok(bot_login) => {
                            self.state.twitch_bot_login_error = None;
                            self.state.push_toast(
                                "info",
                                format!("Signed in as Bot #{bot_login}."),
                            );
                            self.send_cmd(UiCommand::LoadBootstrap);
                            self.send_cmd(UiCommand::ReloadConfig);
                        }
                        Err(err) => {
                            self.state.twitch_bot_login_error = Some(err.clone());
                            self.state.push_toast("warn", err);
                        }
                    }
                }
                WorkerEvent::TwitchRewardsLoaded(res) => {
                    self.state.twitch_rewards_loading = false;
                    match res {
                        Ok(list) => {
                            let count = list.len();
                            self.state.twitch_rewards_error = None;
                            self.state.twitch_rewards = list;
                            if self.state.active_view == AppView::TwitchMapping
                                || (self.state.active_view == AppView::Settings
                                    && self.state.settings_tab
                                        == crate::ui::state::SettingsTab::Twitch)
                            {
                                self.state.push_toast(
                                    "info",
                                    format!("Loaded {count} Twitch Channel Points reward(s)."),
                                );
                            }
                        }
                        Err(err) => {
                            self.state.twitch_rewards_error = Some(err);
                        }
                    }
                }
                WorkerEvent::UpdateCheckResult(res) => {
                    if let Ok(Some(ref upd)) = res {
                        self.state.status.available_update = Some(upd.clone());
                        if self.state.dismissed_update_version.as_deref()
                            != Some(upd.version.as_str())
                        {
                            self.state.push_toast(
                                "info",
                                format!("SpottyPlaylist v{} is available.", upd.version),
                            );
                        }
                    }
                    self.state.update_check_status = Some(res);
                }
                WorkerEvent::UpdateInstallReady(res) => {
                    self.state.update_downloading = false;
                    match res {
                        Ok(msg) => {
                            self.state.push_toast("info", msg);
                            // A hidden viewport can stop processing Close before main
                            // reaches its worker timeout. Bound the entire update exit.
                            let _ = thread::Builder::new()
                                .name("update-exit-watchdog".into())
                                .spawn(|| {
                                    thread::sleep(Duration::from_secs(8));
                                    tracing::warn!("update shutdown timed out");
                                    std::process::exit(0);
                                });
                            self.state.quitting = true;
                        }
                        Err(err) => {
                            self.state
                                .push_toast("error", format!("Update failed: {err}"));
                        }
                    }
                }
                WorkerEvent::PlaylistsLoaded(list) => {
                    self.state.playlists = list;
                }
                WorkerEvent::PlaylistsRefreshed(Ok(count)) => {
                    self.state
                        .push_toast("info", format!("Loaded {count} Spotify playlist(s)."));
                }
                WorkerEvent::PlaylistsRefreshed(Err(err)) => {
                    self.state
                        .push_toast("error", format!("Playlist refresh failed: {err}"));
                }
                WorkerEvent::PlaylistCreated(Ok(pl)) => {
                    self.state.routing_draft.target_playlist_id = pl.playlist_id.clone();
                    self.state.routing_draft.target_playlist_name = pl.name.clone();
                    self.state
                        .push_toast("info", format!("Created playlist '{}'.", pl.name));
                }
                WorkerEvent::PlaylistCreated(Err(err)) => {
                    self.state
                        .push_toast("error", format!("Could not create playlist: {err}"));
                }
                WorkerEvent::PlaylistItemsSynced {
                    playlist_id,
                    result,
                } => match result {
                    Ok(n) => self.state.push_toast(
                        "info",
                        format!("Synced {n} track(s) into dedup cache for {playlist_id}."),
                    ),
                    Err(err) => self
                        .state
                        .push_toast("error", format!("Item cache sync failed: {err}")),
                },
                WorkerEvent::RoutingRulesUpdated(Ok(list)) => {
                    self.state.routing_rules = list;
                }
                WorkerEvent::RoutingRulesUpdated(Err(err)) => {
                    self.state
                        .push_toast("error", format!("Routing refresh failed: {err}"));
                }
                WorkerEvent::ApprovalsLoaded(list) => {
                    self.state.pending_approvals = list;
                }
                WorkerEvent::HistoryLoaded { rows, total } => {
                    self.state.history_rows = rows;
                    self.state.history_total = total;
                }
                WorkerEvent::HistoryRecorded { .. } => {
                    self.send_cmd(UiCommand::QueryHistory {
                        filter: self.state.history_filter.clone(),
                        limit: 200,
                        offset: (self.state.history_page as i64) * 200,
                    });
                }
                WorkerEvent::ApprovalEnqueued { .. } => {
                    self.send_cmd(UiCommand::RefreshApprovals);
                    self.state
                        .push_toast("warn", "New duplicate track awaiting approval.");
                }
                WorkerEvent::ApprovalResolved {
                    approval_id,
                    approved,
                    resolved_by,
                } => {
                    self.state
                        .pending_approvals
                        .retain(|a| a.approval_id != approval_id);
                    let verb = if approved { "Approved" } else { "Rejected" };
                    self.state.push_toast(
                        "info",
                        format!("{verb} approval #{approval_id} via {resolved_by}."),
                    );
                    self.send_cmd(UiCommand::QueryHistory {
                        filter: self.state.history_filter.clone(),
                        limit: 200,
                        offset: (self.state.history_page as i64) * 200,
                    });
                }
                WorkerEvent::CatchUpCompleted {
                    channels_checked,
                    messages_processed,
                    errors,
                } => {
                    let level = if errors == 0 { "info" } else { "warn" };
                    self.state.push_toast(
                        level,
                        format!(
                            "Catch-up finished: {channels_checked} channel(s), {messages_processed} msg(s), {errors} error(s)."
                        ),
                    );
                    self.send_cmd(UiCommand::RefreshApprovals);
                }
                WorkerEvent::ExportCompleted { kind, path, result } => match result {
                    Ok(n) => self.state.push_toast(
                        "info",
                        format!("Exported {kind} ({n} record(s)) to {path}."),
                    ),
                    Err(err) => self
                        .state
                        .push_toast("error", format!("{kind} export failed: {err}")),
                },
                WorkerEvent::BackupImported(Ok(msg)) => {
                    self.state.push_toast("info", msg);
                }
                WorkerEvent::BackupImported(Err(err)) => {
                    self.state
                        .push_toast("error", format!("Backup import failed: {err}"));
                }
                WorkerEvent::Notification { level, message } => {
                    self.state.push_toast(level, message);
                }
            }
        }
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        if let Some(tray) = self.tray.as_mut() {
            tray.update_status(
                self.state.status.paused,
                self.state.pending_approvals.len() as u64,
            );
        }

        let mut actions = Vec::new();
        if let Some(rx) = self.tray_action_rx.as_ref() {
            while let Ok(act) = rx.try_recv() {
                actions.push(act);
            }
        }

        for act in actions {
            match act {
                TrayAction::ShowWindow => {
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                TrayAction::OpenApprovals => {
                    self.state.active_view = AppView::ApprovalQueue;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                TrayAction::TogglePause => {
                    let next = !self.state.status.paused;
                    self.state.settings.app_paused = next;
                    self.send_cmd(UiCommand::SetPaused(next));
                }
                TrayAction::RunCatchUp => {
                    self.send_cmd(UiCommand::RunCatchUpNow);
                }
                TrayAction::Quit => {
                    self.trigger_quit(ctx);
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1)))
        {
            self.state.active_view = AppView::ApprovalQueue;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2)))
        {
            self.state.active_view = AppView::HistoryLog;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Num3)))
        {
            self.state.active_view = AppView::RoutingRules;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Num4)))
        {
            self.state.active_view = AppView::Settings;
        }
        if ctx.input_mut(|i| {
            i.consume_shortcut(&KeyboardShortcut::new(
                Modifiers::COMMAND | Modifiers::SHIFT,
                Key::R,
            ))
        }) {
            self.send_cmd(UiCommand::RunCatchUpNow);
        }
    }

    fn trigger_quit(&mut self, ctx: &egui::Context) {
        self.state.quitting = true;
        if let Some(mut tray) = self.tray.take() {
            tray.dispose();
        }
        initiate_force_quit(
            &self.force_quit,
            &self.wm_close_posted,
            &self.cmd_tx,
            &self.cancel,
            ctx,
            self.ui_thread_id,
        );
    }

    fn render_sidebar(&mut self, ctx: &egui::Context, palette: &AppPalette) {
        let collapsed = self.state.sidebar_collapsed;
        let width = if collapsed { 60.0_f32 } else { 222.0_f32 };
        let h_margin = if collapsed { 8 } else { 14 };
        let sidebar_frame = Frame::NONE
            .fill(palette.sidebar)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .inner_margin(Margin::symmetric(h_margin, 16));

        egui::SidePanel::left("nav_sidebar")
            .exact_width(width)
            .resizable(false)
            .frame(sidebar_frame)
            .show(ctx, |ui| {
                // Top-left header with brand mark & AI-chatbot-style collapse/expand button.
                if collapsed {
                    ui.vertical_centered(|ui| {
                        if sidebar_toggle_button(ui, true, palette) {
                            self.state.sidebar_collapsed = false;
                        }
                        ui.add_space(10.0_f32);
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(28.0_f32, 28.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter()
                            .circle_filled(rect.center(), 13.0_f32, palette.accent);
                        let c = rect.center();
                        for (dx, half_h) in
                            [(-5.0_f32, 3.5_f32), (0.0_f32, 6.5_f32), (5.0_f32, 4.5_f32)]
                        {
                            ui.painter().line_segment(
                                [
                                    egui::pos2(c.x + dx, c.y - half_h),
                                    egui::pos2(c.x + dx, c.y + half_h),
                                ],
                                Stroke::new(2.2_f32, palette.on_accent),
                            );
                        }
                    });
                } else {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(28.0_f32, 28.0_f32),
                            egui::Sense::hover(),
                        );
                        ui.painter()
                            .circle_filled(rect.center(), 13.0_f32, palette.accent);
                        let c = rect.center();
                        for (dx, half_h) in
                            [(-5.0_f32, 3.5_f32), (0.0_f32, 6.5_f32), (5.0_f32, 4.5_f32)]
                        {
                            ui.painter().line_segment(
                                [
                                    egui::pos2(c.x + dx, c.y - half_h),
                                    egui::pos2(c.x + dx, c.y + half_h),
                                ],
                                Stroke::new(2.2_f32, palette.on_accent),
                            );
                        }

                        ui.label(
                            RichText::new("SpottyPlaylist")
                                .size(15.5_f32)
                                .strong()
                                .color(palette.text_primary),
                        );

                        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                            if sidebar_toggle_button(ui, false, palette) {
                                self.state.sidebar_collapsed = true;
                            }
                        });
                    });
                }

                ui.add_space(16.0_f32);
                if !collapsed {
                    muted_caption(ui, "WORKSPACE", palette);
                    ui.add_space(4.0_f32);
                }

                let pending = self.state.pending_approvals.len();
                let badge = if pending > 0 { Some(pending) } else { None };
                if nav_item(
                    ui,
                    NavIcon::ApprovalQueue,
                    "Approval Queue",
                    badge,
                    self.state.active_view == AppView::ApprovalQueue,
                    collapsed,
                    palette,
                ) {
                    self.state.active_view = AppView::ApprovalQueue;
                }
                if nav_item(
                    ui,
                    NavIcon::HistoryLog,
                    "History Log",
                    None,
                    self.state.active_view == AppView::HistoryLog,
                    collapsed,
                    palette,
                ) {
                    self.state.active_view = AppView::HistoryLog;
                    self.send_cmd(UiCommand::QueryHistory {
                        filter: self.state.history_filter.clone(),
                        limit: 200,
                        offset: (self.state.history_page as i64) * 200,
                    });
                }
                if nav_item(
                    ui,
                    NavIcon::Discord,
                    "Discord Mapping",
                    None,
                    self.state.active_view == AppView::RoutingRules,
                    collapsed,
                    palette,
                ) {
                    self.state.active_view = AppView::RoutingRules;
                }
                if nav_item(
                    ui,
                    NavIcon::Twitch,
                    "Twitch Mapping",
                    None,
                    self.state.active_view == AppView::TwitchMapping,
                    collapsed,
                    palette,
                ) {
                    self.state.active_view = AppView::TwitchMapping;
                }

                // Bottom pinned section: Status directly ABOVE Settings button.
                ui.with_layout(Layout::bottom_up(egui::Align::LEFT), |ui| {
                    if nav_item(
                        ui,
                        NavIcon::Settings,
                        "Settings",
                        None,
                        self.state.active_view == AppView::Settings,
                        collapsed,
                        palette,
                    ) {
                        self.state.active_view = AppView::Settings;
                    }

                    ui.add_space(10.0_f32);

                    let (d_text, d_col) = match &self.state.status.discord {
                        DiscordConnectionState::Connected { bot_username } => {
                            (format!("@{bot_username}"), palette.success)
                        }
                        DiscordConnectionState::Connecting => {
                            ("Connecting".to_string(), palette.warning)
                        }
                        DiscordConnectionState::Reconnecting => {
                            ("Reconnecting".to_string(), palette.warning)
                        }
                        DiscordConnectionState::AuthError(_) => {
                            ("Auth Error".to_string(), palette.danger)
                        }
                        DiscordConnectionState::Disconnected => {
                            ("Offline".to_string(), palette.muted)
                        }
                        DiscordConnectionState::NotConfigured => {
                            ("Setup".to_string(), palette.muted)
                        }
                    };
                    let (s_text, s_col) = match &self.state.status.spotify {
                        SpotifyConnectionState::Ready => ("Ready", palette.success),
                        SpotifyConnectionState::Refreshing => ("Refreshing", palette.warning),
                        SpotifyConnectionState::AuthExpired(_) => ("Expired", palette.danger),
                        SpotifyConnectionState::Error(_) => ("Error", palette.danger),
                        SpotifyConnectionState::NotConfigured => ("Setup", palette.muted),
                    };
                    let show_twitch = self.state.settings.twitch_enabled
                        || !matches!(self.state.status.twitch, TwitchConnectionState::Disabled);
                    let (t_text, t_col) = match &self.state.status.twitch {
                        TwitchConnectionState::Connected { channel_login } => {
                            (format!("#{channel_login}"), palette.success)
                        }
                        TwitchConnectionState::Connecting => {
                            ("Connecting".to_string(), palette.warning)
                        }
                        TwitchConnectionState::AuthError(_) => {
                            ("Error".to_string(), palette.danger)
                        }
                        TwitchConnectionState::Disconnected => {
                            ("Offline".to_string(), palette.muted)
                        }
                        TwitchConnectionState::NotConfigured => {
                            ("Setup".to_string(), palette.muted)
                        }
                        TwitchConnectionState::Disabled => ("Off".to_string(), palette.muted),
                    };

                    if collapsed {
                        // Compact shrink-wrapped status dot pill pinned cleanly above Settings.
                        let dot_count = if show_twitch { 3.0_f32 } else { 2.0_f32 };
                        let inner_h = dot_count * 10.0_f32 + (dot_count - 1.0_f32) * 8.0_f32;
                        let card_h = inner_h + 18.0_f32;
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), card_h),
                            Layout::top_down(egui::Align::Center),
                            |ui| {
                                compact_card_frame(palette)
                                    .inner_margin(Margin::symmetric(0, 9))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.with_layout(
                                            Layout::top_down(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.y = 8.0_f32;
                                                mini_status_dot(
                                                    ui,
                                                    &format!("Discord: {d_text}"),
                                                    d_col,
                                                );
                                                mini_status_dot(
                                                    ui,
                                                    &format!("Spotify: {s_text}"),
                                                    s_col,
                                                );
                                                if show_twitch {
                                                    mini_status_dot(
                                                        ui,
                                                        &format!("Twitch: {t_text}"),
                                                        t_col,
                                                    );
                                                }
                                            },
                                        );
                                    });
                            },
                        );
                    } else {
                        compact_card_frame(palette).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            status_dot_row(ui, "Discord", &d_text, d_col, palette);
                            ui.add_space(4.0_f32);
                            status_dot_row(ui, "Spotify", s_text, s_col, palette);
                            if show_twitch {
                                ui.add_space(4.0_f32);
                                status_dot_row(ui, "Twitch", &t_text, t_col, palette);
                            }
                            if let Some(ref ch) = self.state.status.active_catchup_channel {
                                ui.add_space(4.0_f32);
                                status_dot_row(ui, "Catch-Up", ch, palette.info, palette);
                            }
                        });
                    }
                });
            });
    }

    fn render_page_header(
        &mut self,
        ui: &mut egui::Ui,
        palette: &AppPalette,
    ) {
        let (title, subtitle) = match self.state.active_view {
            AppView::ApprovalQueue => (
                "Approval Queue".to_string(),
                format!(
                    "{} suspected duplicate(s) awaiting review · Keys: J/K select, A approve, R reject",
                    self.state.pending_approvals.len()
                ),
            ),
            AppView::HistoryLog => (
                "History Log".to_string(),
                format!(
                    "{} processed track submission(s) stored locally in SQLite",
                    self.state.history_total
                ),
            ),
            AppView::RoutingRules => (
                "Discord Mapping".to_string(),
                "Connect Discord channels to Spotify playlists (1:1, Broadcast, or Tag prefix)"
                    .to_string(),
            ),
            AppView::TwitchMapping => (
                "Twitch Mapping".to_string(),
                "Assign Channel Points rewards and chat commands to Spotify playlists".to_string(),
            ),
            AppView::Settings => (
                "Settings".to_string(),
                "100% in-app configuration — tokens, dedup sensitivity, templates, and security"
                    .to_string(),
            ),
            AppView::SetupWizard => (String::new(), String::new()),
        };

        let cmd_tx = self.cmd_tx.clone();
        let send = |cmd: UiCommand| {
            let _ = cmd_tx.try_send(cmd);
        };

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0_f32;
                ui.label(
                    RichText::new(title)
                        .size(22.0_f32)
                        .strong()
                        .color(palette.text_primary),
                );
                muted_caption(ui, subtitle, palette);
            });

            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                // Global top-right controls: Dark/Light toggle & Pause/Resume Sync.
                let (theme_lbl, theme_a11y) = match self.state.settings.ui_theme {
                    UiTheme::Light => ("☾ Dark", "Switch to Dark theme"),
                    UiTheme::Dark | UiTheme::HighContrast => ("☀ Light", "Switch to Light theme"),
                };
                if accessible_button(ui, theme_lbl, theme_a11y).clicked() {
                    self.state.settings.ui_theme = match self.state.settings.ui_theme {
                        UiTheme::Light => UiTheme::Dark,
                        UiTheme::Dark | UiTheme::HighContrast => UiTheme::Light,
                    };
                    self.state.settings_dirty = true;
                }

                let pause_res = if self.state.status.paused {
                    primary_button(
                        ui,
                        "▶ Resume Sync",
                        "Resume ingestion and catch-up",
                        palette,
                    )
                } else {
                    accessible_button(ui, "⏸ Pause Sync", "Pause ingestion temporarily")
                };
                if pause_res.clicked() {
                    let next = !self.state.status.paused;
                    self.state.settings.app_paused = next;
                    send(UiCommand::SetPaused(next));
                }

                match self.state.active_view {
                    AppView::ApprovalQueue => {
                        // Catch-Up, Refresh, and Sync Cache now live below in the Approval Queue bar.
                    }
                    AppView::HistoryLog => {
                        if primary_button(
                            ui,
                            "Export JSON",
                            "Export filtered history as JSON",
                            palette,
                        )
                        .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name("playlist_history.json")
                                .add_filter("JSON Files", &["json"])
                                .save_file()
                            {
                                send(UiCommand::ExportHistoryJson {
                                    filter: self.state.history_filter.clone(),
                                    path,
                                });
                            }
                        }
                        if accessible_button(
                            ui,
                            "Export CSV",
                            "Export filtered history as CSV",
                        )
                        .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name("playlist_history.csv")
                                .add_filter("CSV Files", &["csv"])
                                .save_file()
                            {
                                send(UiCommand::ExportHistoryCsv {
                                    filter: self.state.history_filter.clone(),
                                    path,
                                });
                            }
                        }
                    }
                    AppView::RoutingRules => {
                        if primary_button(
                            ui,
                            "+ New Playlist",
                            "Create a new Spotify playlist via POST /v1/me/playlists",
                            palette,
                        )
                        .clicked()
                        {
                            self.state.create_playlist_modal.open = true;
                        }
                        if accessible_button(
                            ui,
                            "↻ Refresh Playlists",
                            "Fetch latest playlists from Spotify",
                        )
                        .clicked()
                        {
                            send(UiCommand::RefreshPlaylists);
                        }
                    }
                    AppView::Settings | AppView::TwitchMapping => {
                        // Save & Apply button is permanently pinned at the bottom (no scrolling needed).
                    }
                    AppView::SetupWizard => {}
                }
            });
        });
        ui.add_space(10.0_f32);
        ui.painter().hline(
            ui.available_rect_before_wrap().x_range(),
            ui.cursor().top(),
            Stroke::new(1.0_f32, palette.border),
        );
        ui.add_space(14.0_f32);
    }
}

impl eframe::App for CommunityPlaylistApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Unified force-exit path: check exit flag BEFORE rendering or close-to-tray handling.
        if self.state.quitting || self.force_quit.load(Ordering::SeqCst) {
            self.trigger_quit(ctx);
            return;
        }

        self.drain_worker_events();
        self.poll_tray(ctx);
        if self.state.quitting || self.force_quit.load(Ordering::SeqCst) {
            self.trigger_quit(ctx);
            return;
        }
        self.handle_shortcuts(ctx);
        self.state.prune_toasts();

        // Debounced silent auto-save (1.5s after last change) while keeping manual Save & Apply pinned.
        if self.state.bootstrap_loaded && self.state.active_view != AppView::SetupWizard {
            if self.state.settings_dirty {
                let since = self
                    .state
                    .settings_dirty_since
                    .get_or_insert_with(std::time::Instant::now);
                if !self.state.auto_save_in_flight && since.elapsed() >= Duration::from_millis(1500)
                {
                    self.state.auto_save_in_flight = true;
                    self.state.settings_dirty_since = None;
                    let _ = self.cmd_tx.try_send(UiCommand::SaveSettings {
                        draft: self.state.settings.clone(),
                        reload_services: false,
                    });
                }
            } else {
                self.state.settings_dirty_since = None;
            }
        }

        if ctx.input(|i| i.viewport().close_requested())
            && self.state.settings.app_close_to_tray
            && self.tray.is_some()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }

        ctx.request_repaint_after(Duration::from_millis(250));

        apply_theme_and_zoom(ctx, self.state.settings.ui_theme, 100);
        let palette = AppPalette::for_theme(self.state.settings.ui_theme);

        // Centered wizard chrome vs. full sidebar shell.
        if self.state.active_view != AppView::SetupWizard {
            self.render_sidebar(ctx, &palette);
        }

        // Slim bottom toast notification strip (only visible when a notification is active).
        if let Some(toast) = self.state.toasts.last().cloned() {
            let (sym, fg, bg) = match toast.level.as_str() {
                "error" => ("▲", palette.danger, palette.danger_soft),
                "warn" => ("●", palette.warning, palette.warning_soft),
                _ => ("✓", palette.success, palette.success_soft),
            };
            egui::TopBottomPanel::bottom("toast_bar")
                .frame(
                    Frame::NONE
                        .fill(palette.sidebar)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .inner_margin(Margin::symmetric(20, 8)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        pill_badge(ui, sym, &toast.level.to_uppercase(), fg, bg, fg);
                        ui.label(RichText::new(toast.message).color(palette.text_primary));
                    });
                });
        }

        let central_frame = Frame::NONE
            .fill(palette.canvas)
            .inner_margin(Margin::symmetric(26, 20));

        egui::CentralPanel::default()
            .frame(central_frame)
            .show(ctx, |ui| {
                let cmd_tx = self.cmd_tx.clone();
                let send = |cmd: UiCommand| {
                    let _ = cmd_tx.try_send(cmd);
                };

                // Optional Update Available notification banner (dismissible per version).
                if let Some(upd) = self.state.status.available_update.clone() {
                    if self.state.dismissed_update_version.as_deref()
                        != Some(upd.version.as_str())
                    {
                        compact_card_frame(&palette)
                            .fill(palette.info_soft)
                            .stroke(Stroke::new(1.0_f32, palette.info))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    pill_badge(
                                        ui,
                                        "↑",
                                        &format!("UPDATE v{}", upd.version),
                                        palette.info,
                                        palette.canvas,
                                        palette.info,
                                    );
                                    ui.label(
                                        RichText::new(format!(
                                            "SpottyPlaylist v{} is available.",
                                            upd.version
                                        ))
                                        .strong()
                                        .color(palette.text_primary),
                                    );
                                    ui.with_layout(
                                        Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if accessible_button(
                                                ui,
                                                "Dismiss",
                                                "Dismiss update notification for this version",
                                            )
                                            .clicked()
                                            {
                                                self.state.dismissed_update_version =
                                                    Some(upd.version.clone());
                                            }
                                            if self.state.update_downloading {
                                                muted_caption(
                                                    ui,
                                                    "Installing update...",
                                                    &palette,
                                                );
                                            } else if primary_button(
                                                ui,
                                                "Update & Restart",
                                                "Download update silently, verify checksum, apply, and restart SpottyPlaylist automatically",
                                                &palette,
                                            )
                                            .clicked()
                                            {
                                                self.state.update_downloading = true;
                                                send(UiCommand::DownloadAndInstallUpdate {
                                                    update: upd.clone(),
                                                });
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(10.0_f32);
                    }
                }

                if self.state.active_view != AppView::SetupWizard {
                    self.render_page_header(ui, &palette);
                }

                match self.state.active_view {
                    AppView::SetupWizard => {
                        views::setup_wizard::show(ui, &mut self.state, &palette, &send)
                    }
                    AppView::ApprovalQueue => {
                        views::approval_queue::show(ui, &mut self.state, &palette, &send)
                    }
                    AppView::HistoryLog => {
                        views::history_log::show(ui, &mut self.state, &palette, &send)
                    }
                    AppView::RoutingRules => {
                        views::routing_rules::show(ui, &mut self.state, &palette, &send)
                    }
                    AppView::TwitchMapping => {
                        views::twitch_mapping::show(ui, &mut self.state, &palette, &send)
                    }
                    AppView::Settings => {
                        views::settings::show(ui, &mut self.state, &palette, &send)
                    }
                }
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.quitting = true;
        self.force_quit.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.try_send(UiCommand::Shutdown);
        self.cancel.cancel();
        // Explicitly remove and drop the Windows tray icon so no ghost icon lingers.
        if let Some(mut tray) = self.tray.take() {
            tray.dispose();
        }
        self.on_exit_done.store(true, Ordering::SeqCst);
    }
}

/// Small rounded top-left collapse/expand icon button (AI chatbot sidebar style).
fn blend_opaque(base: Color32, top: Color32) -> Color32 {
    // `egui::Color32` stores premultiplied sRGBA channels.
    let inv = 1.0_f32 - (top.a() as f32 / 255.0_f32);
    let r = (top.r() as f32 + base.r() as f32 * inv).round().clamp(0.0, 255.0) as u8;
    let g = (top.g() as f32 + base.g() as f32 * inv).round().clamp(0.0, 255.0) as u8;
    let b = (top.b() as f32 + base.b() as f32 * inv).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgb(r, g, b)
}

fn sidebar_toggle_button(ui: &mut egui::Ui, collapsed: bool, palette: &AppPalette) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(28.0_f32, 28.0_f32), egui::Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), palette.surface_alt);
    }
    let col = if resp.hovered() {
        palette.text_primary
    } else {
        palette.muted
    };
    paint_sidebar_toggle_icon(ui.painter(), rect, col, collapsed);
    let enabled = ui.is_enabled();
    let label = if collapsed {
        "Expand sidebar"
    } else {
        "Collapse sidebar"
    };
    resp.clone()
        .on_hover_text(label)
        .widget_info(move || WidgetInfo::labeled(WidgetType::Button, enabled, label.to_string()));
    resp.clicked()
}

fn mini_status_dot(ui: &mut egui::Ui, tooltip: &str, color: Color32) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(14.0_f32, 10.0_f32), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.2_f32, color);
    resp.on_hover_text(tooltip);
}

/// Clean rounded sidebar navigation row with authentic vector icons, optional collapsed
/// icon-rail preview mode with tooltips, and pending badge.
fn nav_item(
    ui: &mut egui::Ui,
    icon: NavIcon,
    label: &str,
    badge: Option<usize>,
    active: bool,
    collapsed: bool,
    palette: &AppPalette,
) -> bool {
    let desired = if collapsed {
        egui::vec2(ui.available_width(), 38.0_f32)
    } else {
        egui::vec2(ui.available_width(), 36.0_f32)
    };
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    let hovered = resp.hovered();

    let bg = if active {
        palette.accent_soft
    } else if hovered {
        palette.surface_alt
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        Stroke::new(1.0_f32, palette.accent)
    } else if palette.high_contrast && hovered {
        Stroke::new(1.5_f32, palette.border_strong)
    } else {
        Stroke::NONE
    };

    ui.painter()
        .rect(rect, CornerRadius::same(8), bg, border, egui::StrokeKind::Inside);

    if active {
        let bar = egui::Rect::from_min_max(
            egui::pos2(rect.left() + 2.0_f32, rect.top() + 7.0_f32),
            egui::pos2(rect.left() + 5.0_f32, rect.bottom() - 7.0_f32),
        );
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), palette.accent);
    }

    let text_color = if active || hovered {
        palette.text_primary
    } else {
        palette.text_secondary
    };
    let icon_color = match icon {
        NavIcon::Discord => {
            if active || hovered {
                DISCORD_BLURPLE
            } else {
                DISCORD_BLURPLE.linear_multiply(0.82)
            }
        }
        NavIcon::Twitch => {
            if active || hovered {
                TWITCH_PURPLE
            } else {
                TWITCH_PURPLE.linear_multiply(0.82)
            }
        }
        _ => {
            if active {
                palette.accent
            } else if hovered {
                palette.text_primary
            } else {
                palette.muted
            }
        }
    };

    // Always pass an opaque cutout color blended over `palette.sidebar` so icon cutouts
    // erase cleanly even when `accent_soft` / `surface_alt` is semi-transparent.
    let cutout_bg = blend_opaque(palette.sidebar, bg);

    if collapsed {
        let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(18.0_f32, 18.0_f32));
        paint_nav_icon(ui.painter(), icon_rect, icon, icon_color, cutout_bg);
        if let Some(count) = badge {
            let dot_pos = egui::pos2(rect.right() - 9.0_f32, rect.top() + 9.0_f32);
            ui.painter()
                .circle_filled(dot_pos, 4.5_f32, palette.warning);
            let _ = count;
        }
    } else {
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 21.0_f32, rect.center().y),
            egui::vec2(18.0_f32, 18.0_f32),
        );
        paint_nav_icon(ui.painter(), icon_rect, icon, icon_color, cutout_bg);

        ui.painter().text(
            egui::pos2(rect.left() + 38.0_f32, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.5_f32),
            text_color,
        );

        if let Some(count) = badge {
            let badge_text = count.to_string();
            let badge_w = (badge_text.len() as f32 * 7.5_f32 + 12.0_f32).max(22.0_f32);
            let badge_rect = egui::Rect::from_center_size(
                egui::pos2(rect.right() - 10.0_f32 - badge_w / 2.0_f32, rect.center().y),
                egui::vec2(badge_w, 20.0_f32),
            );
            ui.painter().rect(
                badge_rect,
                CornerRadius::same(99),
                palette.warning_soft,
                Stroke::new(1.0_f32, palette.warning),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                badge_rect.center(),
                egui::Align2::CENTER_CENTER,
                &badge_text,
                egui::FontId::proportional(11.0_f32),
                palette.warning,
            );
        }
    }

    let enabled = ui.is_enabled();
    let a11y_label = match badge {
        Some(n) => format!("{label} ({n} pending)"),
        None => label.to_string(),
    };
    let resp = if collapsed {
        resp.on_hover_text(a11y_label.clone())
    } else {
        resp
    };
    resp.widget_info(move || WidgetInfo::labeled(WidgetType::SelectableLabel, enabled, a11y_label.clone()));
    resp.clicked()
}

/// Unified force-quit routine shared by Tray -> Quit, Sidebar Quit, and `on_exit`.
///
/// Sets `force_quit` so close-to-tray can never intercept exit, cancels workers, sends
/// `UiCommand::Shutdown`, requests a repaint + viewport close, and on Windows posts a
/// native `WM_CLOSE` directly to the main `eframe` window `HWND` so quitting from a
/// hidden tray state behaves identically to closing the window directly.
fn initiate_force_quit(
    force_quit: &AtomicBool,
    wm_close_posted: &AtomicBool,
    cmd_tx: &mpsc::Sender<UiCommand>,
    cancel: &CancellationToken,
    ctx: &egui::Context,
    ui_thread_id: u32,
) {
    force_quit.store(true, Ordering::SeqCst);
    let _ = cmd_tx.try_send(UiCommand::Shutdown);
    cancel.cancel();
    ctx.send_viewport_cmd(ViewportCommand::Close);
    ctx.request_repaint();

    if !wm_close_posted.swap(true, Ordering::SeqCst) {
        win_native::post_close_to_main_window(ui_thread_id);
    }
}

#[cfg(target_os = "windows")]
mod win_native {
    use core::ffi::c_void;
    use std::ptr;

    const WM_CLOSE: u32 = 0x0010;
    const SW_SHOW: i32 = 5;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const RDW_INVALIDATE: u32 = 0x0001;
    const RDW_INTERNALPAINT: u32 = 0x0002;
    const WINDOW_TITLE: &str = "SpottyPlaylist";

    type Hwnd = *mut c_void;
    type EnumWndProc = unsafe extern "system" fn(hwnd: Hwnd, lparam: isize) -> i32;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumThreadWindows(dw_thread_id: u32, lpfn: EnumWndProc, lparam: isize) -> i32;
        fn GetWindowTextW(hwnd: Hwnd, lp_string: *mut u16, n_max_count: i32) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn RedrawWindow(
            hwnd: Hwnd,
            lprc_update: *const c_void,
            hrgn_update: Hwnd,
            flags: u32,
        ) -> i32;
        fn ShowWindow(hwnd: Hwnd, n_cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    }

    pub(super) fn current_thread_id() -> u32 {
        // SAFETY: Win32 call with no pointer arguments.
        unsafe { GetCurrentThreadId() }
    }

    pub(super) fn post_close_to_main_window(thread_id: u32) {
        if thread_id == 0 {
            return;
        }
        // SAFETY: Enumerates only windows owned by our own UI thread.
        unsafe {
            EnumThreadWindows(thread_id, close_proc, 0);
        }
    }

    pub(super) fn restore_main_window(thread_id: u32) {
        if thread_id == 0 {
            return;
        }
        // SAFETY: Enumerates only windows owned by our own UI thread.
        unsafe {
            EnumThreadWindows(thread_id, restore_proc, 0);
        }
    }

    unsafe fn is_main_window(hwnd: Hwnd) -> bool {
        let mut buf = [0_u16; 128];
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len <= 0 {
            return false;
        }
        String::from_utf16_lossy(&buf[..len as usize]) == WINDOW_TITLE
    }

    unsafe extern "system" fn close_proc(hwnd: Hwnd, _lparam: isize) -> i32 {
        if unsafe { is_main_window(hwnd) } {
            unsafe {
                // On Windows, `RedrawWindow`/`WM_PAINT` is NOT dispatched to a `SW_HIDE` window,
                // which prevents `eframe 0.31` from running `App::update()` and noticing `CloseRequested`.
                // Showing without activating wakes the paint tick with minimal visual disturbance.
                if IsWindowVisible(hwnd) == 0 {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                RedrawWindow(
                    hwnd,
                    ptr::null(),
                    ptr::null_mut(),
                    RDW_INVALIDATE | RDW_INTERNALPAINT,
                );
            }
            return 0; // Stop enumerating
        }
        1
    }

    unsafe extern "system" fn restore_proc(hwnd: Hwnd, _lparam: isize) -> i32 {
        if unsafe { is_main_window(hwnd) } {
            unsafe {
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
            return 0;
        }
        1
    }
}

#[cfg(not(target_os = "windows"))]
mod win_native {
    pub(super) fn current_thread_id() -> u32 {
        0
    }

    pub(super) fn post_close_to_main_window(_thread_id: u32) {}

    pub(super) fn restore_main_window(_thread_id: u32) {}
}
