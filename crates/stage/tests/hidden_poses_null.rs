//! A workspace no view shows keeps up with Dynamics (render, for shell's workspace switching,
//! DS-54): its bodies' poses follow the snapshots unblended and undamaged, so when it is shown
//! again its cards are where Dynamics left them, not where they were when the view left.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::scene::types::premul_rgba8;
use lince_stage::shell::DynState;
use lince_stage::shell::placements::{Authority, Pose, Row};
use lince_stage::shell::workspaces::WorkspacesCtl;
use lince_stage::stage::proto::{ItemId, StageCtl};
use lince_wire::{DynEvent, DynamicsEnds, Vel};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The ceiling of every wait: generous, because the machine is loaded; a passing run never waits
/// for it.
const PATIENCE: Duration = Duration::from_secs(30);

fn centre(stage: &mut StageHandle, item: ItemId) -> [f64; 2] {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(Duration::from_secs(5))
        .expect("reply")
        .expect("a box")
        .0
}

/// Shows workspace `ws` in view 0 and waits until the view has taken its camera.
fn show(stage: &mut StageHandle, ws: u8, camera: [f64; 2]) {
    stage.send(StageCtl::Workspaces(WorkspacesCtl::Show {
        view: 0,
        workspace: ws,
    }));
    let deadline = Instant::now() + PATIENCE;
    loop {
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::Probe { view: 0, reply: tx });
        if rx
            .recv_timeout(Duration::from_secs(5))
            .expect("probe")
            .centre
            == camera
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the view never showed workspace {ws}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn wait_for(stage: &mut StageHandle, item: ItemId, x: f64, what: &str) {
    let deadline = Instant::now() + PATIENCE;
    while centre(stage, item)[0] != x {
        assert!(
            Instant::now() < deadline,
            "{what}: the card is at {:?}, not at x = {x}",
            centre(stage, item)
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Dynamics publishes a snapshot of the two bodies and says it is awake.
fn publish(dynamics: &mut DynamicsEnds, tick: u64, settled: bool, bodies: &[(Row, f64)]) {
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = tick;
    snap.t_ns = lince_stage::time::now_ns();
    snap.settled = settled;
    snap.poses.clear();
    for &(row, x) in bodies {
        snap.poses.push((row, Pose::flat(x, 0.0), Vel::default()));
    }
    dynamics.snapshots.publish(snap);
    dynamics.evt_tx.send(DynEvent::Awake);
    dynamics.evt_tx.flush();
}

#[test]
fn a_hidden_workspaces_bodies_are_where_dynamics_left_them_when_it_is_shown_again() {
    let (ends, content, mut dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(content);
    let (mut stage, _grants, (ws_a, ws_b, a, b, rows)) =
        spawn_null(NullStageConfig::default(), ends, |s| {
            let ws_a = s.add_workspace();
            let ws_b = s.add_workspace();
            let v = s.add_view(0, ws_a);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_camera(ws_b, [1000.0, 0.0], 1.0);
            s.set_dynamics(ws_a, DynState::Settled);
            s.set_dynamics(ws_b, DynState::Settled);
            let colour = premul_rgba8(90, 90, 90, 255);
            let a = s
                .add_item(
                    ws_a,
                    Pose::flat(100.0, 0.0),
                    [40.0, 20.0, 0.0],
                    colour,
                    Authority::Physics,
                )
                .unwrap();
            let b = s
                .add_item(
                    ws_b,
                    Pose::flat(1000.0, 0.0),
                    [40.0, 20.0, 0.0],
                    colour,
                    Authority::Physics,
                )
                .unwrap();
            (
                ws_a,
                ws_b,
                a,
                b,
                (s.item_row(a).unwrap(), s.item_row(b).unwrap()),
            )
        })
        .expect("stage");
    publish(
        &mut dynamics,
        1,
        false,
        &[(rows.0, 130.0), (rows.1, 1000.0)],
    );
    wait_for(&mut stage, a, 130.0, "A's card while A is shown");

    show(&mut stage, ws_b, [1000.0, 0.0]);
    publish(&mut dynamics, 2, true, &[(rows.0, 300.0), (rows.1, 1030.0)]);
    wait_for(&mut stage, b, 1030.0, "B's card while B is shown");
    assert_eq!(
        centre(&mut stage, a),
        [300.0, 0.0],
        "a card of a hidden workspace keeps up with Dynamics"
    );

    show(&mut stage, ws_a, [0.0, 0.0]);
    assert_eq!(
        centre(&mut stage, a),
        [300.0, 0.0],
        "shown again where Dynamics left it"
    );
    stage.stop().unwrap();
}
