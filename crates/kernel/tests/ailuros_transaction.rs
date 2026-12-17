//! Ailuros · a model switch as a communication-point transaction (Fidelity order 3, "Switching a
//! running object"; Blink `detail_transfer`).
//!
//! What it proves:
//!
//! - Due inputs settle in **one deterministic order** at an accepted time, before the swap, and
//!   an event exactly at the switch is delivered **once** — not zero times, not twice.
//! - Ownership transfers once; the previous owner is paused, so the jobs and timers it had
//!   pending are retired, and a **late result** from it is refused by generation.
//! - A cancellation **keeps the last valid owner** when there is one, and **pauses the affected
//!   group** when there is not. The outcome is an enum, not a flag.
//! - The state map crosses the switch byte for byte: the kernel carries it and never reads it.

use std::sync::Arc;

use lince_kernel::master::{Handover, Input, StateMap};
use lince_kernel::{Activity, Master, Mode, Refusal, SECOND, Stamp, Value, devices};

/// A domain that can be seen to receive an event exactly once: a Counter with its input and its
/// total exposed. Port 0 is `count`, port 1 is `value`.
fn counter(name: &str) -> Activity {
    let mut a = Activity::new(name, 16);
    let node = a
        .add("counter", 1, Arc::new(devices::counter().expect("counter")))
        .expect("add");
    let count = a.end(node, "count").expect("count");
    let value = a.end(node, "value").expect("value");
    a.expose(count, "count").expect("expose count");
    a.expose(value, "value").expect("expose value");
    a
}

/// The two owners of one lamp's electrical work, standing at 1 s: the detailed circuit that holds
/// it now and the timed light that is to take it over.
fn group() -> (Master, u32, u32) {
    let mut m = Master::new();
    let detailed = m.add(Box::new(counter("detailed circuit")));
    let timed = m.add(Box::new(counter("timed light")));
    // The accepted time is where the clock stands: an input settled there is settled at it.
    m.advance_to(SECOND);
    (m, detailed, timed)
}

fn total(m: &Master, domain: u32) -> Option<Value> {
    m.domain(domain).and_then(|d| d.output(1))
}

#[test]
fn an_event_exactly_at_the_switch_is_delivered_once() {
    let (mut m, detailed, timed) = group();
    let at = Stamp::new(SECOND, 0, 0);
    let mut switch = m
        .begin_handover(vec![detailed, timed], Some(detailed))
        .expect("a group of the master's own domains");
    switch
        .stage(Input {
            domain: timed,
            port: 0,
            value: Value::Int(1),
        })
        .expect("an event due exactly at the switch");

    let outcome = switch.handover(at, timed, Some(StateMap(b"schmitt-rc-phase/1".to_vec())));

    assert_eq!(
        outcome,
        Handover::Transferred {
            at,
            generation: 1
        }
    );
    assert_eq!(switch.owner(), Some(timed), "ownership moved, once");
    assert_eq!(switch.settled(), 1, "the event at the switch, delivered once");
    assert!(
        switch.staged().is_empty(),
        "and never staged, or delivered, a second time"
    );
    drop(switch);

    assert_eq!(total(&m, timed), Some(Value::Int(1)), "once, not twice");
    assert_eq!(total(&m, detailed), Some(Value::Int(0)), "and not to both");
    assert_eq!(
        m.mode(detailed),
        Some(Mode::Paused),
        "the old owner's jobs and timers are retired"
    );
    assert_eq!(m.mode(timed), Some(Mode::Running));
}

#[test]
fn a_late_result_from_the_retired_owner_is_rejected_by_generation() {
    let (mut m, detailed, timed) = group();
    let mut switch = m
        .begin_handover(vec![detailed, timed], Some(detailed))
        .expect("group");
    let result = Input {
        domain: timed,
        port: 0,
        value: Value::Int(1),
    };
    switch.handover(Stamp::new(SECOND, 0, 0), timed, None);
    assert_eq!(switch.generation(), 1);

    // The model the switch replaced finishes its work and offers the answer anyway.
    assert_eq!(
        switch.offer(detailed, 1, result),
        Err(Refusal::Retired {
            owner: detailed,
            generation: 1
        })
    );
    // So does a result of the current owner's own retired generation.
    assert_eq!(
        switch.offer(timed, 0, result),
        Err(Refusal::Retired {
            owner: timed,
            generation: 0
        })
    );
    assert_eq!(switch.rejected(), 2, "both counted as late");

    // The current owner at the current generation is taken.
    switch.offer(timed, 1, result).expect("the owner's own result");
    assert_eq!(switch.rejected(), 2);
    drop(switch);

    // An offered result is an input: it reaches the domain at the next communication point.
    m.advance_to(SECOND);
    assert_eq!(
        total(&m, timed),
        Some(Value::Int(1)),
        "one accepted result, no late ones"
    );
}

#[test]
fn a_cancelled_switch_keeps_the_previous_owner_or_pauses_the_group() {
    let (mut m, detailed, timed) = group();

    // With a last valid owner: it stays, running, and nothing was settled.
    let mut switch = m
        .begin_handover(vec![detailed, timed], Some(detailed))
        .expect("group");
    switch
        .stage(Input {
            domain: timed,
            port: 0,
            value: Value::Int(1),
        })
        .expect("staged");
    let cancelled = switch.cancel();
    assert!(
        matches!(cancelled, Handover::KeptPrevious { .. }),
        "{cancelled:?}"
    );
    assert_eq!(switch.owner(), Some(detailed));
    assert_eq!(switch.generation(), 0, "nothing was transferred");
    assert!(switch.staged().is_empty(), "the staged inputs are dropped");
    drop(switch);
    assert_eq!(m.mode(detailed), Some(Mode::Running));
    assert_eq!(total(&m, timed), Some(Value::Int(0)), "nothing settled");

    // A refused target and an instant already settled keep the previous owner too.
    let mut switch = m
        .begin_handover(vec![detailed, timed], Some(detailed))
        .expect("group");
    let outside = switch.handover(Stamp::new(SECOND, 0, 0), 99, None);
    assert!(matches!(outside, Handover::KeptPrevious { .. }), "{outside:?}");
    let past = switch.handover(Stamp::new(0, 0, 0), timed, None);
    assert_eq!(
        past,
        Handover::KeptPrevious {
            reason: Refusal::Past {
                now: SECOND,
                asked: 0
            }
        }
    );
    assert_eq!(switch.owner(), Some(detailed));
    drop(switch);

    // With no valid owner left, the whole affected group pauses instead.
    let mut switch = m.begin_handover(vec![detailed, timed], None).expect("group");
    let paused = switch.cancel();
    assert!(matches!(paused, Handover::Paused { .. }), "{paused:?}");
    drop(switch);
    assert_eq!(m.mode(detailed), Some(Mode::Paused));
    assert_eq!(m.mode(timed), Some(Mode::Paused));
    assert_eq!(m.next_due(), None, "a paused group is not due");
}

#[test]
fn due_inputs_settle_in_one_order_whichever_order_they_were_staged_in() {
    let mut hashes = Vec::new();
    for reversed in [false, true] {
        let mut m = Master::new();
        let detailed = m.add(Box::new(counter("detailed circuit")));
        let timed = m.add(Box::new(counter("timed light")));
        let third = m.add(Box::new(counter("hall sensor")));
        m.advance_to(SECOND);
        let mut switch = m
            .begin_handover(vec![detailed, timed, third], Some(detailed))
            .expect("group");
        let mut order = [detailed, timed, third];
        if reversed {
            order.reverse();
        }
        for domain in order {
            switch
                .stage(Input {
                    domain,
                    port: 0,
                    value: Value::Int(1),
                })
                .expect("staged");
        }
        assert_eq!(
            switch.staged().iter().map(|i| i.domain).collect::<Vec<_>>(),
            order.to_vec(),
            "staging keeps the caller's order; the switch is what settles in one order"
        );
        let outcome = switch.handover(Stamp::new(SECOND, 0, 0), timed, None);
        assert!(matches!(outcome, Handover::Transferred { .. }), "{outcome:?}");
        assert_eq!(switch.settled(), 3, "each due input once");
        drop(switch);
        hashes.push(m.state_hashes());
    }
    assert_eq!(hashes[0], hashes[1], "one order, whichever way they came");
}

#[test]
fn the_state_map_crosses_the_switch_and_the_kernel_never_reads_it() {
    let (mut m, detailed, timed) = group();
    let mut switch = m
        .begin_handover(vec![detailed, timed], Some(detailed))
        .expect("group");
    assert_eq!(switch.state(), None, "no map before the first switch");

    // Opaque bytes: the kernel has no schema for them and never looks.
    let map = StateMap(vec![0x00, 0xff, b'p', b'h', b'a', b's', b'e', 0x7f]);
    switch.handover(Stamp::new(SECOND, 0, 0), timed, Some(map.clone()));
    assert_eq!(switch.state(), Some(&map), "byte for byte");

    // Switching back with no map carries none: an unmapped return is not a silent reuse.
    let back = switch.handover(Stamp::new(2 * SECOND, 0, 0), detailed, None);
    assert_eq!(
        back,
        Handover::Transferred {
            at: Stamp::new(2 * SECOND, 0, 0),
            generation: 2
        }
    );
    assert_eq!(switch.state(), None, "the previous map is not reused");
    assert_eq!(switch.owner(), Some(detailed));
    drop(switch);

    assert_eq!(m.mode(detailed), Some(Mode::Running), "the owner runs");
    assert_eq!(m.mode(timed), Some(Mode::Paused), "the previous one does not");
}
