//! A knob: big (in a strip of slots) or small (in a bar, its value and
//! label beside it).

use super::value::value_field;
use crate::focus::{number, Stop};
use crate::look::{label_font, value_font, Theme};
use crate::paint::{focus_outline, hover_outline, spaced, text_size};
use crate::set_normalized;
use nih_plug::prelude::{Param, ParamSetter};
use nih_plug_egui::egui::{self, Align2, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, Vec2};

/// A knob on a parameter. Dragged up and down like a vertical slider (the
/// arc only shows the value), shift for fine steps, double-click for the
/// default. Under the pointer or reached with Tab, the arrow keys turn it
/// (up and right up); reached with Tab, a digit or Enter starts typing its
/// value, as a click on the value does. Dimmed (`dim`) it still turns: its
/// module is off, not the knob.
pub struct Knob<'a, P: Param> {
    param: &'a P,
    label: &'a str,
    small: bool,
    dim: bool,
}

/// Where a knob's parts go.
struct Layout {
    /// What the pointer turns.
    hit: Rect,
    centre: Pos2,
    r: f32,
    stroke: f32,
    face: f32,
    /// The pointer line: from and to (from the centre), and its width.
    pointer: (f32, f32, f32),
    steps: usize,
    value: (Pos2, Align2),
    /// Where its value is typed, and how the text sits in it.
    field: (Rect, egui::Align),
    label: (Pos2, Align2),
}

impl<'a, P: Param> Knob<'a, P> {
    pub fn new(param: &'a P, label: &'a str) -> Self {
        Knob { param, label, small: false, dim: false }
    }

    /// The small size: a small arc with its value and label beside it.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    fn value_text(&self) -> String {
        self.param.normalized_value_to_string(self.param.unmodulated_normalized_value(), true)
    }

    /// How wide it draws: a big knob's slot; a small knob's arc, the gap,
    /// and the wider of its value (as shown now) and label.
    pub fn width(&self, ui: &egui::Ui) -> f32 {
        let t = Theme::of(ui.ctx());
        if !self.small {
            return t.knob_slot;
        }
        let label_w = spaced_width(ui, &self.label.to_uppercase());
        let value_w = text_size(ui, &self.value_text(), value_font(13.0)).x;
        t.small_knob + t.tight + label_w.max(value_w)
    }

    fn layout(&self, ui: &egui::Ui, at: Pos2) -> Layout {
        let t = Theme::of(ui.ctx());
        if self.small {
            let r = t.small_knob / 2.0;
            let x = at.x + 2.0 * r + t.tight;
            Layout {
                hit: Rect::from_min_size(Pos2::new(at.x, at.y - t.control / 2.0), Vec2::new(self.width(ui), t.control)),
                centre: Pos2::new(at.x + r, at.y),
                r,
                stroke: t.small_knob_stroke,
                face: r - 6.0,
                pointer: (r - 10.0, r - 6.0, 1.5),
                steps: 24,
                value: (Pos2::new(x, at.y - 14.0), Align2::LEFT_TOP),
                field: (Rect::from_min_size(Pos2::new(x - 4.0, at.y - 15.0), Vec2::new(48.0, 16.0)), egui::Align::Min),
                // as far under the value as a big knob's label, the pair
                // centred on `at`
                label: (Pos2::new(x, at.y + 2.0), Align2::LEFT_TOP),
            }
        } else {
            let size = t.knob;
            let r = size / 2.0 - 5.0;
            Layout {
                hit: Rect::from_min_size(Pos2::new(at.x - t.knob_slot / 2.0, at.y), Vec2::new(t.knob_slot, t.knob_row())),
                centre: Pos2::new(at.x, at.y + size / 2.0),
                r,
                stroke: 4.0,
                face: r - 7.0,
                pointer: (r - 14.0, r - 8.0, 2.0),
                steps: 40,
                value: (Pos2::new(at.x, at.y + size - 3.0), Align2::CENTER_TOP),
                // as wide as the slot's content, so the field never reaches
                // a neighbour's value
                field: (
                    Rect::from_center_size(Pos2::new(at.x, at.y + size + 4.0), Vec2::new(t.knob_slot - t.gap - t.tight, 16.0)),
                    egui::Align::Center,
                ),
                label: (Pos2::new(at.x, at.y + size + 13.0), Align2::CENTER_TOP),
            }
        }
    }

    /// Draws it: a big knob with its top centre at `at`, a small one with
    /// its arc's left edge, middle, at `at`.
    pub fn show(self, ui: &mut egui::Ui, at: Pos2, setter: &ParamSetter) {
        let t = Theme::of(ui.ctx());
        let l = self.layout(ui, at);
        let param = self.param;
        let id = ui.id().with(("knob", param.name()));

        // the pointer and the keys
        let hovered = turn(ui, l.hit, id, param, setter);
        let stop = Stop::new(ui, id, l.hit, hovered);
        let by = stop.turns(ui);
        if by != 0 {
            let fine = ui.input(|i| i.modifiers.shift);
            let v = param.unmodulated_normalized_value();
            let to = if by > 0 { param.next_normalized_step(v, fine) } else { param.previous_normalized_step(v, fine) };
            set_normalized(setter, param, to);
        }
        let hot = hovered || stop.focused;
        let typing = value_field(ui, l.field.0, id, param, setter, l.field.1, stop.start(ui, number));

        // the dial
        let fade = |c| t.fade(c, self.dim);
        let v = param.unmodulated_normalized_value();
        let c = l.centre;
        let (start, span) = (std::f32::consts::PI * 0.75, std::f32::consts::PI * 1.5);
        let arc = |from: f32, to: f32| -> Vec<Pos2> {
            (0..=l.steps).map(|i| from + (to - from) * i as f32 / l.steps as f32).map(|a| c + Vec2::angled(a) * l.r).collect()
        };
        let p = ui.painter();
        p.add(Shape::line(arc(start, start + span), Stroke::new(l.stroke, fade(t.line))));
        if v > 0.001 {
            p.add(Shape::line(arc(start, start + span * v), Stroke::new(l.stroke, fade(t.accent))));
        }
        p.circle_filled(c, l.face, fade(t.knob_face));
        let a = start + span * v;
        let (from, to, width) = l.pointer;
        p.line_segment([c + Vec2::angled(a) * from, c + Vec2::angled(a) * to], Stroke::new(width, fade(t.text)));

        // The value, and its place as shown even while it's typed, so Tab's
        // outline keeps its size. Hot isn't dimmed: it shows the knob turns.
        let value = self.value_text();
        let value_at = l.value.1.anchor_size(l.value.0, text_size(ui, &value, value_font(13.0)));
        if !typing {
            let color = if hot { t.knob_value(true) } else { fade(t.knob_value(false)) };
            p.text(value_at.min, Align2::LEFT_TOP, value, value_font(13.0), color);
        }
        let label_color = if hot { t.knob_label(true) } else { fade(t.knob_label(false)) };
        let label = spaced(ui, &self.label.to_uppercase(), label_font(10.5), label_color, 1.2, l.label.0, l.label.1);
        if stop.focused {
            let dial = Rect::from_center_size(c, Vec2::splat(2.0 * l.r + l.stroke));
            let drawn = dial.union(value_at).union(label);
            if self.small {
                // in a row of boxes: a gap clear at the sides, but only just
                // clear above and below, so it keeps to the row
                hover_outline(ui, drawn.expand2(Vec2::new(t.gap, 2.0)), 4);
            } else {
                focus_outline(ui, drawn);
            }
        }
    }
}

/// A knob label's width, spaced as drawn.
fn spaced_width(ui: &egui::Ui, text: &str) -> f32 {
    let mut job = egui::text::LayoutJob::default();
    let format = egui::TextFormat { font_id: label_font(10.5), extra_letter_spacing: 1.2, ..Default::default() };
    job.append(text, 0.0, format);
    ui.fonts(|f| f.layout_job(job)).size().x
}

/// A knob's handling over `rect`: dragged up and down, shift for fine
/// steps, double-click for the default. Returns whether it's under the
/// pointer or being turned.
fn turn<P: Param>(ui: &mut egui::Ui, rect: Rect, id: egui::Id, param: &P, setter: &ParamSetter) -> bool {
    let response = ui.interact(rect, id, Sense::click_and_drag()).on_hover_cursor(CursorIcon::ResizeVertical);
    let hot = response.hovered() || response.dragged();
    if response.double_clicked() {
        set_normalized(setter, param, param.default_normalized_value());
    } else {
        if response.drag_started() {
            setter.begin_set_parameter(param);
        }
        if response.dragged() {
            let fine = ui.input(|i| i.modifiers.shift);
            let per_point = if fine { 1.0 / 600.0 } else { 1.0 / 150.0 };
            // Accumulate in memory: the parameter may snap to steps, so
            // reading it back each frame would lose small movements.
            let start: f32 = ui.memory(|m| m.data.get_temp(id)).unwrap_or(param.unmodulated_normalized_value());
            let value = (start - response.drag_delta().y * per_point).clamp(0.0, 1.0);
            ui.memory_mut(|m| m.data.insert_temp(id, value));
            setter.set_parameter_normalized(param, value);
        }
        if response.drag_stopped() {
            setter.end_set_parameter(param);
            ui.memory_mut(|m| m.data.remove::<f32>(id));
        }
    }
    hot
}
