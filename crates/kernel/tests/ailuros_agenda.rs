//! Ailuros · the blinking lamp's timed behavior on the one agenda (Blink `detail_transfer`,
//! Fidelity `detail_binding`).
//!
//! The lamp here is the `experiments/room.json` policy: a logical power input, one light output,
//! one timer and the phase it needs to recover. **No electrical integration happens between
//! edges or on an edge** — this activity has no solver at all — and no view, camera or frame rate
//! appears anywhere, because none of them can schedule work.
//!
//! What it proves:
//!
//! - An external input queued for the instant a timer is due is settled **before** that edge,
//!   invalidates its generation and leaves the lamp dark: no on pulse, no live deadline.
//! - The same input delivered **after** the edge was committed preserves the on event, followed
//!   by off in a later microstep.
//! - Step, one advance and a checkpoint replayed agree on that order, exactly.
//! - Cancelled generations are counted apart from live timers.
//! - Cutting power cancels the next edge; re-enabling starts a new interval at its full length.
//! - A simultaneous burst under a small budget keeps the unrestricted order, and the clock is
//!   never reported past an undelivered event.
//! - Between deadlines, with its inputs unchanged, the lamp processes nothing.

use std::sync::Arc;

use lince_kernel::activity::{MAX_QUEUED_INPUTS, QueuedInput, Source};
use lince_kernel::agenda::Generations;
use lince_kernel::form::{Effect, Op, Trigger};
use lince_kernel::master::{Batch, Master};
use lince_kernel::{
    Activity, Budget, Checked, End, Form, Port, PortId, Quantity, Refusal, SECOND, Snapshot, Stamp,
    Stepping, Time, Ty, Value, check,
};
use lince_wire::stepping::SOURCE_INPUT;

/// The lamp's own source id: stable, so its edges keep one order across runs.
const LAMP: u32 = 7;
/// The outside channel that carries hall power, as `inputs: {"enabled": "hall-power"}` names it.
const HALL_POWER: Source = Source(1);

/// The timed light of `experiments/room.json`: a logical power input, one output, one timer.
///
/// `starts_on` is that policy's: on being enabled the light takes that state and the timer is
/// armed for **that state's own interval**, at its full length. Cutting power cancels the edge
/// and darkens the output.
fn timed_light(on_ns: Time, off_ns: Time, starts_on: bool) -> Checked {
    let seconds = |ns: Time| Quantity::seconds(ns as f64 / SECOND as f64);
    let mut f = Form::new("Timed light");
    let enabled = f.port(Port::input("enabled", Ty::Bool));
    let light = f.port(Port::output("light", Ty::Bool));
    let on = f.slot("on", Ty::Bool, Value::Bool(false));
    let timer = f.timer();
    let powered = f.push(Op::Input(enabled));
    let cut = f.push(Op::Not(powered));
    let now_on = f.push(Op::State(on));
    let flipped = f.push(Op::Not(now_on));
    let dark = f.push(Op::Const(Value::Bool(false), Ty::Bool));
    let first = f.push(Op::Const(Value::Bool(starts_on), Ty::Bool));
    let on_for = f.push(seconds(on_ns).op());
    let off_for = f.push(seconds(off_ns).op());
    // After an edge, wait out the interval of the state the light has just taken.
    let wait = f.push(Op::Select(flipped, on_for, off_for));
    let opening = f.push(Op::Select(first, on_for, off_for));
    f.react(
        Trigger::Input(enabled),
        Some(powered),
        vec![
            Effect::Set(on, first),
            Effect::Emit {
                port: light,
                value: first,
                delay: 0,
            },
            Effect::Arm {
                timer,
                after: opening,
            },
        ],
    );
    f.react(
        Trigger::Input(enabled),
        Some(cut),
        vec![
            Effect::Set(on, dark),
            Effect::Emit {
                port: light,
                value: dark,
                delay: 0,
            },
            Effect::Cancel(timer),
        ],
    );
    f.react(
        Trigger::Timer(timer),
        Some(powered),
        vec![
            Effect::Set(on, flipped),
            Effect::Emit {
                port: light,
                value: flipped,
                delay: 0,
            },
            Effect::Arm { timer, after: wait },
        ],
    );
    check(f).expect("the timed light passes the one checker")
}

/// One lamp standing at time 0, with its power input and light output exposed.
fn lamp(on_ns: Time, off_ns: Time, starts_on: bool) -> (Activity, PortId, End) {
    let mut a = Activity::new("Hall lamp", 64);
    let node = a
        .add(
            "lamp-01",
            LAMP,
            Arc::new(timed_light(on_ns, off_ns, starts_on)),
        )
        .expect("add the lamp");
    let power = a.end(node, "enabled").expect("enabled");
    let light = a.end(node, "light").expect("light");
    let input = a.expose(power, "enabled").expect("expose the power input");
    a.expose(light, "light").expect("expose the light");
    (a, input, light)
}

fn events(a: &Activity) -> Vec<String> {
    a.trace().iter().map(|e| a.describe(e)).collect()
}

/// A lamp powered at time 0 whose first edge is due at 1 s, with power off already queued for
/// that deadline — before the instant has been processed.
fn queued_run() -> (Activity, PortId, End) {
    let (mut a, power, light) = lamp(SECOND, SECOND, false);
    a.set_input(power, Value::Bool(true)).expect("power on");
    a.run_to(0);
    a.queue_input(QueuedInput {
        at: Stamp::new(SECOND, 0, SOURCE_INPUT),
        port: power,
        value: Value::Bool(false),
        source: HALL_POWER,
    })
    .expect("queue power off at the 1 s deadline");
    (a, power, light)
}

#[test]
fn a_queued_input_at_the_deadline_precedes_the_edge_and_leaves_the_lamp_dark() {
    let (mut a, _, light) = queued_run();
    assert_eq!(a.now(), 0, "queueing an input advances nothing");
    assert_eq!(
        a.next_due(),
        Some(SECOND),
        "the on edge is still due at 1 s"
    );
    assert_eq!(
        a.generations(),
        Generations {
            live: 1,
            cancelled: 0
        }
    );
    assert_eq!(a.queued().len(), 1, "one known future input");
    assert_eq!(a.queued()[0].value, Value::Bool(false));

    a.run_to(2 * SECOND);

    assert!(a.queued().is_empty(), "it was delivered, once");
    assert_eq!(a.value(light), Some(Value::Bool(false)), "no on pulse");
    assert_eq!(a.next_due(), None, "no live deadline");
    assert_eq!(
        a.generations(),
        Generations {
            live: 0,
            cancelled: 1
        },
        "the edge's generation was retired, not quietly dropped"
    );
    assert_eq!(
        events(&a),
        [
            "0.000000000 s · µ0 · lamp-01: enabled ← true from outside",
            "1.000000000 s · µ0 · lamp-01: enabled ← false from outside",
        ],
        "the external input at microstep zero, and no edge after it"
    );
}

#[test]
fn the_same_input_after_the_committed_edge_keeps_the_on_event_then_off() {
    let (mut a, power, light) = lamp(SECOND, SECOND, false);
    a.set_input(power, Value::Bool(true)).expect("power on");
    a.run_to(0);

    // Advance through the deadline first: the edge is committed at that time.
    a.run_to(SECOND);
    assert_eq!(a.value(light), Some(Value::Bool(true)), "the on event");
    assert_eq!(a.now(), SECOND);

    // Only then deliver power off, which takes the next microstep of the same instant.
    a.set_input(power, Value::Bool(false)).expect("power off");
    a.run_to(SECOND);

    assert_eq!(a.value(light), Some(Value::Bool(false)), "off after on");
    assert_eq!(a.next_due(), None, "and no live deadline");
    assert_eq!(
        events(&a),
        [
            "0.000000000 s · µ0 · lamp-01: enabled ← true from outside",
            "1.000000000 s · µ0 · lamp-01: timer fired",
            "1.000000000 s · µ1 · lamp-01: enabled ← false from outside",
        ],
        "the on event, followed by off in a later microstep"
    );
}

#[test]
fn step_one_advance_and_a_replayed_checkpoint_agree_on_that_order() {
    let runs: [(fn() -> (Activity, PortId, End), &[&str]); 2] = [
        (
            queued_run,
            &[
                "0.000000000 s · µ0 · lamp-01: enabled ← true from outside",
                "1.000000000 s · µ0 · lamp-01: enabled ← false from outside",
            ],
        ),
        (
            committed_run,
            &[
                "0.000000000 s · µ0 · lamp-01: enabled ← true from outside",
                "1.000000000 s · µ0 · lamp-01: timer fired",
                "1.000000000 s · µ1 · lamp-01: enabled ← false from outside",
            ],
        ),
    ];
    for (prepare, expected) in runs {
        // Step: the next due instant alone, again and again.
        let (mut stepped, _, _) = prepare();
        while stepped.next_due().is_some_and(|t| t <= 2 * SECOND) {
            stepped.step();
        }
        stepped.run_to(2 * SECOND);

        // One advance over the whole interval.
        let (mut batched, _, _) = prepare();
        batched.run_to(2 * SECOND);

        // A checkpoint taken before the interval, run, restored and run again.
        let (mut replayed, _, _) = prepare();
        let checkpoint: Snapshot = replayed.get_state();
        replayed.run_to(2 * SECOND);
        let once = events(&replayed);
        let hash = replayed.state_hash();
        replayed
            .set_state(&checkpoint)
            .expect("the checkpoint belongs to this activity");
        assert_eq!(replayed.state_hash(), checkpoint.hash, "restored exactly");
        replayed.run_to(2 * SECOND);

        assert_eq!(events(&batched), expected, "the order the Record requires");
        assert_eq!(events(&stepped), events(&batched), "step and one advance");
        assert_eq!(
            events(&replayed),
            events(&batched),
            "replay and one advance"
        );
        assert_eq!(events(&replayed), once, "the replay repeats its own run");
        assert_eq!(replayed.state_hash(), hash);
        assert_eq!(stepped.state_hash(), batched.state_hash());
        assert_eq!(
            stepped.generations(),
            batched.generations(),
            "and on what was cancelled"
        );
    }
}

/// The other run of `detail_transfer`: the same input, delivered after the edge at 1 s was
/// committed, so it takes a later microstep of that instant.
fn committed_run() -> (Activity, PortId, End) {
    let (mut a, power, light) = lamp(SECOND, SECOND, false);
    a.set_input(power, Value::Bool(true)).expect("power on");
    a.run_to(0);
    a.queue_input(QueuedInput {
        // Microstep 1 of the deadline: after the edge of microstep 0 has been committed.
        at: Stamp::new(SECOND, 1, SOURCE_INPUT),
        port: power,
        value: Value::Bool(false),
        source: HALL_POWER,
    })
    .expect("queue power off at the microstep after the deadline");
    (a, power, light)
}

#[test]
fn queueing_refuses_the_present_instant_a_full_queue_and_a_duplicate() {
    let (mut a, power, _) = lamp(SECOND, SECOND, true);
    a.set_input(power, Value::Bool(true)).expect("power on");
    a.run_to(0);
    let at = |time| QueuedInput {
        at: Stamp::new(time, 0, SOURCE_INPUT),
        port: power,
        value: Value::Bool(false),
        source: HALL_POWER,
    };

    // At or before the present instant: refused rather than applied late.
    assert_eq!(
        a.queue_input(at(0)),
        Err(Refusal::Past { now: 0, asked: 0 })
    );
    a.run_to(500_000_000);
    assert_eq!(
        a.queue_input(at(100)),
        Err(Refusal::Past {
            now: 500_000_000,
            asked: 100
        })
    );

    // A duplicate: the same instant, port and source.
    let id = a.queue_input(at(SECOND)).expect("the first");
    assert_eq!(
        a.queue_input(at(SECOND)),
        Err(Refusal::Duplicate {
            what: "a queued input of that instant, port and source"
        })
    );
    // Another channel at the same instant is not a duplicate.
    a.queue_input(QueuedInput {
        source: Source(2),
        ..at(SECOND)
    })
    .expect("another channel");
    assert_eq!(a.queued().len(), 2);

    // Withdrawn before its instant, it is gone from the agenda as well as the queue.
    assert!(a.cancel_queued(id), "the first was still queued");
    assert!(!a.cancel_queued(id), "and only once");
    assert_eq!(a.queued().len(), 1);

    // Full: at most MAX_QUEUED_INPUTS of them at once.
    for channel in 0..MAX_QUEUED_INPUTS as u32 {
        let queued = a.queue_input(QueuedInput {
            source: Source(100 + channel),
            ..at(SECOND)
        });
        if queued.is_err() {
            assert_eq!(
                queued,
                Err(Refusal::Full {
                    what: "queued inputs of one activity",
                    limit: MAX_QUEUED_INPUTS
                })
            );
            break;
        }
    }
    assert_eq!(a.queued().len(), MAX_QUEUED_INPUTS, "bounded");
    assert_eq!(
        a.queue_input(QueuedInput {
            source: Source(9_999),
            ..at(2 * SECOND)
        }),
        Err(Refusal::Full {
            what: "queued inputs of one activity",
            limit: MAX_QUEUED_INPUTS
        })
    );
}

#[test]
fn cutting_power_cancels_the_next_edge_and_re_enabling_starts_a_full_interval() {
    let (mut a, power, light) = lamp(SECOND, SECOND, true);
    a.set_input(power, Value::Bool(true)).expect("power on");
    a.run_to(0);
    assert_eq!(a.value(light), Some(Value::Bool(true)), "on from time 0");
    assert_eq!(a.next_due(), Some(SECOND));

    // Cut power 400 ms into the on interval.
    a.run_to(400_000_000);
    a.set_input(power, Value::Bool(false)).expect("power off");
    a.run_to(400_000_000);
    assert_eq!(a.value(light), Some(Value::Bool(false)), "dark at once");
    assert_eq!(a.next_due(), None, "the next edge is cancelled");
    assert_eq!(
        a.generations(),
        Generations {
            live: 0,
            cancelled: 1
        },
        "counted as cancelled, not as a live timer"
    );

    // Restore power at 900 ms: a new on interval, at its full length.
    a.run_to(900_000_000);
    a.set_input(power, Value::Bool(true))
        .expect("power on again");
    a.run_to(900_000_000);
    assert_eq!(a.value(light), Some(Value::Bool(true)));
    assert_eq!(
        a.next_due(),
        Some(1_900_000_000),
        "a whole second from the restoration, not the 600 ms remainder"
    );
    assert_eq!(
        a.generations(),
        Generations {
            live: 1,
            cancelled: 1
        },
        "a fresh generation beside the one that was cancelled"
    );

    // And it keeps blinking from there, on its own deadlines.
    a.run_to(2 * SECOND);
    assert_eq!(a.value(light), Some(Value::Bool(false)));
    assert_eq!(a.next_due(), Some(2_900_000_000));
}

/// Eight lamps of one definition, every one powered at time 0, so their first edges fall on one
/// instant: the simultaneous burst.
fn burst(per_advance: u32) -> Activity {
    let mut a = Activity::new("Hall", 256);
    let form = Arc::new(timed_light(SECOND, SECOND, true));
    for i in 0..8u32 {
        let node = a
            .add(&format!("lamp-{i:02}"), LAMP + i, form.clone())
            .expect("add a lamp");
        let power = a.end(node, "enabled").expect("enabled");
        let port = a.expose(power, "enabled").expect("expose");
        a.set_input(port, Value::Bool(true)).expect("power on");
    }
    // Power them all on under the whole budget, so every variant starts from one state; the
    // budget under test applies to the burst of edges that follows.
    a.run_to(0);
    a.set_budget(Budget {
        per_instant: 1_000,
        per_advance,
    });
    a
}

#[test]
fn a_simultaneous_burst_under_a_small_budget_keeps_the_unrestricted_order() {
    let mut unrestricted = burst(100_000);
    unrestricted.run_to(1_500_000_000);
    assert_eq!(unrestricted.next_due(), Some(2 * SECOND));

    // Two events per advance: the same burst, split across many advances.
    let mut restricted = burst(2);
    let mut advances = 0;
    while restricted.next_due().is_some_and(|t| t <= 1_500_000_000) {
        restricted.run_to(1_500_000_000);
        advances += 1;
        assert!(advances < 64, "a bounded batch always makes progress");
    }
    restricted.run_to(1_500_000_000);

    assert!(advances > 1, "the budget really did split the burst");
    assert_eq!(
        events(&restricted),
        events(&unrestricted),
        "the same sequence, only split differently"
    );
    assert_eq!(restricted.state_hash(), unrestricted.state_hash());
    assert_eq!(restricted.processed(), unrestricted.processed());
}

#[test]
fn a_bounded_master_batch_never_reports_the_clock_past_an_undelivered_event() {
    let to = Stamp::new(1_500_000_000, 0, SOURCE_INPUT);

    let mut unrestricted = Master::new();
    unrestricted.add(Box::new(burst(100_000)));
    let whole = unrestricted.advance_to(to.time);

    let mut bounded = Master::new();
    bounded.add(Box::new(burst(2)));
    let mut delivered = 0u32;
    let mut batches = 0u32;
    loop {
        let done = bounded
            .advance_batched(to, Batch { budget: 3 })
            .expect("a later instant and a budget of more than nothing");
        delivered = delivered.saturating_add(done.delivered);
        batches += 1;
        assert!(batches < 64, "a bounded batch always makes progress");
        if done.backlog == 0 && !done.ended_early {
            assert_eq!(done.reached.time, to.time, "nothing is left to deliver");
            break;
        }
        assert!(
            done.reached.time < to.time,
            "the clock stands at the last delivered event, not the instant asked for"
        );
        assert_eq!(
            bounded.now(),
            done.reached.time,
            "and resumes from the instant actually reached"
        );
    }

    assert!(batches > 1, "the budget really did split the burst");
    assert_eq!(delivered, whole.work, "the same events, batch by batch");
    assert_eq!(bounded.state_hashes(), unrestricted.state_hashes());
    assert_eq!(bounded.next_due(), Some(2 * SECOND));

    // A budget of nothing and an instant already passed are refused, not silently accepted.
    assert_eq!(
        bounded.advance_batched(to, Batch { budget: 0 }),
        Err(Refusal::Full {
            what: "events in one batch",
            limit: 0
        })
    );
    assert_eq!(
        bounded.advance_batched(Stamp::new(0, 0, SOURCE_INPUT), Batch::default()),
        Err(Refusal::Past {
            now: to.time,
            asked: 0
        })
    );
}

#[test]
fn between_deadlines_with_unchanged_inputs_the_lamp_processes_nothing() {
    let (mut a, power, _) = lamp(SECOND, SECOND, true);
    a.set_input(power, Value::Bool(true)).expect("power on");
    a.run_to(0);
    let settled = a.processed();
    a.run_to(SECOND - 1);
    assert_eq!(
        a.processed(),
        settled,
        "not one event between time 0 and the 1 s edge"
    );

    let mut m = Master::new();
    m.add(Box::new(a));
    let before = m.wake_sources();
    let idle = m
        .advance_batched(Stamp::new(SECOND - 1, 0, SOURCE_INPUT), Batch::default())
        .expect("advance");
    assert_eq!(idle.delivered, 0, "an idle interval delivers nothing");
    assert_eq!(idle.backlog, 0);
    assert!(!idle.ended_early);
    assert_eq!(idle.reached.time, SECOND - 1);
    assert_eq!(
        m.wake_sources(),
        before,
        "no input, no deadline, no output change — and a view is not a wake source"
    );

    let edge = m
        .advance_batched(Stamp::new(SECOND, 0, SOURCE_INPUT), Batch::default())
        .expect("advance");
    assert_eq!(edge.delivered, 1, "the deadline itself is one event");
    assert_eq!(m.wake_sources().deadlines, before.deadlines + 1);
    assert_eq!(m.wake_sources().inputs, before.inputs);
    assert_eq!(m.wake_sources().output_changes, before.output_changes);
}

/// Blink "Isolation": 256 powered copies of one definition, 500 ms on and 500 ms off from on at
/// time 0, each with its light output still exposed — an observer subscribed. One copy loses
/// power at 1.25 s and gets it back at 2.1 s; the other 255 keep their own deadlines.
#[test]
fn isolation_one_of_256_copies_loses_power_and_the_rest_keep_blinking() {
    const HALF: Time = 500_000_000;
    const CUT: usize = 37;
    let mut a = Activity::new("Room", 4096);
    let form = Arc::new(timed_light(HALF, HALF, true));
    let mut copies = Vec::new();
    for i in 0..256u32 {
        let node = a
            .add(&format!("lamp-{i:03}"), LAMP + i, form.clone())
            .expect("add a copy");
        let power = a.end(node, "enabled").expect("enabled");
        let light = a.end(node, "light").expect("light");
        let port = a.expose(power, &format!("enabled-{i:03}")).expect("expose");
        a.expose(light, &format!("light-{i:03}"))
            .expect("subscribe");
        a.set_input(port, Value::Bool(true)).expect("power on");
        copies.push((port, light));
    }
    a.run_to(0);
    let lights = |a: &Activity| -> Vec<bool> {
        copies
            .iter()
            .map(|&(_, light)| a.value(light) == Some(Value::Bool(true)))
            .collect()
    };
    // Every copy is on from time 0 and off at 500 ms, on at 1 s.
    assert!(lights(&a).iter().all(|&on| on));
    a.run_to(1_250_000_000);
    assert!(lights(&a).iter().all(|&on| on), "on again since 1 s");
    let live_before = a.generations().live;
    assert_eq!(live_before, 256, "one live timer per copy");

    // Cut power to one copy at 1.25 s: dark at once, and its 1.5 s edge is cancelled.
    a.set_input(copies[CUT].0, Value::Bool(false))
        .expect("power off");
    a.run_to(1_250_000_000);
    let now = lights(&a);
    assert!(!now[CUT], "immediate darkness");
    assert_eq!(now.iter().filter(|&&on| on).count(), 255);
    assert_eq!(
        a.generations(),
        Generations {
            live: 255,
            cancelled: 1
        },
        "no pending edge for the cut copy, counted as cancelled"
    );

    // At 1.5 s the other 255 turn off on their own deadlines; the cut copy has nothing to do.
    a.run_to(1_500_000_000);
    assert!(lights(&a).iter().all(|&on| !on));
    a.run_to(2_000_000_000);
    let now = lights(&a);
    assert!(!now[CUT]);
    assert_eq!(
        now.iter().filter(|&&on| on).count(),
        255,
        "the rest on at 2 s"
    );

    // Restore power at 2.1 s: a new on interval at its full length, so the next off edge is at
    // 2.6 s, while the others turn off at 2.5 s and on at 3 s.
    a.run_to(2_100_000_000);
    a.set_input(copies[CUT].0, Value::Bool(true))
        .expect("power on again");
    a.run_to(2_100_000_000);
    assert!(lights(&a).iter().all(|&on| on));
    assert_eq!(a.generations().live, 256);
    a.run_to(2_500_000_000);
    let now = lights(&a);
    assert!(now[CUT], "still in its own on interval");
    assert_eq!(now.iter().filter(|&&on| on).count(), 1);
    a.run_to(2_600_000_000 - 1);
    assert!(lights(&a)[CUT]);
    a.run_to(2_600_000_000);
    assert!(lights(&a).iter().all(|&on| !on), "its off edge at 2.6 s");
    a.run_to(3_000_000_000);
    let now = lights(&a);
    assert!(!now[CUT]);
    assert_eq!(now.iter().filter(|&&on| on).count(), 255);
    a.run_to(3_100_000_000);
    assert!(
        lights(&a).iter().all(|&on| on),
        "back on 500 ms after 2.6 s"
    );
    assert_eq!(a.generations().cancelled, 1);
}
