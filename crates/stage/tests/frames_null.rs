//! Content's one-shot frame callbacks (`ShellRequest::FrameRequest` → `UiEvent::Frame`, DS-34) on
//! a Stage with no GPU. The test plays Content as a terminal: it asks for a frame when its
//! emulator wrote, and takes what changed when the answer comes.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::Visible;
use lince_wire::{ContentEnds, ItemId, ItemUpdate, Ns, Rect, ShellRequest, Txn, UiEvent, now_ns};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

/// The refresh period of the null harness's output (240 Hz).
const PERIOD: Ns = 4_166_667;

/// Canvas view 0 on the origin at zoom 1, and a terminal of 200 × 100 in its middle: Live.
fn start() -> (StageHandle, ContentEnds, u32, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, (view, term)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let term = s.add_item(ws, Pose::flat(0.0, 0.0), [100.0, 50.0, 0.0], 0xFF20_2020, Authority::Authored).expect("terminal");
        (v, term)
    })
    .expect("stage");
    settle(&stage);
    (stage, content, view, term)
}

fn settle(stage: &StageHandle) {
    assert!(stage.settle(Duration::from_millis(30), PATIENCE), "the Stage went idle");
}

fn send(content: &mut ContentEnds, turn: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn { turn, ..Default::default() });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

fn ask(content: &mut ContentEnds, turn: u64, item: ItemId) {
    send(content, turn, |t| t.shell.push(ShellRequest::FrameRequest { item }));
}

/// Waits until the Stage has applied `n` transactions (each test numbers its turns from 1, one
/// transaction each).
fn applied(stage: &StageHandle, n: u64) {
    let deadline = Instant::now() + PATIENCE;
    while stage.status.txns.load(Relaxed) < n {
        assert!(Instant::now() < deadline, "transaction {n} was applied");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Asks in turn `turn`, then waits until the Stage has applied it, however slow the machine: an
/// answer it gave at once is in the ring by then.
fn ask_applied(stage: &StageHandle, content: &mut ContentEnds, turn: u64, item: ItemId) {
    ask(content, turn, item);
    applied(stage, turn);
}

/// Waits until everything sent before — the control messages and the first `txns` transactions —
/// is applied and a frame was composed after it, so the views' classification (what shows at
/// Live, what is occluded) is current; then for rest. `settle` alone is no barrier: a Stage
/// starved of a CPU looks idle before it has even read what was sent.
fn current(stage: &mut StageHandle, txns: u64) {
    applied(stage, txns);
    // A probe's round trip: the control messages sent before it are handled.
    stage.probe(0).expect("the Stage answers");
    // A frame counted from now was composed after them (the Stage is one thread; a compose in
    // progress at the probe's turn ends before the count is read or applies its mail first).
    let f = frames(stage);
    stage.send(StageCtl::Redraw { output: 0 });
    let deadline = Instant::now() + PATIENCE;
    while frames(stage) <= f {
        assert!(Instant::now() < deadline, "a frame was composed");
        std::thread::sleep(Duration::from_millis(1));
    }
    settle(stage);
}

/// The answers for `item` that arrive within `wait`: (output, time, interval).
fn answers(content: &mut ContentEnds, item: ItemId, wait: Duration) -> Vec<(u8, Ns, Ns)> {
    let deadline = Instant::now() + wait;
    let mut out = Vec::new();
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Frame { item: i, output, time, interval } = e
                && i == item
            {
                out.push((output, time, interval));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    out
}

/// The first answer for `item` within `wait`.
fn answer(content: &mut ContentEnds, item: ItemId, wait: Duration) -> Option<(u8, Ns, Ns)> {
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Frame { item: i, output, time, interval } = e
                && i == item
            {
                return Some((output, time, interval));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn frames(stage: &StageHandle) -> u64 {
    stage.status.frames[0].load(Relaxed)
}

#[test]
fn an_idle_terminal_costs_nothing_and_its_request_is_answered_at_once_without_a_frame() {
    let (stage, mut content, _view, term) = start();
    let (f0, w0) = (frames(&stage), stage.stats.wakes.load(Relaxed));
    // A Live terminal that asks for nothing: no frame, no answer, and the Stage sleeps (a wake per
    // vblank would be 24 here).
    assert!(answers(&mut content, term, Duration::from_millis(100)).is_empty());
    assert_eq!(frames(&stage), f0, "nothing composed");
    let wakes = stage.stats.wakes.load(Relaxed) - w0;
    assert!(wakes <= 2, "the Stage slept: {wakes} wakes in 100 ms");
    // The emulator wrote and the terminal asks. The output composes nothing, so the answer comes
    // at once and names its newest vblank: what the terminal draws now makes the next one.
    let asked = now_ns();
    ask(&mut content, 1, term);
    let (output, time, interval) = answer(&mut content, term, PATIENCE).expect("answered");
    let got = now_ns();
    assert_eq!((output, interval), (0, PERIOD));
    assert!(time <= got && time + PERIOD >= asked, "the newest vblank when it was answered: {time}, asked at {asked}, answered by {got}");
    // One answer per request, no frame composed for it, and nothing after it.
    assert!(answers(&mut content, term, Duration::from_millis(100)).is_empty(), "one answer");
    assert_eq!(frames(&stage), f0, "no frame was composed to answer it");
    assert!(stage.status.idle[0].load(Relaxed), "the output stays idle");
    stage.stop().expect("clean stop");
}

#[test]
fn a_request_for_a_hidden_terminal_is_held_then_answered_by_the_frame_that_shows_it() {
    let (mut stage, mut content, view, term) = start();
    // Out of view: held, and nothing composes for it.
    stage.send(StageCtl::Camera { view, centre: [5_000.0, 5_000.0], zoom: 1.0 });
    current(&mut stage, 0);
    let f0 = frames(&stage);
    ask_applied(&stage, &mut content, 1, term);
    assert!(answers(&mut content, term, Duration::from_millis(80)).is_empty(), "held while out of view");
    assert_eq!(frames(&stage), f0, "a held request composes nothing");
    // Back in view: the frame that shows it answers, at its flip.
    let shown = now_ns();
    stage.send(StageCtl::Camera { view, centre: [0.0, 0.0], zoom: 1.0 });
    let (_, time, _) = answer(&mut content, term, PATIENCE).expect("answered once shown");
    assert!(time >= shown, "at the flip of the frame that shows it: {time} < {shown}");
    assert!(frames(&stage) > f0);

    // Below Live (a proxy at zoom 0.1): held; zoomed in again: answered.
    stage.send(StageCtl::Camera { view, centre: [0.0, 0.0], zoom: 0.1 });
    current(&mut stage, 1);
    ask_applied(&stage, &mut content, 2, term);
    assert!(answers(&mut content, term, Duration::from_millis(80)).is_empty(), "held below Live");
    stage.send(StageCtl::Camera { view, centre: [0.0, 0.0], zoom: 1.0 });
    assert!(answer(&mut content, term, PATIENCE).is_some(), "answered at Live");

    // Hidden by its rule: held; shown again: answered.
    send(&mut content, 3, |t| t.shell.push(ShellRequest::Visible { item: term, visible: Visible::Shown(false) }));
    current(&mut stage, 3);
    ask_applied(&stage, &mut content, 4, term);
    assert!(answers(&mut content, term, Duration::from_millis(80)).is_empty(), "held while hidden");
    send(&mut content, 5, |t| t.shell.push(ShellRequest::Visible { item: term, visible: Visible::Shown(true) }));
    assert!(answer(&mut content, term, PATIENCE).is_some(), "answered once shown");
    stage.stop().expect("clean stop");
}

#[test]
fn a_terminal_behind_an_opaque_element_is_held_until_it_shows() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    // The terminal, and above it a panel of 600 × 400 that hides it and most of the view.
    let (mut stage, _grants, (term, panel)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let term = s.add_item(ws, Pose::flat(0.0, 0.0), [100.0, 50.0, 0.0], 0xFF20_2020, Authority::Authored).expect("terminal");
        let panel = s.add_item(ws, Pose::flat(0.0, 0.0), [300.0, 200.0, 0.0], 0xFF40_4040, Authority::Authored).expect("panel");
        (term, panel)
    })
    .expect("stage");
    send(&mut content, 1, |t| t.items.push(ItemUpdate { item: panel, opaque: Some(Some(Rect::from_xywh(0.0, 0.0, 600.0, 400.0))), ..Default::default() }));
    // The frame that classifies the terminal as occluded comes before its request: applied in the
    // same turn as the request, the opacity would not be classified yet and the request would be
    // answered at once (DS-34 reads the last classification).
    current(&mut stage, 1);
    ask_applied(&stage, &mut content, 2, term);
    assert!(answers(&mut content, term, Duration::from_millis(80)).is_empty(), "held while occluded");
    // The panel moves aside: the frame that uncovers the terminal answers.
    stage.send(StageCtl::Move { item: panel, x: 2_000.0, y: 0.0 });
    assert!(answer(&mut content, term, PATIENCE).is_some(), "answered once uncovered");
    stage.stop().expect("clean stop");
}

#[test]
fn a_flood_of_requests_is_answered_once_per_vblank_and_no_faster() {
    let (stage, mut content, _view, term) = start();
    // The emulator never stops writing: each answer is followed at once by two more requests
    // (the second is the same request).
    let mut times: Vec<Ns> = Vec::new();
    let mut turn = 1;
    let f0 = frames(&stage);
    ask(&mut content, turn, term);
    // Until twenty answers, however long a loaded machine takes; then the rate is judged against
    // the vblanks that passed meanwhile.
    let (begin, t0) = (Instant::now(), now_ns());
    while times.len() < 20 && begin.elapsed() < PATIENCE {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Frame { item, time, .. } = e
                && item == term
            {
                times.push(time);
                turn += 1;
                send(&mut content, turn, |t| {
                    t.shell.push(ShellRequest::FrameRequest { item: term });
                    t.shell.push(ShellRequest::FrameRequest { item: term });
                });
            }
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let vblanks = (now_ns() - t0) / PERIOD + 1;
    assert!(times.len() >= 20, "the flood is answered: {} answers", times.len());
    // One answer at once for the vblank before the first request, and each later one named by a
    // vblank still a lead ahead when it is told: two more than the vblanks that passed at most.
    assert!(times.len() as u64 <= vblanks + 2, "{} answers in {vblanks} vblanks", times.len());
    for w in times.windows(2) {
        let d = w[1] - w[0];
        assert!(d >= PERIOD / 2, "two answers {d} ns apart: {times:?}");
        let k = (d + PERIOD / 2) / PERIOD;
        assert!(d.abs_diff(k * PERIOD) < 50_000, "answers name vblanks: {d} ns apart");
    }
    // The answers came from vblanks that drew nothing: no frame was submitted for them.
    assert_eq!(frames(&stage), f0, "nothing was drawn");
    stage.stop().expect("clean stop");
}

#[test]
fn a_request_for_an_item_that_does_not_exist_or_goes_away_is_dropped() {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, (view, owner)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [400.0, 300.0], 1.0);
        let owner = s.add_item(ws, Pose::flat(400.0, 300.0), [400.0, 300.0, 0.0], 0xFF10_1010, Authority::Authored).expect("owner");
        (v, owner)
    })
    .expect("stage");
    // An id the Stage granted for an element Content will declare: no placement yet, so the
    // request is dropped, and declaring the element later answers nothing.
    let deadline = Instant::now() + PATIENCE;
    let mut first = None;
    while first.is_none() && Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::ItemBlock { first: f, .. } = e {
                first = Some(f);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let granted = first.expect("an item block");
    ask(&mut content, 1, granted);
    send(&mut content, 2, |t| t.shell.push(ShellRequest::Declare { item: granted, workspace: 0, pose: Pose::flat(100.0, 100.0), size: [200.0, 100.0], layer: 0 }));
    assert!(answers(&mut content, granted, Duration::from_millis(80)).is_empty(), "a request without a placement is dropped");

    // A card asks while out of view and is despawned: nothing answers when the view comes back.
    let row = lince_wire::SpawnRow { key: 1, record: 1, order: 0, group: [lince_wire::NO_GROUP; 2], size: [200.0, 60.0], title: "card".into(), colour: 0xFF30_3030 };
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Arrange { owner, arrangement: lince_wire::Arrangement::grid(2, 200.0, 16.0) });
        t.shell.push(ShellRequest::Spawn { owner, batch: 1, rows: vec![row], mode: lince_wire::SpawnMode::AtSource });
    });
    let deadline = Instant::now() + PATIENCE;
    let mut card = None;
    while card.is_none() && Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Spawned { items, .. } = e {
                card = items.first().map(|i| i.1);
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let card = card.expect("a card");
    stage.send(StageCtl::Camera { view, centre: [9_000.0, 9_000.0], zoom: 1.0 });
    current(&mut stage, 3);
    ask(&mut content, 4, card);
    send(&mut content, 5, |t| t.shell.push(ShellRequest::Despawn { owner, keys: vec![1] }));
    // Both applied before the camera comes back: a turn handles control messages before
    // transactions, so the frame that shows the card again could otherwise come first.
    applied(&stage, 5);
    stage.send(StageCtl::Camera { view, centre: [400.0, 300.0], zoom: 1.0 });
    assert!(answers(&mut content, card, Duration::from_millis(100)).is_empty(), "the despawned card's request was dropped");
    stage.stop().expect("clean stop");
}
