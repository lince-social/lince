//! The deletion confirmation and tooltips through the test protocol on the stage double (parity
//! CF, TT). The Stage's part — gathering the selection, showing the modal dialog, placing the
//! tooltip — is played by the rig (`common`).

mod common;

use common::Rig;
use lince_tools_workspace::confirm::{self, EXPLAIN};
use lince_tools_workspace::model::Op;
use lince_tools_workspace::{toolbar, tooltip, Env, Workspace};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;

fn start() -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new([1280.0, 800.0]);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    rig.pump();
    rig.d.attach();
    rig.pump();
    (rig, ws, items)
}

#[test]
fn cf_delete_asks_with_the_keyboard_on_cancel_and_removes_only_on_delete() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    // CF3: nothing to delete, nothing happens.
    ws.request_delete(rig.w(), items.dialog, Vec::new());
    rig.pump();
    assert!(!rig.d.items.contains_key(&items.dialog));
    // CF4, CF6–CF8: the dialog, modal, the keyboard on Cancel.
    ws.request_delete(rig.w(), items.dialog, vec![41, 42]);
    rig.pump();
    assert!(rig.d.items.contains_key(&items.dialog) && rig.modal == [items.dialog]);
    assert_eq!(rig.value(Role::Label, "Delete question"), confirm::title(2));
    assert_eq!(confirm::title(2), "Delete 2 canvas item(s)?");
    assert!(rig.has(Role::Label, EXPLAIN));
    assert!(rig.focused_is(Role::Button, "Cancel"));
    assert!(rig.readable(Role::Button, "Delete"));
    // The dialog covers the output: the toolbar under it cannot be pressed.
    let t = rig.find(Role::Button, toolbar::EDIT_OFF);
    let r = rig.d.node_rect(t).unwrap();
    let hit = rig.d.hit([r[0] + 5.0, r[1] + 5.0]).map(|h| h.0);
    assert_eq!(hit, Some(items.dialog), "the screen behind takes no press");
    // CF5: a second request while it is open is ignored.
    ws.request_delete(rig.w(), items.dialog, vec![7]);
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Delete question"), confirm::title(2));
    // CF8: Tab stays inside the dialog.
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Delete"));
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Cancel"));
    // CF9, CF16: Escape is Cancel; nothing is removed.
    rig.press(keysym::ESCAPE);
    assert!(!rig.d.items.contains_key(&items.dialog) && rig.modal.is_empty());
    assert!(m.take_ops().is_empty());
    // CF10: Delete removes what was gathered.
    ws.request_delete(rig.w(), items.dialog, vec![41, 42]);
    rig.pump();
    rig.click(Role::Button, "Delete");
    assert_eq!(m.take_ops(), [Op::DeleteItems(vec![41, 42])]);
    assert!(!rig.d.items.contains_key(&items.dialog));
    // CF4: with "Canvas items: do not ask", at once.
    let mut s = m.settings_now(&rig.d.c.w);
    s.confirm_items = false;
    rig.w().set(m.settings, s);
    ws.request_delete(rig.w(), items.dialog, vec![9]);
    rig.pump();
    assert!(!rig.d.items.contains_key(&items.dialog));
    assert_eq!(m.take_ops(), [Op::DeleteItems(vec![9])]);
}

#[test]
fn tt_a_tooltip_shows_above_its_control_takes_no_press_and_hides() {
    let (mut rig, ws, items) = start();
    let b = rig.find(Role::Button, "Recenter");
    let br = rig.d.node_rect(b).unwrap();
    ws.tooltip(rig.w(), items.tooltip, Some((b, "Recenter", true)));
    rig.pump();
    // TT10, TT17, TT18: at once, centred above the control.
    let tr = rig.item_box(items.tooltip).expect("shown");
    assert!((tr[0] + tr[2] * 0.5 - (br[0] + br[2] * 0.5)).abs() < 1.0 || tr[0] <= tooltip::INSET + 0.5, "{tr:?} over {br:?}");
    assert!((tr[1] + tr[3] - (br[1] - tooltip::GAP)).abs() < 0.5, "{tr:?} above {br:?}");
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Recenter");
    assert!(rig.readable(Role::Label, "Tooltip"));
    // TT10: it never takes the pointer.
    let mid = [tr[0] + tr[2] * 0.5, tr[1] + tr[3] * 0.5];
    assert_ne!(rig.d.hit(mid).map(|h| h.0), Some(items.tooltip));
    // TT9: one at a time, the latest wins; TT11: an empty text hides it.
    let z = rig.find(Role::Button, "Zoom in");
    ws.tooltip(rig.w(), items.tooltip, Some((z, "Zoom in", true)));
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Zoom in");
    ws.tooltip(rig.w(), items.tooltip, Some((z, "  ", true)));
    rig.pump();
    assert!(rig.item_box(items.tooltip).is_none());
}
