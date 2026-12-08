//! Dynamics comes to rest while no view shows the workspace whose bodies moved: the program's
//! "awake" state clears when Dynamics says so (`DynEvent::Settled`), with no frame drawn for it.
//! Before, only a frame that sampled the settled snapshot cleared it, and no frame samples a
//! workspace no view shows, so it stayed set until that workspace was shown again (a rest watch
//! then waited forever with nothing on the output moving).

use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::DynState;
use lince_stage::shell::placements::{Authority, Pose};
use lince_wire::{DynEvent, Vel};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// The ceiling of every wait: generous, because the machine is loaded; a passing run never waits
/// for it.
const PATIENCE: Duration = Duration::from_secs(30);

#[test]
fn a_workspace_no_view_shows_settles_without_a_frame() {
    let (ends, content, mut dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(content);
    let (stage, _grants, row) = spawn_null(NullStageConfig::default(), ends, |s| {
        let hidden = s.add_workspace();
        let shown = s.add_workspace();
        let v = s.add_view(0, shown);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.set_workspace_camera(hidden, [1000.0, 0.0], 1.0);
        // The workspace on the output has no physics (a new, empty workspace); the one with the
        // moving body is shown by no view.
        s.set_dynamics(shown, DynState::Off);
        s.set_dynamics(hidden, DynState::Settled);
        let item = s
            .add_item(
                hidden,
                Pose::flat(1000.0, 0.0),
                [40.0, 20.0, 0.0],
                premul_rgba8(90, 90, 90, 255),
                Authority::Physics,
            )
            .unwrap();
        s.item_row(item).unwrap()
    })
    .expect("stage");
    let status = stage.status.clone();
    let wait = |what: &str, ok: &dyn Fn() -> bool| {
        let deadline = Instant::now() + PATIENCE;
        while !ok() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    };

    // The body moves: Dynamics publishes and says it is awake.
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = 1;
    snap.t_ns = lince_stage::time::now_ns();
    snap.settled = false;
    snap.poses.clear();
    snap.poses
        .push((row, Pose::flat(1030.0, 0.0), Vel::default()));
    dynamics.snapshots.publish(snap);
    dynamics.evt_tx.send(DynEvent::Awake);
    dynamics.evt_tx.flush();
    wait("the Stage heard that Dynamics is awake", &|| {
        status.dyn_awake.load(Ordering::Relaxed)
    });
    wait("the output is idle", &|| {
        status.idle[0].load(Ordering::Relaxed)
    });
    std::thread::sleep(Duration::from_millis(100));
    let frames = status.frames[0].load(Ordering::Relaxed);

    // It settles while still hidden: the settled snapshot, then the announcement.
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = 2;
    snap.t_ns = lince_stage::time::now_ns();
    snap.settled = true;
    snap.poses.clear();
    snap.poses
        .push((row, Pose::flat(1040.0, 0.0), Vel::default()));
    dynamics.snapshots.publish(snap);
    dynamics.evt_tx.send(DynEvent::Settled);
    dynamics.evt_tx.flush();
    wait(
        "the Stage's awake state cleared with nothing shown",
        &|| !status.dyn_awake.load(Ordering::Relaxed),
    );
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        status.frames[0].load(Ordering::Relaxed),
        frames,
        "settling a workspace no view shows draws no frame"
    );
    assert!(
        status.idle[0].load(Ordering::Relaxed),
        "the output stays idle"
    );
    drop(stage);
}
