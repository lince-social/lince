//! The tabs of a compact group and the switcher's list through the test protocol on the stage
//! double (parity CG, RS). The Stage's part — telling each group and the session, keeping a strip
//! in the band at the top of its tile, showing what is asked — is played by the rig (`common`).

mod common;

use common::{runs, Rig, TILE};
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, Role};
use lince_content::text::keys::keysym;
use lince_content::vocab::{layer, Placed, SwitchEntry, SwitcherEvent};
use lince_content::world::World;
use lince_tools_workspace::{switcher, tabs, Env, Workspace};
use std::rc::Rc;

fn start() -> (Rig, Workspace, common::Seeded) {
    let mut rig = Rig::new([1280.0, 800.0]);
    let ws = Workspace::install(rig.w(), Env::default());
    let items = rig.seed(&ws);
    rig.pump();
    rig.d.attach();
    rig.pump();
    (rig, ws, items)
}

/// Declares elements titled `titles` from id `first` (their rows are not needed: the tabs and the
/// switcher name them by their titles).
fn elements(rig: &mut Rig, first: u32, titles: &[&str]) -> Vec<Placed> {
    titles
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let id = first + k as u32;
            rig.w().add_item(id, t, Rc::new(|_: &mut World, _, _| {}));
            Placed::Item(id)
        })
        .collect()
}

fn selected(rig: &Rig, n: NodeIdx) -> Option<bool> {
    rig.d.c.w.rows.semantics.get(&n).and_then(|s| s.selected)
}

#[test]
fn cg_a_compact_groups_tabs_name_its_members_and_a_press_shows_one() {
    // CG1–CG6: one strip per compact group, in the band the Stage keeps at the top of the group's
    // tile; a tab per member in order, numbered, named by its member, the shown one marked; a
    // press asks the Stage to show the member.
    let (mut rig, ws, _items) = start();
    let (m, st) = (ws.model(), ws.tabs_state());
    let mut members = elements(&mut rig, 500, &["Notes", "Terminal"]);
    members.insert(1, Placed::Window(7));
    rig.w().set(m.windows, vec![(7, "Firefox — Documentation".into())]);
    rig.pump();
    assert_eq!(st.count(), 0, "no group, no strip");
    let before = rig.declares.len();
    rig.tile_group(0, 1, &members, 0);
    let (strip, workspace) = st.strip_of(1).expect("the group's strip");
    assert_eq!(workspace, 0);
    assert_eq!(&rig.declares[before..], &[(strip, 0)], "declared once, in the group's workspace");
    assert_eq!(rig.tab_strips, vec![(strip, 1, tabs::HEIGHT)], "the band is asked for with it");
    assert_eq!(rig.item_box(strip), Some([TILE[0], TILE[1], TILE[2], tabs::HEIGHT]), "as wide as the tile, in the band at its top");
    assert!(rig.has(Role::TabList, tabs::TITLE));
    // Each tab: named by its member in full, its caption numbered and cut (CG3, CG4).
    let notes = rig.find(Role::Tab, "Notes");
    let firefox = rig.find(Role::Tab, "Firefox — Documentation");
    let terminal = rig.find(Role::Tab, "Terminal");
    assert_eq!((rig.text_of(notes), rig.text_of(firefox), rig.text_of(terminal)), ("1 · Notes".into(), "2 · Firefox — Docume…".into(), "3 · Terminal".into()));
    assert_eq!((selected(&rig, notes), selected(&rig, firefox), selected(&rig, terminal)), (Some(true), Some(false), Some(false)), "the shown member's tab is the selected one");
    for name in ["Notes", "Firefox — Documentation", "Terminal"] {
        assert!(rig.readable(Role::Tab, name), "{name}'s caption is readable");
    }
    let (a, b, c) = (rig.d.node_rect(notes).unwrap(), rig.d.node_rect(firefox).unwrap(), rig.d.node_rect(terminal).unwrap());
    assert!(a[0] < b[0] && b[0] < c[0], "in the members' order: {a:?} {b:?} {c:?}");
    assert!(a[2] >= tabs::TAB_MIN && a[2] <= tabs::TAB_MAX, "a tab's width: {a:?}");
    // A press on a tab asks the Stage to show its member (CG6); nothing changes here until the
    // Stage says which member shows.
    rig.click(Role::Tab, "Terminal");
    assert_eq!(rig.activated, vec![members[2]]);
    assert_eq!(selected(&rig, notes), Some(true), "the Stage has not answered yet");
    // The Stage answers: the same members, another one shown. Two tabs are restyled; nothing is
    // built again.
    rig.d.send(lince_wire::UiEvent::TileGroup { workspace: 0, group: 1, members: members.clone(), active: 2 });
    let n = runs(&mut rig);
    assert!(n <= 3, "another member shown re-ran {n} computations");
    assert_eq!((rig.find(Role::Tab, "Notes"), rig.find(Role::Tab, "Terminal")), (notes, terminal), "the tabs are the same rows");
    assert_eq!((selected(&rig, notes), selected(&rig, terminal)), (Some(false), Some(true)));
    // The same group told again changes nothing and runs nothing.
    rig.d.send(lince_wire::UiEvent::TileGroup { workspace: 0, group: 1, members: members.clone(), active: 2 });
    assert_eq!(runs(&mut rig), 0);
    // In a wider tile the tabs keep their greatest width and the strip follows the tile (CG2). A
    // press on the bar beside the tabs gives the keyboard to the member shown.
    rig.resize_tile(1, [100.0, 100.0, 800.0]);
    assert_eq!(rig.item_box(strip), Some([100.0, 100.0, 800.0, tabs::HEIGHT]));
    assert_eq!((rig.find(Role::Tab, "Notes"), rig.find(Role::Tab, "Terminal")), (notes, terminal), "a wider tile builds nothing again");
    let (bar, c) = (rig.d.node_rect(rig.find(Role::TabList, tabs::TITLE)).unwrap(), rig.d.node_rect(terminal).unwrap());
    assert_eq!(c[2], tabs::TAB_MAX);
    assert!(c[0] + c[2] + 20.0 < bar[0] + bar[2], "there is bar beside the last tab: {c:?} in {bar:?}");
    assert!(rig.d.click_at([c[0] + c[2] + 12.0, bar[1] + bar[3] * 0.5]));
    rig.pump();
    assert_eq!(rig.activated, vec![members[2], members[2]]);
    // The keyboard: Tab reaches the tabs, the arrows move between them, Return presses.
    rig.focus(notes);
    rig.press(keysym::RIGHT);
    assert_eq!(rig.focused(), Some(firefox));
    rig.press(keysym::END);
    assert_eq!(rig.focused(), Some(terminal));
    rig.press(keysym::RIGHT);
    assert_eq!(rig.focused(), Some(terminal), "the arrows stop at the ends");
    rig.press(keysym::HOME);
    assert_eq!(rig.focused(), Some(notes));
    rig.press(keysym::RETURN);
    assert_eq!(rig.activated.last(), Some(&members[0]));
    // A member's new title is its tab's new name and caption (one computation).
    rig.w().set(m.windows, vec![(7, "Mail".into())]);
    let n = runs(&mut rig);
    assert!(n <= 2, "a retitled window re-ran {n} computations");
    let mail = rig.find(Role::Tab, "Mail");
    assert_eq!((mail, rig.text_of(mail)), (firefox, "2 · Mail".to_string()));
    // A member leaves: the tabs are the members left, numbered again.
    rig.tile_group(0, 1, &[members[0], members[2]], 1);
    assert!(!rig.has(Role::Tab, "Mail"));
    let terminal = rig.find(Role::Tab, "Terminal");
    assert_eq!((rig.text_of(terminal), selected(&rig, terminal)), ("2 · Terminal".to_string(), Some(true)));
    assert_eq!(rig.tab_strips.len(), 1, "the same strip in the same band");
    // The group ends: the Stage hides the strip and says so; its rows go, its id serves the next
    // group's strip.
    rig.end_group(0, 1);
    assert_eq!(st.count(), 0);
    assert!(!rig.has(Role::TabList, tabs::TITLE));
    assert!(!rig.shown(strip));
    rig.tile_group(1, 2, &[members[0], members[1]], 1);
    assert_eq!(st.strip_of(2), Some((strip, 1)), "an ended strip's id serves the next, in whatever workspace");
    assert_eq!(rig.declares.last(), Some(&(strip, 1)));
    assert_eq!(selected(&rig, rig.find(Role::Tab, "Mail")), Some(true));
}

#[test]
fn cg_tabs_that_do_not_fit_open_from_more_and_the_shown_one_stays_in_view() {
    // CG5 (changed): a strip keeps what fits its tile's width, the shown member's tab always among
    // them; the others open from "More tabs".
    let (mut rig, ws, _items) = start();
    let st = ws.tabs_state();
    let titles: Vec<String> = (1..=8).map(|k| format!("Sand {k}")).collect();
    let members = elements(&mut rig, 600, &titles.iter().map(String::as_str).collect::<Vec<_>>());
    rig.tile_group(0, 4, &members, 0);
    let s = st.state_of(4).expect("the strip's state");
    // 400 px hold four tabs and the button (`tabs::fitting`).
    assert_eq!(tabs::fitting(TILE[2], 8), 4);
    assert_eq!(s.in_view(), &members[..4]);
    assert_eq!(rig.find_all(Role::Tab, "Sand 5").len(), 0);
    let more = rig.find(Role::Button, tabs::MORE);
    let (bar, last, button) = (rig.d.node_rect(rig.find(Role::TabList, tabs::TITLE)).unwrap(), rig.d.node_rect(rig.find(Role::Tab, "Sand 4")).unwrap(), rig.d.node_rect(more).unwrap());
    assert!(last[0] + last[2] <= button[0] && button[0] + button[2] <= bar[0] + bar[2] + 0.5, "everything inside the strip: {last:?} {button:?} {bar:?}");
    // The Stage shows a member whose tab is not in view: the tabs move by as little as shows it.
    rig.tile_group(0, 4, &members, 6);
    assert_eq!(s.in_view(), &members[3..7]);
    assert_eq!(selected(&rig, rig.find(Role::Tab, "Sand 7")), Some(true));
    // One in view shown next: the tabs keep their place, two are restyled.
    rig.d.send(lince_wire::UiEvent::TileGroup { workspace: 0, group: 4, members: members.clone(), active: 4 });
    let n = runs(&mut rig);
    assert!(n <= 3, "a member in view shown re-ran {n} computations");
    assert_eq!(s.in_view(), &members[3..7]);
    assert_eq!((selected(&rig, rig.find(Role::Tab, "Sand 7")), selected(&rig, rig.find(Role::Tab, "Sand 5"))), (Some(false), Some(true)));
    // "More tabs" lists the others, by their whole names; a press shows the member and closes it.
    rig.click(Role::Button, tabs::MORE);
    let popup = *rig.popups().last().expect("the popup is open");
    let b = rig.item_box(popup).unwrap();
    assert!(b[1] >= TILE[1] + tabs::HEIGHT, "under the strip: {b:?}");
    for k in [1, 2, 3, 8] {
        assert!(rig.has(Role::Button, &format!("Sand {k}")), "Sand {k} is behind More tabs");
    }
    assert!(!rig.has(Role::Button, "Sand 5"), "a tab in view is not listed again");
    rig.click(Role::Button, "Sand 8");
    assert_eq!(rig.activated, vec![members[7]]);
    assert!(!rig.shown(popup), "the popup closed");
    // A wider tile holds every tab: "More tabs" goes.
    rig.resize_tile(4, [100.0, 100.0, 800.0]);
    assert_eq!(s.in_view(), members);
    assert!(!rig.has(Role::Button, tabs::MORE));
    // A tile narrower than two tabs still shows the shown member's.
    rig.resize_tile(4, [100.0, 100.0, 120.0]);
    assert_eq!(s.in_view(), &members[4..5]);
    assert!(rig.has(Role::Button, tabs::MORE));
}

#[test]
fn cg_a_strip_the_user_removed_stays_gone_while_its_group_lasts() {
    // The strip is an ordinary element: removed like any other (the deletion dialog's Delete, the
    // Program's `World::remove`), it stays gone for that group, which works by commands; the next
    // group has one.
    let (mut rig, ws, _items) = start();
    let st = ws.tabs_state();
    let members = elements(&mut rig, 700, &["One", "Two", "Three"]);
    rig.tile_group(0, 9, &members, 0);
    let (strip, _) = st.strip_of(9).unwrap();
    rig.w().remove(&[strip]);
    rig.pump();
    assert!(!rig.has(Role::TabList, tabs::TITLE));
    let declared = rig.declares.len();
    rig.tile_group(0, 9, &members, 2);
    rig.tile_group(0, 9, &members[..2], 0);
    assert_eq!(rig.declares.len(), declared, "nothing is declared again for the group");
    assert!(!rig.has(Role::TabList, tabs::TITLE));
    rig.end_group(0, 9);
    assert_eq!(st.count(), 0);
    rig.tile_group(0, 10, &members, 1);
    assert!(rig.has(Role::TabList, tabs::TITLE), "another group has its strip");
}

fn entries(rig: &mut Rig) -> Vec<SwitchEntry> {
    let placed = elements(rig, 800, &["Notes", "Terminal", "Calendar"]);
    vec![
        SwitchEntry { target: placed[0], workspace: 0 },
        SwitchEntry { target: placed[1], workspace: 1 },
        SwitchEntry { target: Placed::Window(7), workspace: 0 },
        SwitchEntry { target: placed[2], workspace: 1 },
    ]
}

#[test]
fn rs_the_switchers_list_shows_the_session_and_a_press_switches() {
    // RS1–RS10: while a session is open a card names its entries, the one used last first, the
    // chosen one marked; a press on a row asks the Stage to show it; the list hides when the
    // session ends and is there again for the next.
    let (mut rig, ws, _items) = start();
    let (m, st) = (ws.model(), ws.switcher_state());
    let es = entries(&mut rig);
    rig.w().set(m.windows, vec![(7, "Firefox".into())]);
    rig.w().set(m.workspace_names, [(0u8, "Home".into()), (1u8, "Work".into())].into_iter().collect());
    rig.pump();
    assert!(!rig.has(Role::Dialog, switcher::TITLE), "no session, no list");
    let before = rig.declares.len();
    rig.switcher(SwitcherEvent::Opened { entries: es.clone(), selected: 1, output: 0 });
    let item = st.item.get().expect("the list's element");
    assert!(st.is_open());
    assert_eq!(&rig.declares[before..], &[(item, 0)]);
    assert!(rig.layers.is_empty() || !rig.layers.iter().any(|l| l.0 == item && l.1 != layer::MENU));
    assert!(rig.shown(item));
    assert_eq!(rig.item_box(item), Some([0.0, 0.0, 1280.0, 800.0]), "over the output");
    assert!(rig.modal.is_empty() && rig.capture.is_empty(), "the session is the Stage's: the list holds nothing");
    assert!(rig.has(Role::Dialog, switcher::TITLE));
    assert!(rig.has(Role::Label, switcher::HELP));
    // The entries in order, each named by what it is and where (RS5, RS6); the chosen one marked.
    let rows: Vec<NodeIdx> = ["Notes, Home", "Terminal, Work", "Firefox, Home", "Calendar, Work"].iter().map(|n| rig.find(Role::ListItem, n)).collect();
    let ys: Vec<f32> = rows.iter().map(|r| rig.d.node_rect(*r).unwrap()[1]).collect();
    assert!(ys.windows(2).all(|p| p[0] < p[1]), "the one used last first: {ys:?}");
    assert_eq!(rows.iter().map(|r| selected(&rig, *r)).collect::<Vec<_>>(), [Some(false), Some(true), Some(false), Some(false)]);
    assert_eq!(rig.text_of(rows[1]), "▸", "the chosen row carries the mark");
    assert_eq!(rig.text_of(rows[0]), "");
    assert_eq!(rig.value(Role::Label, switcher::CHOSEN), "2 of 4 · Terminal · Work");
    let card = rig.d.node_rect(rig.find(Role::Dialog, switcher::TITLE)).unwrap();
    assert!((card[2] - switcher::WIDTH).abs() < 0.5 && (card[0] + card[2] * 0.5 - 640.0).abs() < 1.0, "a card of 520 px in the middle: {card:?}");
    assert!(rig.readable(Role::ListItem, "Firefox, Home"));
    // Another entry chosen: two rows restyled, nothing built.
    rig.d.send(lince_wire::UiEvent::Switcher(SwitcherEvent::Moved { selected: 2 }));
    let n = runs(&mut rig);
    assert!(n <= 2, "another entry chosen re-ran {n} computations");
    assert_eq!(rows.iter().map(|r| selected(&rig, *r)).collect::<Vec<_>>(), [Some(false), Some(false), Some(true), Some(false)]);
    assert_eq!((rig.text_of(rows[1]), rig.text_of(rows[2])), (String::new(), "▸".to_string()));
    assert_eq!(rig.value(Role::Label, switcher::CHOSEN), "3 of 4 · Firefox · Home");
    // A press on a row asks the Stage to show that entry (RS10); the Stage ends the session.
    rig.click(Role::ListItem, "Calendar, Work");
    assert_eq!(rig.activated, vec![es[3].target]);
    rig.switcher(SwitcherEvent::Closed { chosen: None });
    assert!(!st.is_open());
    assert!(!rig.shown(item), "the list hides with the session");
    // The next session: the same element, shown again, declared no second time.
    let declared = rig.declares.len();
    rig.switcher(SwitcherEvent::Opened { entries: es[..2].to_vec(), selected: 0, output: 0 });
    assert_eq!((st.item.get(), rig.declares.len()), (Some(item), declared));
    assert!(rig.shown(item));
    assert!(rig.has(Role::ListItem, "Notes, Home") && !rig.has(Role::ListItem, "Firefox, Home"), "the new session's entries");
    assert_eq!(rig.value(Role::Label, switcher::CHOSEN), "1 of 2 · Notes · Home");
    // An entry left the open session: the Stage sends the whole list again, and the rows follow.
    rig.switcher(SwitcherEvent::Opened { entries: es[1..].to_vec(), selected: 1, output: 0 });
    assert!(!rig.has(Role::ListItem, "Notes, Home"));
    assert_eq!(selected(&rig, rig.find(Role::ListItem, "Firefox, Home")), Some(true));
    assert_eq!(rig.value(Role::Label, switcher::CHOSEN), "2 of 3 · Firefox · Home");
    // Events of a session that is not open change nothing.
    rig.switcher(SwitcherEvent::Closed { chosen: Some(es[2]) });
    rig.switcher(SwitcherEvent::Moved { selected: 0 });
    rig.switcher(SwitcherEvent::Closed { chosen: None });
    assert!(!rig.shown(item));
    // A session on another output: the list is made again in the workspace that output shows,
    // so it shows there (an element pinned to the screen shows where its workspace does).
    rig.d.send(lince_wire::UiEvent::WorkspaceShown { output: 0, workspace: 0 });
    rig.d.send(lince_wire::UiEvent::WorkspaceShown { output: 1, workspace: 3 });
    rig.pump();
    rig.switcher(SwitcherEvent::Opened { entries: es.clone(), selected: 0, output: 1 });
    assert_eq!(rig.declares.last(), Some(&(item, 3)), "declared anew where the session is");
    assert!(rig.shown(item));
    rig.switcher(SwitcherEvent::Closed { chosen: None });
    let declared = rig.declares.len();
    rig.switcher(SwitcherEvent::Opened { entries: es.clone(), selected: 0, output: 1 });
    assert_eq!(rig.declares.len(), declared, "the same output again declares nothing");
    rig.switcher(SwitcherEvent::Closed { chosen: None });
}

#[test]
fn rs_a_long_list_builds_the_rows_in_view_and_keeps_the_chosen_one_in_view() {
    // RS5, RS7: the entries are a virtual list; the chosen entry is brought into view.
    let (mut rig, ws, _items) = start();
    let st = ws.switcher_state();
    let titles: Vec<String> = (0..300).map(|k| format!("Sand {k}")).collect();
    let es: Vec<SwitchEntry> = elements(&mut rig, 2000, &titles.iter().map(String::as_str).collect::<Vec<_>>()).into_iter().map(|target| SwitchEntry { target, workspace: 0 }).collect();
    rig.switcher(SwitcherEvent::Opened { entries: es.clone(), selected: 1, output: 0 });
    let list = rig.find(Role::List, switcher::ENTRIES);
    let shown = rig.d.c.w.lists.get(&list).map_or(0, |l| l.rows.len());
    assert!((1..=24).contains(&shown), "{shown} rows built for 300 entries");
    // Its height is whole rows inside 70 % of the output.
    let h = rig.d.node_rect(list).unwrap()[3];
    assert_eq!(h, switcher::list_height(300, 800.0));
    assert!(h <= 800.0 * switcher::SHARE);
    assert!(!rig.has(Role::ListItem, "Sand 250"));
    // The choice steps to an entry far below: its row comes into view, marked.
    rig.switcher(SwitcherEvent::Moved { selected: 250 });
    rig.pump();
    let row = rig.find(Role::ListItem, "Sand 250");
    assert_eq!(selected(&rig, row), Some(true));
    let (r, l) = (rig.d.node_rect(row).unwrap(), rig.d.node_rect(list).unwrap());
    assert!(r[1] >= l[1] - 0.5 && r[1] + r[3] <= l[1] + l[3] + 0.5, "the chosen row inside the list's viewport: {r:?} in {l:?}");
    assert_eq!(rig.value(Role::Label, switcher::CHOSEN), "251 of 300 · Sand 250");
    assert!(st.is_open());
}
