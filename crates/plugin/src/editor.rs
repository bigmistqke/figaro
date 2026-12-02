//! The plugin's window, drawn by hand rather than from egui's stock widgets
//! so it looks like the design: a header with the presets, a one-octave
//! keyboard that is the scale, and a strip of knobs in the order the sound
//! passes through them (Tuning, Tone, Dynamics, Output, Limiter).
//!
//! Every change goes through the host (begin, set, end), so it is recorded,
//! undoable and automatable like any edit made in the host.

mod keys;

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

/// The grid every size and position in the window follows (design units;
/// the window draws them at [`SCALE`]). See the comments on each for what
/// it is; nothing is placed by hand.
mod grid {
    /// The gap between neighbours: window margin, column padding, title to
    /// dot, and (twice) between the parts of the Harmony bar.
    pub const G: f32 = 6.0;
    /// The tight gap, inside a group: a label and its menu, the header's
    /// preset box, Save and ···.
    pub const GT: f32 = 4.0;
    /// Every box, menu, switch and button.
    pub const H: f32 = 28.0;
    /// A knob's diameter.
    pub const KNOB: f32 = 48.0;
    /// A knob row: the knob, its value tucked under the open arc, its
    /// label; exactly its content.
    pub const R: f32 = KNOB + 23.0;
    /// A knob's slot: the widest knob, value or label (HUMANIZE, -55.0 dB),
    /// plus G, plus GT between neighbours.
    pub const K: f32 = 66.0;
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
    // tooltips wrap instead of running across the window
    style.spacing.tooltip_width = 220.0;
    ctx.set_style(style);
}

/// Hover on anything clickable but a knob or a key: a 1-unit outline in
/// white with a touch of the accent (the keys' is 2 units).
fn hover_outline(ui: &egui::Ui, rect: Rect, corners: impl Into<egui::CornerRadius>) {
    ui.painter().rect_stroke(snap(ui, rect), corners, Stroke::new(hairline(ui), hover_color()), StrokeKind::Inside);
}

/// Screen pixels per design unit.
fn pixels(ui: &egui::Ui) -> f32 {
    ui.ctx().pixels_per_point() * SCALE
}

/// A 1-unit line's width, rounded to whole screen pixels: a unit is 1.5
/// pixels on a Retina screen, and a line that covers half a pixel on one
/// side looks brighter there than on the other.
fn hairline(ui: &egui::Ui) -> f32 {
    let px = pixels(ui);
    px.round().max(1.0) / px
}

/// `x` on the nearest screen pixel's edge.
fn snap_x(ui: &egui::Ui, x: f32) -> f32 {
    let px = pixels(ui);
    (x * px).round() / px
}

/// `rect` with its edges on screen pixels.
fn snap(ui: &egui::Ui, rect: Rect) -> Rect {
    Rect::from_min_max(Pos2::new(snap_x(ui, rect.left()), snap_x(ui, rect.top())), Pos2::new(snap_x(ui, rect.right()), snap_x(ui, rect.bottom())))
}

fn hover_color() -> Color32 {
    mix(theme::ACCENT, Color32::WHITE, 0.25)
}

/// A tooltip's text. Tooltips aren't drawn at the window's 75 %, so
/// they get a smaller face of their own (and a width cap, in the style).
fn tip(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).font(label_font(10.5)).color(theme::TEXT)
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
            keys::begin_frame(ctx);
            egui::CentralPanel::default().frame(egui::Frame::default().fill(theme::BG)).show(ctx, |ui| {
                let origin = ui.max_rect().min;
                // the panel only knows the window's size in points: draw the
                // whole layout, in design units, under the scale
                let layout = Rect::from_min_size(origin, Vec2::new(WIDTH, HEIGHT));
                ui.set_clip_rect(layout);
                ui.painter().rect_filled(layout, 0.0, theme::BG);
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
    ui.painter().rect_filled(bar, 0.0, theme::PANEL);
    ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0_f32, theme::LINE));
    spaced(ui, "FIGARO", value_font(14.0), theme::TEXT, 2.0, Pos2::new(o.x + G, bar.center().y), Align2::LEFT_CENTER);

    let current_name = params.preset_name.read().map(|n| n.clone()).unwrap_or_default();
    let current = state.presets.iter().position(|p| p.name == current_name);
    let changed = current.is_some_and(|i| differs(&state.presets[i], params));

    // From the right, inside the margin and GT apart: ···, Save, then the
    // preset box with ◀ name ▶.
    let y = bar.center().y;
    let more = Rect::from_min_size(Pos2::new(o.x + WIDTH - G - 30.0, y - H / 2.0), Vec2::new(30.0, H));
    let save = Rect::from_min_size(Pos2::new(more.left() - GT - 72.0, y - H / 2.0), Vec2::new(72.0, H));
    let preset = Rect::from_min_size(Pos2::new(save.left() - GT - 220.0, y - H / 2.0), Vec2::new(220.0, H));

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
    // a name typed into the open list shows here, in its place
    let (shown, typed) = keys::box_text(ui, ui.id().with("preset-list"), &shown);
    let at = ui.painter().text(name.center(), Align2::CENTER_CENTER, shown, value_font(13.5), if typed { Color32::WHITE } else { theme::TEXT });
    if typed {
        keys::caret(ui, at);
    }

    let mut pick = None;
    let stop = keys::Stop::new(ui, ui.id().with("preset-box"), preset, ui.rect_contains_pointer(preset));
    stop.outline(ui, preset, 4);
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
    let (by, open) = (stop.steps(ui), stop.start(ui, keys::letters));
    if by != 0 {
        pick = step(by as isize);
    }
    if name_response.clicked() || open.is_some() {
        keys::toggle_list(ui, list_id, open.unwrap_or_default());
    }
    let mut delete = None;
    let names: Vec<&str> = state.presets.iter().map(|p| p.name.as_str()).collect();
    popup(ui.ctx(), list_id, preset, preset.width(), true, |ui| {
        let (picked, filtered) = keys::list_rows(ui, list_id, &names, current, false);
        if picked.is_some() {
            pick = picked;
        }
        // the actions, while no name is being typed
        if filtered {
            return;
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
            if ui.selectable_label(false, text).on_hover_text(tip(dir.display().to_string())).clicked() {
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
                let hint = "How far ahead the pitch is read: sets the plugin's latency. In no preset. Type a number of ms and press Enter.";
                let (by, rect) = stepper(ui, &format!("{ms:.0} ms"), "lookahead", hint);
                // the arrows step it; a number typed on the box sets it
                let wanted = match typed_number(ui, rect, "lookahead", " ms", 2) {
                    Some(v) => Some(v as f32),
                    None => (by != 0.0).then_some(ms + by),
                };
                if let Some(v) = wanted.map(|v| v.clamp(0.0, MAX_LOOKAHEAD_MS)).filter(|&v| v != ms) {
                    setter.begin_set_parameter(&params.lookahead);
                    setter.set_parameter(&params.lookahead, v);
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
    response.on_hover_text(tip(hint));
}

/// Width of the controls in the ··· menu, which line up in one column.
const MENU_CONTROL_W: f32 = 168.0;

/// ◀ value ▶ in a box, in a menu's column; returns -1 or 1 when an arrow
/// is clicked, else 0, and the box.
fn stepper(ui: &mut egui::Ui, text: &str, id: &str, hint: &str) -> (f32, Rect) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(MENU_CONTROL_W, 26.0), Sense::hover());
    (stepper_at(ui, rect, text, value_font(12.5), id, hint, |c| c), rect)
}

/// A number typed into stepper box `rect` while the pointer is on it,
/// shown in place of its value (`unit` after it): Enter returns it, Esc or
/// leaving the box drops it. Digits only, at most `digits` of them.
fn typed_number(ui: &egui::Ui, rect: Rect, id: &str, unit: &str, digits: usize) -> Option<u32> {
    let id = ui.id().with((id, "typed"));
    let mut typed: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut done = None;
    if ui.rect_contains_pointer(rect) && !keys::typing(ui.ctx()) {
        ui.input(|i| {
            for e in &i.events {
                match e {
                    egui::Event::Text(t) => {
                        typed.extend(t.chars().filter(char::is_ascii_digit));
                        typed.truncate(digits);
                    }
                    egui::Event::Key { key: egui::Key::Backspace, pressed: true, .. } => {
                        typed.pop();
                    }
                    egui::Event::Key { key: egui::Key::Enter, pressed: true, .. } => done = typed.parse().ok(),
                    egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => typed.clear(),
                    _ => {}
                }
            }
        });
    } else {
        typed.clear();
    }
    if done.is_some() {
        typed.clear();
    }
    if !typed.is_empty() {
        // over the value, between the arrows
        let arrow_w = (rect.width() / 3.0).min(26.0);
        let middle = rect.shrink2(Vec2::new(arrow_w, 1.0));
        ui.painter().rect_filled(middle, 0.0, theme::FIELD);
        let at = ui.painter().text(middle.center(), Align2::CENTER_CENTER, format!("{typed}{unit}"), value_font(12.5), Color32::WHITE);
        let typed_w = ui.fonts(|f| f.layout_no_wrap(typed.clone(), value_font(12.5), Color32::WHITE).size().x);
        keys::caret(ui, Rect::from_min_size(at.min, Vec2::new(typed_w, at.height())));
    }
    ui.data_mut(|d| d.insert_temp(id, typed));
    done
}

/// ◀ value ▶ in `rect`, the arrows at most 26 wide (a third of a narrow
/// box), dimmed by `fade`; returns -1 or 1 when an arrow is clicked, else 0.
fn stepper_at(ui: &mut egui::Ui, rect: Rect, text: &str, font: FontId, id: &str, hint: &str, fade: impl Fn(Color32) -> Color32) -> f32 {
    ui.painter().rect_filled(rect, 4.0, fade(theme::FIELD));
    ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.0_f32, fade(theme::LINE)), StrokeKind::Inside);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, fade(theme::TEXT));
    let arrow_w = (rect.width() / 3.0).min(26.0);
    let mut by = 0.0;
    for (dir, step) in [(Dir::Left, -1.0), (Dir::Right, 1.0)] {
        let r = if step < 0.0 {
            Rect::from_min_size(rect.min, Vec2::new(arrow_w, rect.height()))
        } else {
            Rect::from_min_size(Pos2::new(rect.right() - arrow_w, rect.top()), Vec2::new(arrow_w, rect.height()))
        };
        let response = ui
            .interact(r, ui.id().with((id, dir as u8)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip(hint));
        triangle(ui, r.center(), 4.0, dir, if response.hovered() { Color32::WHITE } else { fade(theme::DIM) });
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
    // every label and menu G apart, all on the row's middle (GT is only
    // for the header's preset box, Save and ···)
    let middle = o.y + H / 2.0;
    let boxed = |x: f32, w: f32| Rect::from_min_size(Pos2::new(x, o.y), Vec2::new(w, H));
    let t = spaced(ui, "SCALE", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(o.x, middle), Align2::LEFT_CENTER);
    let key_box = boxed(t.right() + G, 54.0);
    let key = params.key.value() as usize;
    if let Some(i) = select(ui, key_box, NOTE_NAMES[key], &NOTE_NAMES, Some(key), "key-menu") {
        set_normalized(setter, &params.key, i as f32 / 11.0);
    }
    // as wide as the longest scale's name
    let scale_box = boxed(key_box.right() + G, select_width(ui, &SCALE_NAMES));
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
        spaced(ui, "MIDI", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(scale_box.right() + G, middle), Align2::LEFT_CENTER);
    }

    // Mode, at the right margin
    let right = o.x - G + WIDTH - G;
    let mode_box = boxed(right - 124.0, 124.0);
    let mode_title = spaced(ui, "MODE", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(mode_box.left() - G, middle), Align2::RIGHT_CENTER);
    let mode = params.mode.value() as usize;
    const MODES: [&str; 2] = ["Grain", "Vocoder"];
    if let Some(i) = select(ui, mode_box, MODES[mode], &MODES, Some(mode), "mode-menu") {
        set_normalized(setter, &params.mode, i as f32);
    }

    // Quality, G before MODE, only while Vocoder is chosen: it does nothing in Grain
    if params.mode.value() == ModeParam::Vocoder {
        let quality_box = boxed(mode_title.left() - G - 104.0, 104.0);
        spaced(ui, "QUALITY", label_font(11.0), theme::ACCENT, 1.6, Pos2::new(quality_box.left() - G, middle), Align2::RIGHT_CENTER);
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
/// A menu box's text starts this far in; its ▾ takes this much at the
/// right, with the gap before it.
const SELECT_PAD_LEFT: f32 = 11.0;
const SELECT_PAD_RIGHT: f32 = 30.0;

/// The width of a menu box that fits the longest of `options`.
fn select_width(ui: &egui::Ui, options: &[&str]) -> f32 {
    let widest = options
        .iter()
        .map(|o| ui.fonts(|f| f.layout_no_wrap(o.to_string(), value_font(13.5), Color32::WHITE).size().x))
        .fold(0.0, f32::max);
    (SELECT_PAD_LEFT + widest + SELECT_PAD_RIGHT).ceil()
}

/// `text` cut to fit `width` in `font`, ending in "..." when cut (a name
/// of your own, longer than any built in).
fn fit(ui: &egui::Ui, text: &str, font: FontId, width: f32) -> String {
    let w = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x);
    if w(text) <= width {
        return text.to_string();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let cut = format!("{}...", chars.iter().collect::<String>().trim_end());
        if w(&cut) <= width {
            return cut;
        }
    }
    String::new()
}

fn select_faded(ui: &mut egui::Ui, rect: Rect, shown: &str, options: &[&str], current: Option<usize>, id: &str, dim: bool) -> Option<usize> {
    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let response = ui.interact(rect, ui.id().with(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let popup_id = ui.id().with(id).with("popup");
    // what's typed into the open list shows here, in place of the value
    let (shown, typed) = keys::box_text(ui, popup_id, shown);
    let p = ui.painter();
    p.rect_filled(rect, 4.0, fade(theme::FIELD));
    p.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, fade(theme::LINE)), StrokeKind::Inside);
    // on hover the text turns white, at full strength even when faded:
    // the menu still opens
    let text = if response.hovered() || typed { Color32::WHITE } else { fade(theme::TEXT) };
    let shown = fit(ui, &shown, value_font(13.5), rect.width() - SELECT_PAD_LEFT - SELECT_PAD_RIGHT);
    let p = ui.painter();
    let at = p.text(Pos2::new(rect.left() + SELECT_PAD_LEFT, rect.center().y), Align2::LEFT_CENTER, shown, value_font(13.5), text);
    if typed {
        keys::caret(ui, at);
    }
    triangle(ui, Pos2::new(rect.right() - 14.0, rect.center().y), 3.5, Dir::Down, fade(theme::DIM));
    if response.hovered() {
        hover_outline(ui, rect, 4);
    }
    // Tab's outline over the box, as the pointer's
    let stop = keys::Stop::new(ui, ui.id().with(id), rect, response.hovered());
    stop.outline(ui, rect, 4);
    let (by, open) = (stop.steps(ui), stop.start(ui, keys::letters));
    if response.clicked() || open.is_some() {
        keys::toggle_list(ui, popup_id, open.unwrap_or_default());
    }
    // the arrows step through the entries, stopping at the ends
    let mut picked = (by != 0)
        .then(|| current.map_or(0, |c| (c as i32 + by).clamp(0, options.len() as i32 - 1) as usize))
        .filter(|&i| Some(i) != current);
    popup(ui.ctx(), popup_id, rect, rect.width(), true, |ui| {
        // the Key menu finds notes as they're said: fs, gb
        if let (Some(i), _) = keys::list_rows(ui, popup_id, options, current, id == "key-menu") {
            picked = Some(i);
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
        // how blue a key at `level` is: the sung key's blue at full level,
        // fading to a scale key's tint (or the bare key's) at none
        let blue = |level: f32| {
            let floor = if on { k } else { 0.0 };
            mix(theme::ACCENT, base, floor + (0.62 - floor) * level)
        };
        let fill = if sung {
            blue(lead)
        } else if on {
            mix(theme::ACCENT, base, k)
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
        let rest = if on {
            theme::ACCENT
        } else if black {
            Color32::from_rgb(0x4a, 0x4e, 0x56)
        } else {
            Color32::from_rgb(0x5a, 0x5f, 0x68)
        };
        let label = if hit == Some(n) && midi == 0 {
            // under the pointer: white, as other hovered text
            Color32::WHITE
        } else if sung || voice {
            // brighter, by as much as the lead or the voices are heard
            mix(mix(theme::ACCENT, Color32::WHITE, 0.25), rest, if sung { lead } else { choir })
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
    ui.painter().line_segment([Pos2::new(o.x, line), Pos2::new(o.x + WIDTH, line)], Stroke::new(1.0_f32, theme::LINE));
    let top = o.y + grid::BAR_Y;
    let mid = top + H / 2.0;
    let on = params.harmony.value();
    let dim = !on;
    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let [tuning, _, tone, _, output, limit] = columns(o.x);

    // its dot and HARMONY, a switch as the modules' titles are; the bar's
    // parts all 2·G apart as seen (from the dot's edge, not its glow):
    // dot, title, menu, interval bar
    let t = switch_title(ui, "Harmony", o.x, mid, Align2::LEFT_CENTER, DOT_R + 2.0 * G, &params.harmony, setter, "Harmony on", "Harmony off");

    // the menu, 2·G after the title, to Tuning's right padding
    let source = Rect::from_min_max(Pos2::new(t.right() + 2.0 * G, top), Pos2::new(tuning.right - G, top + H));
    let from_midi = params.harmony_source.value() == crate::HarmonySourceParam::Midi;
    const SOURCES: [&str; 2] = ["Scale", "MIDI"];
    if let Some(i) = select_faded(ui, source, SOURCES[from_midi as usize], &SOURCES, Some(from_midi as usize), "harmony-source", dim) {
        set_normalized(setter, &params.harmony_source, i as f32);
    }

    // the three small knobs, each centred in a cell as wide as the Limit
    // column: Width's is Limit, Blend's Output, Human's just left of Output
    let cell_w = limit.width();
    let cells = [output.left - cell_w, output.left, limit.left];
    let knobs: [(&FloatParam, &str); 3] = [(&params.voice_humanize, "Human"), (&params.blend, "Blend"), (&params.width, "Width")];
    let mut human_left = 0.0;
    for (i, ((param, label), cell)) in knobs.into_iter().zip(cells).enumerate() {
        let value = param.normalized_value_to_string(param.unmodulated_normalized_value(), true);
        let w = small_knob_width(ui, label, &value);
        let left = cell + cell_w / 2.0 - w / 2.0;
        if i == 0 {
            human_left = left;
        }
        small_knob(ui, Pos2::new(left, mid), param, label, setter, dim);
    }

    // G after the menu to Tone's right edge, the line between Tone and
    // Dynamics above: the interval bar (from the scale) or Latch (from MIDI)
    let from = source.right() + G;
    let to = tone.right;

    // how many voices may sing: G after the interval bar to G before
    // Human's arc as seen (its stroke reaches half its width past the arc)
    let arc_edge = human_left - SMALL_ARC_STROKE / 2.0;
    let voices_box = Rect::from_min_max(Pos2::new(to + G, top), Pos2::new(arc_edge - G, top + H));
    voices(ui, voices_box, params, setter, fade);

    if from_midi {
        let latch = Rect::from_min_size(Pos2::new(from, top), Vec2::new(grid::K - 2.0 * GT, H));
        let lit = params.harmony_latch.value();
        let response = ui
            .interact(latch, ui.id().with("latch"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip("Latch: the voices keep the last chord after you let go of the keys, until you play the next. Off: they stop on release."));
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
    } else {
        // the steps that sing; when the order can't be read this frame, as lit
        let sounding = params.sounding_steps().unwrap_or_else(|| params.lit_steps());
        interval_bar(ui, Rect::from_min_max(Pos2::new(from, top), Pos2::new(to, top + H)), params, setter, sounding, fade);
    }
}

/// The Voices box: ◀ n ▶. The arrows step it; the number opens a list of
/// every choice. With the pointer on the box, Tab on it or its list open,
/// the keys 1 to 8 choose directly (a number has nothing to filter) and
/// the arrow keys step it as through its list: → ↓ up, ← ↑ down. Enter
/// opens the list when Tab is on it.
fn voices(ui: &mut egui::Ui, rect: Rect, params: &FigaroParams, setter: &ParamSetter, fade: impl Fn(Color32) -> Color32) {
    let param = &params.harmony_voices;
    let max = figaro_dsp::harmony::MAX_VOICES as i32;
    let n = param.value();
    let hint = "Voices: how many sing at once. Light more steps (or hold more notes) than this, and the ones taken up longest ago go quiet. Keys 1-8 choose, arrows step.";
    let by = stepper_at(ui, rect, &n.to_string(), value_font(13.5), "harmony-voices", hint, &fade);
    let stop = keys::Stop::new(ui, ui.id().with("harmony-voices-box"), rect, ui.rect_contains_pointer(rect));
    stop.outline(ui, rect, 4);
    let focused = stop.focused;
    let mut wanted = (by != 0.0).then(|| n + by as i32);

    // the number, between the arrows: a list of every choice
    let arrow_w = (rect.width() / 3.0).min(26.0);
    let number = Rect::from_min_max(Pos2::new(rect.left() + arrow_w, rect.top()), Pos2::new(rect.right() - arrow_w, rect.bottom()));
    let response = ui
        .interact(number, ui.id().with("harmony-voices-number"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip(hint));
    if response.hovered() {
        hover_outline(ui, number, 0);
        ui.painter().text(number.center(), Align2::CENTER_CENTER, n.to_string(), value_font(13.5), Color32::WHITE);
    }
    let popup_id = ui.id().with("harmony-voices-popup");
    // its digits and arrows are its own (below): only Enter or Space start
    let open_key = stop.start(ui, |_| false).is_some();
    if response.clicked() || open_key {
        keys::toggle_list(ui, popup_id, String::new());
    }
    popup(ui.ctx(), popup_id, rect, rect.width(), true, |ui| {
        for v in 1..=max {
            if ui.selectable_label(v == n, egui::RichText::new(v.to_string()).font(value_font(13.5))).clicked() {
                wanted = Some(v);
            }
        }
    });

    // keys, while the pointer is on the box or its list is open
    let open = ui.memory(|m| m.is_popup_open(popup_id));
    let on_box = ui.rect_contains_pointer(rect);
    if (on_box || open || focused) && !keys::typing(ui.ctx()) {
        ui.input(|i| {
            for (k, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8].into_iter().enumerate() {
                if i.key_pressed(key) && (k as i32) < max {
                    wanted = Some(k as i32 + 1);
                }
            }
            if i.key_pressed(egui::Key::ArrowDown) || i.key_pressed(egui::Key::ArrowRight) {
                wanted = Some(n + 1);
            }
            if i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowLeft) {
                wanted = Some(n - 1);
            }
            if open && i.key_pressed(egui::Key::Escape) {
                wanted = Some(n);
            }
        });
        if open && wanted.is_some() {
            ui.memory_mut(|m| m.close_popup());
        }
    }
    if let Some(v) = wanted.map(|v| v.clamp(1, max)).filter(|&v| v != n) {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, v);
        setter.end_set_parameter(param);
    }
}

/// The steps that can have a voice, as one bar: an octave, 7th … 2nd below,
/// a thin line for the sung note, then a 2nd … octave above, the steps
/// sharing the width equally. The steps with a voice are lit; lit ones
/// past Voices (not in `sounding`) are lit dimmer: chosen, but muted.
fn interval_bar(ui: &mut egui::Ui, rect: Rect, params: &FigaroParams, setter: &ParamSetter, sounding: u16, fade: impl Fn(Color32) -> Color32) {
    // the sung note's line: two screen pixels of the accent, with two of
    // the bar's dark either side, so it still shows between two lit steps
    let px = 1.0 / pixels(ui);
    let stem_w = 6.0 * px;
    let steps = params.harmony_steps();
    let n = steps.len() / 2; // a side
    let cell = (rect.width() - stem_w) / steps.len() as f32;
    let p = ui.painter();
    p.rect_filled(rect, 4.0, fade(theme::FIELD));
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
        let response = ui
            .interact(r, ui.id().with(("step", i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tip(hint));
        let first = i == 0;
        let last = i + 1 == steps.len();
        let corners = egui::CornerRadius {
            nw: if first { 4 } else { 0 },
            sw: if first { 4 } else { 0 },
            ne: if last { 4 } else { 0 },
            se: if last { 4 } else { 0 },
        };
        let painter = ui.painter();
        if muted && !response.hovered() {
            painter.rect_filled(r, corners, fade(muted_fill()));
        } else if lit || response.hovered() {
            painter.rect_filled(r, corners, lit_fill(lit, response.hovered(), &fade));
        }
        if i != 0 && i != n {
            let w = hairline(ui);
            let line = Rect::from_min_max(Pos2::new(r.left(), r.top()), Pos2::new(r.left() + w, r.bottom()));
            painter.rect_filled(line, 0.0, fade(theme::LINE));
        }
        let color = if muted && !response.hovered() {
            fade(theme::TEXT)
        } else if lit {
            fade(theme::BG)
        } else if response.hovered() {
            Color32::WHITE
        } else {
            fade(theme::DIM)
        };
        painter.text(r.center(), Align2::CENTER_CENTER, interval.to_string(), value_font(12.5), color);
        if response.hovered() && !lit {
            hovered = Some((r, corners));
        }
        if response.clicked() {
            setter.begin_set_parameter(step);
            setter.set_parameter(step, !lit);
            setter.end_set_parameter(step);
        }
        x += cell;
    }
    ui.painter().rect_filled(stem, 0.0, fade(theme::FIELD));
    ui.painter().rect_filled(stem.shrink2(Vec2::new(2.0 * px, 0.0)), 0.0, fade(theme::ACCENT));
    ui.painter().rect_stroke(snap(ui, rect), 4.0, Stroke::new(hairline(ui), fade(theme::LINE)), StrokeKind::Inside);
    if let Some((r, corners)) = hovered {
        hover_outline(ui, r, corners);
    }
}

/// A lit harmony step that is muted (past Voices): the accent, toned down
/// toward the bar's field.
fn muted_fill() -> Color32 {
    mix(theme::ACCENT, theme::FIELD, 0.4)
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

/// How wide [`small_knob`] draws: the arc, the gap, and the wider of its
/// value (as shown now) and label.
fn small_knob_width(ui: &egui::Ui, label: &str, value: &str) -> f32 {
    let mut job = LayoutJob::default();
    job.append(&label.to_uppercase(), 0.0, TextFormat { font_id: label_font(10.5), extra_letter_spacing: 1.2, ..Default::default() });
    let label_w = ui.fonts(|f| f.layout_job(job)).size().x;
    let value_w = ui.fonts(|f| f.layout_no_wrap(value.into(), value_font(13.0), theme::TEXT)).size().x;
    SMALL_ARC + GT + label_w.max(value_w)
}

/// A small knob's arc, across, and its stroke's width.
const SMALL_ARC: f32 = 22.0;
const SMALL_ARC_STROKE: f32 = 3.0;

/// A small knob for the bar: its arc at `left_mid`, its value and label
/// beside it. Handled like the big knobs.
fn small_knob<P: Param>(ui: &mut egui::Ui, left_mid: Pos2, param: &P, label: &str, setter: &ParamSetter, dim: bool) {
    let r = SMALL_ARC / 2.0;
    let value_now = param.normalized_value_to_string(param.unmodulated_normalized_value(), true);
    let rect = Rect::from_min_size(Pos2::new(left_mid.x, left_mid.y - H / 2.0), Vec2::new(small_knob_width(ui, label, &value_now), H));
    let id = ui.id().with(("small-knob", label));
    let (hot, start, focused) = knob_input(ui, rect, id, param, setter);
    let value_rect = Rect::from_min_size(Pos2::new(left_mid.x + 2.0 * r + GT - 4.0, left_mid.y - 15.0), Vec2::new(48.0, 16.0));
    let typing = type_value(ui, value_rect, id, param, setter, egui::Align::Min, start);

    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let v = param.unmodulated_normalized_value();
    let c = Pos2::new(left_mid.x + r, left_mid.y);
    let (start, span) = (std::f32::consts::PI * 0.75, std::f32::consts::PI * 1.5);
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        (0..=24).map(|i| from + (to - from) * i as f32 / 24.0).map(|a| c + Vec2::angled(a) * r).collect()
    };
    let p = ui.painter();
    p.add(Shape::line(arc(start, start + span), Stroke::new(SMALL_ARC_STROKE, fade(theme::LINE))));
    if v > 0.001 {
        p.add(Shape::line(arc(start, start + span * v), Stroke::new(SMALL_ARC_STROKE, fade(theme::ACCENT))));
    }
    p.circle_filled(c, r - 6.0, fade(theme::KNOB_FACE));
    let a = start + span * v;
    p.line_segment([c + Vec2::angled(a) * (r - 10.0), c + Vec2::angled(a) * (r - 6.0)], Stroke::new(1.5_f32, fade(theme::TEXT)));

    let x = left_mid.x + 2.0 * r + GT;
    // the outline's extent takes the value's place as it's shown, typed
    // into or not, so it keeps its size while a value is typed
    let value = param.normalized_value_to_string(v, true);
    let value_at = Align2::LEFT_TOP.anchor_size(Pos2::new(x, left_mid.y - 14.0), text_size(ui, &value, value_font(13.0)));
    let drawn = Rect::from_center_size(c, Vec2::splat(SMALL_ARC + SMALL_ARC_STROKE)).union(value_at);
    if !typing {
        // hover isn't dimmed with the bar: it shows the knob can be turned
        let color = if hot { knob_value_color(true) } else { fade(knob_value_color(false)) };
        p.text(value_at.min, Align2::LEFT_TOP, value, value_font(13.0), color);
    }
    let label_color = if hot { knob_label_color(true) } else { fade(knob_label_color(false)) };
    // the label as far under the value as a big knob's (16), the pair
    // centred on the bar
    let drawn = drawn.union(spaced(ui, &label.to_uppercase(), label_font(10.5), label_color, 1.2, Pos2::new(x, left_mid.y + 2.0), Align2::LEFT_TOP));
    if focused {
        focus_outline(ui, drawn);
    }
}

/// The size of `text` in `font`, on one line.
fn text_size(ui: &egui::Ui, text: &str, font: FontId) -> Vec2 {
    ui.fonts(|f| f.layout_no_wrap(text.to_string(), font, theme::TEXT).size())
}

/// Tab's outline around what a control draws (`drawn`), G clear of it.
fn focus_outline(ui: &egui::Ui, drawn: Rect) {
    hover_outline(ui, drawn.expand(G), 4);
}

// ---- the strip of knobs ------------------------------------------------------------------------

/// The Limit and Harmony dots' radius.
const DOT_R: f32 = 5.0;

fn strip(ui: &mut egui::Ui, o: Pos2, params: &FigaroParams, setter: &ParamSetter) {
    let cols = columns(o.x);
    let (top, bottom) = (o.y + grid::STRIP_Y, o.y + grid::BAR_LINE);
    {
        let p = ui.painter();
        p.line_segment([Pos2::new(o.x, top), Pos2::new(o.x + WIDTH, top)], Stroke::new(1.0_f32, theme::LINE));
        for c in &cols[..cols.len() - 1] {
            p.line_segment([Pos2::new(c.right, top), Pos2::new(c.right, bottom)], Stroke::new(1.0_f32, theme::LINE));
        }
    }
    let (row1, row2) = (o.y + grid::ROW1, o.y + grid::ROW2);
    let title_at = |c: Column| Pos2::new(c.left + G, o.y + grid::TITLE_Y);
    // knobs sit in their column's slots, left to right
    let at = |c: Column, i: usize, row: f32| Pos2::new(c.slot(i), row);
    let [tuning, vibrato, tone, dynamics, output, limit] = cols;

    title(ui, "Tuning", title_at(tuning));
    knob(ui, at(tuning, 0, row1), &params.amount, "Amount", setter, false);
    knob(ui, at(tuning, 1, row1), &params.retune_ms, "Retune", setter, false);
    knob(ui, at(tuning, 2, row1), &params.naturalness, "Natural", setter, false);
    knob(ui, at(tuning, 0, row2), &params.humanize, "Humanize", setter, false);
    knob(ui, at(tuning, 1, row2), &params.flex, "Flex", setter, false);

    // Vibrato: an added vibrato (its dot, Rate, Depth, Onset) and how much
    // of the singer's own is kept
    switch_title(ui, "Vibrato", vibrato.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, &params.vibrato_on, setter, "Vibrato on: added on top of the tuned pitch", "Vibrato off");
    let off = !params.vibrato_on.value();
    knob(ui, at(vibrato, 0, row1), &params.vibrato_rate, "Rate", setter, off);
    knob(ui, at(vibrato, 1, row1), &params.vibrato_depth, "Depth", setter, off);
    knob(ui, at(vibrato, 0, row2), &params.vibrato_onset, "Onset", setter, off);
    knob(ui, at(vibrato, 1, row2), &params.vibrato, "Keep", setter, false);

    switch_title(ui, "Tone", tone.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, &params.tone, setter, "Tone on", "Tone off: gate, smoothing and diction bypassed");
    let off = !params.tone.value();
    knob(ui, at(tone, 0, row1), &params.gate, "Gate", setter, off);
    knob(ui, at(tone, 1, row1), &params.smooth, "Smooth", setter, off);
    knob(ui, at(tone, 0, row2), &params.consonants, "Diction", setter, off);

    switch_title(ui, "Dynamics", dynamics.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, &params.dynamics, setter, "Dynamics on", "Dynamics off: the compressor bypassed");
    let off = !params.dynamics.value();
    knob(ui, at(dynamics, 0, row1), &params.comp_threshold, "Thresh", setter, off);
    knob(ui, at(dynamics, 1, row1), &params.comp_ratio, "Ratio", setter, off);
    knob(ui, at(dynamics, 0, row2), &params.comp_attack, "Attack", setter, off);
    knob(ui, at(dynamics, 1, row2), &params.comp_release, "Release", setter, off);

    title(ui, "Output", title_at(output));
    knob(ui, at(output, 0, row1), &params.mix, "Mix", setter, false);
    knob(ui, at(output, 0, row2), &params.output_gain, "Gain", setter, false);

    switch_title(ui, "Limit", limit.left, o.y + grid::TITLE_Y, Align2::LEFT_TOP, grid::GLOW + G, &params.limiter, setter, "Limit on: peaks never pass the ceiling", "Limit off");
    let on = params.limiter.value();
    knob(ui, at(limit, 0, row1), &params.ceiling, "Ceiling", setter, !on);
}

/// A module's title with its on/off dot in front: the dot G from `left`
/// (a column's left edge, measured from the dot's glow), the title G after
/// it (`gap` from the dot's centre), placed at `y` by `align` as other
/// titles are. Clicking either
/// switches the module; on hover the dot and the title light up. Returns
/// the title's rect.
fn switch_title(
    ui: &mut egui::Ui,
    text: &str,
    left: f32,
    y: f32,
    align: Align2,
    gap: f32,
    param: &BoolParam,
    setter: &ParamSetter,
    on_hint: &str,
    off_hint: &str,
) -> Rect {
    let on = param.value();
    let dot_x = left + G + grid::GLOW;
    let text = text.to_uppercase();
    let size = {
        let mut job = LayoutJob::default();
        job.append(&text, 0.0, TextFormat { font_id: label_font(11.0), extra_letter_spacing: 1.6, ..Default::default() });
        ui.fonts(|f| f.layout_job(job)).size()
    };
    let title = align.anchor_size(Pos2::new(dot_x + gap, y), size);
    let dot = Pos2::new(dot_x, title.center().y);
    let area = Rect::from_min_max(Pos2::new(dot.x - grid::GLOW, dot.y - grid::GLOW), Pos2::new(title.right(), dot.y + grid::GLOW));
    let response = ui
        .interact(area, ui.id().with(("switch-title", param.name())), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tip(if on { on_hint } else { off_hint }));
    let hovered = response.hovered();
    paint_dot(ui, dot, on, hovered);
    spaced(ui, &text, label_font(11.0), if hovered { hover_color() } else { theme::ACCENT }, 1.6, title.left_center(), Align2::LEFT_CENTER);
    if response.clicked() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, !on);
        setter.end_set_parameter(param);
    }
    title
}

/// A knob, centred on `top_centre.x` with its top at `top_centre.y`:
/// dragged up and down like a vertical slider (the arc only shows the
/// value), shift-drag for fine steps, double-click for the default.
fn knob<P: Param>(ui: &mut egui::Ui, top_centre: Pos2, param: &P, label: &str, setter: &ParamSetter, dim: bool) {
    let rect = Rect::from_min_size(Pos2::new(top_centre.x - grid::K / 2.0, top_centre.y), Vec2::new(grid::K, grid::R));
    let id = ui.id().with(("knob", label));
    let (hot, start, focused) = knob_input(ui, rect, id, param, setter);
    // as wide as the slot's content, so the field never reaches a neighbour's value
    let value = Rect::from_center_size(Pos2::new(top_centre.x, top_centre.y + grid::KNOB + 4.0), Vec2::new(grid::K - G - GT, 16.0));
    let typing = type_value(ui, value, id, param, setter, egui::Align::Center, start);
    let drawn = paint_knob(ui, top_centre, param, label, dim, typing, hot);
    if focused {
        focus_outline(ui, drawn);
    }
}

/// A knob's pointer and keys over `rect`: dragged (see [`turn`]), and,
/// under the pointer or reached with Tab, turned by the arrow keys (shift
/// for fine steps). Returns whether it's hot (lit: under the pointer,
/// turned or reached with Tab), and the text to start typing its value
/// with, if a key on a knob reached with Tab asks for that.
/// And whether Tab is on it: the knob then outlines what it draws (see
/// [`focus_outline`]).
fn knob_input<P: Param>(ui: &mut egui::Ui, rect: Rect, id: egui::Id, param: &P, setter: &ParamSetter) -> (bool, Option<String>, bool) {
    let hot = turn(ui, rect, id, param, setter);
    let stop = keys::Stop::new(ui, id, rect, hot);
    let focused = stop.focused;
    let (by, start) = (stop.turns(ui), stop.start(ui, keys::number));
    if by != 0 {
        let fine = ui.input(|i| i.modifiers.shift);
        let v = param.unmodulated_normalized_value();
        let to = if by > 0 { param.next_normalized_step(v, fine) } else { param.previous_normalized_step(v, fine) };
        set_normalized(setter, param, to);
    }
    (hot || focused, start, focused)
}

/// Click a knob's value to type one: Enter sets it, Escape or a click
/// elsewhere leaves it. `start` begins the typing from the keys: `""` with
/// the value selected, or else with that text. Returns whether the value
/// is being typed (the caller then doesn't draw it).
fn type_value<P: Param>(ui: &mut egui::Ui, rect: Rect, id: egui::Id, param: &P, setter: &ParamSetter, align: egui::Align, start: Option<String>) -> bool {
    let edit_id = id.with("typing");
    let typed: Option<String> = ui.memory(|m| m.data.get_temp(edit_id));
    let mut text = match typed {
        Some(text) => text,
        None => {
            let response = ui
                .interact(rect, id.with("value"), Sense::click())
                .on_hover_cursor(CursorIcon::Text)
                .on_hover_text(tip("Click to type a value"));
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
    let font = value_font(13.0);
    let unit = param.unit();
    let unit_w = ui.fonts(|f| f.layout_no_wrap(unit.to_string(), font.clone(), theme::TEXT).size().x);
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
            ui.visuals_mut().selection.bg_fill = mix(theme::ACCENT, theme::FIELD, 0.4);
            egui::TextEdit::singleline(&mut text)
                .id(edit_id)
                .font(font.clone())
                .text_color(theme::TEXT)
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
    ui.painter().text(Pos2::new(unit_x, output.galley_pos.y), Align2::LEFT_TOP, unit, font.clone(), theme::DIM);
    // behind the number and unit only, a margin either side
    let behind = Rect::from_min_max(Pos2::new(output.galley_pos.x - 4.0, rect.top()), Pos2::new(unit_x + unit_w + 4.0, rect.bottom()));
    ui.painter().set(background, Shape::rect_filled(behind, 2.0, ui.visuals().extreme_bg_color));
    let response = output.response;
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
/// Returns the rect of what it draws: the dial, the value (unless
/// typing) and the label.
fn paint_knob<P: Param>(ui: &mut egui::Ui, top_centre: Pos2, param: &P, label: &str, dim: bool, typing: bool, hot: bool) -> Rect {
    let fade = |c: Color32| if dim { c.gamma_multiply(0.35) } else { c };
    let v = param.unmodulated_normalized_value();
    let size = grid::KNOB;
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
    p.circle_filled(c, r - 7.0, fade(theme::KNOB_FACE));
    let a = start + span * v;
    p.line_segment([c + Vec2::angled(a) * (r - 14.0), c + Vec2::angled(a) * (r - 8.0)], Stroke::new(2.0_f32, fade(theme::TEXT)));

    // the value's place as it's shown, typed into or not (see small_knob)
    let value = param.normalized_value_to_string(v, true);
    let value_at = Align2::CENTER_TOP.anchor_size(Pos2::new(top_centre.x, top_centre.y + size - 3.0), text_size(ui, &value, value_font(13.0)));
    let drawn = Rect::from_center_size(c, Vec2::splat(2.0 * r + 4.0)).union(value_at);
    if !typing {
        // hover isn't dimmed (Ceiling with the Limiter off): the knob still turns
        let color = if hot { knob_value_color(true) } else { fade(knob_value_color(false)) };
        p.text(value_at.min, Align2::LEFT_TOP, value, value_font(13.0), color);
    }
    drawn.union(spaced(
        ui,
        &label.to_uppercase(),
        label_font(10.5),
        if hot { knob_label_color(true) } else { fade(knob_label_color(false)) },
        1.2,
        Pos2::new(top_centre.x, top_centre.y + size + 13.0),
        Align2::CENTER_TOP,
    ))
}
