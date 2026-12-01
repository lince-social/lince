//! The tutorial's card and Overview through the test protocol on the stage double (parity TU, OV).

mod common;

use common::Rig;
use lince_tools_workspace::overview::{fit, item_name, OverviewItem, OverviewSpace, PREVIEW_H};
use lince_tools_workspace::model::{Op, WorkspaceRow};
use lince_tools_workspace::tutorial::{self, Lesson, LessonPage, Mode, Target, TutorialOp};
use lince_tools_workspace::{toolbar, Env, Workspace};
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
fn tu_the_card_shows_the_lesson_and_hands_the_choices_to_the_program() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    // No lesson: the card's layer takes no press (the toolbar under it still works).
    rig.click(Role::Button, "Recenter");
    assert_eq!(rig.camera.len(), 1);
    let lesson = Lesson { title: "Edit mode and the store".into(), mode: Mode::Assisted, intro: None, instructions: "Open Edit mode. Find the store and the workspace controls.".into(), status: "Try the highlighted action, or use Next to perform it. Skip leaves it unchanged.".into(), can_perform: true, next_page: Some("Canvas navigation".into()), can_retry: false, closed_summary: None, target: None, practice: true, samples: Vec::new() };
    rig.w().set(m.lesson, Some(lesson));
    rig.pump();
    // TU6, TU7, TU10.
    let card = rig.find(Role::Group, "Tutorial");
    let r = rig.d.node_rect(card).unwrap();
    assert!((r[0] - 16.0).abs() < 0.5 && (r[1] - 16.0).abs() < 0.5 && r[2] <= 360.0 + 0.5, "{r:?}");
    assert!(rig.has(Role::Label, "Assisted · disposable practice. Close offers Keep or Discard."));
    assert_eq!(rig.value(Role::Label, "Tutorial status"), "Try the highlighted action, or use Next to perform it. Skip leaves it unchanged.");
    for (b, op) in [("Next", TutorialOp::Next), ("Perform this sample action", TutorialOp::Perform), ("Continue: Canvas navigation", TutorialOp::Continue), ("Free", TutorialOp::Mode(Mode::Free)), ("Close", TutorialOp::Close)] {
        rig.click(Role::Button, b);
        assert_eq!(m.take_ops(), [Op::Tutorial(op)], "{b}");
    }
    // The highlight is the Stage's: a cut-out over the target control.
    let target = rig.find(Role::Button, toolbar::EDIT_OFF);
    ws.highlight(rig.w(), Some(target));
    rig.pump();
    assert_eq!(rig.highlight, Some(items.toolbar));
    ws.highlight(rig.w(), None);
    rig.pump();
    assert_eq!(rig.highlight, None);
}

#[test]
fn tu_a_steps_target_is_found_once_highlighted_and_released_when_missing_or_doubled() {
    // TU13–TU15, TU22–TU24: the card finds the step's control by role and name on what is shown.
    let (mut rig, ws, items) = start();
    let m = ws.model();
    let lesson = |target: Option<Target>| Lesson { title: "Canvas navigation".into(), mode: Mode::Assisted, intro: None, instructions: "Bring the view back to the centre.".into(), status: "Waiting.".into(), can_perform: true, next_page: None, can_retry: false, closed_summary: None, target, practice: true, samples: Vec::new() };
    let recenter = Target { role: Role::Button, name: "Recenter".into() };
    rig.w().set(m.lesson, Some(lesson(Some(recenter))));
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Tutorial status"), tutorial::FOUND);
    assert_eq!(rig.highlight, Some(items.toolbar), "the cut-out over the toolbar's Recenter");
    // Missing: interaction is released, no cut-out (TU23).
    rig.w().set(m.lesson, Some(lesson(Some(Target { role: Role::Button, name: "Fly away".into() }))));
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Tutorial status"), tutorial::MISSING);
    assert_eq!(rig.highlight, None);
    // Doubled: two controls answer to the name (TU24); one going makes it unique again.
    let root = rig.w().rt.root();
    let host = rig.w().within(root, |w| w.signal(2usize));
    rig.item(77, "Twins", [600.0, 200.0], [200.0, 100.0], std::rc::Rc::new(move |w: &mut lince_content::world::World, _, root| {
        w.effect(move |w| {
            for _ in 0..w.get(host) {
                lince_controls::look::button(w, root, "Twin", |_w| {});
            }
        });
    }));
    rig.w().set(m.lesson, Some(lesson(Some(Target { role: Role::Button, name: "Twin".into() }))));
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Tutorial status"), tutorial::DOUBLED);
    assert_eq!(rig.highlight, None);
    rig.w().set(host, 1);
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Tutorial status"), tutorial::FOUND);
    assert_eq!(rig.highlight, Some(77));
    // No target: the Program's line, and the cut-out goes.
    rig.w().set(m.lesson, Some(lesson(None)));
    rig.pump();
    assert_eq!(rig.value(Role::Label, "Tutorial status"), "Waiting.");
    assert_eq!(rig.highlight, None);
    // Off the practice workspace a target counts for nothing (TU15).
    let recenter = Target { role: Role::Button, name: "Recenter".into() };
    rig.w().set(m.lesson, Some(lesson(Some(recenter.clone()))));
    rig.pump();
    assert_eq!(rig.highlight, Some(items.toolbar));
    rig.w().set(m.lesson, Some(Lesson { practice: false, ..lesson(Some(recenter)) }));
    rig.pump();
    assert_eq!(rig.highlight, None);
    assert_eq!(rig.value(Role::Label, "Tutorial status"), "Waiting.");
}

#[test]
fn tu_another_page_starts_from_the_card_in_the_lessons_mode() {
    // TU11: "Start another page" lists the handbook's pages the Program gives, in a pane of at
    // most 120 px that builds only the rows in view; a page starts in the running lesson's mode.
    let (mut rig, ws, _items) = start();
    let m = ws.model();
    let pages: Vec<LessonPage> = (0..40).map(|i| LessonPage { page: format!("page-{i}").into(), title: format!("Page {i}").into() }).collect();
    rig.w().set(m.lesson_pages, pages);
    let lesson = Lesson { title: "Areas of influence".into(), mode: Mode::Assisted, intro: None, instructions: "Draw an Area.".into(), status: "Waiting.".into(), can_perform: false, next_page: None, can_retry: false, closed_summary: None, target: None, practice: true, samples: Vec::new() };
    rig.w().set(m.lesson, Some(lesson.clone()));
    rig.pump();
    assert!(rig.has(Role::Label, tutorial::START_WARNING));
    let list = rig.find(Role::List, "Handbook pages");
    let r = rig.d.node_rect(list).unwrap();
    assert!(r[3] <= tutorial::PAGES_MAX_H + 0.5, "{r:?}");
    let built = rig.d.c.w.rows.children(list).count();
    assert!(built > 0 && built <= 12, "only the rows in view and their overscan exist, not 40: {built}");
    rig.click(Role::Button, "Page 1");
    assert_eq!(m.take_ops(), [Op::Tutorial(TutorialOp::Start { page: "page-1".into(), mode: Mode::Assisted })]);
    // In Free, Free; a closed lesson shows only Keep and Discard.
    rig.w().set(m.lesson, Some(Lesson { mode: Mode::Free, ..lesson.clone() }));
    rig.pump();
    rig.click(Role::Button, "Page 0");
    assert_eq!(m.take_ops(), [Op::Tutorial(TutorialOp::Start { page: "page-0".into(), mode: Mode::Free })]);
    rig.w().set(m.lesson, Some(Lesson { closed_summary: Some("Practice stopped.".into()), ..lesson }));
    rig.pump();
    assert!(!rig.has(Role::Label, tutorial::START_WARNING));
}

#[test]
fn tu_assisted_gates_everything_but_the_target_the_card_and_the_samples() {
    // TU26–TU28: in Assisted, on the practice workspace, with the step's target found once, only
    // the target, the card and the lesson's samples take input (and what only navigates); the
    // gate lifts in Free, when the target is missing, off the practice workspace and after Close.
    let (mut rig, ws, items) = start();
    let m = ws.model();
    let lesson = |mode: Mode, name: &str| Lesson { title: "Canvas navigation".into(), mode, intro: None, instructions: "Bring the view back to the centre.".into(), status: "Waiting.".into(), can_perform: true, next_page: None, can_retry: false, closed_summary: None, target: Some(Target { role: Role::Button, name: name.into() }), practice: true, samples: vec![55, 56] };
    // What only navigates says so in its region; bringing Sands here does not navigate.
    let flags = |rig: &mut Rig, name: &str| {
        let n = rig.find(Role::Button, name);
        let r = rig.d.node_rect(n).expect("laid out");
        rig.d.hit([r[0] + r[2] * 0.5, r[1] + r[3] * 0.5]).map(|h| h.4).expect("its region")
    };
    rig.w().set(m.lesson, Some(lesson(Mode::Free, "Recenter")));
    rig.pump();
    assert_eq!(rig.gate, None, "Free gates nothing");
    for name in ["Recenter", "Zoom in", "Zoom out", toolbar::RESET_ZOOM, toolbar::EDIT_OFF] {
        assert_ne!(flags(&mut rig, name) & lince_wire::hit_flags::NAVIGATE, 0, "{name} navigates");
    }
    assert_eq!(flags(&mut rig, "Bring Sands here") & lince_wire::hit_flags::NAVIGATE, 0);
    let recenter = rig.find(Role::Button, "Recenter");
    rig.w().set(m.lesson, Some(lesson(Mode::Assisted, "Recenter")));
    rig.pump();
    let held = Some(vec![(items.toolbar, Some(lince_wire::NodeRef(recenter))), (items.tutorial, None), (55, None), (56, None)]);
    assert_eq!(rig.gate, held, "the target, the card and the samples");
    let sent = rig.gates_sent;
    // A new status line changes nothing the Stage enforces: not sent again.
    rig.w().set(m.lesson, Some(Lesson { status: "Still waiting.".into(), ..lesson(Mode::Assisted, "Recenter") }));
    rig.pump();
    assert_eq!(rig.gates_sent, sent);
    // Missing (TU23), off the practice workspace, after Close: lifted at once (TU28).
    rig.w().set(m.lesson, Some(lesson(Mode::Assisted, "Fly away")));
    rig.pump();
    assert_eq!(rig.gate, None);
    rig.w().set(m.lesson, Some(lesson(Mode::Assisted, "Recenter")));
    rig.pump();
    assert_eq!(rig.gate, held);
    rig.w().set(m.lesson, Some(Lesson { practice: false, ..lesson(Mode::Assisted, "Recenter") }));
    rig.pump();
    assert_eq!(rig.gate, None);
    rig.w().set(m.lesson, Some(lesson(Mode::Assisted, "Recenter")));
    rig.pump();
    assert_eq!(rig.gate, held);
    rig.w().set(m.lesson, Some(Lesson { closed_summary: Some("Practice stopped.".into()), ..lesson(Mode::Assisted, "Recenter") }));
    rig.pump();
    assert_eq!(rig.gate, None);
    rig.w().set(m.lesson, None);
    rig.pump();
    assert_eq!(rig.gate, None);
}

#[test]
fn tu_a_target_in_a_scrolling_panel_is_brought_into_view() {
    // TU14: when the cut-out first appears, the panels around the target scroll it into view. On
    // a short output the General page's last control lies below the panel's fold.
    let mut rig = Rig::new([1280.0, 560.0]);
    let ws = Workspace::install(rig.w(), Env::default());
    rig.seed(&ws);
    rig.d.attach();
    rig.pump();
    rig.click(Role::Button, toolbar::EDIT_OFF);
    let target = rig.find(Role::Button, "Records: ask");
    assert!(!rig.d.visible(target), "below the fold at first");
    let lesson = Lesson { title: "Deletion".into(), mode: Mode::Free, intro: None, instructions: "Find the Records confirmation.".into(), status: "Waiting.".into(), can_perform: false, next_page: None, can_retry: false, closed_summary: None, target: Some(Target { role: Role::Button, name: "Records: ask".into() }), practice: true, samples: Vec::new() };
    rig.w().set(ws.model().lesson, Some(lesson));
    rig.pump();
    assert!(rig.d.visible(target), "scrolled into view");
    assert!(rig.cut_out.is_some(), "and cut out");
}

#[test]
fn ov_four_fingers_up_close_overview() {
    // The Stage's CLOSE_OVERVIEW (four fingers up, or its binding; stage DS-56) closes an open
    // Overview and gives the keyboard back; with Overview closed it does nothing.
    let (mut rig, ws, items) = start();
    let close = |rig: &mut Rig| {
        rig.d.send(lince_wire::UiEvent::Command { seq: 900, item: None, command: lince_wire::screen::command::CLOSE_OVERVIEW });
        rig.pump();
    };
    close(&mut rig);
    assert!(!rig.shown(items.overview) && !rig.modal.contains(&items.overview));
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    assert!(rig.shown(items.overview) && rig.modal.contains(&items.overview));
    close(&mut rig);
    assert!(!rig.shown(items.overview), "closed");
    assert!(!rig.modal.contains(&items.overview), "and no longer modal");
    // Escape after the command finds nothing to close; opening again works.
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    assert!(rig.shown(items.overview));
}

#[test]
fn ov_cards_titles_items_and_the_keyboard() {
    let (mut rig, ws, items) = start();
    let m = ws.model();
    rig.w().set(m.workspaces, vec![WorkspaceRow { id: 1, number: Some(1), name: "Home".into(), active: true }, WorkspaceRow { id: 2, number: Some(2), name: "Lab".into(), active: false }]);
    rig.w().set(m.overview_items, vec![
        (1, OverviewItem { item: 10, name: item_name("Notes\u{7}"), rect: [0.1, 0.1, 0.2, 0.3], focused: true }),
        (1, OverviewItem { item: 11, name: item_name("   "), rect: [0.5, 0.1, 0.2, 0.3], focused: false }),
        (2, OverviewItem { item: 20, name: "Terminal".into(), rect: [0.2, 0.2, 0.3, 0.3], focused: false }),
    ]);
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    assert!(rig.modal.contains(&items.overview));
    // OV8, OV11, OV16.
    assert!(rig.has(Role::Label, "Overview · Monitor 1"));
    assert!(rig.has(Role::Button, "1 · Home · Current") && rig.has(Role::Button, "2 · Lab"));
    assert!(rig.has(Role::Button, "Notes") && rig.has(Role::Button, "Item"));
    // OV18: the keyboard starts on the focused item of the active workspace, outlined by the
    // focus ring however Overview was opened (the old Overview's buttons), and so is every stop.
    assert!(rig.focused_is(Role::Button, "Notes"));
    let w = &rig.d.c.w;
    for name in ["Notes", "Item", "1 · Home · Current", "2 · Lab", "Terminal"] {
        let n = rig.d.find(Role::Button, name).unwrap();
        assert!(w.rows.handlers.get(&n).is_some_and(|h| h.focus_ring), "{name} shows its ring when focused");
    }
    assert!(!w.focus_by_keyboard, "opened without the keyboard");
    // OV19: Right along the card, Down to the next card's title, Up back.
    rig.press(keysym::RIGHT);
    assert!(rig.focused_is(Role::Button, "Item"));
    rig.press(keysym::DOWN);
    assert!(rig.focused_is(Role::Button, "2 · Lab"));
    rig.press(keysym::RIGHT);
    assert!(rig.focused_is(Role::Button, "Terminal"));
    // OV21: Enter opens that workspace and focuses the item; Overview closes.
    rig.press(keysym::RETURN);
    assert_eq!(m.take_ops(), [Op::OpenWorkspace { workspace: 2, item: Some(20) }]);
    assert!(!rig.shown(items.overview) && rig.modal.is_empty());
    // OV5: Escape closes.
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    rig.press(keysym::ESCAPE);
    assert!(!rig.shown(items.overview));
    assert_eq!(item_name(&"x".repeat(200)).chars().count(), 160);
}

/// Overview's live previews (EL-51; stage DS-76, DS-77): a backdrop made under Overview holds the
/// cards' canvas and asks the Stage for each workspace's preview over its card, laid out node for
/// node as Overview's own card; Overview's item buttons lie over the items where the Stage fits
/// them, transparent, their names as tooltips (OV15); the two lists scroll as one, by the wheel
/// and by the keyboard; closing hides both.
#[test]
fn ov_live_previews_lie_under_the_buttons_and_both_lists_scroll_as_one() {
    use lince_content::vocab::layer;
    let (mut rig, ws, items) = start();
    let m = ws.model();
    let rows: Vec<WorkspaceRow> = (1..=5u32).map(|k| WorkspaceRow { id: k, number: Some(k), name: format!("Space {k}").into(), active: k == 1 }).collect();
    rig.w().set(m.workspaces, rows);
    rig.w().set(m.overview_items, vec![
        (1, OverviewItem { item: 10, name: "Notes".into(), rect: [0.0; 4], focused: true }),
        (1, OverviewItem { item: 11, name: "Terminal".into(), rect: [0.0; 4], focused: false }),
        (5, OverviewItem { item: 50, name: "Board".into(), rect: [0.0; 4], focused: false }),
    ]);
    let boxes = |k: u32| match k {
        1 => vec![(10, [0.0, 0.0, 400.0, 300.0]), (11, [600.0, 0.0, 1000.0, 500.0])],
        5 => vec![(50, [0.0, 0.0, 200.0, 100.0])],
        _ => Vec::new(),
    };
    rig.w().set(m.overview_spaces, (1..=5u32).map(|k| OverviewSpace { workspace: k, stage: 10 + k as u8, content: None, boxes: boxes(k) }).collect());
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    let bd = ws.overview_backdrop(rig.w(), items.overview).expect("a backdrop under Overview");
    assert!(rig.shown(bd) && rig.shown(items.overview));
    // The backdrop to the top of the layer, then Overview over it.
    assert_eq!(rig.layers, [(bd, layer::PANEL), (items.overview, layer::PANEL)]);
    assert_eq!(rig.declares.last().map(|d| d.0), Some(bd));
    // One preview per card, the backdrop's, showing its Stage workspace, cut by the list's viewport.
    let shown: Vec<(u32, u8)> = rig.previews.iter().filter(|((i, _), _)| *i == bd).map(|((_, k), p)| (*k, p.3)).collect();
    assert_eq!(shown, [(1, 11), (2, 12), (3, 13), (4, 14), (5, 15)]);
    assert!(rig.previews.values().all(|p| p.2 != 0), "cut by the list's viewport");
    // Each preview's box is Overview's own card's preview box (the same layout, node for node).
    for k in 1..=5u32 {
        let title = rig.find(Role::Button, &format!("{k} · Space {k}{}", if k == 1 { " · Current" } else { "" }));
        let w = rig.w();
        let card = w.rows.parent[title as usize];
        let pbox = w.rows.children(card).nth(1).expect("the preview's box");
        let (_, _, own) = w.region_of(pbox).expect("laid out");
        assert_eq!(rig.previews[&(bd, k)].1, own, "card {k}");
    }
    // The item buttons lie where the Stage fits the items, transparent, named, with tooltips.
    let notes = rig.find(Role::Button, "Notes");
    let w = rig.w();
    let pbox = w.rows.parent[notes as usize];
    let width = w.rows.lbox[pbox as usize].w;
    assert_eq!(width, 960.0);
    let want = fit([0.0, 0.0, 1000.0, 500.0], [width, PREVIEW_H], [0.0, 0.0, 400.0, 300.0]);
    let b = w.rows.lbox[notes as usize];
    let close = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(close(b.x, want[0]) && close(b.y, want[1]) && close(b.w, want[2]) && close(b.h, want[3]), "{b:?} against {want:?}");
    assert_eq!(w.styles.v(w.rows.vstyle[notes as usize]).fill, 0, "transparent over the preview");
    assert_eq!(w.rows.children(notes).count(), 0, "the preview shows the item: no label drawn over it");
    assert_eq!(w.rows.handlers.get(&notes).and_then(|h| h.tooltip.clone()).as_deref(), Some("Notes"));
    assert!(rig.focused_is(Role::Button, "Notes"));
    // The wheel over the list moves both lists alike, in one turn.
    let list_of = |w: &mut lince_content::world::World, item| -> u32 {
        let root = w.items[&item].root;
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            if w.rows.kind[n as usize] == lince_content::rows::NodeKind::Scroll {
                return w.rows.inner[n as usize];
            }
            stack.extend(w.rows.children(n));
        }
        panic!("no list")
    };
    let (own, under) = (list_of(rig.w(), items.overview), list_of(rig.w(), bd));
    assert!(rig.d.wheel([640.0, 400.0], 120.0), "the list takes the wheel");
    rig.pump();
    // Both alike; 120 px, on whole device px (Content snaps boxes to the device grid).
    let (a, b) = (rig.d.scroll_offset(items.overview, own), rig.d.scroll_offset(bd, under));
    assert_eq!(a, b, "both lists alike");
    assert!(a.is_some_and(|a| (a - 120.0).abs() < 1.0), "{a:?}");
    // Down to the last card's title: brought into view, both lists following.
    for _ in 0..4 {
        rig.press(keysym::DOWN);
    }
    assert!(rig.focused_is(Role::Button, "5 · Space 5"));
    let (a, b) = (rig.d.scroll_offset(items.overview, own), rig.d.scroll_offset(bd, under));
    assert_eq!(a, b);
    assert!(a > Some(120.0), "{a:?}");
    let last = rig.find(Role::Button, "5 · Space 5");
    assert!(rig.d.visible(last), "the focused title shows");
    // Escape hides both.
    rig.press(keysym::ESCAPE);
    assert!(!rig.shown(items.overview) && !rig.shown(bd));
}

/// The pointer over one of Overview's buttons highlights it (C-119's hover): an item button over
/// its live preview takes a tint and the accent's border, a card's title a tint, and each goes
/// back when the pointer leaves it; the Stage tells Content only when the pointer enters and
/// leaves. The backdrop under Overview is no group of the accessibility tree: it has nothing to
/// say, Overview says it all.
#[test]
fn ov_the_pointer_over_a_button_highlights_it_and_the_backdrop_stays_out_of_the_tree() {
    use lince_controls::look::HOVER_TINT;
    let (mut rig, ws, items) = start();
    let m = ws.model();
    rig.w().set(m.workspaces, vec![WorkspaceRow { id: 1, number: Some(1), name: "Home".into(), active: true }]);
    rig.w().set(m.overview_items, vec![
        (1, OverviewItem { item: 10, name: "Notes".into(), rect: [0.0; 4], focused: false }),
        (1, OverviewItem { item: 11, name: "Terminal".into(), rect: [0.0; 4], focused: false }),
    ]);
    rig.w().set(m.overview_spaces, vec![OverviewSpace { workspace: 1, stage: 11, content: None, boxes: vec![(10, [0.0, 0.0, 400.0, 300.0]), (11, [600.0, 0.0, 1000.0, 500.0])] }]);
    let _ = rig.d.c.take_access_updates();
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    let (notes, terminal) = (rig.find(Role::Button, "Notes"), rig.find(Role::Button, "Terminal"));
    let title = rig.find(Role::Button, "1 · Home · Current");
    let fill = |rig: &mut Rig, n: u32| {
        let w = rig.w();
        let v = *w.styles.v(w.rows.vstyle[n as usize]);
        (v.fill, v.border_colour)
    };
    let centre = |rig: &Rig, n: u32| {
        let r = rig.d.node_rect(n).expect("laid out");
        [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]
    };
    assert_eq!(fill(&mut rig, notes).0, 0, "transparent over its preview");
    // The styles hold the theme's resolved colours.
    let (hover_tint, accent) = (lince_controls::theme::literal(rig.w(), HOVER_TINT), lince_controls::theme::literal(rig.w(), lince_controls::look::ACCENT));
    let p = centre(&rig, notes);
    rig.d.hover(Some(p));
    assert_eq!(fill(&mut rig, notes), (hover_tint, accent));
    // Straight onto the other: the first goes back.
    let p = centre(&rig, terminal);
    rig.d.hover(Some(p));
    assert_eq!(fill(&mut rig, notes).0, 0);
    assert_eq!(fill(&mut rig, terminal).0, hover_tint);
    let p = centre(&rig, title);
    rig.d.hover(Some(p));
    // A workspace's row is the old bordered row: the pointer over it changes nothing.
    assert_eq!((fill(&mut rig, terminal).0, fill(&mut rig, title).0), (0, 0));
    rig.d.hover(None);
    assert_eq!(fill(&mut rig, title).0, 0);
    // The accessibility tree has no node for the backdrop.
    let updates = rig.d.c.take_access_updates();
    let backdrop = updates.iter().flat_map(|u| u.nodes.iter()).any(|(_, n)| n.label() == Some(lince_tools_workspace::overview::BACKDROP));
    assert!(!backdrop, "the backdrop is not a group of the tree");
}

/// An item's button dragged onto another card's preview (OV24–OV32, stage DS-81): past 5 px the
/// Stage is asked to take the drag, carrying the item, with the floating card made on demand; over
/// a card its preview is outlined and the floating card says where the item goes; near the list's
/// bottom the lists scroll; the end clears the outline and stops the scrolling; once the item
/// shows in its new card (the Program's refresh), its button there has the keyboard.
#[test]
fn ov_an_item_dragged_onto_another_cards_preview_moves_there_and_keeps_the_keyboard() {
    use lince_content::rows::NodeIdx;
    use lince_tools_workspace::overview::{DRAG_ANYWHERE, TARGET_BORDER};
    use lince_wire::{Mods, PointerKind, PointerSource, PreviewAt, UiEvent, button};
    let (mut rig, ws, items) = start();
    let m = ws.model();
    let rows = |active: u32| vec![WorkspaceRow { id: 1, number: Some(1), name: "Home".into(), active: active == 1 }, WorkspaceRow { id: 2, number: Some(2), name: "Work".into(), active: active == 2 }];
    rig.w().set(m.workspaces, rows(1));
    rig.w().set(m.overview_items, vec![(1, OverviewItem { item: 10, name: "Notes".into(), rect: [0.0; 4], focused: false })]);
    rig.w().set(m.overview_spaces, vec![
        OverviewSpace { workspace: 1, stage: 11, content: None, boxes: vec![(10, [0.0, 0.0, 400.0, 300.0])] },
        OverviewSpace { workspace: 2, stage: 12, content: Some([0.0, 0.0, 800.0, 400.0]), boxes: vec![] },
    ]);
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    let backdrop = rig.previews.keys().next().expect("the backdrop's previews").0;
    let notes = rig.find(Role::Button, "Notes");
    let r = rig.d.node_rect(notes).expect("laid out");
    let (item, node, bind_gen, local, _) = rig.d.hit([r[0] + r[2] / 2.0, r[1] + r[3] / 2.0]).expect("the button");
    assert_eq!(item, items.overview);
    let pointer = |rig: &mut Rig, kind: PointerKind, dy: f32| {
        rig.d.send(UiEvent::Pointer { seq: 0, source: PointerSource::Mouse, item, node, bind_gen, kind, local: [local[0], local[1] + dy], mods: Mods(0), pen: None, time: 0 });
        rig.pump();
    };
    pointer(&mut rig, PointerKind::Press { button: button::LEFT, clicks: 1 }, 0.0);
    pointer(&mut rig, PointerKind::Motion, 3.0);
    assert!(rig.preview_drags.is_empty(), "under 5 px it is still a press");
    pointer(&mut rig, PointerKind::Motion, 8.0);
    let card = match rig.preview_drags.as_slice() {
        [(i, n, 10, Some(card))] if *i == items.overview && *n == node.0 => *card,
        other => panic!("one drag of Notes with a floating card: {other:?}"),
    };
    assert!(rig.declares.iter().any(|(i, _)| *i == card), "the floating card made on demand");
    // The floating card's text (its root's card's label).
    let text = |rig: &mut Rig| {
        let w = rig.w();
        let root = w.items.get(&card).expect("the card").root;
        let frame: NodeIdx = w.rows.children(root).next().expect("its frame");
        let label = w.rows.children(frame).next().expect("its text");
        rig.text_of(label)
    };
    assert_eq!(text(&mut rig), DRAG_ANYWHERE);
    // The Stage takes the press: no click (Overview stays open, nothing opened).
    pointer(&mut rig, PointerKind::Cancel, 8.0);
    pointer(&mut rig, PointerKind::Release { button: button::LEFT }, 8.0);
    assert!(rig.shown(items.overview), "a drag is not a click");
    // Over Work's card: its preview outlined, the floating card says so.
    let work_title = rig.find(Role::Button, "2 · Work");
    let work_preview = {
        let w = rig.w();
        let card_node = w.rows.parent[work_title as usize];
        let pbox = w.rows.children(card_node).nth(1).expect("the preview's box");
        // Its outline is on a frame of its own, first under the item buttons.
        w.rows.children(pbox).next().expect("the preview's frame")
    };
    let border = |rig: &mut Rig, n: NodeIdx| {
        let w = rig.w();
        let v = *w.styles.v(w.rows.vstyle[n as usize]);
        (v.border, v.border_colour)
    };
    // At rest the preview has no border, as the old one (the item buttons draw the boxes).
    assert_eq!(border(&mut rig, work_preview).0, 0.0);
    let to_work = PreviewAt { owner: backdrop, key: 2, workspace: 12 };
    rig.d.send(UiEvent::PreviewDrag { item: items.overview, over: Some(to_work), at: [200.0, 200.0] });
    rig.pump();
    let accent = lince_controls::theme::literal(rig.w(), lince_controls::look::ACCENT);
    assert_eq!(border(&mut rig, work_preview), (TARGET_BORDER, accent));
    assert_eq!(text(&mut rig), "Move Notes to Work · Escape cancels");
    // Near the list's bottom edge the lists scroll by themselves; in the middle they stop.
    let group = 0x4F56_0000_0000_0000 | u64::from(items.overview);
    let list_bottom = {
        let w = rig.w();
        let card_node = w.rows.parent[work_title as usize];
        let list = w.rows.parent[card_node as usize];
        let (_, _, b) = w.region_of(list).expect("the list's box");
        b[1] + b[3]
    };
    rig.d.send(UiEvent::PreviewDrag { item: items.overview, over: Some(to_work), at: [200.0, list_bottom - 2.0] });
    rig.pump();
    assert!(rig.w().edge_scrolling(group), "near the bottom it scrolls");
    // Released over Work: the outline goes, the scrolling stops, nothing else moves yet.
    rig.d.send(UiEvent::PreviewDragEnded { item: items.overview, carry: 10, moved: Some(to_work) });
    rig.pump();
    assert_eq!(border(&mut rig, work_preview).0, 0.0);
    assert!(!rig.w().edge_scrolling(group), "the end stops it");
    // The Program carried the move out and refreshed Overview: Notes is in Work's card, and its
    // button there has the keyboard; Overview is still open on the same active workspace.
    rig.w().set(m.overview_items, vec![(2, OverviewItem { item: 10, name: "Notes".into(), rect: [0.0; 4], focused: false })]);
    rig.w().set(m.overview_spaces, vec![
        OverviewSpace { workspace: 1, stage: 11, content: None, boxes: vec![] },
        OverviewSpace { workspace: 2, stage: 12, content: Some([0.0, 0.0, 800.0, 400.0]), boxes: vec![(10, [0.0, 0.0, 400.0, 300.0])] },
    ]);
    rig.pump();
    assert!(rig.focused_is(Role::Button, "Notes"), "the moved item's button has the keyboard");
    let focused = rig.focused().expect("focus");
    let w = rig.w();
    let in_card = w.rows.parent[w.rows.parent[focused as usize] as usize];
    let title = w.rows.children(in_card).next().expect("its card's title");
    assert_eq!(rig.text_of(title), "2 · Work");
    assert!(rig.shown(items.overview));
}

/// Edge scrolling (OV33–OV34) on the lists' shared offset: a drag's pointer near the bottom of the
/// list scrolls both lists by themselves, faster the nearer the edge, by the time that passed
/// (not by the steps taken); leaving the band stops it, and the end stops it.
#[test]
fn ov_a_drag_near_the_lists_edge_scrolls_both_lists_by_themselves() {
    use lince_content::scroll::edge_depth;
    // The band: 10 % of the height, at most 32 px; linear from its inner edge to the edge.
    assert_eq!(edge_depth(100.0, 400.0), 0.0);
    assert_eq!(edge_depth(0.0, 400.0), -1.0);
    assert!((edge_depth(384.0, 400.0) - 0.5).abs() < 1e-6, "16 px into a 32 px band");
    assert!((edge_depth(395.0, 100.0) - 1.0).abs() < 1e-6 && edge_depth(85.0, 100.0) == 0.0, "10 px band of a 100 px list");
    let (mut rig, ws, items) = start();
    let m = ws.model();
    rig.w().set(m.workspaces, (1..=8u32).map(|k| WorkspaceRow { id: k, number: Some(k), name: format!("Space {k}").into(), active: k == 1 }).collect());
    ws.open_overview(rig.w(), items.overview);
    rig.pump();
    let group = 0x4F56_0000_0000_0000 | u64::from(items.overview);
    let offset = |rig: &mut Rig| rig.w().scroll_group_offset(group).unwrap_or([0.0; 2])[1];
    assert_eq!(offset(&mut rig), 0.0);
    // Pointer 4 px from the bottom: about 7/8 of full speed (a viewport height a second).
    let list_h = {
        let title = rig.find(Role::Button, "1 · Space 1 · Current");
        let w = rig.w();
        let card = w.rows.parent[title as usize];
        let list = w.rows.parent[card as usize];
        w.rows.lbox[list as usize].h
    };
    ws.overview_edge(rig.w(), items.overview, Some(list_h - 4.0));
    let t0 = std::time::Instant::now();
    while t0.elapsed() < std::time::Duration::from_millis(200) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rig.pump();
    }
    let moved = offset(&mut rig);
    let expected = 0.875 * list_h * t0.elapsed().as_secs_f32();
    assert!(moved > 0.4 * expected && moved < 1.3 * expected, "{moved} px against about {expected}");
    // Out of the band: it stops.
    ws.overview_edge(rig.w(), items.overview, Some(list_h / 2.0));
    std::thread::sleep(std::time::Duration::from_millis(50));
    rig.pump();
    let held = offset(&mut rig);
    std::thread::sleep(std::time::Duration::from_millis(50));
    rig.pump();
    assert_eq!(offset(&mut rig), held, "stopped");
    // Back at the edge until the end: it stops there by itself.
    ws.overview_edge(rig.w(), items.overview, Some(list_h));
    let t0 = std::time::Instant::now();
    while rig.w().edge_scrolling(group) && t0.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        rig.pump();
    }
    assert!(!rig.w().edge_scrolling(group), "it stopped at the end");
    assert!(offset(&mut rig) > held);
}
