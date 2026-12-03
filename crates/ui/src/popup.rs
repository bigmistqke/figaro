//! A popup under a control, at the window's scale.

use crate::look::Window;
use crate::paint::{design_clip, scaled};
use nih_plug_egui::egui::{self, Align2, Pos2, Rect, Vec2};

/// A popup under `anchor`, at the window's scale (egui's own popups don't
/// follow a scaled layer). It opens towards the window's middle: from the
/// anchor's left edge on the left half, its right edge on the right half,
/// and above the anchor in the lower half, so the window's edges don't cut
/// it off. It closes on a click outside it, or, with `close_on_click`, on
/// any click. Esc closes it and gives Tab's focus to `opener`, the
/// control that opened it. Open it with `toggle_popup(id)` (or
/// [`crate::toggle_list`]).
pub fn popup(ctx: &egui::Context, id: egui::Id, opener: egui::Id, anchor: Rect, min_width: f32, close_on_click: bool, add: impl FnOnce(&mut egui::Ui)) {
    if !ctx.memory(|m| m.is_popup_open(id)) {
        return;
    }
    if crate::focus::escaped(ctx) {
        ctx.memory_mut(|m| m.close_popup());
        crate::focus::focus_on(ctx, opener);
        return;
    }
    let window = Window::of(ctx);
    scaled(ctx, egui::LayerId::new(egui::Order::Foreground, id));
    let right = anchor.center().x > window.size.x / 2.0;
    let up = anchor.center().y > window.size.y / 2.0;
    let (pivot, at) = match (right, up) {
        (false, false) => (Align2::LEFT_TOP, anchor.left_bottom() + Vec2::new(0.0, 4.0)),
        (true, false) => (Align2::RIGHT_TOP, anchor.right_bottom() + Vec2::new(0.0, 4.0)),
        (false, true) => (Align2::LEFT_BOTTOM, anchor.left_top() - Vec2::new(0.0, 4.0)),
        (true, true) => (Align2::RIGHT_BOTTOM, anchor.right_top() - Vec2::new(0.0, 4.0)),
    };
    let shown = egui::Area::new(id).order(egui::Order::Foreground).pivot(pivot).fixed_pos(at).constrain(false).show(ctx, |ui| {
        design_clip(ui);
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            // `min_width` is the whole menu's, frame included: as wide as
            // the box it drops from, not wider by the padding
            let m = ui.style().spacing.menu_margin;
            ui.set_min_width((min_width - (m.left + m.right) as f32 - 2.0).max(0.0));
            // rows as wide as the popup: the whole row is the target, and
            // its highlight spans it
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), add);
        });
    });
    // where a click landed, in design units
    let click = ctx.input(|i| if i.pointer.any_click() { i.pointer.interact_pos() } else { None });
    if let Some(global) = click {
        let local = Pos2::new(global.x / window.scale, global.y / window.scale);
        let on_anchor = anchor.contains(local); // the anchor's own click toggles it
        if !on_anchor && (close_on_click || !shown.response.rect.contains(local)) {
            ctx.memory_mut(|m| m.close_popup());
        }
    }
}
