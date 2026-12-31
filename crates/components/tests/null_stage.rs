use lince_components::protein::ProteinDef;
use lince_components::todo::TodoDef;
use lince_components::{Components, Kind};
use lince_content::bus::{
    Body, BusEnds, Delta, Envelope, FieldCatalogue, Groups, ListOp, Request, Row, Snapshot, Value,
};
use lince_content::content::Content;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::{ItemId, button};
use smallvec::smallvec;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

fn catalogue() -> FieldCatalogue {
    FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", 3),
        ("kind", 4),
        ("slug", 5),
        ("links", 16),
    ])
}

fn row(r: u64, head: &str, kind: &str) -> Row {
    Row {
        key: r,
        record: r,
        rev: 1,
        values: smallvec![
            (1, Value::Text(head.into())),
            (3, Value::Int(-1)),
            (4, Value::Text(kind.into()))
        ],
    }
}

fn wait(mut pred: impl FnMut() -> bool) -> bool {
    for _ in 0..500 {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[derive(Debug)]
struct Facts {
    built: usize,
    placed: usize,
    #[cfg(feature = "measure")]
    turns: usize,
    #[cfg(feature = "measure")]
    content_ns: u64,
    #[cfg(feature = "measure")]
    items_built: u64,
    #[cfg(feature = "measure")]
    items_released: u64,
}

struct Rig {
    stage: StageHandle,
    content: JoinHandle<Facts>,
    bus: lince_wire::Sender<Envelope>,
    requests: Arc<Mutex<Vec<Request>>>,
    done_buttons: mpsc::Receiver<[f64; 2]>,
    trail: Arc<Mutex<std::collections::HashMap<u64, ItemId>>>,
    item: ItemId,
    _dynamics: Option<lince_wire::DynamicsEnds>,
}

fn start(centre: [f64; 2], size: [f32; 2], camera: ([f64; 2], f64), kind: Kind) -> Rig {
    start_with(centre, size, camera, kind, false)
}

fn start_with(
    centre: [f64; 2],
    size: [f32; 2],
    camera: ([f64; 2], f64),
    kind: Kind,
    dynamics: bool,
) -> Rig {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics_ends) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let orbit = matches!(&kind, Kind::ProteinArea(def) if def.orbit);
    let (stage, grants, item) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, camera.0, camera.1);
        let owner = stage
            .add_item(
                ws,
                Pose::flat(centre[0], centre[1]),
                [size[0] * 0.5, size[1] * 0.5, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .unwrap();
        if orbit {
            stage.arrange_cards(
                owner,
                lince_wire::Arrangement::Graph(lince_wire::GraphLayout {
                    orbit: Some(Default::default()),
                    ..Default::default()
                }),
            );
        }
        owner
    })
    .expect("the null host starts");
    let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let (buttons, done_buttons) = mpsc::channel();
    let trail = Arc::new(Mutex::new(std::collections::HashMap::new()));
    let records = trail.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = catalogue();
        if std::env::var_os("LINCE_CONTENT_BASELINE").is_some() {
            c.sched = lince_content::content::Sched {
                newest_first: false,
                units_per_txn_ns: 0,
                promote_dwell_ns: 0,
            };
        }
        let components = Components::install(&mut c.w);
        let todo = matches!(kind, Kind::Todo(_));
        if orbit {
            use lince_content::reactive::RtExt;
            components.declare(&mut c.w, item, "Component", kind);
            c.w.effect(move |w| {
                let _ = w.placed_signal();
                let mut records = records.lock().unwrap();
                records.clear();
                if let Some(placed) = w.placed.get(&item) {
                    records.extend(placed.items.iter().map(|(&key, &id)| (key, id)));
                }
            });
        } else {
            c.w.add_item(item, "Component", components.builder(kind));
        }
        let ends = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: None,
            access: if todo {
                Some(Box::new(move |update| {
                    for (_, node) in update.nodes {
                        if node.label() == Some("Done")
                            && let Some(b) = node.bounds().filter(|b| !b.is_empty())
                        {
                            let _ = buttons.send([(b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5]);
                        }
                    }
                }))
            } else {
                None
            },
            access_actions: None,
        };
        let c = c.run(content_ends, Some(ends));
        Facts {
            built: c
                .w
                .items
                .values()
                .filter(|i| i.owner == Some(item) && i.is_live())
                .count(),
            placed: c.w.placed.get(&item).map_or(0, |o| o.items.len()),
            #[cfg(feature = "measure")]
            turns: c.turns_total as usize,
            #[cfg(feature = "measure")]
            content_ns: c.busy_ns,
            #[cfg(feature = "measure")]
            items_built: c.w.stats.items_built,
            #[cfg(feature = "measure")]
            items_released: c.w.stats.items_released,
        }
    });
    let _dynamics = if dynamics {
        drop(lince_dynamics::spawn(
            lince_dynamics::Config::default(),
            lince_dynamics::Links::from_wire(dynamics_ends),
        ));
        None
    } else {
        Some(dynamics_ends)
    };
    Rig {
        stage,
        content,
        bus,
        requests,
        done_buttons,
        trail,
        item,
        _dynamics,
    }
}

impl Rig {
    fn subscribed(&self, sub: u32) {
        let opened = || {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Subscribe { sub: s, .. } if *s == sub))
        };
        assert!(wait(opened), "the component opened its query {sub}");
    }

    fn send(&mut self, stamp: u64, body: Body) {
        self.bus.send(Envelope { stamp, body });
    }

    fn snapshot(&mut self, sub: u32, rows: Vec<Row>) {
        let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
        let n = keys.len() as u32;
        self.send(
            1,
            Body::Snapshot(Box::new(Snapshot {
                sub,
                rev: 1,
                total: n,
                keys: Arc::from(keys),
                window: 0..n,
                rows: Arc::from(rows),
            })),
        );
    }

    fn settle(&self) {
        let ok = self
            .stage
            .settle(Duration::from_millis(250), Duration::from_secs(30));
        if !ok {
            let s = &self.stage.status;
            eprintln!(
                "not at rest: idle {} text_quiet {} frames {} txns {} raster requests {} demanded {}",
                s.idle[0].load(Ordering::Relaxed),
                s.text_quiet.load(Ordering::Relaxed),
                s.frames[0].load(Ordering::Relaxed),
                s.txns.load(Ordering::Relaxed),
                s.raster_requests.load(Ordering::Relaxed),
                s.demanded.load(Ordering::Relaxed)
            );
        }
        assert!(ok, "the scene comes to rest");
    }

    fn item_box(&mut self, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(Duration::from_secs(2))
            .expect("the Stage answers")
    }

    fn placed_after(&mut self, span: u32) -> Vec<ItemId> {
        let item = self.item;
        (item + 1..=item + span)
            .filter(|&i| self.item_box(i).is_some())
            .collect()
    }

    fn focus(&mut self) -> Option<ItemId> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe {
            item: self.item,
            reply: tx,
        });
        rx.recv_timeout(Duration::from_secs(2))
            .expect("the Stage answers")
            .focus_item
    }

    fn click(&mut self, pos: [f64; 2]) {
        for kind in [
            PointerCtl::Motion,
            PointerCtl::Press {
                button: button::LEFT,
            },
            PointerCtl::Release {
                button: button::LEFT,
            },
        ] {
            self.stage.send(StageCtl::Pointer {
                output: 0,
                pos,
                kind,
            });
        }
    }

    fn completed(&self, record: u64) -> bool {
        self.requests.lock().unwrap().iter().any(|r| matches!(r, Request::Mutate { record: x, field: 3, value: Value::Int(0), .. } if *x == record))
    }

    fn stop(self) -> Facts {
        self.stage.stop().unwrap();
        self.content.join().unwrap()
    }
}

#[test]
fn a_click_and_the_wheel_on_a_todo_through_the_real_stage() {
    let mut rig = start(
        [400.0, 240.0],
        [400.0, 460.0],
        ([400.0, 240.0], 1.0),
        Kind::Todo(TodoDef {
            sub: 3,
            ..Default::default()
        }),
    );
    rig.subscribed(3);
    rig.snapshot(
        3,
        (1..=60u64)
            .map(|r| row(r, &format!("Task {r}"), "task"))
            .collect(),
    );
    rig.settle();
    let button = rig
        .done_buttons
        .try_iter()
        .min_by(|a, b| a[1].total_cmp(&b[1]))
        .expect("a laid-out Done button in the queue");
    let (centre, size) = rig.item_box(rig.item).unwrap();
    let done_at = std::array::from_fn(|i| centre[i] - f64::from(size[i]) * 0.5 + button[i]);
    rig.click(done_at);
    assert!(
        wait(|| rig.completed(1)),
        "a real click on row 0's Done completed Task 1 (quantity exactly 0)"
    );
    rig.settle();
    assert!(!(2..=60).any(|r| rig.completed(r)));
    let frames = rig.stage.status.frames[0].load(Ordering::Relaxed);
    rig.stage.send(StageCtl::Pointer {
        output: 0,
        pos: done_at,
        kind: PointerCtl::Motion,
    });
    rig.stage.send(StageCtl::Pointer {
        output: 0,
        pos: done_at,
        kind: PointerCtl::Wheel { steps: [0.0, 3.0] },
    });
    assert!(
        rig.stage.wait_until(Duration::from_secs(5), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > frames),
        "the wheel scrolled without waiting for Content"
    );
    rig.settle();
    rig.click(done_at);
    assert!(
        wait(|| (3..=60).any(|r| rig.completed(r))),
        "the click after the wheel completed a task"
    );
    let second: Vec<u64> = (2..=60).filter(|r| rig.completed(*r)).collect();
    assert_eq!(second.len(), 1, "one more task completed: {second:?}");
    assert_ne!(
        second[0], 2,
        "the click acted on the row the wheel brought under the pointer, not row 0"
    );
    rig.stop();
}

#[test]
fn a_protein_area_places_a_thousand_cards_through_the_real_stage() {
    let z = 0.5;
    let mut def = ProteinDef::new("Tasks", "tasks", 7);
    def.columns = 8;
    let mut rig = start(
        [310.0, 40.0],
        [600.0, 60.0],
        ([400.0 / z, 240.0 / z], z),
        Kind::ProteinArea(def),
    );
    let area = rig.item;
    rig.subscribed(7);
    rig.snapshot(
        7,
        (1..=1000u64)
            .map(|r| row(r, &format!("Task {r}"), "task"))
            .collect(),
    );
    rig.settle();
    let cards = rig.placed_after(2_000);
    assert_eq!(cards.len(), 1000, "1,000 placements, and no more");
    let first = cards[0];
    let b: Vec<([f64; 2], [f32; 2])> = cards[..24]
        .iter()
        .map(|&c| rig.item_box(c).unwrap())
        .collect();
    for k in 1..8 {
        assert!(
            (b[k].0[0] - b[k - 1].0[0] - 336.0).abs() < 0.5,
            "columns 336 apart: {:?}",
            &b[..8]
        );
    }
    for k in 8..24 {
        assert!(
            (b[k].0[0] - b[k - 8].0[0]).abs() < 0.5 && b[k].0[1] > b[k - 8].0[1],
            "line under line"
        );
    }
    let h = b[0].1[1];
    assert!(
        (h - 96.0).abs() > 1.0,
        "the built card is as tall as its content: {h}"
    );
    let pitch = (b[8].0[1] - b[8].1[1] as f64 * 0.5) - (b[0].0[1] - h as f64 * 0.5);
    assert!(
        (pitch - (h as f64 + 16.0)).abs() < 0.5,
        "lines {pitch} apart for cards {h} tall"
    );

    rig.click([13.0 * z, 13.0 * z]);
    assert_eq!(
        rig.focus(),
        Some(area),
        "a press on the Area's band focused the Area"
    );
    rig.click([330.0 * z, 30.0 * z]);
    assert_eq!(
        rig.focus(),
        Some(first),
        "a press on the card's body focused the card"
    );
    rig.click([350.0 * z, 40.0 * z]);
    rig.settle();
    assert_eq!(
        rig.focus(),
        Some(first),
        "the Area's interior took no press"
    );

    rig.send(
        2,
        Body::Delta(Box::new(Delta {
            sub: 7,
            base: 1,
            rev: 2,
            total: 1000,
            list: smallvec![
                ListOp::Remove { at: 0 },
                ListOp::Insert {
                    at: 5,
                    key: 5000,
                    row: Some(Box::new(row(5000, "New task", "task")))
                },
                ListOp::Move { from: 10, to: 2 }
            ],
            patches: smallvec![],
        })),
    );
    rig.settle();
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5;
    assert!(
        near(rig.item_box(cards[1]).unwrap().0, b[0].0),
        "row 2's card moved into the first slot"
    );
    assert!(
        near(rig.item_box(cards[10]).unwrap().0, b[2].0),
        "row 11's card moved into the third slot"
    );
    let after = rig.placed_after(2_000);
    let new = after
        .iter()
        .copied()
        .find(|c| !cards.contains(c))
        .and_then(|c| rig.item_box(c))
        .expect("the inserted row got a new placement");
    assert!(
        (new.0[0] - b[6].0[0]).abs() < 0.5,
        "in the seventh slot's column"
    );
    let facts = rig.stop();
    assert_eq!(facts.placed, 1000, "one out, one in");
    assert!(
        facts.built > 0 && facts.built <= 250,
        "only the cards large enough to read were built: {}",
        facts.built
    );
}

#[test]
fn a_protein_area_groups_its_cards_through_the_real_stage() {
    let mut def = ProteinDef::new("By kind", "tasks", 8);
    def.group_x = Some("kind".into());
    let mut rig = start(
        [310.0, 40.0],
        [600.0, 60.0],
        ([400.0, 240.0], 1.0),
        Kind::ProteinArea(def),
    );
    rig.subscribed(8);
    rig.snapshot(
        8,
        vec![
            row(1, "a", "task"),
            row(2, "b", "plain"),
            row(3, "c", "task"),
        ],
    );
    rig.settle();
    let cards = rig.placed_after(1_000);
    assert_eq!(cards.len(), 3);
    let at = |rig: &mut Rig, k: usize| rig.item_box(cards[k - 1]).expect("a placement").0;
    let (a, b, c) = (at(&mut rig, 1), at(&mut rig, 2), at(&mut rig, 3));
    assert!(
        b[0] < a[0] && (a[0] - c[0]).abs() < 0.5,
        "the plain card left of the two tasks: {a:?} {b:?} {c:?}"
    );
    assert!(a[1] < c[1], "row 1 above row 3 in their band");
    rig.send(
        5,
        Body::Groups {
            sub: 8,
            groups: Arc::new(Groups {
                x: vec!["Idea".into(), "Task".into(), "Note".into()],
                y: Vec::new(),
                cells: Arc::from(vec![
                    (1, [1, u32::MAX]),
                    (2, [2, u32::MAX]),
                    (3, [1, u32::MAX]),
                ]),
            }),
        },
    );
    rig.settle();
    let (a, b) = (at(&mut rig, 1), at(&mut rig, 2));
    assert!(
        b[0] > a[0],
        "row 2's card now right of row 1's: {a:?} {b:?}"
    );
    rig.stop();
}

#[test]
fn a_plain_scroll_node_comes_to_rest() {
    use lince_content::rows::NodeKind;
    use lince_content::style::{LayoutStyle, Sizing, Visual};
    use lince_content::world::World;
    for (n, body) in [
        (0u32, lince_content::world::BodyHit::Whole),
        (2, lince_content::world::BodyHit::Whole),
        (40, lince_content::world::BodyHit::Whole),
        (0, lince_content::world::BodyHit::None),
        (2, lince_content::world::BodyHit::None),
    ] {
        let fonts = lince_stage::text::font::ui_font_db().unwrap();
        let (stage_ends, content_ends, _dynamics) = lince_wire::channels().unwrap();
        let cfg = NullStageConfig {
            fonts: Some(fonts.clone()),
            ..NullStageConfig::default()
        };
        let (stage, grants, item) = spawn_null(cfg, stage_ends, |stage| {
            let ws = stage.add_workspace();
            let view = stage.add_view(0, ws);
            stage.set_camera(view, [400.0, 240.0], 1.0);
            stage
                .add_item(
                    ws,
                    Pose::flat(400.0, 240.0),
                    [150.0, 100.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .unwrap()
        })
        .expect("the null host starts");
        let content = std::thread::spawn(move || {
            let mut c = Content::new(grants, fonts).expect("content");
            c.w.add_item(
                item,
                "Stack",
                std::rc::Rc::new(move |w: &mut World, it, root| {
                    if let Some(i) = w.items.get_mut(&it) {
                        i.body = body;
                    }
                    let sc = w.node(
                        root,
                        NodeKind::Scroll,
                        LayoutStyle::column()
                            .w(Sizing::Fill(1.0))
                            .h(Sizing::Fill(1.0))
                            .scroll_y()
                            .align(
                                lince_content::style::Align::Start,
                                lince_content::style::Align::End,
                            )
                            .gap(8.0),
                        Visual::NONE,
                    );
                    for i in 0..n {
                        let b = w.owner_node(
                            sc,
                            NodeKind::Box,
                            LayoutStyle::column()
                                .w(Sizing::Fill(1.0))
                                .pad(12.0)
                                .gap(8.0),
                            Visual {
                                fill: lince_content::style::rgba(250, 250, 252, 255),
                                radius: 8.0,
                                shadow: Some((
                                    [0.0, 3.0, 10.0, 0.0],
                                    lince_content::style::rgba(0, 0, 0, 60),
                                )),
                                ..Visual::NONE
                            },
                        );
                        w.bound_label(
                            b,
                            LayoutStyle::default().w(Sizing::Fill(1.0)),
                            lince_components::card::text(13.0, lince_components::card::INK),
                            move |_| format!("notice {i}").into(),
                        );
                    }
                }),
            );
            let _ = c.run(content_ends, None);
        });
        let rest = stage.settle(Duration::from_millis(250), Duration::from_secs(10));
        let (txns, frames) = (
            stage.status.txns.load(Ordering::Relaxed),
            stage.status.frames[0].load(Ordering::Relaxed),
        );
        stage.stop().unwrap();
        content.join().unwrap();
        assert!(
            rest,
            "{n} notices, body {body:?}: at rest (Content sent {txns} transactions, the Stage composed {frames} frames)"
        );
    }
}

fn relation_view(n: u64) -> Rig {
    use lince_components::protein::View;
    let mut def = ProteinDef::new("Relations", "tasks", 9);
    def.view = View::Relation;
    def.arrows = true;
    let mut rig = start_with(
        [0.0, 0.0],
        [2_000.0, 2_000.0],
        ([0.0, 0.0], 0.5),
        Kind::ProteinArea(def),
        true,
    );
    rig.subscribed(9);
    let rows: Vec<Row> = (1..=n)
        .map(|r| {
            let links: Vec<u64> = if r > 1 { vec![r - 1] } else { Vec::new() };
            Row {
                key: r,
                record: r,
                rev: 1,
                values: smallvec![
                    (1, Value::Text(format!("Task {r}").into())),
                    (3, Value::Int(-1)),
                    (16, Value::Ids(Arc::from(links)))
                ],
            }
        })
        .collect();
    rig.snapshot(9, rows);
    rig
}

fn cards_shown(rig: &mut Rig) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if rig.stage.probe(0).map_or(0, |p| p.visible.len()) > 1 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn a_relation_view_of_a_thousand_cards_is_placed_by_dynamics() {
    let mut rig = relation_view(1000);
    assert!(
        wait(|| rig.placed_after(2_000).len() == 1000),
        "1,000 placements"
    );
    assert!(cards_shown(&mut rig), "the settled cards are shown");
    let cards = rig.placed_after(2_000);
    let boxes: Vec<[f64; 2]> = cards
        .iter()
        .filter_map(|&c| rig.item_box(c))
        .map(|b| b.0)
        .collect();
    assert_eq!(boxes.len(), 1000);
    let distinct = boxes
        .iter()
        .map(|p| ((p[0] / 10.0).round() as i64, (p[1] / 10.0).round() as i64))
        .collect::<std::collections::HashSet<_>>()
        .len();
    assert!(
        distinct > 900,
        "the graph layout spread the cards: {distinct} distinct places"
    );
    let facts = rig.stop();
    assert_eq!(facts.placed, 1000);
    assert!(
        facts.built <= 250,
        "only readable cards were built: {}",
        facts.built
    );
}

#[test]
fn a_trail_advances_through_content_stage_and_dynamics_and_then_goes_idle() {
    let mut def = ProteinDef::new("Trail", r#"{"include":{"trail_root":"a"}}"#, 9);
    def.view = lince_components::protein::View::Relation;
    def.orbit = true;
    let mut rig = start_with(
        [0., 0.],
        [1200., 1200.],
        ([0., 0.], 0.5),
        Kind::ProteinArea(def),
        true,
    );
    rig.subscribed(9);
    let page = |start: u64, selected: u64| {
        let mut rows = (start..start + 100)
            .map(|record| {
                let mut data = row(record, &format!("Node {record}"), "plain");
                data.values.push((16, Value::Ids(Arc::from([record + 1]))));
                data
            })
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| r.record.abs_diff(selected));
        rows
    };
    rig.snapshot(9, page(1, 1));
    assert!(wait(|| rig.trail.lock().unwrap().len() == 100));
    assert!(cards_shown(&mut rig));
    rig.settle();
    let original_ids = rig.trail.lock().unwrap().clone();
    let selected = original_ids[&61];
    let original = rig.item_box(selected).unwrap();
    let initial = rig.stage.probe(0).unwrap();
    rig.snapshot(9, page(1, 50));
    rig.settle();
    assert_eq!(rig.item_box(selected), Some(original));
    assert_eq!(rig.stage.probe(0).unwrap().centre, initial.centre);
    assert_eq!(*rig.trail.lock().unwrap(), original_ids);
    rig.snapshot(9, page(11, 61));
    assert!(wait(|| rig.trail.lock().unwrap().contains_key(&110)));
    rig.settle();
    let end = rig.stage.probe(0).unwrap();
    assert_eq!(end.zoom, initial.zoom);
    let (pos, _) = rig.item_box(selected).unwrap();
    let delta = (pos[0] - end.centre[0]).hypot(pos[1] - end.centre[1]);
    assert!(delta * end.zoom < 2., "record {pos:?}, view {:?}", end.centre);
    assert!(rig.item_box(original_ids[&1]).is_none());
    assert_eq!(rig.trail.lock().unwrap()[&61], selected);
    assert_eq!(rig.stop().placed, 100);
}

#[test]
fn a_small_relation_view_comes_to_rest() {
    let mut rig = relation_view(60);
    assert!(
        wait(|| rig.placed_after(1_000).len() == 60),
        "60 placements"
    );
    assert!(cards_shown(&mut rig), "the settled cards are shown");
    rig.settle();
    rig.stop();
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "a measurement; build with --features measure"]
fn relation_view_timeline() {
    let rig = relation_view(1000);
    let t0 = std::time::Instant::now();
    let (mut tx0, mut f0) = (0, 0);
    let mut rest_at = None;
    for sec in 0..40 {
        std::thread::sleep(Duration::from_secs(1));
        let (tx, f) = (
            rig.stage.status.txns.load(Ordering::Relaxed),
            rig.stage.status.frames[0].load(Ordering::Relaxed),
        );
        eprintln!(
            "t={sec:>2}s txns +{:>4} frames +{:>4} demanded {}",
            tx - tx0,
            f - f0,
            rig.stage.status.demanded.load(Ordering::Relaxed)
        );
        if tx == tx0 && f == f0 && rest_at.is_none() {
            rest_at = Some(t0.elapsed());
        }
        (tx0, f0) = (tx, f);
    }
    let facts = rig.stop();
    eprintln!(
        "rest at {rest_at:?}; Content {:.1} ms busy over {} turns; {} items built, {} released; {} built at the end",
        facts.content_ns as f64 / 1e6,
        facts.turns,
        facts.items_built,
        facts.items_released,
        facts.built
    );
}

#[cfg(feature = "measure")]
#[test]
#[ignore = "a measurement; build with --features measure"]
fn terminal_echo_latency() {
    use lince_components::terminal::{SessionEvent, SessionIo, TerminalDef};
    let hz: u64 = std::env::var("LINCE_HZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let keys: usize = std::env::var("LINCE_TERM_KEYS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, _dyn) = lince_wire::channels().unwrap();
    let mut cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    cfg.outputs[0].period_ns = 1_000_000_000 / hz;
    let (mut stage, grants, item) = spawn_null(cfg, stage_ends, |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(400.0, 240.0),
                [390.0, 230.0, 0.0],
                0xFF18_1A20,
                Authority::Authored,
            )
            .unwrap()
    })
    .expect("the null host starts");
    let (io_tx, io_rx) = mpsc::channel::<Arc<SessionIo>>();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        let components = Components::install(&mut c.w);
        components.sessions.set_on_open(Box::new(
            move |_key: &str, _def: &TerminalDef, io: Arc<SessionIo>| {
                let _ = io_tx.send(io);
            },
        ));
        c.w.add_item(
            item,
            "Terminal",
            components.builder(Kind::Terminal(TerminalDef {
                session: "echo".into(),
                cols: 90,
                rows: 24,
                face: 0,
                size: 13.0,
            })),
        );
        let c = c.run(content_ends, None);
        c.w.term_stats
    });
    let io = io_rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the session opened");
    let echo_io = io.clone();
    let echo = std::thread::spawn(move || {
        loop {
            match echo_io.wait_input(None) {
                SessionEvent::Input(b) => {
                    if !echo_io.write_output(&b) {
                        break;
                    }
                }
                SessionEvent::Close => break,
                _ => {}
            }
        }
    });
    io.write_output(b"$ ");
    assert!(
        stage.settle(Duration::from_millis(300), Duration::from_secs(30)),
        "at rest"
    );
    stage.send(StageCtl::Focus { item });
    stage.send(StageCtl::KeyEvent {
        keysym: 0xff09,
        code: 23,
        pressed: true,
        repeat: false,
        mods: lince_wire::Mods(0),
        text: None,
        t_dev: lince_wire::now_ns(),
    });
    assert!(stage.settle(Duration::from_millis(300), Duration::from_secs(30)));
    let period = Duration::from_nanos(1_000_000_000 / hz);
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    for (mode, gap) in [
        ("paced 33 ms", Duration::from_millis(33)),
        ("back to back", Duration::ZERO),
    ] {
        let mut samples: Vec<Duration> = Vec::with_capacity(keys);
        for i in 0..keys {
            if !gap.is_zero() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                std::thread::sleep(period.mul_f64((seed % 1000) as f64 / 1000.0));
            }
            let shown = stage.status.shown[0].load(Ordering::Acquire);
            let ch = (b'a' + (i % 26) as u8) as char;
            let sent = std::time::Instant::now();
            stage.send(StageCtl::KeyEvent {
                keysym: ch as u32,
                code: 38,
                pressed: true,
                repeat: false,
                mods: lince_wire::Mods(0),
                text: Some(ch.to_string().into()),
                t_dev: lince_wire::now_ns(),
            });
            let deadline = sent + Duration::from_secs(2);
            while stage.status.shown[0].load(Ordering::Acquire) == shown
                && std::time::Instant::now() < deadline
            {
                std::thread::yield_now();
            }
            samples.push(sent.elapsed());
            if !gap.is_zero() {
                std::thread::sleep(gap);
            }
            if i % 80 == 79 {
                io.write_output(b"\r\n$ ");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        samples.sort_unstable();
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let at = |q: f64| ms(samples[((samples.len() - 1) as f64 * q).round() as usize]);
        let mean = samples.iter().map(|d| ms(*d)).sum::<f64>() / samples.len() as f64;
        println!(
            "key to echo on screen, {hz} Hz, {mode:12}: {} keys, p50 {:.2} ms, p95 {:.2} ms, max {:.2} ms, mean {mean:.2} ms (a period is {:.2} ms)",
            samples.len(),
            at(0.5),
            at(0.95),
            at(1.0),
            1e3 / hz as f64
        );
    }
    let report = stage.stop().unwrap();
    let stats = content.join().unwrap();
    io.close();
    let _ = echo.join();
    println!(
        "takes {}, rows copied {}, frames skipped {}",
        stats.reads, stats.rows_filled, report.counters.frames_skipped
    );
}
