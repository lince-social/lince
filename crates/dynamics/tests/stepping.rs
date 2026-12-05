//! A Dynamics world on the kernel's stepping interface (stage 044a, EVT.T04, fixture B51): the
//! same state and command log give the same state hash, and a world restored to a snapshot and
//! stepped again reaches the hash recorded the first time.

use lince_dynamics::stepping::{AWAKE, DynamicsDomain, WAKE};
use lince_dynamics::{
    AreaSpec, BodySpec, Force, ForceKind, ForceLaw, Pose, RecordSet, TICK_NS, WorldCmd,
    WorldSettings,
};
use lince_wire::stepping::{Stepping, Value};
use std::sync::Arc;

fn tick(k: u64) -> u64 {
    k * TICK_NS
}

/// Thirty cards around an attracting Area.
fn scene(d: &mut DynamicsDomain) {
    let mut a = AreaSpec::rect([0.0, 0.0], [400.0, 400.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Newtonian,
        strength: 2_000.0,
        target: None,
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order(0..30)));
    d.push(WorldCmd::SetArea {
        area: 1,
        spec: Box::new(a),
    });
    for i in 0..30u32 {
        let x = (i % 6) as f64 * 320.0 - 800.0;
        let y = (i / 6) as f64 * 200.0 - 400.0;
        let mut s = BodySpec::card(x, y, 280.0, 112.0);
        s.record = Some(i as u64);
        d.push(WorldCmd::AddBody { row: i, spec: s });
    }
}

/// From tick 120 to tick 360, with a card dragged at tick 200 and released at tick 240.
fn second_half(d: &mut DynamicsDomain) {
    d.advance_to(tick(200));
    d.push(WorldCmd::Hold {
        row: 4,
        target: Pose::flat(600.0, 300.0),
    });
    d.advance_to(tick(240));
    d.push(WorldCmd::Release {
        row: 4,
        vel: None,
        cancel: false,
    });
    d.advance_to(tick(360));
}

#[test]
fn a_world_restored_to_a_snapshot_and_stepped_again_reaches_the_recorded_hash() {
    let mut d = DynamicsDomain::new("Dynamics", 7, WorldSettings::default());
    scene(&mut d);
    assert_eq!(
        d.next_due(),
        Some(tick(1)),
        "commands wait: the next step is due"
    );
    d.advance_to(tick(120));
    assert_eq!(d.now(), tick(120));
    let snapshot = d.get_state();
    second_half(&mut d);
    let recorded = d.state_hash();
    assert_ne!(recorded, snapshot.hash, "the world moved");

    d.set_state(&snapshot).expect("restore");
    assert_eq!(d.state_hash(), snapshot.hash, "restored to the snapshot");
    second_half(&mut d);
    assert_eq!(d.state_hash(), recorded, "stepped again to the same state");
}

#[test]
fn the_same_state_and_command_log_give_the_same_hash() {
    let run = || {
        let mut d = DynamicsDomain::new("Dynamics", 7, WorldSettings::default());
        scene(&mut d);
        d.advance_to(tick(120));
        second_half(&mut d);
        d.state_hash()
    };
    assert_eq!(run(), run());
}

#[test]
fn a_world_at_rest_is_not_due_and_an_input_wakes_it() {
    let mut d = DynamicsDomain::new("Dynamics", 7, WorldSettings::default());
    assert_eq!(d.next_due(), None, "an empty world is at rest");
    d.push(WorldCmd::AddBody {
        row: 1,
        spec: BodySpec::card(0.0, 0.0, 100.0, 50.0),
    });
    let mut steps = 0;
    while let Some(t) = d.next_due() {
        steps += d.advance_to(t).work;
        assert!(steps < 10_000, "the world comes to rest");
    }
    let rested = d.now();
    d.advance_to(rested + 60 * 1_000_000_000);
    assert_eq!(d.next_due(), None, "a minute at rest, nothing due");
    d.set_input(WAKE, Value::Bool(true)).expect("wake");
    assert!(d.next_due().is_some(), "woken");
    assert!(d.set_input(AWAKE, Value::Int(1)).is_err(), "an output");
}
