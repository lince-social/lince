//! The workspace toolbar at the bottom left of each output and its corner mark (parity CC, EM1):
//! the Edit mode toggle, always first, then the camera controls and the zoom percentage.
//!
//! Both are pinned to the screen's bottom-left at their own sizes (`Workspace::defaults`). Their
//! boxes are their bodies in edit mode only (`look::edit_body`, stage DS-38): there a press between
//! the controls selects and moves the element, while outside edit mode the gaps pass the pointer
//! through to the canvas. The Stage shows the toolbar while the corner or the toolbar is pointed at
//! and for a second after, in edit mode, and while the keyboard is inside it (`World::reveal`); its
//! camera actions are the Stage's, set at once. Every toolbar control names itself in a tooltip
//! anchored to it (CC12).

use lince_controls::look::{self, INK};
use crate::model::{Model, Setting, Op};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{rgba, Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{CameraOp, ItemId};
use lince_content::world::{BodyHit, Builder, World};
use std::rc::Rc;
use std::sync::Arc;

/// Padding of the toolbar's row.
pub const PAD: f32 = 4.0;
/// Height of every toolbar control.
pub const CONTROL_H: f32 = 40.0;
/// Width of the Edit mode toggle.
pub const EDIT_W: f32 = 120.0;
/// The toolbar's row, padding included: the edit panel ends [`crate::edit::GAP`] above it.
pub const ROW_H: f32 = CONTROL_H + 2.0 * PAD;
/// The corner mark's square.
pub const CORNER: f32 = 22.0;
/// The toolbar's default box when pinned: the row with its padding, room for every control.
pub const SIZE: [f32; 2] = [760.0, ROW_H];
/// The zoom steps of the zoom buttons (CC16).
pub const ZOOM_STEP: f64 = 1.2;

/// The accessible name of the Edit toggle while edit mode is off, and on (EM1).
pub const EDIT_OFF: &str = "Edit mode";
pub const EDIT_ON: &str = "Done editing";

/// The zoom as the percentage control shows it: two decimals below 1 %, one below 10 %, whole
/// numbers above (CC17).
pub fn zoom_text(zoom: f64) -> String {
    let p = zoom * 100.0;
    if p < 1.0 {
        format!("{p:.2}%")
    } else if p < 10.0 {
        format!("{p:.1}%")
    } else {
        format!("{}%", p.round())
    }
}

fn control(w: &mut World, parent: NodeIdx, width: Option<f32>) -> NodeIdx {
    let mut l = LayoutStyle { padding: [10.0, 0.0, 10.0, 0.0], ..LayoutStyle::row().h(Sizing::Fixed(CONTROL_H)).align(Align::Centre, Align::Centre) };
    if let Some(wd) = width {
        l.size[0] = Sizing::Fixed(wd);
    }
    w.node(parent, NodeKind::Box, l, look::control_visual())
}

/// The toolbar's builder: the Edit toggle first, then the camera controls, which act on the canvas
/// under the screen the toolbar is pinned to (`World::camera`); the percentage shows the zoom of
/// the canvas of Stage workspace `workspace`.
pub fn toolbar(model: Rc<Model>, edit: Signal<bool>, workspace: u8) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        // The row sits at the bottom-left of the usable rectangle.
        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).align(Align::Start, Align::End));
        // The toolbar's box is its body in edit mode only (stage DS-38): there a press between its
        // controls selects and moves it and its edges resize it; outside edit mode the gaps show
        // the canvas and pass the pointer through. Its controls lie above and keep their presses.
        look::edit_body(w, root);
        let row = w.node(root, NodeKind::Box, LayoutStyle { padding: [PAD; 4], max: [f32::INFINITY, ROW_H], ..LayoutStyle::row().gap(6.0).align(Align::Start, Align::Centre) }, Visual::NONE);
        w.semantics(row, Semantics { role: Role::Group, name: Some("Workspace controls".into()), ..Default::default() });
        // Edit mode: its name and caption follow the mode (EM1); a press asks the Stage. Every
        // control names itself in a tooltip anchored to it, with no time limit (CC12).
        let toggle = control(w, row, Some(EDIT_W));
        look::tip_label(w, toggle, LayoutStyle::default(), look::text(look::BODY, INK), true, move |w| Arc::from(if w.get(edit) { EDIT_ON } else { EDIT_OFF }));
        look::make_button(w, toggle, None, move |w| {
            let on = w.peek(edit).unwrap_or(false);
            w.set_edit_mode(!on);
        });
        // Leaving edit mode gives the keyboard back to the toggle (EM10).
        let mut was = w.untrack(|w| w.get(edit));
        w.effect(move |w| {
            let on = w.get(edit);
            if was && !on {
                w.untrack(|w| w.set_focus(Some(toggle)));
            }
            was = on;
        });
        // Tiling, then the camera controls (CC11, CC14).
        let m = model.clone();
        let tiling = control(w, row, None);
        look::tip_label(w, tiling, LayoutStyle::default(), look::text(look::BODY, INK), true, move |w| Arc::from(if w.with(m.settings, |s| s.tiling) { "Tiling on" } else { "Tiling off" }));
        let m = model.clone();
        look::make_button(w, tiling, None, move |w| {
            let on = m.settings_now(w).tiling;
            m.push(Op::Set(Setting::Tiling(!on)));
        });
        for (label, name, op) in [("Recenter", "Recenter", CameraOp::Recenter), ("Bring here", "Bring Sands here", CameraOp::BringHere), ("−", "Zoom out", CameraOp::Zoom(1.0 / ZOOM_STEP))] {
            let b = control(w, row, None);
            w.label(b, LayoutStyle::default(), look::text(look::BODY, INK), label);
            look::make_button(w, b, Some(name.into()), move |w| w.camera(item, op));
            look::tip(w, b, name, true);
        }
        let m = model.clone();
        let pct = control(w, row, Some(72.0));
        w.bound_label(pct, LayoutStyle::default(), look::text(look::BODY, INK), move |w| zoom_text(w.with(m.zooms, |z| z.get(&workspace).copied().unwrap_or(1.0))).into());
        look::make_button(w, pct, Some(RESET_ZOOM.into()), move |w| w.camera(item, CameraOp::ResetZoom));
        look::tip(w, pct, RESET_ZOOM, true);
        let b = control(w, row, None);
        w.label(b, LayoutStyle::default(), look::text(look::BODY, INK), "+");
        look::make_button(w, b, Some("Zoom in".into()), move |w| w.camera(item, CameraOp::Zoom(ZOOM_STEP)));
        look::tip(w, b, "Zoom in", true);
    })
}

/// The zoom percentage's name (CC14).
pub const RESET_ZOOM: &str = "Reset zoom to 100%";

/// The corner mark's builder: a small mark at the bottom-left corner, a button "Show controls"
/// in the Tab order (CC1–CC3). Its colour and transparency are theme tokens.
pub fn corner(colour: u32) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root: NodeIdx| {
        if let Some(it) = w.items.get_mut(&item) {
            it.body = BodyHit::None;
        }
        w.set_layout(root, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).align(Align::Start, Align::End));
        // Its body in edit mode, as every default element has (stage DS-38); the mark's button
        // covers the corner (CC3), so in edit mode it moves with a right drag or Mod + drag.
        look::edit_body(w, root);
        let mark = w.node(root, NodeKind::Box, LayoutStyle { padding: [2.0, 2.0, 2.0, 2.0], ..LayoutStyle::default().fixed(CORNER, CORNER) }, Visual::NONE);
        w.node(mark, NodeKind::Box, LayoutStyle::default().fixed(CORNER - 4.0, CORNER - 4.0), Visual { fill: colour, radius: 2.0, ..Visual::NONE });
        look::make_button(w, mark, Some("Show controls".into()), |_w| {});
    })
}

/// The corner mark's default colour (CC2: "#646470" in the light scheme).
pub const CORNER_COLOUR: u32 = rgba(100, 100, 112, 255);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_zoom_percentage_has_two_one_or_no_decimals() {
        assert_eq!(zoom_text(0.0001), "0.01%");
        assert_eq!(zoom_text(0.05), "5.0%");
        assert_eq!(zoom_text(1.2), "120%");
        assert_eq!(zoom_text(3.0), "300%");
    }
}
