use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{
    Arrangement, BodyKind, ContentEnds, CursorShape, DynCmd, DynEvent, DynamicsEnds, EdgeSpec,
    GraphLayout, HitMap, HitRegion, ItemId, ItemUpdate, NO_GROUP, NodeRef, ShellRequest, SpawnMode,
    SpawnRow, StyleId, Txn, UiEvent, Vel, button, hit_flags,
};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);

fn start() -> (StageHandle, ContentEnds, DynamicsEnds, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    let (stage, _grants, owner) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        s.add_item(
            ws,
            Pose::flat(0.0, 0.0),
            [1_000.0, 1_000.0, 0.0],
            0xFF10_1010,
            Authority::Authored,
        )
        .expect("owner")
    })
    .expect("stage");
    (stage, content, dynamics, owner)
}

fn send(content: &mut ContentEnds, turn: u64, f: impl FnOnce(&mut Txn)) {
    let mut txn = Box::new(Txn {
        turn,
        ..Default::default()
    });
    f(&mut txn);
    content.txn_tx.send(txn);
    content.txn_tx.flush();
}

fn row(key: u64) -> SpawnRow {
    SpawnRow {
        key,
        record: 1_000 + key,
        order: key as u32,
        group: [NO_GROUP, NO_GROUP],
        size: [280.0, 112.0],
        title: "card".into(),
        colour: 0xFF30_3030,
    }
}

fn commands(dynamics: &mut DynamicsEnds, mut stop: impl FnMut(&DynCmd) -> bool) -> Vec<DynCmd> {
    let deadline = Instant::now() + PATIENCE;
    let mut out = Vec::new();
    while Instant::now() < deadline {
        while let Some(c) = dynamics.cmd_rx.recv() {
            let done = stop(&c);
            out.push(c);
            if done {
                return out;
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out; got {out:?}");
}

type AreaOfRec = (ItemId, u32, u32, u32);

fn spawned_with_areas(content: &mut ContentEnds) -> (Vec<(u64, ItemId)>, Vec<AreaOfRec>) {
    let deadline = Instant::now() + PATIENCE;
    let mut areas = Vec::new();
    while Instant::now() < deadline {
        while let Some(e) = content.ui_rx.recv() {
            match e {
                UiEvent::Spawned { items, .. } => return (items, areas),
                UiEvent::AreaOf {
                    item,
                    key,
                    world,
                    area,
                } => areas.push((item, key, world, area)),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("no Spawned");
}

fn spawned(content: &mut ContentEnds) -> Vec<(u64, ItemId)> {
    spawned_with_areas(content).0
}

fn item_box(stage: &mut StageHandle, item: ItemId) -> ([f64; 2], [f32; 2]) {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item, reply: tx });
    rx.recv_timeout(PATIENCE)
        .expect("reply")
        .expect("a placement")
}

fn visible_rows(stage: &mut StageHandle) -> usize {
    stage.probe(0).expect("probe").visible.len()
}

#[test]
fn orbit_slider_edits_change_the_same_area_in_place() {
    let (mut stage, mut content, mut dynamics, owner) = start();
    let mut layout = GraphLayout {
        orbit: Some(Default::default()),
        ..Default::default()
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(layout),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2)],
            mode: SpawnMode::AtSource,
        });
    });
    let items = spawned(&mut content);
    let mut sent = 0;
    let cmds = commands(&mut dynamics, |c| {
        sent += usize::from(matches!(c, DynCmd::SetLinks { .. }));
        sent == 2
    });
    let id = cmds
        .iter()
        .find_map(|cmd| match cmd {
            DynCmd::SetArea { area, spec, .. } if spec.graph == Some(layout) => Some(*area),
            _ => None,
        })
        .unwrap();
    let before = item_box(&mut stage, items[0].1);
    for turn in 2..5 {
        layout.orbit.as_mut().unwrap().charge += 10.;
        send(&mut content, turn, |t| {
            t.shell.push(ShellRequest::Arrange {
                owner,
                arrangement: Arrangement::Graph(layout),
            });
        });
        let cmds = commands(&mut dynamics, |c| matches!(c, DynCmd::SetArea { .. }));
        assert!(
            matches!(&cmds[..], [DynCmd::SetArea { area, spec, .. }] if *area == id && spec.graph == Some(layout)),
            "{cmds:?}"
        );
        assert_eq!(item_box(&mut stage, items[0].1), before);
    }
    stage.stop().expect("clean stop");
}

#[test]
fn cards_spawned_after_physics_stay_hidden_until_dynamics_places_them_at_rest() {
    let (mut stage, mut content, mut dynamics, owner) = start();
    let layout = GraphLayout {
        link_spacing: 90.0,
        ..GraphLayout::default()
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(layout),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2), row(3)],
            mode: SpawnMode::AfterPhysics { ticks: 0 },
        });
    });
    let cmds = commands(&mut dynamics, |c| matches!(c, DynCmd::SettleBatch { .. }));
    assert!(
        matches!(cmds[0], DynCmd::World { world: 0, ref settings } if settings.physics),
        "{cmds:?}"
    );
    let area = cmds.iter().find_map(|c| match c {
        DynCmd::SetArea {
            world: 0,
            area,
            spec,
        } if spec.graph == Some(layout) && spec.own_cards_only => Some(*area),
        _ => None,
    });
    let area = area.expect("the owner's Area");
    let Some(DynCmd::SettleBatch {
        world: 0,
        batch,
        bodies,
        ticks: SpawnMode::DEFAULT_TICKS,
    }) = cmds.last()
    else {
        panic!("a batch of the default length: {cmds:?}");
    };
    assert_eq!(bodies.len(), 3);
    assert!(bodies.iter().all(|(_, b)| b.source == Some(area)
        && b.kind == BodyKind::Dynamic
        && b.size == [280.0, 112.0]));
    assert_eq!(
        bodies.iter().map(|(_, b)| b.record).collect::<Vec<_>>(),
        vec![Some(1_001), Some(1_002), Some(1_003)]
    );
    let (items, areas) = spawned_with_areas(&mut content);
    assert_eq!(areas, vec![(owner, 0, 0, area)]);
    assert!(
        stage.wait_until(PATIENCE, |s| s.frames[0]
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0),
        "a frame"
    );
    assert_eq!(visible_rows(&mut stage), 1, "the cards are hidden");
    let rows: Vec<u32> = bodies.iter().map(|(r, _)| *r).collect();
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = 120;
    snap.t_ns = lince_wire::now_ns();
    snap.settled = true;
    snap.poses = rows
        .iter()
        .enumerate()
        .map(|(k, &r)| {
            (
                r,
                Pose::flat(-400.0 + 400.0 * k as f64, 150.0),
                Vel::default(),
            )
        })
        .collect();
    dynamics.snapshots.publish(snap);
    dynamics.evt_tx.send(DynEvent::Placed {
        batch: *batch,
        rows: rows.clone().into(),
    });
    dynamics.evt_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline && visible_rows(&mut stage) < 4 {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(visible_rows(&mut stage), 4, "the cards appear");
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline && item_box(&mut stage, items[2].1).0 != [400.0, 150.0] {
        std::thread::sleep(Duration::from_millis(2));
    }
    for (k, &(_, item)) in items.iter().enumerate() {
        assert_eq!(
            item_box(&mut stage, item).0,
            [-400.0 + 400.0 * k as f64, 150.0],
            "at rest where Dynamics placed it"
        );
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_graph_owners_edges_are_its_cards_links_and_a_drag_holds_then_releases_a_card() {
    let (mut stage, mut content, mut dynamics, owner) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2)],
            mode: SpawnMode::AtSource,
        });
    });
    let mut links_sent = 0;
    let cmds = commands(&mut dynamics, |c| {
        links_sent += usize::from(matches!(c, DynCmd::SetLinks { .. }));
        links_sent == 2
    });
    let bodies: Vec<(u32, [f64; 3])> = cmds
        .iter()
        .filter_map(|c| match c {
            DynCmd::AddBody {
                world: 0,
                row,
                body,
            } => Some((*row, body.pose.pos)),
            _ => None,
        })
        .collect();
    assert_eq!(
        bodies.len(),
        2,
        "cards spawned at the source are bodies at once: {cmds:?}"
    );
    let items = spawned(&mut content);
    for (k, &(_, item)) in items.iter().enumerate() {
        let (c, _) = item_box(&mut stage, item);
        assert_eq!([c[0], c[1], 0.0], bodies[k].1);
    }
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::SetEdges {
            owner,
            edges: vec![EdgeSpec {
                a: items[1].1,
                b: items[0].1,
                style: StyleId(0),
                colour: 0xFFFF_FFFF,
                flags: 0,
            }],
        });
    });
    let cmds = commands(
        &mut dynamics,
        |c| matches!(c, DynCmd::SetLinks { links, .. } if !links.is_empty()),
    );
    let Some(DynCmd::SetLinks { world: 0, links }) = cmds.last() else {
        panic!("{cmds:?}");
    };
    let (ra, rb) = (bodies[0].0, bodies[1].0);
    assert_eq!(&**links, &[(ra.min(rb), ra.max(rb))]);
    let map = std::sync::Arc::new(HitMap::new(vec![HitRegion::rect(
        [0.0, 0.0, 280.0, 112.0],
        NodeRef(1),
        1,
        hit_flags::DRAG,
        CursorShape::Default,
    )]));
    send(&mut content, 3, |t| {
        t.items.push(ItemUpdate {
            item: items[0].1,
            hit: Some(map),
            ..Default::default()
        })
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[0].1,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 3) {
            break;
        }
        assert!(Instant::now() < deadline, "the map reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    let (c, _) = item_box(&mut stage, items[0].1);
    let at = [c[0] + 400.0, c[1] + 240.0];
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: at,
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    for k in 1..=5 {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [at[0] + 10.0 * k as f64, at[1]],
            kind: PointerCtl::Motion,
        });
    }
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [at[0] + 50.0, at[1]],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    let cmds = commands(&mut dynamics, |c| matches!(c, DynCmd::Release { .. }));
    let holds: Vec<f64> = cmds
        .iter()
        .filter_map(|c| {
            if let DynCmd::Hold { row, target } = c {
                (*row == ra).then_some(target.pos[0])
            } else {
                None
            }
        })
        .collect();
    assert!(
        !holds.is_empty() && holds.len() <= 6,
        "at most one hold per turn: {holds:?}"
    );
    assert_eq!(
        *holds.last().expect("hold"),
        c[0] + 50.0,
        "the last target is where the pointer let go"
    );
    assert!(matches!(cmds.last(), Some(DynCmd::Release { row }) if *row == ra));
    assert_eq!(
        item_box(&mut stage, items[0].1).0,
        [c[0] + 50.0, c[1]],
        "drawn at the pointer"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn leaving_the_graph_removes_the_bodies_and_the_area_and_the_grid_takes_the_cards() {
    let (mut stage, mut content, mut dynamics, owner) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1)],
            mode: SpawnMode::AtSource,
        });
    });
    let cmds = commands(&mut dynamics, |c| matches!(c, DynCmd::AddBody { .. }));
    let Some(DynCmd::AddBody { row: card_row, .. }) = cmds.last() else {
        panic!("{cmds:?}");
    };
    let card_row = *card_row;
    let items = spawned(&mut content);
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::grid(2, 280.0, 16.0),
        })
    });
    let cmds = commands(&mut dynamics, |c| matches!(c, DynCmd::RemoveArea { .. }));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, DynCmd::RemoveBody { row } if *row == card_row)),
        "{cmds:?}"
    );
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline
        && item_box(&mut stage, items[0].1).0 != [-1_000.0 + 12.0 + 140.0, -1_000.0 + 12.0 + 56.0]
    {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        item_box(&mut stage, items[0].1).0,
        [-1_000.0 + 12.0 + 140.0, -1_000.0 + 12.0 + 56.0]
    );
    stage.stop().expect("clean stop");
}

#[test]
fn areas_inside_an_owner_go_to_dynamics_kept_by_key_and_each_new_one_is_announced() {
    use lince_wire::{AreaDef, Axis, Shape, Sort};
    let (stage, mut content, mut dynamics, owner) = start();
    let todo = AreaDef {
        key: 1,
        rect: [0.0, 0.0, 500.0, 2_000.0],
        sort: Some(Sort {
            axis: Axis::Vertical,
            reversed: false,
            strength: 100.0,
        }),
        attract: false,
        ..Default::default()
    };
    let done = AreaDef {
        key: 2,
        rect: [500.0, 0.0, 500.0, 2_000.0],
        sort: None,
        attract: true,
        ..Default::default()
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Areas {
            owner,
            areas: vec![todo.clone(), done.clone()],
        })
    });
    let mut set = 0;
    let cmds = commands(&mut dynamics, |c| {
        set += usize::from(matches!(c, DynCmd::SetArea { .. }));
        set == 2
    });
    let specs: Vec<(u32, [f64; 2], bool, usize, bool)> = cmds
        .iter()
        .filter_map(|c| match c {
            DynCmd::SetArea {
                world: 0,
                area,
                spec,
            } => Some((
                *area,
                spec.centre,
                spec.exclude_right_edge,
                spec.forces.len(),
                spec.sort.is_some(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        specs
            .iter()
            .map(|s| (s.1, s.2, s.3, s.4))
            .collect::<Vec<_>>(),
        vec![
            ([-750.0, 0.0], true, 0, true),
            ([-250.0, 0.0], true, 1, false)
        ],
        "{cmds:?}"
    );
    let ids = [specs[0].0, specs[1].0];
    let deadline = Instant::now() + PATIENCE;
    let mut announced = Vec::new();
    while Instant::now() < deadline && announced.len() < 2 {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::AreaOf {
                item,
                key,
                world: 0,
                area,
            } = e
            {
                announced.push((item, key, area));
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(announced, vec![(owner, 1, ids[0]), (owner, 2, ids[1])]);
    let wider = AreaDef {
        rect: [500.0, 0.0, 600.0, 2_000.0],
        ..done
    };
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Areas {
            owner,
            areas: vec![wider],
        })
    });
    let cmds = commands(&mut dynamics, |c| matches!(c, DynCmd::RemoveArea { .. }));
    assert!(cmds.iter().any(|c| matches!(c, DynCmd::SetArea { area, spec, .. } if *area == ids[1] && spec.shape == Shape::Rect { half: [300.0, 1_000.0] })), "{cmds:?}");
    assert!(matches!(cmds.last(), Some(DynCmd::RemoveArea { area }) if *area == ids[0]));
    std::thread::sleep(Duration::from_millis(50));
    assert!(
        !std::iter::from_fn(|| content.ui_rx.recv()).any(|e| matches!(e, UiEvent::AreaOf { .. }))
    );
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2)],
            mode: SpawnMode::InAreas { areas: vec![] },
        });
    });
    let mut links_sent = 0;
    let cmds = commands(&mut dynamics, |c| {
        links_sent += usize::from(matches!(c, DynCmd::SetLinks { .. }));
        links_sent == 2
    });
    let poses: Vec<[f64; 3]> = cmds
        .iter()
        .filter_map(|c| {
            if let DynCmd::AddBody { body, .. } = c {
                Some(body.pose.pos)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(poses.len(), 2);
    for p in &poses {
        assert!(
            (p[0] + 200.0).abs() < 300.0 && p[1].abs() < 1_000.0,
            "{p:?}"
        );
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_dragged_selection_holds_every_graph_card_in_it_and_releases_them_together() {
    use lince_wire::Mods;
    let (mut stage, mut content, mut dynamics, owner) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2)],
            mode: SpawnMode::AtSource,
        });
    });
    let mut bodies = Vec::new();
    commands(&mut dynamics, |c| {
        if let DynCmd::AddBody { row, .. } = c {
            bodies.push(*row);
        }
        bodies.len() == 2
    });
    let items = spawned(&mut content);
    let map = |n: u32| {
        std::sync::Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 280.0, 112.0],
            NodeRef(n),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        )]))
    };
    send(&mut content, 2, |t| {
        t.items.push(ItemUpdate {
            item: items[0].1,
            hit: Some(map(1)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: items[1].1,
            hit: Some(map(2)),
            ..Default::default()
        });
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[1].1,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 2) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    let boxes: Vec<([f64; 2], [f32; 2])> = items
        .iter()
        .map(|&(_, item)| item_box(&mut stage, item))
        .collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (c, s) in &boxes {
        for k in 0..2 {
            lo[k] = lo[k].min(c[k] - f64::from(s[k]) * 0.5 - 10.0);
            hi[k] = hi[k].max(c[k] + f64::from(s[k]) * 0.5 + 10.0);
        }
    }
    let dev = |w: [f64; 2]| [w[0] + 400.0, w[1] + 240.0];
    assert!(
        dev(lo)[0] >= 0.0 && dev(lo)[1] >= 0.0 && dev(hi)[0] <= 800.0 && dev(hi)[1] <= 480.0,
        "both cards on screen: {boxes:?}"
    );
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: dev(lo),
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [
            (dev(lo)[0] + dev(hi)[0]) * 0.5,
            (dev(lo)[1] + dev(hi)[1]) * 0.5,
        ],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: dev(hi),
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: dev(hi),
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let deadline = Instant::now() + PATIENCE;
    let mut selected = Vec::new();
    while selected.len() != 2 {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Selection { items: s, .. } = e {
                selected = s;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the rectangle selected both: {selected:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    while dynamics.cmd_rx.recv().is_some() {}
    let at = dev(boxes[0].0);
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: at,
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    for k in 1..=5 {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [at[0] + 10.0 * f64::from(k), at[1]],
            kind: PointerCtl::Motion,
        });
    }
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [at[0] + 50.0, at[1]],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    let mut released = Vec::new();
    let cmds = commands(&mut dynamics, |c| {
        if let DynCmd::Release { row } = c {
            released.push(*row);
        }
        released.len() == 2
    });
    for &r in &bodies {
        let held: Vec<f64> = cmds
            .iter()
            .filter_map(|c| {
                if let DynCmd::Hold { row, target } = c {
                    (*row == r).then_some(target.pos[0])
                } else {
                    None
                }
            })
            .collect();
        assert!(!held.is_empty(), "card row {r} held: {cmds:?}");
        let b = boxes[bodies.iter().position(|&x| x == r).expect("a body")].0;
        assert_eq!(
            *held.last().expect("held"),
            b[0] + 50.0,
            "row {r}'s last target is 50 to the right"
        );
        assert!(released.contains(&r), "row {r} released");
    }
    stage.stop().expect("clean stop");
}

#[test]
fn a_bodys_row_goes_back_once_dynamics_says_no_snapshot_names_it() {
    let (ends, mut content, mut dynamics) = lince_wire::channels().expect("channels");
    let (mut stage, _grants, (graph, grid)) = spawn_null(NullStageConfig::default(), ends, |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 0.1);
        let graph = s
            .add_item(
                ws,
                Pose::flat(-1_200.0, 0.0),
                [1_000.0, 1_000.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .expect("graph owner");
        let grid = s
            .add_item(
                ws,
                Pose::flat(1_200.0, 0.0),
                [1_000.0, 1_000.0, 0.0],
                0xFF10_1010,
                Authority::Authored,
            )
            .expect("grid owner");
        (graph, grid)
    })
    .expect("stage");
    let rows_shown = |stage: &mut StageHandle| -> Vec<u32> {
        let frames = stage.probe(0).expect("probe").frames;
        stage.send(StageCtl::Redraw { output: 0 });
        let deadline = Instant::now() + PATIENCE;
        loop {
            let p = stage.probe(0).expect("probe");
            if p.frames > frames {
                let mut rows: Vec<u32> = p.visible.iter().map(|v| v.0).collect();
                rows.sort_unstable();
                return rows;
            }
            assert!(Instant::now() < deadline, "a frame");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let applied = |stage: &mut StageHandle, n: u64| {
        let deadline = Instant::now() + PATIENCE;
        while stage.status.txns.load(std::sync::atomic::Ordering::Relaxed) < n {
            assert!(Instant::now() < deadline, "applied");
            std::thread::sleep(Duration::from_millis(1));
        }
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    };
    let grid_card = |key: u64| SpawnRow {
        key,
        record: key,
        order: key as u32,
        group: [NO_GROUP, NO_GROUP],
        size: [200.0, 60.0],
        title: "grid card".into(),
        colour: 0xFF30_3030,
    };
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner: graph,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner: graph,
            batch: 1,
            rows: vec![row(1), row(2)],
            mode: SpawnMode::AtSource,
        });
        t.shell.push(ShellRequest::Arrange {
            owner: grid,
            arrangement: Arrangement::grid(2, 200.0, 16.0),
        });
    });
    let mut bodies = Vec::new();
    commands(&mut dynamics, |c| {
        if let DynCmd::AddBody { row, .. } = c {
            bodies.push(*row);
        }
        bodies.len() == 2
    });
    spawned(&mut content);
    let r2 = bodies[1];
    send(&mut content, 2, |t| {
        t.shell.push(ShellRequest::Despawn {
            owner: graph,
            keys: vec![2],
        })
    });
    commands(
        &mut dynamics,
        |c| matches!(c, DynCmd::RemoveBody { row } if *row == r2),
    );
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = 10;
    snap.t_ns = lince_wire::now_ns();
    snap.poses = vec![(r2, Pose::flat(-1_500.0, -400.0), Vel::default())];
    dynamics.snapshots.publish(snap);
    applied(&mut stage, 2);
    let before = rows_shown(&mut stage);
    assert!(
        !before.contains(&r2),
        "the despawned card is hidden: {before:?}"
    );
    send(&mut content, 3, |t| {
        t.shell.push(ShellRequest::Spawn {
            owner: grid,
            batch: 2,
            rows: vec![grid_card(10)],
            mode: SpawnMode::AtSource,
        })
    });
    spawned(&mut content);
    applied(&mut stage, 3);
    let rows_a = rows_shown(&mut stage);
    let new_a: Vec<u32> = rows_a
        .iter()
        .copied()
        .filter(|r| !before.contains(r))
        .collect();
    assert_eq!(new_a.len(), 1);
    assert_ne!(
        new_a[0], r2,
        "the body's row is kept until Dynamics says so"
    );
    let mut snap = dynamics.snapshots.buffer();
    snap.tick = 11;
    snap.t_ns = lince_wire::now_ns();
    dynamics.snapshots.publish(snap);
    dynamics.evt_tx.send(DynEvent::Removed {
        rows: vec![r2].into(),
    });
    dynamics.evt_tx.flush();
    let deadline = Instant::now() + PATIENCE;
    let mut key = 11;
    let (b, row_b) = loop {
        send(&mut content, key - 7, |t| {
            t.shell.push(ShellRequest::Spawn {
                owner: grid,
                batch: key as u32,
                rows: vec![grid_card(key)],
                mode: SpawnMode::AtSource,
            })
        });
        let b = spawned(&mut content)[0].1;
        applied(&mut stage, key - 7);
        let rows_b = rows_shown(&mut stage);
        let shown_before: Vec<u32> = rows_a.clone();
        if let Some(r) = rows_b
            .iter()
            .copied()
            .find(|r| !shown_before.contains(r) && *r == r2)
        {
            break (b, r);
        }
        assert!(
            Instant::now() < deadline,
            "the body's row was taken again after Dynamics said it was free"
        );
        key += 1;
    };
    assert_eq!(row_b, r2);
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::ItemBox { item: b, reply: tx });
    let (centre, _) = rx
        .recv_timeout(PATIENCE)
        .expect("reply")
        .expect("a placement");
    assert!(
        centre[0] > 0.0,
        "in the grid owner, not where the old body was: {centre:?}"
    );
    stage.stop().expect("clean stop");
}

#[test]
fn a_resized_selection_holds_its_graph_cards_and_their_colliders_follow() {
    use lince_wire::Mods;
    let (mut stage, mut content, mut dynamics, owner) = start();
    send(&mut content, 1, |t| {
        t.shell.push(ShellRequest::Arrange {
            owner,
            arrangement: Arrangement::Graph(GraphLayout::default()),
        });
        t.shell.push(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows: vec![row(1), row(2)],
            mode: SpawnMode::AtSource,
        });
    });
    let mut bodies = Vec::new();
    commands(&mut dynamics, |c| {
        if let DynCmd::AddBody { row, .. } = c {
            bodies.push(*row);
        }
        bodies.len() == 2
    });
    let items = spawned(&mut content);
    let map = |n: u32| {
        std::sync::Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 280.0, 112.0],
            NodeRef(n),
            1,
            hit_flags::DRAG,
            CursorShape::Default,
        )]))
    };
    send(&mut content, 2, |t| {
        t.items.push(ItemUpdate {
            item: items[0].1,
            hit: Some(map(1)),
            ..Default::default()
        });
        t.items.push(ItemUpdate {
            item: items[1].1,
            hit: Some(map(2)),
            ..Default::default()
        });
    });
    let deadline = Instant::now() + PATIENCE;
    loop {
        stage.send(StageCtl::Redraw { output: 0 });
        let (tx, rx) = mpsc::channel();
        stage.send(StageCtl::HitProbe {
            item: items[1].1,
            reply: tx,
        });
        let p = rx.recv_timeout(PATIENCE).expect("probe");
        if !p.maps.is_empty() && p.flipped_turn.iter().all(|&t| t >= 2) {
            break;
        }
        assert!(Instant::now() < deadline, "the maps reached the screen");
        std::thread::sleep(Duration::from_millis(2));
    }
    let boxes: Vec<([f64; 2], [f32; 2])> = items
        .iter()
        .map(|&(_, item)| item_box(&mut stage, item))
        .collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (c, s) in &boxes {
        for k in 0..2 {
            lo[k] = lo[k].min(c[k] - f64::from(s[k]) * 0.5 - 10.0);
            hi[k] = hi[k].max(c[k] + f64::from(s[k]) * 0.5 + 10.0);
        }
    }
    let dev = |w: [f64; 2]| [w[0] + 400.0, w[1] + 240.0];
    stage.send(StageCtl::Modifiers {
        mods: Mods(Mods::CTRL),
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: dev(lo),
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [
            (dev(lo)[0] + dev(hi)[0]) * 0.5,
            (dev(lo)[1] + dev(hi)[1]) * 0.5,
        ],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: dev(hi),
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: dev(hi),
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    stage.send(StageCtl::Modifiers { mods: Mods(0) });
    let deadline = Instant::now() + PATIENCE;
    let mut selected = Vec::new();
    while selected.len() != 2 {
        while let Some(e) = content.ui_rx.recv() {
            if let UiEvent::Selection { items: s, .. } = e {
                selected = s;
            }
        }
        assert!(
            Instant::now() < deadline,
            "the rectangle selected both: {selected:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    stage.send(StageCtl::EditMode { on: true });
    while dynamics.cmd_rx.recv().is_some() {}
    let (c0, s0) = boxes[0];
    let at = [dev(c0)[0] + f64::from(s0[0]) * 0.5 - 4.0, dev(c0)[1]];
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: at,
        kind: PointerCtl::Press {
            button: button::LEFT,
        },
    });
    for k in 1..=4 {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos: [at[0] + 10.0 * f64::from(k), at[1]],
            kind: PointerCtl::Motion,
        });
    }
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [at[0] + 40.0, at[1]],
        kind: PointerCtl::Release {
            button: button::LEFT,
        },
    });
    let mut released = Vec::new();
    let cmds = commands(&mut dynamics, |c| {
        if let DynCmd::Release { row } = c {
            released.push(*row);
        }
        released.len() == 2
    });
    for &r in &bodies {
        assert!(
            cmds.iter()
                .any(|c| matches!(c, DynCmd::Hold { row, .. } if *row == r)),
            "row {r} held while resized: {cmds:?}"
        );
        let sizes: Vec<f64> = cmds
            .iter()
            .filter_map(|c| {
                if let DynCmd::Resize { row, size } = c {
                    (*row == r).then_some(size[0])
                } else {
                    None
                }
            })
            .collect();
        assert!(
            sizes.last().is_some_and(|&w| w > 280.0),
            "row {r}'s collider follows its new width: {sizes:?}"
        );
        assert!(released.contains(&r), "row {r} released");
    }
    let (c, s) = item_box(&mut stage, items[0].1);
    assert_eq!((s[0], c[0]), (s0[0] + 40.0, c0[0] + 20.0));
    stage.stop().expect("clean stop");
}
