//! The sections about input: window focus, the keyboard, the pointer and the touchpad, Overview
//! while something is dragged over it, and the touchpad's desktop gestures.

use crate::model::{Change, Section};
use crate::state::Shared;
use crate::ui;
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use std::rc::Rc;
use std::sync::Arc;

/// "Window focus": click to focus, focus following the pointer, the cursor warped after a key's
/// focus. Each is independent of the others.
pub fn focus(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let (saved, notes) = (sh.focus.saved, sh.notes);
    let s = sh.clone();
    ui::section(
        w,
        parent,
        sh,
        Section::Focus,
        move |w| w.with(saved, |f| Arc::from(f.summary())),
        move |w, body| {
            ui::note(
                w,
                body,
                "Click focus, focus following pointer movement and cursor warping are independent. Explicit Unfocus pauses pointer focus until you focus an item again. Cursor warping applies only to accepted keyboard or management focus changes.",
            );
            let form = &s.focus.form;
            ui::flag(
                w,
                body,
                form,
                0,
                &["Click to focus: Off", "Click to focus: On"],
            );
            ui::flag(
                w,
                body,
                form,
                1,
                &["Focus follows pointer: Off", "Focus follows pointer: On"],
            );
            ui::flag(
                w,
                body,
                form,
                2,
                &[
                    "Warp cursor after keyboard focus: Off",
                    "Warp cursor after keyboard focus: On",
                ],
            );
            look::value_label(
                w,
                body,
                lince_content::style::LayoutStyle::default()
                    .w(lince_content::style::Sizing::Fill(1.0)),
                look::BODY,
                look::INK,
                "Cursor warping availability",
                move |w| {
                    Arc::from(if w.get(notes).physical {
                        "Cursor warping is available in this Park session."
                    } else {
                        "This window host cannot warp the system cursor. You can save the preference for a physical Park session."
                    })
                },
            );
            let send = s.clone();
            let row = ui::actions(
                w,
                body,
                &s.focus,
                s.status[Section::Focus.index()],
                Section::Focus.what(),
                move |w, v| send.send(w, Change::Focus(v)),
            );
            let kept = s.focus.clone();
            ui::reload(
                w,
                row,
                &s,
                Section::Focus,
                "Reload active focus values",
                move |w| kept.cancel(w),
            );
        },
    )
}

/// "Keyboard": the XKB layout, variants and options, and the key repeat.
pub fn keyboard(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let saved = sh.keyboard.saved;
    let s = sh.clone();
    ui::section(
        w,
        parent,
        sh,
        Section::Keyboard,
        move |w| w.with(saved, |k| Arc::from(k.summary())),
        move |w, body| {
            ui::note(
                w,
                body,
                "Layouts, variants and options are XKB names. Up to four layouts separated by commas, each with its variant in the same place (us,br with ,abnt2). An empty layout keeps the system's keymap. A repeat rate of 0 turns key repeat off.",
            );
            let form = &s.keyboard.form;
            ui::text(w, body, form, 0, "XKB layout", 220.0, 128);
            ui::text(w, body, form, 1, "XKB variants", 220.0, 128);
            ui::text(w, body, form, 2, "XKB options", 320.0, 512);
            ui::text(
                w,
                body,
                form,
                3,
                "Repeat rate (0–100 keys a second)",
                70.0,
                3,
            );
            ui::text(w, body, form, 4, "Repeat delay (0–5000 ms)", 70.0, 4);
            let send = s.clone();
            ui::actions(
                w,
                body,
                &s.keyboard,
                s.status[Section::Keyboard.index()],
                Section::Keyboard.what(),
                move |w, v| send.send(w, Change::Keyboard(v)),
            );
        },
    )
}

/// "Pointer and touchpad": tap to click, natural scrolling, the left-handed mode and the
/// acceleration. Each applies to the devices that have it; "device default" leaves a device as
/// it is.
pub fn pointer(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let saved = sh.pointer.saved;
    let s = sh.clone();
    ui::section(
        w,
        parent,
        sh,
        Section::Pointer,
        move |w| w.with(saved, |p| Arc::from(p.summary())),
        move |w, body| {
            ui::note(
                w,
                body,
                "Each choice applies to every device that has the setting: tapping to touchpads, the left-handed mode where it exists. A choice left at the device default changes nothing. Choices for one device alone are not available yet.",
            );
            let form = &s.pointer.form;
            ui::flag(
                w,
                body,
                form,
                0,
                &[
                    "Tap to click: device default",
                    "Tap to click: On",
                    "Tap to click: Off",
                ],
            );
            ui::flag(
                w,
                body,
                form,
                1,
                &[
                    "Natural scrolling: device default",
                    "Natural scrolling: On",
                    "Natural scrolling: Off",
                ],
            );
            ui::flag(
                w,
                body,
                form,
                2,
                &[
                    "Left-handed: device default",
                    "Left-handed: On",
                    "Left-handed: Off",
                ],
            );
            ui::text(
                w,
                body,
                form,
                0,
                "Acceleration (-1 to 1; empty: device default)",
                90.0,
                12,
            );
            let send = s.clone();
            ui::actions(
                w,
                body,
                &s.pointer,
                s.status[Section::Pointer.index()],
                Section::Pointer.what(),
                move |w, v| send.send(w, Change::Pointer(v)),
            );
        },
    )
}

/// "Overview transfers": how long a file drag rests over a workspace before it opens, and how
/// fast a drag at the edge scrolls.
pub fn overview(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let saved = sh.overview.saved;
    let s = sh.clone();
    ui::section(
        w,
        parent,
        sh,
        Section::Overview,
        move |w| w.with(saved, |o| Arc::from(o.summary())),
        move |w, body| {
            ui::note(
                w,
                body,
                "Drag an item to rearrange it. Holding a real file drag over a workspace opens it after the hover delay.",
            );
            let form = &s.overview.form;
            ui::text(
                w,
                body,
                form,
                0,
                "File drag hover delay (100–2000 ms)",
                70.0,
                4,
            );
            ui::text(
                w,
                body,
                form,
                1,
                "Edge scroll speed (0–100% of viewport/s)",
                70.0,
                3,
            );
            let send = s.clone();
            let row = ui::actions(
                w,
                body,
                &s.overview,
                s.status[Section::Overview.index()],
                Section::Overview.what(),
                move |w, v| send.send(w, Change::Overview(v)),
            );
            let kept = s.overview.clone();
            ui::reload(
                w,
                row,
                &s,
                Section::Overview,
                "Reload active overview values",
                move |w| kept.cancel(w),
            );
        },
    )
}

/// "Desktop gestures": on or off, the sensitivity and the threshold of the workspace and
/// Overview gestures.
pub fn gestures(w: &mut World, parent: NodeIdx, sh: &Rc<Shared>) -> NodeIdx {
    let saved = sh.gestures.saved;
    let s = sh.clone();
    ui::section(
        w,
        parent,
        sh,
        Section::Gestures,
        move |w| w.with(saved, |g| Arc::from(g.summary())),
        move |w, body| {
            ui::note(
                w,
                body,
                "Three fingers: horizontal pans the current row or canvas; vertical changes workspace. Four fingers: down opens overview, up closes it. Workspace and overview changes commit when the gesture ends.",
            );
            let form = &s.gestures.form;
            ui::flag(
                w,
                body,
                form,
                0,
                &["Desktop gestures: Off", "Desktop gestures: On"],
            );
            ui::text(
                w,
                body,
                form,
                0,
                "Gesture sensitivity (10–800%; 100% is normal)",
                70.0,
                3,
            );
            ui::text(
                w,
                body,
                form,
                1,
                "Workspace/overview threshold (16–400 logical units)",
                70.0,
                3,
            );
            let send = s.clone();
            let row = ui::actions(
                w,
                body,
                &s.gestures,
                s.status[Section::Gestures.index()],
                Section::Gestures.what(),
                move |w, v| send.send(w, Change::Gestures(v)),
            );
            let kept = s.gestures.clone();
            ui::reload(
                w,
                row,
                &s,
                Section::Gestures,
                "Reload active gesture values",
                move |w| kept.cancel(w),
            );
        },
    )
}
