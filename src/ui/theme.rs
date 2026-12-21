use egui::style::{Selection, Widgets};
use egui::{Color32, CornerRadius, FontFamily, FontId, Frame, Margin, RichText, Stroke, TextStyle, Ui, Visuals};

use crate::types::UiTheme;

/// Modern semantic color palette derived from the active [`UiTheme`].
/// Every state indicator pairs these colors with distinct symbols and labels (never color-only).
#[derive(Debug, Clone, Copy)]
pub struct AppPalette {
    pub canvas: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub surface_alt: Color32,
    pub surface_elevated: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub success_soft: Color32,
    pub warning: Color32,
    pub warning_soft: Color32,
    pub danger: Color32,
    pub danger_soft: Color32,
    pub info: Color32,
    pub info_soft: Color32,
    pub discord_bubble: Color32,
    pub discord_blurple: Color32,
    pub high_contrast: bool,
}

impl AppPalette {
    pub fn for_theme(theme: UiTheme) -> Self {
        match theme {
            UiTheme::Dark => Self {
                canvas: Color32::from_rgb(15, 18, 24),
                sidebar: Color32::from_rgb(11, 13, 18),
                surface: Color32::from_rgb(22, 26, 34),
                surface_alt: Color32::from_rgb(27, 32, 42),
                surface_elevated: Color32::from_rgb(33, 39, 51),
                border: Color32::from_rgb(43, 50, 64),
                border_strong: Color32::from_rgb(66, 77, 98),
                text_primary: Color32::from_rgb(238, 242, 248),
                text_secondary: Color32::from_rgb(190, 199, 214),
                muted: Color32::from_rgb(138, 149, 168),
                accent: Color32::from_rgb(29, 185, 84),
                accent_hover: Color32::from_rgb(38, 210, 99),
                accent_soft: Color32::from_rgba_unmultiplied(29, 185, 84, 34),
                on_accent: Color32::from_rgb(8, 22, 12),
                success: Color32::from_rgb(52, 211, 118),
                success_soft: Color32::from_rgba_unmultiplied(52, 211, 118, 30),
                warning: Color32::from_rgb(245, 184, 65),
                warning_soft: Color32::from_rgba_unmultiplied(245, 184, 65, 32),
                danger: Color32::from_rgb(242, 99, 99),
                danger_soft: Color32::from_rgba_unmultiplied(242, 99, 99, 32),
                info: Color32::from_rgb(96, 165, 250),
                info_soft: Color32::from_rgba_unmultiplied(96, 165, 250, 30),
                discord_bubble: Color32::from_rgb(43, 45, 49),
                discord_blurple: Color32::from_rgb(88, 101, 242),
                high_contrast: false,
            },
            UiTheme::Light => Self {
                canvas: Color32::from_rgb(244, 246, 250),
                sidebar: Color32::from_rgb(235, 239, 245),
                surface: Color32::WHITE,
                surface_alt: Color32::from_rgb(247, 249, 252),
                surface_elevated: Color32::from_rgb(233, 238, 245),
                border: Color32::from_rgb(212, 220, 231),
                border_strong: Color32::from_rgb(172, 184, 200),
                text_primary: Color32::from_rgb(22, 28, 38),
                text_secondary: Color32::from_rgb(56, 66, 82),
                muted: Color32::from_rgb(100, 112, 130),
                accent: Color32::from_rgb(18, 148, 64),
                accent_hover: Color32::from_rgb(15, 128, 54),
                accent_soft: Color32::from_rgba_unmultiplied(18, 148, 64, 26),
                on_accent: Color32::WHITE,
                success: Color32::from_rgb(16, 138, 62),
                success_soft: Color32::from_rgba_unmultiplied(16, 138, 62, 26),
                warning: Color32::from_rgb(178, 112, 0),
                warning_soft: Color32::from_rgba_unmultiplied(245, 178, 40, 38),
                danger: Color32::from_rgb(196, 46, 46),
                danger_soft: Color32::from_rgba_unmultiplied(220, 62, 62, 28),
                info: Color32::from_rgb(29, 108, 212),
                info_soft: Color32::from_rgba_unmultiplied(29, 108, 212, 26),
                discord_bubble: Color32::from_rgb(235, 237, 242),
                discord_blurple: Color32::from_rgb(88, 101, 242),
                high_contrast: false,
            },
            UiTheme::HighContrast => Self {
                canvas: Color32::BLACK,
                sidebar: Color32::from_rgb(8, 8, 8),
                surface: Color32::from_rgb(12, 12, 12),
                surface_alt: Color32::from_rgb(20, 20, 20),
                surface_elevated: Color32::from_rgb(28, 28, 28),
                border: Color32::WHITE,
                border_strong: Color32::from_rgb(255, 255, 0),
                text_primary: Color32::WHITE,
                text_secondary: Color32::from_rgb(245, 245, 245),
                muted: Color32::from_rgb(220, 220, 220),
                accent: Color32::from_rgb(255, 255, 0),
                accent_hover: Color32::from_rgb(255, 255, 102),
                accent_soft: Color32::from_rgb(48, 48, 0),
                on_accent: Color32::BLACK,
                success: Color32::from_rgb(0, 255, 136),
                success_soft: Color32::from_rgb(0, 46, 24),
                warning: Color32::from_rgb(255, 220, 0),
                warning_soft: Color32::from_rgb(56, 46, 0),
                danger: Color32::from_rgb(255, 96, 96),
                danger_soft: Color32::from_rgb(64, 10, 10),
                info: Color32::from_rgb(112, 208, 255),
                info_soft: Color32::from_rgb(0, 38, 60),
                discord_bubble: Color32::from_rgb(18, 18, 18),
                discord_blurple: Color32::from_rgb(255, 255, 0),
                high_contrast: true,
            },
        }
    }
}

/// Apply the complete modern design system (palette, typography hierarchy, generous spacing,
/// rounded corners, crisp focus rings) and zoom scaling (`100%`–`175%`).
pub fn apply_theme_and_zoom(ctx: &egui::Context, theme: UiTheme, zoom_percent: u32) {
    let clamped_zoom = zoom_percent.clamp(100, 175) as f32 / 100.0;
    if (ctx.zoom_factor() - clamped_zoom).abs() > 0.005 {
        ctx.set_zoom_factor(clamped_zoom);
    }

    let p = AppPalette::for_theme(theme);
    let mut style = (*ctx.style()).clone();

    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(22.0_f32, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(13.5_f32, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(13.0_f32, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(11.5_f32, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(12.0_f32, FontFamily::Monospace),
    );

    style.spacing.item_spacing = egui::vec2(10.0_f32, 8.0_f32);
    style.spacing.button_padding = egui::vec2(12.0_f32, 7.0_f32);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.interact_size = egui::vec2(44.0_f32, 30.0_f32);
    style.spacing.indent = 18.0_f32;
    style.spacing.combo_width = 180.0_f32;

    let mut visuals = if theme == UiTheme::Light {
        Visuals::light()
    } else {
        Visuals::dark()
    };

    let border_width = if p.high_contrast { 1.5_f32 } else { 1.0_f32 };
    let focus_width = if p.high_contrast { 2.5_f32 } else { 1.75_f32 };

    visuals.panel_fill = p.canvas;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = if theme == UiTheme::Light {
        Color32::from_rgb(249, 250, 252)
    } else {
        Color32::from_rgb(13, 16, 22)
    };
    visuals.faint_bg_color = p.surface_alt;
    visuals.override_text_color = Some(p.text_primary);
    visuals.hyperlink_color = p.accent;
    visuals.warn_fg_color = p.warning;
    visuals.error_fg_color = p.danger;
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(border_width, p.border);
    visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 20,
        spread: 0,
        color: Color32::from_black_alpha(if theme == UiTheme::Light { 38 } else { 120 }),
    };
    visuals.window_shadow = visuals.popup_shadow;
    visuals.striped = true;
    visuals.selection = Selection {
        bg_fill: p.accent_soft,
        stroke: Stroke::new(focus_width, p.accent),
    };

    let mut widgets = Widgets::default();
    widgets.noninteractive.bg_fill = p.surface;
    widgets.noninteractive.weak_bg_fill = p.surface;
    widgets.noninteractive.bg_stroke = Stroke::new(border_width, p.border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    widgets.noninteractive.corner_radius = CornerRadius::same(8);

    widgets.inactive.bg_fill = p.surface_alt;
    widgets.inactive.weak_bg_fill = p.surface_alt;
    widgets.inactive.bg_stroke = Stroke::new(border_width, p.border);
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    widgets.inactive.corner_radius = CornerRadius::same(8);

    widgets.hovered.bg_fill = p.surface_elevated;
    widgets.hovered.weak_bg_fill = p.surface_elevated;
    widgets.hovered.bg_stroke = Stroke::new(focus_width, p.border_strong);
    widgets.hovered.fg_stroke = Stroke::new(1.25_f32, p.text_primary);
    widgets.hovered.corner_radius = CornerRadius::same(8);

    widgets.active.bg_fill = p.accent_soft;
    widgets.active.weak_bg_fill = p.accent_soft;
    widgets.active.bg_stroke = Stroke::new(focus_width, p.accent);
    widgets.active.fg_stroke = Stroke::new(1.5_f32, p.text_primary);
    widgets.active.corner_radius = CornerRadius::same(8);

    widgets.open.bg_fill = p.surface_elevated;
    widgets.open.weak_bg_fill = p.surface_elevated;
    widgets.open.bg_stroke = Stroke::new(focus_width, p.accent);
    widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    widgets.open.corner_radius = CornerRadius::same(8);

    visuals.widgets = widgets;
    style.visuals = visuals;
    ctx.set_style(style);
}

/// Primary elevated card container (`10px` radius, subtle 1px border, spacious inner padding).
pub fn card_frame(palette: &AppPalette) -> Frame {
    Frame::NONE
        .fill(palette.surface)
        .stroke(Stroke::new(
            if palette.high_contrast { 1.5_f32 } else { 1.0_f32 },
            palette.border,
        ))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
}

/// Accent-highlighted elevated card (e.g., active keyboard-selected approval item).
pub fn selected_card_frame(palette: &AppPalette) -> Frame {
    Frame::NONE
        .fill(palette.surface)
        .stroke(Stroke::new(2.0_f32, palette.accent))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
}

/// Subtle inset sub-card used for side-by-side comparisons and grouped panels.
pub fn sub_card_frame(palette: &AppPalette) -> Frame {
    Frame::NONE
        .fill(palette.surface_alt)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
}

/// Compact rounded card used inside the sidebar footer and filter toolbars.
pub fn compact_card_frame(palette: &AppPalette) -> Frame {
    Frame::NONE
        .fill(palette.surface)
        .stroke(Stroke::new(1.0_f32, palette.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
}

/// Crisp section heading inside a card.
pub fn section_title(ui: &mut Ui, text: &str, palette: &AppPalette) {
    ui.label(
        RichText::new(text)
            .size(15.0_f32)
            .strong()
            .color(palette.text_primary),
    );
}

/// Muted helper caption text.
pub fn muted_caption(ui: &mut Ui, text: impl Into<String>, palette: &AppPalette) {
    ui.label(RichText::new(text).small().color(palette.muted));
}

/// Monospace metadata text for IDs, URIs, and ISRCs.
pub fn mono_text(ui: &mut Ui, text: impl Into<String>, palette: &AppPalette) {
    ui.label(
        RichText::new(text)
            .monospace()
            .size(12.0_f32)
            .color(palette.text_secondary),
    );
}
