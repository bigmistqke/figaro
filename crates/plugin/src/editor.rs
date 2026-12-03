//! The plugin's window: a header with the presets, a one-octave keyboard
//! that is the scale, a strip of knobs in the order the sound passes
//! through them (Tuning, Vibrato, Tone, Dynamics, Output, Limit), and the
//! Harmony bar. The widgets, their look and the keyboard's Tab focus come
//! from `plugin-ui`; this file lays them out on Figaro's grid and draws
//! what is Figaro's own: the keyboard and the interval bar.

use crate::presets::{self, Group, Preset};
use crate::{FigaroParams, ModeParam, ScaleParam};
use figaro_dsp::Scale;
use nih_plug::prelude::*;
use nih_plug_egui::egui::{self, Align2, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use nih_plug_egui::{create_egui_editor, EguiState};
use plugin_ui::{
    button, design_clip, Stop, hairline, hover_outline, label_font, lit_fill, menu_label, mix, note_query, pixels, scaled, set,
    set_normalized, snap, spaced, tip, title, toggle, value_font, Fonts, Knob, Select, Stepper, Switch,
    Theme, Window, DOT_R,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Figaro's look: the kit's dark theme.
const THEME: Theme = Theme::DARK;
/// The keyboard's keys, which only Figaro has.
const WHITE_KEY: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x33);
const BLACK_KEY: Color32 = Color32::from_rgb(0x12, 0x13, 0x16);

/// The grid every size and position in the window follows (design units;
/// the window draws them at [`SCALE`]). See the comments on each for what
/// it is; nothing is placed by hand.
mod grid {
    use super::THEME;
    /// The gap between neighbours: window margin, column padding, title to
    /// dot, and (twice) between the parts of the Harmony bar.
    pub const G: f32 = THEME.gap;
    /// The tight gap, inside a group: a label and its menu, the header's
    /// preset box, Save and ···.
    pub const GT: f32 = THEME.tight;
    /// Every box, menu, switch and button.
    pub const H: f32 = THEME.control;
    /// A knob row: the knob, its value tucked under the open arc, its
    /// label; exactly its content.
    pub const R: f32 = THEME.knob_row();
    /// A knob's slot: the widest knob, value or label (HUMANIZE, -55.0 dB),
    /// plus G, plus GT between neighbours.
    pub const K: f32 = THEME.knob_slot;
    /// A column title's height.
    pub const TITLE: f32 = 14.0;
    /// A module dot's glow, the dot's edge for spacing.
    pub const GLOW: f32 = 8.0;
    /// The header: a control with G above and below.
    pub const HEADER: f32 = H + 2.0 * G;
    /// The keyboard: three controls high.
    pub const KEYS: f32 = 3.0 * H;
    /// The strip's columns: their names and how many slots wide.
    pub const COLUMNS: [(&str, usize); 6] = [("Tuning", 3), ("Vibrato", 2), ("Tone", 2), ("Dynamics", 2), ("Output", 1), ("Limit", 1)];

    pub const fn column_w(slots: usize) -> f32 {
        slots as f32 * K + 2.0 * G
    }
    pub const fn width() -> f32 {
        let mut w = 0.0;
        let mut i = 0;
        while i < COLUMNS.len() {
            w += column_w(COLUMNS[i].1);
            i += 1;
        }
        w
    }
    pub const SCALE_Y: f32 = HEADER + G;
    pub const KEYS_Y: f32 = SCALE_Y + H + G;
    pub const STRIP_Y: f32 = KEYS_Y + KEYS + G;
    pub const TITLE_Y: f32 = STRIP_Y + G;
    pub const ROW1: f32 = TITLE_Y + TITLE + G;
    pub const ROW2: f32 = ROW1 + R + 2.0 * G;
    pub const BAR_LINE: f32 = ROW2 + R + 2.0 * G;
    pub const BAR_Y: f32 = BAR_LINE + G;
    pub const HEIGHT: f32 = BAR_Y + H + G;
}
use grid::{G, GT, H};

/// The layout's size, in design units.
const WIDTH: f32 = grid::width();
const HEIGHT: f32 = grid::HEIGHT;

/// A column of the strip, placed.
#[derive(Clone, Copy)]
struct Column {
    left: f32,
    right: f32,
}

impl Column {
    /// The centre of slot `i`.
    fn slot(self, i: usize) -> f32 {
        self.left + G + grid::K * (i as f32 + 0.5)
    }
    fn width(self) -> f32 {
        self.right - self.left
    }
}

/// The strip's columns, left to right, from the window's left edge `x0`.
fn columns(x0: f32) -> [Column; 6] {
    let mut x = x0;
    grid::COLUMNS.map(|(_, slots)| {
        let c = Column { left: x, right: x + grid::column_w(slots) };
        x = c.right;
        c
    })
}
/// How big the window is drawn: design units to points. Every layer
/// (the window, its menus and dialogs) is scaled by this, input included.
const SCALE: f32 = 0.75;
const WINDOW: Window = Window { size: Vec2::new(WIDTH, HEIGHT), scale: SCALE };

pub fn default_state() -> Arc<EguiState> {
    let (w, h) = WINDOW.points();
    EguiState::from_size(w, h)
}

/// Sono, built in (SIL OFL, see assets/fonts/Sono-OFL.txt): the
/// proportional cut, light, for labels; the monospaced cut for values, so
/// numbers don't jump while a knob turns.
const FONTS: fn() -> Fonts = || Fonts {
    label: include_bytes!("../assets/fonts/SonoSans-Light.ttf"),
    value: include_bytes!("../assets/fonts/Sono-Regular.ttf"),
};

// ---- state -------------------------------------------------------------------------------------

/// What the window keeps while it is open.
struct State {
    dir: Option<PathBuf>,
    presets: Vec<Preset>,
    save: Option<SaveDialog>,
    message: Option<String>,
    /// the dialog closed: Tab's focus goes back to Save
    refocus_save: bool,
}

struct SaveDialog {
    name: String,
    groups: Vec<(Group, bool)>,
    /// the frame it opened in: its name field takes the keys from the next
    /// (the Enter that opened it isn't also the field's)
    opened: u64,
}

impl State {
    fn reload(&mut self) {
        self.presets = presets::all(self.dir.as_deref());
    }
}

pub fn create(params: Arc<FigaroParams>, sung: Arc<AtomicI32>, midi: Arc<AtomicU16>, voices: Arc<AtomicU16>) -> Option<Box<dyn Editor>> {
    let dir = presets::preset_dir();
    let state = State { presets: presets::all(dir.as_deref()), dir, save: None, message: None, refocus_save: false };
    create_egui_editor(
        params.editor_state.clone(),
        state,
        |ctx, _| plugin_ui::install(ctx, &THEME, FONTS()),
        move |ctx, setter, state| {
            // The sung note moves while the window is open: keep it fresh.
            ctx.request_repaint_after(Duration::from_millis(33));
            plugin_ui::begin_frame(ctx, &THEME, WINDOW);
            egui::CentralPanel::default().frame(egui::Frame::default().fill(THEME.bg)).show(ctx, |ui| {
                let origin = ui.max_rect().min;
                // the panel only knows the window's size in points: draw the
                // whole layout, in design units, under the scale
                let layout = Rect::from_min_size(origin, Vec2::new(WIDTH, HEIGHT));
                ui.set_clip_rect(layout);
                ui.painter().rect_filled(layout, 0.0, THEME.bg);
                header(ui, origin, &params, setter, state);
                let midi = midi.load(Ordering::Relaxed);
                scale_row(ui, origin + Vec2::new(G, grid::SCALE_Y), &params, setter, midi);
                keyboard(
                    ui,
                    Rect::from_min_size(origin + Vec2::new(G, grid::KEYS_Y), Vec2::new(WIDTH - 2.0 * G, grid::KEYS)),
                    &params,
                    setter,
                    sung.load(Ordering::Relaxed),
                    midi,
                    voices.load(Ordering::Relaxed),
                );
                strip(ui, origin, &params, setter);
                harmony_bar(ui, origin, &params, setter);
            });
            save_dialog(ctx, &params, state);
        },
    )
}

// ---- header and presets ------------------------------------------------------------------------

fn header(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter, state: &mut State) {
    let bar = Rect::from_min_size(o, Vec2::new(WIDTH, grid::HEADER));
    ui.painter().rect_filled(bar, 0.0, THEME.panel);
    ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0_f32, THEME.line));
    spaced(ui, "FIGARO", value_font(14.0), THEME.text, 2.0, Pos2::new(o.x + G, bar.center().y), Align2::LEFT_CENTER);

    let current_name = params.preset_name.read().map(|n| n.clone()).unwrap_or_default();
    let current = state.presets.iter().position(|p| p.name == current_name);
    let changed = current.is_some_and(|i| differs(&state.presets[i], params));

    // From the right, inside the margin and GT apart: ···, Save, then the
    // preset box with ◀ name ▶.
    let y = bar.center().y;
    let more = Rect::from_min_size(Pos2::new(o.x + WIDTH - G - 30.0, y - H / 2.0), Vec2::new(30.0, H));
    let save = Rect::from_min_size(Pos2::new(more.left() - GT - 72.0, y - H / 2.0), Vec2::new(72.0, H));
    let preset = Rect::from_min_size(Pos2::new(save.left() - GT - 220.0, y - H / 2.0), Vec2::new(220.0, H));

    // the preset box: ◀ name ▶, the arrows going round the list; under
    // the list, deleting your own preset and opening the folder
    let shown = match current {
        Some(i) => format!("{}{}", state.presets[i].name, if changed { " *" } else { "" }),
        None => "(none)".into(),
    };
    let names: Vec<&str> = state.presets.iter().map(|p| p.name.as_str()).collect();
    let mut delete = None;
    let own = current.filter(|&i| !state.presets[i].builtin);
    let picked = Select::new("preset", &names, current)
        .shown(&shown)
        .arrows(true)
        .extra(|ui| {
            if let Some(i) = own {
                let text = egui::RichText::new(format!("Delete \"{}\"", state.presets[i].name)).font(value_font(13.5));
                // rows like the presets', not boxed buttons
                if ui.selectable_label(false, text).clicked() {
                    delete = Some(i);
                }
            }
            if let Some(dir) = &state.dir {
                let text = egui::RichText::new("Open folder").font(value_font(13.5));
                if ui.selectable_label(false, text).on_hover_text(tip(ui, dir.display().to_string())).clicked() {
                    let _ = std::fs::create_dir_all(dir);
                    // the system's file manager
                    let opener = if cfg!(target_os = "windows") {
                        "explorer"
                    } else if cfg!(target_os = "macos") {
                        "open"
                    } else {
                        "xdg-open"
                    };
                    let _ = std::process::Command::new(opener).arg(dir).spawn();
                }
            }
        })
        .show(ui, preset);
    if let Some(i) = picked {
        load(&state.presets[i], params, setter);
        state.message = None;
    }
    if let (Some(i), Some(dir)) = (delete, state.dir.clone()) {
        let name = state.presets[i].name.clone();
        state.message = presets::delete_user(&dir, &name).err().map(|e| format!("Couldn't delete: {e}"));
        state.reload();
    }

    // Save…
    if state.refocus_save {
        state.refocus_save = false;
        plugin_ui::focus_on(ui.ctx(), ui.id().with("save"));
    }
    if button(ui, save, "Save", "save") {
        let base = current.map(|i| &state.presets[i]);
        let held = base.map(|p| p.groups()).unwrap_or_default();
        state.save = Some(SaveDialog {
            name: base.filter(|p| !p.builtin).map(|p| p.name.clone()).unwrap_or_default(),
            groups: Group::ALL
                .into_iter()
                .map(|g| (g, if held.is_empty() { g != Group::Key } else { held.contains(&g) }))
                .collect(),
            opened: ui.ctx().cumulative_pass_nr(),
        });
    }

    // ··· : the per-track engine settings no preset holds
    let more_clicked = button(ui, more, "", "more");
    for k in -1..=1 {
        ui.painter().circle_filled(more.center() + Vec2::new(k as f32 * 5.0, 0.0), 1.6, THEME.dim);
    }
    let more_id = ui.id().with("more-menu");
    if more_clicked {
        ui.memory_mut(|m| m.toggle_popup(more_id));
    }
    plugin_ui::popup(ui.ctx(), more_id, ui.id().with("more"), more, 0.0, false, |ui| {
        // Compact: label | control per row; what each does is on hover.
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            egui::Grid::new("more-grid").num_columns(2).spacing(Vec2::new(16.0, 9.0)).show(ui, |ui| {
                let hint = "How far ahead the pitch is read: sets the plugin's latency. In no preset. Type a number of ms and press Enter.";
                menu_label(ui, "Lookahead", hint);
                let (rect, _) = ui.allocate_exact_size(Vec2::new(MENU_CONTROL_W, 26.0), Sense::hover());
                Stepper::new(&params.lookahead).hint(hint).show(ui, rect, setter);
                ui.end_row();
            });
        });
    });

    if let Some(m) = &state.message {
        ui.painter().text(Pos2::new(o.x + 110.0, y), Align2::LEFT_CENTER, m, label_font(11.0), Color32::LIGHT_RED);
    }
}

/// Width of the controls in the ··· menu, which line up in one column.
const MENU_CONTROL_W: f32 = 168.0;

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

/// The Save dialog's content width.
const DIALOG_W: f32 = 330.0;

/// A small ? in a ring, saying `text` on hover.
fn help_icon(ui: &mut egui::Ui, text: &str) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(16.0, 26.0), Sense::hover());
    let color = if response.hovered() { THEME.ring() } else { THEME.dim };
    ui.painter().circle_stroke(rect.center(), 6.5, Stroke::new(1.0_f32, color));
    ui.painter().text(rect.center() + Vec2::new(0.0, 0.5), Align2::CENTER_CENTER, "?", label_font(10.0), color);
    response.on_hover_cursor(CursorIcon::Help).on_hover_text(tip(ui, text));
}

fn save_dialog(ctx: &egui::Context, params: &FigaroParams, state: &mut State) {
    let Some(dialog) = &mut state.save else { return };
    let mut close = false;
    let mut saved = None;
    let mut error = None;
    let id = egui::Id::new("save-preset");
    // its widgets have the keys (egui's own Tab focus), and Esc closes it
    plugin_ui::modal(ctx);
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.save = None;
        state.refocus_save = true;
        return;
    }
    scaled(ctx, egui::LayerId::new(egui::Order::Foreground, id));
    egui::Area::new(id).order(egui::Order::Foreground).pivot(Align2::CENTER_CENTER).fixed_pos(Pos2::new(WIDTH / 2.0, HEIGHT / 2.0)).constrain(false).show(
        ctx,
        |ui| {
            design_clip(ui);
            egui::Frame::window(ui.style()).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
            ui.set_width(DIALOG_W);
            // the window's type: what's typed, chosen and pressed at the
            // menus' size, labels as in the ··· menu
            {
                let style = ui.style_mut();
                style.text_styles.insert(egui::TextStyle::Body, value_font(13.5));
                style.text_styles.insert(egui::TextStyle::Button, value_font(13.5));
                style.spacing.icon_width = 16.0;
                style.spacing.icon_spacing = 8.0;
                style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
                style.visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);
            }
            let (head, _) = ui.allocate_exact_size(Vec2::new(DIALOG_W, 14.0), Sense::hover());
            title(ui, "Save preset", head.min);
            ui.add_space(G);
            ui.horizontal(|ui| {
                menu_label(ui, "Name", "What it's called in the preset list");
                ui.add_space(G);
                let name = ui.add(
                    egui::TextEdit::singleline(&mut dialog.name)
                        .font(value_font(13.5))
                        .margin(egui::Margin { left: 1, right: 8, top: 5, bottom: 5 })
                        .desired_width(f32::INFINITY),
                );
                // the name takes the keys as the dialog opens (a frame after
                // the click or key that opened it)
                if dialog.opened != 0 && ctx.cumulative_pass_nr() > dialog.opened {
                    dialog.opened = 0;
                    name.request_focus();
                }
            });
            ui.add_space(G);
            let what = "Loading it changes only these controls; the rest stay as they are.";
            ui.horizontal(|ui| {
                menu_label(ui, "Holds the controls of", what);
                help_icon(ui, what);
            });
            // the groups, three to a row
            egui::Grid::new("save-groups").num_columns(3).min_col_width(DIALOG_W / 3.0 - G).spacing(Vec2::new(G, G + GT)).show(ui, |ui| {
                for (k, (g, on)) in dialog.groups.iter_mut().enumerate() {
                    ui.checkbox(on, g.label());
                    if k % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
            let name = dialog.name.trim().to_string();
            let groups: Vec<Group> = dialog.groups.iter().filter(|(_, on)| *on).map(|(g, _)| *g).collect();
            if state.presets.iter().any(|p| !p.builtin && p.name.eq_ignore_ascii_case(&name)) {
                ui.add_space(GT);
                ui.label(egui::RichText::new(format!("Replaces your preset \"{name}\".")).color(THEME.accent));
            }
            ui.add_space(2.0 * G);
            // Cancel and Save at the right, as boxed as the header's Save
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = Vec2::new(72.0, H);
                if ui.add_enabled(!name.is_empty() && !groups.is_empty(), egui::Button::new("Save").min_size(size)).clicked() {
                    if state.presets.iter().any(|p| p.builtin && p.name.eq_ignore_ascii_case(&name)) {
                        error = Some(format!("\"{name}\" is a built-in preset: pick another name."));
                    } else if let Some(dir) = &state.dir {
                        match presets::save_user(dir, &Preset::capture(&name, params, &groups)) {
                            Ok(_) => saved = Some(name.clone()),
                            Err(e) => error = Some(format!("Couldn't save: {e}")),
                        }
                    } else {
                        error = Some("No folder for presets: HOME is not set.".into());
                    }
                }
                ui.add_space(GT - ui.spacing().item_spacing.x);
                if ui.add(egui::Button::new("Cancel").min_size(size)).clicked() {
                    close = true;
                }
            });
            if let Some(e) = &state.message {
                ui.colored_label(Color32::LIGHT_RED, e);
            }
            });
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
        state.refocus_save = true;
    }
}

// ---- scale: the key and scale menus, and the keyboard -------------------------------------------

const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const SCALE_NAMES: [&str; 8] =
    ["Chromatic", "Major", "Minor", "Harmonic Minor", "Major Pentatonic", "Minor Pentatonic", "Blues", "Custom"];

/// The notes on the keyboard now: the custom notes, or the named scale's.
fn shown_notes(params: &FigaroParams) -> u16 {
    match params.scale.value() {
        ScaleParam::Custom => Scale::Custom(params.custom_notes()).notes(params.key.value() as u8),
        named => Scale::from(named).notes(params.key.value() as u8),
    }
}

/// Switch to a custom scale holding `notes`.
fn set_custom(params: &FigaroParams, setter: &ParamSetter, notes: u16) {
    for (i, p) in params.notes().into_iter().enumerate() {
        let on = notes & (1 << i) != 0;
        if p.value() != on {
            setter.begin_set_parameter(p);
            setter.set_parameter(p, on);
            setter.end_set_parameter(p);
        }
    }
    if params.scale.value() != ScaleParam::Custom {
        setter.begin_set_parameter(&params.scale);
        setter.set_parameter(&params.scale, ScaleParam::Custom);
        setter.end_set_parameter(&params.scale);
    }
}

/// Scale, key and scale menus on the left; Mode on the right, its menu's
/// edge on the keyboard's. `midi`: non-zero while MIDI notes are the scale.
fn scale_row(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter, midi: u16) {
    // every label and menu G apart, all on the row's middle (GT is only
    // for the header's preset box, Save and ···)
    let middle = o.y + H / 2.0;
    let boxed = |x: f32, w: f32| Rect::from_min_size(Pos2::new(x, o.y), Vec2::new(w, H));
    let label = |ui: &egui::Ui, text: &str, x: f32, align: Align2| spaced(ui, text, label_font(11.0), THEME.accent, 1.6, Pos2::new(x, middle), align);
    let t = label(ui, "SCALE", o.x, Align2::LEFT_CENTER);
    // as wide as the widest note's name (F#, C#)
    let key_box = boxed(t.right() + G, Select::width_for(ui, &NOTE_NAMES));
    let key = params.key.value() as usize;
    // the Key menu finds notes as they're said: fs, gb
    if let Some(i) = Select::new("key-menu", &NOTE_NAMES, Some(key)).query(note_query).show(ui, key_box) {
        set_normalized(setter, &params.key, i as f32 / 11.0);
    }
    // as wide as the longest scale's name
    let scale_box = boxed(key_box.right() + G, Select::width_for(ui, &SCALE_NAMES));
    let scale = params.scale.value() as usize;
    if let Some(i) = Select::new("scale-menu", &SCALE_NAMES, Some(scale)).show(ui, scale_box) {
        if i == 7 {
            // Custom: start from the notes on the keyboard now
            set_custom(params, setter, shown_notes(params));
        } else {
            set_normalized(setter, &params.scale, i as f32 / 7.0);
        }
    }
    if midi != 0 {
        // MIDI notes are the scale now: say so beside the menus
        label(ui, "MIDI", scale_box.right() + G, Align2::LEFT_CENTER);
    }

    // Mode, at the right margin
    let right = o.x - G + WIDTH - G;
    let mode_box = boxed(right - 124.0, 124.0);
    let mode_title = label(ui, "MODE", mode_box.left() - G, Align2::RIGHT_CENTER);
    let mode = params.mode.value() as usize;
    const MODES: [&str; 2] = ["Grain", "Vocoder"];
    if let Some(i) = Select::new("mode-menu", &MODES, Some(mode)).show(ui, mode_box) {
        set_normalized(setter, &params.mode, i as f32);
    }

    // Quality, G before MODE, only while Vocoder is chosen: it does nothing in Grain
    if params.mode.value() == ModeParam::Vocoder {
        let quality_box = boxed(mode_title.left() - G - 104.0, 104.0);
        label(ui, "QUALITY", quality_box.left() - G, Align2::RIGHT_CENTER);
        let quality = params.detail.value() as usize;
        const QUALITIES: [&str; 3] = ["High", "Medium", "Low"];
        if let Some(i) = Select::new("quality-menu", &QUALITIES, Some(quality)).show(ui, quality_box) {
            set_normalized(setter, &params.detail, i as f32 / 2.0);
        }
    }
}

/// Diagonal stripes over a key whose bottom corners are rounded by `r`: a
/// harmony voice's key. The two corner squares are left out, so the
/// stripes stay inside the rounding.
fn stripes(p: &egui::Painter, rect: Rect, r: f32, color: Color32) {
    let stroke = Stroke::new(4.0_f32, color);
    let upper = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - r));
    let lower = Rect::from_min_max(Pos2::new(rect.left() + r, rect.bottom() - r), Pos2::new(rect.right() - r, rect.bottom()));
    for clip in [upper, lower] {
        let p = p.with_clip_rect(clip.intersect(p.clip_rect()));
        let mut d = -rect.height();
        while d < rect.width() + rect.height() {
            let from = Pos2::new(rect.left() + d, rect.bottom());
            p.line_segment([from, from + Vec2::new(rect.height(), -rect.height())], stroke);
            d += 10.0;
        }
    }
}

/// A key's outline down its sides and round its rounded bottom corners
/// (radius `r`), open at the top where the key meets the keyboard's edge.
fn open_outline(p: &egui::Painter, rect: Rect, r: f32, width: f32, color: Color32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let inset = width / 2.0;
    let (left, right, bottom) = (rect.left() + inset, rect.right() - inset, rect.bottom() - inset);
    // a pixel below the top, so the line's soft end doesn't show above the keyboard
    let top = rect.top() + 1.0;
    let mut points = vec![Pos2::new(left, top), Pos2::new(left, bottom - r)];
    let arc = |points: &mut Vec<Pos2>, centre: Pos2, from: f32| {
        for i in 0..=6 {
            let a = from - i as f32 / 6.0 * FRAC_PI_2;
            points.push(centre + r * Vec2::new(a.cos(), a.sin()));
        }
    };
    arc(&mut points, Pos2::new(left + r, bottom - r), PI);
    arc(&mut points, Pos2::new(right - r, bottom - r), FRAC_PI_2);
    points.push(Pos2::new(right, top));
    p.add(Shape::line(points, Stroke::new(width, color)));
}

/// One octave, C to B, that is the scale: keys in it are tinted and
/// outlined, the dot marks the root (the key), the brightest key is the
/// note the voice is tuned to now, and the harmony voices' keys (`voices`,
/// pitch classes) striped in that blue.
/// Click a key to add or remove it (the scale becomes Custom); shift-click
/// to make it the root. While MIDI notes are the scale (`midi`, pitch
/// classes, non-zero), it shows those and clicks do nothing.
fn keyboard(ui: &mut egui::Ui, area: Rect, params: &FigaroParams, setter: &ParamSetter, sung: i32, midi: u16, voices: u16) {
    let notes = if midi != 0 { midi } else { shown_notes(params) };
    let root = params.key.value() as usize;
    let gap = 3.0;
    let white_w = (area.width() - 6.0 * gap) / 7.0;
    const WHITES: [usize; 7] = [0, 2, 4, 5, 7, 9, 11];
    const BLACKS: [(usize, usize); 5] = [(1, 0), (3, 1), (6, 3), (8, 4), (10, 5)]; // note, white key it follows
    let white_rect = |w: usize| {
        Rect::from_min_size(Pos2::new(area.left() + w as f32 * (white_w + gap), area.top()), Vec2::new(white_w, area.height()))
    };
    let black_w = white_w * 0.58;
    let black_rect = |w: usize| {
        let boundary = white_rect(w).right() + gap / 2.0;
        Rect::from_min_size(Pos2::new(boundary - black_w / 2.0, area.top()), Vec2::new(black_w, area.height() * 0.58))
    };
    let sung_class = (sung >= 0).then(|| sung.rem_euclid(12) as usize);
    // With Harmony on, Blend moves level from the lead to the voices (as the
    // engine does: both full at 50 %, the lead silent at 100 %, the voices
    // at 0 %): the sung key's blue and the voices' stripes fade with them.
    let (lead, choir) = if params.harmony.value() {
        let b = params.blend.value().clamp(0.0, 1.0);
        ((2.0 * (1.0 - b)).min(1.0), (2.0 * b).min(1.0))
    } else {
        (1.0, 1.0)
    };

    // which key the pointer is on: black keys sit on top
    let sense = if midi != 0 { Sense::hover() } else { Sense::click() };
    let mut response = ui.interact(area, ui.id().with("keyboard"), sense);
    if midi == 0 {
        response = response.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hit = response.interact_pointer_pos().or(response.hover_pos()).and_then(|pos| {
        BLACKS
            .iter()
            .find(|(_, w)| black_rect(*w).contains(pos))
            .map(|(n, _)| *n)
            .or_else(|| WHITES.iter().enumerate().find(|(w, _)| white_rect(*w).contains(pos)).map(|(_, n)| *n))
    });
    // Each key is a Tab stop (while the keyboard is the scale): Enter or
    // Space on one does what a click does. A key reached with Tab shows
    // as one under the pointer.
    let mut focused = None;
    let mut pressed = None;
    if midi == 0 {
        let rects = WHITES.iter().enumerate().map(|(w, n)| (*n, white_rect(w))).chain(BLACKS.iter().map(|(n, w)| (*n, black_rect(*w))));
        for (n, rect) in rects {
            let stop = Stop::new(ui, ui.id().with(("key", n)), rect, hit == Some(n));
            if stop.focused {
                focused = Some(n);
            }
            if stop.pressed(ui) {
                pressed = Some(n);
            }
        }
    }
    let shown = focused.or(hit);
    let clicked = if response.clicked() { hit } else { pressed };
    if clicked.is_some() {
        if let Some(n) = clicked {
            if ui.input(|i| i.modifiers.shift) {
                set_normalized(setter, &params.key, n as f32 / 11.0);
                if notes & (1 << n) == 0 {
                    set_custom(params, setter, notes | (1 << n));
                }
            } else if notes & (1 << n) != 0 && n != root {
                set_custom(params, setter, notes & !(1 << n));
            } else {
                set_custom(params, setter, notes | (1 << n));
            }
        }
    }

    let draw = |ui: &egui::Ui, rect: Rect, n: usize, black: bool| {
        let on = notes & (1 << n) != 0;
        let sung = sung_class == Some(n);
        let voice = !sung && voices & (1 << n) != 0;
        let (base, k) = if black { (BLACK_KEY, 0.30) } else { (WHITE_KEY, 0.22) };
        // the key being sung: a brighter blue than the rest of the scale;
        // a harmony voice's: striped in that blue (below)
        // how blue a key at `level` is: the sung key's blue at full level,
        // fading to a scale key's tint (or the bare key's) at none
        let blue = |level: f32| {
            let floor = if on { k } else { 0.0 };
            mix(THEME.accent, base, floor + (0.62 - floor) * level)
        };
        let fill = if sung {
            blue(lead)
        } else if on {
            mix(THEME.accent, base, k)
        } else {
            base
        };
        let p = ui.painter();
        let corners = egui::CornerRadius { nw: 0, ne: 0, sw: 5, se: 5 };
        p.rect_filled(rect, corners, fill);
        // a harmony voice: stripes in the sung key's blue
        let voice_blue = blue(choir);
        if voice {
            stripes(p, rect, 5.0, voice_blue);
        }
        if black {
            p.rect_stroke(rect, corners, Stroke::new(1.0_f32, THEME.line), StrokeKind::Inside);
        }
        if shown == Some(n) && midi == 0 {
            // under the pointer or Tab: the outline turns lighter and
            // thicker, on a key in the scale or not
            open_outline(p, rect, 5.0, 2.0, THEME.ring());
        } else if on {
            open_outline(p, rect, 5.0, 1.0, THEME.accent);
        }
        if n == root {
            p.circle_filled(Pos2::new(rect.center().x, rect.top() + 12.0), 3.5, THEME.accent);
        }
        let rest = if on {
            THEME.accent
        } else if black {
            Color32::from_rgb(0x4a, 0x4e, 0x56)
        } else {
            Color32::from_rgb(0x5a, 0x5f, 0x68)
        };
        let label = if shown == Some(n) && midi == 0 {
            // under the pointer: white, as other hovered text
            Color32::WHITE
        } else if sung || voice {
            // brighter, by as much as the lead or the voices are heard
            mix(mix(THEME.accent, Color32::WHITE, 0.25), rest, if sung { lead } else { choir })
        } else {
            rest
        };
        if voice {
            // the name on a disc of the stripes' blue, so they don't run through it
            p.circle_filled(Pos2::new(rect.center().x, rect.bottom() - 17.0), 11.0, voice_blue);
        }
        p.text(Pos2::new(rect.center().x, rect.bottom() - 10.0), Align2::CENTER_BOTTOM, NOTE_NAMES[n], label_font(12.0), label);
    };
    for (w, n) in WHITES.iter().enumerate() {
        draw(ui, white_rect(w), *n, false);
    }
    for (n, w) in BLACKS {
        draw(ui, black_rect(w), n, true);
    }
}

// ---- the harmony bar ------------------------------------------------------------------------------

/// The Harmony bar along the bottom: its title and on/off dot, Scale |
/// MIDI, the steps of the scale that have a voice (from the scale) across
/// Vibrato and Tone, how many voices may sing under Dynamics' first knobs,
/// and Human, Blend and Width. Dimmed while off, like the Ceiling knob.
fn harmony_bar(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter) {
    let line = o.y + grid::BAR_LINE;
    ui.painter().line_segment([Pos2::new(o.x, line), Pos2::new(o.x + WIDTH, line)], Stroke::new(1.0_f32, THEME.line));
    let top = o.y + grid::BAR_Y;
    let mid = top + H / 2.0;
    let dim = !params.harmony.value();
    let [tuning, _, tone, _, output, limit] = columns(o.x);

    // its dot and HARMONY, a switch as the modules' titles are; the bar's
    // parts all 2·G apart as seen (from the dot's edge, not its glow):
    // dot, title, menu, interval bar
    let t = Switch::new(&params.harmony, "Harmony").hints("Harmony on", "Harmony off").show(ui, o.x, mid, Align2::LEFT_CENTER, DOT_R + 2.0 * G, setter);

    // the menu, 2·G after the title, to Tuning's right padding
    let source = Rect::from_min_max(Pos2::new(t.right() + 2.0 * G, top), Pos2::new(tuning.right - G, top + H));
    let from_midi = params.harmony_source.value() == crate::HarmonySourceParam::Midi;
    const SOURCES: [&str; 2] = ["Scale", "MIDI"];
    if let Some(i) = Select::new("harmony-source", &SOURCES, Some(from_midi as usize)).dim(dim).show(ui, source) {
        set_normalized(setter, &params.harmony_source, i as f32);
    }

    // the three small knobs, each centred in a cell as wide as the Limit
    // column: Width's is Limit, Blend's Output, Human's just left of Output
    let cell_w = limit.width();
    let cells = [output.left - cell_w, output.left, limit.left];
    let knobs: [(&FloatParam, &str); 3] = [(&params.voice_humanize, "Human"), (&params.blend, "Blend"), (&params.width, "Width")];
    let mut human_left = 0.0;
    for (i, ((param, label), cell)) in knobs.into_iter().zip(cells).enumerate() {
        let knob = Knob::new(param, label).small().dim(dim);
        let left = cell + cell_w / 2.0 - knob.width(ui) / 2.0;
        if i == 0 {
            human_left = left;
        }
        knob.show(ui, Pos2::new(left, mid), setter);
    }

    // G after the menu to Tone's right edge, the line between Tone and
    // Dynamics above: the interval bar (from the scale) or Latch (from MIDI)
    let from = source.right() + G;
    let to = tone.right;

    // how many voices may sing: G after the interval bar to G before
    // Human's arc as seen (its stroke reaches half its width past the arc)
    let arc_edge = human_left - THEME.small_knob_stroke / 2.0;
    let voices_box = Rect::from_min_max(Pos2::new(to + G, top), Pos2::new(arc_edge - G, top + H));
    voices(ui, voices_box, params, setter, dim);

    if from_midi {
        let latch = Rect::from_min_size(Pos2::new(from, top), Vec2::new(grid::K - 2.0 * GT, H));
        let hint = "Latch: the voices keep the last chord after you let go of the keys, until you play the next. Off: they stop on release.";
        toggle(ui, latch, "Latch", &params.harmony_latch, setter, dim, hint);
    } else {
        // the steps that sing; when the order can't be read this frame, as lit
        let sounding = params.sounding_steps().unwrap_or_else(|| params.lit_steps());
        interval_bar(ui, Rect::from_min_max(Pos2::new(from, top), Pos2::new(to, top + H)), params, setter, sounding, dim);
    }
}

/// The Voices box: ◀ n ▶, a menu of the numbers 1 to 8 whose arrows step
/// it. A digit picks a number at once (with the pointer on it, Tab on it
/// or its list open), and the arrow keys step it as through its list.
fn voices(ui: &mut egui::Ui, rect: Rect, params: &FigaroParams, setter: &ParamSetter, dim: bool) {
    const NUMBERS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];
    let param = &params.harmony_voices;
    let max = figaro_dsp::harmony::MAX_VOICES.min(NUMBERS.len());
    let n = param.value();
    let hint = "Voices: how many sing at once. Light more steps (or hold more notes) than this, and the ones taken up longest ago go quiet. Keys 1-8 choose, arrows step.";
    let picked = Select::new("harmony-voices", &NUMBERS[..max], Some(n as usize - 1)).arrows(false).numbers().dim(dim).hint(hint).show(ui, rect);
    if let Some(i) = picked {
        set(setter, param, i as i32 + 1);
    }
}

/// The steps that can have a voice, as one bar: an octave, 7th … 2nd below,
/// a thin line for the sung note, then a 2nd … octave above, the steps
/// sharing the width equally. The steps with a voice are lit; lit ones
/// past Voices (not in `sounding`) are lit dimmer: chosen, but muted.
fn interval_bar(ui: &mut egui::Ui, rect: Rect, params: &FigaroParams, setter: &ParamSetter, sounding: u16, dim: bool) {
    let fade = |c| THEME.fade(c, dim);
    // the sung note's line: two screen pixels of the accent, with two of
    // the bar's dark either side, so it still shows between two lit steps
    let px = 1.0 / pixels(ui);
    let stem_w = 6.0 * px;
    let steps = params.harmony_steps();
    let n = steps.len() / 2; // a side
    let cell = (rect.width() - stem_w) / steps.len() as f32;
    let p = ui.painter();
    p.rect_filled(rect, 4.0, fade(THEME.field));
    let mut x = rect.left();
    // the hovered step's outline, drawn over the bar's border
    let mut hovered = None;
    // the sung note's line, drawn over the steps: each step is put on
    // whole pixels on its own, and the one after the line could otherwise
    // cover a pixel of its edge
    let mut stem = Rect::NOTHING;
    for (i, step) in steps.into_iter().enumerate() {
        if i == n {
            stem = snap(ui, Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(stem_w, rect.height())));
            x += stem_w;
        }
        // each cell's edges on screen pixels, so outlines and dividers are
        // as sharp on both sides
        let r = snap(ui, Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + cell, rect.bottom())));
        let lit = step.value();
        let muted = lit && sounding & (1 << i) == 0;
        let below = i < n;
        let interval = if below { n - i } else { i - n + 1 } + 1; // 8 … 2 | 2 … 8
        let hint = match (interval, below) {
            (8, true) => "An octave below".to_string(),
            (8, false) => "An octave above".to_string(),
            (k, true) => format!("A {} below", ordinal(k)),
            (k, false) => format!("A {} above", ordinal(k)),
        };
        let hint = if muted { format!("{hint}: muted. More steps are lit than Voices lets sing, and this one was lit longest ago.") } else { hint };
        let id = ui.id().with(("step", i));
        let response = ui.interact(r, id, Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip(ui, hint));
        let stop = Stop::new(ui, id, r, response.hovered());
        // Tab's focus shows as the pointer's
        let over = response.hovered() || stop.focused;
        let first = i == 0;
        let last = i + 1 == steps.len();
        let corners = egui::CornerRadius {
            nw: if first { 4 } else { 0 },
            sw: if first { 4 } else { 0 },
            ne: if last { 4 } else { 0 },
            se: if last { 4 } else { 0 },
        };
        let painter = ui.painter();
        if muted && !over {
            painter.rect_filled(r, corners, fade(muted_fill()));
        } else if lit || over {
            painter.rect_filled(r, corners, lit_fill(ui, lit, over, dim));
        }
        if i != 0 && i != n {
            let w = hairline(ui);
            let line = Rect::from_min_max(Pos2::new(r.left(), r.top()), Pos2::new(r.left() + w, r.bottom()));
            painter.rect_filled(line, 0.0, fade(THEME.line));
        }
        let color = if muted && !over {
            fade(THEME.text)
        } else if lit {
            fade(THEME.bg)
        } else if over {
            Color32::WHITE
        } else {
            fade(THEME.dim)
        };
        painter.text(r.center(), Align2::CENTER_CENTER, interval.to_string(), value_font(12.5), color);
        if over && !lit {
            hovered = Some((r, corners));
        }
        if response.clicked() || stop.pressed(ui) {
            setter.begin_set_parameter(step);
            setter.set_parameter(step, !lit);
            setter.end_set_parameter(step);
        }
        x += cell;
    }
    ui.painter().rect_filled(stem, 0.0, fade(THEME.field));
    ui.painter().rect_filled(stem.shrink2(Vec2::new(2.0 * px, 0.0)), 0.0, fade(THEME.accent));
    ui.painter().rect_stroke(snap(ui, rect), 4.0, Stroke::new(hairline(ui), fade(THEME.line)), StrokeKind::Inside);
    if let Some((r, corners)) = hovered {
        hover_outline(ui, r, corners);
    }
}

/// A lit harmony step that is muted (past Voices): the accent, toned down
/// toward the bar's field.
fn muted_fill() -> Color32 {
    mix(THEME.accent, THEME.field, 0.4)
}

fn ordinal(n: usize) -> &'static str {
    match n {
        2 => "2nd",
        3 => "3rd",
        4 => "4th",
        5 => "5th",
        6 => "6th",
        7 => "7th",
        _ => "octave",
    }
}

// ---- the strip of knobs ------------------------------------------------------------------------

fn strip(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter) {
    let cols = columns(o.x);
    let (top, bottom) = (o.y + grid::STRIP_Y, o.y + grid::BAR_LINE);
    {
        let p = ui.painter();
        p.line_segment([Pos2::new(o.x, top), Pos2::new(o.x + WIDTH, top)], Stroke::new(1.0_f32, THEME.line));
        for c in &cols[..cols.len() - 1] {
            p.line_segment([Pos2::new(c.right, top), Pos2::new(c.right, bottom)], Stroke::new(1.0_f32, THEME.line));
        }
    }
    let (row1, row2) = (o.y + grid::ROW1, o.y + grid::ROW2);
    let title_at = |c: Column| Pos2::new(c.left + G, o.y + grid::TITLE_Y);
    // knobs sit in their column's slots, left to right
    let at = |c: Column, i: usize, row: f32| Pos2::new(c.slot(i), row);
    let [tuning, vibrato, tone, dynamics, output, limit] = cols;

    // Tab goes through the modules one by one, each in reading order
    plugin_ui::group(ui, |ui| {
        title(ui, "Tuning", title_at(tuning));
        knob(ui, setter, at(tuning, 0, row1), &params.amount, "Amount", false);
        knob(ui, setter, at(tuning, 1, row1), &params.retune_ms, "Retune", false);
        knob(ui, setter, at(tuning, 2, row1), &params.naturalness, "Natural", false);
        knob(ui, setter, at(tuning, 0, row2), &params.humanize, "Humanize", false);
        knob(ui, setter, at(tuning, 1, row2), &params.flex, "Flex", false);
    });
    plugin_ui::group(ui, |ui| {
        // Vibrato: an added vibrato (its dot, Rate, Depth, Onset) and how much
        // of the singer's own is kept
        Switch::new(&params.vibrato_on, "Vibrato").hints("Vibrato on: added on top of the tuned pitch", "Vibrato off").show(ui, vibrato.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, setter);
        let off = !params.vibrato_on.value();
        knob(ui, setter, at(vibrato, 0, row1), &params.vibrato_rate, "Rate", off);
        knob(ui, setter, at(vibrato, 1, row1), &params.vibrato_depth, "Depth", off);
        knob(ui, setter, at(vibrato, 0, row2), &params.vibrato_onset, "Onset", off);
        knob(ui, setter, at(vibrato, 1, row2), &params.vibrato, "Keep", false);
    });
    plugin_ui::group(ui, |ui| {
        Switch::new(&params.tone, "Tone").hints("Tone on", "Tone off: gate, smoothing and diction bypassed").show(ui, tone.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, setter);
        let off = !params.tone.value();
        knob(ui, setter, at(tone, 0, row1), &params.gate, "Gate", off);
        knob(ui, setter, at(tone, 1, row1), &params.smooth, "Smooth", off);
        knob(ui, setter, at(tone, 0, row2), &params.consonants, "Diction", off);
    });
    plugin_ui::group(ui, |ui| {
        Switch::new(&params.dynamics, "Dynamics").hints("Dynamics on", "Dynamics off: the compressor bypassed").show(ui, dynamics.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, setter);
        let off = !params.dynamics.value();
        knob(ui, setter, at(dynamics, 0, row1), &params.comp_threshold, "Thresh", off);
        knob(ui, setter, at(dynamics, 1, row1), &params.comp_ratio, "Ratio", off);
        knob(ui, setter, at(dynamics, 0, row2), &params.comp_attack, "Attack", off);
        knob(ui, setter, at(dynamics, 1, row2), &params.comp_release, "Release", off);
    });
    plugin_ui::group(ui, |ui| {
        title(ui, "Output", title_at(output));
        knob(ui, setter, at(output, 0, row1), &params.mix, "Mix", false);
        knob(ui, setter, at(output, 0, row2), &params.output_gain, "Gain", false);
    });
    plugin_ui::group(ui, |ui| {
        Switch::new(&params.limiter, "Limit").hints("Limit on: peaks never pass the ceiling", "Limit off").show(ui, limit.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, setter);
        let on = params.limiter.value();
        knob(ui, setter, at(limit, 0, row1), &params.ceiling, "Ceiling", !on);
    });
}

/// A knob in the strip, its top centre at `at`.
fn knob<P: Param>(ui: &mut egui::Ui, setter: &ParamSetter, at: Pos2, param: &P, label: &str, dim: bool) {
    Knob::new(param, label).dim(dim).show(ui, at, setter);
}
