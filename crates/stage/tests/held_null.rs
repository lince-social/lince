//! A held card keeps the pointer's pose (`05g` §2, `05d` §4): in a dragged graph card Dynamics
//! moves a kinematic body only to push its neighbours, and the Stage draws the card where the
//! pointer put it. A body under physics follows the snapshots as before.

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::DynState;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_wire::{DynEvent, Vel};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn a_held_row_keeps_the_pointers_pose_while_a_physics_row_follows_the_snapshots() {
    let (ends, content, mut dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(content);
    let (mut stage, _grants, (held, free, rows)) =
        spawn_null(NullStageConfig::default(), ends, |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_dynamics(ws, DynState::Settled);
            let colour = premul_rgba8(90, 90, 90, 255);
            let held = s
                .add_item(
                    ws,
                    Pose::flat(-100.0, 0.0),
                    [40.0, 20.0, 0.0],
                    colour,
                    Authority::Held,
                )
                .unwrap();
            let free = s
                .add_item(
                    ws,
                    Pose::flat(100.0, 0.0),
                    [40.0, 20.0, 0.0],
                    colour,
                    Authority::Physics,
                )
                .unwrap();
            (
                held,
                free,
                (s.item_row(held).unwrap(), s.item_row(free).unwrap()),
            )
        })
        .expect("stage");
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = 1;
    snap.t_ns = lince_stage::time::now_ns();
    snap.settled = true;
    snap.poses.clear();
    for (row, x) in [(rows.0, -70.0), (rows.1, 130.0)] {
        snap.poses.push((row, Pose::flat(x, 0.0), Vel::default()));
    }
    dynamics.snapshots.publish(snap);
    dynamics.evt_tx.send(DynEvent::Awake);
    dynamics.evt_tx.flush();
    let centre = |stage: &mut lince_stage::harness::StageHandle, item| {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(Duration::from_secs(2))
            .expect("reply")
            .expect("a box")
            .0
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while centre(&mut stage, free)[0] != 130.0 {
        assert!(
            Instant::now() < deadline,
            "the physics row never followed its snapshot"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        centre(&mut stage, held),
        [-100.0, 0.0],
        "the held row stays where the pointer put it"
    );
    stage.stop().unwrap();
}
