//! The interface's file picker, the Stage's side (`05u` #40, DS-42): a choice reaches the Program
//! only after a gesture on the picker itself, and nothing covers the picker while it is open — on
//! a Stage with no GPU. The test plays Content and the Program.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::files::{FileGesture, FileOrigin, FilesCtl};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::files::{FileGrant, FileMode, FileScope};
use lince_wire::screen::ScreenPin;
use lince_wire::{
    ContentEnds, CursorShape, HitMap, HitRegion, ItemId, ItemUpdate, Mods, NodeRef, PointerKind,
    ShellRequest, Txn, UiEvent, button, hit_flags,
};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const RETURN: u32 = 0xff0d;

/// An 800 × 480 output, the canvas at zoom 1: the requester, a card of 200 × 100 at the origin
/// (device 300–500 × 190–290); the picker, 300 × 200 at (0, 150) on the canvas (device 250–550 ×
/// 290–490, cut by the output at 480), with an Open button (PICK) at item (200, 160, 80 × 30) and
/// an entry (no PICK) at (10, 10, 280 × 24); another element, 100 × 100 at (100, 200).
fn start() -> (StageHandle, ContentEnds, [ItemId; 3]) {
    let (ends, mut content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (mut stage, _grants, items) = spawn_null(NullStageConfig::default(), ends, |s| {
        let canvas = s.add_workspace();
        let v = s.add_view(0, canvas);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let card = s
            .add_item(
                canvas,
                Pose::flat(0.0, 0.0),
                [100.0, 50.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("card");
        let picker = s
            .add_item(
                canvas,
                Pose::flat(0.0, 150.0),
                [150.0, 100.0, 0.0],
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("picker");
        let other = s
            .add_item(
                canvas,
                Pose::flat(100.0, 200.0),
                [50.0, 50.0, 0.0],
                0xFF40_4040,
                Authority::Authored,
            )
            .expect("other");
        [card, picker, other]
    })
    .expect("stage");
    let [card, picker, other] = items;
    send(&mut content, 1, |t| {
        t.items.push(ItemUpdate {
            item: card,
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0.0, 0.0, 200.0, 100.0],
                NodeRef(1),
                1,
                hit_flags::CLICK,
                CursorShape::Default,
            )]))),
            ..Default::default()
        });
        let map = HitMap::new(vec![
            HitRegion::rect(
                [10.0, 10.0, 280.0, 24.0],
                NodeRef(5),
                1,
                hit_flags::CLICK | hit_flags::FOCUSABLE,
                CursorShape::Default,
            ),
            HitRegion::rect(
                [200.0, 160.0, 80.0, 30.0],
                NodeRef(7),
                1,
                hit_flags::CLICK | hit_flags::PICK,
                CursorShape::Pointer,
            ),
        ]);
        t.items.push(ItemUpdate {
            item: picker,
            hit: Some(Arc::new(map)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: other,
            hit: Some(Arc::new(HitMap::new(vec![HitRegion::rect(
                [0.0, 0.0, 100.0, 100.0],
                NodeRef(2),
                1,
                hit_flags::CLICK,
                CursorShape::Default,
            )]))),
            ..Default::default()
        });
    });
    wait("the maps reached the screen", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: other,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 1)
    });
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

fn wait(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if pred() {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out: {what}");
}

/// Waits until the Stage has applied `n` transactions.
fn applied(stage: &StageHandle, n: u64) {
    wait("transactions applied", || {
        stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) >= n
    });
}

/// The choices waiting for the Program, taken (the Stage answers in order: everything sent before
/// is handled).
fn gestures(stage: &mut StageHandle) -> Vec<FileGesture> {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::Files(FilesCtl::Take { reply: tx }));
    rx.recv_timeout(PATIENCE).expect("reply")
}

/// Waits until the Stage has handled everything sent on its control ring before.
fn barrier(stage: &mut StageHandle) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe { item: 0, reply: tx });
    rx.recv_timeout(PATIENCE).expect("the Stage answers");
}

/// A click, handled before anything sent after it (a transaction comes on another ring).
fn click(stage: &mut StageHandle, pos: [f64; 2]) {
    stage.send(StageCtl::Pointer {
        output: 0,
        pos,
        kind: PointerCtl::Motion,
    });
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
    barrier(stage);
}

fn open(content: &mut ContentEnds, turn: u64, card: ItemId, picker: ItemId) {
    send(content, turn, |t| {
        t.shell.push(ShellRequest::FilePicker {
            picker,
            requester: card,
            name: "Code editor".into(),
            mode: FileMode::ReadWrite,
            scope: FileScope::File,
            keep: true,
        })
    });
}

fn picked(content: &mut ContentEnds, turn: u64, picker: ItemId) {
    send(content, turn, |t| {
        t.shell.push(ShellRequest::FilePicked {
            picker,
            paths: vec![PathBuf::from("/home/someone/notes.txt")],
        })
    });
}

#[test]
fn a_choice_reaches_the_program_only_after_a_gesture_on_the_picker_once_per_gesture() {
    let (mut stage, mut content, [card, picker, _other]) = start();
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Pin {
            item: card,
            pin: Some(ScreenPin {
                anchor: [0.5, 0.5],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        })
    });
    open(&mut content, 3, card, picker);
    picked(&mut content, 4, picker);
    applied(&stage, 4);
    assert_eq!(gestures(&mut stage), vec![], "no gesture, no choice");
    wait("the frame with the picker flipped", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: picker,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 4)
    });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox {
        item: picker,
        reply: tx,
    });
    let (centre, size) = rx.recv_timeout(PATIENCE).expect("box").expect("placed");
    let open_at = [
        centre[0] - f64::from(size[0]) * 0.5 + 240.0,
        centre[1] - f64::from(size[1]) * 0.5 + 175.0,
    ];
    let entry_at = [
        centre[0] - f64::from(size[0]) * 0.5 + 100.0,
        centre[1] - f64::from(size[1]) * 0.5 + 20.0,
    ];
    click(&mut stage, entry_at);
    picked(&mut content, 5, picker);
    applied(&stage, 5);
    assert_eq!(
        gestures(&mut stage),
        vec![],
        "a click on a control that is not PICK"
    );
    click(&mut stage, open_at);
    picked(&mut content, 6, picker);
    applied(&stage, 6);
    let g = gestures(&mut stage);
    assert_eq!(g.len(), 1, "{g:?}");
    assert_eq!(
        (
            g[0].requester,
            &*g[0].name,
            g[0].mode,
            g[0].scope,
            g[0].origin,
            g[0].kept
        ),
        (
            card,
            "Code editor",
            FileMode::ReadWrite,
            FileScope::File,
            FileOrigin::Picked,
            true
        )
    );
    assert_eq!(g[0].paths, vec![PathBuf::from("/home/someone/notes.txt")]);
    picked(&mut content, 7, picker);
    applied(&stage, 7);
    assert_eq!(gestures(&mut stage), vec![], "once per gesture");
    stage.send(StageCtl::KeyEvent {
        keysym: RETURN,
        code: 28,
        pressed: true,
        repeat: false,
        mods: Mods::default(),
        text: None,
        t_dev: 0,
    });
    barrier(&mut stage);
    picked(&mut content, 8, picker);
    applied(&stage, 8);
    assert_eq!(gestures(&mut stage).len(), 1, "Return in the picker");
    send(&mut content, 9, |t| {
        t.shell.push(ShellRequest::FilePickerClosed { picker })
    });
    click(&mut stage, open_at);
    picked(&mut content, 10, picker);
    applied(&stage, 10);
    assert_eq!(gestures(&mut stage), vec![], "no session");
    stage.stop().expect("clean stop");
}

#[test]
fn nothing_covers_the_picker_and_a_press_in_its_box_is_its_own() {
    let (mut stage, mut content, [card, picker, other]) = start();
    open(&mut content, 2, card, picker);
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Pin {
            item: other,
            pin: Some(ScreenPin {
                anchor: [0.0, 0.0],
                offset: [0.0, 0.0],
                scale: 1.0,
            }),
        });
        t.shell.push(ShellRequest::Layer {
            item: other,
            layer: 250,
        });
    });
    applied(&stage, 3);
    wait("the picker on top", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let rows: Vec<u32> = stage
            .probe(1)
            .map(|p| p.visible.iter().map(|v| v.0).collect())
            .unwrap_or_default();
        rows.last() == Some(&1) && rows.contains(&2)
    });
    wait("the frame with the picker flipped", || {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: picker,
            reply: tx,
        });
        rx.recv_timeout(PATIENCE)
            .expect("probe")
            .flipped_turn
            .iter()
            .all(|&t| t >= 3)
    });
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox {
        item: picker,
        reply: tx,
    });
    let (centre, size) = rx.recv_timeout(PATIENCE).expect("box").expect("placed");
    let gap = [
        centre[0] - f64::from(size[0]) * 0.5 + 100.0,
        centre[1] - f64::from(size[1]) * 0.5 + 120.0,
    ];
    click(&mut stage, gap);
    wait("the press went to the picker", || {
        let mut got = false;
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Pointer {
                item,
                kind: PointerKind::Press { .. },
                ..
            } = e
            {
                assert_eq!(item, picker, "a press in the picker's box is the picker's");
                got = true;
            }
        }
        got
    });
    stage.stop().expect("clean stop");
}

#[test]
fn the_programs_answer_reaches_the_requester() {
    let (mut stage, mut content, [card, ..]) = start();
    let grant = FileGrant {
        source: "file:00112233445566778899aabbccddeeff".into(),
        name: "notes.txt".into(),
        mode: FileMode::Read,
        scope: FileScope::File,
    };
    stage.send(StageCtl::Files(FilesCtl::Granted {
        requester: card,
        grants: vec![grant.clone()],
    }));
    stage.send(StageCtl::Files(FilesCtl::Refused {
        requester: card,
        reason: "This is not a file".into(),
    }));
    let mut got = Vec::new();
    wait("both answers", || {
        while let Some(e) = content.ui_rx.recv() {
            match e {
                UiEvent::FileGranted { item, grants } => {
                    got.push(format!("granted {item} {}", grants[0].name))
                }
                UiEvent::FileRefused { item, reason } => {
                    got.push(format!("refused {item} {reason}"))
                }
                _ => {}
            }
        }
        got.len() == 2
    });
    assert_eq!(
        got,
        vec![
            format!("granted {card} notes.txt"),
            format!("refused {card} This is not a file")
        ]
    );
    stage.stop().expect("clean stop");
}

#[test]
fn an_assistive_click_on_the_pickers_open_control_is_a_confirm_gesture() {
    let (mut stage, mut content, [card, picker, other]) = start();
    open(&mut content, 2, card, picker);
    send(&mut content, 3, |t| {
        t.access.push((picker, NodeRef(5)));
        t.access.push((other, NodeRef(2)));
        t.shell.push(ShellRequest::FilePicked {
            picker,
            paths: vec![PathBuf::from("/home/someone/notes.txt")],
        });
    });
    applied(&stage, 3);
    assert_eq!(
        gestures(&mut stage),
        vec![],
        "no click on a PICK control of the picker"
    );
    send(&mut content, 4, |t| {
        t.access.push((picker, NodeRef(7)));
        t.shell.push(ShellRequest::FilePicked {
            picker,
            paths: vec![PathBuf::from("/home/someone/notes.txt")],
        });
        t.shell.push(ShellRequest::FilePicked {
            picker,
            paths: vec![PathBuf::from("/home/someone/other.txt")],
        });
    });
    applied(&stage, 4);
    let got = gestures(&mut stage);
    assert_eq!(got.len(), 1, "one choice per gesture: {got:?}");
    assert_eq!(got[0].paths, vec![PathBuf::from("/home/someone/notes.txt")]);
    assert_eq!(
        (got[0].requester, got[0].origin),
        (card, FileOrigin::Picked)
    );
    send(&mut content, 5, |t| {
        t.shell.push(ShellRequest::FilePickerClosed { picker });
        t.access.push((picker, NodeRef(7)));
        t.shell.push(ShellRequest::FilePicked {
            picker,
            paths: vec![PathBuf::from("/home/someone/notes.txt")],
        });
    });
    applied(&stage, 5);
    assert_eq!(gestures(&mut stage), vec![], "no session, no choice");
    stage.stop().expect("clean stop");
}

#[test]
fn keys_typed_right_after_the_picker_opens_reach_it_before_its_focus_is_applied() {
    let (mut stage, mut content, [card, picker, _other]) = start();
    open(&mut content, 2, card, picker);
    applied(&stage, 2);
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::HitProbe {
        item: picker,
        reply: tx,
    });
    assert_eq!(
        rx.recv_timeout(PATIENCE).expect("probe").focus_item,
        None,
        "no focus yet"
    );
    for (keysym, code, text) in [('n' as u32, 49, "n"), ('o' as u32, 24, "o")] {
        stage.send(StageCtl::KeyEvent {
            keysym,
            code,
            pressed: true,
            repeat: false,
            mods: Mods::default(),
            text: Some(text.into()),
            t_dev: lince_wire::now_ns(),
        });
    }
    let mut typed = Vec::new();
    let deadline = Instant::now() + PATIENCE;
    while typed.len() < 2 && Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Key {
                item,
                pressed: true,
                text: Some(t),
                ..
            } = e
            {
                typed.push((item, t.to_string()));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        typed,
        vec![(picker, "n".to_string()), (picker, "o".to_string())],
        "both keys reach the picker"
    );
    stage.stop().expect("clean stop");
}
