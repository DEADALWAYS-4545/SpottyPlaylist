use egui::{Button, Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui, WidgetInfo, WidgetType};

use crate::types::DuplicateReason;
use crate::ui::theme::AppPalette;

/// Neutral secondary button with explicit AccessKit label and tooltip.
pub fn accessible_button(ui: &mut Ui, label: &str, a11y_name: &str) -> egui::Response {
    let btn = Button::new(label).corner_radius(CornerRadius::same(8));
    let resp = ui.add(btn).on_hover_text(a11y_name);
    let enabled = ui.is_enabled();
    let owned_name = a11y_name.to_string();
    resp.widget_info(move || WidgetInfo::labeled(WidgetType::Button, enabled, owned_name.clone()));
    resp
}

/// High-emphasis primary action button (Spotify green CTA).
pub fn primary_button(
    ui: &mut Ui,
    label: &str,
    a11y_name: &str,
    palette: &AppPalette,
) -> egui::Response {
    let btn = Button::new(RichText::new(label).strong().color(palette.on_accent))
        .fill(palette.accent)
        .stroke(Stroke::new(1.0_f32, palette.accent))
        .corner_radius(CornerRadius::same(8));
    let resp = ui.add(btn).on_hover_text(a11y_name);
    let enabled = ui.is_enabled();
    let owned_name = a11y_name.to_string();
    resp.widget_info(move || WidgetInfo::labeled(WidgetType::Button, enabled, owned_name.clone()));
    resp
}

/// Tinted positive action button (e.g., Approve & Add).
pub fn success_button(
    ui: &mut Ui,
    label: &str,
    a11y_name: &str,
    palette: &AppPalette,
) -> egui::Response {
    let btn = Button::new(RichText::new(label).strong().color(palette.success))
        .fill(palette.success_soft)
        .stroke(Stroke::new(1.0_f32, palette.success))
        .corner_radius(CornerRadius::same(8));
    let resp = ui.add(btn).on_hover_text(a11y_name);
    let enabled = ui.is_enabled();
    let owned_name = a11y_name.to_string();
    resp.widget_info(move || WidgetInfo::labeled(WidgetType::Button, enabled, owned_name.clone()));
    resp
}

/// Tinted destructive action button (e.g., Reject / Delete).
pub fn danger_button(
    ui: &mut Ui,
    label: &str,
    a11y_name: &str,
    palette: &AppPalette,
) -> egui::Response {
    let btn = Button::new(RichText::new(label).strong().color(palette.danger))
        .fill(palette.danger_soft)
        .stroke(Stroke::new(1.0_f32, palette.danger))
        .corner_radius(CornerRadius::same(8));
    let resp = ui.add(btn).on_hover_text(a11y_name);
    let enabled = ui.is_enabled();
    let owned_name = a11y_name.to_string();
    resp.widget_info(move || WidgetInfo::labeled(WidgetType::Button, enabled, owned_name.clone()));
    resp
}

/// Rounded status pill combining a non-color symbol, crisp text, tinted fill, and AccessKit label.
pub fn pill_badge(
    ui: &mut Ui,
    symbol: &str,
    text: &str,
    fg: Color32,
    bg: Color32,
    border: Color32,
) {
    let full = if symbol.is_empty() {
        text.to_string()
    } else {
        format!("{symbol} {text}")
    };
    let enabled = ui.is_enabled();
    let label_for_a11y = full.clone();
    let inner = Frame::NONE
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(9, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(full).size(11.5_f32).strong().color(fg))
        })
        .inner;
    inner.widget_info(move || WidgetInfo::labeled(WidgetType::Label, enabled, label_for_a11y.clone()));
}

/// Convenience status pill with auto-tinted background and border.
pub fn status_pill(ui: &mut Ui, symbol: &str, text: &str, color: Color32) {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 120);
    pill_badge(ui, symbol, text, color, bg, border);
}

/// Compact colored status dot row for the sidebar footer (never color-only: includes state text).
pub fn status_dot_row(
    ui: &mut Ui,
    label: &str,
    state_text: &str,
    dot_color: Color32,
    palette: &AppPalette,
) {
    ui.horizontal(|ui| {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(10.0_f32, 10.0_f32), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.2_f32, dot_color);
        ui.label(
            RichText::new(label)
                .size(12.0_f32)
                .strong()
                .color(palette.text_secondary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let resp = ui.label(RichText::new(state_text).size(11.5_f32).color(palette.muted));
            let enabled = ui.is_enabled();
            let a11y = format!("{label}: {state_text}");
            resp.widget_info(move || WidgetInfo::labeled(WidgetType::Label, enabled, a11y.clone()));
        });
    });
}

/// Render a duplicate match reason pill (`TRACK_ID` / `ISRC` / `TITLE_ARTIST`).
pub fn duplicate_reason_badge(ui: &mut Ui, reason: DuplicateReason, palette: &AppPalette) {
    let (symbol, text, fg, bg) = match reason {
        DuplicateReason::ExactTrackId => ("≡", "TRACK_ID", palette.danger, palette.danger_soft),
        DuplicateReason::IsrcMatch => ("◎", "ISRC", palette.warning, palette.warning_soft),
        DuplicateReason::TitleArtistMatch => ("≈", "TITLE_ARTIST", palette.info, palette.info_soft),
    };
    pill_badge(ui, symbol, text, fg, bg, fg);
}

/// Masked secret input with a rounded Show/Hide toggle button and AccessKit metadata.
pub fn secret_text_edit(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    value: &mut String,
    revealed: &mut bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 78.0_f32).clamp(180.0_f32, 420.0_f32);
        let edit = egui::TextEdit::singleline(value)
            .password(!*revealed)
            .desired_width(width)
            .margin(Margin::symmetric(10, 7))
            .hint_text(label);
        let resp = ui.add(edit);
        if resp.changed() {
            changed = true;
        }
        let enabled = ui.is_enabled();
        let a11y_field = if *revealed {
            format!("{label} (visible)")
        } else {
            format!("{label} (hidden)")
        };
        resp.widget_info(move || {
            WidgetInfo::labeled(WidgetType::TextEdit, enabled, a11y_field.clone())
        });

        let toggle_label = if *revealed { "Hide" } else { "Show" };
        let toggle_name = if *revealed {
            format!("Hide {label}")
        } else {
            format!("Show {label}")
        };
        let btn = ui
            .push_id(id_salt, |ui| accessible_button(ui, toggle_label, &toggle_name))
            .inner;
        if btn.clicked() {
            *revealed = !*revealed;
        }
    });
    changed
}

/// Clean two-column aligned row for Settings cards (label + optional subtitle left, control right).
pub fn setting_row(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    palette: &AppPalette,
    add_control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_min_width(210.0_f32);
            ui.label(
                RichText::new(title)
                    .size(13.0_f32)
                    .color(palette.text_primary),
            );
            if let Some(sub) = subtitle {
                ui.label(RichText::new(sub).small().color(palette.muted));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), add_control);
    });
}
