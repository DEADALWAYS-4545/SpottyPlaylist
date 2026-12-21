use egui::{Key, Margin, RichText, Ui};

use crate::types::{DuplicateReason, UiCommand};
use crate::ui::a11y::{
    accessible_button, danger_button, duplicate_reason_badge, pill_badge, primary_button,
    success_button,
};
use crate::ui::state::UiState;
use crate::ui::theme::{
    card_frame, compact_card_frame, mono_text, muted_caption, selected_card_frame, sub_card_frame,
    AppPalette,
};

/// Approval Queue screen featuring elevated side-by-side duplicate cards and clean empty state.
pub fn show(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    // Compact filter bar
    compact_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            muted_caption(ui, "FILTER BY", palette);
            egui::ComboBox::from_id_salt("approval_pl_filter")
                .selected_text(
                    state
                        .approval_playlist_filter
                        .as_deref()
                        .and_then(|id| {
                            state
                                .playlists
                                .iter()
                                .find(|p| p.playlist_id == id)
                                .map(|p| p.name.as_str())
                        })
                        .unwrap_or("All Playlists"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.approval_playlist_filter, None, "All Playlists");
                    for pl in &state.playlists {
                        ui.selectable_value(
                            &mut state.approval_playlist_filter,
                            Some(pl.playlist_id.clone()),
                            &pl.name,
                        );
                    }
                });

            egui::ComboBox::from_id_salt("approval_reason_filter")
                .selected_text(
                    state
                        .approval_reason_filter
                        .map(|r| r.as_str())
                        .unwrap_or("All Reasons"),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.approval_reason_filter, None, "All Reasons");
                    ui.selectable_value(
                        &mut state.approval_reason_filter,
                        Some(DuplicateReason::ExactTrackId),
                        "TRACK_ID",
                    );
                    ui.selectable_value(
                        &mut state.approval_reason_filter,
                        Some(DuplicateReason::IsrcMatch),
                        "ISRC",
                    );
                    ui.selectable_value(
                        &mut state.approval_reason_filter,
                        Some(DuplicateReason::TitleArtistMatch),
                        "TITLE_ARTIST",
                    );
                });

            if (state.approval_playlist_filter.is_some() || state.approval_reason_filter.is_some())
                && ui.button("Clear Filters").clicked()
            {
                state.approval_playlist_filter = None;
                state.approval_reason_filter = None;
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if primary_button(
                    ui,
                    "↻ Sync Cache",
                    "Sync existing Spotify playlist items for dedup",
                    palette,
                )
                .clicked()
                {
                    send(UiCommand::SyncAllRoutedPlaylists);
                }
                if accessible_button(
                    ui,
                    "↻ Refresh",
                    "Reload pending approvals from SQLite",
                )
                .clicked()
                {
                    send(UiCommand::RefreshApprovals);
                }
                if accessible_button(
                    ui,
                    "Catch-Up",
                    "Run downtime catch-up sweep across mapped channels",
                )
                .clicked()
                {
                    send(UiCommand::RunCatchUpNow);
                }
            });
        });
    });

    ui.add_space(12.0_f32);

    let visible_ids: Vec<i64> = state
        .filtered_approvals()
        .iter()
        .map(|v| v.approval_id)
        .collect();

    if visible_ids.is_empty() {
        ui.add_space(28.0_f32);
        let box_w = ui.available_width().min(480.0_f32);
        let pad = ((ui.available_width() - box_w) * 0.5_f32).max(0.0_f32);
        ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(box_w);
                card_frame(palette).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.vertical_centered(|ui| {
                        pill_badge(
                            ui,
                            "✓",
                            "ALL CLEAR",
                            palette.success,
                            palette.success_soft,
                            palette.success,
                        );
                        ui.add_space(10.0_f32);
                        ui.label(
                            RichText::new("No duplicates waiting for review")
                                .size(17.0_f32)
                                .strong()
                                .color(palette.text_primary),
                        );
                        ui.add_space(4.0_f32);
                        muted_caption(
                            ui,
                            "Clean track drops are added automatically to Spotify. Suspected duplicates flagged by Track ID, ISRC, or Title + Artist will appear here.",
                            palette,
                        );
                    });
                });
            });
        });
        return;
    }

    if state.selected_approval_idx >= visible_ids.len() {
        state.selected_approval_idx = visible_ids.len().saturating_sub(1);
    }

    // Keyboard triage (when no text input has focus).
    if !ui.ctx().wants_keyboard_input() {
        let mut action: Option<(i64, bool)> = None;
        ui.ctx().input(|inp| {
            if inp.key_pressed(Key::J) || inp.key_pressed(Key::ArrowDown) {
                if state.selected_approval_idx + 1 < visible_ids.len() {
                    state.selected_approval_idx += 1;
                }
            } else if (inp.key_pressed(Key::K) || inp.key_pressed(Key::ArrowUp))
                && state.selected_approval_idx > 0
            {
                state.selected_approval_idx -= 1;
            } else if inp.key_pressed(Key::A) {
                action = Some((visible_ids[state.selected_approval_idx], true));
            } else if inp.key_pressed(Key::R) {
                action = Some((visible_ids[state.selected_approval_idx], false));
            }
        });
        if let Some((approval_id, approve)) = action {
            let note = state
                .approval_notes
                .remove(&approval_id)
                .filter(|s| !s.trim().is_empty());
            send(UiCommand::ResolveApproval {
                approval_id,
                approve,
                note,
            });
        }
    }

    let items: Vec<_> = state.filtered_approvals().into_iter().cloned().collect();
    let mut pending_resolve: Option<(i64, bool)> = None;

    egui::ScrollArea::vertical().show(ui, |ui| {
        for (idx, item) in items.iter().enumerate() {
            let selected = idx == state.selected_approval_idx;
            let frame = if selected {
                selected_card_frame(palette)
            } else {
                card_frame(palette)
            };

            frame.show(ui, |ui| {
                ui.set_min_width(ui.available_width());

                // Card header
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(
                            selected,
                            RichText::new(format!(
                                "{} — {}",
                                item.submitted_title, item.submitted_primary_artist
                            ))
                            .size(15.5_f32)
                            .strong()
                            .color(palette.text_primary),
                        )
                        .clicked()
                    {
                        state.selected_approval_idx = idx;
                    }
                    duplicate_reason_badge(ui, item.duplicate_reason, palette);
                    if let Some(score) = item.similarity_score {
                        if score < 0.999 {
                            pill_badge(
                                ui,
                                "",
                                &format!("{:.0}% match", score * 100.0),
                                palette.info,
                                palette.info_soft,
                                palette.info,
                            );
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        muted_caption(ui, item.submitted_at.chars().take(19).collect::<String>(), palette);
                        pill_badge(
                            ui,
                            "",
                            item.source.as_str(),
                            palette.text_secondary,
                            palette.surface_elevated,
                            palette.border,
                        );
                    });
                });

                muted_caption(
                    ui,
                    format!(
                        "Target playlist: {}   ·   Submitted by: {} ({})",
                        item.target_playlist_name,
                        if item.submitter_name.trim().is_empty() {
                            "—"
                        } else {
                            item.submitter_name.as_str()
                        },
                        item.submitter_platform.short_badge()
                    ),
                    palette,
                );
                ui.add_space(10.0_f32);

                // Side-by-side comparison sub-cards
                ui.columns(2, |cols| {
                    sub_card_frame(palette).show(&mut cols[0], |ui| {
                        ui.set_min_width(ui.available_width());
                        pill_badge(
                            ui,
                            "→",
                            "SUBMITTED TRACK",
                            palette.accent,
                            palette.accent_soft,
                            palette.accent,
                        );
                        ui.add_space(6.0_f32);
                        ui.label(
                            RichText::new(&item.submitted_title)
                                .strong()
                                .size(14.0_f32),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                item.submitted_primary_artist, item.submitted_album_name
                            ))
                            .color(palette.text_secondary),
                        );
                        ui.add_space(4.0_f32);
                        mono_text(ui, format!("ID:   {}", item.submitted_track_id), palette);
                        mono_text(
                            ui,
                            format!(
                                "ISRC: {}",
                                item.submitted_isrc.as_deref().unwrap_or("—")
                            ),
                            palette,
                        );
                    });

                    sub_card_frame(palette).show(&mut cols[1], |ui| {
                        ui.set_min_width(ui.available_width());
                        pill_badge(
                            ui,
                            "◎",
                            if item.matched_history_id.is_some() {
                                "EXISTING MATCH (HISTORY)"
                            } else {
                                "EXISTING MATCH (SPOTIFY CACHE)"
                            },
                            palette.warning,
                            palette.warning_soft,
                            palette.warning,
                        );
                        ui.add_space(6.0_f32);
                        ui.label(
                            RichText::new(&item.matched_title)
                                .strong()
                                .size(14.0_f32),
                        );
                        ui.label(
                            RichText::new(&item.matched_artist)
                                .color(palette.text_secondary),
                        );
                        ui.add_space(4.0_f32);
                        mono_text(ui, format!("ID:   {}", item.matched_track_id), palette);
                        mono_text(
                            ui,
                            format!("ISRC: {}", item.matched_isrc.as_deref().unwrap_or("—")),
                            palette,
                        );
                    });
                });

                ui.add_space(12.0_f32);
                ui.horizontal_wrapped(|ui| {
                    if success_button(
                        ui,
                        "✓  Approve & Add",
                        &format!("Approve and add {} to Spotify", item.submitted_title),
                        palette,
                    )
                    .clicked()
                    {
                        pending_resolve = Some((item.approval_id, true));
                    }
                    if danger_button(
                        ui,
                        "✕  Reject",
                        &format!("Reject duplicate {}", item.submitted_title),
                        palette,
                    )
                    .clicked()
                    {
                        pending_resolve = Some((item.approval_id, false));
                    }
                    let note = state.approval_notes.entry(item.approval_id).or_default();
                    ui.add(
                        egui::TextEdit::singleline(note)
                            .desired_width(240.0_f32)
                            .margin(Margin::symmetric(10, 6))
                            .hint_text("Optional moderator note..."),
                    );
                });
            });
            ui.add_space(12.0_f32);
        }
    });

    if let Some((approval_id, approve)) = pending_resolve {
        let note = state
            .approval_notes
            .remove(&approval_id)
            .filter(|s| !s.trim().is_empty());
        send(UiCommand::ResolveApproval {
            approval_id,
            approve,
            note,
        });
    }
}
