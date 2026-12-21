use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};

use crate::config::{render_template, template_defaults};
use crate::types::{
    BootstrapPolicy, PlaylistTarget, SensitivityPreset, SpotifyConnectionState,
    TwitchConnectionState, UiCommand, UiTheme,
};
use crate::ui::a11y::{
    accessible_button, danger_button, pill_badge, primary_button, secret_text_edit, setting_row,
    status_pill,
};
use crate::ui::state::{sample_template_context, AppView, SettingsTab, UiState};
use crate::ui::theme::{card_frame, mono_text, muted_caption, section_title, sub_card_frame, AppPalette};

/// Modern grouped Settings screen with segmented tabs and Discord-style reply preview bubbles.
pub fn show(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    // Segmented pill tabs
    ui.horizontal_wrapped(|ui| {
        let tabs = [
            (SettingsTab::Spotify, "Spotify"),
            (SettingsTab::Discord, "Discord"),
            (SettingsTab::Twitch, "Twitch"),
            (SettingsTab::DedupAndCatchup, "Dedup & Catch-Up"),
            (SettingsTab::ReplyTemplates, "Reply Templates"),
            (SettingsTab::AppearanceAndTray, "Appearance & Tray"),
            (SettingsTab::BackupAndMaintenance, "Security & Data"),
            (SettingsTab::Updates, "Updates"),
        ];
        for (tab, label) in tabs {
            let active = state.settings_tab == tab;
            let (fg, bg, border) = if active {
                (palette.on_accent, palette.accent, palette.accent)
            } else {
                (palette.text_secondary, palette.surface, palette.border)
            };
            let btn = egui::Button::new(RichText::new(label).size(12.5_f32).strong().color(fg))
                .fill(bg)
                .stroke(Stroke::new(1.0_f32, border))
                .corner_radius(CornerRadius::same(99));
            if ui.add(btn).clicked() {
                state.settings_tab = tab;
            }
        }
    });

    ui.add_space(14.0_f32);

    let container_rect = ui.available_rect_before_wrap();
    let scroll_h = container_rect.height().max(160.0_f32);
    egui::ScrollArea::vertical()
        .max_height(scroll_h)
        .show(ui, |ui| {
            match state.settings_tab {
                SettingsTab::Spotify => tab_spotify(ui, state, palette, send),
                SettingsTab::Discord => tab_discord(ui, state, palette, send),
                SettingsTab::Twitch => tab_twitch(ui, state, palette, send),
                SettingsTab::DedupAndCatchup => tab_dedup_catchup(ui, state, palette),
                SettingsTab::ReplyTemplates => tab_templates(ui, state, palette),
                SettingsTab::AppearanceAndTray => tab_appearance(ui, state, palette),
                SettingsTab::BackupAndMaintenance => tab_security_and_data(ui, state, palette, send),
                SettingsTab::Updates => tab_updates(ui, state, palette, send),
            }
            // Extra scroll room so the last card clears the floating bottom-right save pill.
            ui.add_space(56.0_f32);
        });

    crate::ui::views::twitch_mapping::render_sticky_save_bar(
        ui,
        container_rect,
        state,
        palette,
        send,
    );
}

fn tab_spotify(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    // Spotify Credentials Card
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "Spotify Host Credentials", palette);
            let sp = match &state.status.spotify {
                SpotifyConnectionState::Ready => ("●", "Ready (silent refresh)", palette.success),
                SpotifyConnectionState::Refreshing => ("◐", "Refreshing", palette.warning),
                SpotifyConnectionState::AuthExpired(_) => ("▲", "Token Expired", palette.danger),
                SpotifyConnectionState::Error(_) => ("▲", "Error", palette.danger),
                SpotifyConnectionState::NotConfigured => ("○", "Not Configured", palette.muted),
            };
            status_pill(ui, sp.0, sp.1, sp.2);
        });
        muted_caption(
            ui,
            "Uses silent background refresh_token exchange and Spotify's 2026 /items endpoints.",
            palette,
        );
        ui.add_space(10.0_f32);

        egui::Grid::new("settings_sp_grid")
            .num_columns(2)
            .spacing([18.0_f32, 10.0_f32])
            .show(ui, |ui| {
                ui.label("Client ID");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.settings.spotify_client_id)
                            .desired_width(380.0_f32)
                            .margin(Margin::symmetric(10, 7)),
                    )
                    .changed()
                {
                    state.settings_dirty = true;
                }
                ui.end_row();

                ui.label("Client Secret");
                if secret_text_edit(
                    ui,
                    "set_sp_secret",
                    "Spotify Client Secret",
                    &mut state.settings.spotify_client_secret,
                    &mut state.show_spotify_secret,
                ) {
                    state.settings_dirty = true;
                }
                ui.end_row();

                ui.label("Refresh Token");
                if secret_text_edit(
                    ui,
                    "set_sp_rt",
                    "Spotify Refresh Token",
                    &mut state.settings.spotify_refresh_token,
                    &mut state.show_spotify_refresh,
                ) {
                    state.settings_dirty = true;
                }
                ui.end_row();

                ui.label("Market (optional)");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.settings.spotify_market)
                            .desired_width(90.0_f32)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("US"),
                    )
                    .changed()
                {
                    state.settings_dirty = true;
                }
                ui.end_row();
            });

        ui.add_space(10.0_f32);
        ui.horizontal_wrapped(|ui| {
            if accessible_button(ui, "Test Spotify Connection", "Test Spotify credentials").clicked()
            {
                send(UiCommand::TestSpotifyConnection {
                    draft: Some(state.settings.clone()),
                });
            }
            if let Some(res) = &state.spotify_test_status {
                match res {
                    Ok(n) => status_pill(ui, "●", &format!("OK ({n} playlists)"), palette.success),
                    Err(e) => status_pill(ui, "▲", e, palette.danger),
                }
            }
        });
    });
}

fn tab_discord(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    // Discord Bot & Approvers Card
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Discord Bot & Approvers", palette);
        muted_caption(
            ui,
            "Requires MESSAGE_CONTENT privileged intent. Configure who can click Approve / Reject buttons in Discord below.",
            palette,
        );
        ui.add_space(10.0_f32);

        egui::Grid::new("settings_dc_grid")
            .num_columns(2)
            .spacing([18.0_f32, 10.0_f32])
            .show(ui, |ui| {
                ui.label("Bot Token");
                if secret_text_edit(
                    ui,
                    "set_dc_tok",
                    "Discord Bot Token",
                    &mut state.settings.discord_bot_token,
                    &mut state.show_discord_token,
                ) {
                    state.settings_dirty = true;
                }
                ui.end_row();
            });

        ui.add_space(8.0_f32);
        ui.horizontal_wrapped(|ui| {
            if accessible_button(ui, "Test Discord Token", "Validate Discord bot token").clicked() {
                send(UiCommand::TestDiscordToken {
                    token_override: Some(state.settings.discord_bot_token.clone()),
                });
            }
            if let Some(res) = &state.discord_test_status {
                match res {
                    Ok(name) => {
                        status_pill(ui, "●", &format!("Connected as @{name}"), palette.success)
                    }
                    Err(e) => status_pill(ui, "▲", e, palette.danger),
                }
            }
        });

        ui.add_space(12.0_f32);
        setting_row(
            ui,
            "Allow Server Administrators to approve",
            Some("Anyone with Discord Administrator or Manage Server permission can approve/reject."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_allow_server_admins, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );

        ui.add_space(10.0_f32);
        ui.label(RichText::new("Approver Role IDs (role-based)").strong());
        muted_caption(
            ui,
            "Anyone holding one of these Discord role IDs in your server can approve/reject (right-click a role → Copy Role ID).",
            palette,
        );
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.new_approver_role_id)
                    .desired_width(240.0_f32)
                    .margin(Margin::symmetric(10, 7))
                    .hint_text("Numeric Discord Role ID"),
            );
            if accessible_button(ui, "+ Add Role", "Add approver Discord role ID").clicked() {
                let rid = state.new_approver_role_id.trim();
                if rid.parse::<u64>().is_ok()
                    && !state.settings.approver_role_ids.iter().any(|x| x == rid)
                {
                    state.settings.approver_role_ids.push(rid.to_string());
                    state.new_approver_role_id.clear();
                    state.settings_dirty = true;
                }
            }
        });
        let mut rm_role = None;
        ui.horizontal_wrapped(|ui| {
            for (i, rid) in state.settings.approver_role_ids.iter().enumerate() {
                sub_card_frame(palette).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(rid).monospace().size(12.0_f32));
                        if danger_button(ui, "✕", &format!("Remove role {rid}"), palette).clicked()
                        {
                            rm_role = Some(i);
                        }
                    });
                });
            }
        });
        if let Some(i) = rm_role {
            state.settings.approver_role_ids.remove(i);
            state.settings_dirty = true;
        }

        ui.add_space(10.0_f32);
        ui.label(RichText::new("Approver Usernames / Display Names").strong());
        muted_caption(
            ui,
            "Matches Discord @username or display name (case-insensitive). Tip: User IDs and Roles are safer because display names can be changed.",
            palette,
        );
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.new_approver_username)
                    .desired_width(240.0_f32)
                    .margin(Margin::symmetric(10, 7))
                    .hint_text("Discord username or display name"),
            );
            if accessible_button(ui, "+ Add Name", "Add approver Discord username").clicked() {
                let name = state.new_approver_username.trim().trim_start_matches('@');
                if !name.is_empty()
                    && !state
                        .settings
                        .approver_usernames
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(name))
                {
                    state.settings.approver_usernames.push(name.to_string());
                    state.new_approver_username.clear();
                    state.settings_dirty = true;
                }
            }
        });
        let mut rm_name = None;
        ui.horizontal_wrapped(|ui| {
            for (i, uname) in state.settings.approver_usernames.iter().enumerate() {
                sub_card_frame(palette).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("@{uname}")).size(12.5_f32));
                        if danger_button(ui, "✕", &format!("Remove username {uname}"), palette)
                            .clicked()
                        {
                            rm_name = Some(i);
                        }
                    });
                });
            }
        });
        if let Some(i) = rm_name {
            state.settings.approver_usernames.remove(i);
            state.settings_dirty = true;
        }

        ui.add_space(10.0_f32);
        ui.label(RichText::new("Approver Discord User IDs (most secure)").strong());
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.new_approver_id)
                    .desired_width(240.0_f32)
                    .margin(Margin::symmetric(10, 7))
                    .hint_text("Numeric Discord User ID"),
            );
            if accessible_button(ui, "+ Add ID", "Add approver Discord user ID").clicked() {
                let id = state.new_approver_id.trim();
                if id.parse::<u64>().is_ok()
                    && !state.settings.approver_user_ids.iter().any(|x| x == id)
                {
                    state.settings.approver_user_ids.push(id.to_string());
                    state.new_approver_id.clear();
                    state.settings_dirty = true;
                }
            }
        });
        let mut rm = None;
        ui.horizontal_wrapped(|ui| {
            for (i, uid) in state.settings.approver_user_ids.iter().enumerate() {
                sub_card_frame(palette).inner_margin(Margin::symmetric(10, 4)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(uid).monospace().size(12.0_f32));
                        if danger_button(ui, "✕", &format!("Remove approver {uid}"), palette)
                            .clicked()
                        {
                            rm = Some(i);
                        }
                    });
                });
            }
        });
        if let Some(i) = rm {
            state.settings.approver_user_ids.remove(i);
            state.settings_dirty = true;
        }

        ui.add_space(12.0_f32);
        if accessible_button(
            ui,
            "Launch Setup Wizard",
            "Re-open the 5-step First-Run Setup Wizard",
        )
        .clicked()
        {
            state.wizard_step = 0;
            state.active_view = AppView::SetupWizard;
        }
    });

    ui.add_space(14.0_f32);

    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Discord Privacy & Link Handling", palette);
        ui.add_space(8.0_f32);

        setting_row(
            ui,
            "Auto-delete submission message",
            Some("Deletes member's message only after reply/queue succeeds (needs Manage Messages)."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_auto_delete_message, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.separator();
        setting_row(
            ui,
            "Reply to submissions in Discord",
            Some("Posts confirmation and duplicate review button messages."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_reply_to_submissions, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.separator();
        setting_row(
            ui,
            "Approver-only Discord feedback",
            Some("When enabled, Approve/Reject button feedback is ephemeral (admin-only). When disabled, the server sees who added or rejected the track."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_approver_only_feedback, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.separator();
        setting_row(
            ui,
            "Ignore bot and webhook messages",
            Some("Prevents feedback loops with other bots."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_ignore_bot_messages, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.separator();
        setting_row(
            ui,
            "Allow multiple links per message",
            Some("Processes up to 10 unique Spotify tracks in a single Discord message."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_allow_multiple_links, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.separator();
        setting_row(
            ui,
            "Resolve spotify.link short URLs",
            Some("Strict host allowlist, 4s timeout, max 3 redirect hops."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.discord_resolve_short_links, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
    });
}

fn tab_dedup_catchup(ui: &mut Ui, state: &mut UiState, palette: &AppPalette) {
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Duplicate Detection", palette);
        muted_caption(
            ui,
            "Applied independently per target playlist across local history and synced Spotify items.",
            palette,
        );
        ui.add_space(10.0_f32);

        ui.horizontal_wrapped(|ui| {
            for (preset, label) in [
                (SensitivityPreset::Strict, "STRICT (ID + ISRC)"),
                (SensitivityPreset::Balanced, "BALANCED (Recommended)"),
                (SensitivityPreset::Lenient, "LENIENT (Fuzzy Title + Artist)"),
            ] {
                if ui
                    .radio_value(&mut state.settings.dedup_sensitivity, preset, label)
                    .changed()
                {
                    state.settings_dirty = true;
                }
            }
        });

        if state.settings.dedup_sensitivity == SensitivityPreset::Lenient
            && ui
                .add(
                    egui::Slider::new(&mut state.settings.dedup_fuzzy_threshold, 0.80..=0.99)
                        .text("Fuzzy similarity threshold"),
                )
                .changed()
        {
            state.settings_dirty = true;
        }

        ui.add_space(6.0_f32);
        setting_row(
            ui,
            "Check live Spotify playlist cache",
            Some("Catches duplicates even if a track was added directly inside Spotify."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.dedup_check_live_cache, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
    });

    ui.add_space(14.0_f32);

    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Downtime Catch-Up", palette);
        ui.add_space(8.0_f32);

        setting_row(
            ui,
            "Auto catch-up on startup & reconnect",
            Some("Uses GetMessages::after per channel with numeric u64 cursors."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.catchup_enabled_on_startup, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.add_space(6.0_f32);
        ui.label(RichText::new("First-Run Bootstrap Mode").strong());
        if ui
            .radio_value(
                &mut state.settings.catchup_bootstrap_policy,
                BootstrapPolicy::StartFromNow,
                "START_FROM_NOW (default — never floods playlists with old history)",
            )
            .changed()
        {
            state.settings_dirty = true;
        }
        if ui
            .radio_value(
                &mut state.settings.catchup_bootstrap_policy,
                BootstrapPolicy::BackfillLastN,
                "BACKFILL_LAST_N (scan recent messages on first launch)",
            )
            .changed()
        {
            state.settings_dirty = true;
        }
        if state.settings.catchup_bootstrap_policy == BootstrapPolicy::BackfillLastN {
            ui.horizontal(|ui| {
                ui.label("Backfill Limit:");
                if ui
                    .add(
                        egui::DragValue::new(&mut state.settings.catchup_bootstrap_backfill_limit)
                            .range(1..=100),
                    )
                    .changed()
                {
                    state.settings_dirty = true;
                }
            });
        }
    });

    if !state.sync_states.is_empty() {
        ui.add_space(14.0_f32);
        card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            section_title(ui, "Channel Catch-Up Cursors", palette);
            ui.add_space(6.0_f32);
            for cs in &state.sync_states {
                mono_text(
                    ui,
                    format!(
                        "{}  ·  last_msg={}  ·  last_catchup={}",
                        cs.discord_channel_id,
                        cs.last_processed_message_id.as_deref().unwrap_or("None"),
                        cs.last_catchup_at.as_deref().unwrap_or("Never")
                    ),
                    palette,
                );
            }
        });
    }
}

fn tab_templates(ui: &mut Ui, state: &mut UiState, palette: &AppPalette) {
    muted_caption(
        ui,
        "Placeholders: {title} / {track_title}, {artist}, {playlist} / {playlist_name}, {playlist_list}, {date}, {matched_title}, {matched_artist}, {duplicate_reason}, {prefix}, {pending_count}, {error_summary}",
        palette,
    );
    ui.add_space(10.0_f32);

    let sample = sample_template_context();
    let entries: [(&str, &mut String, &str); 8] = [
        ("Track Added", &mut state.settings.template_track_added, template_defaults::TRACK_ADDED),
        ("Multi-Playlist Summary", &mut state.settings.template_multi_playlist_summary, template_defaults::MULTI_PLAYLIST_SUMMARY),
        ("Duplicate Flagged", &mut state.settings.template_duplicate_flagged, template_defaults::DUPLICATE_FLAGGED),
        ("Duplicate Approved", &mut state.settings.template_duplicate_approved, template_defaults::DUPLICATE_APPROVED),
        ("Duplicate Rejected", &mut state.settings.template_duplicate_rejected, template_defaults::DUPLICATE_REJECTED),
        ("No Route Fallback", &mut state.settings.template_no_route_fallback, template_defaults::NO_ROUTE_FALLBACK),
        ("Spotify Error", &mut state.settings.template_spotify_error, template_defaults::SPOTIFY_ERROR),
        ("Unauthorized Button", &mut state.settings.template_unauthorized_button, template_defaults::UNAUTHORIZED_BUTTON),
    ];

    for (title, buf, default_val) in entries {
        card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, title, palette);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if accessible_button(ui, "Reset", &format!("Reset {title} template to default"))
                        .clicked()
                    {
                        *buf = default_val.to_string();
                        state.settings_dirty = true;
                    }
                });
            });
            ui.add_space(6.0_f32);

            // Editor left, authentic Discord reply preview bubble right.
            ui.columns(2, |cols| {
                cols[0].label(RichText::new("TEMPLATE").size(10.5_f32).strong().color(palette.muted));
                if cols[0]
                    .add(
                        egui::TextEdit::multiline(buf)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .margin(Margin::same(10)),
                    )
                    .changed()
                {
                    state.settings_dirty = true;
                }

                cols[1].label(
                    RichText::new("DISCORD PREVIEW")
                        .size(10.5_f32)
                        .strong()
                        .color(palette.muted),
                );
                let rendered = render_template(buf, &sample);
                Frame::NONE
                    .fill(palette.discord_bubble)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(&mut cols[1], |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let (avatar_rect, _) = ui.allocate_exact_size(
                                egui::vec2(26.0_f32, 26.0_f32),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                avatar_rect.center(),
                                12.0_f32,
                                palette.discord_blurple,
                            );
                            ui.painter().text(
                                avatar_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "♪",
                                egui::FontId::proportional(13.0_f32),
                                palette.on_accent,
                            );
                            ui.label(
                                RichText::new("CPM Bot")
                                    .size(13.0_f32)
                                    .strong()
                                    .color(palette.text_primary),
                            );
                            pill_badge(
                                ui,
                                "",
                                "APP",
                                palette.on_accent,
                                palette.discord_blurple,
                                palette.discord_blurple,
                            );
                            muted_caption(ui, "Today at 12:04", palette);
                        });
                        ui.add_space(4.0_f32);
                        ui.label(
                            RichText::new(rendered)
                                .size(13.0_f32)
                                .color(palette.text_secondary),
                        );
                    });
            });
        });
        ui.add_space(10.0_f32);
    }
}

fn tab_appearance(ui: &mut Ui, state: &mut UiState, palette: &AppPalette) {
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Theme & Accessibility", palette);
        ui.add_space(8.0_f32);

        ui.horizontal_wrapped(|ui| {
            for (theme, label) in [
                (UiTheme::Dark, "Dark (Default)"),
                (UiTheme::Light, "Light"),
                (UiTheme::HighContrast, "High Contrast (WCAG AAA)"),
            ] {
                if ui
                    .radio_value(&mut state.settings.ui_theme, theme, label)
                    .changed()
                {
                    state.settings_dirty = true;
                }
            }
        });
    });

    ui.add_space(14.0_f32);

    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Windows System Tray", palette);
        ui.add_space(6.0_f32);
        setting_row(
            ui,
            "Minimize to system tray on close",
            Some("Keeps syncing in the background. Use Tray → Quit to exit completely."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.app_close_to_tray, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
    });
}

fn tab_security_and_data(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    // Security Card (DPAPI)
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal(|ui| {
            section_title(ui, "Secret Encryption (Windows DPAPI)", palette);
            if state.settings.secrets_dpapi_enabled {
                pill_badge(
                    ui,
                    "●",
                    "PROTECTED",
                    palette.success,
                    palette.success_soft,
                    palette.success,
                );
            } else {
                pill_badge(
                    ui,
                    "○",
                    "PLAINTEXT",
                    palette.warning,
                    palette.warning_soft,
                    palette.warning,
                );
            }
        });
        ui.add_space(6.0_f32);

        setting_row(
            ui,
            "Encrypt stored tokens with Windows DPAPI",
            Some("Protects Discord bot token, client secret & refresh token at rest. Disable before moving DB to another PC."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.secrets_dpapi_enabled, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        muted_caption(
            ui,
            "Click 'Save Settings' in the top bar after toggling DPAPI to automatically migrate stored tokens.",
            palette,
        );
    });

    ui.add_space(14.0_f32);

    // Local SQLite Data Card
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Local Database & Sync Maintenance", palette);
        ui.add_space(6.0_f32);
        mono_text(ui, &state.db_path, palette);
        muted_caption(
            ui,
            "History and routing rules remain standard, inspectable SQLite (WAL mode).",
            palette,
        );
        ui.add_space(10.0_f32);
        ui.horizontal_wrapped(|ui| {
            if accessible_button(
                ui,
                "Open Data Folder",
                "Open %LOCALAPPDATA%\\CommunityPlaylistManager in File Explorer",
            )
            .clicked()
            {
                send(UiCommand::OpenDataFolder);
            }
            if accessible_button(
                ui,
                "↻ Sync Playlist Item Caches",
                "Refresh cached items from all routed Spotify playlists",
            )
            .clicked()
            {
                send(UiCommand::SyncAllRoutedPlaylists);
            }
            if accessible_button(ui, "↻ Run Catch-Up Now", "Trigger downtime catch-up sweep")
                .clicked()
            {
                send(UiCommand::RunCatchUpNow);
            }
        });
    });

    ui.add_space(14.0_f32);

    // Backup Export / Import Card
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(ui, "Configuration Backup (JSON)", palette);
        ui.add_space(6.0_f32);
        ui.checkbox(
            &mut state.backup_include_secrets,
            "Include tokens/secrets in exported backup (WARNING: stored as plaintext JSON)",
        );
        ui.checkbox(
            &mut state.backup_replace_rules,
            "Replace existing routing rules on import (unchecked = merge)",
        );
        ui.add_space(10.0_f32);
        ui.horizontal_wrapped(|ui| {
            if accessible_button(
                ui,
                "Export Backup JSON",
                "Save settings and routing rules backup as JSON",
            )
            .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("cpm_backup.json")
                    .add_filter("JSON Files", &["json"])
                    .save_file()
                {
                    send(UiCommand::ExportConfigBackup {
                        include_secrets: state.backup_include_secrets,
                        path,
                    });
                }
            }
            if accessible_button(
                ui,
                "Import Backup JSON",
                "Import settings and routing rules from a JSON backup file",
            )
            .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON Files", &["json"])
                    .pick_file()
                {
                    send(UiCommand::ImportConfigBackup {
                        replace_rules: state.backup_replace_rules,
                        path,
                    });
                }
            }
        });
    });
}

fn tab_twitch(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    let signed_in = !state.settings.twitch_refresh_token.trim().is_empty()
        && !state.settings.twitch_channel_login.trim().is_empty();

    // Primary Sign in with Twitch card (zero API secrets / token copying needed).
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "Broadcaster Account (Channel Points & Channel)", palette);
            let tw = match &state.status.twitch {
                TwitchConnectionState::Connected { channel_login } => (
                    "●",
                    format!("Connected (#{channel_login})"),
                    palette.success,
                ),
                TwitchConnectionState::Connecting => {
                    ("◐", "Connecting".to_string(), palette.warning)
                }
                TwitchConnectionState::AuthError(_) => {
                    ("▲", "Error".to_string(), palette.danger)
                }
                TwitchConnectionState::Disconnected => {
                    ("○", "Offline".to_string(), palette.muted)
                }
                TwitchConnectionState::NotConfigured => {
                    ("○", "Not Connected".to_string(), palette.muted)
                }
                TwitchConnectionState::Disabled => {
                    ("○", "Signed Out".to_string(), palette.muted)
                }
            };
            status_pill(ui, tw.0, &tw.1, tw.2);
        });
        muted_caption(
            ui,
            "Sign in with Twitch in your browser to accept Channel Points redemptions and chat commands. Your tokens stay encrypted locally on your PC — no passwords or API setup needed.",
            palette,
        );
        if let TwitchConnectionState::AuthError(err_msg) = &state.status.twitch {
            ui.add_space(6.0_f32);
            Frame::NONE
                .fill(palette.danger_soft)
                .stroke(Stroke::new(1.0_f32, palette.danger))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("Twitch error: {err_msg}"))
                            .size(12.5_f32)
                            .color(palette.danger),
                    );
                });
        }
        ui.add_space(10.0_f32);

        if signed_in {
            sub_card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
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
                            .size(15.0_f32)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(
                            ui,
                            "Sign Out",
                            "Disconnect Twitch account and remove stored login token",
                            palette,
                        )
                        .clicked()
                        {
                            send(UiCommand::DisconnectTwitch);
                        }
                    });
                });
            });
            ui.add_space(8.0_f32);
            setting_row(
                ui,
                "Enable Twitch integration",
                Some("Runs Channel Points and/or chat command listeners in the background."),
                palette,
                |ui| {
                    if ui.checkbox(&mut state.settings.twitch_enabled, "").changed() {
                        state.settings_dirty = true;
                    }
                },
            );
        } else if let Some((_code, uri)) = state.twitch_login_pending.clone() {
            sub_card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("Waiting for Twitch authorization in your browser...")
                        .strong()
                        .color(palette.text_primary),
                );
                ui.add_space(4.0_f32);
                muted_caption(
                    ui,
                    "Click Authorize on Twitch — this window will connect automatically.",
                    palette,
                );
                ui.add_space(8.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if accessible_button(
                        ui,
                        "Open Browser Again",
                        "Re-open Twitch authorization page in your default browser",
                    )
                    .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(uri.clone()));
                    }
                    if danger_button(ui, "Cancel", "Cancel Twitch sign-in", palette).clicked() {
                        state.twitch_login_pending = None;
                        state.twitch_login_starting = false;
                        send(UiCommand::CancelTwitchDeviceLogin);
                    }
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if state.twitch_login_starting {
                    muted_caption(ui, "Opening Twitch in your browser...", palette);
                } else if primary_button(
                    ui,
                    "Sign in as Broadcaster",
                    "Sign in with your Affiliate/Partner Twitch account for Channel Points and rewards",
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

        ui.add_space(12.0_f32);
        ui.separator();
        ui.add_space(8.0_f32);

        // Optional separate Bot Account for chat commands & replies (Streamer.bot style).
        let bot_signed_in = !state.settings.twitch_bot_refresh_token.trim().is_empty()
            && !state.settings.twitch_bot_login.trim().is_empty();
        ui.label(RichText::new("Bot Account (Optional — Chat Commands & Replies)").strong());
        muted_caption(
            ui,
            "Sign in with a separate bot account (e.g. #deadsassistant) so !sr replies post from your bot instead of your main channel. Channel Points always use the Broadcaster account above.",
            palette,
        );
        ui.add_space(6.0_f32);

        if bot_signed_in {
            sub_card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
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
                            .size(15.0_f32)
                            .strong()
                            .color(palette.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(
                            ui,
                            "Sign Out Bot",
                            "Disconnect separate Twitch bot account",
                            palette,
                        )
                        .clicked()
                        {
                            send(UiCommand::DisconnectTwitchBot);
                        }
                    });
                });
            });
        } else if let Some(uri) = state.twitch_bot_login_pending.clone() {
            sub_card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(
                    RichText::new("Waiting for Bot account authorization in your browser...")
                        .strong(),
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
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                if state.twitch_bot_login_starting {
                    muted_caption(ui, "Opening Twitch in your browser...", palette);
                } else if accessible_button(
                    ui,
                    "Sign in as Bot Account",
                    "Sign into a separate Twitch account for chat command replies",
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

        ui.add_space(10.0_f32);
        if accessible_button(
            ui,
            "Open Twitch Mapping →",
            "Assign Channel Points rewards, chat commands, and target Spotify playlists",
        )
        .clicked()
        {
            state.active_view = AppView::TwitchMapping;
        }

        ui.add_space(10.0_f32);
        egui::CollapsingHeader::new("Advanced: Custom Client ID / Manual Credentials (optional)")
            .default_open(false)
            .show(ui, |ui| {
                muted_caption(
                    ui,
                    "Optional — SpottyPlaylist already uses its built-in public Twitch Client ID. Only fill this in if you want to use your own Twitch Developer app.",
                    palette,
                );
                ui.add_space(8.0_f32);
                egui::Grid::new("settings_twitch_creds")
                    .num_columns(2)
                    .spacing([18.0_f32, 10.0_f32])
                    .show(ui, |ui| {
                        ui.label("Custom Client ID");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut state.settings.twitch_client_id)
                                    .desired_width(280.0_f32)
                                    .margin(Margin::symmetric(10, 7))
                                    .hint_text("Leave blank to use default SpottyPlaylist app"),
                            )
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                        ui.end_row();

                        ui.label("Client Secret");
                        if secret_text_edit(
                            ui,
                            "set_tw_secret",
                            "Twitch Client Secret",
                            &mut state.settings.twitch_client_secret,
                            &mut state.show_twitch_secret,
                        ) {
                            state.settings_dirty = true;
                        }
                        ui.end_row();

                        ui.label("Refresh Token");
                        if secret_text_edit(
                            ui,
                            "set_tw_refresh",
                            "Twitch Refresh Token",
                            &mut state.settings.twitch_refresh_token,
                            &mut state.show_twitch_refresh,
                        ) {
                            state.settings_dirty = true;
                        }
                        ui.end_row();

                        ui.label("Channel Login");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut state.settings.twitch_channel_login)
                                    .desired_width(220.0_f32)
                                    .margin(Margin::symmetric(10, 7))
                                    .hint_text("auto-filled on login"),
                            )
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                        ui.end_row();

                        ui.label("Broadcaster ID");
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut state.settings.twitch_broadcaster_id)
                                    .desired_width(220.0_f32)
                                    .margin(Margin::symmetric(10, 7))
                                    .hint_text("auto-filled on login"),
                            )
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(8.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if accessible_button(
                        ui,
                        "Test Connection",
                        "Validate stored Twitch credentials",
                    )
                    .clicked()
                    {
                        send(UiCommand::TestTwitchConnection {
                            draft: Some(state.settings.clone()),
                        });
                    }
                    if let Some(res) = &state.twitch_test_status {
                        match res {
                            Ok(info) => {
                                status_pill(ui, "●", &format!("OK ({info})"), palette.success)
                            }
                            Err(e) => status_pill(ui, "▲", e, palette.danger),
                        }
                    }
                });
            });
    });
}

/// Multi-playlist chip selector shared by Twitch Channel Points and Chat Commands.
pub fn multi_playlist_picker(
    ui: &mut Ui,
    id: &str,
    playlists: &[crate::types::CachedPlaylist],
    search: &mut String,
    selected: &mut Vec<PlaylistTarget>,
    palette: &AppPalette,
) -> bool {
    let mut changed = false;

    egui::ComboBox::from_id_salt(id)
        .width(300.0_f32)
        .selected_text("+ Add playlist...")
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(search)
                    .desired_width(270.0_f32)
                    .hint_text("Filter playlists..."),
            );
            let q = search.trim().to_ascii_lowercase();
            for pl in playlists {
                if !q.is_empty() && !pl.name.to_ascii_lowercase().contains(&q) {
                    continue;
                }
                let already = selected.iter().any(|s| s.playlist_id == pl.playlist_id);
                if ui.selectable_label(already, &pl.name).clicked() {
                    if !already {
                        selected.push(PlaylistTarget {
                            playlist_id: pl.playlist_id.clone(),
                            playlist_name: pl.name.clone(),
                        });
                    } else {
                        selected.retain(|s| s.playlist_id != pl.playlist_id);
                    }
                    changed = true;
                }
            }
        });

    if selected.is_empty() {
        muted_caption(ui, "No playlists selected yet.", palette);
    } else {
        ui.add_space(4.0_f32);
        let mut rm: Option<usize> = None;
        ui.horizontal_wrapped(|ui| {
            for (idx, target) in selected.iter().enumerate() {
                sub_card_frame(palette)
                    .inner_margin(Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&target.playlist_name)
                                    .size(12.5_f32)
                                    .color(palette.text_primary),
                            );
                            if danger_button(
                                ui,
                                "✕",
                                &format!("Remove playlist {}", target.playlist_name),
                                palette,
                            )
                            .clicked()
                            {
                                rm = Some(idx);
                            }
                        });
                    });
            }
        });
        if let Some(idx) = rm {
            selected.remove(idx);
            changed = true;
        }
    }

    changed
}

#[allow(dead_code)]
fn playlist_picker_combo(
    ui: &mut Ui,
    id: &str,
    playlists: &[crate::types::CachedPlaylist],
    search: &mut String,
    selected_id: &mut String,
    selected_name: &mut String,
) -> bool {
    let mut changed = false;
    let display = if selected_name.is_empty() {
        if selected_id.is_empty() {
            "Select playlist...".to_string()
        } else {
            selected_id.clone()
        }
    } else {
        selected_name.clone()
    };

    egui::ComboBox::from_id_salt(id)
        .width(280.0_f32)
        .selected_text(display)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(search)
                    .desired_width(250.0_f32)
                    .hint_text("Filter playlists..."),
            );
            let q = search.trim().to_ascii_lowercase();
            for pl in playlists {
                if !q.is_empty() && !pl.name.to_ascii_lowercase().contains(&q) {
                    continue;
                }
                if ui
                    .selectable_label(*selected_id == pl.playlist_id, &pl.name)
                    .clicked()
                {
                    *selected_id = pl.playlist_id.clone();
                    *selected_name = pl.name.clone();
                    changed = true;
                }
            }
        });
    changed
}

fn tab_updates(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "App Updates", palette);
            pill_badge(
                ui,
                "",
                &format!("v{}", env!("CARGO_PKG_VERSION")),
                palette.text_primary,
                palette.surface_elevated,
                palette.border,
            );
            if state.settings.updater_include_beta {
                pill_badge(
                    ui,
                    "●",
                    "BETA CHANNEL",
                    palette.warning,
                    palette.warning_soft,
                    palette.warning,
                );
            }
        });
        ui.add_space(10.0_f32);

        setting_row(
            ui,
            "Check for updates on startup",
            Some("Runs silently in the background without blocking app launch."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.updater_check_on_startup, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );
        ui.separator();
        setting_row(
            ui,
            "Include Beta / Pre-release updates",
            Some("Opt into early beta builds published as GitHub Pre-releases before they become stable."),
            palette,
            |ui| {
                if ui
                    .checkbox(&mut state.settings.updater_include_beta, "")
                    .changed()
                {
                    state.settings_dirty = true;
                }
            },
        );

        ui.add_space(10.0_f32);
        ui.horizontal_wrapped(|ui| {
            if accessible_button(
                ui,
                "Check for Updates Now",
                "Check GitHub Releases for a newer version of SpottyPlaylist",
            )
            .clicked()
            {
                send(UiCommand::CheckForUpdates {
                    manifest_url_override: Some(state.settings.updater_manifest_url.clone()),
                    include_beta: Some(state.settings.updater_include_beta),
                });
            }
            if accessible_button(
                ui,
                "Open Update Log",
                "Open %LOCALAPPDATA%\\CommunityPlaylistManager\\update.log to inspect updater diagnostics",
            )
            .clicked()
            {
                let log_path = crate::updater::update_log_path();
                if let Some(parent) = log_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if !log_path.exists() {
                    crate::updater::append_update_log("Update log opened from Settings");
                }
                #[cfg(target_os = "windows")]
                {
                    let _ = std::process::Command::new("notepad.exe")
                        .arg(&log_path)
                        .spawn();
                }
            }
            if let Some(res) = &state.update_check_status {
                match res {
                    Ok(Some(u)) => {
                        status_pill(ui, "↑", &format!("Update v{} available", u.version), palette.info)
                    }
                    Ok(None) => status_pill(ui, "✓", "You are on the latest version", palette.success),
                    Err(e) => status_pill(ui, "▲", e, palette.danger),
                }
            }
        });

        ui.add_space(10.0_f32);
        egui::CollapsingHeader::new("Advanced: Custom Update URL (optional)")
            .default_open(false)
            .show(ui, |ui| {
                muted_caption(
                    ui,
                    "Leave blank to use the built-in SpottyPlaylist GitHub Releases feed.",
                    palette,
                );
                ui.add_space(6.0_f32);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut state.settings.updater_manifest_url)
                            .desired_width(420.0_f32)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("https://api.github.com/repos/DEADALWAYS-4545/SpottyPlaylist/releases/latest"),
                    )
                    .changed()
                {
                    state.settings_dirty = true;
                }
            });
    });

    ui.add_space(14.0_f32);
    card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        section_title(
            ui,
            &format!("What's New in v{}", env!("CARGO_PKG_VERSION")),
            palette,
        );
        ui.add_space(6.0_f32);
        sub_card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(crate::updater::CURRENT_RELEASE_NOTES)
                    .size(12.5_f32)
                    .color(palette.text_secondary),
            );
        });
    });

    if let Some(upd) = state.status.available_update.clone() {
        ui.add_space(14.0_f32);
        card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                section_title(ui, &format!("Version {} Available", upd.version), palette);
                if upd.sha256.is_some() {
                    pill_badge(
                        ui,
                        "●",
                        "SHA-256 VERIFIED",
                        palette.success,
                        palette.success_soft,
                        palette.success,
                    );
                }
            });
            if !upd.notes.trim().is_empty() {
                ui.add_space(6.0_f32);
                sub_card_frame(palette).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(RichText::new(&upd.notes).color(palette.text_secondary));
                });
            }
            ui.add_space(10.0_f32);
            if state.update_downloading {
                muted_caption(
                    ui,
                    "Downloading and installing update — app will restart automatically...",
                    palette,
                );
            } else if primary_button(
                ui,
                "Update & Restart",
                "Download update silently, verify checksum, apply, and restart SpottyPlaylist automatically",
                palette,
            )
            .clicked()
            {
                state.update_downloading = true;
                send(UiCommand::DownloadAndInstallUpdate { update: upd });
            }
        });
    }
}
