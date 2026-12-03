//! A menu: a box with the current choice that opens a list of all of them.

use crate::focus::{letters, typing, Stop};
use crate::list::{as_typed, box_text, list_rows, toggle_list};
use crate::look::{value_font, Theme};
use crate::paint::{caret, fit, fit_end, hover_outline, text_size, tip, triangle, Dir};
use crate::popup::popup;
use nih_plug_egui::egui::{self, Align2, Color32, CornerRadius, CursorIcon, Event, Pos2, Rect, Sense, Vec2};

/// A box's text starts this far in; its ▾ takes this much at the right,
/// with the gap before it.
const PAD_LEFT: f32 = 11.0;
const PAD_RIGHT: f32 = 30.0;

/// A menu. A click on it opens its list; typed letters filter the list
/// (see [`crate::fuzzy`]), the arrow keys move in it, Enter picks and Esc
/// closes. Closed, under the pointer or reached with Tab, the arrow keys
/// step it (down and right to the next entry); reached with Tab, a letter
/// opens it searching, and Enter or Space open it.
///
/// Options: [`Select::arrows`] puts ◀ ▶ in the box, which step it, the
/// name between them; [`Select::numbers`] is for a list of numbers, where a
/// digit picks its entry at once; [`Select::extra`] adds rows under the
/// list (actions), shown while nothing is typed.
pub struct Select<'a> {
    id: &'a str,
    options: &'a [&'a str],
    current: Option<usize>,
    shown: Option<&'a str>,
    dim: bool,
    query: fn(&str) -> String,
    arrows: bool,
    wrap: bool,
    numbers: bool,
    hint: Option<&'a str>,
    extra: Option<Box<dyn FnOnce(&mut egui::Ui) + 'a>>,
}

impl<'a> Select<'a> {
    /// A menu of `options`, `current` chosen; `id` tells it from the
    /// window's other menus.
    pub fn new(id: &'a str, options: &'a [&'a str], current: Option<usize>) -> Self {
        Select { id, options, current, shown: None, dim: false, query: as_typed, arrows: false, wrap: false, numbers: false, hint: None, extra: None }
    }

    /// Shows `text` in the box instead of the current option's name.
    pub fn shown(mut self, text: &'a str) -> Self {
        self.shown = Some(text);
        self
    }

    /// Faded: its module is off (it still opens).
    pub fn dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    /// Turns what's typed into what's matched: [`crate::note_query`] finds
    /// notes as they're said (fs, gb).
    pub fn query(mut self, query: fn(&str) -> String) -> Self {
        self.query = query;
        self
    }

    /// ◀ ▶ at the box's ends, which step it, the name centred between
    /// them; with `wrap`, stepping past an end comes round to the other.
    pub fn arrows(mut self, wrap: bool) -> Self {
        self.arrows = true;
        self.wrap = wrap;
        self
    }

    /// A list of numbers: a digit picks its entry at once (there's nothing
    /// to filter), with the pointer on the box, Tab on it or its list open.
    pub fn numbers(mut self) -> Self {
        self.numbers = true;
        self
    }

    /// What it does, on hover.
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// Rows under the list, after a line: actions on the current entry.
    /// Left out while a filter is typed.
    pub fn extra(mut self, add: impl FnOnce(&mut egui::Ui) + 'a) -> Self {
        self.extra = Some(Box::new(add));
        self
    }

    /// The width of a plain menu that fits the longest of `options`.
    pub fn width_for(ui: &egui::Ui, options: &[&str]) -> f32 {
        let widest = options.iter().map(|o| text_size(ui, o, value_font(13.5)).x).fold(0.0, f32::max);
        (PAD_LEFT + widest + PAD_RIGHT).ceil()
    }

    /// Draws it in `rect`; returns the option picked, if another is.
    pub fn show(self, ui: &mut egui::Ui, rect: Rect) -> Option<usize> {
        let t = Theme::of(ui.ctx());
        let fade = |c| t.fade(c, self.dim);
        let id = ui.id().with(self.id);
        let popup_id = id.with("popup");
        let n = self.options.len();

        // its parts: the name, and the arrows at its ends
        let arrow_w = if self.arrows { (rect.width() / 3.0).min(28.0) } else { 0.0 };
        let prev = Rect::from_min_size(rect.min, Vec2::new(arrow_w, rect.height()));
        let next = Rect::from_min_size(Pos2::new(rect.right() - arrow_w, rect.top()), Vec2::new(arrow_w, rect.height()));
        let name = Rect::from_min_max(Pos2::new(rect.left() + arrow_w, rect.top()), Pos2::new(rect.right() - arrow_w, rect.bottom()));
        let part = |ui: &mut egui::Ui, r: Rect, what: &str| {
            let response = ui.interact(r, id.with(what), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            match self.hint {
                Some(hint) => response.on_hover_text(tip(ui, hint)),
                None => response,
            }
        };
        let name_response = part(ui, name, "name");
        let arrows = self.arrows.then(|| (part(ui, prev, "prev"), part(ui, next, "next")));
        let hovered = name_response.hovered() || arrows.as_ref().is_some_and(|(p, n)| p.hovered() || n.hovered());

        // the box, and the choice in it (or what's typed into its list)
        let p = ui.painter();
        p.rect_filled(rect, 4.0, fade(t.field));
        p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, fade(t.line)), egui::StrokeKind::Inside);
        let value = self.shown.or(self.current.map(|i| self.options[i])).unwrap_or("");
        let (text, typed) = box_text(ui, popup_id, value);
        // on hover the text turns white, at full strength even when faded:
        // the menu still opens
        let color = if name_response.hovered() || typed { Color32::WHITE } else { fade(t.text) };
        // a value too long is cut at its end; typed text keeps its end
        let fit = |ui: &egui::Ui, text: &str, font, width| if typed { fit_end(ui, text, font, width) } else { fit(ui, text, font, width) };
        let at = if self.arrows {
            let text = fit(ui, &text, value_font(13.5), name.width() - 8.0);
            p.text(name.center(), Align2::CENTER_CENTER, text, value_font(13.5), color)
        } else {
            let text = fit(ui, &text, value_font(13.5), rect.width() - PAD_LEFT - PAD_RIGHT);
            let at = p.text(Pos2::new(rect.left() + PAD_LEFT, rect.center().y), Align2::LEFT_CENTER, text, value_font(13.5), color);
            triangle(ui, Pos2::new(rect.right() - 14.0, rect.center().y), 3.5, Dir::Down, fade(t.dim));
            at
        };
        if typed {
            caret(ui, at);
        }
        match &arrows {
            Some((prev_response, next_response)) => {
                for (response, r, dir, corners) in [
                    (prev_response, prev, Dir::Left, CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }),
                    (&name_response, name, Dir::Down, CornerRadius::ZERO),
                    (next_response, next, Dir::Right, CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }),
                ] {
                    if dir != Dir::Down {
                        triangle(ui, r.center(), 4.0, dir, if response.hovered() { Color32::WHITE } else { fade(t.dim) });
                    }
                    if response.hovered() {
                        hover_outline(ui, r, corners);
                    }
                }
            }
            None => {
                if name_response.hovered() {
                    hover_outline(ui, rect, 4);
                }
            }
        }

        // the keys, and Tab's outline over the box, as the pointer's
        let stop = Stop::new(ui, id, rect, hovered);
        stop.outline(ui, rect, 4);
        let step = |by: i32| -> Option<usize> {
            (n > 0).then(|| match self.current {
                Some(c) if self.wrap => (c as i32 + by).rem_euclid(n as i32) as usize,
                Some(c) => (c as i32 + by).clamp(0, n as i32 - 1) as usize,
                None if by > 0 => 0,
                None => n - 1,
            })
        };
        let mut picked = None;
        let by = stop.steps(ui);
        if by != 0 {
            picked = step(by);
        }
        if let Some((prev_response, next_response)) = &arrows {
            if prev_response.clicked() {
                picked = step(-1);
            }
            if next_response.clicked() {
                picked = step(1);
            }
        }
        let open = ui.memory(|m| m.is_popup_open(popup_id));
        if self.numbers && (hovered || stop.focused || open) && !typing(ui.ctx()) {
            let digits: Vec<String> =
                ui.input(|i| i.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.clone()) } else { None }).collect());
            if let Some(i) = digits.iter().find_map(|d| self.options.iter().position(|o| o == d)) {
                picked = Some(i);
                if open {
                    ui.memory_mut(|m| m.close_popup());
                }
            }
        }
        // a list of numbers only opens; a list of names opens searching
        let takes: fn(char) -> bool = if self.numbers { |_| false } else { letters };
        let start = stop.start(ui, takes);
        if picked.is_none() && (name_response.clicked() || start.is_some()) {
            toggle_list(ui, popup_id, start.unwrap_or_default());
        }

        let (options, current, query) = (self.options, self.current, self.query);
        let mut extra = self.extra;
        popup(ui.ctx(), popup_id, id, rect, rect.width(), true, |ui| {
            let (chosen, filtered) = list_rows(ui, popup_id, options, current, query);
            if chosen.is_some() {
                picked = chosen;
            }
            if !filtered {
                if let Some(add) = extra.take() {
                    ui.separator();
                    add(ui);
                }
            }
        });
        picked.filter(|&i| Some(i) != current)
    }
}
