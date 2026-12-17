//! The selection (`05al`, DS-35) and removing elements (DS-36) on a Stage with no GPU: the test
//! plays Content (and Dynamics where cards are bodies).

use lince_scene::{Batch, BatchSink, Pid, PlacementValue, SceneOp, Visibility};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::{ScreenPin, Visible, command};
use lince_wire::{
    Arrangement, ContentEnds, CursorShape, DynCmd, GraphLayout, HitMap, HitRegion, ItemId,
    ItemUpdate, Mods, NO_GROUP, NodeRef, PointerKind, ShellRequest, SpawnMode, SpawnRow, Txn,
    UiEvent, button, hit_flags,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

const PA: Pid = Pid(0xA00);
const PT: Pid = Pid(0xB00);
const WS: Pid = Pid(0xC00);

/// A sink the test reads: batches cross back on a channel.
struct ChanSink(mpsc::Sender<Batch>);

impl BatchSink for ChanSink {
    fn push(&mut self, batch: Batch) {
        let _ = self.0.send(batch);
    }
    fn pump(&mut self) -> bool {
        true
    }
}

/// Canvas view 0 on the origin at zoom 1 (device = world + (400, 240)): card A (row 0) of
/// 200 × 100 centred at world (−150, 0), so device 150–350 × 190–290, and card B (row 1) centred at
/// (150, 0), device 450–650. Each card has a body region that drags (not a control) and a button
/// at device (160–180, 230–250) for A, (460–480, …) for B. Row 2 is a toolbar of 100 × 30 pinned
/// to the screen's top-left, with a button over all of it. A and the toolbar are saved (pids).
fn start() -> (StageHandle, ContentEnds, [ItemId; 3], mpsc::Receiver<Batch>) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (tx, rx) = mpsc::channel();
    let (mut stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let a = s
            .add_item(
                ws,
                Pose::flat(-150.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("a");
        let b = s
            .add_item(
                ws,
                Pose::flat(150.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("b");
        let t = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [50.0, 15.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("toolbar");
        s.set_batch_sink(Box::new(ChanSink(tx)));
        s.set_workspace_pid(ws, WS);
        s.set_item_pid(a, PA);
        s.set_item_pid(t, PT);
        [a, b, t]
    })
    .expect("stage");
    let card = |n: u32| {
        Arc::new(HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(n),
                1,
                hit_flags::DRAG,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [10.0, 40.0, 20.0, 20.0],
                NodeRef(n + 1),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            ),
        ]))
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Pin {
            item: items[2],
            pin: Some(ScreenPin::at([10.0, 10.0])),
        });
        t.items.push(ItemUpdate {
            item: items[0],
            hit: Some(card(10)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: items[1],
            hit: Some(card(20)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: items[2],
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0.0, 0.0, 100.0, 30.0],
                NodeRef(30),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            )]))),
            ..Default::default()
        });
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (ptx, prx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[2],
            reply: ptx,
        });
        let p = prx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    drain(&mut content);
    (stage, content, items, rx)
}

fn send(content: &mut ContentEnds, turn: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

fn drain(content: &mut ContentEnds) -> Vec<UiEvent> {
    let mut out = Vec::new();
    while let Some(e) = content.ui_rx.recv() {
        out.push(e);
    }
    out
}

/// Everything Content has heard once the Stage answers a probe sent now: the events of all the
/// input sent before it, which the Stage handles in order. However slow the machine, nothing
/// those inputs caused is still on its way.
fn barrier(stage: &mut StageHandle, content: &mut ContentEnds) -> Vec<UiEvent> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    drain(content)
}

/// Everything Content has heard once the Stage has applied more than `before` transactions: the
/// events of the transactions sent before.
fn applied(stage: &mut StageHandle, content: &mut ContentEnds, before: u64) -> Vec<UiEvent> {
    let deadline = Instant::now() + PATIENCE;
    while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) <= before {
        assert!(Instant::now() < deadline, "the transaction was applied");
        std::thread::sleep(Duration::from_millis(1));
    }
    barrier(stage, content)
}

fn txns(stage: &StageHandle) -> u64 {
    stage.status.txns.load(std::sync::atomic::Ordering::Relaxed)
}

/// Every event until one `pick` accepts (included), within the ceiling.
fn until(
    content: &mut ContentEnds,
    what: &str,
    mut pick: impl FnMut(&UiEvent) -> bool,
) -> Vec<UiEvent> {
    let deadline = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        for e in drain(content) {
            let done = pick(&e);
            seen.push(e);
            if done {
                return seen;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out waiting for {what}; heard {seen:?}");
}

/// The first event `pick` accepts, within the ceiling.
fn wait_for<T>(
    content: &mut ContentEnds,
    what: &str,
    mut pick: impl FnMut(&UiEvent) -> Option<T>,
) -> T {
    let deadline = Instant::now() + PATIENCE;
    let mut seen = Vec::new();
    while Instant::now() < deadline {
        for e in drain(content) {
            if let Some(t) = pick(&e) {
                return t;
            }
            seen.push(format!("{e:?}"));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out waiting for {what}; heard {seen:?}");
}

fn selection(content: &mut ContentEnds) -> Vec<ItemId> {
    wait_for(content, "a selection", |e| {
        if let UiEvent::Selection { items, .. } = e {
            Some(items.clone())
        } else {
            None
        }
    })
}

fn click(stage: &mut StageHandle, btn: u32, pos: [f64; 2]) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Press { button: btn },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Release { button: btn },
    });
}

/// A key by evdev code, pressed and released, through the Stage's keymap.
fn key(stage: &mut StageHandle, code: u32) {
    stage.send(StageCtl::RawKey {
        code,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    stage.send(StageCtl::RawKey {
        code,
        pressed: false,
        t_dev: lince_wire::now_ns(),
    });
}

const KEY_DELETE: u32 = 111;
const KEY_ESC: u32 = 1;

fn shown(stage: &mut StageHandle) -> Vec<u32> {
    stage.send(StageCtl::Redraw { output: 0 });
    let mut rows: Vec<u32> = stage
        .probe(0)
        .map(|p| p.visible.iter().map(|v| v.0).collect())
        .unwrap_or_default();
    rows.extend(
        stage
            .probe(1)
            .map(|p| p.visible.iter().map(|v| v.0).collect::<Vec<_>>())
            .unwrap_or_default(),
    );
    rows
}

#[test]
fn toolbar_width_steps_resize_the_selected_card_and_refuse_the_toolbar_alone() {
    let (mut stage, mut content, [a, _, toolbar], batches) = start();
    stage.send(StageCtl::EditMode { on: true });
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    for (turn, cmd, width) in [
        (2, command::ITEM_WIDTH_GROW, 264.0),
        (3, command::ITEM_WIDTH_SHRINK, 200.0),
    ] {
        click(&mut stage, button::LEFT, [60.0, 25.0]);
        let events = barrier(&mut stage, &mut content);
        assert!(events.iter().any(|e| matches!(e, UiEvent::Pointer {
            item, kind: PointerKind::Press { .. }, ..
        } if *item == toolbar)));
        let before = txns(&stage);
        send(&mut content, turn, |t| {
            t.shell.push(ShellRequest::Command { command: cmd })
        });
        let events = applied(&mut stage, &mut content, before);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, UiEvent::CommandRefused { .. })),
            "{events:?}"
        );
        let batch = batches.recv_timeout(PATIENCE).expect("resize saved");
        let resized = batch.ops.iter().find_map(|op| match op {
            SceneOp::SetPlacement { pid: PA, value: PlacementValue::Natural(size) } => Some(*size),
            _ => None,
        });
        assert_eq!(resized, Some([width, 100.0]), "{batch:?}");
    }
    click(&mut stage, button::LEFT, [400.0, 400.0]);
    assert!(selection(&mut content).is_empty());
    click(&mut stage, button::LEFT, [60.0, 25.0]);
    let before = txns(&stage);
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::ITEM_WIDTH_GROW,
        })
    });
    let events = applied(&mut stage, &mut content, before);
    let pinned = events.iter().any(|e| match e {
        UiEvent::CommandRefused { reason, .. } => reason.contains("pinned"),
        _ => false,
    });
    assert!(pinned, "{events:?}");
    stage.stop().expect("clean stop");
}

#[test]
fn in_edit_mode_a_press_selects_an_element_and_delete_asks_to_remove_it() {
    let (mut stage, mut content, [a, b, _t], _rx) = start();
    stage.send(StageCtl::EditMode { on: true });
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    key(&mut stage, KEY_DELETE);
    assert_eq!(
        wait_for(&mut content, "the delete request", |e| {
            if let UiEvent::DeleteRequest { items, .. } = e {
                Some(items.clone())
            } else {
                None
            }
        }),
        vec![a]
    );
    click(&mut stage, button::LEFT, [470.0, 240.0]);
    let mut heard = until(
        &mut content,
        "B selected",
        |e| matches!(e, UiEvent::Selection { items, .. } if items.as_slice() == [b]),
    );
    heard.extend(barrier(&mut stage, &mut content));
    assert!(!heard.iter().any(|e| matches!(e, UiEvent::Pointer { item, kind: PointerKind::Press { .. }, .. } if *item == b)), "{heard:?}");
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    click(&mut stage, button::LEFT, [550.0, 270.0]);
    assert_eq!(selection(&mut content), vec![b]);
    click(&mut stage, button::LEFT, [400.0, 400.0]);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    key(&mut stage, KEY_DELETE);
    assert!(
        !barrier(&mut stage, &mut content)
            .iter()
            .any(|e| matches!(e, UiEvent::DeleteRequest { .. }))
    );
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    key(&mut stage, KEY_ESC);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::DELETE_SELECTION,
        })
    });
    assert_eq!(
        wait_for(&mut content, "the command's request", |e| {
            if let UiEvent::DeleteRequest { items, .. } = e {
                Some(items.clone())
            } else {
                None
            }
        }),
        vec![a]
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_field_types_its_own_delete_and_presses_in_normal_mode_clear_the_selection() {
    let (mut stage, mut content, [a, b, _t], _rx) = start();
    stage.send(StageCtl::Focus { item: b });
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [250.0, 240.0]);
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(selection(&mut content), vec![a]);
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: a, reply: tx });
    assert_eq!(
        rx.recv_timeout(PATIENCE).expect("probe").focus_item,
        None,
        "selecting cleared the focus"
    );
    stage.send(StageCtl::Focus { item: b });
    key(&mut stage, KEY_DELETE);
    let mut heard = until(
        &mut content,
        "the key",
        |e| matches!(e, UiEvent::Key { item, pressed: false, .. } if *item == b),
    );
    heard.extend(barrier(&mut stage, &mut content));
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, UiEvent::Key { item, pressed: true, .. } if *item == b)),
        "{heard:?}"
    );
    assert!(
        !heard
            .iter()
            .any(|e| matches!(e, UiEvent::DeleteRequest { .. })),
        "{heard:?}"
    );
    click(&mut stage, button::LEFT, [60.0, 25.0]);
    assert!(
        !barrier(&mut stage, &mut content)
            .iter()
            .any(|e| matches!(e, UiEvent::Selection { .. }))
    );
    click(&mut stage, button::LEFT, [550.0, 270.0]);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    click(&mut stage, button::RIGHT, [400.0, 400.0]);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    stage.stop().expect("clean stop");
}

#[test]
fn a_removed_element_is_hidden_for_good_and_its_removal_is_one_batch() {
    let (mut stage, mut content, [a, b, t], rx) = start();
    send(&mut content, 2, |tx| {
        tx.shell.push(ShellRequest::Reveal {
            item: t,
            trigger: a,
            hide_ms: 100,
        })
    });
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    assert!(
        !shown(&mut stage).contains(&2),
        "the toolbar waits for its trigger"
    );
    stage.send(StageCtl::EditMode { on: true });
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    stage.send(StageCtl::EditMode { on: false });
    stage.send(StageCtl::Focus { item: a });
    drain(&mut content);
    send(&mut content, 3, |tx| {
        tx.shell.push(ShellRequest::Remove { items: vec![a] })
    });
    let batch = rx.recv_timeout(PATIENCE).expect("a batch");
    assert_ne!(batch.group, 0, "undoable");
    assert_eq!(
        batch.ops,
        vec![
            SceneOp::SetPlacement {
                pid: PT,
                value: PlacementValue::Visibility(Visibility::Always)
            },
            SceneOp::RemovePlacement(PA)
        ],
        "the toolbar it revealed is shown always, saved before its trigger goes"
    );
    assert_eq!(
        selection(&mut content),
        Vec::<ItemId>::new(),
        "it left the selection"
    );
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    let rows = shown(&mut stage);
    assert!(
        !rows.contains(&0) && rows.contains(&1) && rows.contains(&2),
        "A is gone, the toolbar shows: {rows:?}"
    );
    let (ptx, prx) = mpsc::channel();
    stage.send(StageCtl::HitProbe {
        item: b,
        reply: ptx,
    });
    assert_eq!(
        prx.recv_timeout(PATIENCE).expect("probe").focus_item,
        None,
        "the keyboard left it"
    );
    click(&mut stage, button::LEFT, [250.0, 240.0]);
    let before = txns(&stage);
    send(&mut content, 4, |tx| {
        tx.shell.push(ShellRequest::Visible {
            item: a,
            visible: Visible::Shown(true),
        })
    });
    let heard = applied(&mut stage, &mut content, before);
    assert!(
        !heard
            .iter()
            .any(|e| matches!(e, UiEvent::Pointer { item, .. } if *item == a)),
        "no press reached it: {heard:?}"
    );
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    assert!(
        !shown(&mut stage).contains(&0),
        "a rule does not show it again"
    );
    let before = txns(&stage);
    send(&mut content, 5, |tx| {
        tx.shell.push(ShellRequest::Remove {
            items: vec![a, 9_999],
        })
    });
    applied(&mut stage, &mut content, before);
    assert!(rx.try_recv().is_err(), "nothing more to save");
    let before = txns(&stage);
    send(&mut content, 6, |tx| {
        tx.shell.push(ShellRequest::Remove { items: vec![b] })
    });
    applied(&mut stage, &mut content, before);
    assert!(rx.try_recv().is_err(), "an unsaved element saves nothing");
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    assert!(!shown(&mut stage).contains(&1));
    stage.stop().expect("clean stop");
}

#[test]
fn a_removed_card_leaves_its_owner_and_dynamics_and_a_removed_owner_takes_its_cards() {
    let (ends, mut content, mut dynamics) = lince_wire::channels().expect("channels");
    let (mut stage, _grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 0.2);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [1_000.0, 1_000.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    let row = |key: u64| SpawnRow {
        key,
        record: 100 + key,
        order: key as u32,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2), row(3)],
            mode: SpawnMode::AtSource,
        });
    });
    let cards = wait_for(&mut content, "the cards", |e| {
        if let UiEvent::Spawned { items, .. } = e {
            Some(items.iter().map(|i| i.1).collect::<Vec<_>>())
        } else {
            None
        }
    });
    let deadline = Instant::now() + PATIENCE;
    let mut bodies = 0;
    while bodies < 3 && Instant::now() < deadline {
        while let Some(c) = dynamics.cmd_rx.recv() {
            bodies += usize::from(matches!(c, DynCmd::AddBody { .. }));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(bodies, 3, "three bodies");
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Remove {
            items: vec![cards[0]],
        })
    });
    let removed = |dynamics: &mut lince_wire::DynamicsEnds, n: usize| {
        let deadline = Instant::now() + PATIENCE;
        let (mut bodies, mut areas) = (0, 0);
        while bodies < n && Instant::now() < deadline {
            while let Some(c) = dynamics.cmd_rx.recv() {
                bodies += usize::from(matches!(c, DynCmd::RemoveBody { .. }));
                areas += usize::from(matches!(c, DynCmd::RemoveArea { .. }));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(30));
        while let Some(c) = dynamics.cmd_rx.recv() {
            bodies += usize::from(matches!(c, DynCmd::RemoveBody { .. }));
            areas += usize::from(matches!(c, DynCmd::RemoveArea { .. }));
        }
        (bodies, areas)
    };
    assert_eq!(removed(&mut dynamics, 1), (1, 0), "one body");
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Remove { items: vec![owner] })
    });
    assert_eq!(
        removed(&mut dynamics, 2),
        (2, 1),
        "two bodies and the owner's Area"
    );
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    stage.send(StageCtl::Redraw { output: 0 });
    let visible = stage.probe(0).map(|p| p.visible.len()).unwrap_or(99);
    assert_eq!(visible, 0, "nothing of the owner shows");
    stage.stop().expect("clean stop");
}

#[test]
fn an_edit_body_region_grabs_an_element_between_its_controls_in_edit_mode_only() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (card, bar)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        let bar = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [80.0, 15.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("toolbar");
        (card, bar)
    })
    .expect("stage");
    send(&mut content, 1, |t| {
        let body = HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(1),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        )]);
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(body)),
            ..Default::default()
        });
        let bar_map = HitMap::new(vec![
            HitRegion::rect(
                [0.0, 0.0, 160.0, 30.0],
                NodeRef(10),
                1,
                hit_flags::EDIT_BODY,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [0.0, 0.0, 30.0, 30.0],
                NodeRef(11),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            ),
            HitRegion::rect(
                [130.0, 0.0, 30.0, 30.0],
                NodeRef(12),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            ),
        ]);
        t.items.push(ItemUpdate {
            item: bar,
            hit: Some(Arc::new(bar_map)),
            ..Default::default()
        });
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: bar,
            reply: tx,
        });
        if rx
            .recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 1)
        {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    drain(&mut content);
    let pressed = |e: &UiEvent, item: ItemId| matches!(e, UiEvent::Pointer { item: i, kind: PointerKind::Press { .. }, .. } if *i == item);
    click(&mut stage, button::LEFT, [400.0, 240.0]);
    let mut heard = until(&mut content, "the card's press", |e| pressed(e, card));
    heard.extend(barrier(&mut stage, &mut content));
    assert!(!heard.iter().any(|e| pressed(e, bar)), "{heard:?}");
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [400.0, 240.0]);
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(selection(&mut content), vec![card]);
    stage.send(StageCtl::EditMode { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [420.0, 300.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [420.0, 300.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    assert_eq!(selection(&mut content), vec![bar]);
    let deadline = Instant::now() + PATIENCE;
    loop {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox {
            item: bar,
            reply: tx,
        });
        if rx.recv_timeout(PATIENCE).expect("reply").map(|b| b.0) == Some([20.0, 60.0]) {
            break;
        }
        assert!(Instant::now() < deadline, "the toolbar moved by its body");
        std::thread::sleep(Duration::from_millis(2));
    }
    click(&mut stage, button::LEFT, [355.0, 300.0]);
    let heard = until(
        &mut content,
        "the button's press",
        |e| matches!(e, UiEvent::Pointer { item, node: NodeRef(11), kind: PointerKind::Press { .. }, .. } if *item == bar),
    );
    assert!(
        !heard.iter().any(|e| matches!(e, UiEvent::Selection { .. })),
        "{heard:?}"
    );
    stage.stop().expect("clean stop");
}

/// The old interface's edit mode: a press anywhere on a canvas element selects it, even on a
/// control of its content (a list, a field, a button), while outside edit mode the control takes
/// it. An element with an edit-mode body of its own keeps its controls' presses (the test above).
#[test]
fn in_edit_mode_a_press_on_a_canvas_elements_control_selects_the_element() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, card) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [100.0, 50.0, 0.0],
            0xFF20_2020,
            Authority::Authored,
        )
        .expect("card")
    })
    .expect("stage");
    send(&mut content, 1, |t| {
        let map = HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(7),
            1,
            hit_flags::CLICK | hit_flags::FOCUSABLE,
            CursorShape::Pointer,
        )]);
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(map)),
            ..Default::default()
        });
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: card,
            reply: tx,
        });
        if rx
            .recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 1)
        {
            break;
        }
        assert!(Instant::now() < deadline, "the map reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    drain(&mut content);
    let pressed = |e: &UiEvent| matches!(e, UiEvent::Pointer { item, node: NodeRef(7), kind: PointerKind::Press { .. }, .. } if *item == card);
    click(&mut stage, button::LEFT, [400.0, 240.0]);
    until(&mut content, "the button's press", pressed);
    stage.send(StageCtl::EditMode { on: true });
    drain(&mut content);
    click(&mut stage, button::LEFT, [400.0, 240.0]);
    let mut heard = until(
        &mut content,
        "the card selected",
        |e| matches!(e, UiEvent::Selection { items, .. } if items.as_slice() == [card]),
    );
    heard.extend(barrier(&mut stage, &mut content));
    assert!(!heard.iter().any(pressed), "{heard:?}");
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, UiEvent::Focus { item, gained: false, .. } if *item == card)),
        "{heard:?}"
    );
    click(&mut stage, button::LEFT, [100.0, 100.0]);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    click(&mut stage, button::RIGHT, [400.0, 240.0]);
    let mut heard = until(
        &mut content,
        "the card selected by the right button",
        |e| matches!(e, UiEvent::Selection { items, .. } if items.as_slice() == [card]),
    );
    heard.extend(barrier(&mut stage, &mut content));
    assert!(!heard.iter().any(pressed), "{heard:?}");
    stage.stop().expect("clean stop");
}

#[test]
fn a_live_rectangle_selects_what_lies_wholly_inside_and_the_selection_moves_together_in_one_batch()
{
    let (mut stage, mut content, [a, b, _toolbar], batches) = start();
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 150.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 250.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let mut got = selection(&mut content);
    got.sort_unstable();
    let mut want = vec![a, b];
    want.sort_unstable();
    assert_eq!(got, want, "both cards, and not the pinned toolbar");
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 150.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [300.0, 330.0],
        kind: PointerCtl::Motion,
    });
    key(&mut stage, KEY_ESC);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [300.0, 330.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let evs = barrier(&mut stage, &mut content);
    assert!(
        !evs.iter().any(|e| matches!(e, UiEvent::Selection { .. })),
        "an interrupted rectangle changes nothing: {evs:?}"
    );
    stage.send(StageCtl::EditMode { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [300.0, 270.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [325.0, 285.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 300.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [350.0, 300.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    barrier(&mut stage, &mut content);
    let boxes = |stage: &mut StageHandle, item: ItemId| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("box").expect("placed").0
    };
    assert_eq!(boxes(&mut stage, a), [-100.0, 30.0], "the pressed card");
    assert_eq!(
        boxes(&mut stage, b),
        [200.0, 30.0],
        "its companion, by the same distance"
    );
    let batch = batches.recv_timeout(PATIENCE).expect("the move is saved");
    assert!(
        batch.group != 0 && !batch.ops.is_empty(),
        "one undoable batch: {batch:?}"
    );
    barrier(&mut stage, &mut content);
    assert!(batches.try_recv().is_err(), "one batch for the whole move");
    stage.stop().expect("clean stop");
}

#[test]
fn a_selected_program_window_is_listed_closed_on_request_and_forgotten_when_it_unmaps() {
    use lince_stage::stage::ProgramEv;
    use lince_stage::stage::proto::SurfaceCtl;
    use lince_stage::surfaces::TreeSurface;
    let (mut stage, mut content, _items, _rx) = start();
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(0.0, 150.0),
        size: [200.0, 100.0],
        tree: vec![TreeSurface {
            surface: 1,
            offset: [0.0, 0.0],
            size: [200.0, 100.0],
        }],
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("a window");
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    let heard = |content: &mut ContentEnds, what: &str| {
        wait_for(content, what, |e| {
            if let UiEvent::Selection { items, windows } = e {
                Some((items.clone(), windows.clone()))
            } else {
                None
            }
        })
    };
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [400.0, 390.0]);
    assert_eq!(
        heard(&mut content, "the window selected"),
        (vec![], vec![window])
    );
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    key(&mut stage, KEY_DELETE);
    assert_eq!(
        wait_for(&mut content, "the delete request", |e| {
            if let UiEvent::DeleteRequest { items, windows } = e {
                Some((items.clone(), windows.clone()))
            } else {
                None
            }
        }),
        (vec![], vec![window])
    );
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::CloseWindows {
            windows: vec![window],
        })
    });
    let deadline = Instant::now() + PATIENCE;
    while !stage
        .status
        .program_input
        .lock()
        .expect("input")
        .iter()
        .any(|i| i.window == window && matches!(i.ev, ProgramEv::Close { .. }))
    {
        assert!(Instant::now() < deadline, "the program is asked to close");
        std::thread::sleep(Duration::from_millis(1));
    }
    stage.send(StageCtl::Surface(SurfaceCtl::UnmapWindow { window }));
    assert_eq!(
        heard(&mut content, "the window forgotten"),
        (vec![], vec![])
    );
    stage.status.program_input.lock().expect("input").clear();
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::CloseWindows {
            windows: vec![window],
        })
    });
    let _ = applied(&mut stage, &mut content, 2);
    assert!(
        !stage
            .status
            .program_input
            .lock()
            .expect("input")
            .iter()
            .any(|i| matches!(i.ev, ProgramEv::Close { .. }))
    );
    stage.stop().expect("clean stop");
}

#[test]
fn the_marks_stream_outlines_the_selection_and_the_live_rectangle() {
    let (mut stage, mut content, [a, b, _toolbar], _rx) = start();
    let marks = |stage: &mut StageHandle| {
        barrier_only(stage);
        stage.probe(0).expect("view 0").marks
    };
    assert_eq!(
        marks(&mut stage),
        Default::default(),
        "nothing selected, nothing drawn"
    );
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [250.0, 240.0]);
    assert_eq!(selection(&mut content), vec![a]);
    assert_eq!(marks(&mut stage).outlines, vec![0]);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 150.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Motion,
    });
    let during = marks(&mut stage);
    assert_eq!(
        during.rect,
        Some([-300.0, -90.0, 300.0, 90.0]),
        "the rectangle in world units"
    );
    let mut rows = during.outlines.clone();
    rows.sort_unstable();
    assert_eq!(rows, vec![0, 1]);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let mut got = selection(&mut content);
    got.sort_unstable();
    let mut want = vec![a, b];
    want.sort_unstable();
    assert_eq!(got, want);
    let after = marks(&mut stage);
    assert_eq!(
        (after.rect, after.outlines.len()),
        (None, 2),
        "the rectangle goes, the outlines stay"
    );
    key(&mut stage, KEY_ESC);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    assert_eq!(marks(&mut stage), Default::default());
    stage.stop().expect("clean stop");
}

/// Waits until the Stage has handled everything sent on its control ring before.
fn barrier_only(stage: &mut StageHandle) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
}

#[test]
fn groups_are_selected_and_moved_whole_and_grouping_ungrouping_and_detaching_are_saved() {
    let (mut stage, mut content, [a, b, _toolbar], batches) = start();
    let mut turn = 1;
    let mut command = |stage: &mut StageHandle, content: &mut ContentEnds, cmd: u32| {
        turn += 1;
        let before = txns(stage);
        send(content, turn, |t| {
            t.shell.push(ShellRequest::Command { command: cmd })
        });
        applied(stage, content, before)
    };
    let rect_both = |stage: &mut StageHandle| {
        stage.send(StageCtl::Modifiers {
            mods: Mods(Mods::CTRL),
        });
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [100.0, 150.0],
            kind: PointerCtl::Press {
                button: button::RIGHT,
            },
        });
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [700.0, 330.0],
            kind: PointerCtl::Motion,
        });
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [700.0, 330.0],
            kind: PointerCtl::Release {
                button: button::RIGHT,
            },
        });
        stage.send(StageCtl::Modifiers { mods: Mods(0) });
    };
    let sorted = |mut v: Vec<ItemId>| {
        v.sort_unstable();
        v
    };
    let ab = sorted(vec![a, b]);
    rect_both(&mut stage);
    assert_eq!(sorted(selection(&mut content)), ab);
    command(&mut stage, &mut content, command::GROUP);
    let batch = batches.recv_timeout(PATIENCE).expect("grouping saved");
    let g = match batch.ops.as_slice() {
        [
            SceneOp::AddGroup { group, .. },
            SceneOp::SetPlacement {
                pid: PA,
                value: PlacementValue::Group(Some(g)),
            },
        ] if group.pid == *g => *g,
        ops => panic!("the group and A's membership: {ops:?}"),
    };
    key(&mut stage, KEY_ESC);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [250.0, 240.0]);
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(sorted(selection(&mut content)), ab, "the group comes whole");
    key(&mut stage, KEY_ESC);
    assert_eq!(selection(&mut content), Vec::<ItemId>::new());
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [550.0, 270.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [575.0, 285.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 300.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [600.0, 300.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    barrier(&mut stage, &mut content);
    let centre = |stage: &mut StageHandle, item: ItemId| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("box").expect("placed").0
    };
    assert_eq!(centre(&mut stage, b), [200.0, 30.0], "the dragged card");
    assert_eq!(
        centre(&mut stage, a),
        [-100.0, 30.0],
        "its group, by the same distance"
    );
    let moved = batches.recv_timeout(PATIENCE).expect("the move is saved");
    assert!(
        moved.ops.iter().any(|op| matches!(
            op,
            SceneOp::SetPlacement {
                pid: PA,
                value: PlacementValue::Pos(_)
            }
        )),
        "{moved:?}"
    );
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [300.0, 270.0]);
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(sorted(selection(&mut content)), ab);
    let heard = command(&mut stage, &mut content, command::DETACH);
    let batch = batches.recv_timeout(PATIENCE).expect("detaching saved");
    assert_eq!(
        batch.ops,
        vec![
            SceneOp::SetPlacement {
                pid: PA,
                value: PlacementValue::Group(None)
            },
            SceneOp::RemoveGroup(g)
        ]
    );
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, UiEvent::Selection { items, .. } if *items == vec![a])),
        "A alone is the selection: {heard:?}"
    );
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [600.0, 300.0]);
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(selection(&mut content), vec![b], "no group any more");
    let heard = command(&mut stage, &mut content, command::GROUP);
    assert!(heard.iter().any(|e| matches!(e, UiEvent::CommandRefused { command: c, reason } if *c == command::GROUP && reason.contains("two"))), "{heard:?}");
    rect_both(&mut stage);
    assert_eq!(sorted(selection(&mut content)), ab);
    command(&mut stage, &mut content, command::GROUP);
    let g2 = match batches
        .recv_timeout(PATIENCE)
        .expect("grouped again")
        .ops
        .as_slice()
    {
        [SceneOp::AddGroup { group, .. }, ..] => group.pid,
        ops => panic!("{ops:?}"),
    };
    command(&mut stage, &mut content, command::UNGROUP);
    let batch = batches.recv_timeout(PATIENCE).expect("ungrouping saved");
    assert_eq!(
        batch.ops,
        vec![
            SceneOp::SetPlacement {
                pid: PA,
                value: PlacementValue::Group(None)
            },
            SceneOp::RemoveGroup(g2)
        ]
    );
    stage.stop().expect("clean stop");
}

#[test]
fn resizing_one_element_of_a_selection_resizes_the_figure_as_a_whole() {
    let (mut stage, mut content, [a, b, _toolbar], batches) = start();
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 150.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 330.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert_eq!(selection(&mut content).len(), 2);
    stage.send(StageCtl::EditMode { on: true });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [346.0, 270.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [371.0, 270.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [396.0, 270.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [396.0, 270.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let heard = barrier(&mut stage, &mut content);
    let item_box = |stage: &mut StageHandle, item: ItemId| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("box").expect("placed")
    };
    assert_eq!(
        item_box(&mut stage, a),
        ([-125.0, 0.0], [250.0, 100.0]),
        "the dragged card"
    );
    assert_eq!(
        item_box(&mut stage, b),
        ([250.0, 0.0], [250.0, 100.0]),
        "its companion, scaled about A's left edge"
    );
    let mut sizes: Vec<[f32; 2]> = heard
        .iter()
        .filter_map(|e| {
            if let UiEvent::Configure { item, size, .. } = e {
                (*item == b).then_some(*size)
            } else {
                None
            }
        })
        .collect();
    sizes.extend(barrier(&mut stage, &mut content).iter().filter_map(|e| {
        if let UiEvent::Configure { item, size, .. } = e {
            (*item == b).then_some(*size)
        } else {
            None
        }
    }));
    assert_eq!(sizes.last(), Some(&[250.0, 100.0]), "{sizes:?}");
    assert!(sizes.len() <= 2, "not one per motion: {sizes:?}");
    let batch = batches.recv_timeout(PATIENCE).expect("the resize is saved");
    assert!(
        matches!(batch.ops.as_slice(), [SceneOp::SetPlacement { pid: PA, value: PlacementValue::Natural(n) }, SceneOp::SetPlacement { pid: PA, value: PlacementValue::Pos(_) }] if *n == [250.0, 100.0]),
        "{batch:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn the_tutorials_gate_lets_only_listed_elements_navigation_and_the_canvas_take_presses() {
    let (mut stage, mut content, [a, b, toolbar], _rx) = start();
    let pressed =
        |stage: &mut StageHandle, content: &mut ContentEnds, pos: [f64; 2]| -> Vec<ItemId> {
            click(stage, button::LEFT, pos);
            barrier(stage, content)
                .iter()
                .filter_map(|e| {
                    if let UiEvent::Pointer {
                        item,
                        kind: PointerKind::Press { .. },
                        ..
                    } = e
                    {
                        Some(*item)
                    } else {
                        None
                    }
                })
                .collect()
        };
    stage.send(StageCtl::Focus { item: b });
    let before = txns(&stage);
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Gate {
            allow: Some(vec![(a, None), (toolbar, Some(NodeRef(30)))]),
        })
    });
    applied(&mut stage, &mut content, before);
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: b, reply: tx });
    assert_eq!(
        rx.recv_timeout(PATIENCE).expect("probe").focus_item,
        None,
        "focus moved off the unlisted element"
    );
    assert_eq!(
        pressed(&mut stage, &mut content, [470.0, 240.0]),
        Vec::<ItemId>::new(),
        "B's button is swallowed"
    );
    assert_eq!(
        pressed(&mut stage, &mut content, [550.0, 270.0]),
        Vec::<ItemId>::new(),
        "and its body"
    );
    assert_eq!(
        pressed(&mut stage, &mut content, [170.0, 240.0]),
        vec![a],
        "A takes its press"
    );
    assert_eq!(
        pressed(&mut stage, &mut content, [60.0, 25.0]),
        vec![toolbar],
        "the toolbar's listed button"
    );
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    click(&mut stage, button::RIGHT, [550.0, 270.0]);
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    assert!(
        !barrier(&mut stage, &mut content)
            .iter()
            .any(|e| matches!(e, UiEvent::Selection { .. })),
        "no selection of an unlisted element"
    );
    let before = txns(&stage);
    send(&mut content, 3, |t| {
        t.items.push(ItemUpdate {
            item: b,
            hit: Some(Arc::new(HitMap::new(vec![
                HitRegion::rect(
                    [0.0, 0.0, 200.0, 100.0],
                    NodeRef(20),
                    1,
                    hit_flags::DRAG,
                    CursorShape::Default,
                ),
                HitRegion::rect(
                    [10.0, 40.0, 20.0, 20.0],
                    NodeRef(21),
                    1,
                    hit_flags::CLICK | hit_flags::NAVIGATE,
                    CursorShape::Pointer,
                ),
            ]))),
            ..Default::default()
        })
    });
    applied(&mut stage, &mut content, before);
    let deadline = Instant::now() + PATIENCE;
    while pressed(&mut stage, &mut content, [470.0, 240.0]) != vec![b] {
        assert!(
            Instant::now() < deadline,
            "the navigating control takes its press once its map is shown"
        );
        stage.send(StageCtl::Redraw { output: 0 });
    }
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 400.0],
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [380.0, 400.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [380.0, 400.0],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    barrier(&mut stage, &mut content);
    assert_eq!(stage.probe(0).expect("view").centre, [20.0, 0.0], "panned");
    let before = txns(&stage);
    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Gate { allow: None })
    });
    applied(&mut stage, &mut content, before);
    assert_eq!(
        pressed(&mut stage, &mut content, [550.0, 270.0]),
        vec![b],
        "B's body takes its press again"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn in_edit_mode_a_finger_moves_an_element_and_resizes_it_at_its_edges_as_the_left_button_does() {
    use lince_stage::stage::TouchPhase;
    let (mut stage, mut content, [a, _b, _t], rx) = start();
    stage.send(StageCtl::EditMode { on: true });
    let finger = |stage: &mut StageHandle, phase: TouchPhase, pos: [f64; 2]| {
        stage.send(StageCtl::Touch {
            output: 0,
            id: 7,
            phase,
            pos,
        })
    };
    let item_box = |stage: &mut StageHandle| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item: a, reply: tx });
        rx.recv_timeout(PATIENCE)
            .expect("reply")
            .expect("a placement")
    };
    finger(&mut stage, TouchPhase::Down, [300.0, 270.0]);
    finger(&mut stage, TouchPhase::Motion, [325.0, 270.0]);
    finger(&mut stage, TouchPhase::Motion, [350.0, 270.0]);
    finger(&mut stage, TouchPhase::Up, [350.0, 270.0]);
    assert_eq!(selection(&mut content), vec![a]);
    let batch = rx.recv_timeout(PATIENCE).expect("the move is saved");
    assert!(batch.ops.iter().any(|op| matches!(op, SceneOp::SetPlacement { pid, value: PlacementValue::Pos(_) } if *pid == PA)), "{:?}", batch.ops);
    assert_eq!(item_box(&mut stage), ([-100.0, 0.0], [200.0, 100.0]));
    finger(&mut stage, TouchPhase::Down, [396.0, 240.0]);
    finger(&mut stage, TouchPhase::Motion, [436.0, 240.0]);
    finger(&mut stage, TouchPhase::Up, [436.0, 240.0]);
    let deadline = Instant::now() + PATIENCE;
    while item_box(&mut stage).1 != [240.0, 100.0] {
        assert!(
            Instant::now() < deadline,
            "resized: {:?}",
            item_box(&mut stage)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        item_box(&mut stage).0,
        [-80.0, 0.0],
        "the left edge stayed at −200"
    );
    stage.send(StageCtl::EditMode { on: false });
    finger(&mut stage, TouchPhase::Down, [330.0, 270.0]);
    finger(&mut stage, TouchPhase::Motion, [380.0, 270.0]);
    finger(&mut stage, TouchPhase::Up, [380.0, 270.0]);
    assert_eq!(item_box(&mut stage).0, [-80.0, 0.0]);
    let p = stage.probe(0).expect("probe");
    assert_eq!(p.centre, [-50.0, 0.0], "the canvas followed the finger");
    stage.stop().expect("clean stop");
}
