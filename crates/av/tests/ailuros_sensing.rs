//! `sensor_validity` and `bench_replay` (Ailuros 16 "A Workspace on the table",
//! `institute/trails/final/ailuros/16-sensing.lingua`; Ailuros 03 "A working computer on the bench",
//! `institute/trails/final/ailuros/03-bench.lingua`).
//!
//! The Records' own numbers, quoted:
//!
//! > With a synthetic freshness limit of **100 ms**, accept **90 ± 5 ms** and withhold
//! > **98 ± 5 ms** from the controller. Delay a frame past the limit and check that the viewer
//! > labels it stale. **Revoke capture and verify zero outstanding leases.** Reopen the shared
//! > project and inspect it for unintended imagery or credentials.
//!
//! > Require the full estimated age interval to lie within the consumer's validity window. On
//! > clock reset, missing bounds or sequence reversal mark the observation unusable for control
//! > and explain why. **Receiving an old frame again leaves its capture time unchanged.**
//!
//! > ```csv
//! > unit,session,sequence,capture_ms,receive_ms,expected
//! > A,1,40,1000,1090,accept
//! > A,1,40,1000,1095,duplicate
//! > A,1,41,1100,1201,stale
//! > B,1,42,1200,1204,wrong_unit
//! > A,2,1,1300,1301,unbound_session
//! > ```
//! >
//! > **Accept exactly one event.** … **Replay can never enable a live output.**
//!
//! The lease counters are the process's, so the tests that touch them take turns on `TURN`.

use std::sync::{Arc, Mutex};

use lince_av::feed::fixture::{self, DOORWAY, FULL_HD, TABLE};
use lince_av::feed::observation::{
    Admission, Capture, Change, Consumer, LensCalibration, Lease, LiveConsumer, MountPose,
    Observation, Origin, Raw, Reading, ReferencePoint, ReplayConsumer, Requirement, Retention,
    Scope, SensorRef,
    Usable, Validity, Verdict, admit, consumers_reached, frames_dropped, invalidate_on,
    outstanding, outstanding_in, preserve, qualifies, revoke, verdict,
};
use lince_av::feed::{Access, Viewer};

const MS: u64 = 1_000_000;
/// The synthetic freshness limit.
const LIMIT_NS: u64 = 100 * MS;
/// The pump instant the camera fixture is read at.
const T0: u64 = 10_000_000_000;

/// One test at a time where the process-wide lease counters are read.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A capture `age_ms` old at `now_ns`, bounded to `± error_ms`.
fn aged(now_ns: u64, age_ms: u64, error_ms: u64) -> Capture {
    Capture::local(now_ns.saturating_sub(age_ms * MS), error_ms * MS)
}

/// A window wide enough that only the freshness limit decides.
fn wide(capture: &Capture) -> Validity {
    Validity::spanning(capture.earliest_ns(), 10_000 * MS)
}

/// One temperature observation, as the rehearsal rows carry it. `23.7` is the Record's own
/// example value.
fn reading(
    unit: &str,
    session: &str,
    sequence: u64,
    capture_ms: u64,
    origin: Origin,
) -> Observation<Reading> {
    let captured = Capture::local(capture_ms * MS, 0);
    Observation {
        sensor: SensorRef::occurrence("Bench ▸ Head").with_unit(unit),
        installation: format!("bench-placement/{session}"),
        calibration: "revision 1".into(),
        sequence,
        captured,
        validity: wide(&captured),
        origin,
        value: Reading::Temperature(23.7),
    }
}

/// 16 `sensor_validity`: at a 100 ms limit, 90 ± 5 ms is admitted and 98 ± 5 ms is withheld,
/// because the **whole** estimated age interval must lie inside the window: 90 + 5 = 95 ≤ 100,
/// and 98 + 5 = 103 > 100. Taking the midpoint would admit the second.
#[test]
fn ninety_plus_five_is_admitted_and_ninety_eight_plus_five_is_withheld() {
    let now = 10_000 * MS;
    let fresh = aged(now, 90, 5);
    assert_eq!(fresh.age_interval_ns(now), (85 * MS, 95 * MS));
    assert_eq!(admit(&fresh, now, &wide(&fresh), LIMIT_NS), Usable::Yes);

    let older = aged(now, 98, 5);
    assert_eq!(older.age_interval_ns(now), (93 * MS, 103 * MS));
    assert_eq!(
        admit(&older, now, &wide(&older), LIMIT_NS),
        Usable::Stale {
            age_ns: 103 * MS,
            limit_ns: LIMIT_NS,
        },
        "98 + 5 = 103 exceeds 100, even though the midpoint 98 does not"
    );
    // The midpoint would have passed: this is the difference the rule makes.
    assert!(98 * MS <= LIMIT_NS && 103 * MS > LIMIT_NS);
}

/// 16: "Delay a frame past the limit and check that the viewer labels it stale", with its age.
#[test]
fn a_delayed_frame_is_labelled_stale_with_its_age() {
    let now = 10_000 * MS;
    let delayed = aged(now, 450, 20);
    let verdict = admit(&delayed, now, &wide(&delayed), LIMIT_NS);
    assert_eq!(
        verdict,
        Usable::Stale {
            age_ns: 470 * MS,
            limit_ns: LIMIT_NS,
        }
    );
    assert_eq!(verdict.reason(), "stale: up to 470 ms old, past the 100 ms limit");
    assert!(!verdict.admitted());
}

/// 16: "the full estimated age interval [must] lie within the consumer's validity window." A
/// reading young enough but outside the window is still withheld.
#[test]
fn an_interval_outside_the_consumers_window_is_withheld_even_when_it_is_young() {
    let now = 10_000 * MS;
    let fresh = aged(now, 20, 5);
    let narrow = Validity {
        from_ns: fresh.monotonic_ns,
        to_ns: fresh.monotonic_ns + MS,
    };
    assert!(!admit(&fresh, now, &narrow, LIMIT_NS).admitted());
    assert!(admit(&fresh, now, &wide(&fresh), LIMIT_NS).admitted());
}

/// 16: "On clock reset, missing bounds or sequence reversal mark the observation unusable for
/// control and explain why." Each gives its own verdict, and none falls back to a usable one.
#[test]
fn a_clock_reset_missing_bounds_and_a_reversed_sequence_each_give_their_own_reason() {
    let _turn = turn();
    revoke(Scope::Control);
    let now = 10_000 * MS;

    // Missing bounds: a reading with no bound is never assumed fresh.
    let mut nothing_known = reading("A", "1", 7, 9_990, Origin::Live);
    nothing_known.captured = Capture::unbounded(1_000, now - 10 * MS);
    let mut consumer = Admission::new(Scope::Control);
    let verdict = consumer.admit(&nothing_known, now, &wide(&nothing_known.captured), LIMIT_NS);
    assert_eq!(
        verdict,
        Usable::Unbounded("the device declares no bound on its timestamp error")
    );
    assert!(verdict.reason().starts_with("unusable for control"));

    // A sequence reversal: an older reading after a newer one.
    let mut consumer = Admission::new(Scope::Control);
    let newer = reading("A", "1", 10, 9_990, Origin::Live);
    assert_eq!(
        consumer.admit(&newer, now, &wide(&newer.captured), LIMIT_NS),
        Usable::Yes
    );
    let older = reading("A", "1", 9, 9_980, Origin::Live);
    let verdict = consumer.admit(&older, now, &wide(&older.captured), LIMIT_NS);
    assert_eq!(verdict, Usable::SequenceReversed);
    assert_eq!(
        verdict.reason(),
        "unusable for control: the sequence went backwards"
    );

    // A clock reset: a capture ahead of the receiver's own monotonic clock.
    let mut consumer = Admission::new(Scope::Control);
    let ahead = reading("A", "1", 11, 10_050, Origin::Live);
    let verdict = consumer.admit(&ahead, now, &wide(&ahead.captured), LIMIT_NS);
    assert_eq!(verdict, Usable::ClockReset);
    assert!(consumer.reset_seen());
    assert_eq!(
        verdict.reason(),
        "unusable for control: the device clock mapping was reset"
    );
}

#[test]
fn a_cached_older_frame_or_a_relabelled_clock_reset_stays_out_of_control() {
    let _turn = turn();
    let mut consumer = Admission::new(Scope::Control);
    let now = 1_100 * MS;
    let window = Validity { from_ns: 0, to_ns: 2_000 * MS };
    let sample = |seq, at| reading("A", "1", seq, at, Origin::Live);
    let first = sample(1, 1_015);
    assert_eq!(consumer.admit(&first, now, &window, LIMIT_NS), Usable::Yes);
    assert_eq!(consumer.admit(&sample(2, 1_045), now, &window, LIMIT_NS), Usable::Yes);
    assert_eq!(consumer.admit(&sample(1, 1_090), now, &window, LIMIT_NS), Usable::SequenceReversed);
    assert_eq!(consumer.recorded(1), Some(first.captured));
    assert_eq!(consumer.admit(&sample(3, 1_130), now, &window, LIMIT_NS), Usable::ClockReset);
    assert_eq!(consumer.admit(&sample(3, 1_070), now, &window, LIMIT_NS), Usable::ClockReset);
    assert_eq!(consumer.last_sequence(), Some(2));
    let mut missing = sample(4, 1_075);
    missing.captured = Capture::unbounded(0, 0);
    assert!(matches!(consumer.admit(&missing, now, &window, LIMIT_NS), Usable::Unbounded(_)));
    assert!(matches!(
        consumer.admit(&sample(4, 1_075), now, &window, LIMIT_NS),
        Usable::Unbounded(_)
    ));
    assert_eq!(consumer.admit(&sample(5, 1_080), now, &window, LIMIT_NS), Usable::Yes);
    assert_eq!(consumer.last_sequence(), Some(5));
}

/// 16: "Receiving an old frame again leaves its capture time unchanged."
#[test]
fn receiving_an_old_frame_again_leaves_its_capture_time_unchanged() {
    let _turn = turn();
    revoke(Scope::Control);
    let mut consumer = Admission::new(Scope::Control);
    // The consumer's own validity window, the same for every reading it is offered.
    let window = Validity {
        from_ns: 0,
        to_ns: 11_000 * MS,
    };
    let first = reading("A", "1", 40, 1_000, Origin::Live);
    assert_eq!(
        consumer.admit(&first, 1_090 * MS, &window, LIMIT_NS),
        Usable::Yes
    );
    assert_eq!(consumer.recorded(40), Some(first.captured));

    // The same sequence arrives again, 5 ms later, carrying a capture time of its own.
    let mut again = reading("A", "1", 40, 1_080, Origin::Live);
    again.captured = Capture::local(1_080 * MS, 0);
    let verdict = consumer.admit(&again, 1_095 * MS, &window, LIMIT_NS);
    assert_eq!(
        consumer.recorded(40),
        Some(first.captured),
        "the repeat does not re-stamp the capture"
    );
    assert_eq!(
        verdict,
        Usable::Yes,
        "it is answered against the capture recorded the first time, 95 ms old"
    );
    // Had the repeat been re-stamped at 1080 ms it would have looked 15 ms old; it does not.
    assert_eq!(
        consumer
            .recorded(40)
            .expect("the recorded capture")
            .age_interval_ns(1_095 * MS),
        (95 * MS, 95 * MS)
    );
}

/// 16: "Revoke capture and verify zero outstanding leases", "Verify cancellation, lease release
/// and absence of live access on reopen", and "Give capture, viewing, recording, external
/// inspection and input control separate scopes."
#[test]
fn revoking_capture_leaves_zero_outstanding_leases_and_no_live_access() {
    let _turn = turn();
    for scope in Scope::ALL {
        revoke(scope);
    }
    assert_eq!(outstanding(), 0, "nothing is out to begin with");

    let sensor = SensorRef::occurrence("Bench ▸ Head").with_unit("A");
    let held = Lease::take(
        Scope::Capture,
        sensor.clone(),
        Some(Arc::new(vec![1u8, 2, 3])),
    )
    .expect("a fresh scope grants a lease");
    assert_eq!(outstanding_in(Scope::Capture), 1);
    assert_eq!(held.bytes(), Some(&[1u8, 2, 3][..]));
    assert_eq!(held.scope(), Scope::Capture);
    assert_eq!(held.sensor(), &sensor);

    // Viewing is a separate scope and is untouched by revoking capture.
    let viewing =
        Lease::take(Scope::View, sensor.clone(), None).expect("viewing is its own scope");
    let mut consumer_before = Admission::new(Scope::Capture);

    revoke(Scope::Capture);
    assert_eq!(
        outstanding_in(Scope::Capture),
        0,
        "zero outstanding leases after the revocation"
    );
    assert!(!held.current(), "no live access through a revoked lease");
    assert_eq!(held.bytes(), None, "and nothing readable through it");
    assert!(viewing.current(), "viewing continues");
    assert_eq!(outstanding_in(Scope::View), 1);

    // Reopening the project finds no live access either: a consumer opened before the
    // revocation is answered `Revoked`, never with a usable verdict.
    let obs = reading("A", "1", 1, 9_990, Origin::Live);
    assert_eq!(
        consumer_before.admit(&obs, 10_000 * MS, &wide(&obs.captured), LIMIT_NS),
        Usable::Revoked
    );
    assert_eq!(Usable::Revoked.reason(), "unusable: the scope was revoked");

    held.release();
    viewing.release();
    assert_eq!(outstanding(), 0);
}

/// 16: "discard transient frames when their last authorized use ends."
#[test]
fn a_transient_frame_is_discarded_when_its_last_authorized_use_ends() {
    let _turn = turn();
    revoke(Scope::Record);
    let before = frames_dropped();
    let sensor = SensorRef::occurrence("Bench ▸ Head").with_unit("A");
    let transient = Lease::take(Scope::Record, sensor, Some(Arc::new(vec![0u8; 4096])))
        .expect("a recording lease");
    assert_eq!(frames_dropped(), before, "nothing is discarded while it is held");
    transient.release();
    assert_eq!(
        frames_dropped(),
        before + 1,
        "the bytes went with the last authorized use"
    );
    assert_eq!(outstanding_in(Scope::Record), 0);
}

/// 16: "Keep lens calibration with its camera and mounting pose with the observed installation.
/// … Verify the new camera-to-base pose before supplying spatial observations."
#[test]
fn a_moved_mount_invalidates_the_pose_until_it_is_checked_again() {
    let lens = LensCalibration {
        camera: "esp-1".into(),
        revision: "2026-12-01".into(),
    };
    assert!(lens.owned_by("esp-1") && !lens.owned_by("esp-2"));

    let mut pose = MountPose::unchecked(
        "room",
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 2.5],
            [0.0, 0.0, 0.0, 1.0],
        ],
    );
    assert!(pose.owned_by("room") && !pose.owned_by("desk"));
    assert!(
        !pose.supplies_spatial(),
        "no spatial observation before the camera-to-base pose is checked"
    );
    // Three surveyed points, seen by the camera 2.5 m above the base and 2 mm off at worst.
    let point = |base: [f64; 3], observed: [f64; 3]| ReferencePoint { base, observed };
    let surveyed = [
        point([0.0, 0.0, 0.0], [0.0, 0.0, -2.5]),
        point([0.5, 0.0, 0.0], [0.502, 0.0, -2.5]),
        point([0.0, 0.5, 0.0], [0.0, 0.5, -2.501]),
    ];
    // Two points, or three on one line, cannot verify a pose, and a 1 mm tolerance refuses the
    // 2 mm miss by naming the point.
    assert!(pose.verify(&surveyed[..2], 0.005).unwrap_err().contains("at least 3"));
    let in_line = [
        surveyed[0],
        surveyed[1],
        point([1.0, 0.0, 0.0], [1.0, 0.0, -2.5]),
    ];
    assert!(pose.verify(&in_line, 0.005).unwrap_err().contains("collinear"));
    let missed = pose.verify(&surveyed, 0.001).unwrap_err();
    assert!(missed.contains("Reference point 2 lands 2.0 mm"), "{missed}");
    assert!(!pose.supplies_spatial(), "a failed check verifies nothing");
    let worst = pose.verify(&surveyed, 0.005).unwrap();
    assert!((worst - 0.002).abs() < 1e-9, "{worst}");
    assert!(pose.supplies_spatial(), "three independent points, checked");

    let moved = invalidate_on(Change::MountMoved {
        installation: "room".into(),
    });
    assert!(moved.contains(&"camera-to-base") && moved.contains(&"spatial observations"));
    assert!(
        !moved.contains(&"lens calibration"),
        "the lens stays with its camera: moving the mount does not invalidate it"
    );
    pose.invalidate();
    assert!(
        !pose.supplies_spatial(),
        "false again until the new pose is checked"
    );
    // After the move the old pose no longer explains what the camera sees: the same surveyed
    // points, now seen 10 cm to the side, are refused until the pose is measured again.
    let shifted: Vec<ReferencePoint> = surveyed
        .iter()
        .map(|p| point(p.base, [p.observed[0] + 0.1, p.observed[1], p.observed[2]]))
        .collect();
    assert!(pose.verify(&shifted, 0.005).unwrap_err().contains("100.0 mm"));
    pose.transform[0][3] = -0.1;
    pose.verify(&shifted, 0.005).unwrap();
    assert!(pose.supplies_spatial());

    let relensed = invalidate_on(Change::LensChanged {
        camera: "esp-1".into(),
    });
    assert!(relensed.contains(&"camera intrinsics") && relensed.contains(&"lens distortion"));
    let exchanged = invalidate_on(Change::CameraExchanged {
        camera: "esp-2".into(),
    });
    assert!(
        exchanged.contains(&"lens calibration"),
        "a replacement never inherits its predecessor's calibration"
    );
}

/// 03 `bench_replay`, the five rows: exactly one qualifies, and each of the other four is refused
/// for its own stated reason.
#[test]
fn exactly_one_of_the_five_rehearsal_rows_qualifies() {
    let rows = [
        ("A", "1", 40u64, 1_000u64, 1_090u64, "accept"),
        ("A", "1", 40, 1_000, 1_095, "duplicate"),
        ("A", "1", 41, 1_100, 1_201, "stale"),
        ("B", "1", 42, 1_200, 1_204, "wrong_unit"),
        ("A", "2", 1, 1_300, 1_301, "unbound_session"),
    ];
    let mut need = Requirement {
        unit: "A".into(),
        installation: "bench-placement/1".into(),
        max_age_ns: LIMIT_NS,
        origin: Origin::Live,
        last_sequence: Some(39),
        now_ns: 0,
    };
    let mut accepted = 0usize;
    for (unit, session, sequence, capture_ms, receive_ms, expected) in rows {
        let obs = reading(unit, session, sequence, capture_ms, Origin::Live);
        need.now_ns = receive_ms * MS;
        let decision = verdict(&obs, &need);
        assert_eq!(
            decision.word(),
            expected,
            "row {unit},{session},{sequence}: {decision:?}"
        );
        assert_eq!(qualifies(&obs, &need), expected == "accept");
        if qualifies(&obs, &need) {
            accepted += 1;
            need.last_sequence = Some(obs.sequence);
        }
    }
    assert_eq!(accepted, 1, "accept exactly one event");
    // The third row is stale by 1 ms, and says so.
    let third = reading("A", "1", 41, 1_100, Origin::Live);
    need.now_ns = 1_201 * MS;
    assert_eq!(
        verdict(&third, &need),
        Verdict::Stale {
            age_ns: 101 * MS,
            limit_ns: LIMIT_NS,
        }
    );
}

/// 03: "Zero messages reach a live consumer" and "Route replay into a separate consumer with no
/// device or Karma action grants." The replay consumer cannot act — not because a check refuses
/// it, but because its action type is uninhabited.
#[test]
fn a_replayed_observation_reaches_no_live_consumer_and_the_replay_consumer_cannot_act() {
    assert_eq!(consumers_reached(Origin::Live), 1);
    assert_eq!(
        consumers_reached(Origin::Replay {
            recording: "bench rehearsal".into()
        }),
        0,
        "zero messages reach a live consumer"
    );
    assert_eq!(consumers_reached(Origin::Simulated), 0);

    let live = LiveConsumer {
        device: "head-A".into(),
        requirement: Requirement {
            unit: "A".into(),
            installation: "bench-placement/1".into(),
            max_age_ns: LIMIT_NS,
            origin: Origin::Live,
            last_sequence: Some(39),
            now_ns: 1_090 * MS,
        },
    };
    let replay = ReplayConsumer;
    let recording = Origin::Replay {
        recording: "bench rehearsal".into()
    };
    let rows = [
        ("A", "1", 40u64, 1_000u64),
        ("A", "1", 40, 1_000),
        ("A", "1", 41, 1_100),
        ("B", "1", 42, 1_200),
        ("A", "2", 1, 1_300),
    ];
    let mut reached = 0usize;
    let mut actions = 0usize;
    for (unit, session, sequence, capture_ms) in rows {
        let obs = reading(unit, session, sequence, capture_ms, recording.clone());
        // Not one of them qualifies for the live consumer.
        assert!(!qualifies(&obs, &live.requirement));
        assert!(live.act(&obs).is_none());
        reached += consumers_reached(obs.origin.clone());
        // The replay consumer's action type is uninhabited: `None` is the only value it can
        // return, and the compiler, not a check, is what guarantees it.
        let nothing: Option<lince_av::feed::observation::NoAction> = replay.act(&obs);
        assert!(nothing.is_none());
        let replayed = replay.accept(&obs);
        actions += replayed.device_actions + replayed.karma_grants;
        assert_eq!(replayed.consumers_reached, 0);
        assert_eq!(replayed.sequence, sequence);
    }
    assert_eq!(reached, 0, "zero messages reach a live consumer");
    assert_eq!(actions, 0, "and no device action and no Karma grant");
    // The row that would otherwise have been accepted is refused on its origin alone: replay is
    // what makes the difference, not its identity or its freshness.
    let replayed = reading("A", "1", 40, 1_000, recording.clone());
    assert_eq!(
        verdict(&replayed, &live.requirement),
        Verdict::NotLive { origin: recording }
    );
    let fresh = reading("A", "1", 40, 1_000, Origin::Live);
    assert_eq!(verdict(&fresh, &live.requirement), Verdict::Accept);
    assert!(live.act(&fresh).is_some());
}

/// 16: "Support a camera alongside temperature, airflow and inertial readings", and
/// "Preserve raw readings, correction curves, units and uncertainty where retention is
/// authorized."
#[test]
fn a_camera_rides_the_same_path_as_temperature_airflow_and_inertial_readings() {
    let _turn = turn();
    let (mut feeds, link, _control) = fixture::feeds().expect("the fixture's cameras");
    feeds
        .grant(DOORWAY, Viewer(1), Access::Pixels)
        .expect("a pixel grant");
    feeds
        .grant(TABLE, Viewer(1), Access::Pixels)
        .expect("a pixel grant");
    fixture::send_doorway(&link, FULL_HD, 1, 1);
    feeds.pump(T0);

    let seen = feeds
        .observe(
            DOORWAY,
            Viewer(1),
            T0,
            SensorRef::occurrence("Room ▸ Camera").with_unit("esp-1"),
            "room/session-1",
            LIMIT_NS,
        )
        .expect("an observation of the doorway camera");
    assert!(matches!(seen.value, Reading::Frame(_)), "a camera reading");
    assert_eq!(
        seen.captured.error_ns,
        20 * MS,
        "the doorway camera's declared clock uncertainty bounds its capture"
    );
    assert_eq!(seen.sensor.occurrence, "Room ▸ Camera");
    assert_eq!(seen.installation, "room/session-1");
    assert!(seen.calibration.contains("revision 1"));
    assert_eq!(seen.sequence, 1);
    assert!(
        seen.usable(T0, LIMIT_NS).admitted(),
        "{}",
        seen.usable(T0, LIMIT_NS).reason()
    );
    assert!(
        !seen.usable(T0 + 3_000_000_000, LIMIT_NS).admitted(),
        "three seconds later it is stale"
    );
    assert!(seen.value.spatial(), "a frame is a spatial reading");
    if let Reading::Frame(reference) = &seen.value {
        feeds.release_ref(reference);
    }
    drop(seen);

    // The table producer declares no clock uncertainty, so nothing says its reading is fresh.
    if let Ok(table) = feeds.observe(
        TABLE,
        Viewer(1),
        T0,
        SensorRef::occurrence("Room ▸ Table camera"),
        "room/session-1",
        LIMIT_NS,
    ) {
        assert_eq!(table.captured.error_ns, Capture::UNBOUNDED);
        assert!(matches!(
            table.usable(T0, LIMIT_NS),
            Usable::Unbounded(_)
        ));
        if let Reading::Frame(reference) = &table.value {
            feeds.release_ref(reference);
        }
    }

    // The other three readings travel the same path, each with its unit.
    assert_eq!(Reading::Temperature(296.85).unit(), "K");
    assert_eq!(Reading::Airflow(0.012).unit(), "m³/s");
    assert_eq!(Reading::Inertial([0.0; 6]).unit(), "m/s², rad/s");
    assert!(Reading::Inertial([0.0; 6]).spatial());
    assert!(!Reading::Temperature(296.85).spatial());
    assert!(!Reading::Airflow(0.012).spatial());

    // Raw readings, correction curves, units and uncertainty, only where retention is
    // authorized. Unauthorized, nothing is kept and the reason is the one recorded.
    let raw = Raw {
        samples: vec![23.7, 23.8, 23.75],
        correction: vec![(23.7, 23.65), (23.8, 23.74)],
        unit: "K".into(),
        uncertainty: 0.05,
    };
    assert_eq!(
        preserve(
            raw.clone(),
            &Retention::authorized("the operator kept this calibration sample under evidence/")
        ),
        Ok(raw.clone())
    );
    let withheld = preserve(raw, &Retention::refused("no retention was consented to"))
        .expect_err("nothing is kept");
    assert_eq!(withheld.reason, "no retention was consented to");
}
