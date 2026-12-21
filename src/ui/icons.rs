use std::f32::consts::TAU;

use eframe::egui::{self, Color32, CornerRadius, Painter, Pos2, Rect, Stroke, Vec2};

pub const DISCORD_BLURPLE: Color32 = Color32::from_rgb(88, 101, 242);
pub const TWITCH_PURPLE: Color32 = Color32::from_rgb(145, 70, 255);

/// Pure-Rust vector sidebar icons (zero font-glyph dependency; crisp at every DPI/zoom).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    ApprovalQueue,
    HistoryLog,
    Discord,
    Twitch,
    Settings,
}

/// Paint a crisp 18x18 vector icon centered inside `rect`.
pub fn paint_nav_icon(
    painter: &Painter,
    rect: Rect,
    icon: NavIcon,
    color: Color32,
    cutout_bg: Color32,
) {
    let c = rect.center();
    match icon {
        NavIcon::ApprovalQueue => {
            // Rounded inbox/queue tray with checkmark inside
            let box_rect = Rect::from_center_size(c, Vec2::new(15.0_f32, 13.0_f32));
            painter.rect_stroke(
                box_rect,
                CornerRadius::same(3),
                Stroke::new(1.5_f32, color),
                egui::StrokeKind::Inside,
            );
            // Checkmark
            let p1 = Pos2::new(c.x - 3.6_f32, c.y + 0.2_f32);
            let p2 = Pos2::new(c.x - 1.0_f32, c.y + 2.8_f32);
            let p3 = Pos2::new(c.x + 3.8_f32, c.y - 2.6_f32);
            painter.line_segment([p1, p2], Stroke::new(1.6_f32, color));
            painter.line_segment([p2, p3], Stroke::new(1.6_f32, color));
        }
        NavIcon::HistoryLog => {
            // Clock circle + hands
            painter.circle_stroke(c, 6.8_f32, Stroke::new(1.5_f32, color));
            painter.line_segment(
                [c, Pos2::new(c.x, c.y - 4.0_f32)],
                Stroke::new(1.5_f32, color),
            );
            painter.line_segment(
                [c, Pos2::new(c.x + 3.0_f32, c.y + 1.8_f32)],
                Stroke::new(1.5_f32, color),
            );
        }
        NavIcon::Discord => {
            // Recognizable Discord Clyde-style rounded silhouette + twin eyes
            let body = Rect::from_center_size(
                Pos2::new(c.x, c.y - 0.3_f32),
                Vec2::new(15.6_f32, 11.4_f32),
            );
            painter.rect_filled(body, CornerRadius::same(5), color);
            // Small bottom-side ears/feet notches for unmistakable Discord shape
            painter.circle_filled(Pos2::new(c.x - 4.8_f32, c.y + 5.2_f32), 2.1_f32, color);
            painter.circle_filled(Pos2::new(c.x + 4.8_f32, c.y + 5.2_f32), 2.1_f32, color);
            painter.circle_filled(Pos2::new(c.x - 3.2_f32, c.y - 0.2_f32), 1.65_f32, cutout_bg);
            painter.circle_filled(Pos2::new(c.x + 3.2_f32, c.y - 0.2_f32), 1.65_f32, cutout_bg);
        }
        NavIcon::Twitch => {
            // Recognizable Twitch speech-bubble outline + tail + twin vertical eyes
            let bubble = Rect::from_center_size(
                Pos2::new(c.x, c.y - 0.8_f32),
                Vec2::new(13.6_f32, 12.2_f32),
            );
            painter.rect_filled(bubble, CornerRadius::same(2), color);
            // Bottom-left speech tail
            let tail = vec![
                Pos2::new(bubble.left() + 2.5_f32, bubble.bottom() - 0.5_f32),
                Pos2::new(bubble.left() + 2.5_f32, bubble.bottom() + 3.0_f32),
                Pos2::new(bubble.left() + 6.5_f32, bubble.bottom() - 0.5_f32),
            ];
            painter.add(egui::Shape::convex_polygon(tail, color, Stroke::NONE));
            // Inner dark cutout + vertical twin eyes
            let inner = Rect::from_center_size(
                Pos2::new(c.x + 0.4_f32, c.y - 1.2_f32),
                Vec2::new(9.2_f32, 7.6_f32),
            );
            painter.rect_filled(inner, CornerRadius::same(1), cutout_bg);
            painter.line_segment(
                [
                    Pos2::new(c.x - 0.8_f32, c.y - 3.2_f32),
                    Pos2::new(c.x - 0.8_f32, c.y + 0.4_f32),
                ],
                Stroke::new(1.7_f32, color),
            );
            painter.line_segment(
                [
                    Pos2::new(c.x + 2.8_f32, c.y - 3.2_f32),
                    Pos2::new(c.x + 2.8_f32, c.y + 0.4_f32),
                ],
                Stroke::new(1.7_f32, color),
            );
        }
        NavIcon::Settings => {
            // Clean 8-tooth gear icon
            for i in 0..8 {
                let angle = (i as f32) * (TAU / 8.0_f32);
                let inner = Pos2::new(c.x + angle.cos() * 4.5_f32, c.y + angle.sin() * 4.5_f32);
                let outer = Pos2::new(c.x + angle.cos() * 7.2_f32, c.y + angle.sin() * 7.2_f32);
                painter.line_segment([inner, outer], Stroke::new(2.2_f32, color));
            }
            painter.circle_stroke(c, 4.6_f32, Stroke::new(2.0_f32, color));
            painter.circle_filled(c, 2.0_f32, cutout_bg);
        }
    }
}

/// Paint an AI-chatbot-style panel-left toggle icon inside `rect`.
pub fn paint_sidebar_toggle_icon(painter: &Painter, rect: Rect, color: Color32, collapsed: bool) {
    let box_rect = Rect::from_center_size(rect.center(), Vec2::new(16.0_f32, 13.0_f32));
    painter.rect_stroke(
        box_rect,
        CornerRadius::same(3),
        Stroke::new(1.4_f32, color),
        egui::StrokeKind::Inside,
    );
    let split_x = box_rect.left() + 5.2_f32;
    painter.line_segment(
        [
            Pos2::new(split_x, box_rect.top() + 1.0_f32),
            Pos2::new(split_x, box_rect.bottom() - 1.0_f32),
        ],
        Stroke::new(1.3_f32, color),
    );
    if !collapsed {
        let filled = Rect::from_min_max(
            Pos2::new(box_rect.left() + 1.8_f32, box_rect.top() + 2.2_f32),
            Pos2::new(split_x - 1.2_f32, box_rect.bottom() - 2.2_f32),
        );
        painter.rect_filled(filled, CornerRadius::same(1), color);
    }
}
