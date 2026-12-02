//! The plugin's window, drawn by hand rather than from egui's stock widgets
//! so it looks like the design: a header with the presets, a one-octave
//! keyboard that is the scale, and a strip of knobs in the order the sound
//! passes through them (Tuning, Tone, Dynamics, Output, Limiter).
//!
//! Every change goes through the host (begin, set, end), so it is recorded,
//! undoable and automatable like any edit made in the host.

use crate::presets::{self, Group, Preset};
use crate::{FigaroParams, ModeParam, ScaleParam};
use figaro_dsp::{Scale, MAX_LOOKAHEAD_MS};
use nih_plug::prelude::*;
use nih_plug_egui::egui::{
    self, text::LayoutJob, Align2, Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Pos2, Rect,
    Sense, Shape, Stroke, StrokeKind, TextFormat, Vec2,
};
use nih_plug_egui::{create_egui_editor, EguiState};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU16, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The layout's size, in design units: everything is placed in these.
const WIDTH: f32 = 852.0;
const HEIGHT: f32 = 528.0;
/// The Harmony bar along the bottom of the window.
const BAR_H: f32 = 56.0;
/// How big the window is drawn: design units to points. Every layer
/// (the window, its menus and dialogs) is scaled by this, input included.
const SCALE: f32 = 0.75;

pub fn default_state() -> Arc<EguiState> {
    EguiState::from_size((WIDTH * SCALE).round() as u32, (HEIGHT * SCALE).round() as u32)
}

fn scaled(ctx: &egui::Context, layer: egui::LayerId) {
    ctx.set_transform_layer(layer, egui::emath::TSTransform::from_scaling(SCALE));
}

/// A popup under `anchor`, at the window's scale (egui's own popups don't
/// follow a scaled layer). It closes on a click outside it, or, with
/// `close_on_click`, on any click. Open it with `toggle_popup(id)`.
fn popup(
    ctx: &egui::Context,
    id: egui::Id,
    anchor: Rect,
    min_width: f32,
    close_on_click: bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    if !ctx.memory(|m| m.is_popup_open(id)) {
        return;
    }
    scaled(ctx, egui::LayerId::new(egui::Order::Foreground, id));
    // under the anchor: from its left edge on the window's left half, from
    // its right edge on the right half, so it opens towards the middle
    let right = anchor.center().x > WIDTH / 2.0;
    // in the lower half (the Harmony bar's menu), above the anchor, so the
    // window's bottom edge doesn't cut it off
    let up = anchor.center().y > HEIGHT / 2.0;
    let (pivot, at) = match (right, up) {
        (false, false) => (Align2::LEFT_TOP, anchor.left_bottom() + Vec2::new(0.0, 4.0)),
        (true, false) => (Align2::RIGHT_TOP, anchor.right_bottom() + Vec2::new(0.0, 4.0)),
        (false, true) => (Align2::LEFT_BOTTOM, anchor.left_top() - Vec2::new(0.0, 4.0)),
        (true, true) => (Align2::RIGHT_BOTTOM, anchor.right_top() - Vec2::new(0.0, 4.0)),
    };
    let shown = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(at)
        .constrain(false)
        .show(ctx, |ui| {
            design_clip(ui);
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                // `min_width` is the whole menu's, frame included: as wide
                // as the box it drops from, not wider by the padding
                let m = ui.style().spacing.menu_margin;
                ui.set_min_width((min_width - (m.left + m.right) as f32 - 2.0).max(0.0));
                // rows as wide as the popup: the whole row is the target,
                // and its highlight spans it
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), add);
            });
        });
    // where a click landed, in design units
    let click = ctx.input(|i| if i.pointer.any_click() { i.pointer.interact_pos() } else { None });
    if let Some(global) = click {
        let local = Pos2::new(global.x / SCALE, global.y / SCALE);
        let on_anchor = anchor.contains(local); // the anchor's own click toggles it
        if !on_anchor && (close_on_click || !shown.response.rect.contains(local)) {
            ctx.memory_mut(|m| m.close_popup());
        }
    }
}

/// An area's clip rect starts as the window in points, which is smaller
/// than the scaled layout in design units: without this, anything drawn
/// past the window's width in points (the right side) is cut away.
fn design_clip(ui: &mut egui::Ui) {
    ui.set_clip_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(WIDTH, HEIGHT)));
}

// ---- look --------------------------------------------------------------------------------------

mod theme {
    use super::Color32;
    pub const BG: Color32 = Color32::from_rgb(0x17, 0x18, 0x1b);
    pub const PANEL: Color32 = Color32::from_rgb(0x1f, 0x21, 0x25);
    pub const FIELD: Color32 = Color32::from_rgb(0x12, 0x13, 0x16);
    pub const LINE: Color32 = Color32::from_rgb(0x2c, 0x2f, 0x35);
    pub const TEXT: Color32 = Color32::from_rgb(0xd9, 0xdc, 0xe1);
    pub const DIM: Color32 = Color32::from_rgb(0x7d, 0x82, 0x8c);
    pub const ACCENT: Color32 = Color32::from_rgb(0x7c, 0xc4, 0xff);
    pub const KNOB_FACE: Color32 = Color32::from_rgb(0x25, 0x28, 0x2d);
    pub const WHITE_KEY: Color32 = Color32::from_rgb(0x2a, 0x2d, 0x33);
    pub const BLACK_KEY: Color32 = Color32::from_rgb(0x12, 0x13, 0x16);
}

/// Sono, built in (SIL OFL, see assets/fonts/Sono-OFL.txt): the
/// proportional cut, light, for labels; the monospaced cut for values, so
/// numbers don't jump while a knob turns.
fn label_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("label".into()))
}
fn value_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("value".into()))
}

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "label".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/fonts/SonoSans-Light.ttf"))),
    );
    fonts.font_data.insert(
        "value".into(),
        Arc::new(FontData::from_static(include_bytes!("../assets/fonts/Sono-Regular.ttf"))),
    );
    fonts.families.insert(FontFamily::Name("label".into()), vec!["label".into()]);
    fonts.families.insert(FontFamily::Name("value".into()), vec!["value".into()]);
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "label".into());
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "value".into());
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = theme::BG;
    v.window_fill = theme::PANEL;
    v.extreme_bg_color = theme::FIELD;
    v.selection.bg_fill = theme::ACCENT;
    v.selection.stroke = Stroke::new(1.0_f32, theme::BG);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme::LINE);
    v.widgets.inactive.weak_bg_fill = theme::FIELD;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, theme::LINE);
    v.widgets.hovered.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, hover_color());
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    v.widgets.active.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, hover_color());
    v.widgets.active.corner_radius = egui::CornerRadius::same(4);
    v.window_stroke = Stroke::new(1.0_f32, theme::LINE);
    ctx.set_style(style);
}

/// Hover on anything clickable but a knob or a key: a 1-unit outline in
/// white with a touch of the accent (the keys' is 2 units).
fn hover_outline(ui: &egui::Ui, rect: Rect, corners: impl Into<egui::CornerRadius>) {
    ui.painter().rect_stroke(rect, corners, Stroke::new(1.0_f32, hover_color()), StrokeKind::Inside);
}

fn hover_color() -> Color32 {
    mix(theme::ACCENT, Color32::WHITE, 0.25)
}

/// Tooltips of our own, centred under the control they explain and kept
/// inside the window (egui's sit at the pointer, unscaled).
trait Hint {
    /// Shows `text` under this control once the pointer has rested on it.
    fn hint(self, text: impl Into<String>) -> Self;
}

impl Hint for egui::Response {
    fn hint(self, text: impl Into<String>) -> Self {
        let resting = self.ctx.input(|i| i.pointer.time_since_last_movement() > 0.45);
        if self.hovered() && !self.dragged() && resting {
            show_hint(&self.ctx, self.rect, text.into());
        }
        self
    }
}

fn show_hint(ctx: &egui::Context, anchor: Rect, text: String) {
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("figaro-hint"));
    scaled(ctx, layer);
    let galley = ctx.fonts(|f| f.layout(text, label_font(13.5), theme::TEXT, 280.0));
    let pad = Vec2::new(10.0, 7.0);
    let size = galley.size() + 2.0 * pad;
    // centred under the control; above it if it would run off the bottom;
    // pushed in from the window's sides
    let mut top = anchor.bottom() + 6.0;
    if top + size.y > HEIGHT - 4.0 {
        top = anchor.top() - 6.0 - size.y;
    }
    let left = (anchor.center().x - size.x / 2.0).clamp(6.0, WIDTH - 6.0 - size.x);
    let rect = Rect::from_min_size(Pos2::new(left, top), size);
    let p = ctx.layer_painter(layer);
    p.rect_filled(rect, 4.0, theme::PANEL);
    p.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, theme::LINE), StrokeKind::Inside);
    p.galley(rect.min + pad, galley, theme::TEXT);
}

/// `a` mixed into `b` by `t` (0 = all `b`), opaque.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// Text with letter spacing (egui's painter text has none), placed by `align`.
fn spaced(ui: &egui::Ui, text: &str, font: FontId, color: Color32, spacing: f32, pos: Pos2, align: Align2) -> Rect {
    let mut job = LayoutJob::default();
    job.append(text, 0.0, TextFormat { font_id: font, color, extra_letter_spacing: spacing, ..Default::default() });
    let galley = ui.fonts(|f| f.layout_job(job));
    let rect = align.anchor_size(pos, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect
}

fn title(ui: &egui::Ui, text: &str, pos: Pos2) -> Rect {
    spaced(ui, &text.to_uppercase(), label_font(11.0), theme::ACCENT, 1.6, pos, Align2::LEFT_TOP)
}

/// How wide `title` draws `text`.
fn title_width(ui: &egui::Ui, text: &str) -> f32 {
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: label_font(11.0), extra_letter_spacing: 1.6, ..Default::default() };
    job.append(&text.to_uppercase(), 0.0, format);
    ui.fonts(|f| f.layout_job(job)).size().x
}

// ---- state -------------------------------------------------------------------------------------

/// What the window keeps while it is open.
struct State {
    dir: Option<PathBuf>,
    presets: Vec<Preset>,
    save: Option<SaveDialog>,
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

pub fn create(params: Arc<FigaroParams>, sung: Arc<AtomicI32>, midi: Arc<AtomicU16>, voices: Arc<AtomicU16>) -> Option<Box<dyn Editor>> {
    let dir = presets::preset_dir();
    let state = State { presets: presets::all(dir.as_deref()), dir, save: None, message: None };
    create_egui_editor(
        params.editor_state.clone(),
        state,
        |ctx, _| install_fonts(ctx),
        move |ctx, setter, state| {
            // The sung note moves while the window is open: keep it fresh.
            ctx.request_repaint_after(Duration::from_millis(33));
            scaled(ctx, egui::LayerId::background());
            egui::CentralPanel::default().frame(egui::Frame::default().fill(theme::BG)).show(ctx, |ui| {
                let origin = ui.max_rect().min;
                // the panel only knows the window's size in points: draw the
                // whole layout, in design units, under the scale
                let layout = Rect::from_min_size(origin, Vec2::new(WIDTH, HEIGHT));
                ui.set_clip_rect(layout);
                ui.painter().rect_filled(layout, 0.0, theme::BG);
                header(ui, origin, &params, setter, state);
                let midi = midi.load(Ordering::Relaxed);
                scale_row(ui, origin + Vec2::new(16.0, 60.0), &params, setter, midi);
                keyboard(
                    ui,
                    Rect::from_min_size(origin + Vec2::new(16.0, 98.0), Vec2::new(WIDTH - 32.0, 100.0)),
                    &params,
                    setter,
                    sung.load(Ordering::Relaxed),
                    midi,
                    voices.load(Ordering::Relaxed),
                );
                strip(ui, origin + Vec2::new(0.0, 214.0), &params, setter);
                harmony_bar(ui, origin + Vec2::new(0.0, HEIGHT - BAR_H), &params, setter);
            });
            save_dialog(ctx, &params, state);
        },
    )
}

// ---- header and presets ------------------------------------------------------------------------

fn header(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter, state: &mut State) {
    let bar = Rect::from_min_size(o, Vec2::new(WIDTH, 48.0));
    ui.painter().rect_filled(bar, 0.0, theme::PANEL);
    ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0_f32, theme::LINE));
    spaced(ui, "FIGARO", value_font(14.0), theme::TEXT, 2.0, Pos2::new(o.x + 18.0, bar.center().y), Align2::LEFT_CENTER);

    let current_name = params.preset_name.read().map(|n| n.clone()).unwrap_or_default();
    let current = state.presets.iter().position(|p| p.name == current_name);
    let changed = current.is_some_and(|i| differs(&state.presets[i], params));

    // From the right: ···, Save…, then the preset box with ◀ name ▶.
    let y = bar.center().y;
    let more = Rect::from_center_size(Pos2::new(o.x + WIDTH - 34.0, y), Vec2::new(30.0, 28.0));
    let save = Rect::from_min_max(Pos2::new(more.left() - 80.0, y - 14.0), Pos2::new(more.left() - 8.0, y + 14.0));
    let preset = Rect::from_min_max(Pos2::new(save.left() - 228.0, y - 14.0), Pos2::new(save.left() - 8.0, y + 14.0));

    // the preset box
    let p = ui.painter();
    p.rect_filled(preset, 4.0, theme::FIELD);
    p.rect_stroke(preset, 4.0, Stroke::new(1.0_f32, theme::LINE), StrokeKind::Inside);
    let prev = Rect::from_min_size(preset.min, Vec2::new(28.0, preset.height()));
    let next = Rect::from_min_size(Pos2::new(preset.right() - 28.0, preset.top()), Vec2::new(28.0, preset.height()));
    let name = Rect::from_min_max(Pos2::new(prev.right(), preset.top()), Pos2::new(next.left(), preset.bottom()));
    triangle(ui, prev.center(), 4.5, Dir::Left, theme::DIM);
    triangle(ui, next.center(), 4.5, Dir::Right, theme::DIM);
    let shown = match current {
        Some(i) => format!("{}{}", state.presets[i].name, if changed { " *" } else { "" }),
        None => "(none)".into(),
    };
    ui.painter().text(name.center(), Align2::CENTER_CENTER, shown, value_font(13.5), theme::TEXT);

    let mut pick = None;
    let step = |by: isize| -> Option<usize> {
        let n = state.presets.len() as isize;
        (n > 0).then(|| match current {
            Some(i) => (i as isize + by).rem_euclid(n) as usize,
            None => if by > 0 { 0 } else { (n - 1) as usize },
        })
    };
    let prev_response = ui.interact(prev, ui.id().with("prev"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if prev_response.clicked() {
        pick = step(-1);
    }
    let next_response = ui.interact(next, ui.id().with("next"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if next_response.clicked() {
        pick = step(1);
    }

    // the list, under the name
    let name_response = ui.interact(name, ui.id().with("preset-name"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    for (response, rect, corners) in [
        (&prev_response, prev, egui::CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }),
        (&name_response, name, egui::CornerRadius::ZERO),
        (&next_response, next, egui::CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }),
    ] {
        if response.hovered() {
            hover_outline(ui, rect, corners);
        }
    }
    let list_id = ui.id().with("preset-list");
    if name_response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(list_id));
    }
    let mut delete = None;
    popup(ui.ctx(), list_id, preset, preset.width(), true, |ui| {
        for (i, p) in state.presets.iter().enumerate() {
            let text = egui::RichText::new(&p.name).font(value_font(14.0));
            if ui.selectable_label(current == Some(i), text).clicked() {
                pick = Some(i);
            }
        }
        ui.separator();
        if let Some(i) = current.filter(|&i| !state.presets[i].builtin) {
            let text = egui::RichText::new(format!("Delete \"{}\"", state.presets[i].name)).font(value_font(13.5));
            // rows like the presets', not boxed buttons
            if ui.selectable_label(false, text).clicked() {
                delete = Some(i);
            }
        }
        if let Some(dir) = &state.dir {
            let text = egui::RichText::new("Open folder").font(value_font(13.5));
            if ui.selectable_label(false, text).hint(dir.display().to_string()).clicked() {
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
    });
    if let Some(i) = pick {
        load(&state.presets[i], params, setter);
        state.message = None;
    }
    if let (Some(i), Some(dir)) = (delete, state.dir.clone()) {
        let name = state.presets[i].name.clone();
        state.message = presets::delete_user(&dir, &name).err().map(|e| format!("Couldn't delete: {e}"));
        state.reload();
    }

    // Save…
    if button(ui, save, "Save", "save").clicked() {
        let base = current.map(|i| &state.presets[i]);
        let held = base.map(|p| p.groups()).unwrap_or_default();
        state.save = Some(SaveDialog {
            name: base.filter(|p| !p.builtin).map(|p| p.name.clone()).unwrap_or_default(),
            groups: Group::ALL
                .into_iter()
                .map(|g| (g, if held.is_empty() { g != Group::Key } else { held.contains(&g) }))
                .collect(),
        });
    }

    // ··· : the per-track engine settings no preset holds
    let more_response = button(ui, more, "", "more");
    for k in -1..=1 {
        ui.painter().circle_filled(more.center() + Vec2::new(k as f32 * 5.0, 0.0), 1.6, theme::DIM);
    }
    let more_id = ui.id().with("more-menu");
    if more_response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(more_id));
    }
    popup(ui.ctx(), more_id, more, 0.0, false, |ui| {
        // Compact: label | control per row; what each does is on hover.
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
            egui::Grid::new("more-grid").num_columns(2).spacing(Vec2::new(16.0, 9.0)).show(ui, |ui| {
                let hint = "How far ahead the pitch is read: sets the plugin's latency. In no preset.";
                menu_label(ui, "Lookahead", hint);
                let ms = params.lookahead.value();
                let by = stepper(ui, &format!("{ms:.0} ms"), "lookahead", hint);
                if by != 0.0 {
                    setter.begin_set_parameter(&params.lookahead);
                    setter.set_parameter(&params.lookahead, (ms + by).clamp(0.0, MAX_LOOKAHEAD_MS));
                    setter.end_set_parameter(&params.lookahead);
                }
                ui.end_row();
            });
        });
    });

    if let Some(m) = &state.message {
        ui.painter().text(Pos2::new(o.x + 110.0, y), Align2::LEFT_CENTER, m, label_font(11.0), Color32::LIGHT_RED);
    }
}

/// A row label in the ··· menu: small dim capitals, `hint` on hover.
fn menu_label(ui: &mut egui::Ui, text: &str, hint: &str) {
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: label_font(10.5), color: theme::DIM, extra_letter_spacing: 1.3, ..Default::default() };
    job.append(&text.to_uppercase(), 0.0, format);
    let galley = ui.fonts(|f| f.layout_job(job));
    let (rect, response) = ui.allocate_exact_size(Vec2::new(galley.size().x, 26.0), Sense::hover());
    ui.painter().galley(Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0), galley, theme::DIM);
    response.hint(hint);
}

/// Width of the controls in the ··· menu, which line up in one column.
const MENU_CONTROL_W: f32 = 168.0;

/// ◀ value ▶ in a box; returns -1 or 1 when an arrow is clicked, else 0.
fn stepper(ui: &mut egui::Ui, text: &str, id: &str, hint: &str) -> f32 {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(MENU_CONTROL_W, 26.0), Sense::hover());
    ui.painter().rect_filled(rect, 4.0, theme::FIELD);
    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0_f32, theme::LINE), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, value_font(12.5), theme::TEXT);
    let mut by = 0.0;
    for (dir, step) in [(Dir::Left, -1.0), (Dir::Right, 1.0)] {
        let r = if step < 0.0 {
            Rect::from_min_size(rect.min, Vec2::new(26.0, rect.height()))
        } else {
            Rect::from_min_size(Pos2::new(rect.right() - 26.0, rect.top()), Vec2::new(26.0, rect.height()))
        };
        let response = ui
            .interact(r, ui.id().with((id, dir as u8)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .hint(hint);
        triangle(ui, r.center(), 4.0, dir, theme::DIM);
        if response.hovered() {
            let corners = if step < 0.0 {
                egui::CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }
            } else {
                egui::CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }
            };
            hover_outline(ui, r, corners);
        }
        if response.clicked() {
            by = step;
        }
    }
    by
}

/// A module's on/off dot (Limiter, Harmony): lit when on, a ring when off.
/// On hover the dot itself turns white: the ring when off, the disc when on.
fn paint_dot(ui: &egui::Ui, dot: Pos2, on: bool, hovered: bool) {
    let p = ui.painter();
    if on {
        p.circle_filled(dot, 8.0, theme::ACCENT.gamma_multiply(0.18));
        // on hover the lit disc itself turns white: a white edge on the
        // light blue barely showed
        p.circle_filled(dot, DOT_R, if hovered { hover_color() } else { theme::ACCENT });
    } else {
        let edge = if hovered { hover_color() } else { theme::DIM };
        p.circle_stroke(dot, 4.5, Stroke::new(1.5_f32, edge));
    }
}

/// A toggle's fill (Latch, a harmony step): dark when off, the accent when
/// on, and white while a lit one is hovered (a white outline on the light
/// blue barely shows, as with the dots).
fn lit_fill(lit: bool, hovered: bool, fade: impl Fn(Color32) -> Color32) -> Color32 {
    match (lit, hovered) {
        (true, true) => hover_color(),
        (true, false) => fade(theme::ACCENT),
        (false, _) => fade(theme::FIELD),
    }
}

/// A small boxed button, the header's style.
fn button(ui: &mut egui::Ui, rect: Rect, text: &str, id: &str) -> egui::Response {
    let response = ui.interact(rect, ui.id().with(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    ui.painter().rect_filled(rect, 4.0, theme::FIELD);
    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0_f32, theme::LINE), StrokeKind::Inside);
    if !text.is_empty() {
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, value_font(13.5), theme::TEXT);
    }
    if response.hovered() {
        hover_outline(ui, rect, 4);
    }
    response
}

#[derive(Clone, Copy)]
enum Dir {
    Left,
    Right,
    Down,
}

fn triangle(ui: &egui::Ui, c: Pos2, r: f32, dir: Dir, color: Color32) {
    let points = match dir {
        Dir::Left => vec![c + Vec2::new(-r, 0.0), c + Vec2::new(r * 0.7, -r), c + Vec2::new(r * 0.7, r)],
        Dir::Right => vec![c + Vec2::new(r, 0.0), c + Vec2::new(-r * 0.7, -r), c + Vec2::new(-r * 0.7, r)],
        Dir::Down => vec![c + Vec2::new(0.0, r * 0.7), c + Vec2::new(-r, -r * 0.5), c + Vec2::new(r, -r * 0.5)],
    };
    ui.painter().add(Shape::convex_polygon(points, color, Stroke::NONE));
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
    let id = egui::Id::new("save-preset");
    scaled(ctx, egui::LayerId::new(egui::Order::Foreground, id));
    egui::Area::new(id).order(egui::Order::Foreground).pivot(Align2::CENTER_CENTER).fixed_pos(Pos2::new(WIDTH / 2.0, HEIGHT / 2.0)).constrain(false).show(
        ctx,
        |ui| {
            design_clip(ui);
            egui::Frame::window(ui.style()).show(ui, |ui| {
            ui.label(egui::RichText::new("Save preset").strong());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut dialog.name);
            });
            ui.add_space(4.0);
            ui.label("Holds the controls of:");
            for (g, on) in dialog.groups.iter_mut() {
                ui.checkbox(on, g.label());
            }
            ui.label(egui::RichText::new("Loading it changes only these; the rest stay as they are.").color(theme::DIM));
            let name = dialog.name.trim().to_string();
            let groups: Vec<Group> = dialog.groups.iter().filter(|(_, on)| *on).map(|(g, _)| *g).collect();
            if state.presets.iter().any(|p| !p.builtin && p.name.eq_ignore_ascii_case(&name)) {
                ui.label(egui::RichText::new(format!("Replaces your preset \"{name}\".")).color(theme::ACCENT));
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(!name.is_empty() && !groups.is_empty(), egui::Button::new("Save")).clicked() {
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
                if ui.button("Cancel").clicked() {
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
    }
}

// ---- scale: the key and scale menus, and the keyboard -------------------------------------------

const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const SCALE_NAMES: [&str; 8] =
    ["Chromatic", "Major", "Minor", "Harmonic Minor", "Major Pentatonic", "Minor Pentatonic", "Blues", "Custom"];

fn set_normalized<P: Param>(setter: &ParamSetter, param: &P, normalized: f32) {
    setter.begin_set_parameter(param);
    setter.set_parameter_normalized(param, normalized);
    setter.end_set_parameter(param);
}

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
    // the title centred on the boxes' middle line
    let middle = o.y - 4.0 + 15.0;
    let t = spaced(ui, "SCALE", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(o.x, middle), Align2::LEFT_CENTER);
    let key_box = Rect::from_min_size(Pos2::new(t.right() + 14.0, o.y - 4.0), Vec2::new(54.0, 30.0));
    let key = params.key.value() as usize;
    if let Some(i) = select(ui, key_box, NOTE_NAMES[key], &NOTE_NAMES, Some(key), "key-menu") {
        set_normalized(setter, &params.key, i as f32 / 11.0);
    }
    let scale_box = Rect::from_min_size(Pos2::new(key_box.right() + 10.0, o.y - 4.0), Vec2::new(176.0, 30.0));
    let scale = params.scale.value() as usize;
    if let Some(i) = select(ui, scale_box, SCALE_NAMES[scale], &SCALE_NAMES, Some(scale), "scale-menu") {
        if i == 7 {
            // Custom: start from the notes on the keyboard now
            set_custom(params, setter, shown_notes(params));
        } else {
            set_normalized(setter, &params.scale, i as f32 / 7.0);
        }
    }
    if midi != 0 {
        // MIDI notes are the scale now: say so beside the menus
        spaced(ui, "MIDI", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(scale_box.right() + 14.0, middle), Align2::LEFT_CENTER);
    }

    // Mode, at the right
    let mode_box = Rect::from_min_max(Pos2::new(o.x + WIDTH - 32.0 - 124.0, o.y - 4.0), Pos2::new(o.x + WIDTH - 32.0, o.y + 26.0));
    let mode_title = spaced(ui, "MODE", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(mode_box.left() - 14.0, middle), Align2::RIGHT_CENTER);
    let mode = params.mode.value() as usize;
    const MODES: [&str; 2] = ["Grain", "Vocoder"];
    if let Some(i) = select(ui, mode_box, MODES[mode], &MODES, Some(mode), "mode-menu") {
        set_normalized(setter, &params.mode, i as f32);
    }

    // Quality, left of Mode, only while Vocoder is chosen: it does nothing in Grain
    if params.mode.value() == ModeParam::Vocoder {
        let quality_box = Rect::from_min_max(
            Pos2::new(mode_title.left() - 28.0 - 104.0, o.y - 4.0),
            Pos2::new(mode_title.left() - 28.0, o.y + 26.0),
        );
        spaced(ui, "QUALITY", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(quality_box.left() - 14.0, middle), Align2::RIGHT_CENTER);
        let quality = params.detail.value() as usize;
        const QUALITIES: [&str; 3] = ["High", "Medium", "Low"];
        if let Some(i) = select(ui, quality_box, QUALITIES[quality], &QUALITIES, Some(quality), "quality-menu") {
            set_normalized(setter, &params.detail, i as f32 / 2.0);
        }
    }
}

/// A boxed menu: the current choice and ▾; returns the index picked.
fn select(ui: &mut egui::Ui, rect: Rect, shown: &str, options: &[&str], current: Option<usize>, id: &str) -> Option<usize> {
    select_faded(ui, rect, shown, options, current, id, false)
}

/// [`select`], faded when `dim` (the Harmony bar while it's off).
fn select_faded(ui: &mut egui::Ui, rect: Rect, shown: &str, options: &[&str], current: Option<usize>, id: &str, dim: bool) -> Option<usize> {
    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let response = ui.interact(rect, ui.id().with(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    p.rect_filled(rect, 4.0, fade(theme::FIELD));
    p.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, fade(theme::LINE)), StrokeKind::Inside);
    p.text(Pos2::new(rect.left() + 11.0, rect.center().y), Align2::LEFT_CENTER, shown, value_font(14.5), fade(theme::TEXT));
    triangle(ui, Pos2::new(rect.right() - 14.0, rect.center().y), 3.5, Dir::Down, fade(theme::DIM));
    if response.hovered() {
        hover_outline(ui, rect, 4);
    }
    let popup_id = ui.id().with(id).with("popup");
    if response.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    let mut picked = None;
    popup(ui.ctx(), popup_id, rect, rect.width(), true, |ui| {
        for (i, o) in options.iter().enumerate() {
            if ui.selectable_label(current == Some(i), egui::RichText::new(*o).font(value_font(14.0))).clicked() {
                picked = Some(i);
            }
        }
    });
    picked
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
    if response.clicked() {
        if let Some(n) = hit {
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
        let (base, k) = if black { (theme::BLACK_KEY, 0.30) } else { (theme::WHITE_KEY, 0.22) };
        // the key being sung: a brighter blue than the rest of the scale;
        // a harmony voice's: striped in that blue (below)
        let fill = if sung {
            mix(theme::ACCENT, base, 0.62)
        } else if on {
            mix(theme::ACCENT, base, k)
        } else {
            base
        };
        let p = ui.painter();
        let corners = egui::CornerRadius { nw: 0, ne: 0, sw: 5, se: 5 };
        p.rect_filled(rect, corners, fill);
        // a harmony voice: stripes in the sung key's blue
        let voice_blue = mix(theme::ACCENT, base, 0.62);
        if voice {
            stripes(p, rect, 5.0, voice_blue);
        }
        if black {
            p.rect_stroke(rect, corners, Stroke::new(1.0_f32, theme::LINE), StrokeKind::Inside);
        }
        if hit == Some(n) && midi == 0 {
            // under the pointer: the outline turns white and thicker, on a
            // key in the scale or not
            open_outline(p, rect, 5.0, 2.0, mix(theme::ACCENT, Color32::WHITE, 0.25));
        } else if on {
            open_outline(p, rect, 5.0, 1.0, theme::ACCENT);
        }
        if n == root {
            p.circle_filled(Pos2::new(rect.center().x, rect.top() + 12.0), 3.5, theme::ACCENT);
        }
        let label = if sung || voice {
            mix(theme::ACCENT, Color32::WHITE, 0.25)
        } else if on {
            theme::ACCENT
        } else if black {
            Color32::from_rgb(0x4a, 0x4e, 0x56)
        } else {
            Color32::from_rgb(0x5a, 0x5f, 0x68)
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
/// MIDI, the steps of the scale that have a voice (from the scale), and
/// Blend, Width and Humanize. Dimmed while off, like the Ceiling knob.
fn harmony_bar(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter) {
    ui.painter().line_segment([o, o + Vec2::new(WIDTH, 0.0)], Stroke::new(1.0_f32, theme::LINE));
    let mid = o.y + BAR_H / 2.0;
    let on = params.harmony.value();
    let dim = !on;
    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };

    // The layout, on the strip's grid: the ruler's stem (the sung note) on
    // the edge between Tone and Dynamics, its halves either side; one gap
    // between every two things in the bar (dot, menu, ruler, knobs; the
    // dot sits after its title as the Limiter's does),
    // the last knob ending at the window's margin.
    let widths = column_widths(ui);
    let edge = o.x + widths[0] + widths[1];
    let (cell_w, cell_gap, stem_w, stem_gap) = (29.0, 3.0, 6.0, 7.0);
    let half = 4.0 * cell_w + 3.0 * cell_gap;
    let ruler_left = edge - stem_w / 2.0 - stem_gap - half;
    let ruler_right = edge + stem_w / 2.0 + stem_gap + half;
    const KNOBS: [&str; 3] = ["Humanize", "Blend", "Width"];
    let knob_params = [&params.voice_humanize, &params.blend, &params.width];
    let knob_ws: [f32; 3] = std::array::from_fn(|i| {
        let p = knob_params[i];
        small_knob_width(ui, KNOBS[i], &p.normalized_value_to_string(p.unmodulated_normalized_value(), true))
    });
    let gap = (o.x + WIDTH - 16.0 - ruler_right - knob_ws.iter().sum::<f32>()) / 3.0;

    // title and dot, spaced as the Limiter's
    let t = spaced(ui, "HARMONY", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(o.x + 16.0, mid), Align2::LEFT_CENTER);
    let dot = Pos2::new(t.right() + DOT_SPACE + DOT_R, mid);
    let dot_response = ui
        .interact(Rect::from_center_size(dot, Vec2::splat(18.0)), ui.id().with("harmony"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .hint(if on { "Harmony on" } else { "Harmony off" });
    paint_dot(ui, dot, on, dot_response.hovered());
    if dot_response.clicked() {
        setter.begin_set_parameter(&params.harmony);
        setter.set_parameter(&params.harmony, !on);
        setter.end_set_parameter(&params.harmony);
    }

    // where the notes come from
    // the menu fills the space between the dot and the ruler, one gap from each
    let source = Rect::from_min_max(Pos2::new(dot.x + DOT_R + gap, mid - 15.0), Pos2::new(ruler_left - gap, mid + 15.0));
    let from_midi = params.harmony_source.value() == crate::HarmonySourceParam::Midi;
    // a menu, like Key and Scale's
    const SOURCES: [&str; 2] = ["Scale", "MIDI"];
    if let Some(i) = select_faded(ui, source, SOURCES[from_midi as usize], &SOURCES, Some(from_midi as usize), "harmony-source", dim) {
        set_normalized(setter, &params.harmony_source, i as f32);
    }

    if from_midi {
        // Latch: keep the last chord after the keys are let go
        let latch = Rect::from_min_size(Pos2::new(source.right() + gap, mid - 14.0), Vec2::new(72.0, 28.0));
        let lit = params.harmony_latch.value();
        let response = ui
            .interact(latch, ui.id().with("latch"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .hint("Latch: the voices keep the last chord after you let go of the keys, until you play the next. Off: they stop on release.");
        let p = ui.painter();
        p.rect_filled(latch, 4.0, lit_fill(lit, response.hovered(), fade));
        p.rect_stroke(latch, 4.0, Stroke::new(1.0_f32, fade(if lit { theme::ACCENT } else { theme::LINE })), StrokeKind::Inside);
        if response.hovered() {
            hover_outline(ui, latch, 4);
        }
        p.text(latch.center(), Align2::CENTER_CENTER, "Latch", value_font(12.5), fade(if lit { theme::BG } else { theme::DIM }));
        if response.clicked() {
            setter.begin_set_parameter(&params.harmony_latch);
            setter.set_parameter(&params.harmony_latch, !lit);
            setter.end_set_parameter(&params.harmony_latch);
        }
    }

    // the steps: an octave, 6th, 5th, 3rd below | the sung note | 3rd, 5th, 6th, octave above
    if !from_midi {
        const NAMES: [&str; 8] = ["8", "6", "5", "3", "3", "5", "6", "8"];
        const HINTS: [&str; 8] = [
            "An octave below",
            "A 6th below",
            "A 5th below",
            "A 3rd below",
            "A 3rd above",
            "A 5th above",
            "A 6th above",
            "An octave above",
        ];
        let (w, gap, h) = (cell_w, cell_gap, 28.0);
        let mut x = ruler_left;
        for (i, (step, name)) in params.harmony_steps().into_iter().zip(NAMES).enumerate() {
            if i == 4 {
                // the sung note, between the two halves
                let stem = Rect::from_center_size(Pos2::new(edge, mid), Vec2::new(stem_w, h));
                ui.painter().rect_filled(stem, 3.0, fade(mix(theme::ACCENT, theme::WHITE_KEY, 0.62)));
                x = stem.right() + stem_gap;
            }
            let cell = Rect::from_min_size(Pos2::new(x, mid - h / 2.0), Vec2::new(w, h));
            let lit = step.value();
            let response = ui
                .interact(cell, ui.id().with(("step", i)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .hint(HINTS[i]);
            let p = ui.painter();
            // selected as a switch's option is: solid accent, dark text
            p.rect_filled(cell, 4.0, lit_fill(lit, response.hovered(), fade));
            p.rect_stroke(cell, 4.0, Stroke::new(1.0_f32, fade(if lit { theme::ACCENT } else { theme::LINE })), StrokeKind::Inside);
            // on hover the number turns white, as a knob's value does (a lit
            // step keeps its dark number on the blue)
            let color = if lit {
                fade(theme::BG)
            } else if response.hovered() {
                Color32::WHITE
            } else {
                fade(theme::DIM)
            };
            p.text(cell.center(), Align2::CENTER_CENTER, name, value_font(13.5), color);
            if response.hovered() {
                hover_outline(ui, cell, 4);
            }
            if response.clicked() {
                setter.begin_set_parameter(step);
                setter.set_parameter(step, !lit);
                setter.end_set_parameter(step);
            }
            x += w + gap;
        }
    }

    // Humanize, Blend, Width, spaced by the same gap
    let mut x = ruler_right + gap;
    for ((label, param), w) in KNOBS.into_iter().zip(knob_params).zip(knob_ws) {
        small_knob(ui, Pos2::new(x, mid), param, label, setter, dim);
        x += w + gap;
    }
}

/// How wide [`small_knob`] draws: the arc, the gap, and the wider of its
/// value (as shown now) and label.
fn small_knob_width(ui: &egui::Ui, label: &str, value: &str) -> f32 {
    let mut job = LayoutJob::default();
    job.append(&label.to_uppercase(), 0.0, TextFormat { font_id: label_font(10.5), extra_letter_spacing: 1.2, ..Default::default() });
    let label_w = ui.fonts(|f| f.layout_job(job)).size().x;
    let value_w = ui.fonts(|f| f.layout_no_wrap(value.into(), value_font(13.0), theme::TEXT)).size().x;
    26.0 + 9.0 + label_w.max(value_w)
}

/// A small knob for the bar: a 26-unit arc at `left_mid`, its value and
/// label beside it. Handled like the big knobs.
fn small_knob<P: Param>(ui: &mut egui::Ui, left_mid: Pos2, param: &P, label: &str, setter: &ParamSetter, dim: bool) {
    let r = 13.0;
    let rect = Rect::from_min_size(Pos2::new(left_mid.x, left_mid.y - 18.0), Vec2::new(92.0, 36.0));
    let id = ui.id().with(("small-knob", label));
    let hot = turn(ui, rect, id, param, setter);
    let value_rect = Rect::from_min_size(Pos2::new(left_mid.x + 2.0 * r + 5.0, left_mid.y - 19.0), Vec2::new(60.0, 18.0));
    let typing = type_value(ui, value_rect, id, param, setter, egui::Align::Min);

    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let v = param.unmodulated_normalized_value();
    let c = Pos2::new(left_mid.x + r, left_mid.y);
    let (start, span) = (std::f32::consts::PI * 0.75, std::f32::consts::PI * 1.5);
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        (0..=24).map(|i| from + (to - from) * i as f32 / 24.0).map(|a| c + Vec2::angled(a) * r).collect()
    };
    let p = ui.painter();
    p.add(Shape::line(arc(start, start + span), Stroke::new(3.0_f32, fade(theme::LINE))));
    if v > 0.001 {
        p.add(Shape::line(arc(start, start + span * v), Stroke::new(3.0_f32, fade(theme::ACCENT))));
    }
    p.circle_filled(c, r - 6.0, fade(theme::KNOB_FACE));
    let a = start + span * v;
    p.line_segment([c + Vec2::angled(a) * (r - 11.0), c + Vec2::angled(a) * (r - 6.0)], Stroke::new(1.5_f32, fade(theme::TEXT)));

    let x = left_mid.x + 2.0 * r + 9.0;
    if !typing {
        let value = param.normalized_value_to_string(v, true);
        // hover isn't dimmed with the bar: it shows the knob can be turned
        let color = if hot { knob_value_color(true) } else { fade(knob_value_color(false)) };
        p.text(Pos2::new(x, left_mid.y - 1.0), Align2::LEFT_BOTTOM, value, value_font(13.0), color);
    }
    let label_color = if hot { knob_label_color(true) } else { fade(knob_label_color(false)) };
    spaced(ui, &label.to_uppercase(), label_font(10.5), label_color, 1.2, Pos2::new(x, left_mid.y + 2.0), Align2::LEFT_TOP);
}

// ---- the strip of knobs ------------------------------------------------------------------------

/// Column widths, as in the design: Tuning, Tone, Dynamics, Output,
/// Limiter. Output and Limiter end up equal, sized to fit the Limiter's
/// title and on/off dot, with Tone taking up the difference (see
/// [`column_widths`]).
const COLUMNS: [f32; 5] = [239.0, 170.0, 241.0, 101.0, 101.0];

/// The strip's column widths: Output and Limiter as wide as the Limiter's
/// title and dot need, Tone giving or taking the difference.
fn column_widths(ui: &egui::Ui) -> [f32; 5] {
    let mut widths = COLUMNS;
    let side = 14.0 + title_width(ui, "Limiter") + DOT_SPACE + 2.0 * DOT_R + DOT_SPACE;
    widths[1] += widths[3] + widths[4] - 2.0 * side;
    widths[3] = side;
    widths[4] = side;
    widths
}

/// The x of a knob centred in slot `i` of `n` across the column from
/// `left` to `right`, as the strip spreads them.
fn spread_x(left: f32, right: f32, n: usize, i: usize) -> f32 {
    let pad = 14.0;
    left + pad + (right - left - 2.0 * pad) * (i as f32 + 0.5) / n as f32
}
/// The Limiter's on/off dot: its radius, and the space on either side of it
/// (to the title, and to the window's edge, so it lines up with the
/// keyboard's right edge).
const DOT_R: f32 = 5.0;
const DOT_SPACE: f32 = 16.0;
const KNOB_W: f32 = 76.0;
const KNOB_H: f32 = 96.0;
const ROW_GAP: f32 = 10.0;

fn strip(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter) {
    let height = HEIGHT - BAR_H - (o.y - ui.max_rect().top());
    let pad = 14.0;
    let widths = column_widths(ui);
    let mut x = o.x;
    let mut columns = Vec::new();
    {
        let p = ui.painter();
        p.line_segment([o, o + Vec2::new(WIDTH, 0.0)], Stroke::new(1.0_f32, theme::LINE));
        for (i, w) in widths.iter().enumerate() {
            let rect = Rect::from_min_size(Pos2::new(x, o.y), Vec2::new(*w, height));
            if i + 1 < COLUMNS.len() {
                p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0_f32, theme::LINE));
            }
            columns.push(rect);
            x += w;
        }
    }
    let top = o.y + pad + 30.0; // under the titles
    let row2 = top + KNOB_H + ROW_GAP;
    // centres of n knobs spread over a column, or packed and centred
    let spread = |col: Rect, n: usize, i: usize| spread_x(col.left(), col.right(), n, i);
    let packed = |col: Rect, n: usize, i: usize| col.center().x + (i as f32 - (n as f32 - 1.0) / 2.0) * KNOB_W;

    // Tuning: two rows of three
    let c = columns[0];
    title(ui, "Tuning", Pos2::new(c.left() + pad, o.y + pad));
    knob(ui, Pos2::new(spread(c, 3, 0), top), &params.amount, "Amount", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 1), top), &params.retune_ms, "Retune", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 2), top), &params.naturalness, "Natural", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 0), row2), &params.humanize, "Humanize", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 1), row2), &params.flex, "Flex", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 2), row2), &params.vibrato, "Vibrato", setter, false);

    // Tone: Gate, Smooth; Consonants centred under them
    let c = columns[1];
    title(ui, "Tone", Pos2::new(c.left() + pad, o.y + pad));
    knob(ui, Pos2::new(spread(c, 2, 0), top), &params.gate, "Gate", setter, false);
    knob(ui, Pos2::new(spread(c, 2, 1), top), &params.smooth, "Smooth", setter, false);
    knob(ui, Pos2::new(c.center().x, row2), &params.consonants, "Consonants", setter, false);

    // Dynamics: Thresh, Ratio, Makeup; Attack, Release centred under them
    let c = columns[2];
    title(ui, "Dynamics", Pos2::new(c.left() + pad, o.y + pad));
    knob(ui, Pos2::new(spread(c, 3, 0), top), &params.comp_threshold, "Thresh", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 1), top), &params.comp_ratio, "Ratio", setter, false);
    knob(ui, Pos2::new(spread(c, 3, 2), top), &params.comp_makeup, "Makeup", setter, false);
    knob(ui, Pos2::new(packed(c, 2, 0), row2), &params.comp_attack, "Attack", setter, false);
    knob(ui, Pos2::new(packed(c, 2, 1), row2), &params.comp_release, "Release", setter, false);

    // Output: Mix above Gain
    let c = columns[3];
    title(ui, "Output", Pos2::new(c.left() + pad, o.y + pad));
    knob(ui, Pos2::new(c.center().x, top), &params.mix, "Mix", setter, false);
    knob(ui, Pos2::new(c.center().x, row2), &params.output_gain, "Gain", setter, false);

    // Limiter: the title and its dot on one line, Ceiling below (dimmed when off)
    let c = columns[4];
    let t = title(ui, "Limiter", Pos2::new(c.left() + pad, o.y + pad));
    let on = params.limiter.value();
    let dot = Pos2::new(c.right() - DOT_SPACE - DOT_R, t.center().y);
    let dot_response = ui
        .interact(Rect::from_center_size(dot, Vec2::splat(18.0)), ui.id().with("limiter"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .hint(if on { "Limiter on: peaks never pass the ceiling" } else { "Limiter off" });
    paint_dot(ui, dot, on, dot_response.hovered());
    if dot_response.clicked() {
        setter.begin_set_parameter(&params.limiter);
        setter.set_parameter(&params.limiter, !on);
        setter.end_set_parameter(&params.limiter);
    }
    knob(ui, Pos2::new(c.center().x, top), &params.ceiling, "Ceiling", setter, !on);
}

/// A knob, centred on `top_centre.x` with its top at `top_centre.y`:
/// dragged up and down like a vertical slider (the arc only shows the
/// value), shift-drag for fine steps, double-click for the default.
fn knob<P: Param>(ui: &mut egui::Ui, top_centre: Pos2, param: &P, label: &str, setter: &ParamSetter, dim: bool) {
    let rect = Rect::from_min_size(Pos2::new(top_centre.x - KNOB_W / 2.0, top_centre.y), Vec2::new(KNOB_W, KNOB_H));
    let id = ui.id().with(("knob", label));
    let hot = turn(ui, rect, id, param, setter);
    // as wide as the knob itself, so the field never reaches a neighbour's value
    let value = Rect::from_center_size(Pos2::new(top_centre.x, top_centre.y + 56.0 + 6.0 + 8.0), Vec2::new(56.0, 18.0));
    let typing = type_value(ui, value, id, param, setter, egui::Align::Center);
    paint_knob(ui, top_centre, param, label, dim, typing, hot);
}

/// Click a knob's value to type one: Enter sets it, Escape or a click
/// elsewhere leaves it. Returns whether the value is being typed (the
/// caller then doesn't draw it).
fn type_value<P: Param>(ui: &mut egui::Ui, rect: Rect, id: egui::Id, param: &P, setter: &ParamSetter, align: egui::Align) -> bool {
    let edit_id = id.with("typing");
    let typed: Option<String> = ui.memory(|m| m.data.get_temp(edit_id));
    let mut text = match typed {
        Some(text) => text,
        None => {
            let response = ui
                .interact(rect, id.with("value"), Sense::click())
                .on_hover_cursor(CursorIcon::Text)
                .hint("Click to type a value");
            if !response.clicked() {
                return false;
            }
            ui.memory_mut(|m| m.request_focus(edit_id));
            let text = param.normalized_value_to_string(param.unmodulated_normalized_value(), false);
            // all of it selected, so typing replaces it
            let mut state = egui::text_edit::TextEditState::default();
            let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), edit_id);
            text
        }
    };
    // the selection a deeper blue, under the light text, so it stays
    // readable (the menus' solid accent would wash the text out)
    let response = ui
        .scope(|ui| {
            ui.visuals_mut().selection.bg_fill = mix(theme::ACCENT, theme::FIELD, 0.4);
            ui.put(
                rect,
                egui::TextEdit::singleline(&mut text)
                    .id(edit_id)
                    .font(value_font(13.0))
                    .text_color(theme::TEXT)
                    .horizontal_align(align)
                    .margin(egui::Margin::symmetric(4, 1)),
            )
        })
        .inner;
    if response.lost_focus() {
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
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

/// A knob's handling over `rect`: dragged up and down, shift for fine
/// steps, double-click for the default.
/// Returns whether the knob is under the pointer or being turned.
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

/// A knob's value: a little below the text colour, full white while the
/// knob is under the pointer or being turned.
fn knob_value_color(hot: bool) -> Color32 {
    if hot { Color32::WHITE } else { mix(theme::TEXT, theme::DIM, 0.75) }
}

/// A knob's label: grey, lighter (but still below the value) when hot.
fn knob_label_color(hot: bool) -> Color32 {
    if hot { mix(theme::TEXT, theme::DIM, 0.8) } else { theme::DIM }
}

/// `hot`: under the pointer or being turned, when its value and label light up.
fn paint_knob<P: Param>(ui: &mut egui::Ui, top_centre: Pos2, param: &P, label: &str, dim: bool, typing: bool, hot: bool) {
    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let v = param.unmodulated_normalized_value();
    let size = 56.0;
    let c = Pos2::new(top_centre.x, top_centre.y + size / 2.0);
    let r = size / 2.0 - 5.0;
    let start = std::f32::consts::PI * 0.75;
    let span = std::f32::consts::PI * 1.5;
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        let steps = 40;
        (0..=steps).map(|i| from + (to - from) * i as f32 / steps as f32).map(|a| c + Vec2::angled(a) * r).collect()
    };
    let p = ui.painter();
    p.add(Shape::line(arc(start, start + span), Stroke::new(4.0_f32, fade(theme::LINE))));
    if v > 0.001 {
        p.add(Shape::line(arc(start, start + span * v), Stroke::new(4.0_f32, fade(theme::ACCENT))));
    }
    p.circle_filled(c, r - 8.0, fade(theme::KNOB_FACE));
    let a = start + span * v;
    p.line_segment([c + Vec2::angled(a) * (r - 16.0), c + Vec2::angled(a) * (r - 9.0)], Stroke::new(2.0_f32, fade(theme::TEXT)));

    if !typing {
        let value = param.normalized_value_to_string(v, true);
        // hover isn't dimmed (Ceiling with the Limiter off): the knob still turns
        let color = if hot { knob_value_color(true) } else { fade(knob_value_color(false)) };
        p.text(Pos2::new(top_centre.x, top_centre.y + size + 6.0), Align2::CENTER_TOP, value, value_font(13.0), color);
    }
    spaced(
        ui,
        &label.to_uppercase(),
        label_font(10.5),
        if hot { knob_label_color(true) } else { fade(knob_label_color(false)) },
        1.2,
        Pos2::new(top_centre.x, top_centre.y + size + 21.0),
        Align2::CENTER_TOP,
    );
}
