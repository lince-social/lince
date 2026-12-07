//! The physics thread: parked at rest, snapshots with velocities, leaving rest announced, the
//! settled snapshot always delivered, batches placed in one snapshot, a live run replayed bit for
//! bit (`02f` §12.2, `04c` C10, Y2, Y3).

use lince_dynamics::{
    AreaSpec, BodySpec, Config, DynCmd, DynContentEvent, DynEvent, Force, ForceKind, ForceLaw,
    GraphLayout, Links, Pose, PoseSnapshot, Reach, RecordSet, Row, Shape, WorldSettings,
    local_links, replay, spawn,
};
use lince_wire::ThreadStats;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn send_world(cmd: &mut lince_wire::Sender<DynCmd>, n: u32) {
    cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings::default(),
    });
    for i in 0..n {
        cmd.send(DynCmd::AddBody {
            world: 1,
            row: i,
            body: BodySpec::card(i as f64 * 400.0, 0.0, 280.0, 112.0),
        });
    }
}

/// Takes snapshots until one is settled, or the deadline.
fn until_settled(reader: &mut lince_wire::SnapshotReader, secs: f64) -> Vec<PoseSnapshot> {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    let mut seen = Vec::new();
    while Instant::now() < end {
        if let Some(s) = reader.take() {
            let done = s.settled;
            seen.push(*s);
            if done {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    seen
}

#[test]
fn a_world_at_rest_parks_the_thread_with_no_timer() {
    let (mut links, mut ends) = local_links();
    let stats = Arc::new(ThreadStats::default());
    links.stats = Some(stats.clone());
    let h = spawn(Config::default(), links);
    send_world(&mut ends.cmd, 5);
    let snaps = until_settled(&mut ends.snapshots, 5.0);
    assert!(snaps.last().is_some_and(|s| s.settled), "the world settled");
    std::thread::sleep(Duration::from_millis(50));
    let (wakes, work) = (
        stats.wakes.load(std::sync::atomic::Ordering::Relaxed),
        stats.work.load(std::sync::atomic::Ordering::Relaxed),
    );
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        stats.wakes.load(std::sync::atomic::Ordering::Relaxed),
        wakes,
        "no wake-up while at rest"
    );
    assert_eq!(
        stats.work.load(std::sync::atomic::Ordering::Relaxed),
        work,
        "no turn while at rest"
    );
    assert!(
        ends.snapshots.take().is_none(),
        "nothing published while at rest"
    );
    ends.cmd.send(DynCmd::Stop);
    let report = h.join().unwrap();
    assert!(report.steps > 0 && report.late_ticks == 0, "{report:?}");
}

#[test]
fn a_drag_publishes_velocities_and_leaving_rest_is_announced() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    send_world(&mut ends.cmd, 3);
    until_settled(&mut ends.snapshots, 5.0);
    // Coming to rest is announced in the turn that published the settled snapshot: let it land
    // before the ring is emptied.
    std::thread::sleep(Duration::from_millis(50));
    while ends.stage.recv().is_some() {}
    ends.cmd.send(DynCmd::Hold {
        row: 0,
        target: Pose::flat(0.0, 0.0),
    });
    let mut moving = false;
    for k in 1..=30 {
        ends.cmd.send(DynCmd::Hold {
            row: 0,
            target: Pose::flat(0.0, k as f64 * 15.0),
        });
        std::thread::sleep(Duration::from_millis(8));
        if let Some(s) = ends.snapshots.take() {
            assert!(
                s.poses.windows(2).all(|w| w[0].0 < w[1].0),
                "ascending rows"
            );
            if s.poses.iter().any(|(r, _, v)| *r == 0 && v.lin[1] > 100.0) {
                moving = true;
            }
            ends.snapshots.give_back(s);
        }
    }
    assert!(moving, "the held card's velocity is published");
    assert_eq!(
        ends.stage.recv(),
        Some(DynEvent::Awake),
        "leaving rest comes first"
    );
    ends.cmd.send(DynCmd::Release { row: 0 });
    let snaps = until_settled(&mut ends.snapshots, 10.0);
    let last = snaps.last().expect("snapshots");
    assert!(last.settled);
    ends.cmd.send(DynCmd::Stop);
    let report = h.join().unwrap();
    let fin = &report.final_poses[0].2;
    let card0 = fin.iter().find(|e| e.0 == 0).unwrap();
    assert!(
        card0.1.pos[1] > 400.0,
        "the card was carried and thrown: {:?}",
        card0.1.pos
    );
}

#[test]
fn coming_back_to_rest_is_announced_once_after_the_settled_snapshot() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    send_world(&mut ends.cmd, 3);
    until_settled(&mut ends.snapshots, 5.0);
    std::thread::sleep(Duration::from_millis(50));
    while ends.stage.recv().is_some() {}
    // Thrown, then left to settle.
    for k in 0..=20 {
        ends.cmd.send(DynCmd::Hold {
            row: 0,
            target: Pose::flat(0.0, k as f64 * 15.0),
        });
        std::thread::sleep(Duration::from_millis(8));
    }
    ends.cmd.send(DynCmd::Release { row: 0 });
    let snaps = until_settled(&mut ends.snapshots, 10.0);
    assert!(snaps.last().is_some_and(|s| s.settled), "it settled again");
    // The event is sent in the turn that published the settled snapshot.
    std::thread::sleep(Duration::from_millis(50));
    let mut events = Vec::new();
    while let Some(e) = ends.stage.recv() {
        events.push(e);
    }
    let awake = events.iter().position(|e| *e == DynEvent::Awake);
    let settled: Vec<usize> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| **e == DynEvent::Settled)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(settled.len(), 1, "one announcement of rest: {events:?}");
    assert!(
        awake.is_some_and(|a| a < settled[0]),
        "leaving rest, then coming back to it: {events:?}"
    );
    // At rest the thread says nothing more.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(ends.stage.recv(), None, "nothing while at rest");
    ends.cmd.send(DynCmd::Stop);
    h.join().unwrap();
}

#[test]
fn a_reader_that_never_looks_still_gets_every_change_and_the_settled_state() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    send_world(&mut ends.cmd, 6);
    for i in 0..6u32 {
        ends.cmd.send(DynCmd::Move {
            row: i,
            pose: Pose::flat(i as f64 * 400.0, 0.0),
        });
    }
    std::thread::sleep(Duration::from_millis(1_500));
    let s = until_settled(&mut ends.snapshots, 5.0);
    let last = s.last().expect("a snapshot");
    assert!(last.settled, "the newest is the settled one");
    let rows: Vec<Row> = last.poses.iter().map(|e| e.0).collect();
    assert_eq!(
        rows,
        (0..6).collect::<Vec<_>>(),
        "every body that moved since the reader last looked"
    );
    ends.cmd.send(DynCmd::Stop);
    let report = h.join().unwrap();
    assert!(report.reclaimed > 0, "snapshots were taken back and merged");
    for (row, pose, _) in &report.final_poses[0].2 {
        let seen = last.poses.iter().find(|e| e.0 == *row).unwrap();
        assert_eq!(
            seen.1.pos, pose.pos,
            "row {row}: the settled snapshot holds the final pose"
        );
    }
}

#[test]
fn a_batch_is_placed_in_one_snapshot() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    ends.cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings::default(),
    });
    let mut a = AreaSpec::rect([0.0, 0.0], [600.0, 600.0]);
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Simple,
        strength: 300.0,
        target: None,
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order(0..100)));
    ends.cmd.send(DynCmd::SetArea {
        world: 1,
        area: 1,
        spec: Box::new(a),
    });
    let bodies: Vec<(Row, BodySpec)> = (0..10u32)
        .map(|i| {
            let mut s = BodySpec::card(200.0 + i as f64 * 7.0, i as f64 * 11.0, 280.0, 112.0);
            s.record = Some(i as u64);
            (50 + i, s)
        })
        .collect();
    ends.cmd.send(DynCmd::SettleBatch {
        world: 1,
        batch: 4,
        bodies,
        ticks: 240,
    });
    let end = Instant::now() + Duration::from_secs(10);
    let mut placed = None;
    while placed.is_none() && Instant::now() < end {
        while let Some(e) = ends.stage.recv() {
            if let DynEvent::Placed { batch: 4, rows } = e {
                placed = Some(rows);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let rows = placed.expect("the batch was placed");
    assert_eq!(&*rows, &(50..60).collect::<Vec<Row>>()[..]);
    let mut seen = std::collections::BTreeSet::new();
    for s in until_settled(&mut ends.snapshots, 5.0) {
        seen.extend(s.poses.iter().map(|e| e.0));
    }
    assert!(
        (50..60).all(|r| seen.contains(&r)),
        "the placed cards' poses were published"
    );
    let mut content = Vec::new();
    while let Some(e) = ends.content.recv() {
        content.push(e);
    }
    assert!(
        content
            .iter()
            .any(|e| matches!(e, DynContentEvent::BatchPlaced { batch: 4, .. }))
    );
    ends.cmd.send(DynCmd::Stop);
    h.join().unwrap();
}

#[test]
fn a_live_run_replays_bit_for_bit() {
    let (links, mut ends) = local_links();
    let h = spawn(
        Config {
            record_log: true,
            ..Config::default()
        },
        links,
    );
    ends.cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings::default(),
    });
    let mut g = AreaSpec::rect([0.0, 0.0], [3_000.0, 3_000.0]);
    g.graph = Some(GraphLayout::default());
    ends.cmd.send(DynCmd::SetArea {
        world: 1,
        area: 1,
        spec: Box::new(g),
    });
    for i in 0..30u32 {
        ends.cmd.send(DynCmd::AddBody {
            world: 1,
            row: i,
            body: BodySpec::card((i % 6) as f64 * 300.0, (i / 6) as f64 * 150.0, 280.0, 112.0),
        });
    }
    ends.cmd.send(DynCmd::SetLinks {
        world: 1,
        links: (0..29u32).map(|i| (i, i + 1)).collect::<Vec<_>>().into(),
    });
    std::thread::sleep(Duration::from_millis(150));
    ends.cmd.send(DynCmd::Hold {
        row: 3,
        target: Pose::flat(0.0, -500.0),
    });
    for k in 0..20 {
        ends.cmd.send(DynCmd::Hold {
            row: 3,
            target: Pose::flat(k as f64 * 40.0, -500.0),
        });
        std::thread::sleep(Duration::from_millis(9));
    }
    ends.cmd.send(DynCmd::Release { row: 3 });
    std::thread::sleep(Duration::from_millis(300));
    ends.cmd.send(DynCmd::Stop);
    let report = h.join().unwrap();
    let log = &report.logs[0];
    let again = replay(log);
    let mut poses = Vec::new();
    again.all_poses(&mut poses);
    let live = &report.final_poses[0];
    assert_eq!(again.tick(), live.1);
    assert_eq!(poses.len(), live.2.len());
    for (a, b) in poses.iter().zip(&live.2) {
        assert_eq!(a.0, b.0);
        assert_eq!(
            a.1.pos.map(f64::to_bits),
            b.1.pos.map(f64::to_bits),
            "row {}",
            a.0
        );
        assert_eq!(
            a.2.lin.map(f32::to_bits),
            b.2.lin.map(f32::to_bits),
            "row {}",
            a.0
        );
    }
}

#[test]
fn the_rings_of_wire_drive_the_thread() {
    let (mut stage, _content, dynamics) = lince_wire::channels().unwrap();
    let h = spawn(Config::default(), Links::from_wire(dynamics));
    stage.dyn_cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings::default(),
    });
    stage.dyn_cmd.send(DynCmd::AddBody {
        world: 1,
        row: 0,
        body: BodySpec::card(0.0, 0.0, 280.0, 112.0),
    });
    let end = Instant::now() + Duration::from_secs(5);
    let mut settled = false;
    while !settled && Instant::now() < end {
        if let Some(s) = stage.snapshots.take() {
            settled = s.settled;
            stage.snapshots.give_back(s);
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(settled);
    stage.dyn_cmd.send(DynCmd::Stop);
    h.join().unwrap();
}

#[test]
fn static_colliders_reach_their_world_through_the_wire() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    ends.cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings {
            spatial: true,
            gravity: [0.0, 0.0, -2_000.0],
            ..WorldSettings::default()
        },
    });
    let floor = lince_dynamics::StaticShape::Box {
        centre: [0.0, 0.0, -50.0],
        rot: [0.0, 0.0, 0.0, 1.0],
        half: [500.0, 500.0, 50.0],
    };
    ends.cmd.send(DynCmd::SetStatic {
        world: 1,
        id: 1,
        shape: Some(Arc::new(floor)),
    });
    let body = BodySpec {
        pose: Pose {
            pos: [0.0, 0.0, 120.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            scale: 1.0,
        },
        ..BodySpec::card(0.0, 0.0, 280.0, 112.0)
    };
    ends.cmd.send(DynCmd::AddBody {
        world: 1,
        row: 1,
        body,
    });
    ends.cmd.flush();
    let snaps = until_settled(&mut ends.snapshots, 10.0);
    assert!(
        snaps.last().is_some_and(|s| s.settled),
        "the card came to rest"
    );
    let z = snaps
        .iter()
        .rev()
        .find_map(|s| s.poses.iter().find(|e| e.0 == 1).map(|e| e.1.pos[2]))
        .expect("the card's pose");
    assert!(
        (z - 8.0).abs() < 1.5,
        "on the floor's top, not fallen through: {z}"
    );
    ends.cmd.send(DynCmd::Stop);
    ends.cmd.flush();
    h.join().unwrap();
}

/// A body dropped while it moves: Dynamics says so (`DynEvent::Removed`, shell's DS-67) after the
/// first snapshot published once it went, and no snapshot taken after the event names its row
/// until a body is added at the row again.
#[test]
fn a_removed_body_is_announced_and_no_later_snapshot_names_its_row() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    send_world(&mut ends.cmd, 3);
    until_settled(&mut ends.snapshots, 5.0);
    while ends.stage.recv().is_some() {}
    let mut k = 0u32;
    let carry = |cmd: &mut lince_wire::Sender<DynCmd>, k: &mut u32| {
        *k += 1;
        cmd.send(DynCmd::Hold {
            row: 0,
            target: Pose::flat(0.0, *k as f64 * 10.0),
        });
        cmd.send(DynCmd::Hold {
            row: 1,
            target: Pose::flat(400.0, *k as f64 * 10.0),
        });
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        carry(&mut ends.cmd, &mut k);
        std::thread::sleep(Duration::from_millis(8));
        if let Some(s) = ends.snapshots.take() {
            let named = s.poses.iter().any(|e| e.0 == 1);
            ends.snapshots.give_back(s);
            if named {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "card 1 is in the snapshots while carried"
        );
    }
    ends.cmd.send(DynCmd::RemoveBody { row: 1 });
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut announced = false;
    let mut after = 0;
    while after < 20 {
        k += 1;
        ends.cmd.send(DynCmd::Hold {
            row: 0,
            target: Pose::flat(0.0, k as f64 * 10.0),
        });
        std::thread::sleep(Duration::from_millis(8));
        while let Some(e) = ends.stage.recv() {
            if let DynEvent::Removed { rows } = e {
                assert_eq!(&*rows, &[1]);
                announced = true;
            }
        }
        if let Some(s) = ends.snapshots.take() {
            if announced {
                assert!(
                    !s.poses.iter().any(|e| e.0 == 1),
                    "a snapshot taken after the event names the removed row: {:?}",
                    s.poses
                );
                after += 1;
            }
            ends.snapshots.give_back(s);
        }
        assert!(
            Instant::now() < deadline,
            "announced, then snapshots without the row (announced {announced}, {after} after)"
        );
    }
    ends.cmd.send(DynCmd::AddBody {
        world: 1,
        row: 1,
        body: BodySpec::card(400.0, 800.0, 280.0, 112.0),
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        k += 1;
        ends.cmd.send(DynCmd::Hold {
            row: 0,
            target: Pose::flat(0.0, k as f64 * 10.0),
        });
        std::thread::sleep(Duration::from_millis(8));
        if let Some(s) = ends.snapshots.take() {
            let named = s.poses.iter().any(|e| e.0 == 1);
            ends.snapshots.give_back(s);
            if named {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the new body at the row is in the snapshots"
        );
    }
    ends.cmd.send(DynCmd::Stop);
    h.join().unwrap();
}

/// The Showoff's playground on the thread (`tests/showoff.rs`): a circle Area 500 across at
/// (620, 350) that attracts Records 1–3 within the circle, and the three pebbles (rows 1–3, each
/// showing its Record) where the old interface placed them.
fn send_playground(cmd: &mut lince_wire::Sender<DynCmd>) {
    cmd.send(DynCmd::World {
        world: 1,
        settings: WorldSettings::default(),
    });
    let mut a = AreaSpec::rect([620.0, 350.0], [250.0, 250.0]);
    a.shape = Shape::Ellipse {
        half: [250.0, 250.0],
    };
    a.reach = Reach::Shape { radius: 0.0 };
    a.forces.push(Force {
        kind: ForceKind::Attract,
        law: ForceLaw::Simple,
        strength: 180.0,
        target: None,
    });
    a.selector = Some(Arc::new(RecordSet::from_query_order([1, 2, 3])));
    cmd.send(DynCmd::SetArea {
        world: 1,
        area: 1,
        spec: Box::new(a),
    });
    for (i, p) in [[435.0, 270.0], [800.0, 300.0], [590.0, 475.0]]
        .iter()
        .enumerate()
    {
        let mut s = BodySpec::card(p[0], p[1], 144.0, 96.0);
        s.record = Some(i as u64 + 1);
        cmd.send(DynCmd::AddBody {
            world: 1,
            row: i as Row + 1,
            body: s,
        });
    }
}

/// Where `row` was last published in `snaps`, if it was.
fn last_at(snaps: &[PoseSnapshot], row: Row) -> Option<[f64; 3]> {
    snaps
        .iter()
        .rev()
        .find_map(|s| s.poses.iter().find(|e| e.0 == row).map(|e| e.1.pos))
}

/// Holds `row` at `from` and carries it 50 units up in ten steps, as a pointer does, then holds it
/// still for 80 ms (the driver's `right-drag`: four frames) and lets it go, so it is not thrown;
/// where it was let go.
fn push_up(cmd: &mut lince_wire::Sender<DynCmd>, row: Row, from: [f64; 3]) -> [f64; 2] {
    let mut at = [from[0], from[1]];
    cmd.send(DynCmd::Hold {
        row,
        target: Pose::flat(at[0], at[1]),
    });
    for _ in 0..10 {
        at[1] -= 5.0;
        std::thread::sleep(Duration::from_millis(8));
        cmd.send(DynCmd::Hold {
            row,
            target: Pose::flat(at[0], at[1]),
        });
    }
    std::thread::sleep(Duration::from_millis(80));
    cmd.send(DynCmd::Release { row });
    at
}

/// How far `at` lies from where a pebble was let go, units.
fn gone(at: [f64; 3], from: [f64; 2]) -> f64 {
    (at[0] - from[0]).hypot(at[1] - from[1])
}

/// Stage 005a's queued physics toggle: the playground's pebble pushed up and let go without a throw
/// is pulled on by the Area (until its neighbours stop it) before the workspace's physics is
/// turned off and on again, and after.
#[test]
fn physics_turned_off_and_on_again_still_moves_a_pushed_pebble() {
    let (links, mut ends) = local_links();
    let h = spawn(Config::default(), links);
    send_playground(&mut ends.cmd);
    let snaps = until_settled(&mut ends.snapshots, 30.0);
    assert!(
        snaps.last().is_some_and(|s| s.settled),
        "the pebbles settled"
    );
    let rest = last_at(&snaps, 2).expect("pebble 2 published");
    let pushed = push_up(&mut ends.cmd, 2, rest);
    let snaps = until_settled(&mut ends.snapshots, 30.0);
    assert!(
        snaps.last().is_some_and(|s| s.settled),
        "settled after the push"
    );
    let back = last_at(&snaps, 2).expect("pebble 2 moved");
    assert!(
        gone(back, pushed) > 5.0,
        "before the toggle pebble 2 moves on: let go at {pushed:?}, rests at {back:?}"
    );
    for physics in [false, true] {
        ends.cmd.send(DynCmd::World {
            world: 1,
            settings: WorldSettings {
                physics,
                ..WorldSettings::default()
            },
        });
        std::thread::sleep(Duration::from_millis(100));
    }
    while ends.snapshots.take().is_some() {}
    let pushed = push_up(&mut ends.cmd, 2, back);
    let snaps = until_settled(&mut ends.snapshots, 30.0);
    assert!(
        snaps.last().is_some_and(|s| s.settled),
        "settled after the second push"
    );
    ends.cmd.send(DynCmd::Stop);
    let report = h.join().unwrap();
    let fin = report.final_poses[0]
        .2
        .iter()
        .find(|e| e.0 == 2)
        .map(|e| e.1.pos)
        .expect("pebble 2 at the end");
    assert!(
        gone(fin, pushed) > 5.0,
        "after off and on pebble 2 moves on: let go at {pushed:?}, rests at {fin:?} \
         (last published {:?})",
        last_at(&snaps, 2)
    );
}
