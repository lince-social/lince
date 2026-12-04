//! The keyboard and the scroll frames on a Stage with no GPU (`02e` §10.1–10.2 N3, R8; `05d`
//! §5, §9): keys by evdev code through the Stage's xkb state, the masks programs get, key repeat
//! for native content, and full axis frames to programs, scrollers and the zoom.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::{StageCtl, SurfaceCtl};
use lince_stage::stage::{AxisFrame, AxisSource, HitProbe, PointerCtl, ProgramEv};
use lince_stage::surfaces::TreeSurface;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, Mods, NodeRef, PropPatch, Txn,
    UiEvent, WindowId, button, hit_flags,
};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use xkbcommon::xkb;

/// The ceiling of every wait on a condition: generous, because the machine is loaded (agents and
/// the owner's desktop); a passing run never waits for it.
const PATIENCE: Duration = Duration::from_secs(30);

const KEY_A: u32 = 30;
const KEY_LEFTSHIFT: u32 = 42;

/// The US keymap as text, so the tests do not depend on the machine's default layout.
fn us_keymap() -> String {
    let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_names(
        &ctx,
        "evdev",
        "pc105",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .expect("the us keymap")
    .get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
}

/// An item of 200 × 100 at the origin (device (300, 190)–(500, 290)) and a program window of
/// 100 × 100 centred at world (300, 0) (device (650, 190)–(750, 290)), the US keymap.
fn start() -> (StageHandle, ContentEnds, ItemId, WindowId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, item) = spawn_null(NullStageConfig::default(), ends, |s| {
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
        .expect("item")
    })
    .expect("stage");
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Surface(SurfaceCtl::MapWindow {
        workspace: 0,
        pose: Pose::flat(700.0 - 400.0, 0.0),
        size: [100.0, 100.0],
        tree: vec![TreeSurface {
            surface: 4,
            offset: [0.0, 0.0],
            size: [100.0, 100.0],
        }],
        reply: tx,
    }));
    let window = rx.recv_timeout(PATIENCE).expect("reply").expect("window");
    let serial = hit_probe(&mut stage, item).keymap_serial;
    stage.send(StageCtl::Keymap { text: us_keymap() });
    wait(&mut stage, "the keymap", |s| {
        hit_probe(s, item).keymap_serial == serial + 1
    });
    flipped_after(&mut stage);
    (stage, content, item, window)
}

/// Waits until a frame composed after every control message sent before has flipped: two flips
/// after a probe's round trip, frames forced meanwhile (the first may have been composed before
/// the probe's turn and flipped after it).
fn flipped_after(stage: &mut StageHandle) {
    let flips = |s: &StageHandle| s.status.flips[0].load(std::sync::atomic::Ordering::Relaxed);
    hit_probe(stage, 0);
    let f0 = flips(stage);
    wait(stage, "a frame composed after it flipped", |s| {
        s.send(StageCtl::Redraw { output: 0 });
        flips(s) >= f0 + 2
    });
}

fn hit_probe(stage: &mut StageHandle, item: ItemId) -> HitProbe {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item, reply: tx });
    rx.recv_timeout(PATIENCE).expect("probe")
}

fn wait(stage: &mut StageHandle, what: &str, mut pred: impl FnMut(&mut StageHandle) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if pred(stage) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}");
}

fn events(
    content: &mut ContentEnds,
    timeout: Duration,
    mut stop: impl FnMut(&UiEvent) -> bool,
) -> Vec<UiEvent> {
    let deadline = Instant::now() + timeout;
    let mut out = Vec::new();
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            let done = stop(&e);
            out.push(e);
            if done {
                return out;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    out
}

fn key(stage: &mut StageHandle, code: u32, pressed: bool) {
    stage.send(StageCtl::RawKey {
        code,
        pressed,
        t_dev: lince_wire::now_ns(),
    });
}

fn program_events(stage: &StageHandle) -> Vec<ProgramEv> {
    stage
        .status
        .program_input
        .lock()
        .expect("input")
        .iter()
        .map(|p| p.ev.clone())
        .collect()
}

fn click(stage: &mut StageHandle, pos: [f64; 2]) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
}

#[test]
fn keys_by_evdev_code_reach_native_content_with_the_keymaps_keysym_text_and_modifiers() {
    let (mut stage, mut content, item, _window) = start();
    stage.send(StageCtl::Focus { item });
    key(&mut stage, KEY_LEFTSHIFT, true);
    key(&mut stage, KEY_A, true);
    key(&mut stage, KEY_A, false);
    key(&mut stage, KEY_LEFTSHIFT, false);
    key(&mut stage, KEY_A, true);
    key(&mut stage, KEY_A, false);
    let mut presses = Vec::new();
    let ev = events(&mut content, PATIENCE, |e| {
        if let UiEvent::Key {
            code: KEY_A,
            pressed: true,
            keysym,
            text,
            mods,
            ..
        } = e
        {
            presses.push((*keysym, text.clone(), mods.has(Mods::SHIFT)));
        }
        presses.len() == 2
    });
    assert_eq!(
        presses,
        vec![
            (0x41, Some("A".into()), true),
            (0x61, Some("a".into()), false)
        ],
        "{ev:?}"
    );
    assert!(
        ev.iter().any(|e| matches!(
            e,
            UiEvent::Key {
                code: KEY_LEFTSHIFT,
                keysym: 0xffe1,
                text: None,
                ..
            }
        )),
        "Shift itself types nothing"
    );
    assert_eq!(
        hit_probe(&mut stage, item).masks,
        [0; 4],
        "everything released"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_program_gets_the_masks_after_each_key_and_the_masks_at_focus() {
    let (mut stage, _content, item, _window) = start();
    key(&mut stage, KEY_LEFTSHIFT, true);
    wait(&mut stage, "shift held", |s| {
        hit_probe(s, item).masks[0] != 0
    });
    let shift = hit_probe(&mut stage, item).masks[0];
    click(&mut stage, [700.0, 240.0]);
    wait(&mut stage, "focus", |s| {
        program_events(s)
            .iter()
            .any(|e| matches!(e, ProgramEv::Focus { gained: true, .. }))
    });
    let focus = program_events(&stage).into_iter().find_map(|e| match e {
        ProgramEv::Focus {
            gained: true,
            masks,
            ..
        } => Some(masks),
        _ => None,
    });
    assert_eq!(focus, Some([shift, 0, 0, 0]));
    key(&mut stage, KEY_A, true);
    key(&mut stage, KEY_A, false);
    key(&mut stage, KEY_LEFTSHIFT, false);
    wait(&mut stage, "the keys", |s| {
        program_events(s)
            .iter()
            .filter(|e| matches!(e, ProgramEv::Key { .. }))
            .count()
            == 3
    });
    let keys: Vec<(u32, bool, u32, [u32; 4])> = program_events(&stage)
        .into_iter()
        .filter_map(|e| match e {
            ProgramEv::Key {
                code,
                pressed,
                keysym,
                masks,
                ..
            } => Some((code, pressed, keysym, masks)),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![
            (KEY_A, true, 0x41, [shift, 0, 0, 0]),
            (KEY_A, false, 0x41, [shift, 0, 0, 0]),
            (KEY_LEFTSHIFT, false, 0xffe1, [0, 0, 0, 0])
        ],
        "masks after each key"
    );
    stage.send(StageCtl::HostModifiers {
        masks: [0, 0, 2, 0],
    });
    wait(&mut stage, "modifiers", |s| {
        program_events(s).iter().any(|e| {
            matches!(
                e,
                ProgramEv::Modifiers {
                    masks: [0, 0, 2, 0],
                    ..
                }
            )
        })
    });
    stage.stop().expect("clean stop");
}

#[test]
fn a_held_key_repeats_for_native_content_and_stops_at_its_release() {
    let (mut stage, mut content, item, _window) = start();
    stage.send(StageCtl::Repeat {
        rate_hz: 100,
        delay_ms: 40,
    });
    stage.send(StageCtl::Focus { item });
    let t0 = Instant::now();
    key(&mut stage, KEY_A, true);
    let mut repeats = 0;
    let ev = events(&mut content, PATIENCE, |e| {
        if matches!(
            e,
            UiEvent::Key {
                code: KEY_A,
                repeat: true,
                pressed: true,
                ..
            }
        ) {
            repeats += 1;
        }
        repeats == 3
    });
    assert_eq!(repeats, 3, "{ev:?}");
    assert!(
        t0.elapsed() >= Duration::from_millis(55),
        "the delay, then 10 ms apart"
    );
    assert!(
        ev.iter()
            .filter(|e| matches!(e, UiEvent::Key { repeat: true, .. }))
            .all(|e| matches!(e, UiEvent::Key { text: Some(t), .. } if &**t == "a"))
    );
    key(&mut stage, KEY_A, false);
    events(&mut content, PATIENCE, |e| {
        matches!(e, UiEvent::Key { pressed: false, .. })
    });
    let after = events(&mut content, Duration::from_millis(100), |_| false);
    assert!(
        !after
            .iter()
            .any(|e| matches!(e, UiEvent::Key { repeat: true, .. })),
        "no repeat after the release: {after:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_held_key_never_repeats_to_a_program_and_losing_the_keyboard_releases_it() {
    let (mut stage, _content, _item, _window) = start();
    stage.send(StageCtl::Repeat {
        rate_hz: 100,
        delay_ms: 20,
    });
    click(&mut stage, [700.0, 240.0]);
    key(&mut stage, KEY_A, true);
    std::thread::sleep(Duration::from_millis(120));
    stage.send(StageCtl::KeyboardLeft);
    wait(&mut stage, "the release", |s| {
        program_events(s).iter().any(|e| {
            matches!(
                e,
                ProgramEv::Key {
                    code: KEY_A,
                    pressed: false,
                    ..
                }
            )
        })
    });
    let presses = program_events(&stage)
        .iter()
        .filter(|e| {
            matches!(
                e,
                ProgramEv::Key {
                    code: KEY_A,
                    pressed: true,
                    ..
                }
            )
        })
        .count();
    assert_eq!(presses, 1, "programs repeat for themselves");
    stage.stop().expect("clean stop");
}

#[test]
fn a_finger_scroll_over_a_window_reaches_it_as_one_frame() {
    let (mut stage, _content, _item, _window) = start();
    let frame = AxisFrame {
        source: AxisSource::Finger,
        delta: [1.5, -7.25],
        steps: [0.0, 0.0],
        stop: [false, false],
        inverted: true,
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 240.0],
        kind: PointerCtl::Axis(frame),
    });
    let lifted = AxisFrame {
        stop: [true, true],
        delta: [0.0, 0.0],
        ..frame
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 240.0],
        kind: PointerCtl::Axis(lifted),
    });
    wait(&mut stage, "two frames", |s| {
        program_events(s)
            .iter()
            .filter(|e| matches!(e, ProgramEv::Axis { .. }))
            .count()
            == 2
    });
    let frames: Vec<(AxisFrame, [f32; 2])> = program_events(&stage)
        .into_iter()
        .filter_map(|e| match e {
            ProgramEv::Axis { frame, local, .. } => Some((frame, local)),
            _ => None,
        })
        .collect();
    assert_eq!(frames, vec![(frame, [50.0, 50.0]), (lifted, [50.0, 50.0])]);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [700.0, 240.0],
        kind: PointerCtl::Wheel { steps: [0.0, 1.0] },
    });
    wait(&mut stage, "a wheel frame", |s| {
        program_events(s).iter().any(|e| matches!(e, ProgramEv::Axis { frame, .. } if *frame == AxisFrame::wheel([0.0, 1.0])))
    });
    assert_eq!(AxisFrame::wheel([0.0, 1.0]).delta, [0.0, 15.0]);
    stage.stop().expect("clean stop");
}

#[test]
fn fingers_on_the_background_zoom_in_proportion_and_wheels_by_1_2_per_step() {
    let (mut stage, _content, _item, _window) = start();
    let fingers = |dy: f32| {
        PointerCtl::Axis(AxisFrame {
            source: AxisSource::Finger,
            delta: [0.0, dy],
            ..Default::default()
        })
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: fingers(-15.0),
    });
    wait(&mut stage, "zoomed one step", |s| {
        s.probe(0).is_some_and(|p| (p.zoom - 1.2).abs() < 1e-9)
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: fingers(-7.5),
    });
    wait(&mut stage, "half a step more", |s| {
        s.probe(0)
            .is_some_and(|p| (p.zoom - 1.2 * 1.2f64.sqrt()).abs() < 1e-6)
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Axis(AxisFrame {
            source: AxisSource::Finger,
            stop: [false, true],
            ..Default::default()
        }),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Axis(AxisFrame::wheel([1.0, 0.0])),
    });
    let z = stage.probe(0).expect("probe").zoom;
    assert!((z - 1.2 * 1.2f64.sqrt()).abs() < 1e-6, "{z}");
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [100.0, 100.0],
        kind: PointerCtl::Axis(AxisFrame {
            source: AxisSource::Wheel,
            delta: [0.0, 5.0],
            steps: [0.0, 1.0 / 3.0],
            ..Default::default()
        }),
    });
    wait(&mut stage, "a third of a step out", |s| {
        s.probe(0)
            .is_some_and(|p| (p.zoom - z / 1.2f64.powf(1.0 / 3.0)).abs() < 1e-6)
    });
    stage.stop().expect("clean stop");
}

/// A scroller (inner node 300, content 400 tall in a 200 × 100 viewport) over the whole item.
fn scroller(content: &mut ContentEnds, item: ItemId) {
    let map = Arc::new(HitMap::new(vec![
        HitRegion::rect(
            [0.0, 0.0, 200.0, 100.0],
            NodeRef(1),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        ),
        HitRegion {
            node: 300,
            ..HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(50),
                1,
                hit_flags::SCROLL_Y,
                CursorShape::Default,
            )
        },
    ]));
    let mut txn = Box::new(Txn {
        turn: 1,
        ..Default::default()
    });
    txn.items.push(ItemUpdate {
        item,
        props: vec![
            PropPatch::Add {
                slot: 300,
                parent: 0,
                xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                flags: 0,
                opacity: 1.0,
            },
            PropPatch::Scroll {
                slot: 300,
                viewport: [0.0, 0.0, 200.0, 100.0],
                content: [200.0, 400.0],
            },
        ],
        hit: Some(map),
        ..Default::default()
    });
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

#[test]
fn a_native_scroller_moves_by_the_fingers_delta_and_by_24_px_per_wheel_line() {
    let (mut stage, mut content, item, _window) = start();
    scroller(&mut content, item);
    wait(&mut stage, "the map arrives", |s| {
        hit_probe(s, item).maps.len() == 1
    });
    assert!(
        stage.wait_until(PATIENCE, |s| s.frames[0]
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0),
        "a frame"
    );
    let offset = |content: &mut ContentEnds| {
        let ev = events(content, PATIENCE, |e| matches!(e, UiEvent::Scroll { .. }));
        ev.iter().rev().find_map(|e| {
            if let UiEvent::Scroll {
                slot: 300, offset, ..
            } = e
            {
                Some(offset[1])
            } else {
                None
            }
        })
    };
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Axis(AxisFrame {
            source: AxisSource::Finger,
            delta: [0.0, 10.5],
            ..Default::default()
        }),
    });
    assert_eq!(
        offset(&mut content),
        Some(10.5),
        "fingers move the content by their delta"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Axis(AxisFrame::wheel([0.0, 2.0])),
    });
    assert_eq!(
        offset(&mut content),
        Some(10.5 + 48.0),
        "two wheel lines are 48 px"
    );
    assert_eq!(stage.probe(0).expect("probe").zoom, 1.0, "never a zoom");
    stage.stop().expect("clean stop");
}
