//! The workspace toolbar at the bottom left of each output and its corner mark (parity CC, EM1):
//! the Edit mode toggle, always first, then, in a row that scrolls sideways when the toolbar is
//! too narrow for it, Focus, Tiling, 2D / 3D, Edit floor topology, the camera controls and the
//! zoom percentage, as the
//! old interface ordered them (`canvas_controls::ordering`: Edit 0, Focus 1, Tiling 2, 2D / 3D 4,
//! then the canvas controls). Each control is a box on the panel background ("Panel background")
//! with the accent border, the control border thickness and the button roundness, its caption in
//! the interface text colour.
//!
//! Both are pinned to the screen's bottom-left at their own sizes (`Workspace::defaults`). Their
//! boxes are their bodies in edit mode only (`look::edit_body`, stage DS-38): there a press between
//! the controls selects and moves the element, while outside edit mode the gaps pass the pointer
//! through to the canvas. The Stage shows the toolbar while the corner or the toolbar is pointed at
//! and for a second after, in edit mode, and while the keyboard is inside it (`World::reveal`); its
//! camera actions are the Stage's, set at once. Every toolbar control names itself in a tooltip
//! anchored to it (CC12).

use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, INK};
use crate::model::{Model, Setting, Op};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Overflow, Sizing, Visual};
use lince_content::vocab::{CameraOp, ItemId};
use lince_content::world::{BodyHit, Builder, Stroke, World};
use std::rc::Rc;
use std::sync::Arc;

/// Padding of the toolbar's row.
pub const PAD: f32 = 4.0;
/// Height of every toolbar control.
pub const CONTROL_H: f32 = 40.0;
/// Width of the Edit mode toggle: the old paintbrush icon button ("Icon size" + 2 × ("Icon
/// padding" + "Control border thickness") at the default theme).
pub const EDIT_W: f32 = 40.0;
/// The toolbar's row, padding included: the edit panel ends [`crate::edit::GAP`] above it.
pub const ROW_H: f32 = CONTROL_H + 2.0 * PAD;
/// The corner mark's square.
pub const CORNER: f32 = 22.0;
/// The toolbar's default box when pinned: the row with its padding, the Edit toggle and every
/// control of [`CONTROLS`] at its width with the gaps between them (4 + 40 + 505 + 4).
pub const SIZE: [f32; 2] = [553.0, ROW_H];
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

/// The toolbar's controls after the Edit toggle, in the old interface's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// Focus / Unfocus: the Stage's `focus.toggle` (`command::FOCUS_TOGGLE`).
    Focus,
    Tiling,
    /// "2D / 3D": the workspace's view (`Op::SetSpatial`).
    View,
    /// "Edit floor topology": the workspace's floor editor (`lince_component_hosts::FloorEditor`).
    Floor,
    Recenter,
    BringHere,
    ZoomOut,
    Percent,
    ZoomIn,
}

/// The controls after the Edit toggle and the width each takes at least: the old toolbar's width
/// of it in English, its borders included (`.agents/parity/old/square/02-placed-in-edit-mode.png`:
/// Focus 58, Tiling off 76, 2D / 3D 59, the zoom percentage 58, the icon buttons 40; the bell at
/// x 555 in `old/notifications/01-bell.png`). A longer caption (another language) widens its
/// control. The notifications' bell is pinned after these widths (`boards::bell_pin`).
pub const CONTROLS: [(Control, f32); 9] = [(Control::Focus, 58.0), (Control::Tiling, 76.0), (Control::View, 59.0), (Control::Floor, 40.0), (Control::Recenter, 40.0), (Control::BringHere, 40.0), (Control::ZoomOut, 40.0), (Control::Percent, 58.0), (Control::ZoomIn, 40.0)];
/// Between two controls of the row.
pub const GAP: f32 = 6.0;
/// A control's caption size; the 2D / 3D control's is a pixel smaller and its padding 6 px all
/// round, as the old 3D controls were.
pub const CAPTION: f32 = 14.0;
pub const VIEW_CAPTION: f32 = 13.0;
/// How far one wheel step scrolls the row of controls (the old toolbar's line step).
pub const WHEEL_STEP: f32 = 24.0;

/// The look of a toolbar control: the panel background, the accent border at the control border
/// thickness, the button roundness (the old `toolbar_button`).
pub fn control_visual() -> Visual {
    Visual { fill: look::PANEL, border: look::EDGE, border_colour: look::ACCENT, radius: look::RADIUS, shadow: None }
}

/// A control box: 40 px high, 10 px of padding at the sides (6 px for 2D / 3D), at least `min`
/// wide and as wide as its caption needs.
fn control(w: &mut World, parent: NodeIdx, min: f32, pad: f32) -> NodeIdx {
    let l = LayoutStyle { padding: [pad, 0.0, pad, 0.0], min: [min, 0.0], ..LayoutStyle::row().h(Sizing::Fixed(CONTROL_H)).align(Align::Centre, Align::Centre) };
    w.node(parent, NodeKind::Box, l, control_visual())
}

/// Control `n`'s accessible name and tooltip become `name`; only text changes, so the hit map is
/// not rebuilt.
fn rename(w: &mut World, n: NodeIdx, name: Arc<str>) {
    w.rows.handlers.entry(n).or_default().tooltip = Some(name.clone());
    if let Some(sem) = w.rows.semantics.get_mut(&n)
        && sem.name.as_ref() != Some(&name)
    {
        sem.name = Some(name);
        w.sem_dirty.insert(n);
    }
}

/// The scroll group of toolbar `item`'s row of controls.
fn strip_group(item: ItemId) -> u64 {
    0x5442_0000_0000_0000 | u64::from(item)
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
        let row = w.node(root, NodeKind::Box, LayoutStyle { padding: [PAD; 4], max: [f32::INFINITY, ROW_H], ..LayoutStyle::row().w(Sizing::Fill(1.0)).gap(GAP).align(Align::Start, Align::Centre) }, Visual::NONE);
        w.semantics(row, Semantics { role: Role::Group, name: Some("Workspace controls".into()), ..Default::default() });
        // Edit mode: its name and caption follow the mode (EM1); a press asks the Stage. Every
        // control names itself in a tooltip anchored to it, with no time limit (CC12).
        // The old paintbrush icon button; its name and anchored tooltip follow the mode.
        let toggle = icon::icon_button(w, row, Icon::Paintbrush, look::tr(look::Tr::EditMode), move |w| {
            let on = w.peek(edit).unwrap_or(false);
            w.set_edit_mode(!on);
        });
        look::tip(w, toggle, look::tr(look::Tr::EditMode), true);
        w.effect(move |w| {
            let name: Arc<str> = Arc::from(if w.get(edit) { look::tr(look::Tr::DoneEditing) } else { look::tr(look::Tr::EditMode) });
            w.untrack(|w| rename(w, toggle, name));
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
        // Focus, Tiling, 2D / 3D, then the camera controls (CC11, CC14), in a row that scrolls
        // sideways when the toolbar is narrower than it (a narrow output: the Stage keeps a pinned
        // box inside the usable rectangle), as the old toolbar's scrolling row did. The row only
        // shows the offset its group holds and takes no pointer of its own, so outside edit mode
        // its gaps still pass the pointer to the canvas; the wheel over a control scrolls it, and
        // a control the keyboard reaches is scrolled into view.
        let strip = w.node(row, NodeKind::Scroll, LayoutStyle { overflow: [Overflow::Scroll, Overflow::Clip], ..LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fixed(CONTROL_H)).gap(GAP).align(Align::Start, Align::Centre) }, Visual::NONE);
        let group = strip_group(item);
        w.follow_scroll(group, strip);
        let wheel: lince_content::rows::WheelHandler = Rc::new(move |w: &mut World, _n, steps: [f32; 2]| {
            let x = w.scroll_group_offset(group).map_or(0.0, |o| o[0]);
            w.scroll_group_to(group, [x + (steps[0] + steps[1]) * WHEEL_STEP, 0.0]);
        });
        for &(c, min) in &CONTROLS {
            let n = make_control(w, strip, c, min, &model, item, workspace);
            w.rows.handlers.entry(n).or_default().wheel = Some(wheel.clone());
        }
    })
}

/// Builds toolbar control `c` under `parent`, at least `min` wide.
fn make_control(w: &mut World, parent: NodeIdx, c: Control, min: f32, m: &Rc<Model>, item: ItemId, workspace: u8) -> NodeIdx {
    match c {
        Control::Tiling => {
            let tiling = control(w, parent, min, 10.0);
            let m1 = m.clone();
            look::tip_label(w, tiling, LayoutStyle::default(), look::text(CAPTION, INK), true, move |w| Arc::from(if w.with(m1.settings, |s| s.tiling) { look::tr(look::Tr::TilingOn) } else { look::tr(look::Tr::TilingOff) }));
            let m2 = m.clone();
            look::make_button(w, tiling, None, move |w| {
                let on = m2.settings_now(w).tiling;
                m2.push(Op::Set(Setting::Tiling(!on)));
            });
            tiling
        }
        Control::View => {
            // "2D / 3D" whichever the view is, its tooltip saying what a press does (the old
            // topology control).
            let view = control(w, parent, min, 6.0);
            let m1 = m.clone();
            look::make_button(w, view, Some(VIEW.into()), move |w| {
                let spatial = w.untrack(|w| m1.is_spatial(w, workspace));
                m1.push(Op::SetSpatial { workspace, spatial: !spatial });
            });
            look::tip(w, view, VIEW_TIP, true);
            w.label(view, LayoutStyle::default(), look::text(VIEW_CAPTION, INK), VIEW);
            // Turning the view changes how the workspace is seen, not what it holds (`05g` §10):
            // it navigates (TU26).
            w.set_navigates(view, true);
            view
        }
        Control::Percent => {
            let m1 = m.clone();
            let pct = control(w, parent, min, 10.0);
            w.bound_label(pct, LayoutStyle::default(), look::text(CAPTION, INK), move |w| zoom_text(w.with(m1.zooms, |z| z.get(&workspace).copied().unwrap_or(1.0))).into());
            look::make_button(w, pct, Some(look::tr(look::Tr::ResetZoom).into()), move |w| w.camera(item, CameraOp::ResetZoom));
            w.set_navigates(pct, true);
            look::tip(w, pct, look::tr(look::Tr::ResetZoom), true);
            pct
        }
        Control::Focus => {
            // The keyboard given up and the camera's follow stopped, or, with the keyboard on
            // nothing, given to the selected (else the last used, else the nearest) element or
            // window with the camera following (stage DS-113). The Stage holds which it is.
            let b = control(w, parent, min, 10.0);
            // "Unfocus" while anything holds the keyboard, else "Focus", as the old control said.
            w.bound_label(b, LayoutStyle::default(), look::text(CAPTION, INK), |w| Arc::from(look::tr(if w.keyboard_held() { look::Tr::UnfocusTarget } else { look::Tr::FocusTarget })));
            look::make_button(w, b, Some(look::tr(look::Tr::ShortcutUnfocus).into()), |w| w.stage_command(lince_content::vocab::command::FOCUS_TOGGLE));
            w.set_navigates(b, true);
            look::tip(w, b, look::tr(look::Tr::ShortcutUnfocus), true);
            b
        }
        Control::Floor => {
            // The old floor button: the Floor icon, opening the floor editor of this workspace.
            let b = icon::icon_button(w, parent, Icon::Floor, FLOOR, move |w| {
                if let Some(open) = w.ext::<lince_component_hosts::FloorEditor>() {
                    (open.0)(w, workspace);
                }
            });
            look::tip(w, b, FLOOR, true);
            b
        }
        Control::Recenter | Control::BringHere | Control::ZoomOut | Control::ZoomIn => {
            // The old icon buttons.
            let (glyph, name, op) = match c {
                Control::Recenter => (Icon::Recenter, look::tr(look::Tr::Recenter), CameraOp::Recenter),
                Control::BringHere => (Icon::BringHere, look::tr(look::Tr::BringHere), CameraOp::BringHere),
                Control::ZoomOut => (Icon::Minus, look::tr(look::Tr::ZoomOut), CameraOp::Zoom(1.0 / ZOOM_STEP)),
                _ => (Icon::Plus, look::tr(look::Tr::ZoomIn), CameraOp::Zoom(ZOOM_STEP)),
            };
            let _ = min;
            let b = icon::icon_button(w, parent, glyph, name, move |w| {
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

/// The Focus control's name and tooltip.
pub const FOCUS: &str = "Focus / Unfocus";

/// The zoom percentage's name (CC14).
pub const RESET_ZOOM: &str = "Reset zoom to 100%";

/// The View control's caption and name, and its tooltip (the old topology control's).
pub const VIEW: &str = "2D / 3D";
pub const VIEW_TIP: &str = "Switch between the flat canvas and the 3D view.";
/// The floor button's name and tooltip (the old one's).
pub const FLOOR: &str = "Edit floor topology: hills, valleys, slopes and other ground-height effects.";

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
        // The old mark: a triangle filling the lower-left half of an 18 px square at the very
        // corner of the 22 px button, drawn as one row of 1 px per pixel line.
        let mark = w.node(root, NodeKind::Box, LayoutStyle::column().fixed(CORNER, CORNER).align(Align::Start, Align::End), Visual::NONE);
        let glyph = w.node(mark, NodeKind::Box, LayoutStyle::default().fixed(GLYPH, GLYPH), Visual::NONE);
        w.set_strokes(glyph, triangle(colour));
        // Its transparency is a theme token too (0–100 %), followed while it shows.
        if lince_content::theme::is_reference(colour) {
            w.effect(move |w| {
                let transparency = lince_controls::theme::number(w, lince_controls::theme::Token::ControlsCornerTransparency).clamp(0.0, 100.0);
                let alpha = (255.0 * (1.0 - transparency / 100.0)).round() as u8;
                w.untrack(|w| w.set_strokes(glyph, triangle(look::faded(colour, alpha))));
            });
        }
        look::make_button(w, mark, Some("Show controls".into()), |_w| {});
    })
}

/// The corner mark's triangle: its side, at the bottom-left of the [`CORNER`] button.
pub const GLYPH: f32 = 18.0;

/// The triangle as rows of 1 px in `colour`: row `y` from the left edge to `y + 1` px.
fn triangle(colour: u32) -> Rc<[Stroke]> {
    (0..GLYPH as u32).map(|y| Stroke { a: [0.0, y as f32 + 0.5], b: [y as f32 + 1.0, y as f32 + 0.5], width: 1.0, colour }).collect()
}

/// The corner mark's colour: the theme's "Controls corner color" (CC2: "#646470" in the light
/// scheme).
pub const CORNER_COLOUR: u32 = look::token(lince_controls::theme::Token::ControlsCornerColor);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_box_holds_the_edit_toggle_and_every_control() {
        let row: f32 = CONTROLS.iter().map(|(_, w)| GAP + w).sum();
        assert_eq!(SIZE[0], 2.0 * PAD + EDIT_W + row);
    }

    #[test]
    fn the_zoom_percentage_has_two_one_or_no_decimals() {
        assert_eq!(zoom_text(0.0001), "0.01%");
        assert_eq!(zoom_text(0.05), "5.0%");
        assert_eq!(zoom_text(1.2), "120%");
        assert_eq!(zoom_text(3.0), "300%");
    }
}
