mod common;

use common::Rig;
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::keys::keysym;
use lince_workspace::confirm::{self, EXPLAIN};
use lince_workspace::model::Op;
use lince_workspace::{Env, Workspace, toolbar, tooltip};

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
fn quitting_asks_once_and_cancel_preserves_the_files() {
    use std::{cell::Cell, rc::Rc};
    let (mut rig, ws, _) = start();
    let decision = Rc::new(Cell::new(None));
    for (label, value) in [
        ("Cancel", None),
        ("Discard", Some(false)),
        ("Save", Some(true)),
    ] {
        let picked = decision.clone();
        decision.set(None);
        ws.ask_quit(rig.w(), Rc::new(move |_, save| picked.set(Some(save))));
        rig.pump();
        assert!(rig.has(Role::Window, "Unsaved files"));
        rig.click(Role::Button, label);
        assert_eq!(decision.get(), value);
        assert!(!rig.has(Role::Window, "Unsaved files"));
    }
}

#[test]
fn nr_a_program_not_responding_is_said_on_its_window_and_can_be_ended() {
    use lince_workspace::responding;
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let st = ws.responding_state();
    rig.w()
        .set(m.windows, vec![(7, "Firefox".into()), (8, "Editor".into())]);
    rig.pump();
    assert!(
        !rig.has(Role::Group, responding::TITLE),
        "every program answers: no notice"
    );
    rig.w().set(m.not_responding, vec![7]);
    rig.pump();
    let firefox = st.notice_of(7).expect("Firefox's notice");
    assert!(rig.has(Role::Group, responding::TITLE));
    assert!(rig.has(Role::Label, &responding::line("Firefox")));
    assert!(!rig.has(Role::Label, &responding::line("Editor")));
    assert_eq!(
        rig.window_pins.last(),
        Some(&(firefox, 7, responding::ANCHOR, responding::OFFSET)),
        "on its window, centred on its top edge"
    );
    assert_eq!(responding::OFFSET, [0.0, -responding::HEIGHT / 2.0]);
    rig.w().set(m.not_responding, vec![7, 8]);
    rig.pump();
    let editor = st.notice_of(8).expect("the Editor's notice");
    assert_ne!(editor, firefox);
    assert_eq!(rig.find_all(Role::Group, responding::TITLE).len(), 2);
    assert_eq!(
        rig.window_pins.last(),
        Some(&(editor, 8, responding::ANCHOR, responding::OFFSET))
    );
    rig.click(Role::Button, &responding::end_name("Firefox"));
    assert_eq!(rig.closed_windows, vec![7]);
    rig.click(Role::Button, &responding::wait_name("Firefox"));
    assert_eq!(
        (st.notice_of(7), st.count()),
        (None, 1),
        "waiting for Firefox"
    );
    assert!(rig.has(Role::Label, &responding::line("Editor")));
    rig.d
        .send(lince_wire::UiEvent::PopupDismissed { popup: editor });
    rig.pump();
    assert_eq!(st.count(), 0);
    assert!(!rig.has(Role::Group, responding::TITLE));
    rig.w().set(m.not_responding, Vec::new());
    rig.pump();
    rig.w().set(m.not_responding, vec![7]);
    rig.pump();
    assert!(
        rig.has(Role::Group, responding::TITLE),
        "it answered, then stopped again: said again"
    );
    assert!(
        st.notice_of(7).is_some_and(|n| n == firefox || n == editor),
        "a closed notice's id serves the next"
    );
    assert_eq!(
        responding::line(&"x".repeat(60)).chars().count(),
        responding::TITLE_CHARS + "“” is not responding.".chars().count()
    );
    rig.select_with(&[], &[7]);
    rig.click(Role::Button, toolbar::EDIT_OFF);
    assert!(rig.has(Role::ListItem, "Firefox (not responding)"));
    ws.ask_delete_all(rig.w(), Vec::new(), vec![7]);
    rig.pump();
    let line = rig.value(Role::Label, "Windows to close");
    assert!(
        line.contains("Firefox (not responding)") && line.contains(confirm::ENDED),
        "{line}"
    );
}

#[test]
fn rn_a_refused_command_says_why_in_a_notice_that_goes_by_itself() {
    use lince_workspace::refused;
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let st = ws.refused_state();
    let blocked = "No clear flight position. Move out of the object before leaving edit mode.";
    let refuse = |rig: &mut Rig, command: u32, reason: &str| {
        rig.d.send(lince_wire::UiEvent::CommandRefused {
            command,
            reason: reason.into(),
        });
        rig.pump();
    };
    for (output, workspace) in [(0, 0), (1, 2)] {
        rig.d
            .send(lince_wire::UiEvent::WorkspaceShown { output, workspace });
    }
    rig.d.send(lince_wire::UiEvent::WorkspaceActive {
        output: 1,
        workspace: 2,
    });
    rig.pump();
    refuse(
        &mut rig,
        lince_content::vocab::command::CAMERA_FORWARD,
        blocked,
    );
    let item = st.item.get().expect("a notice");
    assert!(rig.has(Role::Group, refused::TITLE));
    assert_eq!(rig.value(Role::Label, refused::TITLE), blocked);
    assert_eq!(
        rig.declares.last(),
        Some(&(item, 2)),
        "on the active workspace"
    );
    assert_eq!(
        rig.pin_requests.last(),
        Some(&(item, Some(refused::PIN))),
        "the bottom centre, above the toolbar"
    );
    assert!(rig.d.c.w.next_timer().is_some() && st.timed());
    refuse(
        &mut rig,
        lince_content::vocab::command::CAMERA_UP,
        "Not now.",
    );
    assert_eq!(rig.value(Role::Label, refused::TITLE), "Not now.");
    assert_eq!(st.item.get(), Some(item));
    rig.d.c.w.run_timers(u64::MAX);
    rig.pump();
    assert!(!rig.has(Role::Group, refused::TITLE) && st.item.get().is_none() && !st.timed());
    refuse(
        &mut rig,
        lince_content::vocab::command::CAMERA_FORWARD,
        blocked,
    );
    let dismiss = rig.find(Role::Button, refused::DISMISS);
    rig.focus(dismiss);
    rig.d.c.w.run_timers(u64::MAX);
    rig.pump();
    assert!(
        rig.has(Role::Group, refused::TITLE) && st.timed(),
        "not while the keyboard is in it"
    );
    rig.click(Role::Button, refused::DISMISS);
    assert!(!rig.has(Role::Group, refused::TITLE) && !st.timed());
    assert_eq!(rig.d.c.w.next_timer(), None, "nothing left to wake for");
    refuse(
        &mut rig,
        lince_content::vocab::command::GROUP,
        "Items in different Areas.",
    );
    assert!(!rig.has(Role::Group, refused::TITLE));
    assert_eq!(
        rig.d.c.w.peek(m.refused).flatten().as_deref(),
        Some("Items in different Areas.")
    );
}

#[test]
fn rn_a_message_of_the_programs_offers_its_action_and_is_named_a_notice() {
    use lince_workspace::refused;
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let st = ws.refused_state();
    let ran = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = ran.clone();
    let action = refused::NoticeAction {
        label: "Show".into(),
        run: std::rc::Rc::new(move |_| count.set(count.get() + 1)),
    };
    let undone = "Undid move of 'Kanban' in workspace 'Daily'.";
    refused::say(rig.w(), &st, &m, undone.into(), Some(action));
    rig.pump();
    assert!(rig.has(Role::Group, refused::NOTICE) && !rig.has(Role::Group, refused::TITLE));
    assert_eq!(rig.value(Role::Label, refused::NOTICE), undone);
    assert!(st.timed(), "it goes by itself, as a refusal does");
    rig.click(Role::Button, "Show");
    assert_eq!(ran.get(), 1);
    assert!(
        !rig.has(Role::Group, refused::NOTICE) && st.item.get().is_none() && !st.timed(),
        "it ran and the notice went"
    );
    refused::say(
        rig.w(),
        &st,
        &m,
        "Nothing to undo.\nAt most 16 workspaces can be kept.".into(),
        None,
    );
    rig.pump();
    assert_eq!(
        rig.value(Role::Label, refused::NOTICE),
        "Nothing to undo.\nAt most 16 workspaces can be kept."
    );
    assert!(
        !rig.has(Role::Button, "Show"),
        "the earlier action is not offered again"
    );
    rig.d.send(lince_wire::UiEvent::CommandRefused {
        command: lince_content::vocab::command::CAMERA_FORWARD,
        reason: "Not now.".into(),
    });
    rig.pump();
    assert!(rig.has(Role::Group, refused::TITLE) && !rig.has(Role::Group, refused::NOTICE));
    assert_eq!(rig.value(Role::Label, refused::TITLE), "Not now.");
    rig.click(Role::Button, refused::DISMISS);
    assert!(!rig.has(Role::Group, refused::TITLE) && ran.get() == 1);
}

#[test]
fn delete_uses_the_dialog_on_the_active_workspace() {
    let (mut rig, ws, _) = start();
    let second = lince_controls::screen::next_item();
    ws.declare(
        rig.w(),
        second,
        lince_workspace::Kind::DeleteDialog,
        "Delete",
        2,
    );
    for (output, workspace) in [(0, 0), (1, 2)] {
        rig.d
            .send(lince_wire::UiEvent::WorkspaceShown { output, workspace });
    }
    rig.d.send(lince_wire::UiEvent::WorkspaceActive {
        output: 1,
        workspace: 2,
    });
    rig.d.send(lince_wire::UiEvent::DeleteRequest {
        items: vec![41],
        windows: vec![],
    });
    rig.pump();
    assert_eq!(rig.modal, [second]);
}

#[test]
fn cf_delete_asks_with_the_keyboard_on_cancel_and_removes_only_on_delete() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    ws.request_delete(rig.w(), items.dialog, Vec::new());
    rig.pump();
    assert!(!rig.shown(items.dialog));
    ws.request_delete(rig.w(), items.dialog, vec![41, 42]);
    rig.pump();
    assert!(rig.shown(items.dialog) && rig.modal == [items.dialog]);
    assert_eq!(rig.value(Role::Label, "Delete question"), confirm::title(2));
    assert_eq!(confirm::title(2), "Delete 2 canvas item(s)?");
    assert!(rig.has(Role::Label, EXPLAIN));
    assert!(rig.focused_is(Role::Button, "Cancel"));
    assert!(rig.readable(Role::Button, "Delete"));
    let t = rig.find(Role::Button, toolbar::EDIT_OFF);
    let r = rig.d.node_rect(t).unwrap();
    let hit = rig.d.hit([r[0] + 5.0, r[1] + 5.0]).map(|h| h.0);
    assert_eq!(hit, Some(items.dialog), "the screen behind takes no press");
    ws.request_delete(rig.w(), items.dialog, vec![7]);
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Delete question"), confirm::title(2));
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Delete"));
    rig.tab();
    assert!(rig.focused_is(Role::Button, "Cancel"));
    rig.press(keysym::ESCAPE);
    assert!(!rig.shown(items.dialog) && rig.modal.is_empty());
    assert!(m.take_ops().is_empty());
    ws.request_delete(rig.w(), items.dialog, vec![41, 42]);
    rig.pump();
    rig.click(Role::Button, "Delete");
    assert_eq!(m.take_ops(), [Op::DeleteItems(vec![41, 42])]);
    assert!(!rig.shown(items.dialog));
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
    rig.hover_tip(b, true);
    let tr = rig.item_box(items.tooltip).expect("shown");
    assert!(
        (tr[0] + tr[2] * 0.5 - (br[0] + br[2] * 0.5)).abs() < 1.0 || tr[0] <= TOOLTIP_INSET + 0.5,
        "{tr:?} over {br:?}"
    );
    assert!(
        (tr[1] + tr[3] - (br[1] - TOOLTIP_GAP)).abs() < 0.5,
        "{tr:?} above {br:?}"
    );
    assert!(tr[3] < 2.0 * tooltip::PAD + 24.0, "one line: {tr:?}");
    assert_eq!(rig.tip.map(|t| t.3), Some(true), "anchored");
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Recenter");
    assert!(rig.readable(Role::Label, "Tooltip"));
    let mid = [tr[0] + tr[2] * 0.5, tr[1] + tr[3] * 0.5];
    assert_ne!(rig.d.hit(mid).map(|h| h.0), Some(items.tooltip));
    let z = rig.find(Role::Button, "Zoom in");
    rig.hover_tip(b, false);
    rig.hover_tip(z, true);
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Zoom in");
    rig.hover_tip(z, false);
    assert!(rig.item_box(items.tooltip).is_none());
    assert_eq!(
        ws.tooltip_shown(rig.w(), items.tooltip),
        None,
        "the element heard it"
    );
    rig.hover_tip(z, true);
    assert!(rig.item_box(items.tooltip).is_some());
    rig.press_hides_tip();
    assert!(rig.item_box(items.tooltip).is_none());
    assert_eq!(ws.tooltip_shown(rig.w(), items.tooltip), None);
    ws.tooltip(rig.w(), items.tooltip, Some((z, "Zoom in", true)));
    rig.pump();
    assert!(rig.item_box(items.tooltip).is_some());
    ws.tooltip(rig.w(), items.tooltip, Some((z, "  ", true)));
    rig.pump();
    assert!(rig.item_box(items.tooltip).is_none());
}

#[test]
fn tt_the_tooltip_frame_fits_the_text_at_its_rendered_width() {
    use lince_content::layout::text_layout;
    use lince_controls::theme::{self, Token, TokenValue};

    let (mut rig, ws, items) = start();
    let reset = rig.find(Role::Button, toolbar::RESET_ZOOM);
    let themes = theme::themes(rig.w());
    for (text, width, lines) in [
        (toolbar::RESET_ZOOM, 280.0, 1),
        (toolbar::RESET_ZOOM, 120.5, 2),
        (
            "Reset the zoom to its default value and keep the current view centred.",
            120.5,
            3,
        ),
    ] {
        themes.update(rig.w(), |settings| {
            settings
                .global
                .set(Token::TooltipWidth, TokenValue::Number(width));
        });
        ws.tooltip(rig.w(), items.tooltip, Some((reset, text, true)));
        rig.pump();

        let frame = rig.item_box(items.tooltip).expect("shown");
        let label = rig.find(Role::Label, "Tooltip");
        let content = rig.d.node_rect(label).expect("laid out");
        let layout = text_layout(rig.w(), label, content[2]);
        assert_eq!(rig.value(Role::Label, "Tooltip"), text);
        assert!(
            frame[2] <= width + 0.01,
            "tooltip exceeds its width: {frame:?}"
        );
        assert!(
            layout.lines.len() >= lines,
            "{text:?} had {} lines",
            layout.lines.len()
        );
        assert!(
            layout.width <= content[2] + 0.01,
            "{text:?} exceeds the label's width"
        );
        assert!(
            layout.height <= content[3] + 0.01,
            "{text:?} needs {} px, frame {frame:?} leaves {} px",
            layout.height,
            content[3]
        );
    }
}

#[test]
fn tt_keyboard_navigation_shows_a_controls_tooltip_and_leaving_hides_it() {
    let (mut rig, ws, items) = start();
    let toggle = rig.find(Role::Button, toolbar::EDIT_OFF);
    rig.focus(toggle);
    assert!(
        rig.item_box(items.tooltip).is_none(),
        "a press-like focus shows nothing"
    );
    rig.tab();
    assert_eq!(rig.value(Role::Label, "Tooltip"), toolbar::FOCUS);
    rig.tab();
    assert_eq!(rig.value(Role::Label, "Tooltip"), "Tiling off");
    assert_eq!(
        ws.tooltip_shown(rig.w(), items.tooltip),
        Some(rig.find(Role::Button, "Tiling off"))
    );
    assert!(rig.item_box(items.tooltip).is_some());
    rig.focus(toggle);
    assert!(
        rig.item_box(items.tooltip).is_none(),
        "the keyboard left: hidden"
    );
    assert_eq!(ws.tooltip_shown(rig.w(), items.tooltip), None);
}

#[test]
fn tt_help_shows_through_an_info_mark_only_while_the_tooltip_setting_is_on() {
    use lince_workspace::palette;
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
    assert!(
        mr[0] >= fr[0] + fr[2] && (mr[1] + mr[3] * 0.5 - (fr[1] + fr[3] * 0.5)).abs() < 1.0,
        "beside the field: {mr:?} {fr:?}"
    );
    assert!(
        (mr[2] - 16.0).abs() < 0.5 && (mr[3] - 16.0).abs() < 0.5,
        "16 × 16: {mr:?}"
    );
    rig.hover_tip(mark, true);
    assert_eq!(rig.value(Role::Label, "Tooltip"), palette::HELP);
    assert_eq!(rig.tip.map(|t| t.3), Some(false), "help times out (TT12)");
    rig.hover_tip(mark, false);
    rig.w().set_tooltip_setting(false);
    rig.pump();
    assert!(!rig.has(Role::Button, &info));
    assert_eq!(
        rig.d.node_rect(field).unwrap(),
        before,
        "the layout comes back (TT8)"
    );
}
