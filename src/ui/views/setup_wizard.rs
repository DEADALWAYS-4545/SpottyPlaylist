use egui::{CornerRadius, Margin, RichText, Stroke, Ui};

use crate::types::{
    BootstrapPolicy, NewRoutingRule, RoutingMode, SensitivityPreset, TwitchConnectionState,
    UiCommand,
};
use crate::ui::a11y::{
    accessible_button, danger_button, pill_badge, primary_button, secret_text_edit, status_pill,
};
use crate::ui::state::{AppView, UiState};
use crate::ui::theme::{card_frame, muted_caption, section_title, sub_card_frame, AppPalette};

/// Centered, breathable 5-step First-Run Setup Wizard card (100% in-app configuration).
pub fn show(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        let card_width = ui.available_width().min(720.0_f32);
        let side_pad = ((ui.available_width() - card_width) * 0.5_f32).max(0.0_f32);

        ui.add_space(18.0_f32);
        ui.horizontal(|ui| {
            ui.add_space(side_pad);
            ui.vertical(|ui| {
                ui.set_width(card_width);

                // Brand title centered above card
                ui.horizontal(|ui| {
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(30.0_f32, 30.0_f32), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(rect.center(), 14.0_f32, palette.accent);
                    let c = rect.center();
                    for (dx, half_h) in [(-5.0_f32, 3.8_f32), (0.0_f32, 7.0_f32), (5.0_f32, 4.8_f32)]
                    {
                        ui.painter().line_segment(
                            [egui::pos2(c.x + dx, c.y - half_h), egui::pos2(c.x + dx, c.y + half_h)],
                            Stroke::new(2.2_f32, palette.on_accent),
                        );
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0_f32;
                        ui.label(
                            RichText::new("Welcome to SpottyPlaylist")
                                .size(22.0_f32)
                                .strong()
                                .color(palette.text_primary),
                        );
                        muted_caption(
                            ui,
                            "Everything is configured inside this app and saved locally in SQLite — zero config files.",
                            palette,
                        );
                    });
                });

                ui.add_space(16.0_f32);

                // Modern 5-step progress indicator
                let steps = ["Spotify", "Discord Bot", "Twitch", "First Route", "Preferences"];
                ui.horizontal_wrapped(|ui| {
                    for (idx, label) in steps.iter().enumerate() {
                        let (sym, fg, bg, border) = if idx == state.wizard_step {
                            ("●", palette.on_accent, palette.accent, palette.accent)
                        } else if idx < state.wizard_step {
                            ("✓", palette.success, palette.success_soft, palette.success)
                        } else {
                            ("○", palette.muted, palette.surface_alt, palette.border)
                        };
                        let resp = egui::Frame::NONE
                            .fill(bg)
                            .stroke(Stroke::new(1.0_f32, border))
                            .corner_radius(CornerRadius::same(99))
                            .inner_margin(Margin::symmetric(12, 5))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(format!("{sym}  {}. {label}", idx + 1))
                                        .size(12.0_f32)
                                        .strong()
                                        .color(fg),
                                )
                            })
                            .response;
                        if resp.interact(egui::Sense::click()).clicked() {
                            state.wizard_step = idx;
                        }
                    }
                });

                ui.add_space(14.0_f32);

                // Main elevated wizard card
                card_frame(palette).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());

                    match state.wizard_step {
                        0 => step_spotify(ui, state, palette, send),
                        1 => step_discord(ui, state, palette, send),
                        2 => step_twitch(ui, state, palette, send),
                        3 => step_routing(ui, state, palette, send),
                        _ => step_preferences(ui, state, palette),
                    }

                    ui.add_space(20.0_f32);
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        ui.cursor().top(),
                        Stroke::new(1.0_f32, palette.border),
                    );
                    ui.add_space(14.0_f32);

                    ui.horizontal(|ui| {
                        if state.wizard_step > 0
                            && accessible_button(ui, "← Back", "Go to previous setup step")
                                .clicked()
                        {
                            state.wizard_step -= 1;
                        }
                        if accessible_button(
                            ui,
                            "Skip for Now",
                            "Skip setup wizard and open the workspace",
                        )
                        .clicked()
                        {
                            state.active_view = AppView::ApprovalQueue;
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if state.wizard_step < 4 {
                                if primary_button(
                                    ui,
                                    "Next Step →",
                                    "Go to next setup step",
                                    palette,
                                )
                                .clicked()
                                {
                                    state.wizard_step += 1;
                                }
                            } else if primary_button(
                                ui,
                                "Finish Setup",
                                "Save configuration and start syncing",
                                palette,
                            )
                            .clicked()
                            {
                                state.settings.setup_completed = true;
                                state.setup_needed = false;
                                state.settings_dirty = false;
                                send(UiCommand::SaveSettings {
                                    draft: state.settings.clone(),
                                    reload_services: true,
                                });
                                state.active_view = AppView::ApprovalQueue;
                                state.push_toast(
                                    "info",
                                    "Setup saved. Starting background worker.",
                                );
                            }
                        });
                    });
                });
            });
        });
        ui.add_space(24.0_f32);
    });
}

fn step_spotify(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    section_title(ui, "Host Spotify Account Credentials", palette);
    muted_caption(
        ui,
        "Only this host account writes to Spotify playlists — Discord members remain completely anonymous.",
        palette,
    );
    ui.add_space(12.0_f32);

    ui.label(RichText::new("Client ID").strong().size(12.5_f32));
    ui.add(
        egui::TextEdit::singleline(&mut state.settings.spotify_client_id)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(10, 7))
            .hint_text("Spotify Developer App Client ID"),
    );
    if state.settings.spotify_client_id.trim().is_empty() {
        ui.label(
            RichText::new("Required — found in your Spotify Developer Dashboard.")
                .small()
                .color(palette.warning),
        );
    }
    ui.add_space(8.0_f32);

    ui.label(RichText::new("Client Secret").strong().size(12.5_f32));
    secret_text_edit(
        ui,
        "wiz_sp_secret",
        "Spotify Client Secret",
        &mut state.settings.spotify_client_secret,
        &mut state.show_spotify_secret,
    );
    ui.add_space(8.0_f32);

    ui.label(RichText::new("Refresh Token").strong().size(12.5_f32));
    secret_text_edit(
        ui,
        "wiz_sp_rt",
        "Pre-authorized Refresh Token",
        &mut state.settings.spotify_refresh_token,
        &mut state.show_spotify_refresh,
    );
    ui.add_space(8.0_f32);

    ui.horizontal(|ui| {
        ui.label(RichText::new("Market (optional)").strong().size(12.5_f32));
        ui.add(
            egui::TextEdit::singleline(&mut state.settings.spotify_market)
                .desired_width(88.0_f32)
                .margin(Margin::symmetric(10, 6))
                .hint_text("US"),
        );
        muted_caption(ui, "2-letter ISO code (e.g. US, GB, DE)", palette);
    });

    ui.add_space(14.0_f32);
    ui.horizontal_wrapped(|ui| {
        if accessible_button(
            ui,
            "Test Spotify Connection",
            "Verify Spotify credentials using silent refresh_token exchange",
        )
        .clicked()
        {
            state.spotify_test_status = None;
            send(UiCommand::TestSpotifyConnection {
                draft: Some(state.settings.clone()),
            });
        }
        match &state.spotify_test_status {
            Some(Ok(count)) => {
                status_pill(
                    ui,
                    "●",
                    &format!("Verified ({count} playlists)"),
                    palette.success,
                );
            }
            Some(Err(err)) => {
                status_pill(ui, "▲", err, palette.danger);
            }
            None => {}
        }
    });
    ui.add_space(6.0_f32);
    muted_caption(
        ui,
        "Uses silent background refresh_token exchange and Spotify's 2026 /items endpoint — no embedded browser login.",
        palette,
    );
}

fn step_discord(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    section_title(ui, "Discord Bot & Approvers", palette);
    muted_caption(
        ui,
        "Connect your bot token and list Discord User IDs allowed to click Approve / Reject buttons.",
        palette,
    );
    ui.add_space(12.0_f32);

    ui.label(RichText::new("Bot Token").strong().size(12.5_f32));
    secret_text_edit(
        ui,
        "wiz_dc_token",
        "Discord Bot Token",
        &mut state.settings.discord_bot_token,
        &mut state.show_discord_token,
    );
    ui.add_space(8.0_f32);

    ui.horizontal_wrapped(|ui| {
        if accessible_button(
            ui,
            "Test Discord Token",
            "Validate Discord bot token via REST API",
        )
        .clicked()
        {
            state.discord_test_status = None;
            send(UiCommand::TestDiscordToken {
                token_override: Some(state.settings.discord_bot_token.clone()),
            });
        }
        match &state.discord_test_status {
            Some(Ok(name)) => {
                status_pill(ui, "●", &format!("Connected as @{name}"), palette.success);
            }
            Some(Err(err)) => {
                status_pill(ui, "▲", err, palette.danger);
            }
            None => {}
        }
    });

    ui.add_space(14.0_f32);
    ui.label(RichText::new("Approver Discord User IDs").strong().size(12.5_f32));
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.new_approver_id)
                .desired_width(240.0_f32)
                .margin(Margin::symmetric(10, 7))
                .hint_text("Numeric snowflake ID"),
        );
        if accessible_button(ui, "+ Add ID", "Add approver Discord user ID").clicked() {
            let trimmed = state.new_approver_id.trim();
            if trimmed.parse::<u64>().is_ok()
                && !state.settings.approver_user_ids.iter().any(|x| x == trimmed)
            {
                state.settings.approver_user_ids.push(trimmed.to_string());
                state.new_approver_id.clear();
            } else {
                state.push_toast("warn", "Enter a valid numeric Discord user snowflake ID.");
            }
        }
    });
    if !state.new_approver_id.trim().is_empty() && state.new_approver_id.trim().parse::<u64>().is_err()
    {
        ui.label(
            RichText::new("Discord IDs contain digits only (e.g. 123456789012345678).")
                .small()
                .color(palette.danger),
        );
    }

    let mut remove_idx = None;
    ui.horizontal_wrapped(|ui| {
        for (i, uid) in state.settings.approver_user_ids.iter().enumerate() {
            sub_card_frame(palette).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(uid).monospace().size(12.0_f32));
                    if danger_button(ui, "✕", &format!("Remove approver ID {uid}"), palette).clicked()
                    {
                        remove_idx = Some(i);
                    }
                });
            });
        }
    });
    if let Some(i) = remove_idx {
        state.settings.approver_user_ids.remove(i);
    }

    ui.add_space(12.0_f32);
    sub_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new("Discord Developer Portal Checklist").strong().size(12.5_f32));
        ui.label("• Privileged Intent: MESSAGE_CONTENT (must be enabled)");
        ui.label("• Permissions: View Channel, Read Message History, Send Messages, Embed Links");
        muted_caption(ui, "• Optional: Manage Messages (required only if Auto-Delete is enabled)", palette);
    });
}

fn step_twitch(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    let broadcaster_signed_in = !state.settings.twitch_refresh_token.trim().is_empty()
        && !state.settings.twitch_channel_login.trim().is_empty();
    let bot_signed_in = !state.settings.twitch_bot_refresh_token.trim().is_empty()
        && !state.settings.twitch_bot_login.trim().is_empty();

    ui.horizontal_wrapped(|ui| {
        section_title(ui, "Twitch Integration (Optional)", palette);
        let tw = match &state.status.twitch {
            TwitchConnectionState::Connected { channel_login } => (
                "●",
                format!("Connected (#{channel_login})"),
                palette.success,
            ),
            TwitchConnectionState::Connecting => ("◐", "Connecting".to_string(), palette.warning),
            TwitchConnectionState::AuthError(_) => ("▲", "Error".to_string(), palette.danger),
            TwitchConnectionState::Disconnected => ("○", "Offline".to_string(), palette.muted),
            TwitchConnectionState::NotConfigured => {
                ("○", "Not Connected".to_string(), palette.muted)
            }
            TwitchConnectionState::Disabled => ("○", "Optional".to_string(), palette.muted),
        };
        status_pill(ui, tw.0, &tw.1, tw.2);
    });
    muted_caption(
        ui,
        "Sign in with Twitch in your browser to accept Channel Points redemptions and !sr chat commands — no API keys needed. Skip this step if you only use Discord.",
        palette,
    );
    ui.add_space(12.0_f32);

    // Broadcaster Account
    sub_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            RichText::new("Broadcaster Account (Channel Points & Channel)")
                .strong()
                .size(13.0_f32),
        );
        muted_caption(
            ui,
            "Use your Affiliate/Partner Twitch account if you want Channel Points rewards.",
            palette,
        );
        ui.add_space(8.0_f32);

        if broadcaster_signed_in {
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    "●",
                    "SIGNED IN",
                    palette.success,
                    palette.success_soft,
                    palette.success,
                );
                ui.label(
                    RichText::new(format!("#{}", state.settings.twitch_channel_login))
                        .strong()
                        .color(palette.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(
                        ui,
                        "Sign Out",
                        "Disconnect Twitch broadcaster account",
                        palette,
                    )
                    .clicked()
                    {
                        send(UiCommand::DisconnectTwitch);
                    }
                });
            });
            ui.add_space(6.0_f32);
            ui.checkbox(
                &mut state.settings.twitch_enabled,
                "Enable Twitch integration on startup",
            );
        } else if let Some((_code, uri)) = state.twitch_login_pending.clone() {
            ui.label(
                RichText::new("Waiting for Twitch authorization in your browser...")
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                if accessible_button(
                    ui,
                    "Open Browser Again",
                    "Re-open Twitch authorization page in your browser",
                )
                .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(uri));
                }
                if danger_button(ui, "Cancel", "Cancel Twitch sign-in", palette).clicked() {
                    state.twitch_login_pending = None;
                    state.twitch_login_starting = false;
                    send(UiCommand::CancelTwitchDeviceLogin);
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if state.twitch_login_starting {
                    muted_caption(ui, "Opening Twitch in your browser...", palette);
                } else if primary_button(
                    ui,
                    "Sign in as Broadcaster",
                    "Sign in with your Twitch account in your browser",
                    palette,
                )
                .clicked()
                {
                    state.twitch_login_error = None;
                    state.twitch_login_starting = true;
                    send(UiCommand::StartTwitchDeviceLogin {
                        client_id: state.settings.twitch_client_id.clone(),
                    });
                }
                if let Some(err) = &state.twitch_login_error {
                    status_pill(ui, "▲", err, palette.danger);
                }
            });
        }
    });

    ui.add_space(10.0_f32);

    // Optional separate Bot Account
    sub_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            RichText::new("Bot Account (Optional — Chat Commands & Replies)")
                .strong()
                .size(13.0_f32),
        );
        muted_caption(
            ui,
            "Sign into a separate bot account if you want chat replies posted from your bot instead of your main channel.",
            palette,
        );
        ui.add_space(8.0_f32);

        if bot_signed_in {
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    "●",
                    "BOT SIGNED IN",
                    palette.info,
                    palette.info_soft,
                    palette.info,
                );
                ui.label(
                    RichText::new(format!("#{}", state.settings.twitch_bot_login))
                        .strong()
                        .color(palette.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_button(
                        ui,
                        "Sign Out Bot",
                        "Disconnect Twitch bot account",
                        palette,
                    )
                    .clicked()
                    {
                        send(UiCommand::DisconnectTwitchBot);
                    }
                });
            });
        } else if let Some(uri) = state.twitch_bot_login_pending.clone() {
            ui.label(
                RichText::new("Waiting for Bot authorization in your browser...")
                    .strong()
                    .color(palette.text_primary),
            );
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                if accessible_button(
                    ui,
                    "Open Browser Again",
                    "Re-open Twitch bot authorization page",
                )
                .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(uri));
                }
                if danger_button(ui, "Cancel", "Cancel Twitch bot sign-in", palette).clicked() {
                    state.twitch_bot_login_pending = None;
                    state.twitch_bot_login_starting = false;
                    send(UiCommand::CancelTwitchDeviceLogin);
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if state.twitch_bot_login_starting {
                    muted_caption(ui, "Opening Twitch in your browser...", palette);
                } else if accessible_button(
                    ui,
                    "Sign in as Bot Account",
                    "Sign into a separate Twitch account for chat replies",
                )
                .clicked()
                {
                    state.twitch_bot_login_error = None;
                    state.twitch_bot_login_starting = true;
                    send(UiCommand::StartTwitchBotLogin {
                        client_id: state.settings.twitch_bot_client_id.clone(),
                    });
                }
                if let Some(err) = &state.twitch_bot_login_error {
                    status_pill(ui, "▲", err, palette.danger);
                }
            });
        }
    });

    ui.add_space(8.0_f32);
    muted_caption(
        ui,
        "Tip: After setup, open Twitch Mapping in the sidebar to assign Channel Points rewards and chat commands to playlists.",
        palette,
    );
}

fn step_routing(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    section_title(ui, "First Channel-to-Playlist Rule (Optional)", palette);
    muted_caption(
        ui,
        "You can add more channels, broadcast mirrors, and tag prefixes anytime in Discord Mapping.",
        palette,
    );
    ui.add_space(12.0_f32);

    egui::Grid::new("wizard_route_grid")
        .num_columns(2)
        .spacing([14.0_f32, 10.0_f32])
        .show(ui, |ui| {
            ui.label("Discord Channel ID");
            ui.add(
                egui::TextEdit::singleline(&mut state.routing_draft.discord_channel_id)
                    .desired_width(260.0_f32)
                    .margin(Margin::symmetric(10, 7))
                    .hint_text("e.g. 234567890123456789"),
            );
            ui.end_row();

            ui.label("Channel Label");
            ui.add(
                egui::TextEdit::singleline(&mut state.routing_draft.discord_channel_name)
                    .desired_width(260.0_f32)
                    .margin(Margin::symmetric(10, 7))
                    .hint_text("e.g. #music-drops"),
            );
            ui.end_row();

            ui.label("Routing Mode");
            egui::ComboBox::from_id_salt("wizard_route_mode")
                .selected_text(match state.routing_draft.rule_mode {
                    RoutingMode::OneToOne => "1:1  (One channel → One playlist)",
                    RoutingMode::Broadcast => "Broadcast  (Mirror to multiple playlists)",
                    RoutingMode::Prefix => "Tag / Prefix  (e.g. !rock)",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut state.routing_draft.rule_mode,
                        RoutingMode::OneToOne,
                        "1:1  (One channel → One playlist)",
                    );
                    ui.selectable_value(
                        &mut state.routing_draft.rule_mode,
                        RoutingMode::Broadcast,
                        "Broadcast  (Mirror to multiple playlists)",
                    );
                    ui.selectable_value(
                        &mut state.routing_draft.rule_mode,
                        RoutingMode::Prefix,
                        "Tag / Prefix  (e.g. !rock)",
                    );
                });
            ui.end_row();

            ui.label("Target Playlist ID");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.routing_draft.target_playlist_id)
                        .desired_width(240.0_f32)
                        .margin(Margin::symmetric(10, 7))
                        .hint_text("Spotify playlist ID"),
                );
                if accessible_button(ui, "Save Rule", "Save first routing rule").clicked() {
                    let ch = state.routing_draft.discord_channel_id.trim();
                    let pl = state.routing_draft.target_playlist_id.trim();
                    if ch.parse::<u64>().is_err() {
                        state.push_toast("warn", "Enter a valid numeric Discord Channel ID.");
                    } else if pl.is_empty() {
                        state.push_toast("warn", "Enter a target Spotify playlist ID.");
                    } else {
                        let rule = NewRoutingRule {
                            discord_guild_id: None,
                            discord_channel_id: ch.to_string(),
                            discord_channel_name: state
                                .routing_draft
                                .discord_channel_name
                                .trim()
                                .to_string(),
                            rule_mode: state.routing_draft.rule_mode,
                            prefix: None,
                            is_fallback: state.routing_draft.rule_mode == RoutingMode::Prefix,
                            target_playlist_id: pl.to_string(),
                            target_playlist_name: state
                                .routing_draft
                                .target_playlist_name
                                .trim()
                                .to_string(),
                            priority: 100,
                            enabled: true,
                        };
                        send(UiCommand::UpsertRoutingRule { id: None, rule });
                    }
                }
            });
            ui.end_row();
        });

    if !state.routing_rules.is_empty() {
        ui.add_space(10.0_f32);
        pill_badge(
            ui,
            "✓",
            &format!("{} rule(s) configured", state.routing_rules.len()),
            palette.success,
            palette.success_soft,
            palette.success,
        );
    }
}

fn step_preferences(ui: &mut Ui, state: &mut UiState, palette: &AppPalette) {
    section_title(ui, "Privacy, Catch-Up & Desktop Behavior", palette);
    muted_caption(
        ui,
        "Recommended safe defaults are pre-selected. You can change any of these later in Settings.",
        palette,
    );
    ui.add_space(12.0_f32);

    sub_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new("Duplicate Detection Sensitivity").strong());
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(
                &mut state.settings.dedup_sensitivity,
                SensitivityPreset::Strict,
                "STRICT (ID + ISRC)",
            );
            ui.radio_value(
                &mut state.settings.dedup_sensitivity,
                SensitivityPreset::Balanced,
                "BALANCED (Recommended)",
            );
            ui.radio_value(
                &mut state.settings.dedup_sensitivity,
                SensitivityPreset::Lenient,
                "LENIENT (Fuzzy)",
            );
        });
    });

    ui.add_space(8.0_f32);
    sub_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(RichText::new("First-Run Catch-Up Bootstrap").strong());
        ui.radio_value(
            &mut state.settings.catchup_bootstrap_policy,
            BootstrapPolicy::StartFromNow,
            "START_FROM_NOW — ignores old chat history (Recommended)",
        );
        ui.radio_value(
            &mut state.settings.catchup_bootstrap_policy,
            BootstrapPolicy::BackfillLastN,
            "BACKFILL_LAST_N — scan recent messages on first launch",
        );
    });

    ui.add_space(8.0_f32);
    sub_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.checkbox(
            &mut state.settings.discord_auto_delete_message,
            "Auto-delete member Discord message after reply/queue succeeds",
        );
        ui.checkbox(
            &mut state.settings.discord_resolve_short_links,
            "Resolve spotify.link short URLs (strict host allowlist, max 3 hops)",
        );
        ui.checkbox(
            &mut state.settings.secrets_dpapi_enabled,
            "Encrypt stored tokens with Windows DPAPI",
        );
        ui.checkbox(
            &mut state.settings.app_close_to_tray,
            "Minimize to Windows system tray on window close",
        );
    });
}
