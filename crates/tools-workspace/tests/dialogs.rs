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
fn nr_a_program_not_responding_is_said_on_its_window_and_can_be_ended() {
    // EL-46, EL-52: a notice element per window whose program does not answer, placed on the
    // window (its centre on the window's top edge, stage DS-74), with "Wait" and "End program";
    // it goes when its window unmaps; the panel's selection and the deletion dialog mark it.
    use lince_tools_workspace::responding;
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let st = ws.responding_state();
    rig.w().set(m.windows, vec![(7, "Firefox".into()), (8, "Editor".into())]);
    rig.pump();
    assert!(!rig.has(Role::Group, responding::TITLE), "every program answers: no notice");
    rig.w().set(m.not_responding, vec![7]);
    rig.pump();
    let firefox = st.notice_of(7).expect("Firefox's notice");
    assert!(rig.has(Role::Group, responding::TITLE));
    assert!(rig.has(Role::Label, &responding::line("Firefox")));
    assert!(!rig.has(Role::Label, &responding::line("Editor")));
    assert_eq!(rig.window_pins.last(), Some(&(firefox, 7, responding::ANCHOR, responding::OFFSET)), "on its window, centred on its top edge");
    assert_eq!(responding::OFFSET, [0.0, -responding::HEIGHT / 2.0]);
    // A second program stops: a notice of its own, on its own window.
    rig.w().set(m.not_responding, vec![7, 8]);
    rig.pump();
    let editor = st.notice_of(8).expect("the Editor's notice");
    assert_ne!(editor, firefox);
    assert_eq!(rig.find_all(Role::Group, responding::TITLE).len(), 2);
    assert_eq!(rig.window_pins.last(), Some(&(editor, 8, responding::ANCHOR, responding::OFFSET)));
    // End program asks the Stage to close the window; the glue ends a program that does not answer.
    rig.click(Role::Button, &responding::end_name("Firefox"));
    assert_eq!(rig.closed_windows, vec![7]);
    // Wait: Firefox's notice goes until it answers and stops again; the Editor's stays.
    rig.click(Role::Button, &responding::wait_name("Firefox"));
    assert_eq!((st.notice_of(7), st.count()), (None, 1), "waiting for Firefox");
    assert!(rig.has(Role::Label, &responding::line("Editor")));
    // The Editor's window unmaps: the Stage hid its notice and says so; it goes.
    rig.d.send(lince_wire::UiEvent::PopupDismissed { popup: editor });
    rig.pump();
    assert_eq!(st.count(), 0);
    assert!(!rig.has(Role::Group, responding::TITLE));
    rig.w().set(m.not_responding, Vec::new());
    rig.pump();
    rig.w().set(m.not_responding, vec![7]);
    rig.pump();
    assert!(rig.has(Role::Group, responding::TITLE), "it answered, then stopped again: said again");
    assert!(st.notice_of(7).is_some_and(|n| n == firefox || n == editor), "a closed notice's id serves the next");
    // A long title is cut so the line stays one line.
    assert_eq!(responding::line(&"x".repeat(60)).chars().count(), responding::TITLE_CHARS + "“” is not responding.".chars().count());
    // The panel's selection and the deletion dialog say it too.
    rig.select_with(&[], &[7]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.has(Role::ListItem, "Firefox (not responding)"));
    ws.ask_delete_all(rig.w(), Vec::new(), vec![7]);
    rig.pump();
    let line = rig.value(Role::Label, "Windows to close");
    assert!(line.contains("Firefox (not responding)") && line.contains(confirm::ENDED), "{line}");
}

/// A refused command's reason (EL-50; the 3D camera's blocked flight, stage DW-18): a notice made
/// on the shown workspace, pinned at the bottom centre above the toolbar, that a new reason
/// updates, that goes by itself when its time runs out (not while the keyboard is in it) or at
/// Dismiss; the group commands keep their line on the panel and make none.
#[test]
fn rn_a_refused_command_says_why_in_a_notice_that_goes_by_itself() {
    use lince_tools_workspace::refused;
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let st = ws.refused_state();
    let blocked = "No clear flight position. Move out of the object before leaving edit mode.";
    let refuse = |rig: &mut Rig, command: u32, reason: &str| {
        rig.d.send(lince_wire::UiEvent::CommandRefused { command, reason: reason.into() });
        rig.pump();
    };
    // The Stage shows workspace 2 on the first output: the notice is made there.
    rig.d.send(lince_wire::UiEvent::WorkspaceShown { output: 0, workspace: 2 });
    rig.pump();
    refuse(&mut rig, lince_content::vocab::command::CAMERA_FORWARD, blocked);
    let item = st.item.get().expect("a notice");
    assert!(rig.has(Role::Group, refused::TITLE));
    assert_eq!(rig.value(Role::Label, refused::TITLE), blocked);
    assert_eq!(rig.declares.last(), Some(&(item, 2)), "on the workspace the first output shows");
    assert_eq!(rig.pin_requests.last(), Some(&(item, Some(refused::PIN))), "the bottom centre, above the toolbar");
    assert!(rig.d.c.w.next_timer().is_some() && st.timed());
    // A new reason replaces the one shown: still one notice.
    refuse(&mut rig, lince_content::vocab::command::CAMERA_UP, "Not now.");
    assert_eq!(rig.value(Role::Label, refused::TITLE), "Not now.");
    assert_eq!(st.item.get(), Some(item));
    // Its time runs out: it goes.
    rig.d.c.w.run_timers(u64::MAX);
    rig.pump();
    assert!(!rig.has(Role::Group, refused::TITLE) && st.item.get().is_none() && !st.timed());
    // With the keyboard in it, it waits another round; Dismiss closes it at once.
    refuse(&mut rig, lince_content::vocab::command::CAMERA_FORWARD, blocked);
    let dismiss = rig.find(Role::Button, refused::DISMISS);
    rig.focus(dismiss);
    rig.d.c.w.run_timers(u64::MAX);
    rig.pump();
    assert!(rig.has(Role::Group, refused::TITLE) && st.timed(), "not while the keyboard is in it");
    rig.click(Role::Button, refused::DISMISS);
    assert!(!rig.has(Role::Group, refused::TITLE) && !st.timed());
    assert_eq!(rig.d.c.w.next_timer(), None, "nothing left to wake for");
    // A group command's refusal is the panel's line, not a notice.
    refuse(&mut rig, lince_content::vocab::command::GROUP, "Items in different Areas.");
    assert!(!rig.has(Role::Group, refused::TITLE));
    assert_eq!(rig.d.c.w.peek(m.refused).flatten().as_deref(), Some("Items in different Areas."));
}

/// A message of the Program's in the same notice (main's one-off, 27 November): named "Notice",
/// with the action it offers before Dismiss; the action's button runs it and closes the notice; a
/// later message without one offers nothing; a refusal after it is named a refusal again.
#[test]
fn rn_a_message_of_the_programs_offers_its_action_and_is_named_a_notice() {
    use lince_tools_workspace::refused;
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let st = ws.refused_state();
    let ran = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = ran.clone();
    let action = refused::NoticeAction { label: "Show".into(), run: std::rc::Rc::new(move |_| count.set(count.get() + 1)) };
    let undone = "Undid move of 'Kanban' in workspace 'Daily'.";
    refused::say(rig.w(), &st, &m, undone.into(), Some(action));
    rig.pump();
    assert!(rig.has(Role::Group, refused::NOTICE) && !rig.has(Role::Group, refused::TITLE));
    assert_eq!(rig.value(Role::Label, refused::NOTICE), undone);
    assert!(st.timed(), "it goes by itself, as a refusal does");
    rig.click(Role::Button, "Show");
    assert_eq!(ran.get(), 1);
    assert!(!rig.has(Role::Group, refused::NOTICE) && st.item.get().is_none() && !st.timed(), "it ran and the notice went");
    // Two lines said as one text; no action is offered any more.
    refused::say(rig.w(), &st, &m, "Nothing to undo.\nAt most 16 workspaces can be kept.".into(), None);
    rig.pump();
    assert_eq!(rig.value(Role::Label, refused::NOTICE), "Nothing to undo.\nAt most 16 workspaces can be kept.");
    assert!(!rig.has(Role::Button, "Show"), "the earlier action is not offered again");
    // A refusal takes the notice over, under its own name.
    rig.d.send(lince_wire::UiEvent::CommandRefused { command: lince_content::vocab::command::CAMERA_FORWARD, reason: "Not now.".into() });
    rig.pump();
    assert!(rig.has(Role::Group, refused::TITLE) && !rig.has(Role::Group, refused::NOTICE));
    assert_eq!(rig.value(Role::Label, refused::TITLE), "Not now.");
    rig.click(Role::Button, refused::DISMISS);
    assert!(!rig.has(Role::Group, refused::TITLE) && ran.get() == 1);
}

#[test]
fn cf_delete_asks_with_the_keyboard_on_cancel_and_removes_only_on_delete() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    // CF3: nothing to delete, nothing happens.
    ws.request_delete(rig.w(), items.dialog, Vec::new());
    rig.pump();
    assert!(!rig.shown(items.dialog));
    // CF4, CF6–CF8: the dialog, modal, the keyboard on Cancel.
    ws.request_delete(rig.w(), items.dialog, vec![41, 42]);
    rig.pump();
    assert!(rig.shown(items.dialog) && rig.modal == [items.dialog]);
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
    assert!(!rig.shown(items.dialog) && rig.modal.is_empty());
    assert!(m.take_ops().is_empty());
    // CF10: Delete removes what was gathered.
    ws.request_delete(rig.w(), items.dialog, vec![41, 42]);
    rig.pump();
    rig.click(Role::Button, "Delete");
    assert_eq!(m.take_ops(), [Op::DeleteItems(vec![41, 42])]);
    assert!(!rig.shown(items.dialog));
    // CF4: with "Canvas items: do not ask", at once.
    let mut s = m.settings_now(&rig.d.c.w);
    s.confirm_items = false;
    rig.w().set(m.settings, s);
    ws.request_delete(rig.w(), items.dialog, vec![9]);
    rig.pump();
    assert!(!rig.shown(items.dialog));
    assert_eq!(m.take_ops(), [Op::DeleteItems(vec![9])]);
}

#[test]
fn tt_a_tooltip_shows_above_its_control_takes_no_press_and_hides() {
    use lince_wire::screen::{TOOLTIP_GAP, TOOLTIP_INSET};
    let (mut rig, ws, items) = start();
    let b = rig.find(Role::Button, "Recenter");
    let br = rig.d.node_rect(b).unwrap();
    // The pointer enters the control: the Stage tells, the element asks the Stage to show it there,
    // anchored like every toolbar control (CC12, TT13).
    rig.hover_tip(b, true);
    // TT10, TT17, TT18: at once, centred above the control, sized to its one line.
    let tr = rig.item_box(items.tooltip).expect("shown");
    assert!((tr[0] + tr[2] * 0.5 - (br[0] + br[2] * 0.5)).abs() < 1.0 || tr[0] <= TOOLTIP_INSET + 0.5, "{tr:?} over {br:?}");
    assert!((tr[1] + tr[3] - (br[1] - TOOLTIP_GAP)).abs() < 0.5, "{tr:?} above {br:?}");
    assert!(tr[3] < 2.0 * tooltip::PAD + 24.0, "one line: {tr:?}");
    assert_eq!(rig.tip.map(|t| t.3), Some(true), "anchored");
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Recenter");
    assert!(rig.readable(Role::Label, "Tooltip"));
    // TT10: it never takes the pointer.
    let mid = [tr[0] + tr[2] * 0.5, tr[1] + tr[3] * 0.5];
    assert_ne!(rig.d.hit(mid).map(|h| h.0), Some(items.tooltip));
    // TT9: one at a time, the latest wins; TT11: leaving the control hides it.
    let z = rig.find(Role::Button, "Zoom in");
    rig.hover_tip(b, false);
    rig.hover_tip(z, true);
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Zoom in");
    rig.hover_tip(z, false);
    assert!(rig.item_box(items.tooltip).is_none());
    assert_eq!(ws.tooltip_shown(rig.w(), items.tooltip), None, "the element heard it");
    // A press hides it, and the Stage says so (TT14 as changed).
    rig.hover_tip(z, true);
    assert!(rig.item_box(items.tooltip).is_some());
    rig.press_hides_tip();
    assert!(rig.item_box(items.tooltip).is_none());
    assert_eq!(ws.tooltip_shown(rig.w(), items.tooltip), None);
    // An empty text hides it from Content's side.
    ws.tooltip(rig.w(), items.tooltip, Some((z, "Zoom in", true)));
    rig.pump();
    assert!(rig.item_box(items.tooltip).is_some());
    ws.tooltip(rig.w(), items.tooltip, Some((z, "  ", true)));
    rig.pump();
    assert!(rig.item_box(items.tooltip).is_none());
}

#[test]
fn tt_keyboard_navigation_shows_a_controls_tooltip_and_leaving_hides_it() {
    // TT2: by keyboard navigation, not when a press focuses the control; TT11: it hides when the
    // keyboard leaves.
    let (mut rig, ws, items) = start();
    let toggle = rig.find(Role::Button, toolbar::EDIT_OFF);
    rig.focus(toggle);
    assert!(rig.item_box(items.tooltip).is_none(), "a press-like focus shows nothing");
    // After the Edit toggle, the old order: Focus, then Tiling.
    rig.tab();
    assert_eq!(rig.value(Role::Label, "Tooltip"), toolbar::FOCUS);
    rig.tab();
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Tiling off");
    assert_eq!(ws.tooltip_shown(rig.w(), items.tooltip), Some(rig.find(Role::Button, "Tiling off")));
    assert!(rig.item_box(items.tooltip).is_some());
    rig.focus(toggle);
    assert!(rig.item_box(items.tooltip).is_none(), "the keyboard left: hidden");
    assert_eq!(ws.tooltip_shown(rig.w(), items.tooltip), None);
}

#[test]
fn tt_help_shows_through_an_info_mark_only_while_the_tooltip_setting_is_on() {
    // TT4–TT8, OP7: the palette field's help, off by default; on, a mark beside the field whose
    // tooltip is the help; off again, the mark goes and the layout comes back.
    use lince_tools_workspace::palette;
    let (mut rig, ws, items) = start();
    ws.open_palette(rig.w(), items.palette);
    rig.pump();
    let info = format!("Info: {}", palette::HELP);
    let field = rig.find(Role::TextInput, palette::FIELD_NAME);
    let before = rig.d.node_rect(field).unwrap();
    assert!(!rig.has(Role::Button, &info), "off by default (TT5)");
    rig.w().set_tooltip_setting(true);
    rig.pump();
    let mark = rig.find(Role::Button, &info);
    let mr = rig.d.node_rect(mark).unwrap();
    let fr = rig.d.node_rect(field).unwrap();
    assert!(mr[0] >= fr[0] + fr[2] && (mr[1] + mr[3] * 0.5 - (fr[1] + fr[3] * 0.5)).abs() < 1.0, "beside the field: {mr:?} {fr:?}");
    assert!((mr[2] - 16.0).abs() < 0.5 && (mr[3] - 16.0).abs() < 0.5, "16 × 16: {mr:?}");
    rig.hover_tip(mark, true);
    assert_eq!(rig.value(Role::Label, "Tooltip"), palette::HELP);
    assert_eq!(rig.tip.map(|t| t.3), Some(false), "help times out (TT12)");
    rig.hover_tip(mark, false);
    rig.w().set_tooltip_setting(false);
    rig.pump();
    assert!(!rig.has(Role::Button, &info));
    assert_eq!(rig.d.node_rect(field).unwrap(), before, "the layout comes back (TT8)");
}
