//! The keyboard in the window's controls. Each control that takes it is a
//! [`Stop`]. In an open list, typing filters
//! it (the letters in order, see [`fuzzy`]), ↑ ↓ move, Enter picks and Esc
//! closes. On a closed menu under the pointer, or one reached with Tab,
//! the arrows step it; Enter opens one reached with Tab. Tab and
//! Shift-Tab move between the menus and the Voices box, in the window's
//! reading order.

use super::{hover_outline, theme, value_font};
use nih_plug_egui::egui::{self, text::LayoutJob, Event, Id, Key, Pos2, Rect, TextFormat};

/// How well `query` matches `text`: an entry matches when the query's
/// letters (case aside, spaces left out) appear in it in order, side by
/// side or not. Lower is better: entries starting with the query first,
/// then those whose matched letters lie closer together, then shorter
/// ones. With the matched characters' indices in `text`.
pub(super) fn fuzzy(query: &str, text: &str) -> Option<(usize, Vec<usize>)> {
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect();
    let t: Vec<char> = text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    if q.is_empty() {
        return Some((t.len(), Vec::new()));
    }
    let mut best: Option<(usize, Vec<usize>)> = None;
    for start in (0..t.len()).filter(|&s| t[s] == q[0]) {
        let mut found = vec![start];
        let mut j = start + 1;
        for &c in &q[1..] {
            while j < t.len() && t[j] != c {
                j += 1;
            }
            if j == t.len() {
                break;
            }
            found.push(j);
            j += 1;
        }
        if found.len() < q.len() {
            continue;
        }
        let span = found[found.len() - 1] - start;
        let score = if start == 0 { 0 } else { 1000 } + 10 * span + start + t.len();
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((score, found));
        }
    }
    best
}

/// A note typed as it's said, made a name in the Key menu: `fs` is F#,
/// and a flat is the sharp below it (`gb` and `bb` are F# and A#).
pub(super) fn note_query(typed: &str) -> String {
    let t = typed.trim().to_lowercase();
    let mut c = t.chars();
    let (Some(letter), Some(sign), None) = (c.next(), c.next(), c.next()) else {
        return t;
    };
    if !('a'..='g').contains(&letter) {
        return t;
    }
    match sign {
        's' => format!("{letter}#"),
        'b' => {
            const BELOW: [(char, &str); 7] = [('c', "b"), ('d', "c#"), ('e', "d#"), ('f', "e"), ('g', "f#"), ('a', "g#"), ('b', "a#")];
            BELOW.iter().find(|(l, _)| *l == letter).map(|(_, n)| n.to_string()).unwrap_or(t)
        }
        _ => t,
    }
}

/// Whether a text field has the keys: a knob's value or a preset's name
/// being typed. (egui's own Tab focus can sit on any button, which isn't
/// typing; [`begin_frame`] lets go of that.)
pub(super) fn typing(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused()).is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

/// What has been typed into an open list, and which row the keys are on.
#[derive(Clone, Default)]
struct Typed {
    text: String,
    row: Option<usize>,
    /// The frame the list opened in: the key that opened it (Enter) is
    /// not also one for the list.
    opened: u64,
}

/// Opens or closes list `id`, starting it with `text` typed.
pub(super) fn toggle_list(ui: &egui::Ui, id: Id, text: String) {
    let opened = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|d| d.insert_temp(id, Typed { opened, text, row: None }));
    ui.memory_mut(|m| m.toggle_popup(id));
}

/// What's typed into list `id` while it's open, if anything: the menu's
/// box shows it in place of its value.
pub(super) fn typed_text(ui: &egui::Ui, id: Id) -> Option<String> {
    if !ui.memory(|m| m.is_popup_open(id)) {
        return None;
    }
    ui.data(|d| d.get_temp::<Typed>(id)).map(|t| t.text).filter(|t| !t.is_empty())
}

/// The text a menu's box shows: what's typed into its open list, or else
/// its value; and whether it's the typed text.
pub(super) fn box_text(ui: &egui::Ui, id: Id, value: &str) -> (String, bool) {
    match typed_text(ui, id) {
        Some(t) => (t, true),
        None => (value.to_string(), false),
    }
}

/// The caret after typed text drawn in `text_rect`.
pub(super) fn caret(ui: &egui::Ui, text_rect: Rect) {
    let x = text_rect.right() + 1.5;
    let y = text_rect.center().y;
    ui.painter().line_segment([Pos2::new(x, y - 8.0), Pos2::new(x, y + 8.0)], egui::Stroke::new(1.5_f32, egui::Color32::WHITE));
}

/// The rows of open list `id`, filtered by what's been typed (shown in
/// the menu's box, see [`box_text`]), the matched letters lit in each row. `current`
/// is the row shown as chosen; `notes` makes it the Key menu (see
/// [`note_query`]). Returns the option picked, by a click or by Enter, and
/// whether a filter is typed (other rows, like the preset list's actions,
/// stay out of a filtered list).
pub(super) fn list_rows(ui: &mut egui::Ui, id: Id, options: &[&str], current: Option<usize>, notes: bool) -> (Option<usize>, bool) {
    let mut typed: Typed = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let (mut enter, mut close, mut by) = (false, false, 0i32);
    let before = typed.text.clone();
    if !typing(ui.ctx()) && typed.opened != ui.ctx().cumulative_pass_nr() {
        ui.input(|i| {
            for e in &i.events {
                match e {
                    Event::Text(t) => typed.text.push_str(t),
                    Event::Key { key, pressed: true, .. } => match key {
                        Key::Backspace => {
                            typed.text.pop();
                        }
                        Key::ArrowDown => by += 1,
                        Key::ArrowUp => by -= 1,
                        Key::Enter => enter = true,
                        Key::Escape => close = true,
                        _ => {}
                    },
                    _ => {}
                }
            }
        });
    }
    let query = if notes { note_query(&typed.text) } else { typed.text.clone() };
    let mut shown: Vec<(usize, usize, Vec<usize>)> =
        options.iter().enumerate().filter_map(|(i, o)| fuzzy(&query, o).map(|(score, at)| (score, i, at))).collect();
    if !query.trim().is_empty() {
        shown.sort_by_key(|(score, i, _)| (*score, *i));
    }
    let position = |row: Option<usize>| row.and_then(|r| shown.iter().position(|(_, i, _)| *i == r));
    if typed.text != before || (typed.row.is_none() && !typed.text.is_empty()) {
        // a new filter: the keys start on its best match, and the box,
        // drawn before the list, shows it in the next frame
        typed.row = shown.first().map(|(_, i, _)| *i);
        ui.ctx().request_repaint();
    }
    if by != 0 && !shown.is_empty() {
        let at = position(typed.row).or(position(current)).map_or(if by > 0 { -1 } else { shown.len() as i32 }, |p| p as i32);
        let to = (at + by).clamp(0, shown.len() as i32 - 1) as usize;
        typed.row = Some(shown[to].1);
    }

    let filtered = !typed.text.is_empty();
    if filtered && shown.is_empty() {
        // a row like the entries, so the list keeps its shape
        ui.add_enabled(false, egui::SelectableLabel::new(false, egui::RichText::new("No match").font(value_font(13.5)).color(theme::DIM)));
    }
    let mut picked = None;
    for (_, i, at) in &shown {
        let chosen = current == Some(*i);
        let mut job = LayoutJob::default();
        // on the chosen row's accent fill, its lit letters take the dark
        // and keep only the underline
        let plain = if chosen { theme::BG } else { theme::TEXT };
        for (k, ch) in options[*i].chars().enumerate() {
            let lit = at.contains(&k);
            let color = if lit && !chosen { theme::ACCENT } else { plain };
            let underline = if lit { egui::Stroke::new(1.0_f32, color) } else { egui::Stroke::NONE };
            job.append(&ch.to_string(), 0.0, TextFormat { font_id: value_font(13.5), color, underline, ..Default::default() });
        }
        let response = ui.selectable_label(chosen, job);
        // the pointer takes the keys' row only when it moves, so ↑ ↓
        // work with it resting on the list
        if response.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            typed.row = Some(*i);
        }
        if typed.row == Some(*i) {
            hover_outline(ui, response.rect, 4);
        }
        if response.clicked() {
            picked = Some(*i);
        }
    }
    if enter {
        picked = typed.row.filter(|r| position(Some(*r)).is_some()).or(shown.first().map(|(_, i, _)| *i));
    }
    if picked.is_some() || close {
        ui.memory_mut(|m| m.close_popup());
        ui.data_mut(|d| d.remove::<Typed>(id));
    } else {
        ui.data_mut(|d| d.insert_temp(id, typed));
    }
    (picked, filtered)
}

// ---- Tab stops: the controls that take the keyboard -------------------------------------------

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
    Id::new("figaro-focus")
}

/// Before the window is drawn: Tab and Shift-Tab move between last
/// frame's stops. A click lets go, remembering where Tab goes on from (the
/// control clicked, or the one Tab was on); Esc lets go too.
pub(super) fn begin_frame(ctx: &egui::Context) {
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
pub(super) struct Stop {
    pub focused: bool,
    hot: bool,
}

impl Stop {
    /// Control `id` at `rect`, in Tab's order this frame; `hovered`: the
    /// pointer is on it.
    pub(super) fn new(ui: &egui::Ui, id: Id, rect: Rect, hovered: bool) -> Self {
        let focused = ui.data_mut(|d| {
            let f = d.get_temp_mut_or_default::<Focus>(focus_id());
            f.now.push((id, rect));
            f.on == Some(id)
        });
        let free = !typing(ui.ctx()) && !ui.memory(|m| m.any_popup_open());
        Stop { focused, hot: (hovered || focused) && free }
    }

    /// ↓ → step to the next value, ↑ ← to the one before: 1, -1 or 0.
    pub(super) fn steps(&self, ui: &egui::Ui) -> i32 {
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
    pub(super) fn turns(&self, ui: &egui::Ui) -> i32 {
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
    pub(super) fn start(&self, ui: &egui::Ui, takes: impl Fn(char) -> bool) -> Option<String> {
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
    pub(super) fn outline(&self, ui: &egui::Ui, rect: Rect, corners: impl Into<egui::CornerRadius>) {
        if self.focused {
            hover_outline(ui, rect, corners);
        }
    }
}

/// What a menu takes to start searching: any letter, digit or sign.
pub(super) fn letters(c: char) -> bool {
    !c.is_whitespace()
}

/// What a knob takes to start typing its value: a digit, sign or point.
pub(super) fn number(c: char) -> bool {
    c.is_ascii_digit() || "-+.,".contains(c)
}

#[cfg(test)]
mod tests {
    use super::{fuzzy, note_query};

    fn rank<'a>(query: &str, options: &[&'a str]) -> Vec<&'a str> {
        let mut m: Vec<_> = options.iter().filter_map(|o| fuzzy(query, o).map(|(s, _)| (s, *o))).collect();
        m.sort_by_key(|(s, _)| *s);
        m.into_iter().map(|(_, o)| o).collect()
    }

    #[test]
    fn letters_in_order_match() {
        assert!(fuzzy("hrd", "Hard tune").is_some());
        assert!(fuzzy("mpent", "Major Pentatonic").is_some());
        assert!(fuzzy("drh", "Hard tune").is_none());
        assert_eq!(fuzzy("hrd", "Hard tune").unwrap().1, [0, 2, 3]);
    }

    #[test]
    fn entries_starting_with_the_query_come_first() {
        let scales = ["Chromatic", "Major", "Minor", "Harmonic Minor", "Major Pentatonic", "Minor Pentatonic", "Blues", "Custom"];
        assert_eq!(rank("min", &scales), ["Minor", "Minor Pentatonic", "Harmonic Minor"]);
        assert_eq!(rank("m", &scales)[..2], ["Major", "Minor"]);
    }

    #[test]
    fn notes_are_found_as_they_are_said() {
        let notes = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        for (typed, want) in [("f", "F"), ("f#", "F#"), ("fs", "F#"), ("gb", "F#"), ("bb", "A#"), ("cb", "B")] {
            assert_eq!(rank(&note_query(typed), &notes)[0], want, "{typed}");
        }
    }
}
