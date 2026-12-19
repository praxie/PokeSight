//! Colours, fonts and small styled widgets shared by all screens (the Java version's theme.css).

use crate::i18n::tr;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, RichText, Stroke, Ui, Vec2};

use crate::ruleset::{Category, Language, PokemonType, TypeChart};

pub const RED: Color32 = Color32::from_rgb(0xe3, 0x35, 0x0d);
pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xcb, 0x05);
pub const BLUE: Color32 = Color32::from_rgb(0x2a, 0x75, 0xbb);
pub const SURFACE_0: Color32 = Color32::from_rgb(0x12, 0x14, 0x19);
pub const SURFACE_1: Color32 = Color32::from_rgb(0x1b, 0x1e, 0x25);
pub const SURFACE_2: Color32 = Color32::from_rgb(0x25, 0x29, 0x32);
pub const SURFACE_3: Color32 = Color32::from_rgb(0x31, 0x36, 0x41);
pub const TEXT: Color32 = Color32::from_rgb(0xf2, 0xf3, 0xf5);
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa0, 0xae);
pub const GOOD: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);
pub const TITLE_BAR: Color32 = Color32::from_rgb(0x0d, 0x0f, 0x13);
pub const DARK_TEXT: Color32 = Color32::from_rgb(0x1d, 0x1d, 0x1f);
pub const DANGER_TEXT: Color32 = Color32::from_rgb(0xff, 0xb4, 0xa6);

pub const DEFAULT_WIDTH: f32 = 855.0;
pub const DEFAULT_HEIGHT: f32 = 640.0;
pub const MIN_WIDTH: f32 = 520.0;
pub const MIN_HEIGHT: f32 = 420.0;
pub const BORDERLESS_MIN_WIDTH: f32 = 300.0;
pub const BORDERLESS_MIN_HEIGHT: f32 = 260.0;

/// Fredoka for everything, with egui's own fonts behind it for the symbols it lacks (⚠ from the emoji fonts, → from Hack); the catch star is painted by `star`.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    if let Some(bytes) = crate::resources::bytes("ui/fonts/Fredoka-SemiBold.ttf") {
        fonts.font_data.insert("fredoka".into(), std::sync::Arc::new(FontData::from_static(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "fredoka".into());
    }
    // Of the bundled fonts only Hack has arrows (→).
    fonts.families.entry(FontFamily::Proportional).or_default().push("Hack".into());
    ctx.set_fonts(fonts);
    ctx.set_visuals(visuals());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 4.0);
        style.spacing.interact_size.y = 26.0;
    });
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = SURFACE_0;
    v.window_fill = SURFACE_1;
    v.extreme_bg_color = SURFACE_0;
    v.faint_bg_color = SURFACE_1;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = BLUE;
    v.hyperlink_color = YELLOW;
    v.widgets.noninteractive.bg_fill = SURFACE_1;
    v.widgets.inactive.weak_bg_fill = SURFACE_3;
    v.widgets.inactive.bg_fill = SURFACE_3;
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x3c, 0x42, 0x50);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x46, 0x4d, 0x5c);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(8);
    }
    v.window_corner_radius = CornerRadius::same(12);
    v
}

/// A type's colour lifted until it reads as text on the dark cards (Dark and Ghost are near the background).
pub fn type_text_on_dark(t: PokemonType) -> Color32 {
    let c = type_color(t);
    let luminance = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
    if luminance >= 110.0 {
        return c;
    }
    let mix = |v: u8| (v as f32 + (255.0 - v as f32) * 0.5) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

pub fn type_color(t: PokemonType) -> Color32 {
    use PokemonType::*;
    let hex = match t {
        Normal => 0x9fa19f,
        Fighting => 0xff8000,
        Flying => 0x81b9ef,
        Poison => 0x9141cb,
        Ground => 0x915121,
        Rock => 0xafa981,
        Bug => 0x91a119,
        Ghost => 0x704170,
        Steel => 0x60a1b8,
        Fire => 0xe62829,
        Water => 0x2980ef,
        Grass => 0x3fa129,
        Electric => 0xfac000,
        Psychic => 0xef4179,
        Ice => 0x3fd8ff,
        Dragon => 0x5060e1,
        Dark => 0x50413f,
        Fairy => 0xef70ef,
        Aether => 0xd8d3b4,
    };
    hex_color(hex)
}

pub fn hex_color(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn type_text_color(t: PokemonType) -> Color32 {
    use PokemonType::*;
    match t {
        Poison | Ground | Ghost | Fire | Dragon | Dark => Color32::WHITE,
        _ => DARK_TEXT,
    }
}

/// A filled, rounded label.
pub fn chip(ui: &mut Ui, text: impl Into<String>, fill: Color32, text_color: Color32) -> egui::Response {
    // Measured before it is placed, so wrapping layouts can move a whole chip to the next line.
    let galley = ui.painter().layout_no_wrap(
        text.into(),
        egui::FontId::proportional(13.0),
        text_color,
    );
    let padding = egui::vec2(7.0, 2.0);
    let size = galley.size() + 2.0 * padding;
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(6), fill);
        painter.galley(rect.min + padding, galley, text_color);
    }
    response
}

/// Type badges as the games colour them: "FIRE" on red-orange.
pub fn type_badge(ui: &mut Ui, t: PokemonType, chart: &TypeChart, language: Language) -> egui::Response {
    chip(ui, chart.name(t, language).to_uppercase(), type_color(t), type_text_color(t))
}

pub fn badges(ui: &mut Ui, types: &[PokemonType], chart: &TypeChart, language: Language) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for &t in types {
            type_badge(ui, t, chart, language);
        }
    });
}

/// A multiplier as "×2", "×½", "×¼", "×0".
pub fn format_multiplier(multiplier: f64) -> String {
    let number = if multiplier == 0.5 {
        "½".to_string()
    } else if multiplier == 0.25 {
        "¼".to_string()
    } else {
        format!("{multiplier}").trim_end_matches(".0").to_string()
    };
    format!("×{number}")
}

/// The colour of a multiplier: red for ×4, orange for ×2, blues for resistances, grey for neutral and immune.
pub fn multiplier_color(multiplier: f64) -> Color32 {
    if multiplier == 0.0 || multiplier == 1.0 {
        MUTED
    } else if multiplier >= 4.0 {
        hex_color(0xff5a3c)
    } else if multiplier > 1.0 {
        hex_color(0xf5a03a)
    } else if multiplier >= 0.5 {
        hex_color(0x6aa8ec)
    } else {
        hex_color(0x9cc6f2)
    }
}

/// A multiplier, drawn unlike the type badges so the two never blur: bold, larger, an outlined capsule with a faint
/// tint, of one width for all values so the badges after it line up.
pub fn multiplier_chip(ui: &mut Ui, multiplier: f64) -> egui::Response {
    let color = multiplier_color(multiplier);
    let galley = ui.painter().layout_no_wrap(format_multiplier(multiplier), egui::FontId::proportional(16.0), color);
    let size = egui::vec2((galley.size().x + 14.0).max(44.0), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(rect, CornerRadius::same(12), color.gamma_multiply(0.16), Stroke::new(1.5, color), egui::StrokeKind::Inside);
        painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    }
    response
}

/// Colour of a base stat by how high it is.
pub fn stat_color(value: u32) -> Color32 {
    match value {
        0..50 => hex_color(0xe05555),
        50..75 => hex_color(0xf0812a),
        75..100 => hex_color(0xf2c94c),
        100..125 => GOOD,
        _ => hex_color(0x3fd8ff),
    }
}

pub fn category_name(category: Category) -> &'static str {
    match category {
        Category::Physical => tr("Physical"),
        Category::Special => tr("Special"),
    }
}

/// Small physical (burst) or special (rings) icon, drawn like the games' category symbols.
pub fn category_icon(ui: &mut Ui, category: Category, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    let r = size / 2.0;
    match category {
        Category::Physical => {
            painter.circle_filled(c, r, hex_color(0xd8502f));
            let points: Vec<egui::Pos2> = (0..16)
                .map(|i| {
                    let angle = i as f32 * std::f32::consts::TAU / 16.0;
                    let radius = if i % 2 == 0 { r * 0.75 } else { r * 0.35 };
                    c + Vec2::angled(angle) * radius
                })
                .collect();
            painter.add(egui::Shape::convex_polygon(points, hex_color(0xffd84a), Stroke::NONE));
        }
        Category::Special => {
            painter.circle_filled(c, r, hex_color(0x4f72c4));
            painter.circle_stroke(c, r * 0.6, Stroke::new(1.5, hex_color(0xe3ebff)));
            painter.circle_stroke(c, r * 0.25, Stroke::new(1.5, hex_color(0xe3ebff)));
        }
    }
    response.on_hover_text(category_name(category))
}

/// The Poké Ball of the start screen and the empty battle view.
pub fn poke_ball(ui: &mut Ui, size: f32, opacity: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    let r = size / 2.0 - 1.0;
    let alpha = |color: Color32| color.gamma_multiply(opacity);
    painter.circle_filled(c, r, alpha(Color32::WHITE));
    // The red upper half as a polygon of the upper semicircle.
    let top: Vec<egui::Pos2> = (0..=32)
        .map(|i| c + Vec2::angled(std::f32::consts::PI + i as f32 * std::f32::consts::PI / 32.0) * r)
        .collect();
    painter.add(egui::Shape::convex_polygon(top, alpha(RED), Stroke::NONE));
    painter.line_segment([c - Vec2::new(r, 0.0), c + Vec2::new(r, 0.0)], Stroke::new(size * 0.07, alpha(DARK_TEXT)));
    painter.circle_stroke(c, r, Stroke::new(size * 0.05, alpha(DARK_TEXT)));
    painter.circle_filled(c, r * 0.28, alpha(DARK_TEXT));
    painter.circle_filled(c, r * 0.17, alpha(Color32::WHITE));
    response
}

pub fn section_title(ui: &mut Ui, text: &str) -> egui::Response {
    ui.label(RichText::new(text).color(MUTED).size(12.0).strong())
}

/// A card or panel background.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new().fill(SURFACE_1).corner_radius(CornerRadius::same(14)).inner_margin(Margin::same(14))
}

pub fn accent_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(DARK_TEXT)).fill(YELLOW)
}

pub fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).size(16.0)).fill(RED)
}

/// A filled five-pointed star, painted rather than typed because the bundled fonts have no ★ glyph.
pub fn star(ui: &mut egui::Ui, size: f32, color: Color32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let center = rect.center();
    let outer = size * 0.5;
    let inner = outer * 0.42;
    let points: Vec<egui::Pos2> = (0..10)
        .map(|i| {
            let radius = if i % 2 == 0 { outer } else { inner };
            let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            center + radius * egui::vec2(angle.cos(), angle.sin())
        })
        .collect();
    // Fill as triangles from the centre: the star is not convex, so one convex fill would cover the notches.
    let painter = ui.painter();
    for i in 0..10 {
        painter.add(egui::Shape::convex_polygon(vec![center, points[i], points[(i + 1) % 10]], color, egui::Stroke::NONE));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipliers_are_written_like_the_games() {
        assert_eq!(format_multiplier(4.0), "×4");
        assert_eq!(format_multiplier(2.0), "×2");
        assert_eq!(format_multiplier(1.5), "×1.5");
        assert_eq!(format_multiplier(0.5), "×½");
        assert_eq!(format_multiplier(0.25), "×¼");
        assert_eq!(format_multiplier(0.0), "×0");
    }
}
