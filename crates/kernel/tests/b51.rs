//! Fixture B51 — events and time (stage 044a, EVT.W01): two timers due at one instant, a loop
//! with no delay, 1,000 timers armed far ahead, one Dynamics world with a snapshot, one
//! expression with mismatched units reached from two editors. Proofs: one order on every run, the
//! loop refused by name, no wake-ups, an equal state hash after restore, one checker. And the one
//! master advancing a Dynamics world beside an activity.

use std::sync::Arc;

use lince_dynamics::stepping::{DynamicsDomain, WAKE};
use lince_dynamics::{BodySpec, WorldCmd, WorldSettings};
use lince_kernel::devices;
use lince_kernel::{
    Activity, ControlMap, Dim, Master, NodeId, Port, Quantity, Refusal, SECOND, Stepping, Ty,
    Value, control_map, drive, expression,
};

/// Two Timers set to one instant (1 s) and one Counter, both Timers wired to it.
fn bench(order: &[(&str, u32)]) -> (Activity, NodeId) {
    let mut a = Activity::new("Events bench", 256);
    let timer = Arc::new(devices::timer(Quantity::seconds(1.0), None).expect("timer"));
    let mut timers = Vec::new();
    for &(name, source) in order {
        timers.push(a.add(name, source, timer.clone()).expect("add"));
    }
    let counter = a
        .add("Counter", 3, Arc::new(devices::counter().expect("counter")))
        .expect("add");
    for t in timers {
        let from = a.end(t, "fired").expect("fired");
        let to = a.end(counter, "count").expect("count");
        a.connect(from, to, 0).expect("connect");
    }
    (a, counter)
}

#[test]
fn two_timers_due_at_one_instant_fire_in_one_order_on_every_run() {
    let mut runs = Vec::new();
    for run in 0..20 {
        let order: &[(&str, u32)] = if run % 2 == 0 {
            &[("Timer A", 1), ("Timer B", 2)]
        } else {
            &[("Timer B", 2), ("Timer A", 1)]
        };
        let (a, _) = bench(order);
        let mut m = Master::new();
        let d = m.add(Box::new(a));
        drive(&mut m, 2 * SECOND);
        runs.push((m.state_hashes()[0], m.domain(d).map(|x| x.now())));
    }
    let (mut a, counter) = bench(&[("Timer A", 1), ("Timer B", 2)]);
    a.run_to(2 * SECOND);
    let lines: Vec<String> = a
        .trace()
        .iter()
        .filter(|e| e.stamp.time == SECOND)
        .map(|e| a.describe(e))
        .collect();
    assert_eq!(
        lines,
        [
            "1.000000000 s · µ0 · Timer A: timer fired",
            "1.000000000 s · µ0 · Timer B: timer fired",
            "1.000000000 s · µ1 · Counter: count ← 1 from Timer A",
            "1.000000000 s · µ1 · Counter: count ← 1 from Timer B",
        ]
    );
    assert_eq!(a.state_of(counter), &[Value::Int(2)]);
    let first = runs[0];
    assert!(runs.iter().all(|r| *r == first), "one order on every run");
}

#[test]
fn a_loop_with_no_delay_is_refused_when_connected_with_the_loop_named() {
    let (mut a, counter) = bench(&[("Timer A", 1), ("Timer B", 2)]);
    let from = a.end(counter, "value").expect("value");
    let to = a.end(counter, "count").expect("count");
    let refusal = a.connect(from, to, 0).expect_err("refused");
    assert_eq!(
        refusal.to_string(),
        "A zero-delay loop: Counter.value → Counter.count → Counter.value"
    );
}

#[test]
fn a_thousand_timers_armed_far_ahead_and_a_resting_world_make_no_wake_ups_for_a_minute() {
    let mut a = Activity::new("Far timers", 64);
    let timer = Arc::new(devices::timer(Quantity::seconds(3_600.0), None).expect("timer"));
    for i in 0..1_000u32 {
        a.add(&format!("Timer {i}"), i + 1, timer.clone())
            .expect("add");
    }
    let mut world = DynamicsDomain::new("Dynamics", 1, WorldSettings::default());
    world.push(WorldCmd::AddBody {
        row: 1,
        spec: BodySpec::card(0.0, 0.0, 100.0, 50.0),
    });
    while let Some(t) = world.next_due() {
        world.advance_to(t);
    }
    let mut m = Master::new();
    m.add(Box::new(a));
    m.add(Box::new(world));
    drive(&mut m, 0);
    let start = m.now();
    assert_eq!(
        drive(&mut m, start + 60 * SECOND),
        0,
        "no wake-ups for a minute"
    );
    assert_eq!(m.next_due(), Some(3_600 * SECOND));
}

#[test]
fn a_dynamics_world_restored_to_a_snapshot_and_stepped_again_reaches_the_recorded_hash() {
    let mut world = DynamicsDomain::new("Dynamics", 2, WorldSettings::default());
    for i in 0..12u32 {
        world.push(WorldCmd::AddBody {
            row: i,
            spec: BodySpec::card((i % 4) as f64 * 90.0, (i / 4) as f64 * 40.0, 120.0, 60.0),
        });
    }
    let mut m = Master::new();
    let d = m.add(Box::new(world));
    m.advance_to(SECOND / 2);
    let snapshots = m.snapshots();
    m.advance_to(2 * SECOND);
    let recorded = m.state_hashes();
    m.restore(&snapshots).expect("restore");
    assert_eq!(m.state_hashes()[d as usize], snapshots[0].hash);
    // The world's clock goes on from where the master stands (2 s): 1.5 s later the world is at
    // 2 s of its own time again.
    m.advance_to(2 * SECOND + 3 * SECOND / 2);
    assert_eq!(m.domain(d).map(|w| w.now()), Some(2 * SECOND));
    assert_eq!(m.state_hashes(), recorded);
}

#[test]
fn an_expression_with_mismatched_units_is_refused_by_one_checker_from_two_editors() {
    let length = Port::input("length", Ty::real(Dim::LENGTH));
    let result = Port::output("result", Ty::real(Dim::LENGTH));
    let typed = expression("Formula", "length + 2 s", &[length.clone()], result.clone());
    let mapped = control_map(&ControlMap {
        name: "Control map".into(),
        input: length,
        gain: Quantity::new(1.0, Dim::NONE),
        offset: Quantity::seconds(2.0),
        output: result,
    });
    let refusal = Refusal::UnitMismatch {
        op: "+",
        left: Dim::LENGTH,
        right: Dim::TIME,
    };
    assert_eq!(typed, Err(refusal.clone()));
    assert_eq!(mapped, Err(refusal));
}

#[test]
fn one_master_advances_a_dynamics_world_beside_an_activity() {
    // An activity: a Timer at 1 s, and a rule "fired > 0" shown to the master as "pulse".
    let mut a = Activity::new("Devices", 64);
    let timer = a
        .add(
            "Timer",
            1,
            Arc::new(devices::timer(Quantity::seconds(1.0), None).expect("timer")),
        )
        .expect("add");
    let rule = expression(
        "Rule",
        "fired > 0",
        &[Port::input("fired", Ty::Int)],
        Port::output("pulse", Ty::Bool),
    )
    .expect("rule");
    let rule = a.add("Rule", 2, Arc::new(rule)).expect("add");
    let from = a.end(timer, "fired").expect("fired");
    let to = a.end(rule, "fired").expect("input");
    a.connect(from, to, 0).expect("connect");
    let pulse = a
        .expose(a.end(rule, "pulse").expect("pulse"), "pulse")
        .expect("expose");

    // A world whose one card has come to rest.
    let mut world = DynamicsDomain::new("Dynamics", 3, WorldSettings::default());
    world.push(WorldCmd::AddBody {
        row: 1,
        spec: BodySpec::card(0.0, 0.0, 100.0, 50.0),
    });
    while let Some(t) = world.next_due() {
        world.advance_to(t);
    }

    let mut m = Master::new();
    let devices_id = m.add(Box::new(a));
    let world_id = m.add(Box::new(world));
    m.connect((devices_id, pulse), (world_id, WAKE))
        .expect("wire the pulse to the world");
    drive(&mut m, 0);
    assert_eq!(m.next_due(), Some(SECOND), "only the timer is due");
    m.advance_to(SECOND);
    assert!(
        m.domain(world_id).and_then(|w| w.next_due()).is_some(),
        "the pulse woke the world"
    );
    m.advance_to(2 * SECOND);
    assert_eq!(m.domain(world_id).map(|w| w.now()), Some(2 * SECOND));
    assert_eq!(m.state_hashes().len(), 2);
}
