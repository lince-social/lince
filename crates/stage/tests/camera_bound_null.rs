//! A drawn Area bound to the camera (the old Item controls' "Bind Area to camera" and "Detach
//! Area binding"; `command::CAMERA_BIND`, `CAMERA_UNBIND`) on a Stage with no GPU: the test plays
//! Content, which declares the Area and runs the commands, and reads what the Stage sends
//! Dynamics.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::screen::command;
use lince_wire::{
    AreaDef, ContentEnds, DrawnArea, DynCmd, DynamicsEnds, ItemId, Reach, Shape, ShellRequest, Txn,
    UiEvent,
};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

/// An Area element of 200 × 200 at (300, 0) and a plain one at (−300, 0); the view at the origin.
fn start() -> (StageHandle, ContentEnds, DynamicsEnds, ItemId, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    let (stage, _grants, (area, plain)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let area = s
            .add_item(
                ws,
                Pose::flat(300.0, 0.0),
                [100.0, 100.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .expect("area");
        let plain = s
            .add_item(
                ws,
                Pose::flat(-300.0, 0.0),
                [100.0, 100.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .expect("plain");
        (area, plain)
    })
    .expect("stage");
    (stage, content, dynamics, area, plain)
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

fn item_centre(stage: &mut StageHandle, item: ItemId) -> [f64; 2] {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(PATIENCE)
        .expect("reply")
        .expect("a placement")
        .0
}

/// Waits until `item`'s centre is `want` (a frame composes it), or fails with where it is.
fn wait_centre(stage: &mut StageHandle, item: ItemId, want: [f64; 2]) {
    let deadline = Instant::now() + PATIENCE;
    let mut at = item_centre(stage, item);
    while Instant::now() < deadline {
        if (at[0] - want[0]).abs() < 1e-6 && (at[1] - want[1]).abs() < 1e-6 {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
        at = item_centre(stage, item);
    }
    panic!("item at {at:?}, not {want:?}");
}

/// The newest `SetArea` centre Dynamics got until now (waits a little for the Stage's turn).
fn last_area_centre(dynamics: &mut DynamicsEnds) -> Option<[f64; 2]> {
    std::thread::sleep(Duration::from_millis(100));
    let mut last = None;
    while let Some(c) = dynamics.cmd_rx.recv() {
        if let DynCmd::SetArea { spec, .. } = c {
            last = Some(spec.centre);
        }
    }
    last
}

#[test]
fn a_bound_area_keeps_its_place_in_the_view_and_its_forces_follow_until_detached() {
    let (mut stage, mut content, mut dynamics, area, plain) = start();
    let drawn = DrawnArea {
        navigation: None,
        shape: Shape::Rect {
            half: [100.0, 100.0],
        },
        reach: Reach::Shape { radius: 0.0 },
        forces: Vec::new(),
        scale: 1.0,
        depth: 0.0,
        selector: None,
        active: true,
        graph: None,
        binding: None,
        members: std::sync::Arc::from(Vec::<ItemId>::new()),
        immune: std::sync::Arc::from(Vec::<ItemId>::new()),
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Areas {
            owner: area,
            areas: vec![AreaDef {
                key: 1,
                rect: [0.0, 0.0, 200.0, 200.0],
                drawn: Some(Box::new(drawn)),
                ..Default::default()
            }],
        })
    });
    assert_eq!(
        last_area_centre(&mut dynamics),
        Some([300.0, 0.0]),
        "the Area in Dynamics where its element is"
    );

    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Select { items: vec![plain] });
        t.shell.push(ShellRequest::Command {
            command: command::CAMERA_BIND,
        });
    });
    let deadline = Instant::now() + PATIENCE;
    let mut refused = false;
    while Instant::now() < deadline && !refused {
        while let Some(e) = content.ui_rx.recv() {
            refused |= matches!(e, UiEvent::CommandRefused { command: c, .. } if c == command::CAMERA_BIND);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(refused, "a plain element cannot be bound");

    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Select { items: vec![area] });
        t.shell.push(ShellRequest::Command {
            command: command::CAMERA_BIND,
        });
    });
    std::thread::sleep(Duration::from_millis(50));
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [1_000.0, 500.0],
        zoom: 1.0,
    });
    wait_centre(&mut stage, area, [1_300.0, 500.0]);
    assert_eq!(
        last_area_centre(&mut dynamics),
        Some([1_300.0, 500.0]),
        "its forces act where it is now"
    );
    assert_eq!(
        item_centre(&mut stage, plain),
        [-300.0, 0.0],
        "the rest of the canvas stays"
    );
    assert_eq!(
        last_area_centre(&mut dynamics),
        None,
        "nothing sent while the camera rests"
    );

    send(&mut content, 4, |t| {
        t.shell.push(ShellRequest::Command {
            command: command::CAMERA_UNBIND,
        })
    });
    std::thread::sleep(Duration::from_millis(50));
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [0.0, 0.0],
        zoom: 1.0,
    });
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        item_centre(&mut stage, area),
        [1_300.0, 500.0],
        "detached, it stays"
    );
    stage.stop().expect("clean stop");
}
