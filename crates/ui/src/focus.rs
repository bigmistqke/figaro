//! Tab's focus: the controls that take the keyboard, each a [`Stop`].
//!
//! Tab and Shift-Tab move between the stops drawn last frame, in reading
//! order (rows top to bottom, then left to right). A click lets go of the
//! focus and remembers where Tab goes on from (after the control clicked,
//! or back to the one Tab was on); Esc lets go too.

use crate::paint::hover_outline;
use nih_plug_egui::egui::{self, Event, Id, Key, Rect};

/// Whether a text field has the keys: a knob's value or a preset's name
/// being typed. (egui's own Tab focus can sit on any button, which isn't
/// typing; the focus here lets go of that.)
pub fn typing(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

/// The controls that take Tab: those drawn last frame, in reading order;
/// the one Tab is on; and where Tab goes on from when it's on none.
#[derive(Clone, Default)]
struct Focus {
    last: Vec<(Id, Rect)>,
    now: Vec<(Id, Rect)>,
    on: Option<Id>,
    from: Option<From>,
    /// a value was being typed as the last frame began (egui lets go of
    /// a text field on Esc before the frame is ours to read)
    was_typing: bool,
}

/// Where Tab goes on from after a click or Esc let go of the focus.
#[derive(Clone, Copy)]
enum From {
    /// the control the focus was on, which Tab goes back to
    Left(Id),
    /// a control clicked, from which Tab goes on to the next
    Clicked(Id),
}

fn focus_id() -> Id {
    Id::new("plugin-ui-focus")
}

/// Before the window is drawn: Tab and Shift-Tab move between last
/// frame's stops. A click lets go, remembering where Tab goes on from (the
/// control clicked, or the one Tab was on); Esc lets go too.
pub(crate) fn begin_frame(ctx: &egui::Context) {
    let popup_open = ctx.memory(|m| m.any_popup_open());
    let typing = typing(ctx);
    // egui moves its own focus with Tab too, onto any button: Tab here is
    // the stops', so it lets go of anything but a text field
    if !typing {
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }
    let (tab, back, escape, click) = ctx.input(|i| {
        // Shift as the Tab key's own: the frame's modifiers can miss it
        let tab = i.events.iter().find_map(|e| match e {
            Event::Key { key: Key::Tab, pressed: true, modifiers, .. } => Some(modifiers.shift),
            _ => None,
        });
        let click = i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten();
        (tab.is_some(), tab.unwrap_or(false) || i.modifiers.shift, i.key_pressed(Key::Escape), click)
    });
    ctx.data_mut(|d| {
        let f = d.get_temp_mut_or_default::<Focus>(focus_id());
        f.last = std::mem::take(&mut f.now);
        // rows top to bottom (to the nearest few units), then left to right
        f.last.sort_by(|a, b| ((a.1.top() / 8.0).round(), a.1.left()).partial_cmp(&((b.1.top() / 8.0).round(), b.1.left())).unwrap());
        if let Some(at) = click {
            let clicked = f.last.iter().find(|(_, r)| r.contains(at)).map(|(id, _)| From::Clicked(*id));
            f.from = clicked.or(f.on.map(From::Left)).or(f.from);
            f.on = None;
        } else if escape && !popup_open && !typing && !f.was_typing {
            // (Esc in a value being typed only leaves the typing)
            f.from = f.on.map(From::Left).or(f.from);
            f.on = None;
        } else if tab && !popup_open && !typing && !f.last.is_empty() {
            let n = f.last.len();
            let find = |id: Id| f.last.iter().position(|(i, _)| *i == id);
            let to = match (f.on, f.from) {
                (Some(id), _) => find(id).map(|p| if back { (p + n - 1) % n } else { (p + 1) % n }),
                (None, Some(From::Left(id))) => find(id),
                (None, Some(From::Clicked(id))) => find(id).map(|p| if back { (p + n - 1) % n } else { (p + 1) % n }),
                (None, None) => None,
            };
            let to = to.unwrap_or(if back { n - 1 } else { 0 });
            f.on = Some(f.last[to].0);
        }
        f.was_typing = typing;
    });
}

/// One control that takes the keyboard: a stop in Tab's order, at the
/// place it's drawn. Its keys work while it's hot: under the pointer or
/// reached with Tab, and nothing else has the keys (a text field being
/// typed in, an open list).
///
/// - [`Stop::steps`]: the arrow keys, to step through a list's entries;
/// - [`Stop::turns`]: the arrow keys, to turn a value up or down;
/// - [`Stop::start`]: only once reached with Tab, a key that starts
///   working in it: Enter or Space, or a character it takes;
/// - [`Stop::outline`]: the pointer's outline, while Tab is on it.
pub struct Stop {
    pub focused: bool,
    hot: bool,
}

impl Stop {
    /// Control `id` at `rect`, in Tab's order this frame; `hovered`: the
    /// pointer is on it.
    pub fn new(ui: &egui::Ui, id: Id, rect: Rect, hovered: bool) -> Self {
        let focused = ui.data_mut(|d| {
            let f = d.get_temp_mut_or_default::<Focus>(focus_id());
            f.now.push((id, rect));
            f.on == Some(id)
        });
        // an open popup takes the keys from the window's controls, not from
        // those in it (a stepper in a menu)
        let in_popup = ui.layer_id().order == egui::Order::Foreground;
        let free = !typing(ui.ctx()) && (in_popup || !ui.memory(|m| m.any_popup_open()));
        Stop { focused, hot: (hovered || focused) && free }
    }

    /// ↓ → step to the next value, ↑ ← to the one before: 1, -1 or 0.
    pub fn steps(&self, ui: &egui::Ui) -> i32 {
        if !self.hot {
            return 0;
        }
        ui.input(|i| {
            let next = i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowRight);
            let prev = i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::ArrowLeft);
            next as i32 - prev as i32
        })
    }

    /// ↑ → turn the value up, ↓ ← down: 1, -1 or 0.
    pub fn turns(&self, ui: &egui::Ui) -> i32 {
        if !self.hot {
            return 0;
        }
        ui.input(|i| {
            let up = i.key_pressed(Key::ArrowUp) || i.key_pressed(Key::ArrowRight);
            let down = i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowLeft);
            up as i32 - down as i32
        })
    }

    /// On a control reached with Tab, a key that starts working in it:
    /// the characters typed that `takes` accepts, or `""` for Enter or
    /// Space.
    pub fn start(&self, ui: &egui::Ui, takes: impl Fn(char) -> bool) -> Option<String> {
        if !self.hot || !self.focused {
            return None;
        }
        ui.input(|i| {
            let text: String = i.events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.as_str()) } else { None }).collect();
            let text: String = text.chars().filter(|&c| takes(c)).collect();
            if !text.is_empty() {
                Some(text)
            } else if i.key_pressed(Key::Enter) || i.key_pressed(Key::Space) {
                Some(String::new())
            } else {
                None
            }
        })
    }

    /// The pointer's outline over `rect`, while Tab is on it.
    pub fn outline(&self, ui: &egui::Ui, rect: Rect, corners: impl Into<egui::CornerRadius>) {
        if self.focused {
            hover_outline(ui, rect, corners);
        }
    }
}

/// What a menu takes to start searching: any letter, digit or sign.
pub fn letters(c: char) -> bool {
    !c.is_whitespace()
}

/// What a knob takes to start typing its value: a digit, sign or point.
pub fn number(c: char) -> bool {
    c.is_ascii_digit() || "-+.,".contains(c)
}

