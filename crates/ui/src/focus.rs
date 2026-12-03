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

/// The controls that take Tab: those drawn last frame, in Tab's order;
/// the one Tab is on; and where Tab goes on from when it's on none.
#[derive(Clone, Default)]
struct Focus {
    last: Vec<Entry>,
    now: Vec<Entry>,
    on: Option<Id>,
    from: Option<From>,
    /// a value was being typed as the last frame began (egui lets go of
    /// a text field on Esc before the frame is ours to read)
    was_typing: bool,
    /// the group the stops drawn now go in (see [`group`])
    seq: u32,
    /// the frame a dialog last showed in (see [`modal`])
    modal: u64,
    /// where Tab was before it went into an open popup
    outside: Option<Id>,
    /// Esc this frame, not to leave a value being typed
    escaped: bool,
}

#[derive(Clone, Copy)]
struct Entry {
    id: Id,
    rect: Rect,
    /// its group: stops go group by group, in reading order in each
    seq: u32,
    /// in a popup: while one is open, Tab only goes through its stops
    popup: bool,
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

/// The stops `add` draws, as one group in Tab's order: Tab goes through
/// them (in reading order) before it goes on, and the stops drawn before
/// and after the group come before and after it. A plugin's modules, each
/// a group, are gone through one by one instead of row by row across the
/// window.
pub fn group<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let bump = |ui: &egui::Ui| ui.data_mut(|d| d.get_temp_mut_or_default::<Focus>(focus_id()).seq += 1);
    bump(ui);
    let r = add(ui);
    bump(ui);
    r
}

/// A dialog is shown this frame, on `layer`: Tab and the keys are its own
/// widgets' (egui's focus), not the window's stops behind it. Tab goes
/// round its widgets without leaving it, and the window behind doesn't
/// take clicks.
pub fn modal(ctx: &egui::Context, layer: egui::LayerId) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Focus>(focus_id()).modal = pass);
    ctx.memory_mut(|m| m.set_modal_layer(layer));
}

/// Tab's focus on control `id`: where a popup or dialog hands it back to
/// the control that opened it.
pub fn focus_on(ctx: &egui::Context, id: Id) {
    ctx.data_mut(|d| {
        let f = d.get_temp_mut_or_default::<Focus>(focus_id());
        f.on = Some(id);
        f.from = None;
    });
}

/// Esc was pressed this frame, and not to leave a value being typed:
/// to close a popup.
pub fn escaped(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Focus>(focus_id())).is_some_and(|f| f.escaped)
}

/// Whether a dialog was shown in the frame before.
fn in_modal(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Focus>(focus_id())).is_some_and(|f| f.modal > 0 && f.modal + 2 >= pass)
}

/// Group by group; in each, rows top to bottom, then left to right. A
/// control is in a row when it starts above the middle of the row's first
/// (topmost) control: a switch beside a box, a black key beside a white
/// one, though their tops differ.
fn reading_order(stops: &mut Vec<Entry>) {
    stops.sort_by(|a, b| (a.seq, a.rect.top()).partial_cmp(&(b.seq, b.rect.top())).unwrap());
    let mut row = 0;
    let mut rows = Vec::with_capacity(stops.len());
    let mut first: Option<Entry> = None;
    for e in stops.iter() {
        match first {
            Some(f) if f.seq == e.seq && e.rect.top() < f.rect.center().y => {}
            _ => {
                row += 1;
                first = Some(*e);
            }
        }
        rows.push(row);
    }
    let mut keyed: Vec<(usize, Entry)> = rows.into_iter().zip(stops.drain(..)).collect();
    keyed.sort_by(|(ra, a), (rb, b)| (ra, a.rect.left()).partial_cmp(&(rb, b.rect.left())).unwrap());
    stops.extend(keyed.into_iter().map(|(_, e)| e));
}

/// Before the window is drawn: Tab and Shift-Tab move between last
/// frame's stops (in an open popup, between its own). A click lets go,
/// remembering where Tab goes on from (the control clicked, or the one
/// Tab was on); Esc lets go too.
pub(crate) fn begin_frame(ctx: &egui::Context) {
    let popup_open = ctx.memory(|m| m.any_popup_open());
    let typing = typing(ctx);
    let modal = in_modal(ctx);
    // egui moves its own focus with Tab too, onto any button: Tab here is
    // the stops', so it lets go of anything but a text field (a dialog's
    // widgets keep egui's focus: Tab is theirs)
    if !typing && !modal {
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }
    let scale = crate::look::Window::of(ctx).scale;
    let (tab, back, escape, click) = ctx.input(|i| {
        // Shift as the Tab key's own: the frame's modifiers can miss it
        let tab = i.events.iter().find_map(|e| match e {
            Event::Key { key: Key::Tab, pressed: true, modifiers, .. } => Some(modifiers.shift),
            _ => None,
        });
        // in design units, as the stops are placed (the window is scaled)
        let click = i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten().map(|p| (p.to_vec2() / scale).to_pos2());
        (tab.is_some(), tab.unwrap_or(false) || i.modifiers.shift, i.key_pressed(Key::Escape), click)
    });
    ctx.data_mut(|d| {
        let f = d.get_temp_mut_or_default::<Focus>(focus_id());
        f.last = std::mem::take(&mut f.now);
        f.seq = 0;
        reading_order(&mut f.last);
        f.escaped = escape && !typing && !f.was_typing;
        if modal {
            f.was_typing = typing;
            return;
        }
        // in an open popup, Tab goes through its stops (a list has none:
        // its keys are the arrows)
        let popup_stops: Vec<Id> = f.last.iter().filter(|e| e.popup).map(|e| e.id).collect();
        if !popup_open {
            // back from a popup: Tab goes on from where it was before it
            if let Some(id) = f.on.filter(|id| popup_stops.contains(id)).and(f.outside.take()) {
                f.on = Some(id);
            }
        }
        let outside: Vec<Id> = f.last.iter().filter(|e| !e.popup).map(|e| e.id).collect();
        if let Some(at) = click {
            let clicked = f.last.iter().rev().find(|e| e.rect.contains(at)).map(|e| e.id);
            if clicked.is_some_and(|id| popup_stops.contains(&id)) {
                // a click in a popup leaves the window's focus as it was
            } else {
                f.from = clicked.map(From::Clicked).or(f.on.map(From::Left)).or(f.from);
                f.on = None;
            }
        } else if escape && !popup_open && !typing && !f.was_typing {
            // (Esc in a value being typed only leaves the typing)
            f.from = f.on.map(From::Left).or(f.from);
            f.on = None;
        } else if tab && popup_open && !popup_stops.is_empty() {
            // (Tab in a value being typed sets it, and goes on too)
            let n = popup_stops.len();
            let to = match f.on.and_then(|id| popup_stops.iter().position(|i| *i == id)) {
                Some(p) => if back { (p + n - 1) % n } else { (p + 1) % n },
                None => {
                    f.outside = f.on.or(f.outside);
                    if back { n - 1 } else { 0 }
                }
            };
            f.on = Some(popup_stops[to]);
        } else if tab && !popup_open && !outside.is_empty() {
            let n = outside.len();
            let find = |id: Id| outside.iter().position(|i| *i == id);
            let to = match (f.on, f.from) {
                (Some(id), _) => find(id).map(|p| if back { (p + n - 1) % n } else { (p + 1) % n }),
                (None, Some(From::Left(id))) => find(id),
                (None, Some(From::Clicked(id))) => find(id).map(|p| if back { (p + n - 1) % n } else { (p + 1) % n }),
                (None, None) => None,
            };
            let to = to.unwrap_or(if back { n - 1 } else { 0 });
            f.on = Some(outside[to]);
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
/// - [`Stop::pressed`]: once reached with Tab, Enter or Space, as a click;
/// - [`Stop::outline`]: the pointer's outline, while Tab is on it.
pub struct Stop {
    pub focused: bool,
    hot: bool,
}

impl Stop {
    /// Control `id` at `rect`, in Tab's order this frame; `hovered`: the
    /// pointer is on it.
    pub fn new(ui: &egui::Ui, id: Id, rect: Rect, hovered: bool) -> Self {
        // an open popup takes the keys from the window's controls, not from
        // those in it (a stepper in a menu)
        let in_popup = ui.layer_id().order == egui::Order::Foreground;
        let focused = ui.data_mut(|d| {
            let f = d.get_temp_mut_or_default::<Focus>(focus_id());
            f.now.push(Entry { id, rect, seq: f.seq, popup: in_popup });
            f.on == Some(id)
        });
        let free = !typing(ui.ctx()) && !in_modal(ui.ctx()) && (in_popup || !ui.memory(|m| m.any_popup_open()));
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

    /// On a control reached with Tab, Enter or Space: a click from the
    /// keys, for a button or a switch.
    pub fn pressed(&self, ui: &egui::Ui) -> bool {
        self.hot && self.focused && ui.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Space))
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

