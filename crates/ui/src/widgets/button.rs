//! Buttons: a plain one, a toggle, and a module's switch (its dot and title).

use crate::focus::Stop;
use crate::look::{label_font, value_font, Theme};
use crate::paint::{hover_outline, lit_fill, paint_dot, spaced, tip};
use crate::set;
use nih_plug::prelude::{BoolParam, Param, ParamSetter};
use nih_plug_egui::egui::{self, text::LayoutJob, Align2, CursorIcon, Pos2, Rect, Sense, Stroke, StrokeKind, TextFormat};

/// A boxed button with `text` (or none: the caller draws on it). Returns
/// whether it's clicked, or pressed with Enter or Space once reached with
/// Tab. Its focus is `ui.id().with(id)` (see [`crate::focus_on`]).
pub fn button(ui: &mut egui::Ui, rect: Rect, text: &str, id: &str) -> bool {
    let t = Theme::of(ui.ctx());
    let id = ui.id().with(id);
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let stop = Stop::new(ui, id, rect, response.hovered());
    ui.painter().rect_filled(rect, 4.0, t.field);
    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0_f32, t.line), StrokeKind::Inside);
    if !text.is_empty() {
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, value_font(13.5), t.text);
    }
    if response.hovered() || stop.focused {
        hover_outline(ui, rect, 4);
    }
    response.clicked() || stop.pressed(ui)
}

/// A button that is on or off, lit in the accent when on; a click switches
/// `param`. Faded when `dim`.
pub fn toggle(ui: &mut egui::Ui, rect: Rect, text: &str, param: &BoolParam, setter: &ParamSetter, dim: bool, hint: &str) {
    let t = Theme::of(ui.ctx());
    let lit = param.value();
    let id = ui.id().with(("toggle", param.name()));
    let response = ui.interact(rect, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip(ui, hint));
    let stop = Stop::new(ui, id, rect, response.hovered());
    // Tab's focus shows as the pointer's
    let hovered = response.hovered() || stop.focused;
    let p = ui.painter();
    p.rect_filled(rect, 4.0, lit_fill(ui, lit, hovered, dim));
    p.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, t.fade(if lit { t.accent } else { t.line }, dim)), StrokeKind::Inside);
    if hovered {
        hover_outline(ui, rect, 4);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, text, value_font(12.5), t.fade(if lit { t.bg } else { t.dim }, dim));
    if response.clicked() || stop.pressed(ui) {
        set(setter, param, !lit);
    }
}

/// A module's title with its on/off dot in front. Clicking either switches
/// the module; on hover the dot and the title light up.
pub struct Switch<'a> {
    param: &'a BoolParam,
    text: &'a str,
    on_hint: &'a str,
    off_hint: &'a str,
}

impl<'a> Switch<'a> {
    pub fn new(param: &'a BoolParam, text: &'a str) -> Self {
        Switch { param, text, on_hint: "", off_hint: "" }
    }

    /// What it says on hover, while on and while off.
    pub fn hints(mut self, on: &'a str, off: &'a str) -> Self {
        self.on_hint = on;
        self.off_hint = off;
        self
    }

    /// The dot a gap from `left` (measured from the dot's glow), the title
    /// `gap` from the dot's centre, placed at `y` by `align`. Returns the
    /// title's rect.
    pub fn show(self, ui: &mut egui::Ui, left: f32, y: f32, align: Align2, gap: f32, setter: &ParamSetter) -> Rect {
        let t = Theme::of(ui.ctx());
        let on = self.param.value();
        let glow = t.dot_glow();
        let dot_x = left + t.gap + glow;
        let text = self.text.to_uppercase();
        let size = {
            let mut job = LayoutJob::default();
            job.append(&text, 0.0, TextFormat { font_id: label_font(11.0), extra_letter_spacing: 1.6, ..Default::default() });
            ui.fonts(|f| f.layout_job(job)).size()
        };
        let title = align.anchor_size(Pos2::new(dot_x + gap, y), size);
        let dot = Pos2::new(dot_x, title.center().y);
        let area = Rect::from_min_max(Pos2::new(dot.x - glow, dot.y - glow), Pos2::new(title.right(), dot.y + glow));
        let id = ui.id().with(("switch", self.param.name()));
        let response = ui
            .interact(area, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip(ui, if on { self.on_hint } else { self.off_hint }));
        let stop = Stop::new(ui, id, area, response.hovered());
        // reached with Tab, it lights as under the pointer, outlined
        let hovered = response.hovered() || stop.focused;
        paint_dot(ui, dot, on, hovered);
        spaced(ui, &text, label_font(11.0), if hovered { t.hover() } else { t.accent }, 1.6, title.left_center(), Align2::LEFT_CENTER);
        if stop.focused {
            hover_outline(ui, area.expand2(egui::Vec2::new(t.tight, 2.0)), 4);
        }
        if response.clicked() || stop.pressed(ui) {
            set(setter, self.param, !on);
        }
        title
    }
}
