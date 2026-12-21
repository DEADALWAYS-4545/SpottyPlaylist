use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Actions emitted when the user interacts with the Windows system tray icon/menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    TogglePause,
    RunCatchUp,
    OpenApprovals,
    Quit,
}

/// Sendable snapshot of tray menu IDs so a lightweight background wakeup thread
/// can read `MenuEvent::receiver()` and `TrayIconEvent::receiver()` even while the
/// main window is hidden (`Visible(false)`).
#[derive(Debug, Clone)]
pub struct TrayMenuIds {
    pub show_id: MenuId,
    pub pause_id: MenuId,
    pub catchup_id: MenuId,
    pub approvals_id: MenuId,
    pub quit_id: MenuId,
}

impl TrayMenuIds {
    /// Non-blockingly poll global tray menu & icon receivers using these IDs.
    pub fn try_poll(&self) -> Option<TrayAction> {
        if let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.show_id {
                return Some(TrayAction::ShowWindow);
            } else if event.id == self.pause_id {
                return Some(TrayAction::TogglePause);
            } else if event.id == self.catchup_id {
                return Some(TrayAction::RunCatchUp);
            } else if event.id == self.approvals_id {
                return Some(TrayAction::OpenApprovals);
            } else if event.id == self.quit_id {
                return Some(TrayAction::Quit);
            }
        }

        if let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                return Some(TrayAction::ShowWindow);
            }
        }

        None
    }
}

/// Manages the native Windows system tray icon and context menu.
pub struct SystemTray {
    tray: Option<TrayIcon>,
    ids: TrayMenuIds,
    pause_item: MenuItem,
    approvals_item: MenuItem,
    last_paused: bool,
    last_pending: u64,
    disposed: Arc<AtomicBool>,
}

impl SystemTray {
    pub fn new() -> Result<Self, String> {
        let menu = Menu::new();
        let show_item = MenuItem::new("Show Window", true, None);
        let pause_item = MenuItem::new("Pause Sync", true, None);
        let catchup_item = MenuItem::new("Run Catch-Up Now", true, None);
        let approvals_item = MenuItem::new("Approval Queue (0)", true, None);
        let sep = PredefinedMenuItem::separator();
        let quit_item = MenuItem::new("Quit", true, None);

        let ids = TrayMenuIds {
            show_id: show_item.id().clone(),
            pause_id: pause_item.id().clone(),
            catchup_id: catchup_item.id().clone(),
            approvals_id: approvals_item.id().clone(),
            quit_id: quit_item.id().clone(),
        };

        menu.append(&show_item).map_err(|e| e.to_string())?;
        menu.append(&approvals_item).map_err(|e| e.to_string())?;
        menu.append(&pause_item).map_err(|e| e.to_string())?;
        menu.append(&catchup_item).map_err(|e| e.to_string())?;
        menu.append(&sep).map_err(|e| e.to_string())?;
        menu.append(&quit_item).map_err(|e| e.to_string())?;

        let icon = build_tray_icon(false)?;
        let tray = TrayIconBuilder::new()
            .with_icon(icon)
            .with_tooltip("SpottyPlaylist — Starting")
            .with_menu(Box::new(menu))
            .build()
            .map_err(|e| e.to_string())?;

        Ok(Self {
            tray: Some(tray),
            ids,
            pause_item,
            approvals_item,
            last_paused: false,
            last_pending: 0,
            disposed: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Return a cloneable handle to the menu IDs for the tray event watcher thread.
    pub fn menu_ids(&self) -> TrayMenuIds {
        self.ids.clone()
    }

    /// Explicitly hide and drop the OS tray icon so no ghost icon lingers in the taskbar.
    pub fn dispose(&mut self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(tray) = self.tray.take() {
            let _ = tray.set_visible(false);
            drop(tray);
        }
    }

    /// Update tooltip text, menu item labels, and icon color only when state changes.
    pub fn update_status(&mut self, paused: bool, pending_approvals: u64) {
        let Some(tray) = self.tray.as_ref() else {
            return;
        };
        if paused == self.last_paused && pending_approvals == self.last_pending {
            return;
        }
        self.last_paused = paused;
        self.last_pending = pending_approvals;

        let state_label = if paused { "Paused" } else { "Active" };
        let tooltip = format!(
            "SpottyPlaylist — {state_label} ({pending_approvals} pending)"
        );
        let _ = tray.set_tooltip(Some(tooltip));
        self.pause_item.set_text(if paused {
            "Resume Sync"
        } else {
            "Pause Sync"
        });
        self.approvals_item
            .set_text(format!("Approval Queue ({pending_approvals})"));
        if let Ok(icon) = build_tray_icon(paused) {
            let _ = tray.set_icon(Some(icon));
        }
    }
}

impl Drop for SystemTray {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Generate a crisp anti-aliased SpottyPlaylist logo RGBA buffer matching the sidebar brand disc
/// (Spotify green circle with 3 rounded vertical sound-wave bars, or amber pause bars).
pub fn build_app_icon_rgba(size: u32, paused: bool) -> Vec<u8> {
    let mut rgba = vec![0_u8; (size * size * 4) as usize];
    let s = size as f32;
    let center = (s - 1.0) * 0.5;
    let radius = s * 0.46;

    let (r_fill, g_fill, b_fill) = if paused {
        (230.0_f32, 162.0_f32, 60.0_f32)
    } else {
        (29.0_f32, 185.0_f32, 84.0_f32)
    };
    let (r_glyph, g_glyph, b_glyph) = (13.0_f32, 18.0_f32, 22.0_f32);

    // Distance to a vertical rounded capsule (cx, cy, half_height_straight, radius).
    let capsule_sdf = |px: f32, py: f32, cx: f32, half_straight: f32, cap_r: f32| -> f32 {
        let dy = (py - center).abs().min(half_straight);
        let dx = px - cx;
        let ry = (py - center).abs() - dy;
        (dx * dx + ry * ry).sqrt() - cap_r
    };

    let bars: &[(f32, f32)] = if paused {
        &[(-0.15, 0.42), (0.15, 0.42)]
    } else {
        &[(-0.22, 0.28), (0.0, 0.50), (0.22, 0.36)]
    };
    let cap_r = s * 0.0575;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5 - 0.5;
            let py = y as f32 + 0.5 - 0.5;
            let dx = px - center;
            let dy = py - center;
            let circle_dist = (dx * dx + dy * dy).sqrt() - radius;

            // Smooth 1px anti-aliased edge for the outer circle.
            let outer_alpha = (0.5 - circle_dist).clamp(0.0, 1.0);
            if outer_alpha <= 0.0 {
                continue;
            }

            let mut glyph_dist = f32::INFINITY;
            for &(offset_x, total_h_frac) in bars {
                let cx = center + offset_x * s;
                let half_straight = (s * total_h_frac * 0.5 - cap_r).max(0.0);
                let d = capsule_sdf(px, py, cx, half_straight, cap_r);
                if d < glyph_dist {
                    glyph_dist = d;
                }
            }
            let glyph_alpha = (0.5 - glyph_dist).clamp(0.0, 1.0);

            let r = r_fill * (1.0 - glyph_alpha) + r_glyph * glyph_alpha;
            let g = g_fill * (1.0 - glyph_alpha) + g_glyph * glyph_alpha;
            let b = b_fill * (1.0 - glyph_alpha) + b_glyph * glyph_alpha;

            let idx = ((y * size + x) * 4) as usize;
            rgba[idx] = r.round() as u8;
            rgba[idx + 1] = g.round() as u8;
            rgba[idx + 2] = b.round() as u8;
            rgba[idx + 3] = (outer_alpha * 255.0).round() as u8;
        }
    }

    rgba
}

/// Generate a crisp 32×32 pure-Rust RGBA tray icon (no external image decoder dependency).
fn build_tray_icon(paused: bool) -> Result<Icon, String> {
    const SIZE: u32 = 32;
    let rgba = build_app_icon_rgba(SIZE, paused);
    Icon::from_rgba(rgba, SIZE, SIZE).map_err(|e| e.to_string())
}
