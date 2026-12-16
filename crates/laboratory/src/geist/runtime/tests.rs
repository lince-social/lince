use super::*;
use lince_kernel::SECOND;
use lince_scene::doc::{Occurrence, arm_mechanism};

#[test]
fn analytic_pendulum_extremes_direction_and_work() {
    let model = Pendulum {
        damping: 0.0,
        ..Pendulum::default()
    };
    for dt in [MS, MS / 2] {
        for j in [-0.20, 0.0, 0.20] {
            let mut clock = SwingClock::new(model, Motion::default(), dt).unwrap();
            let work = clock.impulse(j).unwrap();
            assert!((work - 0.5 * j * j).abs() <= 1e-12);
            assert!((clock.motion().rate - j).abs() <= 1e-12);
            let expected = (1.0 - work / 9.81).acos().to_degrees() * j.signum();
            let mut peak = None;
            for _ in 0..SECOND / dt {
                let a = clock.motion();
                clock.advance(0.0, dt).unwrap();
                let b = clock.motion();
                if a.rate * b.rate < 0.0 {
                    peak = Some(a.angle + (b.angle - a.angle) * a.rate / (a.rate - b.rate));
                    break;
                }
            }
            if j == 0.0 {
                assert_eq!(clock.motion(), Motion::default());
            } else {
                assert!((peak.unwrap().to_degrees() - expected).abs() <= 0.01);
            }
        }
    }
    let mut m = Motion {
        angle: 0.0,
        rate: 1.0,
    };
    assert!((model.impulse(&mut m, -0.2).unwrap() + 0.18).abs() < 1e-12);
    let mut clock = SwingClock::new(model, m, 8_333_333).unwrap();
    assert!(clock.advance(0.0, 20 * MS).is_err());
    assert_eq!(clock.now(), 0);
}

#[test]
fn finite_bob_reports_anchor_closure_separately_from_angular_integration() {
    use lince_dynamics::jointed::{Mass, Rig, hinged_arms};
    // One kilogram cube with a massless 1 m support. The centre impulse
    // creates angular velocity only once the solver enforces the offset pin.
    let bob = Mass::solid_box([0.2; 3], 125., "Uniform test cube".into());
    let inertia = 1. + (0.2_f64.powi(2) + 0.2_f64.powi(2)) / 12.;
    let speed = 0.2 / inertia;
    let energy = 0.5 * inertia * speed * speed;
    let expected_peak = (1. - energy / 9.81).acos();
    for dt in [MS, MS / 2] {
        let mut fixture = hinged_arms(1, &bob, None, [1, 2]);
        fixture.step = dt as f64 / SECOND as f64;
        fixture.gravity = [0., -9.81, 0.];
        fixture.bodies[1].at = [0., -1., 0.];
        fixture.bodies[1].half = [0.1; 3];
        fixture.hinges[0].anchors[1] = [0., 1., 0.];
        let mut rig = Rig::new(fixture).unwrap();
        let linear = rig.hinge_impulse(0, 2, [0., -1., 0.], 0.2, 0.2).unwrap();
        assert_eq!(linear, [0.2, 0., 0.]);
        let (mut old_angle, mut old_speed) = (0., speed);
        let (mut closure_m, mut drift_j) = (0_f64, 0_f64);
        let mut peak = None;
        for tick in 0..SECOND / dt {
            rig.step();
            let state = rig.state(1).unwrap();
            let angle = rig.turn(1).unwrap();
            let rate = state.spin[2];
            assert!(angle.is_finite() && rate.is_finite());
            if tick == 0 {
                assert!((rate - speed).abs() < 5e-4, "resolved speed {rate} rad/s");
            }
            let [x, y, z] = state.at;
            let error = (x - angle.sin()).hypot(y + angle.cos()).hypot(z);
            assert!(error.is_finite());
            closure_m = closure_m.max(error);
            // Project onto the ideal circular path so a drifting pin cannot
            // be counted again as a change in gravitational potential.
            let angular_energy = 0.5 * inertia * rate * rate + 9.81 * (1. - angle.cos());
            drift_j = drift_j.max((angular_energy - energy).abs());
            if rate <= 0. {
                peak = Some(old_angle + (angle - old_angle) * old_speed / (old_speed - rate));
                break;
            }
            (old_angle, old_speed) = (angle, rate);
        }
        let peak_error = (peak.expect("first reversal") - expected_peak).to_degrees().abs();
        assert!(closure_m < 1e-4, "step {dt} ns, anchor closure {closure_m} m");
        assert!(drift_j < 5e-4, "step {dt} ns, angular energy drift {drift_j} J");
        assert!(peak_error < 0.01, "step {dt} ns, turning angle error {peak_error} degrees");
    }
}

#[test]
fn hovering_and_cancelling_weight_have_different_effects() {
    let mut board = Board {
        mass_kg: 0.20,
        height_m: 0.0,
        speed_m_s: 0.30,
    };
    board.step(1.962, SECOND).unwrap();
    assert!((board.height_m - 0.3).abs() < 1e-12);
    board.speed_m_s = 0.0;
    for _ in 0..2000 {
        board.step(board.hover(0.4), MS).unwrap();
    }
    assert!((board.height_m - 0.4).abs() < 1e-3);
    board.step(0.0, MS).unwrap();
    assert!(board.speed_m_s < 0.0);
}

#[test]
fn visit_edges_are_independent_of_display_pause_and_reopen() {
    let whole = visit().unwrap();
    let rises = [0, 1000, 2000, 2700, 2900, 3100, 3300, 4000].map(|t| t * MS);
    assert_eq!(whole.driver_rises_ns, rises);
    let edges = [2700, 2800, 2900, 3000, 3100, 3200, 3300, 3400]
        .map(|t| (t * MS, t % 200 == 100));
    assert_eq!(greeting(2700 * MS), Some((edges, 3500 * MS)));
    assert_eq!(whole.override_edges, edges);
    assert_eq!(whole.impulses, 1);
    assert!((whole.energy_j - 0.020).abs() < 1e-12);
    assert_eq!(whole.evaluations, 2);
    assert_eq!(whole.log.last().unwrap().reason, Reason::Passed);
    assert!(
        whole
            .samples
            .iter()
            .any(|s| s.at_ns == 3 * SECOND && s.firmware && !s.delivered)
    );
    let ordinary = whole.ordinary().unwrap();
    assert_eq!(whole.first_difference(&ordinary.visit), Some(2700 * MS));
    assert_eq!(ordinary.left, Motion::default());
    assert_eq!(whole.replay().unwrap().visit.samples, whole.samples);
    for display in [7, 16, 24, 67] {
        let mut fork = VisitTrial::new(Will::Welcome).unwrap();
        for t in (0..3150).step_by(display) {
            fork.advance_to(t * MS).unwrap();
        }
        fork.advance_to(3150 * MS).unwrap();
        let paused = fork.save().unwrap();
        fork.advance_to(3150 * MS).unwrap();
        assert_eq!(paused, fork.save().unwrap());
        let mut restored = VisitTrial::reopen(&paused).unwrap();
        assert_eq!(restored.trace().override_edges, edges[..5]);
        assert_eq!(restored.trace().override_edges.len(), 5);
        restored.advance_to(3500 * MS).unwrap();
        assert_eq!(restored.trace().override_edges.len(), 8);
        assert_eq!(restored.finish().unwrap().visit, whole);
        let mut corrupted = paused;
        corrupted[40] ^= 1;
        assert!(VisitTrial::reopen(&corrupted).is_err());
    }
}

#[test]
fn power_is_independent_of_the_line_and_release_reveals_current_firmware() {
    let mut plan = VisitPlan::for_will(Will::Welcome);
    plan.events = vec![
        (2500 * MS, Event::Power(false)),
        (2700 * MS, Event::Enter(8)),
        (3050 * MS, Event::Release),
        (3900 * MS, Event::Power(true)),
    ];
    let room = VisitTrial::with_plan(Will::Welcome, plan)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(room.visit.override_edges.len(), 4);
    assert!(room.visit.driver_rises_ns.contains(&(3050 * MS)));
    assert!(
        room.visit
            .samples
            .iter()
            .any(|s| s.at_ns == 2700 * MS && s.delivered && s.current_a == 0.0)
    );
    assert!(
        room.visit
            .samples
            .iter()
            .any(|s| s.at_ns == 4 * SECOND && s.current_a > 0.0)
    );
    assert_eq!(room.visit.impulses, 1);
    assert_eq!(room.right, Motion::default());

    let mut plan = VisitPlan::for_will(Will::Ordinary);
    plan.events = vec![(0, Event::Quiet)];
    let quiet = VisitTrial::with_plan(Will::Ordinary, plan)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(quiet.visit.driver_rises_ns, [0, 2 * SECOND, 4 * SECOND]);
}

#[test]
fn one_world_four_policies_and_no_reward_for_stillness() {
    let shy = room(Will::Shy).unwrap();
    assert_eq!(shy.visit.log.first().unwrap().at_ns, 4100 * MS);
    let playful = room(Will::Playful).unwrap();
    assert_eq!(playful.visit.impulses, 1);
    assert_eq!(playful.left, playful.right);
    let careful = room(Will::Careful).unwrap();
    let signal = room(Will::Communicating).unwrap();
    assert!(careful.synchronous && signal.synchronous);
    assert_eq!(careful.visit.override_edges.len(), 0);
    assert_eq!(signal.visit.override_edges.len(), 8);
    assert_eq!(signal.right, signal.visit.ordinary().unwrap().right);
    let mut plan = VisitPlan::for_will(Will::Communicating);
    plan.events.clear();
    let quiet = VisitTrial::with_plan(Will::Communicating, plan.clone())
        .unwrap()
        .finish()
        .unwrap();
    assert!(!quiet.synchronous);
    assert!(quiet.visit.override_edges.is_empty());
    plan.left.rate = 0.2;
    plan.right = plan.left;
    let matched = VisitTrial::with_plan(Will::Careful, plan)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(matched.work_j, 0.0);
    assert!(matched.synchronous);
}

#[test]
fn selected_joint_reads_actions_keep_and_release_are_distinct() {
    let (mut doc, ids) = arm_mechanism();
    let target = Occurrence::top(ids.arm);
    let bind = |doc, freedom| {
        Hinge::bind(doc, &target, "Shoulder", Pendulum::default(), freedom, 11).unwrap()
    };
    let mut read = bind(&doc, Freedom::Observe);
    assert_eq!(
        read.welcome(&doc, 11, true).unwrap().reason,
        Reason::Forbidden
    );
    assert_eq!(read.preview().motion, Motion::default());
    let mut controlled = bind(&doc, Freedom::Both);
    let first = controlled.welcome(&doc, 11, true).unwrap();
    assert!(first.accepted);
    assert_eq!(first.measured, Some(0.20));
    let duplicate = controlled
        .act(&doc, 11, Decision::Apply(Command::Impulse(0.2)))
        .unwrap();
    assert_eq!(duplicate.reason, Reason::Cooldown);
    let hold = Command::Torque {
        nm: 0.3,
        duration_ns: 20 * MS,
    };
    controlled.act(&doc, 11, Decision::Apply(hold)).unwrap();
    controlled.act(&doc, 11, Decision::Pass).unwrap();
    controlled.advance(10 * MS).unwrap();
    assert_eq!(controlled.preview().torque_nm, Some(0.3));
    let copy = controlled.save().unwrap();
    let mut relinquish = Hinge::reopen(&doc, 11, &copy).unwrap();
    let receipt = relinquish.act(&doc, 11, Decision::Release).unwrap();
    assert_eq!((receipt.reason, receipt.charged), (Reason::Released, 0));
    assert!(relinquish.preview().active);
    assert_eq!(relinquish.preview().torque_nm, None);
    assert_eq!(relinquish.preview().motion, controlled.preview().motion);
    assert!(
        relinquish
            .act(&doc, 11, Decision::Apply(hold))
            .unwrap()
            .accepted
    );
    relinquish.release();
    assert!(relinquish.act(&doc, 11, Decision::Apply(hold)).is_err());
    assert!(Hinge::reopen_authorized(&doc, 11, Freedom::Observe, &copy).is_err());
    let mut resumed = Hinge::reopen(&doc, 11, &copy).unwrap();
    assert_ne!(resumed.access().trial, controlled.access().trial);
    resumed.advance(10 * MS).unwrap();
    assert_eq!(resumed.preview().torque_nm, None);
    let before = resumed.preview().motion;
    resumed.release();
    assert_eq!(resumed.preview().motion, before);
    assert!(!resumed.pose(&doc).unwrap().is_empty());
    doc.placements.remove(&ids.arm);
    assert!(controlled.welcome(&doc, 11, true).is_err());
    assert_eq!(controlled.preview().torque_nm, None);
    assert!(Hinge::reopen(&doc, 11, &copy).is_err());
}

#[test]
fn delayed_spoof_duplicate_stale_and_expired_replies_cannot_apply_twice() {
    let access = Access {
        trial: 1,
        branch: 2,
        reset: 3,
        binding: 4,
        grant: 5,
        membership: 6,
        actor: 7,
        delegator: 8,
        reads: [9; 32],
        rights: Rights::READ.with(Rights::PUSH),
    };
    let limits = Limits {
        excessive: LimitPolicy::Saturate,
        ..Limits::default()
    };
    let mut host = Host::new(access, limits).unwrap();
    let window = Window {
        observed_ns: 0,
        apply_ns: 0,
        until_ns: 3 * MS,
        wall_deadline_ns: 50,
        offline: false,
        release_on_miss: true,
    };
    let a = host.ask(1, [1; 32], window, access).unwrap();
    let b = host.ask(2, [2; 32], window, access).unwrap();
    let forbidden = |_| -> Result<Effect, Reason> { panic!("stale reply applied") };
    let push = Decision::Apply(Command::Impulse(0.4));
    assert!(
        host.answer(a.reply(push), 7, access, 0, 0, forbidden)
            .is_err()
    );
    assert!(
        host.answer(b.reply(push), 8, access, 0, 0, forbidden)
            .is_err()
    );
    assert_eq!(host.pending(), Some(b));
    let receipt = host
        .answer(b.reply(push), 7, access, MS, 1, |d| {
            assert_eq!(d, Decision::Apply(Command::Impulse(0.2)));
            Ok(Effect::default())
        })
        .unwrap();
    assert_eq!(receipt.reason, Reason::Saturated);
    assert_eq!(
        host.answer(b.reply(push), 7, access, MS, 2, forbidden),
        Ok(receipt)
    );
    assert_eq!(
        host.answer(b.reply(Decision::Pass), 7, access, MS, 2, forbidden),
        Err(Reason::Conflict)
    );
    assert_eq!(host.remaining(), limits.max_actions - 1);
    let c = host.ask(3, [3; 32], window, access).unwrap();
    let changed = Access {
        membership: 9,
        ..access
    };
    assert!(
        host.answer(c.reply(push), 7, changed, 2 * MS, 2, forbidden)
            .is_err()
    );
    let d = host.ask(4, [4; 32], window, access).unwrap();
    assert_eq!(host.expire(2 * MS, 50).unwrap().reason, Reason::Expired);
    assert!(!host.active());
    assert!(
        host.answer(d.reply(push), 7, access, 2 * MS, 50, forbidden)
            .is_err()
    );
}

#[test]
fn area_trial_has_a_private_memory_for_each_board_and_a_room_wide_count() {
    let trial = area_trial().unwrap();
    assert!(trial.feasible);
    assert_eq!(trial.simulated_steps, 2000);
    assert!(trial.delayed_reply_refused);
    assert_eq!(trial.first_visitor, 2);
    assert_eq!(trial.lift_actions.len(), 100);
    assert_eq!(trial.released_force_n, 0.0);
    for r in &trial.lift_actions {
        assert_eq!(r.expires_ns, Some(r.at_ns + 20 * MS));
        assert_eq!(r.measured, r.effective);
        assert_eq!(r.natural, Some(0.0));
    }
    assert_eq!(trial.brake_distance_m, 0.5);
    assert_eq!(stop_distance(2.0, 4.0, 50 * MS), Some(0.6));
}

#[test]
fn unplug_releases_immediately_and_replays_the_handover() {
    let mut trial = VisitTrial::new(Will::Welcome).unwrap();
    for i in 0..=183 {
        trial.display_at(i * SECOND / 60).unwrap();
    }
    assert_eq!(trial.now(), 3050 * MS);
    let before = trial.sample();
    assert!(before.firmware && !before.delivered);
    trial.release();
    let after = trial.sample();
    assert_eq!(after.left, before.left);
    assert!(after.delivered);
    let done = trial.finish().unwrap();
    assert!(done.visit.driver_rises_ns.contains(&(3050 * MS)));
    assert_eq!(
        done.visit.replay().unwrap().visit.samples,
        done.visit.samples
    );
}

#[test]
fn glow_is_distinct_from_current_and_late_handover_can_wait_for_low() {
    let mut plan = VisitPlan::for_will(Will::Welcome);
    plan.events = vec![
        (0, Event::Power(false)),
        (
            100 * MS,
            Event::LensGlow {
                duration_ns: 500 * MS,
            },
        ),
        (2250 * MS, Event::Enter(8)),
    ];
    let instant = VisitTrial::with_plan(Will::Welcome, plan.clone())
        .unwrap()
        .finish()
        .unwrap();
    assert!(instant.visit.driver_rises_ns.contains(&(3050 * MS)));
    assert!(
        instant
            .visit
            .samples
            .iter()
            .any(|s| { s.at_ns == 200 * MS && s.visible && !s.delivered && s.current_a == 0.0 })
    );
    plan.handover = Handover::Low;
    let low = VisitTrial::with_plan(Will::Welcome, plan)
        .unwrap()
        .finish()
        .unwrap();
    assert!(!low.visit.driver_rises_ns.contains(&(3050 * MS)));
    assert!(low.visit.driver_rises_ns.contains(&(4 * SECOND)));
}

#[test]
fn reply_messages_have_bounded_versioned_bytes() {
    let valid = Reply {
        ticket: Ticket {
            trial: u128::MAX,
            branch: 2,
            reset: 3,
            binding: 4,
            grant: 5,
            membership: 6,
            sequence: 7,
        },
        observation: [8; 32],
        decision: Decision::Apply(Command::Impulse(0.2)),
    };
    let mut bytes = valid.message().unwrap();
    assert_eq!(Reply::from_message(&bytes), Ok(valid));
    bytes[7] ^= 1;
    assert_eq!(Reply::from_message(&bytes), Err(Reason::Invalid));
    assert_eq!(Reply::from_message(&[0; 4096]), Err(Reason::Budget));
    let bad = Reply {
        decision: Decision::Apply(Command::Impulse(f64::NAN)),
        ..valid
    };
    assert!(bad.message().is_err());
}

#[test]
fn room_goals_score_the_measured_response_and_real_light() {
    for will in [
        Will::Ordinary,
        Will::Welcome,
        Will::Shy,
        Will::Playful,
        Will::Careful,
        Will::Communicating,
    ] {
        let result = room(will).unwrap();
        assert!(result.goal_met(), "{will:?}");
        assert!(result.visit.replay().unwrap().goal_met(), "{will:?}");
    }
    for will in [Will::Welcome, Will::Communicating] {
        let mut plan = VisitPlan::for_will(will);
        plan.events.insert(0, (0, Event::Power(false)));
        let result = VisitTrial::with_plan(will, plan).unwrap().finish().unwrap();
        assert_eq!(result.visit.override_edges.len(), 8);
        assert!(!result.goal_met());
    }
    let mut plan = VisitPlan::for_will(Will::Playful);
    plan.events = vec![
        (100 * MS, Event::RightImpulse(0.2)),
        (100 * MS, Event::RightImpulse(-0.2)),
    ];
    let result = VisitTrial::with_plan(Will::Playful, plan)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(result.visit.impulses, 0);
    assert!(!result.goal_met());
}

#[test]
fn handoff_has_only_one_rising_edge_and_replays_exactly() {
    let mut trial = VisitTrial::new(Will::Welcome).unwrap();
    trial.advance_to(3050 * MS).unwrap();
    trial.release();
    let saved = trial.save().unwrap();
    let result = VisitTrial::reopen(&saved).unwrap().finish().unwrap();
    assert_eq!(
        result.visit.driver_rises_ns,
        [0, 1000, 2000, 2700, 2900, 3050, 4000].map(|t| t * MS)
    );
    assert_eq!(result, trial.finish().unwrap());
    let mut plan = VisitPlan::for_will(Will::Welcome);
    plan.events.insert(0, (0, Event::Enter(1)));
    let mut trial = VisitTrial::with_plan(Will::Welcome, plan).unwrap();
    trial.release();
    let result = VisitTrial::reopen(&trial.save().unwrap())
        .unwrap()
        .finish()
        .unwrap();
    assert!(result.visit.log.is_empty());
    assert_eq!(result.visit.replay().unwrap().visit, result.visit);
}

#[test]
fn operator_capture_owns_the_driver_until_its_own_expiry() {
    let mut plan = VisitPlan::for_will(Will::Welcome);
    plan.events = vec![
        (2700 * MS, Event::Enter(8)),
        (
            2900 * MS,
            Event::ManualDriver {
                high: false,
                duration_ns: 360 * MS,
            },
        ),
        (3000 * MS, Event::FirmwarePeriod(800 * MS)),
        (3150 * MS, Event::Enter(9)),
        (
            3220 * MS,
            Event::LensGlow {
                duration_ns: 200 * MS,
            },
        ),
        (3240 * MS, Event::Release),
    ];
    let mut trial = VisitTrial::with_plan(Will::Welcome, plan).unwrap();
    trial.advance_to(3240 * MS).unwrap();
    let s = trial.sample();
    assert!(s.firmware && !s.delivered && s.visible && s.current_a == 0.0);
    let result = VisitTrial::reopen(&trial.save().unwrap())
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(
        result.visit.override_edges,
        [(2700 * MS, true), (2800 * MS, false)]
    );
    assert!(result.visit.driver_rises_ns.contains(&(3260 * MS)));
    assert!(!result.goal_met());
    assert_eq!(result, trial.finish().unwrap());
    assert_eq!(
        result.visit.replay().unwrap().visit.samples,
        result.visit.samples
    );
}

#[test]
fn replay_checks_rejected_as_well_as_accepted_receipts_and_one_frozen_reading() {
    let mut v = visit().unwrap();
    assert_eq!(v.log[0].observation, v.log[1].observation);
    v.log[0].work_j += 1.0;
    assert!(v.replay().is_err());
    let mut plan = VisitPlan::for_will(Will::Playful);
    plan.events.push((4200 * MS, Event::RightImpulse(-0.02)));
    let mut v = VisitTrial::with_plan(Will::Playful, plan)
        .unwrap()
        .finish()
        .unwrap()
        .visit;
    let last = v.log.last().unwrap();
    assert_eq!(last.reason, Reason::Cooldown);
    assert_eq!(v.replay().unwrap().visit.log, v.log);
    v.log.last_mut().unwrap().reason = Reason::Busy;
    assert!(v.replay().is_err());
}

#[test]
fn failed_motion_returns_the_branch_to_its_previous_committed_state() {
    let stiff = Pendulum {
        damping: f64::MAX,
        ..Pendulum::default()
    };
    let mut clock = SwingClock::new(stiff, Motion::default(), MS).unwrap();
    assert!(clock.advance(0.2, 2 * MS).is_err());
    assert_eq!((clock.now(), clock.motion()), (0, Motion::default()));
    clock.advance(0.0, MS).unwrap();

    let mut plan = VisitPlan::for_will(Will::Welcome);
    plan.model = stiff;
    let mut trial = VisitTrial::with_plan(Will::Welcome, plan).unwrap();
    trial.advance_to(2669 * MS).unwrap();
    let before = trial.save().unwrap();
    assert!(trial.advance_to(3 * SECOND).is_err());
    assert_eq!(trial.save().unwrap(), before);
    trial.release();
    assert!(trial.finish().unwrap().visit.log.is_empty());
}

#[test]
fn offline_wait_checks_the_whole_interval_before_advancing_a_shorter_hold() {
    let (doc, ids) = arm_mechanism();
    let mut h = Hinge::bind(
        &doc,
        &Occurrence::top(ids.arm),
        "Shoulder",
        Pendulum::default(),
        Freedom::Both,
        9,
    )
    .unwrap();
    h.act(
        &doc,
        9,
        Decision::Apply(Command::Torque {
            nm: 0.1,
            duration_ns: 10 * MS,
        }),
    )
    .unwrap();
    let req = h
        .ask(
            &doc,
            9,
            2,
            Window {
                observed_ns: 0,
                apply_ns: 20 * MS,
                until_ns: 30 * MS,
                offline: true,
                wall_deadline_ns: SECOND,
                release_on_miss: false,
            },
        )
        .unwrap();
    let saved = h.save().unwrap();
    assert!(h.advance(25 * MS).is_err());
    assert_eq!(h.save().unwrap(), saved);
    let mut fork = Hinge::reopen(&doc, 9, &saved).unwrap();
    fork.advance(20 * MS).unwrap();
    assert!(
        fork.answer(&doc, 9, h.access().actor, req.reply(Decision::Pass), 0)
            .is_err()
    );
    h.advance(20 * MS).unwrap();
    assert_eq!(h.preview(), fork.preview());
    assert_eq!(
        h.answer(&doc, 9, h.access().actor, req.reply(Decision::Pass), 0)
            .unwrap()
            .reason,
        Reason::Passed
    );
}

#[test]
fn wind_and_controller_share_one_runge_kutta_quadrature() {
    let model = Pendulum::default();
    let mut state = Motion {
        angle: -0.1,
        rate: 0.4,
    };
    let mut clock = SwingClock::new(model, state, MS).unwrap();
    let mut work = 0.0;
    for _ in 0..20 {
        work += model
            .step_metered(&mut state, 0.125 + 0.25, 0.125, MS)
            .unwrap();
    }
    assert_eq!(clock.advance_with(0.125, 0.25, 20 * MS).unwrap(), work);
    assert_eq!(clock.motion(), state);
}

#[test]
fn manual_and_welcome_reuse_one_selected_joint_without_resetting_its_cooldown() {
    let (doc, ids) = arm_mechanism();
    let original = doc.clone();
    let mut hinge = Hinge::bind(
        &doc,
        &Occurrence::top(ids.arm),
        "Shoulder",
        Pendulum::default(),
        Freedom::Both,
        1,
    )
    .unwrap();
    let manual = hinge.access();
    let first = hinge
        .act(&doc, 1, Decision::Apply(Command::Impulse(0.1)))
        .unwrap();
    assert!(first.accepted);
    assert_eq!(first.measured, Some(0.1));
    hinge.advance(49 * MS).unwrap();
    let before = hinge.preview();

    hinge.switch(&doc, 2, Freedom::Impulse).unwrap();
    let rule = hinge.access();
    assert_ne!(manual.actor, rule.actor);
    assert_eq!(manual.reads, rule.reads);
    assert_eq!(manual.membership, rule.membership);
    assert_eq!(hinge.preview().motion, before.motion);
    assert_eq!(hinge.preview().last_push_ns, Some(0));
    assert_eq!(hinge.welcome(&doc, 2, true).unwrap().reason, Reason::Passed);
    assert_eq!(hinge.preview().motion, before.motion);
    hinge.advance(5 * SECOND - before.at_ns).unwrap();
    let rate = hinge.preview().motion.rate;
    let welcomed = hinge.welcome(&doc, 2, true).unwrap();
    assert!(welcomed.accepted);
    assert!((hinge.preview().motion.rate - rate - 0.2).abs() < 1e-12);

    let motion = hinge.preview().motion;
    hinge.switch(&doc, 3, Freedom::Both).unwrap();
    let again = hinge
        .act(&doc, 3, Decision::Apply(Command::Impulse(0.1)))
        .unwrap();
    assert_eq!(again.reason, Reason::Cooldown);
    assert_eq!(hinge.preview().motion, motion);
    assert_eq!(hinge.preview().last_push_ns, Some(5 * SECOND));
    assert_eq!(doc, original);
}

#[test]
fn an_old_sender_cannot_cancel_a_fresh_hinge_role() {
    let (doc, ids) = arm_mechanism();
    let mut h = Hinge::bind(
        &doc,
        &Occurrence::top(ids.arm),
        "Shoulder",
        Pendulum::default(),
        Freedom::Impulse,
        1,
    )
    .unwrap();
    let old = h.ask(&doc, 1, 1, Window::local(0).unwrap()).unwrap();
    let sender = h.access().actor;
    assert!(h.switch(&doc, 1, Freedom::Torque).is_err());
    h.switch(&doc, 2, Freedom::Torque).unwrap();
    let req = h.ask(&doc, 2, 2, Window::local(0).unwrap()).unwrap();
    assert_ne!(req.ticket.binding, old.ticket.binding);
    assert!(
        h.answer(
            &doc,
            1,
            sender,
            old.reply(Decision::Apply(Command::Impulse(0.2))),
            0
        )
        .is_err()
    );
    let hold = Command::Torque {
        nm: 0.2,
        duration_ns: 20 * MS,
    };
    assert!(
        h.answer(
            &doc,
            2,
            h.access().actor,
            req.reply(Decision::Apply(hold)),
            0
        )
        .unwrap()
        .accepted
    );
    h.advance(10 * MS).unwrap();
    let before = h.preview();
    h.switch(&doc, 3, Freedom::Observe).unwrap();
    assert_eq!(h.preview().motion, before.motion);
    assert_eq!(h.preview().torque_nm, None);
    assert_eq!(h.preview().absolute_work_j, before.absolute_work_j);
    assert_eq!(h.welcome(&doc, 3, true).unwrap().reason, Reason::Forbidden);
}

#[test]
fn a_fixed_stop_refuses_an_outward_impulse_without_charging_fictitious_travel() {
    let model = Pendulum {
        gravity: 0.0,
        ..Pendulum::default()
    };
    let mut at_stop = SwingClock::at(model, Motion::default(), MS, 0, Some([-1.0, 0.0])).unwrap();
    assert!(at_stop.impulse(0.2).is_err());
    assert_eq!(at_stop.advance(0.5, 20 * MS).unwrap(), 0.0);
    assert_eq!(at_stop.motion(), Motion::default());
    assert!(at_stop.impulse(-0.2).is_ok());
}

#[test]
fn exiting_one_board_releases_only_its_own_lift() {
    use lince_dynamics::geom::Frame;
    use membership::{
        Arbiter, Candidate, Channel, Claim, Group, Permission, Revisions, Selection, Subject,
        Transition, Volume,
    };

    let mut cohort = Cohort::new(
        Access {
            trial: 1,
            branch: 1,
            reset: 1,
            binding: 1,
            grant: 1,
            membership: 1,
            actor: 1,
            delegator: 2,
            reads: [10; 32],
            rights: Rights::READ.with(Rights::LIFT),
        },
        Retention::Forget,
    )
    .unwrap();
    let mut boards = [1, 2].map(|id| Candidate {
        subject: Subject { id, incarnation: 1 },
        point_m: [0.0; 3],
        listed: true,
        excluded: false,
        permission: Permission::Granted,
    });
    let volume = Volume {
        frame: Frame::new([0.0; 2], 0.0),
        z_m: 0.0,
        half_m: [1.0; 3],
        margin_m: 0.02,
    };
    let revision = |geometry| Revisions {
        geometry,
        role: 1,
        filter: 1,
        permission: 1,
    };
    cohort
        .update(0, revision(1), volume, Selection::Inside, &boards)
        .unwrap();
    let channels = boards.map(|b| Channel {
        subject: b.subject,
        port: 0,
    });
    let mut groups = channels.map(|channel| {
        let a = cohort.host(channel.subject).unwrap().access();
        Group {
            claim: Claim {
                binding: a.binding,
                generation: a.membership,
                priority: 1,
                until_ns: 20 * MS,
                preemptible: true,
            },
            channels: vec![channel],
        }
    });
    let mut arbiter = Arbiter::default();
    let mut budget = 2;
    arbiter
        .resolve(
            0,
            |c, claim| c.port == 0 && cohort.owns_claim(c.subject, claim),
            &mut groups,
            &mut budget,
        )
        .unwrap();
    assert_eq!(budget, 0);
    let other = arbiter.owner(channels[1]).unwrap();
    boards[0].point_m[0] = 1.2;
    let changes = cohort
        .update(10 * MS, revision(2), volume, Selection::Inside, &boards)
        .unwrap();
    for c in changes
        .into_iter()
        .filter(|c| c.transition == Transition::Exit)
    {
        arbiter.release(cohort.member_binding(c.subject, c.generation));
    }
    assert_eq!(arbiter.owner(channels[0]), None);
    assert_eq!(arbiter.owner(channels[1]), Some(other));
}
