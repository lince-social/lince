//! `Tab` between elements (`05d` §14; DS-58) on a Stage with no GPU: the test plays Content,
//! reporting where `Tab` left an element's controls (`Txn::tab_out`).

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, NodeRef, ShellRequest, TabOut,
    Txn, UiEvent, hit_flags,
};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

/// One canvas at the origin, zoom 1 (device = world + (400, 240)), and three elements of
/// 100 × 60 that take the keyboard, in reading order: `a` top left, `b` top right, `c` below them.
fn start() -> (StageHandle, ContentEnds, [ItemId; 3]) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let c = s
            .add_item(
                ws,
                Pose::flat(0.0, 100.0),
                [50.0, 30.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("c");
        let b = s
            .add_item(
                ws,
                Pose::flat(200.0, -100.0),
                [50.0, 30.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("b");
        let a = s
            .add_item(
                ws,
                Pose::flat(-200.0, -100.0),
                [50.0, 30.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("a");
        [a, b, c]
    })
    .expect("stage");
    let field = |n: u32| {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 100.0, 60.0],
            NodeRef(n),
            1,
            hit_flags::CLICK | hit_flags::FOCUSABLE | hit_flags::TEXT,
            CursorShape::Text,
        )]))
    };
    send(&mut content, 1, |t| {
        for (k, &item) in items.iter().enumerate() {
            t.items.push(ItemUpdate {
                item,
                hit: Some(field(10 * (k as u32 + 1))),
                ..Default::default()
            });
        }
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[0],
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&turn| turn >= 1) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(stage.settle(Duration::from_millis(20), PATIENCE));
    drain(&mut content);
    (stage, content, items)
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

/// Everything Content has heard once the Stage has applied more than `before` transactions.
fn applied(stage: &mut StageHandle, content: &mut ContentEnds, before: u64) -> Vec<UiEvent> {
    let deadline = Instant::now() + PATIENCE;
    while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) <= before {
        assert!(Instant::now() < deadline, "the transaction was applied");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
    drain(content)
}

/// Content reports that `Tab` (`back`: `Shift+Tab`) left `item`'s controls; returns where the
/// keyboard went, as Content hears it: the element focused, and whether at its last control.
fn tab(
    stage: &mut StageHandle,
    content: &mut ContentEnds,
    turn: u64,
    item: ItemId,
    back: bool,
) -> Vec<UiEvent> {
    let before = stage.status.txns.load(std::sync::atomic::Ordering::Relaxed);
    send(content, turn, |t| {
        t.tab_out = Some(TabOut { item, back, seq: 0 })
    });
    applied(stage, content, before)
}

/// Gives `item` the keyboard and waits until the Stage has (its control ring and the transactions
/// travel apart: a report sent at once could be applied first).
fn focus(stage: &mut StageHandle, item: ItemId) {
    stage.send(StageCtl::Focus { item });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    assert_eq!(
        rx.recv_timeout(PATIENCE)
            .expect("the Stage answers")
            .focus_item,
        Some(item)
    );
}

fn entered(heard: &[UiEvent]) -> Option<(ItemId, bool)> {
    heard.iter().find_map(|e| match e {
        UiEvent::FocusEnter { item, from_end } => Some((*item, *from_end)),
        _ => None,
    })
}

#[test]
fn tab_and_shift_tab_move_the_keyboard_between_elements_in_reading_order_and_the_gate_narrows_it() {
    let (mut stage, mut content, [a, b, c]) = start();
    focus(&mut stage, a);
    let heard = tab(&mut stage, &mut content, 2, a, false);
    assert!(
        heard
            .iter()
            .any(|e| matches!(e, UiEvent::Focus { item, gained: false, .. } if *item == a)),
        "{heard:?}"
    );
    assert!(
        heard.iter().any(
            |e| matches!(e, UiEvent::Focus { item, gained: true, by_keyboard: true } if *item == b)
        ),
        "{heard:?}"
    );
    assert_eq!(entered(&heard), Some((b, false)));
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 3, b, false)),
        Some((c, false))
    );
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 4, c, false)),
        Some((a, false))
    );
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 5, a, true)),
        Some((c, true))
    );
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 6, c, true)),
        Some((b, true))
    );
    let heard = tab(&mut stage, &mut content, 7, a, false);
    assert!(
        !heard
            .iter()
            .any(|e| matches!(e, UiEvent::Focus { .. } | UiEvent::FocusEnter { .. })),
        "{heard:?}"
    );
    let before = stage.status.txns.load(std::sync::atomic::Ordering::Relaxed);
    send(&mut content, 8, |t| {
        t.shell.push(ShellRequest::Gate {
            allow: Some(vec![(a, None), (c, None)]),
        })
    });
    applied(&mut stage, &mut content, before);
    focus(&mut stage, a);
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 9, a, false)),
        Some((c, false)),
        "b is skipped"
    );
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 10, c, false)),
        Some((a, false))
    );
    assert_eq!(
        entered(&tab(&mut stage, &mut content, 11, a, true)),
        Some((c, true))
    );
    stage.stop().expect("clean stop");
}
