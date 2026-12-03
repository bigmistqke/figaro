//! Typing a parameter's value.

use crate::look::{mix, value_font, Theme};
use crate::paint::{text_size, tip};
use crate::set_normalized;
use nih_plug::prelude::{Param, ParamSetter};
use nih_plug_egui::egui::{self, Align2, CursorIcon, Pos2, Rect, Sense, Shape, Vec2};

/// A parameter's value, typed into `rect` (where the value is shown):
/// a click on it starts the typing, or `start` does, from the keys (`""`
/// with the value selected, or else that text, the caret after it). Esc
/// leaves the value as it was; Enter, Tab or a click elsewhere sets it. Its unit stays after the
/// number, the pair placed as the value is (`align`). Returns whether the
/// value is being typed (the caller then doesn't draw it).
pub fn value_field<P: Param>(ui: &mut egui::Ui, rect: Rect, id: egui::Id, param: &P, setter: &ParamSetter, align: egui::Align, start: Option<String>) -> bool {
    let edit_id = id.with("typing");
    let typed: Option<String> = ui.memory(|m| m.data.get_temp(edit_id));
    let mut text = match typed {
        Some(text) => text,
        None => {
            let response = ui
                .interact(rect, id.with("value"), Sense::click())
                .on_hover_cursor(CursorIcon::Text)
                .on_hover_text(tip(ui, "Click to type a value"));
            let by_key = start.is_some() && !response.clicked();
            let start = if response.clicked() { Some(String::new()) } else { start };
            let Some(start) = start else {
                return false;
            };
            if by_key {
                // The field has the keys from this frame on: the key that
                // started it (a digit, now in `start`, or Enter) mustn't
                // also reach it, or the digit is typed twice.
                ui.input_mut(|i| {
                    i.events.retain(|e| {
                        !matches!(e, egui::Event::Text(_) | egui::Event::Key { key: egui::Key::Enter | egui::Key::Space, .. })
                    })
                });
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
            let mut state = egui::text_edit::TextEditState::default();
            let text = if start.is_empty() {
                // the value, all of it selected, so typing replaces it
                let text = param.normalized_value_to_string(param.unmodulated_normalized_value(), false);
                let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
                state.cursor.set_char_range(Some(all));
                text
            } else {
                // the key that started it, the caret after it
                state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(start.chars().count()))));
                start
            };
            state.store(ui.ctx(), edit_id);
            text
        }
    };
    // The number, then the unit after it, the pair placed as the value is
    // (centred under a big knob), so the unit stays where it was. The
    // field is laid out first, with this frame's keys in it, and the unit
    // drawn where its text ends.
    let theme = Theme::of(ui.ctx());
    let font = value_font(13.0);
    let unit = param.unit();
    let unit_w = text_size(ui, unit, font.clone()).x;
    // centred text, the field moved left by half the unit: text and unit
    // together are then centred on the value's place
    let field = match align {
        egui::Align::Center => rect.translate(Vec2::new(-unit_w / 2.0, 0.0)),
        _ => rect,
    };
    // its background, filled in once the text's extent is known (below)
    let background = ui.painter().add(Shape::Noop);
    // the selection a deeper blue, under the light text, so it stays
    // readable (the menus' solid accent would wash the text out)
    let output = ui
        .scope_builder(egui::UiBuilder::new().max_rect(field), |ui| {
            ui.visuals_mut().selection.bg_fill = mix(theme.accent, theme.field, 0.4);
            egui::TextEdit::singleline(&mut text)
                .id(edit_id)
                .font(font.clone())
                .text_color(theme.text)
                .frame(false)
                .horizontal_align(align)
                .desired_width(field.width() - 8.0)
                .margin(egui::Margin::symmetric(4, 1))
                .show(ui)
        })
        .inner;
    let text_end = output.galley_pos.x + output.galley.rect.width();
    // a unit with a space before it (" ms") keeps the caret in that space;
    // one without ("%") goes after the caret
    let unit_x = if unit.starts_with(' ') { text_end } else { text_end + 3.0 };
    // on the typed text's line, its top where the field put the text
    ui.painter().text(Pos2::new(unit_x, output.galley_pos.y), Align2::LEFT_TOP, unit, font.clone(), theme.dim);
    // behind the number and unit only, a margin either side
    let behind = Rect::from_min_max(Pos2::new(output.galley_pos.x - 4.0, rect.top()), Pos2::new(unit_x + unit_w + 4.0, rect.bottom()));
    ui.painter().set(background, Shape::rect_filled(behind, 2.0, ui.visuals().extreme_bg_color));
    let response = output.response;
    if response.lost_focus() {
        // Esc leaves it as it was; Enter, Tab or a click elsewhere keeps
        // what's typed
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            // as shown, or plain numbers: units and "%" are optional
            let plain = text.trim().to_lowercase().replace("db", "").replace("ms", "").replace('%', "");
            let normalized = param.string_to_normalized_value(text.trim()).or_else(|| param.string_to_normalized_value(plain.trim()));
            if let Some(n) = normalized {
                set_normalized(setter, param, n);
            }
        }
        ui.memory_mut(|m| m.data.remove::<String>(edit_id));
    } else {
        ui.memory_mut(|m| m.data.insert_temp(edit_id, text));
    }
    true
}

