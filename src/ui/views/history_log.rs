use egui::{Margin, RichText, Ui};
use egui_extras::{Column, TableBuilder};

use crate::types::{SpotifyAddState, SubmissionSource, SubmissionStatus, UiCommand};
use crate::ui::a11y::{accessible_button, pill_badge, primary_button};
use crate::ui::state::{source_label, status_label, UiState};
use crate::ui::theme::{card_frame, compact_card_frame, mono_text, muted_caption, AppPalette};

const PAGE_SIZE: i64 = 200;

/// Searchable, filterable History Log with roomy striped table and elevated detail card.
pub fn show(
    ui: &mut Ui,
    state: &mut UiState,
    palette: &AppPalette,
    send: &dyn Fn(UiCommand),
) {
    let mut filter_changed = false;

    // Compact rounded search + filter toolbar
    compact_card_frame(palette).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut state.history_filter.search)
                    .desired_width(250.0_f32)
                    .margin(Margin::symmetric(10, 6))
                    .hint_text("Search title, artist, album, ISRC, ID..."),
            );
            if resp.changed() {
                filter_changed = true;
            }

            egui::ComboBox::from_id_salt("hist_status_filter")
                .selected_text(
                    state
                        .history_filter
                        .status
                        .map(|s| format!("Status: {}", s.as_str()))
                        .unwrap_or_else(|| "Status: All".to_string()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut state.history_filter.status, None, "All")
                        .changed()
                    {
                        filter_changed = true;
                    }
                    for st in [
                        SubmissionStatus::Added,
                        SubmissionStatus::PendingApproval,
                        SubmissionStatus::Rejected,
                    ] {
                        if ui
                            .selectable_value(
                                &mut state.history_filter.status,
                                Some(st),
                                st.as_str(),
                            )
                            .changed()
                        {
                            filter_changed = true;
                        }
                    }
                });

            egui::ComboBox::from_id_salt("hist_source_filter")
                .selected_text(
                    state
                        .history_filter
                        .source
                        .map(|s| format!("Source: {}", s.as_str()))
                        .unwrap_or_else(|| "Source: All".to_string()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut state.history_filter.source, None, "All")
                        .changed()
                    {
                        filter_changed = true;
                    }
                    for src in [SubmissionSource::Live, SubmissionSource::Catchup] {
                        if ui
                            .selectable_value(
                                &mut state.history_filter.source,
                                Some(src),
                                src.as_str(),
                            )
                            .changed()
                        {
                            filter_changed = true;
                        }
                    }
                });

            egui::ComboBox::from_id_salt("hist_pl_filter")
                .selected_text(
                    state
                        .history_filter
                        .target_playlist_id
                        .as_deref()
                        .and_then(|id| {
                            state
                                .playlists
                                .iter()
                                .find(|p| p.playlist_id == id)
                                .map(|p| format!("Playlist: {}", p.name))
                        })
                        .unwrap_or_else(|| "Playlist: All".to_string()),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut state.history_filter.target_playlist_id, None, "All")
                        .changed()
                    {
                        filter_changed = true;
                    }
                    for pl in &state.playlists {
                        if ui
                            .selectable_value(
                                &mut state.history_filter.target_playlist_id,
                                Some(pl.playlist_id.clone()),
                                &pl.name,
                            )
                            .changed()
                        {
                            filter_changed = true;
                        }
                    }
                });

            if accessible_button(ui, "Reset", "Clear history filters").clicked() {
                state.history_filter = Default::default();
                filter_changed = true;
            }
        });
    });

    if filter_changed {
        state.history_page = 0;
        send(UiCommand::QueryHistory {
            filter: state.history_filter.clone(),
            limit: PAGE_SIZE,
            offset: 0,
        });
    }

    ui.add_space(12.0_f32);

    let rows = state.history_rows.clone();
    let has_detail = state.selected_history_entry().is_some();
    let reserved = if has_detail { 195.0_f32 } else { 58.0_f32 };
    let table_height = (ui.available_height() - reserved).max(160.0_f32);

    // Roomy striped table inside an elevated card
    card_frame(palette).inner_margin(Margin::same(10)).show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        if rows.is_empty() {
            ui.add_space(20.0_f32);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("No matching submissions").strong().color(palette.text_secondary));
                muted_caption(
                    ui,
                    "Drop a Spotify track link in a routed Discord channel or adjust your search filters.",
                    palette,
                );
            });
            ui.add_space(20.0_f32);
        } else {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .max_scroll_height(table_height)
                    .column(Column::initial(155.0_f32).at_least(120.0_f32))
                    .column(Column::remainder().at_least(160.0_f32))
                    .column(Column::initial(165.0_f32).at_least(110.0_f32))
                    .column(Column::initial(150.0_f32).at_least(100.0_f32))
                    .column(Column::initial(150.0_f32).at_least(110.0_f32))
                    .column(Column::initial(160.0_f32).at_least(130.0_f32))
                    .column(Column::initial(88.0_f32).at_least(70.0_f32))
                    .header(30.0_f32, |mut header| {
                        for col_name in [
                            "TIMESTAMP",
                            "TRACK",
                            "ARTIST",
                            "PLAYLIST",
                            "ADDED BY",
                            "STATUS",
                            "SOURCE",
                        ] {
                            header.col(|ui| {
                                ui.label(
                                    RichText::new(col_name)
                                        .size(11.0_f32)
                                        .strong()
                                        .color(palette.muted),
                                );
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(32.0_f32, rows.len(), |mut row| {
                            let entry = &rows[row.index()];
                            let is_sel = state.selected_history_id == Some(entry.id);
                            row.set_selected(is_sel);

                            row.col(|ui| {
                                let ts = entry.submitted_at.chars().take(19).collect::<String>();
                                if ui
                                    .selectable_label(
                                        is_sel,
                                        RichText::new(ts).monospace().size(11.5_f32),
                                    )
                                    .clicked()
                                {
                                    state.selected_history_id = Some(entry.id);
                                }
                            });
                            row.col(|ui| {
                                if ui
                                    .selectable_label(
                                        is_sel,
                                        RichText::new(&entry.title).strong(),
                                    )
                                    .clicked()
                                {
                                    state.selected_history_id = Some(entry.id);
                                }
                            });
                            row.col(|ui| {
                                ui.label(RichText::new(&entry.primary_artist).color(palette.text_secondary));
                            });
                            row.col(|ui| {
                                ui.label(&entry.target_playlist_name);
                            });
                            row.col(|ui| {
                                if entry.submitter_name.trim().is_empty() {
                                    muted_caption(ui, "—", palette);
                                } else {
                                    ui.horizontal(|ui| {
                                        pill_badge(
                                            ui,
                                            "",
                                            entry.submitter_platform.short_badge(),
                                            palette.info,
                                            palette.info_soft,
                                            palette.info,
                                        );
                                        ui.label(
                                            RichText::new(&entry.submitter_name)
                                                .color(palette.text_primary),
                                        );
                                    });
                                }
                            });
                            row.col(|ui| {
                                let (sym, txt) = status_label(entry.status);
                                let (fg, bg, label) =
                                    if entry.spotify_add_state == SpotifyAddState::Failed {
                                        (palette.danger, palette.danger_soft, "FAILED")
                                    } else {
                                        match entry.status {
                                            SubmissionStatus::Added => {
                                                (palette.success, palette.success_soft, txt)
                                            }
                                            SubmissionStatus::PendingApproval => {
                                                (palette.warning, palette.warning_soft, txt)
                                            }
                                            SubmissionStatus::Rejected => {
                                                (palette.danger, palette.danger_soft, txt)
                                            }
                                        }
                                    };
                                pill_badge(ui, sym, label, fg, bg, fg);
                            });
                            row.col(|ui| {
                                pill_badge(
                                    ui,
                                    "",
                                    source_label(entry.source),
                                    palette.text_secondary,
                                    palette.surface_elevated,
                                    palette.border,
                                );
                            });
                        });
                    });
            });
        }
    });

    ui.add_space(8.0_f32);
    ui.horizontal(|ui| {
        let total_pages =
            (state.history_total.max(0) as usize).div_ceil(PAGE_SIZE as usize).max(1);
        if ui
            .add_enabled(state.history_page > 0, egui::Button::new("← Prev"))
            .clicked()
        {
            state.history_page -= 1;
            send(UiCommand::QueryHistory {
                filter: state.history_filter.clone(),
                limit: PAGE_SIZE,
                offset: (state.history_page as i64) * PAGE_SIZE,
            });
        }
        muted_caption(
            ui,
            format!("Page {} of {}  ({} total)", state.history_page + 1, total_pages, state.history_total),
            palette,
        );
        if ui
            .add_enabled(
                state.history_page + 1 < total_pages,
                egui::Button::new("Next →"),
            )
            .clicked()
        {
            state.history_page += 1;
            send(UiCommand::QueryHistory {
                filter: state.history_filter.clone(),
                limit: PAGE_SIZE,
                offset: (state.history_page as i64) * PAGE_SIZE,
            });
        }
    });

    // Selected record detail card
    if let Some(sel) = state.selected_history_entry().cloned() {
        ui.add_space(10.0_f32);
        card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("{} — {}", sel.title, sel.primary_artist))
                        .size(15.0_f32)
                        .strong(),
                );
                if sel.spotify_add_state == SpotifyAddState::Failed
                    && primary_button(
                        ui,
                        "↻ Retry Add to Spotify",
                        "Retry adding this failed track to Spotify",
                        palette,
                    )
                    .clicked()
                {
                    send(UiCommand::RetryFailedHistory { history_id: sel.id });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if accessible_button(ui, "Close", "Dismiss detail card").clicked() {
                        state.selected_history_id = None;
                    }
                });
            });
            ui.add_space(4.0_f32);
            mono_text(
                ui,
                format!(
                    "URI: {}   ·   ISRC: {}   ·   Delivery: {}",
                    sel.track_uri,
                    sel.isrc.as_deref().unwrap_or("—"),
                    sel.spotify_add_state
                ),
                palette,
            );
            if let Some(err) = &sel.last_error {
                ui.label(RichText::new(format!("Last Error: {err}")).color(palette.danger));
            }
            ui.add_space(2.0_f32);
            muted_caption(
                ui,
                format!(
                    "Submitted by: {} ({})   ·   Approved by: {}",
                    if sel.submitter_name.trim().is_empty() {
                        "—"
                    } else {
                        sel.submitter_name.as_str()
                    },
                    sel.submitter_platform.as_str(),
                    sel.approved_by_name.as_deref().unwrap_or("—")
                ),
                palette,
            );
            muted_caption(
                ui,
                format!(
                    "Local Audit Only (never sent to Spotify): Channel {} · Msg {} · User {}",
                    sel.discord_channel_id, sel.discord_message_id, sel.discord_user_id
                ),
                palette,
            );
        });
    }
}
