//! Widgets for a nih-plug plugin's window, drawn with egui by hand: knobs,
//! menus, steppers, buttons and switches, in one look ([`Theme`]) and at
//! one scale ([`Window`]).
//!
//! Every control that takes the keyboard is a [`Stop`]: Tab and Shift-Tab
//! move between them in reading order, the arrow keys step or turn the one
//! Tab is on or the pointer is over, and typing searches a menu or types a
//! knob's value. Every change goes through the host (begin, set, end), so
//! it is recorded, undoable and automatable like an edit made in the host.
//!
//! A window built on it:
//!
//! - once, when the window opens: [`install`], with the theme and fonts;
//! - each frame, before anything is drawn: [`begin_frame`];
//! - then the window lays out its widgets, in design units.

mod focus;
mod list;
mod look;
mod paint;
mod popup;
mod widgets;

pub use focus::{escaped, focus_on, group, letters, modal, number, typing, Stop};
pub use list::{as_typed, fuzzy, list_rows, note_query, toggle_list};
pub use look::{install, label_font, mix, value_font, Fonts, Theme, Window};
pub use paint::{
    caret, design_clip, fit, fit_end, DOT_GLOW, focus_outline, hairline, hover_outline, lit_fill, menu_label, paint_dot, pixels, scaled, snap,
    snap_x, spaced, text_size, tip, title, triangle, Dir, DOT_R,
};
pub use popup::popup;
pub use widgets::{button, toggle, value_field, Knob, Select, Stepper, Switch};

use nih_plug::prelude::{Param, ParamSetter};
use nih_plug_egui::egui;

/// Before the window is drawn, each frame: the look and scale for the
/// widgets, the window's own layer scaled, and Tab's focus moved.
pub fn begin_frame(ctx: &egui::Context, theme: &Theme, window: Window) {
    look::store(ctx, theme, window);
    scaled(ctx, egui::LayerId::background());
    focus::begin_frame(ctx);
}

/// Sets `param` to `normalized` as one edit in the host.
pub fn set_normalized<P: Param>(setter: &ParamSetter, param: &P, normalized: f32) {
    setter.begin_set_parameter(param);
    setter.set_parameter_normalized(param, normalized);
    setter.end_set_parameter(param);
}

/// Sets `param` to `value` as one edit in the host.
pub fn set<P: Param>(setter: &ParamSetter, param: &P, value: P::Plain) {
    setter.begin_set_parameter(param);
    setter.set_parameter(param, value);
    setter.end_set_parameter(param);
}
