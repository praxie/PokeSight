//! Dims all monitors and lets the user drag a rectangle around a part of the screen. Esc cancels.

use crate::i18n::{tr, trf};
use egui::{Color32, Pos2, Rect, Stroke, TextureHandle, Vec2, ViewportBuilder, ViewportId};

use super::theme;
use crate::capture::{CaptureRegion, DesktopScreen};

pub enum Outcome {
    Open,
    Selected(CaptureRegion),
    Cancelled,
}

pub struct AreaSelector {
    instruction: String,
    /// The desktop in screen pixels: left, top, width, height.
    desktop: [i32; 4],
    /// Each monitor's screenshot and place in desktop pixels; empty if screenshots failed (then dimmed only).
    shots: Vec<(Rect, ColorShot)>,
    start: Option<Pos2>,
    current: Option<Pos2>,
    pixels_per_point: f32,
}

enum ColorShot {
    Pending(egui::ColorImage),
    Loaded(TextureHandle),
}

impl AreaSelector {
    /// Takes screenshots of all monitors; `pixels_per_point` of the main window converts between points and pixels.
    pub fn new(instruction: &str, pixels_per_point: f32) -> AreaSelector {
        let mut shots = Vec::new();
        let mut bounds: Option<[i32; 4]> = None; // left, top, right, bottom
        match DesktopScreen::all_monitors() {
            Ok(monitors) => {
                for m in monitors {
                    bounds = Some(match bounds {
                        None => [m.x, m.y, m.x + m.width, m.y + m.height],
                        Some([l, t, r, b]) => [l.min(m.x), t.min(m.y), r.max(m.x + m.width), b.max(m.y + m.height)],
                    });
                    let rgba = m.image.to_rgba_bytes();
                    let image = egui::ColorImage::from_rgba_unmultiplied([m.image.width, m.image.height], &rgba);
                    let rect = Rect::from_min_size(Pos2::new(m.x as f32, m.y as f32), Vec2::new(m.width as f32, m.height as f32));
                    shots.push((rect, ColorShot::Pending(image)));
                }
            }
            Err(e) => log::warn!("Cannot take screenshots for the area selection: {e}"),
        }
        let [l, t, r, b] = bounds.unwrap_or([0, 0, 1920, 1080]);
        AreaSelector {
            instruction: instruction.to_string(),
            desktop: [l, t, r - l, b - t],
            shots,
            start: None,
            current: None,
            pixels_per_point,
        }
    }

    /// Shows the selector in its own borderless window over the whole desktop.
    pub fn show(&mut self, ctx: &egui::Context) -> Outcome {
        let ppp = self.pixels_per_point;
        let [left, top, width, height] = self.desktop;
        let builder = ViewportBuilder::default()
            .with_title(tr("Select an area"))
            .with_decorations(false)
            .with_always_on_top()
            .with_position(Pos2::new(left as f32 / ppp, top as f32 / ppp))
            .with_inner_size(Vec2::new(width as f32 / ppp, height as f32 / ppp));
        ctx.show_viewport_immediate(ViewportId::from_hash_of("area-selector"), builder, |ui, _| self.ui(ui))
    }

    fn ui(&mut self, ui: &mut egui::Ui) -> Outcome {
        let ctx = ui.ctx().clone();
        if ui.input(|i| i.key_pressed(egui::Key::Escape) || i.viewport().close_requested()) {
            return Outcome::Cancelled;
        }
        let ppp = ui.ctx().pixels_per_point();
        let origin = Pos2::new(self.desktop[0] as f32, self.desktop[1] as f32);
        let area = ui.max_rect();
        let response = ui.interact(area, ui.scope_id().with("area-drag"), egui::Sense::drag());
        let painter = ui.painter();
        painter.rect_filled(area, 0.0, Color32::BLACK);
        for (rect, shot) in &mut self.shots {
            if let ColorShot::Pending(image) = shot {
                let texture = ctx.load_texture("area-shot", std::mem::take(image), egui::TextureOptions::LINEAR);
                *shot = ColorShot::Loaded(texture);
            }
            if let ColorShot::Loaded(texture) = shot {
                let target = Rect::from_min_size(
                    area.min + (rect.min - origin) / ppp,
                    rect.size() / ppp,
                );
                painter.image(texture.id(), target, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
        }
        painter.rect_filled(area, 0.0, Color32::from_black_alpha(110));
        if response.drag_started() {
            self.start = response.interact_pointer_pos();
        }
        if response.dragged() {
            self.current = response.interact_pointer_pos();
        }
        let selection = match (self.start, self.current) {
            (Some(a), Some(b)) => Some(Rect::from_two_pos(a, b)),
            _ => None,
        };
        if let Some(rect) = selection {
            painter.rect_stroke(rect, 0.0, Stroke::new(2.0, theme::YELLOW), egui::StrokeKind::Outside);
            painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(255, 203, 5, 30));
        }
        let hint = trf("{instruction}  (Esc to cancel)", &[("instruction", &self.instruction)]);
        let galley = painter.layout_no_wrap(hint, egui::FontId::proportional(18.0), theme::TEXT);
        let hint_rect = Rect::from_min_size(area.min + Vec2::new(24.0, 24.0), galley.size() + Vec2::new(24.0, 14.0));
        painter.rect_filled(hint_rect, 10.0, theme::SURFACE_1);
        painter.galley(hint_rect.min + Vec2::new(12.0, 7.0), galley, theme::TEXT);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        if response.drag_stopped() {
            self.start = None;
            self.current = None;
            if let Some(rect) = selection {
                let x = (origin.x + (rect.min.x - area.min.x) * ppp).round() as i32;
                let y = (origin.y + (rect.min.y - area.min.y) * ppp).round() as i32;
                let w = (rect.width() * ppp).round() as i32;
                let h = (rect.height() * ppp).round() as i32;
                if let Ok(region) = CaptureRegion::new(x, y, w, h) {
                    return Outcome::Selected(region);
                }
                // a click or a tiny drag: let the user try again
            }
        }
        Outcome::Open
    }
}
