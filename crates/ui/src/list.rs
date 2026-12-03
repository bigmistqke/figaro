//! A menu's list, filtered by what's typed: the letters in order
//! ([`fuzzy`]), the matched letters lit.

use crate::focus::typing;
use crate::look::{value_font, Theme};
use crate::paint::hover_outline;
use nih_plug_egui::egui::{self, text::LayoutJob, Event, Id, Key, TextFormat};

/// How well `query` matches `text`: an entry matches when the query's
/// letters (case aside, spaces left out) appear in it in order, side by
/// side or not. Lower is better: entries starting with the query first,
/// then those whose matched letters lie closer together, then shorter
/// ones. With the matched characters' indices in `text`.
pub fn fuzzy(query: &str, text: &str) -> Option<(usize, Vec<usize>)> {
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

/// A note typed as it's said, made a note's name (a [`crate::Select`]'s
/// `query`, for a menu of notes): `fs` is F#,
/// and a flat is the sharp below it (`gb` and `bb` are F# and A#).
pub fn note_query(typed: &str) -> String {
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

/// What's typed, matched as it is.
pub fn as_typed(typed: &str) -> String {
    typed.to_string()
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
pub fn toggle_list(ui: &egui::Ui, id: Id, text: String) {
    let opened = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|d| d.insert_temp(id, Typed { opened, text, row: None }));
    ui.memory_mut(|m| m.toggle_popup(id));
}

/// What's typed into list `id` while it's open, if anything: the menu's
/// box shows it in place of its value.
pub fn typed_text(ui: &egui::Ui, id: Id) -> Option<String> {
    if !ui.memory(|m| m.is_popup_open(id)) {
        return None;
    }
    ui.data(|d| d.get_temp::<Typed>(id)).map(|t| t.text).filter(|t| !t.is_empty())
}

/// The text a menu's box shows: what's typed into its open list, or else
/// its value; and whether it's the typed text.
pub fn box_text(ui: &egui::Ui, id: Id, value: &str) -> (String, bool) {
    match typed_text(ui, id) {
        Some(t) => (t, true),
        None => (value.to_string(), false),
    }
}

/// The rows of open list `id`, filtered by what's been typed (shown in
/// the menu's box, see [`box_text`]), the matched letters lit in each row.
/// `current` is the row shown as chosen; `query` turns what's typed into
/// what's matched (see [`note_query`]). Returns the option picked, by a
/// click or by Enter, and whether a filter is typed (other rows, like a
/// preset list's actions, stay out of a filtered list).
pub fn list_rows(ui: &mut egui::Ui, id: Id, options: &[&str], current: Option<usize>, query: fn(&str) -> String) -> (Option<usize>, bool) {
    let theme = Theme::of(ui.ctx());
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
    let query = query(&typed.text);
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

    // a row on one line: the list grows to fit it
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    let filtered = !typed.text.is_empty();
    if filtered && shown.is_empty() {
        // a row like the entries, so the list keeps its shape
        ui.add_enabled(false, egui::SelectableLabel::new(false, egui::RichText::new("No match").font(value_font(13.5)).color(theme.dim)));
    }
    let mut picked = None;
    for (_, i, at) in &shown {
        let chosen = current == Some(*i);
        let mut job = LayoutJob::default();
        // on the chosen row's accent fill, its lit letters take the dark
        // and keep only the underline
        let plain = if chosen { theme.bg } else { theme.text };
        for (k, ch) in options[*i].chars().enumerate() {
            let lit = at.contains(&k);
            let color = if lit && !chosen { theme.accent } else { plain };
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
