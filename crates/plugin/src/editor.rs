//! The plugin's window: a preset bar on top, and every control below it in the
//! groups presets are made of.

use crate::presets::{self, Group, Preset, NOT_IN_PRESETS};
use crate::FigaroParams;
use nih_plug::prelude::*;
use nih_plug_egui::egui::{self, Color32, RichText};
use nih_plug_egui::{create_egui_editor, widgets::ParamSlider, EguiState};
use std::path::PathBuf;
use std::sync::Arc;

pub fn default_state() -> Arc<EguiState> {
    EguiState::from_size(620, 600)
}

/// What the window remembers while it is open.
struct State {
    dir: Option<PathBuf>,
    presets: Vec<Preset>,
    save: Option<SaveDialog>,
    /// Asked once before a user preset is deleted.
    confirm_delete: bool,
    message: Option<String>,
}

struct SaveDialog {
    name: String,
    groups: Vec<(Group, bool)>,
}

impl State {
    fn reload(&mut self) {
        self.presets = presets::all(self.dir.as_deref());
    }
}

pub fn create(params: Arc<FigaroParams>) -> Option<Box<dyn Editor>> {
    let dir = presets::preset_dir();
    let state = State { presets: presets::all(dir.as_deref()), dir, save: None, confirm_delete: false, message: None };
    create_egui_editor(params.editor_state.clone(), state, |_, _| {}, move |ctx, setter, state| {
        egui::CentralPanel::default().show(ctx, |ui| {
            preset_bar(ui, &params, setter, state);
            ui.separator();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for group in Group::ALL {
                    ui.add_space(6.0);
                    ui.label(RichText::new(group.label()).strong().size(15.0));
                    egui::Grid::new(group.label()).num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                        for id in group.ids() {
                            control(ui, &params, setter, id);
                            ui.end_row();
                        }
                    });
                }
                ui.add_space(6.0);
                ui.label(RichText::new("Engine").strong().size(15.0));
                egui::Grid::new("engine").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    for id in NOT_IN_PRESETS {
                        control(ui, &params, setter, id);
                        ui.end_row();
                    }
                });
                ui.label(
                    RichText::new(
                        "These are in no preset. Lookahead changes the plugin's latency; \
                         Vocoder Detail trades detail for processor time (Low is cheapest).",
                    )
                    .weak(),
                );
            });
        });
        save_dialog(ctx, &params, state);
    })
}

// ---- presets -----------------------------------------------------------------------------------

fn preset_bar(ui: &mut egui::Ui, params: &FigaroParams, setter: &ParamSetter, state: &mut State) {
    let current_name = params.preset_name.read().map(|n| n.clone()).unwrap_or_default();
    let current = state.presets.iter().position(|p| p.name == current_name);
    let changed = current.is_some_and(|i| differs(&state.presets[i], params));

    ui.horizontal(|ui| {
        ui.label(RichText::new("Preset").strong());
        let step = |by: isize| -> Option<usize> {
            let n = state.presets.len() as isize;
            (n > 0).then(|| match current {
                Some(i) => (i as isize + by).rem_euclid(n) as usize,
                None => if by > 0 { 0 } else { (n - 1) as usize },
            })
        };
        let mut pick = None;
        if ui.button("◀").clicked() {
            pick = step(-1);
        }
        let shown = match current {
            Some(i) => format!("{}{}", state.presets[i].name, if changed { " *" } else { "" }),
            None => "(none)".into(),
        };
        egui::ComboBox::from_id_salt("preset").width(200.0).selected_text(shown).show_ui(ui, |ui| {
            for (i, p) in state.presets.iter().enumerate() {
                let label = format!("{}   {}", p.name, groups_text(p));
                if ui.selectable_label(current == Some(i), label).clicked() {
                    pick = Some(i);
                }
            }
        });
        if ui.button("▶").clicked() {
            pick = step(1);
        }
        if let Some(i) = pick {
            load(&state.presets[i], params, setter);
            state.confirm_delete = false;
            state.message = None;
        }

        if ui.button("Save…").clicked() {
            let base = current.map(|i| &state.presets[i]);
            let name = base.filter(|p| !p.builtin).map(|p| p.name.clone()).unwrap_or_default();
            let held = base.map(|p| p.groups()).unwrap_or_default();
            state.save = Some(SaveDialog {
                name,
                groups: Group::ALL
                    .into_iter()
                    .map(|g| (g, if held.is_empty() { g != Group::Key } else { held.contains(&g) }))
                    .collect(),
            });
        }
        let user = current.filter(|&i| !state.presets[i].builtin);
        let delete = if state.confirm_delete { "Really delete?" } else { "Delete" };
        if ui.add_enabled(user.is_some(), egui::Button::new(delete)).clicked() {
            if !state.confirm_delete {
                state.confirm_delete = true;
            } else if let (Some(i), Some(dir)) = (user, state.dir.clone()) {
                let name = state.presets[i].name.clone();
                state.message = presets::delete_user(&dir, &name).err().map(|e| format!("Couldn't delete: {e}"));
                state.confirm_delete = false;
                state.reload();
            }
        }
        if let Some(dir) = &state.dir {
            if ui.button("Folder").on_hover_text(dir.display().to_string()).clicked() {
                let _ = std::fs::create_dir_all(dir);
                let _ = std::process::Command::new("open").arg(dir).spawn();
            }
        }
    });
    if let Some(i) = current {
        let held: Vec<&str> = state.presets[i].groups().into_iter().map(Group::label).collect();
        ui.label(RichText::new(format!("Holds: {}", held.join(", "))).weak());
    }
    if let Some(m) = &state.message {
        ui.colored_label(Color32::LIGHT_RED, m);
    }
}

fn groups_text(p: &Preset) -> String {
    p.groups().into_iter().map(Group::label).collect::<Vec<_>>().join(" · ")
}

/// Whether any control the preset holds has moved from the preset's value.
fn differs(p: &Preset, params: &FigaroParams) -> bool {
    p.changes(params).into_iter().any(|(ptr, n)| (unsafe { ptr.unmodulated_normalized_value() } - n).abs() > 1e-4)
}

fn load(p: &Preset, params: &FigaroParams, setter: &ParamSetter) {
    let ctx = setter.raw_context;
    for (ptr, normalized) in p.changes(params) {
        unsafe {
            ctx.raw_begin_set_parameter(ptr);
            ctx.raw_set_parameter_normalized(ptr, normalized);
            ctx.raw_end_set_parameter(ptr);
        }
    }
    if let Ok(mut name) = params.preset_name.write() {
        *name = p.name.clone();
    }
}

fn save_dialog(ctx: &egui::Context, params: &FigaroParams, state: &mut State) {
    let Some(dialog) = &mut state.save else { return };
    let mut close = false;
    let mut saved = None;
    let mut error = None;
    egui::Window::new("Save preset").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(
        ctx,
        |ui| {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut dialog.name).request_focus();
            });
            ui.add_space(4.0);
            ui.label("Holds the controls of:");
            for (g, on) in dialog.groups.iter_mut() {
                ui.checkbox(on, format!("{}  ({})", g.label(), g.ids().len()));
            }
            ui.label(RichText::new("Loading it changes only these; the rest stay as they are.").weak());
            let name = dialog.name.trim().to_string();
            let groups: Vec<Group> = dialog.groups.iter().filter(|(_, on)| *on).map(|(g, _)| *g).collect();
            let replaces = state.presets.iter().any(|p| !p.builtin && p.name.eq_ignore_ascii_case(&name));
            if replaces {
                ui.label(RichText::new(format!("Replaces your preset \"{name}\".")).color(Color32::YELLOW));
            }
            ui.horizontal(|ui| {
                let ok = !name.is_empty() && !groups.is_empty();
                if ui.add_enabled(ok, egui::Button::new("Save")).clicked() {
                    if state.presets.iter().any(|p| p.builtin && p.name.eq_ignore_ascii_case(&name)) {
                        error = Some(format!("\"{name}\" is a built-in preset: pick another name."));
                    } else if let Some(dir) = &state.dir {
                        let preset = Preset::capture(&name, params, &groups);
                        match presets::save_user(dir, &preset) {
                            Ok(_) => saved = Some(name.clone()),
                            Err(e) => error = Some(format!("Couldn't save: {e}")),
                        }
                    } else {
                        error = Some("No folder for presets: HOME is not set.".into());
                    }
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            if let Some(e) = &state.message {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
        },
    );
    if let Some(e) = error {
        state.message = Some(e);
    }
    if let Some(name) = saved {
        if let Ok(mut current) = params.preset_name.write() {
            *current = name;
        }
        state.reload();
        state.message = None;
        close = true;
    }
    if close {
        state.save = None;
    }
}

// ---- controls ----------------------------------------------------------------------------------

/// A row: the control's name, then a widget that fits it (a menu for a
/// choice, a checkbox for on/off, a slider for the rest).
fn control(ui: &mut egui::Ui, p: &FigaroParams, setter: &ParamSetter, id: &str) {
    match id {
        "mode" => choice(ui, &p.mode, setter),
        "key" => choice(ui, &p.key, setter),
        "scale" => choice(ui, &p.scale, setter),
        "retune" => slider(ui, &p.retune_ms, setter),
        "amount" => slider(ui, &p.amount, setter),
        "natural" => slider(ui, &p.naturalness, setter),
        "humanize" => slider(ui, &p.humanize, setter),
        "flex" => slider(ui, &p.flex, setter),
        "vibrato" => slider(ui, &p.vibrato, setter),
        "mix" => slider(ui, &p.mix, setter),
        "gate" => slider(ui, &p.gate, setter),
        "smooth" => slider(ui, &p.smooth, setter),
        "consonants" => slider(ui, &p.consonants, setter),
        "comp_thresh" => slider(ui, &p.comp_threshold, setter),
        "comp_ratio" => slider(ui, &p.comp_ratio, setter),
        "comp_attack" => slider(ui, &p.comp_attack, setter),
        "comp_release" => slider(ui, &p.comp_release, setter),
        "comp_makeup" => slider(ui, &p.comp_makeup, setter),
        "out" => slider(ui, &p.output_gain, setter),
        "limit" => toggle(ui, &p.limiter, setter),
        "ceiling" => slider(ui, &p.ceiling, setter),
        "lookahead" => slider(ui, &p.lookahead, setter),
        "detail" => choice(ui, &p.detail, setter),
        note if note.starts_with("note_") => {
            const IDS: [&str; 12] =
                ["note_c", "note_cs", "note_d", "note_ds", "note_e", "note_f", "note_fs", "note_g", "note_gs", "note_a", "note_as", "note_b"];
            match IDS.iter().position(|i| *i == note) {
                Some(i) => toggle(ui, p.notes()[i], setter),
                None => {
                    ui.label(note);
                    ui.label("?");
                }
            }
        }
        other => {
            ui.label(other);
            ui.label("?");
        }
    }
}

fn slider<P: Param>(ui: &mut egui::Ui, param: &P, setter: &ParamSetter) {
    ui.label(param.name());
    ui.add(ParamSlider::for_param(param, setter).with_width(260.0));
}

fn choice<P: Param>(ui: &mut egui::Ui, param: &P, setter: &ParamSetter) {
    ui.label(param.name());
    let steps = param.step_count().unwrap_or(1).max(1);
    let now = param.unmodulated_normalized_value();
    egui::ComboBox::from_id_salt(param.name()).width(160.0).selected_text(param.normalized_value_to_string(now, false)).show_ui(
        ui,
        |ui| {
            for i in 0..=steps {
                let n = i as f32 / steps as f32;
                let on = (n - now).abs() < 0.5 / steps as f32;
                if ui.selectable_label(on, param.normalized_value_to_string(n, false)).clicked() {
                    setter.begin_set_parameter(param);
                    setter.set_parameter_normalized(param, n);
                    setter.end_set_parameter(param);
                }
            }
        },
    );
}

fn toggle(ui: &mut egui::Ui, param: &BoolParam, setter: &ParamSetter) {
    ui.label(param.name());
    let mut on = param.value();
    let text = if on { "On" } else { "Off" };
    if ui.checkbox(&mut on, text).changed() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, on);
        setter.end_set_parameter(param);
    }
}
