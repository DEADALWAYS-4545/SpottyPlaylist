use egui::{Margin, RichText, Ui};

use crate::types::{NewRoutingRule, RoutingMode, UiCommand};
use crate::ui::a11y::{accessible_button, danger_button, pill_badge, primary_button};
use crate::ui::state::{RoutingRuleDraft, UiState};
use crate::ui::theme::{card_frame, mono_text, muted_caption, section_title, AppPalette};

/// Routing Rules screen with clean visual rule cards, searchable playlist dropdown,
/// and inline Create/Edit form.
pub fn show(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        // Add / Edit Rule Card
        card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = if state.routing_draft.editing_id.is_some() {
                "Edit Routing Rule"
            } else {
                "Create Routing Rule"
            };
            ui.horizontal(|ui| {
                section_title(ui, title, palette);
                if state.routing_draft.editing_id.is_some() {
                    pill_badge(
                        ui,
                        "✎",
                        "EDITING",
                        palette.info,
                        palette.info_soft,
                        palette.info,
                    );
                }
            });
            ui.add_space(8.0_f32);

            egui::Grid::new("routing_form_grid")
                .num_columns(2)
                .spacing([16.0_f32, 10.0_f32])
                .show(ui, |ui| {
                    ui.label("Discord Channel ID");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.routing_draft.discord_channel_id)
                            .desired_width(240.0_f32)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("Numeric snowflake ID"),
                    );
                    ui.end_row();

                    ui.label("Channel Display Label");
                    ui.add(
                        egui::TextEdit::singleline(&mut state.routing_draft.discord_channel_name)
                            .desired_width(240.0_f32)
                            .margin(Margin::symmetric(10, 7))
                            .hint_text("e.g. #music-drops"),
                    );
                    ui.end_row();

                    ui.label("Routing Mode");
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(
                            &mut state.routing_draft.rule_mode,
                            RoutingMode::OneToOne,
                            "1:1",
                        );
                        ui.selectable_value(
                            &mut state.routing_draft.rule_mode,
                            RoutingMode::Broadcast,
                            "Broadcast",
                        );
                        ui.selectable_value(
                            &mut state.routing_draft.rule_mode,
                            RoutingMode::Prefix,
                            "Tag / Prefix",
                        );
                    });
                    ui.end_row();

                    if state.routing_draft.rule_mode == RoutingMode::Prefix {
                        ui.label("Fallback Rule");
                        ui.checkbox(
                            &mut state.routing_draft.is_fallback,
                            "Use when no tag prefix matches",
                        );
                        ui.end_row();

                        if !state.routing_draft.is_fallback {
                            ui.label("Tag Prefix");
                            ui.add(
                                egui::TextEdit::singleline(&mut state.routing_draft.prefix)
                                    .desired_width(140.0_f32)
                                    .margin(Margin::symmetric(10, 7))
                                    .hint_text("!rock"),
                            );
                            ui.end_row();
                        }
                    }

                    ui.label("Target Playlist");
                    ui.horizontal_wrapped(|ui| {
                        let selected_label = state
                            .playlists
                            .iter()
                            .find(|p| p.playlist_id == state.routing_draft.target_playlist_id)
                            .map(|p| format!("{} ({} items)", p.name, p.item_count))
                            .unwrap_or_else(|| {
                                if state.routing_draft.target_playlist_id.is_empty() {
                                    "Search & pick playlist...".to_string()
                                } else {
                                    state.routing_draft.target_playlist_id.clone()
                                }
                            });

                        // Searchable Spotify playlist dropdown
                        egui::ComboBox::from_id_salt("routing_playlist_dropdown")
                            .selected_text(selected_label)
                            .width(270.0_f32)
                            .show_ui(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut state.routing_draft.playlist_search,
                                    )
                                    .desired_width(240.0_f32)
                                    .hint_text("Type to filter playlists..."),
                                );
                                ui.separator();
                                let q = state
                                    .routing_draft
                                    .playlist_search
                                    .trim()
                                    .to_lowercase();
                                let mut matched_any = false;
                                for pl in &state.playlists {
                                    if !q.is_empty() && !pl.name.to_lowercase().contains(&q) {
                                        continue;
                                    }
                                    matched_any = true;
                                    if ui
                                        .selectable_label(
                                            state.routing_draft.target_playlist_id
                                                == pl.playlist_id,
                                            format!("{} ({} items)", pl.name, pl.item_count),
                                        )
                                        .clicked()
                                    {
                                        state.routing_draft.target_playlist_id =
                                            pl.playlist_id.clone();
                                        state.routing_draft.target_playlist_name = pl.name.clone();
                                        state.routing_draft.playlist_search.clear();
                                    }
                                }
                                if !matched_any {
                                    muted_caption(ui, "No matching playlists", palette);
                                }
                            });

                        ui.add(
                            egui::TextEdit::singleline(&mut state.routing_draft.target_playlist_id)
                                .desired_width(185.0_f32)
                                .margin(Margin::symmetric(10, 7))
                                .hint_text("or paste playlist ID"),
                        );
                    });
                    ui.end_row();

                    ui.label("Priority & State");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut state.routing_draft.priority)
                                .range(0..=1000)
                                .prefix("prio "),
                        );
                        ui.checkbox(&mut state.routing_draft.enabled, "Enabled");
                    });
                    ui.end_row();
                });

            ui.add_space(12.0_f32);
            ui.horizontal(|ui| {
                if primary_button(ui, "Save Rule", "Save routing rule to SQLite", palette).clicked()
                {
                    if let Err(msg) = validate_and_save_rule(state, send) {
                        state.push_toast("warn", msg);
                    }
                }
                if state.routing_draft.editing_id.is_some()
                    && accessible_button(ui, "Cancel", "Cancel editing routing rule").clicked()
                {
                    state.routing_draft = RoutingRuleDraft::default();
                }
            });
        });

        ui.add_space(16.0_f32);
        ui.horizontal(|ui| {
            section_title(ui, &format!("Active Rules ({})", state.routing_rules.len()), palette);
        });
        ui.add_space(6.0_f32);

        if state.routing_rules.is_empty() {
            card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("No routing rules configured yet")
                            .strong()
                            .color(palette.text_secondary),
                    );
                    muted_caption(
                        ui,
                        "Create your first rule above to map a Discord channel to a Spotify playlist.",
                        palette,
                    );
                });
            });
        }

        let rules = state.routing_rules.clone();
        for rule in rules {
            card_frame(palette).inner_margin(Margin::symmetric(16, 13)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    // Mode badge (1:1 / Broadcast / Tag)
                    let (m_label, m_fg, m_bg) = match rule.rule_mode {
                        RoutingMode::OneToOne => ("1:1", palette.info, palette.info_soft),
                        RoutingMode::Broadcast => ("BROADCAST", palette.warning, palette.warning_soft),
                        RoutingMode::Prefix => {
                            if rule.is_fallback {
                                ("FALLBACK", palette.muted, palette.surface_elevated)
                            } else {
                                ("TAG", palette.accent, palette.accent_soft)
                            }
                        }
                    };
                    pill_badge(
                        ui,
                        if rule.enabled { "●" } else { "○" },
                        m_label,
                        if rule.enabled { m_fg } else { palette.muted },
                        if rule.enabled { m_bg } else { palette.surface_alt },
                        if rule.enabled { m_fg } else { palette.border },
                    );

                    let ch_label = if rule.discord_channel_name.is_empty() {
                        format!("#{}", rule.discord_channel_id)
                    } else if rule.discord_channel_name.starts_with('#') {
                        rule.discord_channel_name.clone()
                    } else {
                        format!("#{}", rule.discord_channel_name)
                    };
                    ui.label(RichText::new(ch_label).size(14.5_f32).strong());

                    if rule.rule_mode == RoutingMode::Prefix && !rule.is_fallback {
                        let tag_txt = rule.prefix.clone().unwrap_or_default();
                        pill_badge(
                            ui,
                            "",
                            &tag_txt,
                            palette.accent,
                            palette.accent_soft,
                            palette.accent,
                        );
                    }

                    ui.label(RichText::new("→").strong().color(palette.muted));
                    let pl_display = if rule.target_playlist_name.is_empty() {
                        &rule.target_playlist_id
                    } else {
                        &rule.target_playlist_name
                    };
                    ui.label(RichText::new(pl_display).size(14.5_f32).strong().color(palette.text_primary));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if danger_button(
                            ui,
                            "Delete",
                            &format!("Delete rule {}", rule.id),
                            palette,
                        )
                        .clicked()
                        {
                            send(UiCommand::DeleteRoutingRule { id: rule.id });
                        }
                        if accessible_button(
                            ui,
                            "Sync Cache",
                            "Sync playlist items cache for dedup",
                        )
                        .clicked()
                        {
                            send(UiCommand::SyncPlaylistItems {
                                playlist_id: rule.target_playlist_id.clone(),
                            });
                        }
                        if accessible_button(ui, "Edit", &format!("Edit rule {}", rule.id)).clicked()
                        {
                            state.routing_draft = RoutingRuleDraft {
                                editing_id: Some(rule.id),
                                discord_guild_id: rule.discord_guild_id.clone().unwrap_or_default(),
                                discord_channel_id: rule.discord_channel_id.clone(),
                                discord_channel_name: rule.discord_channel_name.clone(),
                                rule_mode: rule.rule_mode,
                                prefix: rule.prefix.clone().unwrap_or_default(),
                                is_fallback: rule.is_fallback,
                                target_playlist_id: rule.target_playlist_id.clone(),
                                target_playlist_name: rule.target_playlist_name.clone(),
                                priority: rule.priority,
                                enabled: rule.enabled,
                                playlist_search: String::new(),
                            };
                        }
                    });
                });
                ui.add_space(2.0_f32);
                mono_text(
                    ui,
                    format!(
                        "Channel {}  ·  Playlist {}  ·  Priority {}",
                        rule.discord_channel_id, rule.target_playlist_id, rule.priority
                    ),
                    palette,
                );
            });
            ui.add_space(8.0_f32);
        }
    });

    // Polished Create New Spotify Playlist Modal
    if state.create_playlist_modal.open {
        let mut keep_open = true;
        egui::Window::new("Create New Spotify Playlist")
            .collapsible(false)
            .resizable(false)
            .open(&mut keep_open)
            .show(ui.ctx(), |ui| {
                muted_caption(
                    ui,
                    "Creates a new playlist on the host Spotify account via POST /v1/me/playlists.",
                    palette,
                );
                ui.add_space(10.0_f32);
                egui::Grid::new("create_pl_grid")
                    .num_columns(2)
                    .spacing([12.0_f32, 8.0_f32])
                    .show(ui, |ui| {
                        ui.label("Playlist Name");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.create_playlist_modal.name)
                                .desired_width(260.0_f32)
                                .margin(Margin::symmetric(10, 7))
                                .hint_text("e.g. Community Friday Mix"),
                        );
                        ui.end_row();
                        ui.label("Description");
                        ui.add(
                            egui::TextEdit::singleline(&mut state.create_playlist_modal.description)
                                .desired_width(260.0_f32)
                                .margin(Margin::symmetric(10, 7))
                                .hint_text("Optional description"),
                        );
                        ui.end_row();
                        ui.label("Visibility");
                        ui.checkbox(
                            &mut state.create_playlist_modal.public,
                            "Make playlist public",
                        );
                        ui.end_row();
                    });
                ui.add_space(12.0_f32);
                ui.horizontal(|ui| {
                    if primary_button(
                        ui,
                        "Create Playlist",
                        "Create Spotify playlist",
                        palette,
                    )
                    .clicked()
                    {
                        let name = state.create_playlist_modal.name.trim().to_string();
                        if name.is_empty() {
                            state.push_toast("warn", "Playlist name cannot be empty.");
                        } else {
                            let desc = state.create_playlist_modal.description.trim();
                            send(UiCommand::CreateSpotifyPlaylist {
                                name,
                                description: if desc.is_empty() {
                                    None
                                } else {
                                    Some(desc.to_string())
                                },
                                public: state.create_playlist_modal.public,
                            });
                            state.create_playlist_modal.open = false;
                        }
                    }
                    if accessible_button(ui, "Cancel", "Cancel creating playlist").clicked() {
                        state.create_playlist_modal.open = false;
                    }
                });
            });
        if !keep_open {
            state.create_playlist_modal.open = false;
        }
    }
}

fn validate_and_save_rule(state: &mut UiState, send: &dyn Fn(UiCommand)) -> Result<(), String> {
    let channel_id = state.routing_draft.discord_channel_id.trim();
    if channel_id.parse::<u64>().is_err() {
        return Err("Discord Channel ID must be a valid numeric snowflake.".to_string());
    }
    let playlist_id = state.routing_draft.target_playlist_id.trim();
    if playlist_id.is_empty() {
        return Err("Select or enter a target Spotify playlist ID.".to_string());
    }
    let prefix = if state.routing_draft.rule_mode == RoutingMode::Prefix
        && !state.routing_draft.is_fallback
    {
        let p = state.routing_draft.prefix.trim();
        if p.is_empty() || p.chars().any(char::is_whitespace) {
            return Err("Prefix must be non-empty and contain no spaces (e.g. !rock).".to_string());
        }
        Some(p.to_lowercase())
    } else {
        None
    };

    let playlist_name = if state.routing_draft.target_playlist_name.trim().is_empty() {
        state
            .playlists
            .iter()
            .find(|p| p.playlist_id == playlist_id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| playlist_id.to_string())
    } else {
        state.routing_draft.target_playlist_name.trim().to_string()
    };

    let rule = NewRoutingRule {
        discord_guild_id: {
            let g = state.routing_draft.discord_guild_id.trim();
            if g.is_empty() {
                None
            } else {
                Some(g.to_string())
            }
        },
        discord_channel_id: channel_id.to_string(),
        discord_channel_name: state.routing_draft.discord_channel_name.trim().to_string(),
        rule_mode: state.routing_draft.rule_mode,
        prefix,
        is_fallback: state.routing_draft.rule_mode == RoutingMode::Prefix
            && state.routing_draft.is_fallback,
        target_playlist_id: playlist_id.to_string(),
        target_playlist_name: playlist_name,
        priority: state.routing_draft.priority,
        enabled: state.routing_draft.enabled,
    };

    send(UiCommand::UpsertRoutingRule {
        id: state.routing_draft.editing_id,
        rule,
    });
    state.routing_draft = RoutingRuleDraft::default();
    Ok(())
}
