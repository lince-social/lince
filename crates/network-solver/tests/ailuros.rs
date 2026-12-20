//! The Ailuros solver contracts that are not a single circuit: the atomic batch update, several
//! active threshold monitors with a two-phase proposal, the cost-driven policy (`detail_budget`)
//! and a live model transition (`detail_transfer`).

use lince_network_solver::{
    Crossing, Element, Error, Group, MAX_MONITORS, Model, Monitor, Threshold,
    equivalent::Output,
    groups,
    policy::budget::{Decision, Pin, Policy, Pressure},
    transition::{
        Carried, DueInput, Fidelity, ModelRef, Outcome, Request, Return, prepare, transfer,
    },
};

const SENSE: u64 = 2;
const TAP: u64 = 3;
const RET: u64 = 0;
/// The RC bench: an ideal source, a series resistor, a capacitor and a second branch.
const SUPPLY: u64 = 0;
const SERIES: u64 = 1;
const STORE: u64 = 2;
const SECOND: u64 = 3;
const SECOND_STORE: u64 = 4;
/// The potentiometer bench, on ids of its own so no reading is confused for another.
const KNOB_SUPPLY: u64 = 10;
const KNOB_UPPER: u64 = 11;
const KNOB_LOWER: u64 = 12;
const KNOB_METER: u64 = 13;

fn element(id: u64, a: u64, b: u64, model: Model) -> Element {
    Element { id, a, b, model }
}
fn r(ohms: f64) -> Model {
    Model::Resistor { ohms }
}
fn capacitor(initial_volts: f64) -> Model {
    Model::Capacitor {
        farads: 1e-6,
        initial_volts,
    }
}
fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected} (tolerance {tolerance})"
    );
}

/// A 5 V step into 1 kΩ and 1 µF: node 2 reaches half supply at τ ln 2.
fn rc() -> Group {
    groups(
        71,
        1,
        &[
            element(SUPPLY, 1, RET, Model::Voltage { volts: 5. }),
            element(SERIES, 1, SENSE, r(1000.)),
            element(STORE, SENSE, RET, capacitor(0.)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0)
}

/// Two independent RC branches off one ideal source, 1 ms and 2 ms. Node 1 is held at 5 V, so
/// neither branch loads the other and node 2 crosses a level before node 3 does.
fn two_branches() -> Group {
    groups(
        71,
        1,
        &[
            element(SUPPLY, 1, RET, Model::Voltage { volts: 5. }),
            element(SERIES, 1, SENSE, r(1000.)),
            element(STORE, SENSE, RET, capacitor(0.)),
            element(SECOND, 1, TAP, r(2000.)),
            element(SECOND_STORE, TAP, RET, capacitor(0.)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0)
}

/// A switch request from the running group to a replacement, with the inputs due at the group's
/// present instant and SENSE as the one boundary output both models must agree on.
fn ask<'a>(g: &Group, replacement: &'a [Element], due: &'a [DueInput], why: &str) -> Request<'a> {
    Request {
        at_ns: g.time_ns(),
        from: ModelRef {
            id: String::from("rc/detailed"),
            revision: g.revision(),
            digest: g.fingerprint(),
        },
        to: ModelRef {
            id: String::from("rc/reduced"),
            revision: g.revision(),
            digest: 0,
        },
        replacement,
        boundary: &[SENSE],
        due,
        tolerance_v: 1e-3,
        reason: why.to_owned(),
    }
}

/// The potentiometer at 50 % on a 10 kΩ track with a 10 kΩ meter, for the batch tests.
fn knob() -> Group {
    groups(
        91,
        1,
        &[
            element(KNOB_SUPPLY, 1, RET, Model::Voltage { volts: 5. }),
            element(KNOB_UPPER, 1, SENSE, r(5000.)),
            element(KNOB_LOWER, SENSE, RET, r(5000.)),
            element(KNOB_METER, SENSE, RET, r(10_000.)),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0)
}

#[test]
fn edit_batch_publishes_one_accepted_result_or_none() {
    let mut g = knob();
    let before = g.get_state();
    let fingerprint = g.fingerprint();
    let revision = g.revision();
    let volts = g.volts(SENSE).unwrap();
    let upper_amps = g.amps(KNOB_UPPER).unwrap();
    let step = [(KNOB_UPPER, r(2500.)), (KNOB_LOWER, r(7500.))];

    // A stale input revision refuses the whole change and names both revisions.
    assert_eq!(
        g.edit_batch(revision + 1, &step),
        Err(Error::StaleRevision {
            expected: revision,
            found: revision + 1,
        })
    );
    // The same element named twice in one batch.
    assert_eq!(
        g.edit_batch(revision, &[(KNOB_UPPER, r(2500.)), (KNOB_UPPER, r(7500.))]),
        Err(Error::DuplicateInBatch(KNOB_UPPER))
    );
    // An invalid second value: no probe may observe half a potentiometer update.
    assert_eq!(
        g.edit_batch(revision, &[(KNOB_UPPER, r(2500.)), (KNOB_LOWER, r(-1.))]),
        Err(Error::BatchRejected {
            element: KNOB_LOWER,
            reason: "invalid value",
        })
    );
    // An id absent from the group, named.
    assert_eq!(
        g.edit_batch(revision, &[(KNOB_UPPER, r(2500.)), (999, r(7500.))]),
        Err(Error::BatchRejected {
            element: 999,
            reason: "no such element in this group",
        })
    );
    // An impossible state transfer between model kinds.
    assert_eq!(
        g.edit_batch(revision, &[(KNOB_LOWER, Model::Voltage { volts: 1. })]),
        Err(Error::BatchRejected {
            element: KNOB_LOWER,
            reason: "impossible state transfer between model kinds",
        })
    );

    // Nothing moved: not one element, not the revision, not the fingerprint, not a reading.
    assert_eq!(g.revision(), revision);
    assert_eq!(g.fingerprint(), fingerprint);
    assert_eq!(g.get_state(), before);
    close(g.volts(SENSE).unwrap(), volts, 0.);
    close(g.amps(KNOB_UPPER).unwrap(), upper_amps, 0.);

    // The accepted batch moves both track resistances at one accepted control time and
    // publishes exactly one revision.
    g.edit_batch(revision, &step).unwrap();
    assert_eq!(g.revision(), revision + 1);
    assert_ne!(g.fingerprint(), fingerprint);
    // 75 % with a 10 kΩ meter: 5 V across 2.5 kΩ and (7.5 kΩ ∥ 10 kΩ).
    let lower = 7500. * 10_000. / 17_500.;
    close(g.volts(SENSE).unwrap(), 5. * lower / (2500. + lower), 1e-3);
}

#[test]
fn several_monitors_commit_once_from_a_common_start() {
    let half = 1e6 * 2_f64.ln();
    let quarter = 1e6 * (4_f64 / 3.).ln();

    // Two thresholds in one proposed interval: the earliest event wins and commits alone.
    let mut g = rc();
    let low = Threshold {
        node: SENSE,
        volts: 1.25,
    };
    let high = Threshold {
        node: SENSE,
        volts: 2.5,
    };
    let first = g.advance_watching(5_000_000, &[low, high]).unwrap();
    assert_eq!(first.crossing, Some(Crossing::Rising));
    assert_eq!(g.last_fired().len(), 1);
    assert_eq!(g.last_fired()[0].monitor, 0);
    close(first.reached_ns as f64, quarter, 2000.);

    // Reversed declaration order gives the same result set at the same instant.
    let mut reversed = rc();
    let also = reversed.advance_watching(5_000_000, &[high, low]).unwrap();
    assert_eq!(also.reached_ns, first.reached_ns);
    assert_eq!(reversed.last_fired().len(), 1);
    assert_eq!(reversed.last_fired()[0].monitor, 1);
    assert_eq!(reversed.last_fired()[0].volts, low.volts);

    // Different nodes, one clearly earlier: node 2 at 1 ms crosses before node 3 at 2 ms.
    let mut pair = two_branches();
    let advance = pair
        .advance_watching(
            9_000_000,
            &[
                Threshold {
                    node: TAP,
                    volts: 2.5,
                },
                high,
            ],
        )
        .unwrap();
    assert_eq!(pair.last_fired().len(), 1);
    assert_eq!(pair.last_fired()[0].node, SENSE);
    close(advance.reached_ns as f64, half, 2000.);

    // A tie yields all of them, ordered by monitor index.
    let mut tied = rc();
    tied.advance_watching(5_000_000, &[high, high]).unwrap();
    let fired = tied.last_fired();
    assert_eq!(fired.len(), 2);
    assert_eq!((fired[0].monitor, fired[1].monitor), (0, 1));
    assert_eq!(fired[0].at_ns, fired[1].at_ns);
    assert_eq!(fired[0].edge, Crossing::Rising);

    // A crossing in the opposite direction is not reported and does not end the run.
    let mut wrong = rc();
    wrong
        .advance_edges(5_000_000, &[Monitor::falling(SENSE, 2.5)])
        .unwrap();
    assert!(wrong.last_fired().is_empty());
    assert_eq!(wrong.time_ns(), 5_000_000);

    // The monitor limit is reported before the run starts, never mid-solve.
    let many: Vec<Threshold> = std::iter::repeat_n(high, MAX_MONITORS + 1).collect();
    let untouched = rc();
    assert_eq!(
        untouched.propose(5_000_000, &many).err(),
        Some(Error::MonitorLimit {
            limit: MAX_MONITORS,
            found: MAX_MONITORS + 1,
        })
    );
    assert_eq!(untouched.time_ns(), 0);
    assert_eq!(
        untouched
            .propose(5_000_000, &many[..MAX_MONITORS])
            .map(|p| p.fired().len())
            .unwrap(),
        MAX_MONITORS
    );
}

#[test]
fn an_interrupted_proposal_leaves_the_group_unchanged() {
    let mut g = rc();
    let before = g.get_state();
    let high = Threshold {
        node: SENSE,
        volts: 2.5,
    };

    // The caller rejects the proposal: the candidate state is dropped with it.
    let rejected = g.propose(5_000_000, &[high]).unwrap();
    assert_eq!(rejected.fired().len(), 1);
    assert!(rejected.reached_ns() > 0);
    assert_eq!(rejected.revision(), g.revision());
    assert_eq!(rejected.fingerprint(), g.fingerprint());
    drop(rejected);
    assert_eq!(g.get_state(), before);
    assert_eq!(g.time_ns(), 0);
    assert!(g.last_fired().is_empty());

    // A proposal located against a revision the group has left is refused on commit.
    let outdated = g.propose(5_000_000, &[high]).unwrap();
    let revision = g.revision();
    g.edit(revision, SERIES, r(2000.)).unwrap();
    assert_eq!(
        g.commit(outdated),
        Err(Error::StaleRevision {
            expected: revision + 1,
            found: revision,
        })
    );
    assert_eq!(g.time_ns(), 0);

    // Located privately, then published once.
    let accepted = g.propose(5_000_000, &[high]).unwrap();
    let reached = accepted.reached_ns();
    let advance = g.commit(accepted).unwrap();
    assert_eq!(advance.crossing, Some(Crossing::Rising));
    assert_eq!(g.time_ns(), reached);
    // A fired monitor is consumed: the owner re-arms it before the next proposal.
    assert_eq!(g.last_fired().len(), 1);
    close(reached as f64, 2e6 * 2_f64.ln(), 4000.);
}

#[test]
fn detail_budget() {
    // Start in detail with automatic selection enabled and the prepared thresholds.
    let mut p = Policy::prepared(0);
    assert_eq!(p.enter_reduced_percent, 85);
    assert_eq!(p.return_detail_percent, 55);
    assert_eq!(p.min_residence_ns, 5_000_000);
    assert_eq!(p.level(), Fidelity::Detailed);

    // 84 % is below the inclusive entry threshold and opens no window at all.
    assert_eq!(p.observe(0, 84), Decision::Hold);
    assert_eq!(p.observe(1_000_000, 84), Decision::Hold);
    // 85 % is inclusive: the pressure window opens, then the dwell holds the switch back.
    assert_eq!(p.observe(2_000_000, 85), Decision::Hold);
    assert_eq!(
        p.observe(3_000_000, 85),
        Decision::Defer { reason: "dwell" }
    );
    // One nanosecond before expiry, and at expiry.
    assert_eq!(
        p.observe(4_999_999, 85),
        Decision::Defer { reason: "dwell" }
    );
    assert_eq!(p.observe(5_000_000, 85), Decision::Reduce);
    assert_eq!(p.level(), Fidelity::Reduced);
    assert_eq!(p.since_ns(), 5_000_000);
    assert_eq!(p.cost_switches(), 1);

    // 56 % is above the inclusive return threshold; 55 % is inclusive and waits for the dwell.
    assert_eq!(p.observe(6_000_000, 56), Decision::Hold);
    assert_eq!(p.observe(7_000_000, 55), Decision::Hold);
    assert_eq!(
        p.observe(8_000_000, 55),
        Decision::Defer { reason: "dwell" }
    );
    assert_eq!(
        p.observe(9_999_999, 55),
        Decision::Defer { reason: "dwell" }
    );
    assert_eq!(p.observe(10_000_000, 55), Decision::Detail);
    assert_eq!(p.level(), Fidelity::Detailed);
    assert_eq!(p.cost_switches(), 2);

    // The Record's own sequence: 90 % reduces after the dwell, 70 % keeps it there, 45 %
    // defers before the next dwell expires and returns to detail once it does.
    let mut run = Policy::prepared(0);
    assert_eq!(run.observe(0, 90), Decision::Hold);
    assert_eq!(
        run.observe(1_000_000, 90),
        Decision::Defer { reason: "dwell" }
    );
    assert_eq!(run.observe(5_000_000, 90), Decision::Reduce);
    assert_eq!(run.observe(6_000_000, 70), Decision::Hold);
    assert_eq!(run.observe(7_000_000, 45), Decision::Hold);
    assert_eq!(
        run.observe(8_000_000, 45),
        Decision::Defer { reason: "dwell" }
    );
    assert_eq!(run.observe(10_000_000, 45), Decision::Detail);

    // A request for internal solver steps while reduced requires immediate detail.
    let mut probed = Policy::prepared(0);
    for at in [0, 1_000_000, 5_000_000] {
        probed.observe(at, 90);
    }
    assert_eq!(probed.level(), Fidelity::Reduced);
    assert_eq!(probed.require(Output::InternalNode), Decision::Detail);
    assert_eq!(probed.level(), Fidelity::Detailed);
    assert!(probed.required().contains(&Output::InternalNode));
    // While that output is required, pressure cannot lower the accuracy again.
    for at in [6_000_000, 7_000_000, 11_000_000] {
        assert_ne!(probed.observe(at, 95), Decision::Reduce);
    }
    assert_eq!(probed.level(), Fidelity::Detailed);
    probed.release(Output::InternalNode);
    assert!(probed.required().is_empty());

    // Never silently lower the accuracy of a pinned study: a conflict is deferred as "pinned"
    // and the caller must offer to change the pin or cancel the request.
    let mut pinned = Policy::prepared(0);
    pinned.pin = Pin::Reduced;
    assert_eq!(
        pinned.require(Output::InternalNode),
        Decision::Defer { reason: "pinned" }
    );
    assert_eq!(pinned.level(), Fidelity::Detailed);
    let mut held = Policy::prepared(0);
    held.pin = Pin::Detail;
    assert_eq!(held.observe(0, 95), Decision::Hold);
    for at in [1_000_000, 5_000_000, 6_000_000] {
        assert_eq!(held.observe(at, 95), Decision::Defer { reason: "pinned" });
    }
    assert_eq!(held.cost_switches(), 0);
    assert_eq!(held.level(), Fidelity::Detailed);

    // A lost validity condition takes effect immediately.
    let mut lost = Policy::prepared(0);
    for at in [0, 1_000_000, 5_000_000] {
        lost.observe(at, 90);
    }
    assert_eq!(lost.level(), Fidelity::Reduced);
    assert_eq!(
        lost.invalidate("the load left the characterized range"),
        Decision::Detail
    );
    assert_eq!(lost.level(), Fidelity::Detailed);
    assert_eq!(
        lost.invalid(),
        Some("the load left the characterized range")
    );
    lost.revalidate();
    assert_eq!(lost.invalid(), None);

    // Minimum residence alone does not establish sustained pressure: a single spike shorter
    // than the configured duration causes zero cost-driven switches.
    let pressure = Pressure {
        source: String::from("synthetic spike on the simulation clock"),
        sample_interval_ns: 1_000_000,
        required_above_ns: 2_000_000,
        required_below_ns: 2_000_000,
    };
    assert_eq!(pressure.required_above_ns, 2_000_000);
    let mut spike = Policy::new(0, 85, 55, 5_000_000, pressure).unwrap();
    for (at, percent) in [
        (20_000_000, 50),
        (21_000_000, 90),
        (22_000_000, 90),
        (23_000_000, 40),
    ] {
        assert_eq!(
            spike.observe(at, percent),
            Decision::Hold,
            "{at} ns at {percent} %"
        );
    }
    assert_eq!(spike.cost_switches(), 0);
    assert_eq!(spike.level(), Fidelity::Detailed);

    // An unaffordable transition peak is denied.
    let fits = Policy::prepared(0);
    assert_eq!(fits.admit(1024, 4096), Ok(()));
    assert_eq!(
        fits.admit(8192, 4096),
        Err(Error::PeakUnaffordable {
            needed: 8192,
            available: 4096,
        })
    );
}

#[test]
fn detail_transfer() {
    let reduced = [
        element(SUPPLY, 1, RET, Model::Voltage { volts: 5. }),
        element(SERIES, 1, SENSE, r(2000.)),
        element(STORE, SENSE, RET, capacitor(0.)),
    ];
    let unmapped = [
        element(SUPPLY, 1, RET, Model::Voltage { volts: 5. }),
        element(SERIES, 1, SENSE, r(2000.)),
        element(7, SENSE, RET, capacitor(0.)),
    ];
    let mut g = rc();
    g.advance_to(1_000_000).unwrap();
    let at = g.time_ns();
    let held = g.volts(SENSE).unwrap();
    close(held, 5. * (1. - (-1_f64).exp()), 5e-4);

    // A result due after the accepted instant is late: the previous owner keeps the group.
    static LATE: [DueInput; 1] = [DueInput {
        at_ns: 1_000_001,
        channel: 0,
        element: SUPPLY,
        model: Model::Voltage { volts: 0. },
    }];
    let late = prepare(&g, ask(&g, &reduced, &LATE, "a late result")).unwrap();
    assert!(matches!(
        transfer(&mut g, late).unwrap(),
        Outcome::KeptPrevious { .. }
    ));
    close(g.volts(SENSE).unwrap(), held, 0.);
    assert_eq!(g.time_ns(), at);

    // A cancelled switch leaves the last valid owner in place.
    let cancelled = prepare(&g, ask(&g, &reduced, &[], "cancelled")).unwrap();
    assert!(matches!(cancelled.cancel(), Outcome::KeptPrevious { .. }));
    close(g.volts(SENSE).unwrap(), held, 0.);

    // A stale `from` digest is refused before anything is built.
    let mut stale = ask(&g, &reduced, &[], "stale");
    stale.from.digest ^= 1;
    assert_eq!(prepare(&g, stale).err(), Some(Error::Stale));

    // No reverse map for the stored charge: the boundary check refuses the candidate and
    // reports what would have been lost.
    let orphan = prepare(&g, ask(&g, &unmapped, &[], "a missing reverse map")).unwrap();
    assert!(!orphan.lost().is_empty());
    assert!(
        orphan
            .carried()
            .iter()
            .any(|c| matches!(c, Carried::Reinitialized(_)))
    );
    assert!(matches!(
        transfer(&mut g, orphan).unwrap(),
        Outcome::KeptPrevious { .. }
    ));
    close(g.volts(SENSE).unwrap(), held, 0.);

    // A due input the group refuses leaves the previous owner valid and unchanged.
    static BAD: [DueInput; 1] = [DueInput {
        at_ns: 1_000_000,
        channel: 0,
        element: SERIES,
        model: Model::Resistor { ohms: -1. },
    }];
    let refused = prepare(&g, ask(&g, &reduced, &BAD, "an invalid input")).unwrap();
    assert!(matches!(
        transfer(&mut g, refused).unwrap(),
        Outcome::KeptPrevious { .. }
    ));
    close(g.volts(SENSE).unwrap(), held, 0.);

    // The accepted switch: simultaneous inputs settle in channel order as one batch, the
    // capacitor voltage carries exactly, ownership moves once and the reverse map is recorded.
    static SIMULTANEOUS: [DueInput; 2] = [
        DueInput {
            at_ns: 1_000_000,
            channel: 1,
            element: SERIES,
            model: Model::Resistor { ohms: 1500. },
        },
        DueInput {
            at_ns: 1_000_000,
            channel: 0,
            element: SUPPLY,
            model: Model::Voltage { volts: 4. },
        },
    ];
    let candidate = prepare(&g, ask(&g, &reduced, &SIMULTANEOUS, "simulation detail")).unwrap();
    assert!(candidate.peak_bytes() > 0);
    assert!(candidate.carried().contains(&Carried::Phase { ns: at }));
    assert!(candidate.carried().contains(&Carried::Charge {
        element: STORE,
        volts: held,
    }));
    let Outcome::Transferred(switch) = transfer(&mut g, candidate).unwrap() else {
        panic!("the prepared switch was refused");
    };
    assert_eq!(switch.at_ns, at);
    assert_eq!(switch.from.id, "rc/detailed");
    assert_eq!(switch.to.id, "rc/reduced");
    assert_eq!(switch.reason, "simulation detail");
    close(g.volts(SENSE).unwrap(), held, 1e-9);
    assert_eq!(g.time_ns(), at);
    assert_eq!(g.fingerprint(), switch.to.digest);

    // Reject a checkpoint whose model digest differs.
    assert!(!switch.reject_stale(switch.to.digest));
    assert!(switch.reject_stale(switch.from.digest));
    let map = switch.reverse().expect("a reverse map was recorded");
    assert_eq!(map.at_ns, at);
    assert!(map.reject_stale(switch.to.digest));

    // On return the reverse map serves its own instant only; a later instant replays instead.
    assert!(matches!(switch.back(at), Return::Mapped(_)));
    let Return::Replay { from_ns } = switch.back(at + 1_000_000) else {
        panic!("a later return must not resume an old capacitor voltage");
    };
    assert_eq!(from_ns, at);

    // The replacement owns the group from here: it keeps integrating with the carried charge.
    g.advance_to(3_000_000).unwrap();
    assert!(g.volts(SENSE).unwrap() > held);
}

#[test]
fn coupled_replay_keeps_both_pulse_edges_and_the_energy_balance() {
    // A separate ideal load drawing a constant 2 A over a 0.20 Ω supply and return loop.
    let bus = groups(
        17,
        1,
        &[
            element(SUPPLY, 1, RET, Model::Voltage { volts: 5. }),
            element(SERIES, 1, SENSE, r(0.20)),
            element(SECOND, SENSE, RET, Model::Current { amps: 2. }),
        ],
        &[RET],
    )
    .unwrap()
    .remove(0);
    close(bus.volts(SENSE).unwrap(), 4.6, 1e-6);
    // Over one second: 10 J supplied, 9.2 J delivered and 0.8 J dissipated in the loop, with a
    // residual within 0.001 J.
    let seconds = 1.;
    let supplied = -bus.watts(SUPPLY).unwrap() * seconds;
    let delivered = bus.watts(SECOND).unwrap() * seconds;
    let dissipated = bus.watts(SERIES).unwrap() * seconds;
    close(supplied, 10., 1e-3);
    close(delivered, 9.2, 1e-3);
    close(dissipated, 0.8, 1e-3);
    close(supplied - delivered - dissipated, 0., 1e-3);

    // A 25 ns timebase carrying a short pulse: edges at 100 ns and 150 ns. The next mechanical
    // update does not look until 200 ns, by which time the drive level is back where it started,
    // so both stamps have to come from the event record and not from the level.
    let pulse = || {
        groups(
            17,
            1,
            &[
                element(SUPPLY, 1, RET, Model::Voltage { volts: 0. }),
                element(SERIES, 1, SENSE, r(1000.)),
                element(
                    STORE,
                    SENSE,
                    RET,
                    Model::Capacitor {
                        farads: 1e-9,
                        initial_volts: 0.,
                    },
                ),
            ],
            &[RET],
        )
        .unwrap()
        .remove(0)
    };
    let inputs = [(100_u64, 5.), (150_u64, 0.)];
    let run = |g: &mut Group, from_ns: u64, to_ns: u64| -> Vec<(u64, &'static str)> {
        let mut events = Vec::new();
        let mut armed = true;
        let mut tick = from_ns;
        while tick < to_ns {
            tick += 25;
            // Reach the tick, stopping early at the armed crossing. Each proposal is located
            // privately against one starting state and published exactly once.
            while g.time_ns() < tick {
                if !armed {
                    g.advance_to(tick).unwrap();
                    break;
                }
                let proposal = g
                    .propose(
                        tick,
                        &[Threshold {
                            node: SENSE,
                            volts: 0.1,
                        }],
                    )
                    .unwrap();
                let fired = proposal.fired().first().copied();
                g.commit(proposal).unwrap();
                if let Some(fired) = fired {
                    events.push((fired.at_ns, "crossing"));
                    armed = false;
                }
            }
            if let Some(&(_, volts)) = inputs.iter().find(|&&(when, _)| when == tick) {
                let revision = g.revision();
                g.edit_batch(revision, &[(SUPPLY, Model::Voltage { volts })])
                    .unwrap();
                events.push((tick, if volts > 0. { "rise" } else { "fall" }));
            }
        }
        events
    };

    let mut g = pulse();
    assert!(run(&mut g, 0, 75).is_empty(), "no event before 75 ns");
    let checkpoint = g.get_state();
    let first = run(&mut g, 75, 200);
    let after = g.get_state();
    assert_eq!(g.time_ns(), 200);
    // Both edges of the short pulse are stamped, with the crossing between them.
    let kinds: Vec<&str> = first.iter().map(|&(_, kind)| kind).collect();
    assert_eq!(kinds, ["rise", "crossing", "fall"]);
    assert_eq!(first[0].0, 100);
    assert_eq!(first[2].0, 150);
    assert!((100..150).contains(&first[1].0), "{:?}", first[1]);
    // The next mechanical update at 200 ns sees the original drive level.
    assert!(
        g.elements()
            .iter()
            .any(|e| e.id == SUPPLY && e.model == (Model::Voltage { volts: 0. })),
        "the drive returned to its original level"
    );

    // Replay from the checkpoint recovers both stamps and the same state.
    g.set_state(&checkpoint).unwrap();
    assert_eq!(g.time_ns(), 75);
    let replayed = run(&mut g, 75, 200);
    assert_eq!(
        replayed, first,
        "the stamps must survive a checkpoint replay"
    );
    assert_eq!(g.get_state(), after);
}

/// Where a caller chooses to end its requests never moves the solver's steps: one request, frames
/// of 1 ms, frames of an awkward 16 666 667 ns and frames of 7 ns past a millisecond all reach
/// the same checkpoint, bit for bit, and a reading taken at a frame's end is the one a single
/// request to that instant gives.
#[test]
fn request_boundaries_never_move_the_solver_steps() {
    const END: u64 = 40_000_000;
    let mut single = rc();
    single.advance_to(END).unwrap();
    for frame in [1_000_000_u64, 16_666_667, 1_000_007] {
        let mut framed = rc();
        let mut steps = 0;
        while framed.time_ns() < END {
            let to = (framed.time_ns() + frame).min(END);
            steps += framed.advance_to(to).unwrap().steps;
            // The same instant asked for in one request reads the same value.
            let mut direct = rc();
            direct.advance_to(to).unwrap();
            assert_eq!(
                framed.volts(SENSE).unwrap().to_bits(),
                direct.volts(SENSE).unwrap().to_bits(),
                "{frame} ns frames at {to} ns"
            );
        }
        assert_eq!(framed.get_state(), single.get_state(), "{frame} ns frames");
        assert_eq!(framed.fingerprint(), single.fingerprint());
        assert!(steps > 0);
    }
    // The answer itself is the RC charge, 5·(1 − exp(−t/τ)) with τ = 1 ms.
    close(
        single.volts(SENSE).unwrap(),
        5. * (1. - (-40_f64).exp()),
        1e-6,
    );

    // A crossing is located on the solver's own steps, so it is the same nanosecond whether it
    // is asked for in one proposal or found by frames of any size.
    let watch = [Monitor::rising(SENSE, 2.5)];
    let mut whole = rc();
    let at = whole.advance_edges(END, &watch).unwrap().reached_ns;
    close(at as f64, 693_147.18, 1_000.);
    for frame in [1_000_u64, 33_333, 250_007] {
        let mut framed = rc();
        let found = loop {
            let to = framed.time_ns() + frame;
            let advance = framed.advance_edges(to, &watch).unwrap();
            if advance.crossing.is_some() {
                break advance.reached_ns;
            }
        };
        assert_eq!(found, at, "{frame} ns frames");
        assert_eq!(framed.get_state(), whole.get_state());
    }

    // An input change is a real breakpoint: edited at a frame's end, the step restarts there.
    let mut edited = rc();
    edited.advance_to(500_000).unwrap();
    edited
        .edit(edited.revision(), SUPPLY, Model::Voltage { volts: 0. })
        .unwrap();
    let held = edited.volts(SENSE).unwrap();
    edited.advance_to(600_000).unwrap();
    assert!(
        edited.volts(SENSE).unwrap() < held,
        "discharging after the edit"
    );
}

#[test]
fn joule_law_supplies_the_only_return_path_during_projection_and_restore() {
    use lince_network_solver::{
        Element, Group, Model, coupled::{Coupling, Law, group},
    };
    let parts = [
        Element { id: 1, a: 0, b: 1, model: Model::Current { amps: 2. } },
        Element { id: 2, a: 2, b: 0, model: Model::Capacitor { farads: 10., initial_volts: 0. } },
    ];
    let link = Coupling { driver: 1, receiver: 2, law: Law::Joule { ohms: 0.2, alpha: 0.0039 } };
    let mut live = group(10, 1, &parts, 0, &[link]).unwrap();
    assert!((live.volts(1).unwrap() - 0.4).abs() < 1e-10);
    live.advance_to(350_000_000).unwrap();
    let mut restored = Group::from_state(&live.get_state()).unwrap();
    live.advance_to(1_000_000_000).unwrap();
    restored.advance_to(1_000_000_000).unwrap();
    assert_eq!(live.get_state(), restored.get_state());
    assert!(restored.volts(2).unwrap() > 0.08);
    let before = restored.get_state();
    assert!(restored.remove(restored.revision(), 2).is_err());
    assert_eq!(restored.get_state(), before);
}
