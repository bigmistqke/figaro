//! Drawing helpers the widgets share: outlines, lines on whole pixels,
//! text with letter spacing, and small shapes.

use crate::look::{label_font, Theme, Window};
use nih_plug_egui::egui::{
    self, text::LayoutJob, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextFormat, Vec2,
};

/// Scales `layer` to the window's scale (each popup and dialog is a layer
/// of its own, and egui doesn't scale them with the window).
pub fn scaled(ctx: &egui::Context, layer: egui::LayerId) {
    ctx.set_transform_layer(layer, egui::emath::TSTransform::from_scaling(Window::of(ctx).scale));
}

/// An area's clip rect starts as the window in points, which is smaller
/// than the scaled layout in design units: without this, anything drawn
/// past the window's width in points (the right side) is cut away.
pub fn design_clip(ui: &mut egui::Ui) {
    let size = Window::of(ui.ctx()).size;
    ui.set_clip_rect(Rect::from_min_size(Pos2::ZERO, size));
}

/// Screen pixels per design unit.
pub fn pixels(ui: &egui::Ui) -> f32 {
    ui.ctx().pixels_per_point() * Window::of(ui.ctx()).scale
}

/// A 1-unit line's width, rounded to whole screen pixels: a unit is 1.5
/// pixels on a Retina screen at 75 %, and a line that covers half a pixel
/// on one side looks brighter there than on the other.
pub fn hairline(ui: &egui::Ui) -> f32 {
    let px = pixels(ui);
    px.round().max(1.0) / px
}

/// `x` on the nearest screen pixel's edge.
pub fn snap_x(ui: &egui::Ui, x: f32) -> f32 {
    let px = pixels(ui);
    (x * px).round() / px
}

/// `rect` with its edges on screen pixels.
pub fn snap(ui: &egui::Ui, rect: Rect) -> Rect {
    Rect::from_min_max(Pos2::new(snap_x(ui, rect.left()), snap_x(ui, rect.top())), Pos2::new(snap_x(ui, rect.right()), snap_x(ui, rect.bottom())))
}

/// Hover on anything clickable but a knob: an outline one screen pixel
/// wide, in the theme's ring colour. Tab's focus is shown with it too.
pub fn hover_outline(ui: &egui::Ui, rect: Rect, corners: impl Into<egui::CornerRadius>) {
    let theme = Theme::of(ui.ctx());
    ui.painter().rect_stroke(snap(ui, rect), corners, Stroke::new(1.0 / pixels(ui), theme.ring()), StrokeKind::Inside);
}

/// Tab's outline around what a control draws (`drawn`), a gap clear of it.
pub fn focus_outline(ui: &egui::Ui, drawn: Rect) {
    hover_outline(ui, drawn.expand(Theme::of(ui.ctx()).gap), 4);
}

/// A tooltip's text. Tooltips aren't drawn at the window's scale, so they
/// get a smaller face of their own (and a width cap, in the style).
pub fn tip(ui: &egui::Ui, text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(label_font(10.5)).color(Theme::of(ui.ctx()).text)
}

/// Text with letter spacing (egui's painter text has none), placed by
/// `align`; returns where it went.
pub fn spaced(ui: &egui::Ui, text: &str, font: FontId, color: Color32, spacing: f32, pos: Pos2, align: Align2) -> Rect {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color, extra_letter_spacing: spacing, ..Default::default() });
    let galley = ui.fonts(|f| f.layout_job(job));
    let rect = align.anchor_size(pos, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect
}

/// A section's title: spaced capitals in the accent, its top left at `pos`.
pub fn title(ui: &egui::Ui, text: &str, pos: Pos2) -> Rect {
    spaced(ui, &text.to_uppercase(), label_font(11.0), Theme::of(ui.ctx()).accent, 1.6, pos, Align2::LEFT_TOP)
}

/// A row label in a popup's grid: small dim capitals, `hint` on hover.
pub fn menu_label(ui: &mut egui::Ui, text: &str, hint: &str) {
    let theme = Theme::of(ui.ctx());
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: label_font(10.5), color: theme.dim, extra_letter_spacing: 1.3, ..Default::default() };
    job.append(&text.to_uppercase(), 0.0, format);
    let galley = ui.fonts(|f| f.layout_job(job));
    let (rect, response) = ui.allocate_exact_size(Vec2::new(galley.size().x, 26.0), Sense::hover());
    ui.painter().galley(Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0), galley, theme.dim);
    response.on_hover_text(tip(ui, hint));
}

/// The size of `text` in `font`, on one line.
pub fn text_size(ui: &egui::Ui, text: &str, font: FontId) -> Vec2 {
    ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, Color32::WHITE).size())
}

/// `text` cut to fit `width` in `font`, ending in "..." when cut.
pub fn fit(ui: &egui::Ui, text: &str, font: FontId, width: f32) -> String {
    let w = |t: &str| text_size(ui, t, font.clone()).x;
    if w(text) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let cut = format!("{}...", chars.iter().collect::<String>().trim_end());
        if w(&cut) <= width {
            return cut;
        }
    }
    String::new()
}

/// The end of `text` that fits `width` in `font`: typed text, which
/// keeps its last letters (and the caret after them) in view.
pub fn fit_end(ui: &egui::Ui, text: &str, font: FontId, width: f32) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() && text_size(ui, &chars.iter().collect::<String>(), font.clone()).x > width {
        chars.remove(0);
    }
    chars.into_iter().collect()
}

/// The caret after typed text drawn in `text_rect`.
pub fn caret(ui: &egui::Ui, text_rect: Rect) {
    let x = text_rect.right() + 1.5;
    let y = text_rect.center().y;
    ui.painter().line_segment([Pos2::new(x, y - 8.0), Pos2::new(x, y + 8.0)], Stroke::new(1.5_f32, Color32::WHITE));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Down,
}

/// A small filled triangle pointing `dir`, centred on `c`.
pub fn triangle(ui: &egui::Ui, c: Pos2, r: f32, dir: Dir, color: Color32) {
    let points = match dir {
        Dir::Left => vec![c + Vec2::new(-r, 0.0), c + Vec2::new(r * 0.7, -r), c + Vec2::new(r * 0.7, r)],
        Dir::Right => vec![c + Vec2::new(r, 0.0), c + Vec2::new(-r * 0.7, -r), c + Vec2::new(-r * 0.7, r)],
        Dir::Down => vec![c + Vec2::new(0.0, r * 0.7), c + Vec2::new(-r, -r * 0.5), c + Vec2::new(r, -r * 0.5)],
    };
    ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
}

/// A toggle's fill: dark when off, the accent when on, and white while a
/// lit one is hovered (a white outline on the light blue barely shows).
pub fn lit_fill(ui: &egui::Ui, lit: bool, hovered: bool, dim: bool) -> Color32 {
    let theme = Theme::of(ui.ctx());
    match (lit, hovered) {
        (true, true) => theme.hover(),
        (true, false) => theme.fade(theme.accent, dim),
        (false, _) => theme.fade(theme.field, dim),
    }
}

/// A module's on/off dot's radius.
pub const DOT_R: f32 = 5.0;
/// Its glow's radius when on: the dot's edge, for spacing.
pub const DOT_GLOW: f32 = 8.0;

/// A module's on/off dot: lit when on, a ring when off. On hover the dot
/// itself turns white: the ring when off, the disc when on.
pub fn paint_dot(ui: &egui::Ui, dot: Pos2, on: bool, hovered: bool) {
    let theme = Theme::of(ui.ctx());
    let p = ui.painter();
    if on {
        p.circle_filled(dot, DOT_GLOW, theme.accent.gamma_multiply(0.18));
        p.circle_filled(dot, DOT_R, if hovered { theme.hover() } else { theme.accent });
    } else {
        let edge = if hovered { theme.hover() } else { theme.dim };
        p.circle_stroke(dot, 4.5, Stroke::new(1.5_f32, edge));
    }
}
