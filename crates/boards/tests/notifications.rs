mod common;

use common::{ops, patch, row, snapshot};
use lince_boards::notifications::{
    EDIT_MODE_OPENED, NoticesDef, OPEN_INFORMATION, PANEL_OPENED, UPDATE_SOURCE, advice,
};
use lince_boards::{Boards, Kind};
use lince_content::bus::{Body, Delta, Envelope, ListOp, Patch, Request, Row, Value};
use lince_content::harness::{StageDouble, Wait};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use smallvec::smallvec;
use std::cell::Cell;
use std::rc::Rc;

const SUB: u32 = 50;
const BELL: u32 = 1;
const PANEL: u32 = 2;
const TOASTS: u32 = 3;

fn notice(key: u64, source: &str, message: &str, occurrences: i64) -> Row {
    row(
        key,
        &[
            ("source", Value::Text(source.into())),
            ("message", Value::Text(message.into())),
            ("occurrences", Value::Int(occurrences)),
            ("last_seen", Value::Text("2026-11-24T10:00:00Z".into())),
        ],
    )
}

fn place_all(d: &mut StageDouble, b: &Boards) {
    let def = NoticesDef { sub: SUB };
    d.w().add_item(
        BELL,
        "Notifications bell",
        b.builder(Kind::NotificationBell(def)),
    );
    d.w().add_item(
        PANEL,
        "Notifications",
        b.builder(Kind::NotificationPanel(def)),
    );
    d.w().add_item(
        TOASTS,
        "Notification toasts",
        b.builder(Kind::NotificationToasts(def)),
    );
    d.place(BELL, [16.0, 1024.0], [48.0, 48.0], Lod::Live);
    d.place(PANEL, [1484.0, 12.0], [420.0, 980.0], Lod::Live);
    d.place(TOASTS, [16.0, 368.0], [376.0, 648.0], Lod::Live);
    d.pump();
    d.attach();
}

fn count(d: &StageDouble, role: Role, name: &str) -> usize {
    d.c.access
        .as_ref()
        .map_or(0, |a| a.find_all(role, name).len())
}

fn topmost(d: &StageDouble, role: Role, name: &str) -> NodeIdx {
    let all =
        d.c.access
            .as_ref()
            .map(|a| a.find_all(role, name))
            .unwrap_or_default();
    all.into_iter()
        .filter(|n| d.visible(*n))
        .min_by(|a, b| d.node_rect(*a).unwrap()[1].total_cmp(&d.node_rect(*b).unwrap()[1]))
        .unwrap_or_else(|| panic!("no visible {role:?} {name:?}"))
}

fn click_node(d: &mut StageDouble, n: NodeIdx) {
    let r = d.node_rect(n).expect("a box");
    assert!(
        d.click_at([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]),
        "something takes the press"
    );
}

fn top(d: &StageDouble, role: Role, name: &str) -> f32 {
    let n = d
        .find(role, name)
        .unwrap_or_else(|| panic!("no {role:?} {name:?}"));
    d.node_rect(n).expect("a box")[1]
}

fn repeat(d: &mut StageDouble, base: u64, total: u32, from: u32, key: u64, occurrences: i64) {
    let p = Patch {
        record: key,
        rev: base + 1,
        field: common::field("occurrences"),
        value: Value::Int(occurrences),
    };
    d.c.bus.push_back(Envelope {
        stamp: base + 1,
        body: Body::Delta(Box::new(Delta {
            sub: SUB,
            base,
            rev: base + 1,
            total,
            list: smallvec![ListOp::Move {
                from,
                to: total - 1
            }],
            patches: smallvec![p],
        })),
    });
}

#[test]
fn restored_history_shows_in_the_panel_and_the_badge_and_never_toasts() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    assert!(d.find(Role::Button, "Notifications").is_some());
    assert!(
        d.c.w.store.out.iter().any(
            |r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == "notices")
        ),
        "the log's query is open"
    );
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            notice(
                1001,
                "interface::workspaces",
                "Could not load workspaces: disk full. Saved data has been kept.",
                1,
            ),
            notice(
                1002,
                "lince::startup",
                "Lince could not start this Cell: permission denied",
                3,
            ),
        ],
    );
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Notifications (2)".into()), 3)
        .unwrap();
    assert_eq!(
        count(&d, Role::Button, "Close notification toast"),
        0,
        "restored notices never toast"
    );
    d.click(Role::Button, "Notifications (2)").unwrap();
    d.wait(Wait::Visible(Role::Label, "Notifications".into()), 3)
        .unwrap();
    d.wait(Wait::Visible(Role::Button, "Close notifications".into()), 3)
        .unwrap();
    d.wait(
        Wait::Visible(Role::Button, "Delete all notifications".into()),
        3,
    )
    .unwrap();
    let newest = top(
        &d,
        Role::Label,
        "Lince could not start this Cell: permission denied",
    );
    let oldest = top(
        &d,
        Role::Label,
        "Could not load workspaces: disk full. Saved data has been kept.",
    );
    assert!(newest < oldest, "newest first: {newest} < {oldest}");
    d.wait(
        Wait::Visible(
            Role::Label,
            "Try this: free some disk space, then reopen Lince.".into(),
        ),
        3,
    )
    .unwrap();
    d.wait(Wait::Visible(Role::Label, "Try this: check that your account can write to the folder named above, then reopen Lince.".into()), 3).unwrap();
    d.wait(Wait::Visible(Role::Label, "Seen 3 times".into()), 3)
        .unwrap();
    assert_eq!(count(&d, Role::Label, "Seen 1 times"), 0);
    let msg = d
        .find(
            Role::Label,
            "Lince could not start this Cell: permission denied",
        )
        .unwrap();
    assert_eq!(d.readable(msg).verdict, Ok(()));
    d.click(Role::Button, "Notifications (2)").unwrap();
    d.wait(Wait::Absent(Role::Button, "Close notifications".into()), 3)
        .unwrap();
    assert!(d.find(Role::Button, "Notifications (2)").is_some());
}

#[test]
fn an_empty_log_says_so() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(&mut d, SUB, 1, vec![]);
    d.pump();
    d.click(Role::Button, "Notifications").unwrap();
    d.wait(Wait::Visible(Role::Label, "No notifications.".into()), 3)
        .unwrap();
    assert!(d.find(Role::Button, "Delete all notifications").is_none());
}

#[test]
fn only_the_visible_toast_stack_takes_the_wheel() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(&mut d, SUB, 1, vec![]);
    d.pump();
    let above = [200., 540.];
    assert!(!d.wheel(above, 24.));
    let add = |d: &mut StageDouble, base, end| {
        let rows = (base..end)
            .map(|at| {
                let key = u64::from(at) + 1001;
                ListOp::Insert {
                    at,
                    key,
                    row: Some(Box::new(notice(key, "test", &format!("Notice {at}"), 1))),
                }
            })
            .collect();
        ops(d, SUB, u64::from(base) + 1, u64::from(end) + 1, end, rows);
        d.pump();
    };
    add(&mut d, 0, 1);
    assert!(!d.wheel(above, 24.));
    assert!(d.wheel([200., 990.], 24.));
    add(&mut d, 1, 16);
    let before = top(&d, Role::Group, "Notice 0");
    assert!(before < 368.);
    assert!(d.wheel(above, -48.));
    d.pump();
    assert_eq!(top(&d, Role::Group, "Notice 0"), before + 48.);
}

#[test]
fn new_notices_and_repeats_toast_and_a_closed_toast_returns_only_on_its_repeat() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(&mut d, SUB, 1, vec![]);
    d.pump();
    ops(
        &mut d,
        SUB,
        1,
        2,
        1,
        vec![ListOp::Insert {
            at: 0,
            key: 1001,
            row: Some(Box::new(notice(
                1001,
                "Protein Area",
                "Wait for pending changes",
                1,
            ))),
        }],
    );
    d.pump();
    d.wait(
        Wait::Visible(Role::Button, "Close notification toast".into()),
        3,
    )
    .unwrap();
    d.wait(
        Wait::Visible(Role::Group, "Wait for pending changes".into()),
        3,
    )
    .unwrap();
    let msg = d.find(Role::Label, "Wait for pending changes").unwrap();
    assert_eq!(d.readable(msg).verdict, Ok(()), "the toast is readable");
    assert_eq!(
        count(
            &d,
            Role::Label,
            advice("Protein Area", "Wait for pending changes")
        ),
        0,
        "toasts carry no advice"
    );
    assert!(d.find(Role::Button, "Notifications (1)").is_some());
    d.click(Role::Button, "Close notification toast").unwrap();
    d.wait(
        Wait::Absent(Role::Button, "Close notification toast".into()),
        3,
    )
    .unwrap();
    assert!(d.find(Role::Button, "Notifications (1)").is_some());
    ops(
        &mut d,
        SUB,
        2,
        3,
        2,
        vec![ListOp::Insert {
            at: 1,
            key: 1002,
            row: Some(Box::new(notice(
                1002,
                "Keyboard",
                "Using default shortcuts: no file",
                1,
            ))),
        }],
    );
    d.pump();
    assert_eq!(count(&d, Role::Button, "Close notification toast"), 1);
    assert!(
        d.find(Role::Group, "Using default shortcuts: no file")
            .is_some()
    );
    let kept = d
        .find(Role::Group, "Using default shortcuts: no file")
        .unwrap();
    repeat(&mut d, 3, 2, 0, 1001, 2);
    d.pump();
    assert_eq!(count(&d, Role::Button, "Close notification toast"), 2);
    d.wait(Wait::Visible(Role::Label, "Seen 2 times".into()), 3)
        .unwrap();
    assert!(
        top(&d, Role::Group, "Wait for pending changes")
            > top(&d, Role::Group, "Using default shortcuts: no file"),
        "oldest at the top, the repeated one at the bottom (N23, N28)"
    );
    assert_eq!(
        d.find(Role::Group, "Using default shortcuts: no file"),
        Some(kept),
        "the other toast was not rebuilt"
    );
    let reused = d
        .find(Role::Group, "Using default shortcuts: no file")
        .unwrap();
    repeat(&mut d, 4, 2, 0, 1002, 2);
    d.pump();
    assert_eq!(
        d.find(Role::Group, "Using default shortcuts: no file"),
        Some(reused),
        "a repeat re-uses its toast"
    );
    assert!(
        top(&d, Role::Group, "Using default shortcuts: no file")
            > top(&d, Role::Group, "Wait for pending changes")
    );
    assert_eq!(count(&d, Role::Label, "Seen 2 times"), 2);
}

#[test]
fn deleting_one_or_all_is_shown_at_once_and_reaches_the_log() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(
        &mut d,
        SUB,
        1,
        vec![
            notice(1001, "a", "First problem", 1),
            notice(1002, "b", "Second problem", 1),
            notice(1003, "c", "Third problem", 1),
        ],
    );
    d.pump();
    ops(
        &mut d,
        SUB,
        1,
        2,
        4,
        vec![ListOp::Insert {
            at: 3,
            key: 1004,
            row: Some(Box::new(notice(1004, "d", "Fourth problem", 1))),
        }],
    );
    d.pump();
    assert!(d.find(Role::Group, "Fourth problem").is_some());
    d.click(Role::Button, "Notifications (4)").unwrap();
    let newest = topmost(&d, Role::Button, "Delete notification");
    click_node(&mut d, newest);
    assert!(
        d.find(Role::Label, "Fourth problem").is_none(),
        "the card left at once"
    );
    assert!(
        d.find(Role::Group, "Fourth problem").is_none(),
        "its toast left with it"
    );
    assert!(d.find(Role::Button, "Notifications (3)").is_some());
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Delete { record: 1004, .. }))
    );
    ops(&mut d, SUB, 2, 3, 3, vec![ListOp::Remove { at: 3 }]);
    d.pump();
    assert!(d.find(Role::Button, "Notifications (3)").is_some());
    d.click(Role::Button, "Delete all notifications").unwrap();
    d.wait(Wait::Visible(Role::Label, "No notifications.".into()), 3)
        .unwrap();
    assert!(d.find(Role::Button, "Notifications").is_some(), "no badge");
    for k in [1001u64, 1002, 1003] {
        assert!(
            d.c.w
                .store
                .out
                .iter()
                .any(|r| matches!(r, Request::Delete { record, .. } if *record == k))
        );
    }
}

#[test]
fn the_panel_takes_the_keyboard_and_escape_gives_it_back_to_the_bell() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(&mut d, SUB, 1, vec![notice(1001, "a", "First problem", 1)]);
    d.pump();
    d.click(Role::Button, "Notifications (1)").unwrap();
    d.wait(Wait::Focused(Role::Button, "Close notifications".into()), 3)
        .unwrap();
    d.press(keysym::TAB);
    d.wait(
        Wait::Focused(Role::Button, "Delete all notifications".into()),
        3,
    )
    .unwrap();
    d.press(keysym::TAB);
    d.wait(Wait::Focused(Role::Button, "Delete notification".into()), 3)
        .unwrap();
    d.press(keysym::TAB);
    d.wait(Wait::Focused(Role::Button, "Close notifications".into()), 3)
        .unwrap();
    d.press(keysym::ESCAPE);
    d.wait(Wait::Absent(Role::Button, "Close notifications".into()), 3)
        .unwrap();
    d.wait(Wait::Focused(Role::Button, "Notifications (1)".into()), 3)
        .unwrap();
    d.press(keysym::RETURN);
    d.wait(Wait::Visible(Role::Button, "Close notifications".into()), 3)
        .unwrap();
}

#[test]
fn edit_mode_and_the_panel_close_each_other_and_update_notices_open_information() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    let opened = Rc::new(Cell::new(0u32));
    let information = Rc::new(Cell::new(0u32));
    let (o2, i2) = (opened.clone(), information.clone());
    let (po, oi) = (
        d.w().rt.event_name(PANEL_OPENED),
        d.w().rt.event_name(OPEN_INFORMATION),
    );
    d.w().listen(po, move |_, _| o2.set(o2.get() + 1));
    d.w().listen(oi, move |_, _| i2.set(i2.get() + 1));
    snapshot(
        &mut d,
        SUB,
        1,
        vec![notice(
            1001,
            UPDATE_SOURCE,
            "Lince 2.0 is available. Open Information to update.",
            1,
        )],
    );
    d.pump();
    d.click(Role::Button, "Notifications (1)").unwrap();
    assert_eq!(opened.get(), 1);
    let em = d.w().rt.event_name(EDIT_MODE_OPENED);
    let root = d.w().rt.root();
    d.w().emit(root, em, Rc::new(()));
    d.w().flush();
    d.pump();
    d.wait(Wait::Absent(Role::Button, "Close notifications".into()), 3)
        .unwrap();
    d.click(Role::Button, "Notifications (1)").unwrap();
    d.wait(Wait::Visible(Role::Button, "Open Information".into()), 3)
        .unwrap();
    assert_eq!(
        count(
            &d,
            Role::Label,
            advice(
                UPDATE_SOURCE,
                "Lince 2.0 is available. Open Information to update."
            )
        ),
        0
    );
    d.click(Role::Button, "Open Information").unwrap();
    assert_eq!(information.get(), 1);
    d.wait(Wait::Absent(Role::Button, "Close notifications".into()), 3)
        .unwrap();
}

#[test]
fn closing_a_focused_toast_hands_the_keyboard_to_the_open_panel_or_to_nothing() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(&mut d, SUB, 1, vec![]);
    d.pump();
    ops(
        &mut d,
        SUB,
        1,
        2,
        2,
        vec![
            ListOp::Insert {
                at: 0,
                key: 1001,
                row: Some(Box::new(notice(1001, "a", "First problem", 1))),
            },
            ListOp::Insert {
                at: 1,
                key: 1002,
                row: Some(Box::new(notice(1002, "b", "Second problem", 1))),
            },
        ],
    );
    d.pump();
    d.focus = Some(TOASTS);
    d.press(keysym::TAB);
    d.wait(
        Wait::Focused(Role::Button, "Close notification toast".into()),
        3,
    )
    .unwrap();
    d.press(keysym::RETURN);
    assert_eq!(count(&d, Role::Button, "Close notification toast"), 1);
    assert!(d.c.w.focus.is_none());
    d.click(Role::Button, "Notifications (2)").unwrap();
    let close = d.find(Role::Button, "Close notification toast").unwrap();
    d.w().set_focus(Some(close));
    d.focus = Some(TOASTS);
    d.press(keysym::SPACE);
    assert_eq!(count(&d, Role::Button, "Close notification toast"), 0);
    d.wait(Wait::Focused(Role::Button, "Close notifications".into()), 3)
        .unwrap();
}

#[test]
fn an_eviction_from_the_64_takes_its_toast_and_card() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    let rows: Vec<Row> = (0..64u64)
        .map(|i| notice(2000 + i, "s", &format!("Problem {i}"), 1))
        .collect();
    snapshot(&mut d, SUB, 1, rows);
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Notifications (64)".into()), 3)
        .unwrap();
    ops(
        &mut d,
        SUB,
        1,
        2,
        64,
        vec![
            ListOp::Remove { at: 0 },
            ListOp::Insert {
                at: 63,
                key: 3000,
                row: Some(Box::new(notice(3000, "s", "Problem 64", 1))),
            },
        ],
    );
    d.pump();
    assert!(
        d.find(Role::Group, "Problem 64").is_some(),
        "the new one toasts"
    );
    assert!(d.find(Role::Button, "Notifications (64)").is_some());
    ops(&mut d, SUB, 2, 3, 63, vec![ListOp::Remove { at: 63 }]);
    d.pump();
    assert!(d.find(Role::Group, "Problem 64").is_none());
    d.click(Role::Button, "Notifications (63)").unwrap();
    let built = count(&d, Role::Button, "Delete notification");
    assert!(
        built > 0 && built < 63,
        "only the cards in view exist: {built}"
    );
}

#[test]
fn advice_follows_the_products_rules_in_order() {
    assert_eq!(
        advice(
            "lince::owner-backup",
            "Encrypted owner backup saved. Keep it."
        ),
        "Keep the backup file and its passphrase. Restoring this file in Lince is still being implemented."
    );
    assert_eq!(
        advice("x", "Disk full while saving"),
        "Try this: free some disk space, then reopen Lince."
    );
    assert_eq!(
        advice(
            "interface::workspaces",
            "Workspace restored with compatible items. Sands: 1 skipped. Saving is enabled."
        ),
        "You can keep working. The skipped items remain in the saved original."
    );
    assert_eq!(
        advice("x", "Permission denied: /data"),
        "Try this: check that your account can write to the folder named above, then reopen Lince."
    );
    assert_eq!(
        advice("lince_interface::tray", "Tray unavailable"),
        "You can keep using Lince. Enable a system tray in your desktop if you want its tray icon."
    );
    assert_eq!(
        advice("x", "Malformed reply"),
        "Try this: keep a copy of the affected data and reopen Lince. If it happens again, share this message when reporting the problem."
    );
    assert_eq!(
        advice(
            "interface::connection",
            "The connection to this Cell stopped."
        ),
        "Try this: open the Configuration Sand and choose Refresh to reconnect to this Cell. Keep any text whose save was not confirmed until you check its Record."
    );
    assert_eq!(
        advice("x", "Peer unreachable"),
        "Try this: check your network and that the other Cell is running. If the connection stays unavailable, reopen Lince."
    );
    assert_eq!(
        advice("x", "Could not write the file"),
        "Try this: check free disk space and access to the data folder. Keep Lince open and copy any unsaved text before restarting."
    );
    assert_eq!(
        advice("x", "Imported 12 splats."),
        "Try this: repeat the action. If it keeps failing, keep a copy of your text and share this message when reporting the problem."
    );
    assert_eq!(
        advice("x", "write failed: no space left"),
        "Try this: free some disk space, then reopen Lince."
    );
}

#[test]
fn a_repeat_costs_its_toast_and_the_badge_and_idle_costs_nothing() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(
        &mut d,
        SUB,
        1,
        (0..20u64)
            .map(|i| notice(4000 + i, "s", &format!("Problem {i}"), 1))
            .collect(),
    );
    d.pump();
    ops(
        &mut d,
        SUB,
        1,
        2,
        21,
        vec![ListOp::Insert {
            at: 20,
            key: 5000,
            row: Some(Box::new(notice(5000, "s", "Watched problem", 1))),
        }],
    );
    d.pump();
    patch(&mut d, SUB, 2, 21, 5000, "occurrences", Value::Int(2));
    let runs = common::runs(&mut d);
    assert!(d.find(Role::Label, "Seen 2 times").is_some());
    assert!(runs <= 4, "a repeat ran {runs} computations");
    let r0 = d.c.w.rt.stats.runs;
    assert_eq!(d.pump(), 0, "no transaction while idle");
    assert_eq!(d.c.w.rt.stats.runs, r0, "no computation while idle");
}

#[test]
fn the_tutorial_sees_the_named_operations_and_may_forbid_them() {
    let (mut d, b) = common::setup();
    place_all(&mut d, &b);
    snapshot(&mut d, SUB, 1, vec![notice(1001, "a", "First problem", 1)]);
    d.pump();
    ops(
        &mut d,
        SUB,
        1,
        2,
        2,
        vec![ListOp::Insert {
            at: 1,
            key: 1002,
            row: Some(Box::new(notice(1002, "b", "Second problem", 1))),
        }],
    );
    d.pump();
    d.click(Role::Button, "Notifications (2)").unwrap();
    d.click(Role::Button, "Close notification toast").unwrap();
    let done: Vec<(u32, String)> =
        d.c.w
            .ops
            .done
            .iter()
            .map(|(i, o)| (*i, o.to_string()))
            .collect();
    assert_eq!(
        done,
        [
            (BELL, "open the notifications panel".to_string()),
            (TOASTS, "close a notification toast".to_string())
        ]
    );
    d.w().ops.forbidden.insert("delete a notification".into());
    let newest = topmost(&d, Role::Button, "Delete notification");
    click_node(&mut d, newest);
    assert!(
        d.find(Role::Button, "Notifications (2)").is_some(),
        "nothing deleted while forbidden"
    );
    d.w().ops.forbidden.clear();
    let newest = topmost(&d, Role::Button, "Delete notification");
    click_node(&mut d, newest);
    assert!(d.find(Role::Button, "Notifications (1)").is_some());
    assert!(
        d.c.w
            .ops
            .done
            .iter()
            .any(|(i, o)| *i == PANEL && &**o == "delete a notification")
    );
    d.click(Role::Button, "Close notifications").unwrap();
    assert!(
        d.c.w
            .ops
            .done
            .iter()
            .any(|(i, o)| *i == PANEL && &**o == "close the notifications panel")
    );
}
