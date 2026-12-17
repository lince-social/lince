//! Workspace stage 021 on a Stage with no GPU: a drawn Area's force target bound to another
//! element and to the camera, with an offset; its members and the elements immune to it named to
//! Dynamics by row. The test plays Content, which declares the Area, and reads what the Stage
//! sends Dynamics: the target follows its anchor, the region never moves with it, and an anchor
//! at rest sends nothing.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    AreaDef, AreaSpec, ContentEnds, DrawnArea, DynCmd, DynamicsEnds, Force, ForceKind, ForceLaw,
    ItemId, Reach, Shape, ShellRequest, TargetAnchor, TargetBinding, Txn,
};
use std::sync::{Arc, mpsc};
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

/// The drawn Area: a square filling its box that attracts its members toward its target.
fn drawn(binding: TargetBinding, members: &[ItemId], immune: &[ItemId]) -> DrawnArea {
    DrawnArea {
        navigation: None,
        shape: Shape::Rect {
            half: [100.0, 100.0],
        },
        reach: Reach::Unlimited,
        forces: vec![Force {
            kind: ForceKind::Attract,
            law: ForceLaw::Simple,
            strength: 100.0,
            target: None,
        }],
        scale: 1.0,
        depth: 200.0,
        selector: None,
        active: true,
        graph: None,
        binding: Some(binding),
        members: Arc::from(members.to_vec()),
        immune: Arc::from(immune.to_vec()),
    }
}

fn declare(content: &mut ContentEnds, turn: u64, owner: ItemId, drawn: DrawnArea) {
    send(content, turn, |t| {
        t.shell.push(ShellRequest::Areas {
            owner,
            areas: vec![AreaDef {
                key: 1,
                rect: [0.0, 0.0, 200.0, 200.0],
                drawn: Some(Box::new(drawn)),
                ..Default::default()
            }],
        })
    });
}

/// The newest `SetArea` Dynamics got until now (waits a little for the Stage's turns).
fn last_area(dynamics: &mut DynamicsEnds) -> Option<Box<AreaSpec>> {
    std::thread::sleep(Duration::from_millis(150));
    let mut last = None;
    while let Some(c) = dynamics.cmd_rx.recv() {
        if let DynCmd::SetArea { spec, .. } = c {
            last = Some(spec);
        }
    }
    last
}

fn item_centre(stage: &mut StageHandle, item: ItemId) -> [f64; 2] {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(PATIENCE)
        .expect("reply")
        .expect("a placement")
        .0
}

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

fn target(spec: &AreaSpec) -> Option<[f64; 2]> {
    spec.forces.first().and_then(|f| f.target)
}

/// Waits for a `SetArea` whose target is `want` (a camera may glide there over a few frames), and
/// returns it.
fn wait_target(dynamics: &mut DynamicsEnds, want: [f64; 2]) -> Box<AreaSpec> {
    let deadline = Instant::now() + PATIENCE;
    let mut seen = None;
    while Instant::now() < deadline {
        while let Some(c) = dynamics.cmd_rx.recv() {
            if let DynCmd::SetArea { spec, .. } = c {
                if target(&spec) == Some(want) {
                    return spec;
                }
                seen = target(&spec);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no Area aimed at {want:?}; the last aimed at {seen:?}");
}

#[test]
fn a_bound_target_follows_its_anchor_and_rests_with_it() {
    let (mut stage, mut content, mut dynamics, area, plain) = start();

    // Bound to the plain element, 50 units below its centre; the element is the Area's member.
    declare(
        &mut content,
        1,
        area,
        drawn(
            TargetBinding {
                anchor: TargetAnchor::Item(plain),
                offset: [0.0, 50.0],
            },
            &[plain],
            &[],
        ),
    );
    let spec = last_area(&mut dynamics).expect("the Area in Dynamics");
    assert_eq!(spec.centre, [300.0, 0.0], "the region where its element is");
    assert_eq!(
        target(&spec),
        Some([-600.0, 50.0]),
        "the target at the element plus the offset, from the Area's centre"
    );
    assert_eq!((spec.members.len(), spec.immune.len()), (1, 0));

    // The anchor moves: the target follows; the region stays.
    stage.send(StageCtl::Move {
        item: plain,
        x: -500.0,
        y: 100.0,
    });
    wait_centre(&mut stage, plain, [-500.0, 100.0]);
    let spec = wait_target(&mut dynamics, [-800.0, 150.0]);
    assert_eq!(
        spec.centre,
        [300.0, 0.0],
        "moving the target moves no region"
    );

    // The anchor rests: nothing is sent.
    assert!(
        last_area(&mut dynamics).is_none(),
        "nothing sent while the anchor rests"
    );

    // Bound to the camera instead; the plain element now immune to the Area.
    declare(
        &mut content,
        2,
        area,
        drawn(
            TargetBinding {
                anchor: TargetAnchor::Camera,
                offset: [0.0, 0.0],
            },
            &[],
            &[plain],
        ),
    );
    let spec = last_area(&mut dynamics).expect("the Area bound to the camera");
    assert_eq!(target(&spec), Some([-300.0, 0.0]), "the camera's centre");
    assert_eq!((spec.members.len(), spec.immune.len()), (0, 1));
    stage.send(StageCtl::Camera {
        view: 0,
        centre: [1_000.0, 500.0],
        zoom: 1.0,
    });
    let spec = wait_target(&mut dynamics, [700.0, 500.0]);
    assert_eq!(
        spec.centre,
        [300.0, 0.0],
        "the target follows the camera, not the region"
    );
    assert!(
        last_area(&mut dynamics).is_none(),
        "nothing sent while the camera rests"
    );
    stage.stop().expect("clean stop");
}
