//! The look: colours and spacing ([`Theme`]), the window's size and scale
//! ([`Window`]), and the two fonts.

use nih_plug_egui::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Id, Stroke, Vec2};
use std::sync::Arc;

/// Colours and spacing, in design units. Plain values, so a plugin can
/// declare its own as a constant (and build its layout's grid from it).
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// The window's background.
    pub bg: Color32,
    /// Dialogs and popups.
    pub panel: Color32,
    /// Inside a box: a menu, a stepper, a button, a typed value.
    pub field: Color32,
    /// Edges and dividers, and a knob's empty arc.
    pub line: Color32,
    pub text: Color32,
    /// Labels, and text that's off.
    pub dim: Color32,
    /// Titles, lit things, a knob's arc.
    pub accent: Color32,
    pub knob_face: Color32,
    /// The gap between neighbours; also how far Tab's outline stays clear
    /// of what a knob draws.
    pub gap: f32,
    /// The tight gap, inside a group.
    pub tight: f32,
    /// Every box, menu, switch and button's height.
    pub control: f32,
    /// A knob's diameter.
    pub knob: f32,
    /// A knob's slot: its width with the space around it.
    pub knob_slot: f32,
    /// A small knob's arc, across, and its stroke.
    pub small_knob: f32,
    pub small_knob_stroke: f32,
}

impl Theme {
    /// Dark grey with a light blue.
    pub const DARK: Theme = Theme {
        bg: Color32::from_rgb(0x17, 0x18, 0x1b),
        panel: Color32::from_rgb(0x1f, 0x21, 0x25),
        field: Color32::from_rgb(0x12, 0x13, 0x16),
        line: Color32::from_rgb(0x2c, 0x2f, 0x35),
        text: Color32::from_rgb(0xd9, 0xdc, 0xe1),
        dim: Color32::from_rgb(0x7d, 0x82, 0x8c),
        accent: Color32::from_rgb(0x7c, 0xc4, 0xff),
        knob_face: Color32::from_rgb(0x25, 0x28, 0x2d),
        gap: 6.0,
        tight: 4.0,
        control: 28.0,
        knob: 48.0,
        knob_slot: 66.0,
        small_knob: 22.0,
        small_knob_stroke: 3.0,
    };

    /// The theme the window was begun with this frame.
    pub fn of(ctx: &egui::Context) -> Theme {
        ctx.data(|d| d.get_temp(theme_id())).unwrap_or(Theme::DARK)
    }

    /// A knob's row: the knob, its value under the open arc, its label.
    pub const fn knob_row(&self) -> f32 {
        self.knob + 23.0
    }

    /// A module's on/off dot's radius: the gap.
    pub const fn dot_r(&self) -> f32 {
        self.gap
    }

    /// The dot's glow's radius when on: its edge, for spacing.
    pub const fn dot_glow(&self) -> f32 {
        self.gap + 3.0
    }

    /// Under the pointer: white with a touch of the accent.
    pub fn hover(&self) -> Color32 {
        mix(self.accent, Color32::WHITE, 0.25)
    }

    /// The pointer's and Tab's outline: the accent lightened, softer than
    /// white.
    pub fn ring(&self) -> Color32 {
        mix(self.accent, Color32::WHITE, 0.6)
    }

    /// `c`, faded when `dim` (a control whose module is off).
    pub fn fade(&self, c: Color32, dim: bool) -> Color32 {
        if dim {
            c.gamma_multiply(0.35)
        } else {
            c
        }
    }

    /// A knob's value: a little below the text, white while it's hot.
    pub fn knob_value(&self, hot: bool) -> Color32 {
        if hot {
            Color32::WHITE
        } else {
            mix(self.text, self.dim, 0.75)
        }
    }

    /// A knob's label: grey, lighter (still below the value) while it's hot.
    pub fn knob_label(&self, hot: bool) -> Color32 {
        if hot {
            mix(self.text, self.dim, 0.8)
        } else {
            self.dim
        }
    }
}

/// The window's layout size, in design units, and how big it's drawn:
/// design units to points. Every layer (the window, its menus and
/// dialogs) is scaled by it, input included.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub size: Vec2,
    pub scale: f32,
}

impl Window {
    /// The window the frame was begun with.
    pub fn of(ctx: &egui::Context) -> Window {
        ctx.data(|d| d.get_temp(window_id())).unwrap_or(Window { size: Vec2::splat(400.0), scale: 1.0 })
    }

    /// Its size in points, for the editor's state.
    pub fn points(&self) -> (u32, u32) {
        ((self.size.x * self.scale).round() as u32, (self.size.y * self.scale).round() as u32)
    }
}

fn theme_id() -> Id {
    Id::new("plugin-ui-theme")
}

fn window_id() -> Id {
    Id::new("plugin-ui-window")
}

pub(crate) fn store(ctx: &egui::Context, theme: &Theme, window: Window) {
    ctx.data_mut(|d| {
        d.insert_temp(theme_id(), *theme);
        d.insert_temp(window_id(), window);
    });
}

/// The two faces: one for labels, one for values (best monospaced, so
/// numbers don't jump while a knob turns).
pub struct Fonts {
    pub label: &'static [u8],
    pub value: &'static [u8],
}

pub fn label_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("label".into()))
}

pub fn value_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("value".into()))
}

/// When the window opens: the fonts, and egui's own widgets (dialogs,
/// list rows, tooltips) in the theme's colours.
pub fn install(ctx: &egui::Context, theme: &Theme, fonts: Fonts) {
    let mut defs = FontDefinitions::default();
    defs.font_data.insert("label".into(), Arc::new(FontData::from_static(fonts.label)));
    defs.font_data.insert("value".into(), Arc::new(FontData::from_static(fonts.value)));
    defs.families.insert(FontFamily::Name("label".into()), vec!["label".into()]);
    defs.families.insert(FontFamily::Name("value".into()), vec!["value".into()]);
    defs.families.entry(FontFamily::Proportional).or_default().insert(0, "label".into());
    defs.families.entry(FontFamily::Monospace).or_default().insert(0, "value".into());
    ctx.set_fonts(defs);

    let mut style = (*ctx.style()).clone();
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = theme.bg;
    v.window_fill = theme.panel;
    v.extreme_bg_color = theme.field;
    v.selection.bg_fill = theme.accent;
    v.selection.stroke = Stroke::new(1.0_f32, theme.bg);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, theme.line);
    v.widgets.inactive.weak_bg_fill = theme.field;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, theme.line);
    v.widgets.hovered.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, theme.ring());
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    v.widgets.active.weak_bg_fill = Color32::TRANSPARENT;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, theme.ring());
    v.widgets.active.corner_radius = egui::CornerRadius::same(4);
    v.window_stroke = Stroke::new(1.0_f32, theme.line);
    // tooltips wrap instead of running across the window
    style.spacing.tooltip_width = 220.0;
    ctx.set_style(style);
    // the widgets have it from the first frame, even before begin_frame
    ctx.data_mut(|d| d.insert_temp(theme_id(), *theme));
}

/// `a` mixed into `b` by `t` (0 = all `b`), opaque.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}
