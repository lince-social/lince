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
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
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

/// The accessible name of the Edit toggle while edit mode is off, and on (EM1), in English: what
/// is shown is `look::tr(look::Tr::EditMode)` and `DoneEditing`, in the interface's language.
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

/// The toolbar's controls after the Edit toggle, in order, each with its width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Tiling,
    Recenter,
    /// Flat or 3D: the workspace's view (`Op::SetSpatial`).
    View,
    BringHere,
    ZoomOut,
    Percent,
    ZoomIn,
    /// Focus / Unfocus: the Stage's `focus.toggle` (`command::FOCUS_TOGGLE`).
    Focus,
}

/// The controls after the Edit toggle and their widths.
pub const CONTROLS: [(Control, f32); 8] = [(Control::Tiling, 96.0), (Control::Recenter, 92.0), (Control::View, 60.0), (Control::BringHere, 104.0), (Control::ZoomOut, 40.0), (Control::Percent, 72.0), (Control::ZoomIn, 40.0), (Control::Focus, 64.0)];
/// Between two controls of the row.
pub const GAP: f32 = 6.0;
/// The "More controls" button, which opens the controls that do not fit.
pub const MORE_W: f32 = 48.0;
pub const MORE: &str = "More controls";

/// How many of [`CONTROLS`] fit after the Edit toggle in a toolbar `width` wide: all of them, or
/// as many as leave room for "More controls" (the Edit toggle always shows).
pub fn fitting(width: f32) -> usize {
    let room = width - 2.0 * PAD - EDIT_W;
    let all: f32 = CONTROLS.iter().map(|(_, w)| GAP + w).sum();
    if all <= room {
        return CONTROLS.len();
    }
    let mut used = GAP + MORE_W;
    let mut k = 0;
    for (_, w) in CONTROLS {
        if used + GAP + w > room {
            break;
        }
        used += GAP + w;
        k += 1;
    }
    k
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
        look::tip_label(w, toggle, LayoutStyle::default(), look::text(look::BODY, INK), true, move |w| Arc::from(if w.get(edit) { look::tr(look::Tr::DoneEditing) } else { look::tr(look::Tr::EditMode) }));
        look::make_button(w, toggle, None, move |w| {
            let on = w.peek(edit).unwrap_or(false);
            w.set_edit_mode(!on);
        });
        // Opening and leaving edit mode only navigates: usable while the tutorial gates (TU26).
        w.set_navigates(toggle, true);
        // Leaving edit mode gives the keyboard back to the toggle (EM10).
        let mut was = w.untrack(|w| w.get(edit));
        w.effect(move |w| {
            let on = w.get(edit);
            if was && !on {
                w.untrack(|w| w.set_focus(Some(toggle)));
            }
            was = on;
        });
        // Tiling, then the camera controls (CC11, CC14), as many as the toolbar's width holds;
        // the others behind "More controls" (a narrow output: the Stage keeps a pinned box inside
        // the usable rectangle). Rebuilt only when the number that fits changes.
        let rest = w.node(row, NodeKind::Box, LayoutStyle::row().gap(GAP).align(Align::Start, Align::Centre), Visual::NONE);
        let fit = w.memo(move |w| fitting(w.item_size(item)[0]));
        let m = model.clone();
        w.effect(move |w| {
            let k = w.read(fit);
            w.untrack(|w| {
                for &(c, width) in &CONTROLS[..k] {
                    make_control(w, rest, c, Some(width), &m, item, workspace);
                }
                if k < CONTROLS.len() {
                    let more = control(w, rest, Some(MORE_W));
                    w.label(more, LayoutStyle::default(), look::text(look::BODY, INK), "…");
                    let m2 = m.clone();
                    look::make_button(w, more, Some(MORE.into()), move |w| open_more(w, more, k, &m2, item, workspace));
                    w.set_navigates(more, true);
                    look::tip(w, more, MORE, true);
                }
            });
        });
    })
}

/// Builds toolbar control `c` under `parent` (`width`: fixed, else its natural width).
fn make_control(w: &mut World, parent: NodeIdx, c: Control, width: Option<f32>, m: &Rc<Model>, item: ItemId, workspace: u8) -> NodeIdx {
    match c {
        Control::Tiling => {
            let tiling = control(w, parent, width);
            let m1 = m.clone();
            look::tip_label(w, tiling, LayoutStyle::default(), look::text(look::BODY, INK), true, move |w| Arc::from(if w.with(m1.settings, |s| s.tiling) { look::tr(look::Tr::TilingOn) } else { look::tr(look::Tr::TilingOff) }));
            let m2 = m.clone();
            look::make_button(w, tiling, None, move |w| {
                let on = m2.settings_now(w).tiling;
                m2.push(Op::Set(Setting::Tiling(!on)));
            });
            tiling
        }
        Control::View => {
            let view = control(w, parent, width);
            let m1 = m.clone();
            look::make_button(w, view, Some(VIEW_3D.into()), move |w| {
                let spatial = w.untrack(|w| m1.is_spatial(w, workspace));
                m1.push(Op::SetSpatial { workspace, spatial: !spatial });
            });
            // The caption names what a press shows, as a map's 3D button does ("3D" while the
            // workspace is flat, "Flat" while it shows in 3D); its name and tooltip say it whole.
            // One computation keeps the three; only text changes, so the hit map is not rebuilt.
            look::tip(w, view, VIEW_3D, true);
            let m2 = m.clone();
            w.bound_label(view, LayoutStyle::default(), look::text(look::BODY, INK), move |w| {
                let spatial = m2.is_spatial(w, workspace);
                let name: Arc<str> = Arc::from(view_name(spatial));
                w.rows.handlers.entry(view).or_default().tooltip = Some(name.clone());
                if let Some(sem) = w.rows.semantics.get_mut(&view)
                    && sem.name.as_ref() != Some(&name)
                {
                    sem.name = Some(name);
                    w.sem_dirty.insert(view);
                }
                Arc::from(if spatial { "Flat" } else { "3D" })
            });
            // Turning the view changes how the workspace is seen, not what it holds (`05g` §10):
            // it navigates (TU26).
            w.set_navigates(view, true);
            view
        }
        Control::Percent => {
            let m1 = m.clone();
            let pct = control(w, parent, width);
            w.bound_label(pct, LayoutStyle::default(), look::text(look::BODY, INK), move |w| zoom_text(w.with(m1.zooms, |z| z.get(&workspace).copied().unwrap_or(1.0))).into());
            look::make_button(w, pct, Some(look::tr(look::Tr::ResetZoom).into()), move |w| w.camera(item, CameraOp::ResetZoom));
            w.set_navigates(pct, true);
            look::tip(w, pct, look::tr(look::Tr::ResetZoom), true);
            pct
        }
        Control::Focus => {
            // The keyboard given up and the camera's follow stopped, or, with the keyboard on
            // nothing, given to the selected (else the last used, else the nearest) element or
            // window with the camera following (stage DS-113). The Stage holds which it is.
            let b = control(w, parent, width);
            w.label(b, LayoutStyle::default(), look::text(look::BODY, INK), look::tr(look::Tr::Focus));
            look::make_button(w, b, Some(look::tr(look::Tr::ShortcutUnfocus).into()), |w| w.stage_command(lince_content::vocab::command::FOCUS_TOGGLE));
            w.set_navigates(b, true);
            look::tip(w, b, look::tr(look::Tr::ShortcutUnfocus), true);
            b
        }
        Control::Recenter | Control::BringHere | Control::ZoomOut | Control::ZoomIn => {
            let (label, name, op) = match c {
                Control::Recenter => (look::tr(look::Tr::Recenter), look::tr(look::Tr::Recenter), CameraOp::Recenter),
                Control::BringHere => ("Bring here", look::tr(look::Tr::BringHere), CameraOp::BringHere),
                Control::ZoomOut => ("−", look::tr(look::Tr::ZoomOut), CameraOp::Zoom(1.0 / ZOOM_STEP)),
                _ => ("+", look::tr(look::Tr::ZoomIn), CameraOp::Zoom(ZOOM_STEP)),
            };
            let b = control(w, parent, width);
            w.label(b, LayoutStyle::default(), look::text(look::BODY, INK), label);
            look::make_button(w, b, Some(name.into()), move |w| {
                w.camera(item, op);
                // Framing the canvas and moving Sands are a lesson's steps (`World::report_operation`).
                match c {
                    Control::Recenter => w.report_operation(item, "frame the canvas"),
                    Control::BringHere => w.report_operation(item, "move a Sand"),
                    _ => {}
                }
            });
            // The camera only navigates (TU26); bringing Sands here moves them.
            w.set_navigates(b, c != Control::BringHere);
            look::tip(w, b, name, true);
            b
        }
    }
}

/// "More controls": the controls after the first `k` in a popup above the button, one per row.
fn open_more(w: &mut World, more: NodeIdx, k: usize, m: &Rc<Model>, item: ItemId, workspace: u8) {
    let n = CONTROLS.len() - k;
    let size = [160.0, n as f32 * (CONTROL_H + 4.0) + 8.0];
    let m = m.clone();
    let build: Builder = Rc::new(move |w: &mut World, _popup: ItemId, root: NodeIdx| {
        w.set_layout(root, LayoutStyle { padding: [4.0; 4], ..LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).gap(4.0) });
        w.set_visual(root, look::floating_visual());
        w.semantics(root, Semantics { role: Role::Group, name: Some(MORE.into()), ..Default::default() });
        look::block_input(w, root);
        for &(c, _) in &CONTROLS[k..] {
            let n = make_control(w, root, c, None, &m, item, workspace);
            w.set_layout(n, LayoutStyle { padding: [10.0, 0.0, 10.0, 0.0], ..LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(CONTROL_H)).align(Align::Start, Align::Centre) });
        }
        lince_controls::popup::escape_closes(w, root, Rc::new(|w: &mut World| lince_controls::popup::close_all(w)));
    });
    lince_controls::popup::open(w, more, lince_controls::popup::PopupDef { title: MORE.into(), size, side: lince_content::vocab::PopupSide::Above, layer: lince_content::vocab::layer::MENU }, build, None);
}

/// The Focus control's name and tooltip.
pub const FOCUS: &str = "Focus / Unfocus";

/// The zoom percentage's name (CC14).
pub const RESET_ZOOM: &str = "Reset zoom to 100%";

/// The View control's name and tooltip while its workspace is flat, and while it shows in 3D.
pub const VIEW_3D: &str = "Show in 3D";
pub const VIEW_FLAT: &str = "Show flat";

/// The View control's name: what a press shows.
pub fn view_name(spatial: bool) -> &'static str {
    if spatial { VIEW_FLAT } else { VIEW_3D }
}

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
        let dot = w.node(mark, NodeKind::Box, LayoutStyle::default().fixed(CORNER - 4.0, CORNER - 4.0), Visual { fill: colour, radius: 2.0, ..Visual::NONE });
        // Its transparency is a theme token too (0–100 %), followed while it shows.
        if lince_content::theme::is_reference(colour) {
            w.effect(move |w| {
                let transparency = lince_controls::theme::number(w, lince_controls::theme::Token::ControlsCornerTransparency).clamp(0.0, 100.0);
                let alpha = (255.0 * (1.0 - transparency / 100.0)).round() as u8;
                w.set_visual(dot, Visual { fill: look::faded(colour, alpha), radius: 2.0, ..Visual::NONE });
            });
        }
        look::make_button(w, mark, Some("Show controls".into()), |_w| {});
    })
}

/// The corner mark's colour: the theme's "Controls corner color" (CC2: "#646470" in the light
/// scheme).
pub const CORNER_COLOUR: u32 = look::token(lince_controls::theme::Token::ControlsCornerColor);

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
