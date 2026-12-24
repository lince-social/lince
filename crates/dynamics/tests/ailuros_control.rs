//! `motion_expiry` (Ailuros 18 "Controlled motion and stopping",
//! `institute/trails/final/ailuros/18-control.lingua`, "A deterministic controller check").
//!
//! The Record's own numbers, quoted:
//!
//! > Use an exact virtual clock. Give one command a lease from 0 up to but excluding **100 ms**.
//! > With a **10 ms** control period and no renewal, the first update at **100 ms** must enter
//! > the stopping state. Reconnecting at **110 ms** cannot restart it. Verify the state
//! > transition separately from the time taken to reach rest. These are software test inputs.
//!
//! > Use the ideal **50 mm** wheel radius and **200 mm** track from 08. Positive wheel speed
//! > rolls forward. Positive yaw turns left. At the axle midpoint, forward speed is the mean of
//! > the two wheel surface speeds. For surface speeds in mm/s and track width in mm, yaw rate in
//! > rad/s is `(right speed − left speed) / track width`.
//! >
//! > | Virtual request | Left wheel | Right wheel | Expected after 1 s of ideal steady motion |
//! > | 100 mm/s straight | 2 rad/s | 2 rad/s | 100 mm forward, no turn |
//! > | 1 rad/s left in place | −2 rad/s | 2 rad/s | Fixed midpoint, 1 rad left |
//!
//! > Test `motion_expiry` with the command sequence below. … Inject a delayed command and
//! > exchange a pod. **No persisted or simulated request may reach a physical output.**

use lince_av::feed::observation::{Capture, Observation, Origin, Reading, SensorRef, Validity};
use lince_dynamics::controller::{
    Command, Controller, Destination, Limits, REQUEST_AGE_LIMIT_NS, Refusal, Request, Source,
    State, StopReason,
};
use lince_dynamics::jointed::study::{Input, Prediction, RollingBase, Sample};

const MS: u64 = 1_000_000;
/// The control period of the Record's sequence.
const PERIOD_NS: u64 = 10 * MS;
/// The lease: from 0 up to but excluding 100 ms.
const LEASE_NS: u64 = 100 * MS;
/// The reconnection.
const RECONNECT_NS: u64 = 110 * MS;
/// The configuration the controller is activated for.
const PODS: &str = "two drive pods, 50 mm wheels, 200 mm track";

/// A fresh encoder observation, 5 ms old with a 1 ms bound: well inside the 100 ms limit, so the
/// stop at 100 ms can only be the expiry and never a loss of sensing.
fn encoder(now_ns: u64, sequence: u64) -> Observation<Reading> {
    Observation {
        sensor: SensorRef::occurrence("Base ▸ Left pod ▸ Encoder").with_unit("pod-a"),
        installation: "base/session-1".into(),
        calibration: "revision 4".into(),
        sequence,
        captured: Capture::local(now_ns.saturating_sub(5 * MS), MS),
        validity: Validity::spanning(now_ns.saturating_sub(6 * MS), 200 * MS),
        origin: Origin::Live,
        value: Reading::Inertial([0.0, 0.0, 0.0, 0.0, 0.0, 2.0]),
    }
}

/// A controller activated locally for the pod pair, at rest.
fn activated() -> Controller {
    let mut controller = Controller::new(PODS, Limits::default());
    controller.set_period_ns(PERIOD_NS);
    assert!(
        controller.activate(0, 10_000 * MS, PODS),
        "an explicit local activation for this configuration and window"
    );
    assert_eq!(controller.state(), State::Idle);
    controller
}

/// 18 `motion_expiry`: the first update at 100 ms enters the stopping state, and reconnecting at
/// 110 ms cannot restart it. The state transition is checked separately from the time taken to
/// reach rest.
#[test]
fn an_expired_lease_stops_at_a_hundred_milliseconds_and_reconnecting_does_not_restart_it() {
    let mut controller = activated();
    let mut commands: Vec<Command> = Vec::new();

    // One command, leased from 0 up to but excluding 100 ms.
    commands.push(controller.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 2.0, 0, LEASE_NS)),
    ));
    assert_eq!(controller.state(), State::Following { since_ns: 0 });

    // No renewal, a 10 ms period: every update up to 90 ms is still following.
    for step in 1..10u64 {
        let at_ns = step * PERIOD_NS;
        commands.push(controller.update(at_ns, Some(encoder(at_ns, step + 1)), None));
        assert!(
            controller.state().following(),
            "still following at {at_ns} ns"
        );
    }

    // The first update at 100 ms enters the stopping state.
    commands.push(controller.update(LEASE_NS, Some(encoder(LEASE_NS, 11)), None));
    assert_eq!(
        controller.state(),
        State::Stopping {
            since_ns: LEASE_NS
        },
        "stopping at 100 ms"
    );
    assert_eq!(
        controller.stops().last().map(|s| s.reason),
        Some(StopReason::Expiry),
        "the reason is the expiry, not a lost sample"
    );

    // Reconnecting at 110 ms cannot restart it.
    commands.push(controller.update(
        RECONNECT_NS,
        Some(encoder(RECONNECT_NS, 12)),
        Some(Request::now(0, 2.0, RECONNECT_NS, 300 * MS)),
    ));
    assert!(
        !controller.state().following(),
        "a reconnection is not a fresh local activation"
    );
    assert_eq!(controller.last_refusal(), Some(Refusal::NotActivated));

    // The time taken to reach rest is a separate question: the value walks down under
    // `max_accel` (20 rad/s² over a 10 ms period is 0.2 rad/s a step) and only then is it
    // stopped.
    let mut at_ns = RECONNECT_NS;
    while controller.state() != State::Stopped && at_ns < 2_000 * MS {
        at_ns += PERIOD_NS;
        commands.push(controller.update(at_ns, Some(encoder(at_ns, at_ns / PERIOD_NS + 2)), None));
    }
    assert_eq!(controller.state(), State::Stopped, "it came to rest");
    assert_eq!(controller.value(), 0.0);
    assert!(
        at_ns > LEASE_NS,
        "rest comes after the stop decision, not with it"
    );

    // No persisted or simulated request may reach a physical output.
    assert!(
        commands.iter().all(|c| c.simulated_only),
        "every command is simulated only"
    );
    assert_eq!(controller.destination(), Destination::Simulated);
}

/// 18: "Reject late, replayed and conflicting requests." A delayed command is refused with its
/// age; a request read back from a journal is refused outright.
#[test]
fn a_delayed_command_and_a_replayed_one_are_both_refused() {
    let mut controller = activated();
    let delayed = Request::now(0, 2.0, 0, 500 * MS);
    let arrives_at = REQUEST_AGE_LIMIT_NS + MS;
    let command = controller.update(arrives_at, Some(encoder(arrives_at, 1)), Some(delayed));
    assert_eq!(
        controller.last_refusal(),
        Some(Refusal::Late {
            age_ns: arrives_at,
            limit_ns: REQUEST_AGE_LIMIT_NS
        })
    );
    assert!(!controller.state().following() && command.value == 0.0);

    let replayed = Request {
        source: Source::Replay,
        ..Request::now(0, 2.0, arrives_at, 500 * MS)
    };
    let command = controller.update(arrives_at, Some(encoder(arrives_at, 2)), Some(replayed));
    assert_eq!(controller.last_refusal(), Some(Refusal::Replayed));
    assert!(command.simulated_only && command.value == 0.0);
}

/// 18: "Default to simulation after loading or replacing a pod." The exchange returns the
/// controller to a simulated destination at rest, and a fresh local activation is required.
#[test]
fn a_pod_exchange_returns_to_simulation_and_needs_a_fresh_local_activation() {
    let mut controller = activated();
    controller.monitor();
    assert_eq!(controller.destination(), Destination::Monitored);
    controller.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 2.0, 0, 500 * MS)),
    );
    assert!(controller.state().following());

    controller.after_pod_change();
    assert_eq!(controller.destination(), Destination::Simulated);
    assert_eq!(controller.state(), State::Idle);
    assert_eq!(controller.value(), 0.0);
    assert_eq!(
        controller.stops().last().map(|s| s.reason),
        Some(StopReason::PodChange)
    );

    // Nothing is followed until a fresh local activation.
    let command = controller.update(
        10 * MS,
        Some(encoder(10 * MS, 2)),
        Some(Request::now(0, 2.0, 10 * MS, 500 * MS)),
    );
    assert_eq!(controller.last_refusal(), Some(Refusal::NotActivated));
    assert!(command.simulated_only);
    assert!(controller.activate(20 * MS, 1_000 * MS, PODS));
    controller.update(
        20 * MS,
        Some(encoder(20 * MS, 3)),
        Some(Request::now(0, 2.0, 20 * MS, 500 * MS)),
    );
    assert!(controller.state().following(), "activated again, it follows");
}

/// 18: the local stop and the watchdog are enforced here, not by an open Workspace. Neither
/// reads a Cell, a display or a session.
#[test]
fn the_local_stop_and_the_watchdog_are_enforced_without_a_workspace() {
    let mut controller = activated();
    controller.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 2.0, 0, 500 * MS)),
    );
    assert!(!controller.watchdog(0), "fresh input, nothing to enforce");
    controller.stop(5 * MS);
    assert_eq!(controller.state(), State::Stopping { since_ns: 5 * MS });
    assert_eq!(
        controller.stops().last().map(|s| s.reason),
        Some(StopReason::LocalStop)
    );
    assert!(
        controller.watchdog(5 * MS),
        "the activation went with the stop"
    );

    // The watchdog alone: a controller that stops being fed stops.
    let mut fed = activated();
    fed.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 2.0, 0, 5_000 * MS)),
    );
    assert!(fed.state().following());
    assert!(
        fed.watchdog(200 * MS),
        "nothing usable arrived inside the expiry"
    );
    fed.update(200 * MS, None, None);
    assert_eq!(
        fed.stops().last().map(|s| s.reason),
        Some(StopReason::Watchdog)
    );
}

/// 18: "End an active request on … loss of required sensing." An observation with no bound on
/// its capture time is unusable for control, never assumed fresh.
#[test]
fn an_unbounded_observation_ends_the_active_request() {
    let mut controller = activated();
    controller.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 2.0, 0, 5_000 * MS)),
    );
    assert!(controller.state().following());
    let mut unbounded = encoder(10 * MS, 2);
    unbounded.captured = Capture::unbounded(1_000, 10 * MS);
    controller.update(10 * MS, Some(unbounded), None);
    assert_eq!(
        controller.stops().last().map(|s| s.reason),
        Some(StopReason::LostSensing)
    );
    assert!(!controller.last_usable().admitted());
    assert!(
        controller.last_usable().reason().contains("unusable"),
        "{}",
        controller.last_usable().reason()
    );
}

/// 18's deterministic controller check, both rows: 100 mm/s straight from 2 rad/s on each wheel,
/// and 1 rad/s left in place from −2 and +2 rad/s.
#[test]
fn the_two_request_rows_map_to_the_wheel_rates_and_back() {
    let base = RollingBase::AILUROS;
    // Row 1: 100 mm/s straight.
    let straight = base.wheel_rates(0.1, 0.0);
    assert!((straight[0] - 2.0).abs() < 1e-12 && (straight[1] - 2.0).abs() < 1e-12);
    let (forward, yaw) = base.body_rates(2.0, 2.0);
    assert!((forward - 0.1).abs() < 1e-12, "100 mm/s forward");
    assert!(yaw.abs() < 1e-12, "no turn");
    // Row 2: 1 rad/s left in place.
    let spin = base.wheel_rates(0.0, 1.0);
    assert!((spin[0] + 2.0).abs() < 1e-12 && (spin[1] - 2.0).abs() < 1e-12);
    let (forward, yaw) = base.body_rates(-2.0, 2.0);
    assert!(forward.abs() < 1e-12, "a fixed midpoint");
    assert!((yaw - 1.0).abs() < 1e-12, "1 rad/s left");
    // One second of each, integrated: 100 mm forward, and 1 rad left about a fixed midpoint.
    let second = 1_000_000_000u64;
    let ramp = |rate: f64| Input::Prescribed {
        joint: 0,
        series: vec![(0, 0.0), (second, rate)],
    };
    let run = |left: f64, right: f64| {
        base.trace(
            &ramp(left),
            &ramp(right),
            PERIOD_NS,
            second,
            Prediction::Ideal,
            Sample::start(),
        )
        .expect("a prescribed ideal run")
        .last()
        .expect("a last sample")
        .travel
    };
    let ahead = run(2.0, 2.0);
    assert!((ahead.at_m[0] - 0.1).abs() <= 1e-4, "{:?}", ahead.at_m);
    assert!(ahead.heading_rad.abs() <= 1e-3);
    let turned = run(-2.0, 2.0);
    assert!(
        turned.at_m[0].abs() <= 1e-4 && turned.at_m[1].abs() <= 1e-4,
        "{:?}",
        turned.at_m
    );
    assert!((turned.heading_rad - 1.0).abs() <= 1e-3, "1 rad left");
}

/// The limits bound the commands, and an unknown limit refuses motion outright.
#[test]
fn the_limits_bound_every_command_and_an_unknown_limit_refuses_motion() {
    let mut controller = activated();
    let mut command = controller.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 100.0, 0, 5_000 * MS)),
    );
    for step in 1..100u64 {
        let at_ns = step * PERIOD_NS;
        command = controller.update(at_ns, Some(encoder(at_ns, step + 1)), None);
    }
    assert!(
        command.value.abs() <= Limits::default().max_speed,
        "clamped to the speed limit: {}",
        command.value
    );
    assert!(controller.saturated() > 0, "the saturation is reported");

    let unknown = Limits {
        max_torque: f64::NAN,
        ..Limits::default()
    };
    assert!(!unknown.known());
    let mut blind = Controller::new(PODS, unknown);
    assert!(
        !blind.activate(0, 1_000 * MS, PODS),
        "motion cannot be enabled on an unknown limit"
    );
    blind.update(
        0,
        Some(encoder(0, 1)),
        Some(Request::now(0, 1.0, 0, 500 * MS)),
    );
    assert_eq!(blind.last_refusal(), Some(Refusal::UnknownLimit));
}
