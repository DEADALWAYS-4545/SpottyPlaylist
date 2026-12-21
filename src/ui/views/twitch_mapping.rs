use egui::{Margin, RichText, Stroke, Ui};

use crate::types::{TwitchCommandRule, TwitchRewardRule, TwitchRolePolicy, UiCommand};
use crate::ui::a11y::{
    accessible_button, danger_button, pill_badge, primary_button, setting_row, status_pill,
};
use crate::ui::state::{AppView, SettingsTab, UiState};
use crate::ui::theme::{card_frame, muted_caption, section_title, sub_card_frame, AppPalette};
use crate::ui::views::settings::multi_playlist_picker;

/// Dedicated **Twitch Mapping** screen supporting:
/// - **Multiple Channel Points reward rules**, each mapped to one or more Spotify playlists
/// - **Multiple Chat Command rules**, each mapped to one or more Spotify playlists
pub fn show(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    let broadcaster_connected = !state.settings.twitch_refresh_token.trim().is_empty()
        && !state.settings.twitch_channel_login.trim().is_empty();
    let bot_connected = !state.settings.twitch_bot_refresh_token.trim().is_empty()
        && !state.settings.twitch_bot_login.trim().is_empty();

    let scroll_h = (ui.available_height() - 62.0_f32).max(160.0_f32);
    egui::ScrollArea::vertical()
        .max_height(scroll_h)
        .show(ui, |ui| {
            // Friendly account status bar with jump to Settings -> Twitch
            card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    section_title(ui, "Connected Accounts", palette);
                    if broadcaster_connected {
                        pill_badge(
                            ui,
                            "●",
                            &format!("Broadcaster: #{}", state.settings.twitch_channel_login),
                            palette.success,
                            palette.success_soft,
                            palette.success,
                        );
                    } else {
                        pill_badge(
                            ui,
                            "○",
                            "Broadcaster: Not Signed In",
                            palette.warning,
                            palette.warning_soft,
                            palette.warning,
                        );
                    }
                    if bot_connected {
                        pill_badge(
                            ui,
                            "●",
                            &format!("Bot: #{}", state.settings.twitch_bot_login),
                            palette.info,
                            palette.info_soft,
                            palette.info,
                        );
                    } else {
                        pill_badge(
                            ui,
                            "○",
                            "Bot: Using Broadcaster",
                            palette.muted,
                            palette.surface_elevated,
                            palette.border,
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if accessible_button(
                            ui,
                            "Manage Accounts",
                            "Open Settings → Twitch to sign in as Broadcaster or Bot",
                        )
                        .clicked()
                        {
                            state.settings_tab = SettingsTab::Twitch;
                            state.active_view = AppView::Settings;
                        }
                    });
                });
            });

            ui.add_space(14.0_f32);

            // Multi-Channel-Points Reward Rules Card
            card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    section_title(ui, "Channel Points Reward Rules (EventSub)", palette);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(
                            ui,
                            "+ Add Reward Rule",
                            "Map another Channel Points reward to one or more Spotify playlists",
                            palette,
                        )
                        .clicked()
                        {
                            state.settings.twitch_reward_rules.push(TwitchRewardRule {
                                enabled: true,
                                reward_filter: String::new(),
                                reward_title: String::new(),
                                playlists: Vec::new(),
                            });
                            state.settings_dirty = true;
                        }
                        if state.twitch_rewards_loading {
                            muted_caption(ui, "Fetching...", palette);
                        } else if accessible_button(
                            ui,
                            "↻ Fetch Rewards",
                            "Load custom Channel Points rewards from the Broadcaster account",
                        )
                        .clicked()
                        {
                            state.twitch_rewards_loading = true;
                            state.twitch_rewards_error = None;
                            send(UiCommand::FetchTwitchRewards);
                        }
                    });
                });
                muted_caption(
                    ui,
                    "Create as many rules as you need — e.g. 'Add Rock Song' → Rock + Stream Mix, 'Add Chill Song' → Chill.",
                    palette,
                );
                ui.add_space(8.0_f32);

                setting_row(
                    ui,
                    "Listen for Channel Points redemptions",
                    Some("Requires the Broadcaster's Twitch Affiliate/Partner account."),
                    palette,
                    |ui| {
                        if ui
                            .checkbox(&mut state.settings.twitch_rewards_enabled, "")
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                    },
                );
                setting_row(
                    ui,
                    "Auto-fulfill / refund redemptions",
                    Some("Marks FULFILLED on add, CANCELED if no valid Spotify track link is found."),
                    palette,
                    |ui| {
                        if ui
                            .checkbox(&mut state.settings.twitch_auto_update_redemption, "")
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                    },
                );

                if let Some(err) = &state.twitch_rewards_error {
                    ui.add_space(6.0_f32);
                    status_pill(ui, "▲", err, palette.danger);
                }

                ui.add_space(10.0_f32);
                if state.settings.twitch_reward_rules.is_empty() {
                    muted_caption(
                        ui,
                        "No reward rules yet. Click '+ Add Reward Rule' to link a Channel Points reward to Spotify playlist(s).",
                        palette,
                    );
                } else {
                    let mut remove_idx: Option<usize> = None;
                    let rewards_snapshot = state.twitch_rewards.clone();
                    for idx in 0..state.settings.twitch_reward_rules.len() {
                        let rule = &mut state.settings.twitch_reward_rules[idx];
                        sub_card_frame(palette).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut rule.enabled, "").changed() {
                                    state.settings_dirty = true;
                                }
                                ui.label(
                                    RichText::new(format!("Reward Rule #{}", idx + 1))
                                        .strong()
                                        .color(palette.text_primary),
                                );
                                if !rule.reward_title.is_empty() {
                                    pill_badge(
                                        ui,
                                        "★",
                                        &rule.reward_title,
                                        palette.info,
                                        palette.info_soft,
                                        palette.info,
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if danger_button(
                                            ui,
                                            "Remove",
                                            &format!("Delete reward rule {}", idx + 1),
                                            palette,
                                        )
                                        .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    },
                                );
                            });

                            ui.add_space(6.0_f32);
                            let selected_reward = rewards_snapshot.iter().find(|r| {
                                r.id == rule.reward_filter
                                    || (!rule.reward_filter.trim().is_empty()
                                        && r.title
                                            .eq_ignore_ascii_case(rule.reward_filter.trim()))
                            });

                            egui::Grid::new(format!("tw_reward_rule_grid_{idx}"))
                                .num_columns(2)
                                .spacing([16.0_f32, 8.0_f32])
                                .show(ui, |ui| {
                                    ui.label("Assign Reward");
                                    let combo_label = if rule.reward_filter.trim().is_empty() {
                                        "All rewards (blank filter)".to_string()
                                    } else if let Some(r) = selected_reward {
                                        format!("{} ({} pts)", r.title, r.cost)
                                    } else {
                                        rule.reward_filter.clone()
                                    };
                                    egui::ComboBox::from_id_salt(format!(
                                        "tw_reward_rule_picker_{idx}"
                                    ))
                                    .width(300.0_f32)
                                    .selected_text(combo_label)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_label(
                                                rule.reward_filter.trim().is_empty(),
                                                "All rewards (blank filter)",
                                            )
                                            .clicked()
                                        {
                                            rule.reward_filter.clear();
                                            rule.reward_title.clear();
                                            state.settings_dirty = true;
                                        }
                                        if rewards_snapshot.is_empty() {
                                            ui.label(
                                                RichText::new(
                                                    "Click 'Fetch Rewards' to load from Twitch.",
                                                )
                                                .small()
                                                .color(palette.muted),
                                            );
                                        }
                                        for r in &rewards_snapshot {
                                            let tag = if r.is_user_input_required {
                                                "text OK"
                                            } else {
                                                "NO text input"
                                            };
                                            let label =
                                                format!("{} ({} pts · {tag})", r.title, r.cost);
                                            if ui
                                                .selectable_label(
                                                    rule.reward_filter == r.id,
                                                    label,
                                                )
                                                .clicked()
                                            {
                                                rule.reward_filter = r.id.clone();
                                                rule.reward_title = r.title.clone();
                                                state.settings_dirty = true;
                                            }
                                        }
                                    });
                                    ui.end_row();

                                    ui.label("Manual Filter");
                                    if ui
                                        .add(
                                            egui::TextEdit::singleline(&mut rule.reward_filter)
                                                .desired_width(300.0_f32)
                                                .margin(Margin::symmetric(10, 6))
                                                .hint_text("Reward ID or exact title"),
                                        )
                                        .changed()
                                    {
                                        // Keep the badge title in sync with manual edits.
                                        let trimmed = rule.reward_filter.trim();
                                        rule.reward_title = rewards_snapshot
                                            .iter()
                                            .find(|r| {
                                                r.id == trimmed
                                                    || (!trimmed.is_empty()
                                                        && r.title.eq_ignore_ascii_case(trimmed))
                                            })
                                            .map(|r| r.title.clone())
                                            .unwrap_or_default();
                                        state.settings_dirty = true;
                                    }
                                    ui.end_row();
                                });

                            if let Some(r) = selected_reward {
                                if !r.is_user_input_required {
                                    ui.add_space(4.0_f32);
                                    status_pill(
                                        ui,
                                        "▲",
                                        "Turn ON 'Require Viewer to Enter Text' in Twitch Dashboard so viewers can paste Spotify links.",
                                        palette.warning,
                                    );
                                }
                            }

                            ui.add_space(6.0_f32);
                            ui.label(RichText::new("Target Spotify Playlists").strong());
                            if multi_playlist_picker(
                                ui,
                                &format!("tw_reward_rule_pls_{idx}"),
                                &state.playlists,
                                &mut state.twitch_rewards_pl_search,
                                &mut rule.playlists,
                                palette,
                            ) {
                                state.settings_dirty = true;
                            }
                        });
                        ui.add_space(8.0_f32);
                    }
                    if let Some(idx) = remove_idx {
                        state.settings.twitch_reward_rules.remove(idx);
                        state.settings_dirty = true;
                    }
                }
            });

            ui.add_space(14.0_f32);

            // Multi-Command Chat Rules Card
            card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    section_title(ui, "Chat Command Rules (IRC)", palette);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(
                            ui,
                            "+ Add Command Rule",
                            "Add another Twitch chat command (e.g. !rock, !chill)",
                            palette,
                        )
                        .clicked()
                        {
                            let has_sr = state
                                .settings
                                .twitch_command_rules
                                .iter()
                                .any(|r| r.command.trim().eq_ignore_ascii_case("!sr"));
                            state.settings.twitch_command_rules.push(TwitchCommandRule {
                                enabled: true,
                                command: if has_sr {
                                    String::new()
                                } else {
                                    "!sr".to_string()
                                },
                                role_policy: TwitchRolePolicy::Everyone,
                                playlists: Vec::new(),
                            });
                            state.settings_dirty = true;
                        }
                    });
                });
                muted_caption(
                    ui,
                    "Uses your optional Bot account for replies if signed in; otherwise uses the Broadcaster account.",
                    palette,
                );
                ui.add_space(8.0_f32);

                setting_row(
                    ui,
                    "Listen for Twitch chat commands",
                    Some("Lets viewers submit Spotify links using commands like !sr, !rock, !chill."),
                    palette,
                    |ui| {
                        if ui
                            .checkbox(&mut state.settings.twitch_chat_enabled, "")
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                    },
                );
                setting_row(
                    ui,
                    "Reply in Twitch chat",
                    Some("Posts a short confirmation or duplicate notice in chat."),
                    palette,
                    |ui| {
                        if ui
                            .checkbox(&mut state.settings.twitch_reply_in_chat, "")
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                    },
                );

                ui.add_space(6.0_f32);
                egui::Grid::new("tw_map_target_ch")
                    .num_columns(2)
                    .spacing([16.0_f32, 8.0_f32])
                    .show(ui, |ui| {
                        ui.label("Target Channel");
                        if ui
                            .add(
                                egui::TextEdit::singleline(
                                    &mut state.settings.twitch_target_channel,
                                )
                                .desired_width(220.0_f32)
                                .margin(Margin::symmetric(10, 6))
                                .hint_text("Blank = Broadcaster channel"),
                            )
                            .changed()
                        {
                            state.settings_dirty = true;
                        }
                        ui.end_row();
                    });

                ui.add_space(10.0_f32);
                if state.settings.twitch_command_rules.is_empty() {
                    muted_caption(
                        ui,
                        "No command rules yet. Click '+ Add Command Rule' to add !sr or custom commands.",
                        palette,
                    );
                } else {
                    let mut remove_idx: Option<usize> = None;
                    for idx in 0..state.settings.twitch_command_rules.len() {
                        let rule = &mut state.settings.twitch_command_rules[idx];
                        sub_card_frame(palette).show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut rule.enabled, "").changed() {
                                    state.settings_dirty = true;
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "Command Rule #{}",
                                        idx + 1
                                    ))
                                    .strong()
                                    .color(palette.text_primary),
                                );
                                if !rule.command.trim().is_empty() {
                                    pill_badge(
                                        ui,
                                        "",
                                        rule.command.trim(),
                                        palette.accent,
                                        palette.accent_soft,
                                        palette.accent,
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if danger_button(
                                            ui,
                                            "Remove",
                                            &format!("Delete command rule {}", idx + 1),
                                            palette,
                                        )
                                        .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    },
                                );
                            });

                            ui.add_space(6.0_f32);
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Command");
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut rule.command)
                                            .desired_width(110.0_f32)
                                            .margin(Margin::symmetric(10, 6))
                                            .hint_text("!sr"),
                                    )
                                    .changed()
                                {
                                    state.settings_dirty = true;
                                }
                                ui.add_space(12.0_f32);
                                ui.label("Who Can Request");
                                egui::ComboBox::from_id_salt(format!(
                                    "tw_cmd_rule_role_{idx}"
                                ))
                                .selected_text(rule.role_policy.label())
                                .show_ui(ui, |ui| {
                                    for role in [
                                        TwitchRolePolicy::Everyone,
                                        TwitchRolePolicy::Subscribers,
                                        TwitchRolePolicy::Vips,
                                        TwitchRolePolicy::Moderators,
                                        TwitchRolePolicy::Broadcaster,
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut rule.role_policy,
                                                role,
                                                role.label(),
                                            )
                                            .changed()
                                        {
                                            state.settings_dirty = true;
                                        }
                                    }
                                });
                            });

                            ui.add_space(6.0_f32);
                            ui.label(RichText::new("Target Spotify Playlists").strong());
                            if multi_playlist_picker(
                                ui,
                                &format!("tw_cmd_rule_pls_{idx}"),
                                &state.playlists,
                                &mut state.twitch_chat_pl_search,
                                &mut rule.playlists,
                                palette,
                            ) {
                                state.settings_dirty = true;
                            }
                        });
                        ui.add_space(8.0_f32);
                    }
                    if let Some(idx) = remove_idx {
                        state.settings.twitch_command_rules.remove(idx);
                        state.settings_dirty = true;
                    }
                }
            });
        });

    render_sticky_save_bar(ui, state, palette, send);
}

/// Shared sticky bottom Save bar used on both Settings and Twitch Mapping.
pub fn render_sticky_save_bar(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    ui.add_space(8.0_f32);
    ui.painter().hline(
        ui.available_rect_before_wrap().x_range(),
        ui.cursor().top(),
        Stroke::new(1.0_f32, palette.border),
    );
    ui.add_space(10.0_f32);
    ui.horizontal(|ui| {
        if state.auto_save_in_flight {
            muted_caption(ui, "Auto-saving...", palette);
        } else if state.settings_dirty {
            pill_badge(
                ui,
                "●",
                "Unsaved changes (auto-saves shortly)",
                palette.warning,
                palette.warning_soft,
                palette.warning,
            );
        } else if let Some(ref msg) = state.last_auto_save_msg {
            pill_badge(
                ui,
                "✓",
                msg,
                palette.success,
                palette.success_soft,
                palette.success,
            );
        } else {
            muted_caption(ui, "All changes saved.", palette);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if primary_button(
                ui,
                "✓ Save & Apply Settings",
                "Save immediately to SQLite and reload Discord/Spotify/Twitch services",
                palette,
            )
            .clicked()
            {
                state.settings_dirty = false;
                state.settings_dirty_since = None;
                state.auto_save_in_flight = false;
                send(UiCommand::SaveSettings {
                    draft: state.settings.clone(),
                    reload_services: true,
                });
            }
        });
    });
}
