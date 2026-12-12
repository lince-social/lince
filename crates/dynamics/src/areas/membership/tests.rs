use super::*;

fn volume(x: f64) -> Volume {
    Volume {
        frame: Frame::new([x, 0.0], 0.0),
        z_m: 0.0,
        half_m: [1.0; 3],
        margin_m: 0.02,
    }
}

fn revision(geometry: u64) -> Revisions {
    Revisions {
        geometry,
        filter: 1,
        role: 1,
        permission: 1,
    }
}

fn candidate(id: u128, x: f64) -> Candidate {
    Candidate {
        subject: Subject { id, incarnation: 1 },
        point_m: [x, 0.0, 0.0],
        listed: id != 2,
        excluded: id == 3,
        permission: Permission::Granted,
    }
}

#[test]
fn four_modes_immune_last_and_input_order_independent() {
    let [a, b, c] = [candidate(1, -2.0), candidate(2, 0.0), candidate(3, 0.9)];
    for (mode, expected) in [
        (Selection::Listed, vec![1]),
        (Selection::Inside, vec![2]),
        (Selection::Both, vec![]),
        (Selection::Either, vec![1, 2]),
    ] {
        let mut left = Tracker::default();
        let mut right = Tracker::default();
        let changes = left
            .update(0, revision(1), volume(0.0), mode, &[a, b, c])
            .unwrap();
        assert_eq!(
            changes,
            right
                .update(0, revision(1), volume(0.0), mode, &[c, b, a])
                .unwrap()
        );
        assert_eq!(
            changes.iter().map(|c| c.subject.id).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(left.status(c.subject), Some(Status::Excluded));
        assert!(
            left.update(0, revision(1), volume(0.0), mode, &[a, b, c])
                .unwrap()
                .is_empty()
        );
        assert_eq!(left.visited, 0);
    }
}

#[test]
fn crossing_boundary_hysteresis_deletion_and_new_incarnation() {
    let mut t = Tracker::default();
    let mut a = candidate(1, -2.0);
    let update = |t: &mut Tracker, tick, x, c| {
        t.update(tick, revision(tick), volume(x), Selection::Inside, &[c])
            .unwrap()
    };
    assert!(update(&mut t, 1, 0.0, a).is_empty());
    let entered = update(&mut t, 2, -2.0, a);
    assert_eq!(entered[0].cause, Cause::Boundary);
    let generation = t.generation(a.subject).unwrap();
    a.point_m[0] = -0.99;
    assert_eq!(update(&mut t, 3, -2.0, a)[0].transition, Transition::Stay);
    a.point_m[0] = -0.97;
    assert_eq!(update(&mut t, 4, -2.0, a)[0].transition, Transition::Exit);
    assert_eq!(t.generation(a.subject), None);
    a.point_m[0] = -2.0;
    assert!(update(&mut t, 5, -2.0, a)[0].generation > generation);
    a.subject.incarnation += 1;
    let change = update(&mut t, 6, -2.0, a);
    assert_eq!(change[0].cause, Cause::Deletion);
    assert_eq!(change[1].transition, Transition::Enter);
    a.permission = Permission::Pending;
    assert_eq!(update(&mut t, 7, -2.0, a)[0].cause, Cause::Grant);
    assert_eq!(t.status(a.subject), Some(Status::Pending));
}

#[test]
fn a_swept_visit_records_both_events_without_an_active_lease() {
    let mut t = Tracker::default();
    t.update(
        0,
        revision(1),
        volume(0.0),
        Selection::Inside,
        &[candidate(2, -2.0)],
    )
    .unwrap();
    let b = candidate(2, 2.0);
    let changes = t
        .update(4000, revision(2), volume(0.0), Selection::Inside, &[b])
        .unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].at_ns, 1020);
    assert_eq!(changes[1].at_ns, 3020);
    assert!(changes.iter().all(|c| c.transient));
    assert_eq!(t.generation(b.subject), None);
}

#[test]
fn additive_then_aggregate_norm_and_conservative_fluid() {
    let mut forces = [(20, [0.0, -3.0, 0.0], 5.0), (10, [0.0, 4.0, 0.0], 5.0)];
    let (sum, bounded) = combine(&mut forces, 2.0).unwrap();
    assert_eq!(sum, [0.0, 1.0, 0.0]);
    assert_eq!(sum, bounded);
    assert_eq!(forces[0].0, 10);
    let (_, bounded) = combine(&mut [(1, [3.0, 4.0, 0.0], 5.0)], 2.0).unwrap();
    assert!((bounded[0] - 1.2).abs() < 1e-14);
    assert!((buoyancy(&[(1000.0, 0.001), (1200.0, 0.001)]).unwrap() - 21.582).abs() < 1e-12);
    let mut reaction = 0.0;
    assert_eq!(drag(4.0, 0.25, 0.0, true, Some(&mut reaction)), Ok(0.0));
    assert_eq!(drag(4.0, 0.25, 2.0, true, Some(&mut reaction)), Ok(-2.0));
    assert_eq!(reaction, 2.0);
    assert!(drag(3.0, 0.5, 1.0, true, None).is_err());
    let (mut rho, mut tank) = (1000.0, 1.0);
    assert!(exchange_mass(0.01, &mut rho, 1200.0, &mut tank).is_err());
    assert_eq!((rho, tank), (1000.0, 1.0));
    exchange_mass(0.005, &mut rho, 1200.0, &mut tank).unwrap();
    assert_eq!((rho, tank), (1200.0, 0.0));
}

#[test]
fn simultaneous_latches_reserve_together_then_expire_before_renewal() {
    let mut a = Arbiter::default();
    let mut budget = 10;
    let channel = |id| Channel {
        subject: candidate(id, 0.0).subject,
        port: 0,
    };
    let group = |id, channels| Group {
        claim: Claim {
            binding: id,
            generation: 1,
            priority: id as i32,
            until_ns: 100 + id,
            preemptible: false,
        },
        channels,
    };
    a.resolve(
        0,
        |_, _| true,
        &mut [group(1, vec![channel(2)])],
        &mut budget,
    )
    .unwrap();
    let mut both = [group(2, vec![channel(1), channel(2)])];
    assert_eq!(
        a.resolve(1, |_, _| true, &mut both, &mut budget).unwrap(),
        vec![(2, false)]
    );
    assert_eq!(a.owner(channel(1)), None);
    assert_eq!(budget, 9);
    assert_eq!(
        a.resolve(101, |_, _| true, &mut both, &mut budget).unwrap(),
        vec![(2, true)]
    );
    assert_eq!(budget, 7);
    a.release(2);
    assert_eq!(a.owner(channel(2)), None);
}

#[test]
fn local_index_tracks_a_full_scan_across_motion_and_deletion() {
    let mut index = Index::default();
    let mut full = Tracker::default();
    let mut points: Vec<_> = (0..2000)
        .map(|i| candidate(i + 10, i as f64 - 1000.0))
        .collect();
    for &p in &points {
        index.upsert(p).unwrap();
    }
    for tick in 1..16 {
        if tick == 2 {
            points[0].point_m[0] = 20.0;
            index.upsert(points[0]).unwrap();
        }
        if tick == 3 {
            let p = points.remove(1002);
            index.remove(p.subject);
        }
        let region = volume(tick as f64 * 0.4);
        let changes = index
            .update(tick * 10_000, revision(tick), region, Selection::Inside)
            .unwrap();
        let expected = full
            .update(
                tick * 10_000,
                revision(tick),
                region,
                Selection::Inside,
                &points,
            )
            .unwrap();
        assert_eq!(changes, expected);
        assert!(index.tracker().visited < 10);
    }
}

#[test]
fn stationary_regrant_rotates_generation_and_retires_old_leases_first() {
    let mut t = Tracker::default();
    let b = candidate(2, 0.0);
    let mode = Selection::Inside;
    let initial = t.update(0, revision(1), volume(0.0), mode, &[b]).unwrap();
    let renewed = Revisions {
        permission: 2,
        ..revision(1)
    };
    let changes = t.update(0, renewed, volume(0.0), mode, &[b]).unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].transition, Transition::Exit);
    assert_eq!(changes[0].generation, initial[0].generation);
    assert_eq!(changes[1].transition, Transition::Enter);
    assert!(changes[1].generation > changes[0].generation);
    assert_eq!(changes[1].cause, Cause::Grant);
    let revoked = Candidate {
        permission: Permission::Unavailable,
        ..b
    };
    assert!(t.update(1, renewed, volume(0.0), mode, &[revoked]).is_err());
    let withdrawn = Revisions {
        permission: 3,
        ..renewed
    };
    let changes = t
        .update(1, withdrawn, volume(0.0), mode, &[revoked])
        .unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].transition, Transition::Exit);
    assert_eq!(t.status(b.subject), Some(Status::Unavailable));
}

#[test]
fn cached_dwell_does_not_backdate_the_next_crossing() {
    let mut index = Index::default();
    let b = candidate(2, -2.0);
    index.upsert(b).unwrap();
    let mode = Selection::Inside;
    assert!(
        index
            .update(0, revision(1), volume(0.0), mode)
            .unwrap()
            .is_empty()
    );
    assert!(
        index
            .update(10_000, revision(1), volume(0.0), mode)
            .unwrap()
            .is_empty()
    );
    index.upsert(candidate(2, 2.0)).unwrap();
    let changes = index
        .update(14_000, revision(2), volume(0.0), mode)
        .unwrap();
    assert_eq!(
        changes.iter().map(|c| c.at_ns).collect::<Vec<_>>(),
        [11_020, 13_020]
    );
    assert!(changes.iter().all(|c| c.transient));
}
