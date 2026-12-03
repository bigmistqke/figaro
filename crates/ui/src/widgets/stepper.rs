//! A number between ◀ ▶.

use super::value::value_field;
use crate::focus::{number, typing, Stop};
use crate::look::{value_font, Theme};
use crate::paint::{hover_outline, tip, triangle, Dir};
use crate::set_normalized;
use nih_plug::prelude::{Param, ParamSetter};
use nih_plug_egui::egui::{self, Align2, Color32, CornerRadius, CursorIcon, Event, Pos2, Rect, Sense, Vec2};

/// ◀ value ▶ on a parameter: the arrows step it by the parameter's steps,
/// as the arrow keys do (up and right up) with the pointer on it or Tab
/// on it. Its value is typed as a knob's is: a click on it, or, with the
/// pointer on the box or Tab on it, a digit; Enter, Tab or a click
/// elsewhere sets it, Esc leaves it.
pub struct Stepper<'a, P: Param> {
    param: &'a P,
    hint: Option<&'a str>,
}

impl<'a, P: Param> Stepper<'a, P> {
    pub fn new(param: &'a P) -> Self {
        Stepper { param, hint: None }
    }

    /// What it does, on hover.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }

    pub fn show(self, ui: &mut egui::Ui, rect: Rect, setter: &ParamSetter) {
        let t = Theme::of(ui.ctx());
        let param = self.param;
        let id = ui.id().with(("stepper", param.name()));
        let arrow_w = (rect.width() / 3.0).min(26.0);
        let prev = Rect::from_min_size(rect.min, Vec2::new(arrow_w, rect.height()));
        let next = Rect::from_min_size(Pos2::new(rect.right() - arrow_w, rect.top()), Vec2::new(arrow_w, rect.height()));
        let middle = Rect::from_min_max(prev.right_top(), next.left_bottom());

        ui.painter().rect_filled(rect, 4.0, t.field);
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, t.line), egui::StrokeKind::Inside);
        let v = param.unmodulated_normalized_value();
        let mut to = None;
        for (r, dir, by, corners) in [
            (prev, Dir::Left, -1, CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }),
            (next, Dir::Right, 1, CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }),
        ] {
            let response = ui.interact(r, id.with(by), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let response = match self.hint {
                Some(hint) => response.on_hover_text(tip(ui, hint)),
                None => response,
            };
            triangle(ui, r.center(), 4.0, dir, if response.hovered() { Color32::WHITE } else { t.dim });
            if response.hovered() {
                hover_outline(ui, r, corners);
            }
            if response.clicked() {
                to = Some(by);
            }
        }

        let hovered = ui.rect_contains_pointer(rect);
        let stop = Stop::new(ui, id, rect, hovered);
        stop.outline(ui, rect, 4);
        let by = stop.turns(ui);
        if by != 0 {
            to = Some(by);
        }
        if let Some(by) = to {
            let n = if by > 0 { param.next_normalized_step(v, false) } else { param.previous_normalized_step(v, false) };
            set_normalized(setter, param, n);
        }
        // a digit with the pointer on it starts the typing too: it's in a
        // menu, where Tab doesn't reach
        let start = stop.start(ui, number).or_else(|| {
            (hovered && !typing(ui.ctx())).then(|| {
                ui.input(|i| {
                    i.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect::<String>()
                })
            })
            .filter(|s| s.chars().next().is_some_and(number))
        });
        let typed = value_field(ui, middle, id, param, setter, egui::Align::Center, start);
        if !typed {
            let text = param.normalized_value_to_string(param.unmodulated_normalized_value(), true);
            let over = ui.rect_contains_pointer(middle);
            ui.painter().text(middle.center(), Align2::CENTER_CENTER, text, value_font(12.5), if over { Color32::WHITE } else { t.text });
        }
    }
}
