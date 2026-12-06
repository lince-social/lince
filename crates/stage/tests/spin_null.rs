//! Nodes the Stage turns at a constant rate (`PropPatch::Spin`, DS-94) on a Stage with no GPU and a
//! virtual clock: a node is written when its rim would have moved half a device pixel and never
//! before; the cadence follows the view's zoom; nothing while no view shows the item, and the
//! angle of now when one shows it again; a rate of 0; a later `SetLocal`, `Spin` or `Remove`; hit
//! regions and anchored cards follow each write. The test plays Content.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::shell::spin::turned;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::gpu::NONE;
use lince_wire::hit::{CursorShape, HitMap, HitRegion, NodeRef, hit_flags};
use lince_wire::screen::Visible;
use lince_wire::time::test_clock::VirtualClock;
use lince_wire::{
    AnchoredLayout, Arrangement, CardPoint, ContentEnds, ItemId, ItemUpdate, PointerKind,
    PropPatch, ShellRequest, SpawnMode, SpawnRow, StyleId, Txn, UiEvent, button, slots,
};
use std::collections::VecDeque;
use std::f64::consts::FRAC_PI_2;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
/// 60 Hz.
const PERIOD: u64 = 16_666_667;
const SEC: u64 = 1_000_000_000;
/// The dial's node, the pivot of its turn (the middle of its 200 × 200 item) and its transform
/// at the epoch.
const NODE: u32 = slots::INNER;
const PIVOT: [f32; 2] = [100.0, 100.0];
const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
const CARD: [f32; 2] = [120.0, 40.0];

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

struct CallExt {
    fd: OwnedFd,
    calls: Arc<Mutex<VecDeque<Call>>>,
}

impl StageExtension<NullHost> for CallExt {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.fd.as_fd()]
    }
    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: lince_stage::time::Ns) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.fd, &mut buf);
        while let Some(f) = self.calls.lock().expect("calls").pop_front() {
            f(stage);
        }
    }
    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, _events: &[SurfaceEvent]) {}
}

struct Rig {
    stage: StageHandle,
    content: ContentEnds,
    clock: Arc<VirtualClock>,
    calls: Arc<Mutex<VecDeque<Call>>>,
    kick: OwnedFd,
    turn: u64,
    dial: ItemId,
}

fn near(a: [f32; 6], b: [f32; 6]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
}

impl Rig {
    fn call<R: Send + 'static>(
        &mut self,
        f: impl FnOnce(&mut Stage<NullHost>) -> R + Send + 'static,
    ) -> R {
        let (tx, rx) = mpsc::channel();
        self.calls
            .lock()
            .expect("calls")
            .push_back(Box::new(move |s| {
                let _ = tx.send(f(s));
            }));
        rustix::io::write(&self.kick, &1u64.to_ne_bytes()).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    /// One transaction, returning once the Stage has applied it.
    fn txn(&mut self, f: impl FnOnce(&mut Txn)) {
        self.turn += 1;
        let mut t = Box::new(Txn {
            turn: self.turn,
            ..Default::default()
        });
        f(&mut t);
        self.content.txn_tx.send(t);
        self.content.txn_tx.flush();
        let n = self.turn;
        assert!(
            self.stage
                .wait_until(PATIENCE, |s| s.txns.load(Ordering::Relaxed) >= n),
            "transaction {n} applied"
        );
    }

    fn request(&mut self, req: ShellRequest) {
        self.txn(|t| t.shell.push(req));
    }

    fn props(&mut self, props: Vec<PropPatch>) {
        let dial = self.dial;
        self.txn(|t| {
            t.items.push(ItemUpdate {
                item: dial,
                props,
                ..Default::default()
            })
        });
    }

    /// The dial's node turned at `rate` rad/s from angle 0 at `epoch`, its rim `radius` px out.
    fn spin(&mut self, rate: f64, epoch: u64, radius: f32) {
        self.props(vec![PropPatch::Spin {
            slot: NODE,
            xf: IDENTITY,
            pivot: PIVOT,
            rate,
            epoch,
            radius,
            step_px: 0.5,
            upright: false,
        }]);
    }

    /// The nodes the Stage wrote on its own so far (not the write a `Spin` itself makes), and the
    /// dial's node as it stands.
    fn written(&mut self) -> (u64, [f32; 6]) {
        self.call(|s| {
            (
                s.spin_counts()[0],
                s.node_transform(NODE).expect("the node"),
            )
        })
    }

    fn spinning(&mut self) -> usize {
        self.call(|s| s.spinning())
    }

    /// Moves the clock on through the Stage: a turn at each thing due on the way.
    fn step(&mut self, ns: u64) {
        assert!(self.stage.step_clock(ns), "the Stage answers");
    }

    /// Everything sent to the Stage's control ring before is handled.
    fn barrier(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }

    fn camera(&mut self, centre: [f64; 2], zoom: f64) {
        self.stage.send(StageCtl::Camera {
            view: 0,
            centre,
            zoom,
        });
        self.barrier();
    }

    /// An item's box, once it rests at `want`.
    fn wait_box(&mut self, item: ItemId, what: &str, want: ([f64; 2], [f32; 2])) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (tx, rx) = mpsc::channel();
            self.stage.send(StageCtl::ItemBox { item, reply: tx });
            let b = rx.recv_timeout(PATIENCE).expect("reply");
            if b.is_some_and(|(c, s)| {
                (c[0] - want.0[0]).abs() < 0.05
                    && (c[1] - want.0[1]).abs() < 0.05
                    && (s[0] - want.1[0]).abs() < 0.05
                    && (s[1] - want.1[1]).abs() < 0.05
            }) {
                return;
            }
            assert!(Instant::now() < deadline, "{what}: {b:?}, want {want:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A left press and release at output point `at`: the node of the dial's region that takes
    /// the press.
    fn press(&mut self, at: [f64; 2]) -> NodeRef {
        while self.content.ui_rx.recv().is_some() {}
        self.stage.send(StageCtl::Pointer {
            output: 0,
            pos: at,
            kind: PointerCtl::Press {
                button: button::LEFT,
            },
        });
        self.stage.send(StageCtl::Pointer {
            output: 0,
            pos: at,
            kind: PointerCtl::Release {
                button: button::LEFT,
            },
        });
        let dial = self.dial;
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.content.ui_rx.recv() {
                if let UiEvent::Pointer {
                    item,
                    node,
                    kind: PointerKind::Press { .. },
                    ..
                } = e
                    && item == dial
                {
                    return node;
                }
            }
            assert!(
                Instant::now() < deadline,
                "a press at {at:?} reaches the dial"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Steps a refresh at a time until the output shows the content of every transaction sent
    /// (a press is tested against the hit map the screen shows).
    fn shown(&mut self) {
        let (turn, dial) = (self.turn, self.dial);
        for _ in 0..30 {
            self.step(PERIOD);
            let (tx, rx) = mpsc::channel();
            self.stage.send(StageCtl::HitProbe {
                item: dial,
                reply: tx,
            });
            if rx.recv_timeout(PATIENCE).expect("probe").flipped_turn[0] >= turn {
                return;
            }
        }
        panic!("the output shows turn {turn}");
    }
}

/// A Stage on a virtual clock with one 800 × 480 output at 60 Hz whose canvas (zoom 1 on the
/// origin) shows the dial: an item of 200 × 200 at the origin — its space starts at output point
/// (300, 140) — with one inner node, the identity.
fn start() -> Rig {
    let clock = VirtualClock::new();
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let fd = rustix::event::eventfd(
        0,
        rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
    )
    .expect("eventfd");
    let kick = fd.try_clone().expect("dup");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let ext = CallExt {
        fd,
        calls: calls.clone(),
    };
    let output = HeadlessOutput {
        name: "V".into(),
        width: 800,
        height: 480,
        period_ns: PERIOD,
        scale: 1.0,
        phase_offset_ns: 0,
    };
    let cfg = NullStageConfig {
        outputs: vec![output],
        clock: Some(clock.clone()),
        ..Default::default()
    };
    let (stage, _grants, dial) = spawn_null_with(cfg, ends, move |s| {
        let ws = s.add_workspace();
        let v = s.add_view(0, ws);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let dial = s
            .add_item(
                ws,
                Pose::flat(0.0, 0.0),
                [100.0, 100.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .expect("dial");
        (dial, ext)
    })
    .expect("stage");
    let mut r = Rig {
        stage,
        content,
        clock,
        calls,
        kick,
        turn: 0,
        dial,
    };
    r.props(vec![PropPatch::Add {
        slot: NODE,
        parent: NONE,
        xf: IDENTITY,
        flags: 0,
        opacity: 1.0,
    }]);
    r.step(4 * PERIOD);
    r
}

#[test]
fn a_node_is_written_when_its_rim_would_have_moved_half_a_pixel_and_never_before() {
    let mut r = start();
    let t0 = r.clock.now();
    r.spin(0.01, t0, 100.0);
    assert_eq!(r.spinning(), 1);
    let (n, xf) = r.written();
    assert!(
        n == 0 && near(xf, IDENTITY),
        "set at its angle now, 0: {n} {xf:?}"
    );
    r.step(400_000_000);
    let (n, xf) = r.written();
    assert!(
        n == 0 && near(xf, IDENTITY),
        "nothing before it is due: {n} {xf:?}"
    );
    r.step(200_000_000);
    let (n, xf) = r.written();
    assert!(
        n == 1 && near(xf, turned(&IDENTITY, PIVOT, 0.005, false)),
        "{n} {xf:?}"
    );
    r.step(SEC);
    let (n, xf) = r.written();
    assert!(
        n == 3 && near(xf, turned(&IDENTITY, PIVOT, 0.015, false)),
        "{n} {xf:?}"
    );
    assert_eq!(
        r.clock.now(),
        t0 + 1_600_000_000,
        "the clock moved as stepped"
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn the_cadence_follows_the_views_zoom() {
    let mut r = start();
    let t0 = r.clock.now();
    r.spin(0.01, t0, 100.0);
    r.step(2 * SEC);
    assert_eq!(r.written().0, 4);
    r.camera([0.0, 0.0], 2.0);
    r.step(SEC);
    assert_eq!(r.written().0, 8);
    r.camera([0.0, 0.0], 0.5);
    r.step(2 * SEC);
    assert_eq!(r.written().0, 10);
    r.camera([0.0, 0.0], 0.25);
    r.step(3 * SEC);
    assert_eq!(r.written().0, 10);
    r.camera([0.0, 0.0], 1.0);
    let (n, xf) = r.written();
    assert!(
        n == 11 && near(xf, turned(&IDENTITY, PIVOT, 0.08, false)),
        "{n} {xf:?}"
    );
    assert_eq!(r.clock.now(), t0 + 8 * SEC);
    r.stage.stop().expect("clean stop");
}

#[test]
fn an_item_no_view_shows_is_not_written_and_has_the_angle_of_now_when_one_shows_it() {
    let mut r = start();
    let dial = r.dial;
    let t0 = r.clock.now();
    r.spin(0.01, t0, 100.0);
    r.step(600_000_000);
    assert_eq!(r.written().0, 1);
    r.request(ShellRequest::Visible {
        item: dial,
        visible: Visible::Shown(false),
    });
    r.step(10 * SEC);
    let (n, xf) = r.written();
    assert!(
        n == 1 && near(xf, turned(&IDENTITY, PIVOT, 0.005, false)),
        "hidden, it keeps what it had: {n} {xf:?}"
    );
    r.request(ShellRequest::Visible {
        item: dial,
        visible: Visible::Shown(true),
    });
    let (n, xf) = r.written();
    assert!(
        n == 2 && near(xf, turned(&IDENTITY, PIVOT, 0.106, false)),
        "{n} {xf:?}"
    );
    r.camera([5000.0, 0.0], 1.0);
    r.step(5 * SEC);
    assert_eq!(r.written().0, 2);
    r.camera([0.0, 0.0], 1.0);
    let (n, xf) = r.written();
    assert!(
        n == 3 && near(xf, turned(&IDENTITY, PIVOT, 0.156, false)),
        "{n} {xf:?}"
    );
    r.step(500_000_000);
    let (n, xf) = r.written();
    assert!(
        n == 4 && near(xf, turned(&IDENTITY, PIVOT, 0.161, false)),
        "{n} {xf:?}"
    );
    assert_eq!(r.clock.now(), t0 + 16_100_000_000);
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_rate_of_zero_rests_and_a_later_transform_turn_or_removal_replaces_a_turn() {
    let mut r = start();
    let moved = [1.0, 0.0, 0.0, 1.0, 5.0, 7.0];
    let t0 = r.clock.now();
    r.props(vec![PropPatch::Spin {
        slot: NODE,
        xf: moved,
        pivot: PIVOT,
        rate: 0.0,
        epoch: t0,
        radius: 100.0,
        step_px: 0.5,
        upright: false,
    }]);
    assert_eq!(r.spinning(), 0);
    r.step(5 * SEC);
    let (n, xf) = r.written();
    assert!(n == 0 && near(xf, moved), "{n} {xf:?}");
    let t1 = r.clock.now();
    r.spin(0.01, t1 - 20 * SEC, 100.0);
    let (n, xf) = r.written();
    assert!(
        n == 0 && near(xf, turned(&IDENTITY, PIVOT, 0.2, false)),
        "{n} {xf:?}"
    );
    r.step(600_000_000);
    let (n, xf) = r.written();
    assert!(
        n == 1 && near(xf, turned(&IDENTITY, PIVOT, 0.205, false)),
        "{n} {xf:?}"
    );
    r.props(vec![PropPatch::SetLocal {
        slot: NODE,
        xf: moved,
    }]);
    assert_eq!(r.spinning(), 0);
    r.step(5 * SEC);
    let (n, xf) = r.written();
    assert!(n == 1 && near(xf, moved), "{n} {xf:?}");
    let t2 = r.clock.now();
    r.spin(0.01, t2, 100.0);
    r.spin(0.02, t2, 100.0);
    assert_eq!(r.spinning(), 1);
    r.step(300_000_000);
    let (n, xf) = r.written();
    assert!(
        n == 2 && near(xf, turned(&IDENTITY, PIVOT, 0.005, false)),
        "{n} {xf:?}"
    );
    r.props(vec![PropPatch::Remove { slot: NODE }]);
    assert_eq!(r.spinning(), 0);
    r.step(SEC);
    assert_eq!(r.call(|s| s.spin_counts()[0]), 2);
    r.stage.stop().expect("clean stop");
}

#[test]
fn an_upright_node_goes_round_without_turning_and_is_written_in_its_dials_turn() {
    let mut r = start();
    const LABEL: u32 = NODE + 1;
    let at = [1.0, 0.0, 0.0, 1.0, 180.0, 100.0];
    let t0 = r.clock.now();
    r.props(vec![
        PropPatch::Add {
            slot: LABEL,
            parent: NONE,
            xf: at,
            flags: 0,
            opacity: 1.0,
        },
        PropPatch::Spin {
            slot: NODE,
            xf: IDENTITY,
            pivot: PIVOT,
            rate: 0.01,
            epoch: t0,
            radius: 100.0,
            step_px: 0.5,
            upright: false,
        },
        PropPatch::Spin {
            slot: LABEL,
            xf: at,
            pivot: PIVOT,
            rate: 0.01,
            epoch: t0,
            radius: 100.0,
            step_px: 0.5,
            upright: true,
        },
    ]);
    assert_eq!(r.spinning(), 2);
    for k in 1..=12u64 {
        r.step(500_000_000);
        let (n, dial, label, written) = r.call(|s| {
            (
                s.spin_counts()[0],
                s.node_transform(NODE).expect("dial"),
                s.node_transform(LABEL).expect("label"),
                (s.spin_written(NODE), s.spin_written(LABEL)),
            )
        });
        assert_eq!(n, 2 * k, "both written at each of {k} half seconds");
        let (Some((angle, when)), Some(label_written)) = written else {
            panic!("both turn")
        };
        assert_eq!(
            (angle, when),
            label_written,
            "in the same turn, at the same angle"
        );
        assert_eq!(when, t0 + k * 500_000_000);
        assert_eq!(
            label[..4],
            [1.0, 0.0, 0.0, 1.0],
            "upright to the bit at write {k}"
        );
        let origin = lince_stage::scene::nodes::apply(&dial, [180.0, 100.0]);
        assert!(
            (label[4] - origin[0]).abs() < 1e-3 && (label[5] - origin[1]).abs() < 1e-3,
            "it went round with the dial: {label:?} against {origin:?}"
        );
        assert!(
            near(dial, turned(&IDENTITY, PIVOT, 0.005 * k as f64, false)),
            "the dial itself turns"
        );
    }
    r.stage.stop().expect("clean stop");
}

#[test]
fn hit_regions_and_cards_beside_the_nodes_points_follow_each_write() {
    let mut r = start();
    let dial = r.dial;
    let map = Arc::new(HitMap::new(vec![
        HitRegion::rect(
            [0.0, 0.0, 200.0, 200.0],
            NodeRef(1),
            1,
            hit_flags::CLICK,
            CursorShape::Default,
        ),
        HitRegion {
            node: NODE,
            ..HitRegion::rect(
                [165.0, 90.0, 30.0, 20.0],
                NodeRef(7),
                1,
                hit_flags::CLICK,
                CursorShape::Pointer,
            )
        },
    ]));
    r.txn(|t| {
        t.items.push(ItemUpdate {
            item: dial,
            hit: Some(map),
            ..Default::default()
        })
    });
    let rows = vec![SpawnRow {
        key: 1,
        record: 1,
        order: 1,
        group: [lince_wire::NO_GROUP; 2],
        size: CARD,
        title: "card".into(),
        colour: 0xFF30_3030,
    }];
    r.request(ShellRequest::Spawn {
        owner: dial,
        batch: 1,
        rows,
        mode: SpawnMode::AtSource,
    });
    let deadline = Instant::now() + PATIENCE;
    let card = loop {
        let spawned = std::iter::from_fn(|| r.content.ui_rx.recv()).find_map(|e| match e {
            UiEvent::Spawned { owner, items, .. } if owner == dial => {
                items.first().map(|(_, item)| *item)
            }
            _ => None,
        });
        if let Some(card) = spawned {
            break card;
        }
        assert!(Instant::now() < deadline, "the card is spawned");
        std::thread::sleep(Duration::from_millis(2));
    };
    let layout = AnchoredLayout {
        node: NODE,
        centre: PIVOT,
        radius: 80.0,
        slide: false,
        string: Some(StyleId(2)),
        ..AnchoredLayout::default()
    };
    r.request(ShellRequest::Arrange {
        owner: dial,
        arrangement: Arrangement::Anchored(layout),
    });
    r.request(ShellRequest::CardAnchors {
        owner: dial,
        points: vec![CardPoint {
            key: 1,
            node: None,
            at: [180.0, 100.0],
            colour: 0x7340_4040,
        }],
    });
    r.wait_box(card, "the card right of the face", ([170.0, 0.0], CARD));
    r.shown();
    assert_eq!(
        r.press([480.0, 240.0]),
        NodeRef(7),
        "the control at the right end"
    );
    let rate = FRAC_PI_2 / (90.0 * PERIOD as f64 * 1e-9);
    let t0 = r.clock.now();
    r.spin(rate, t0, 80.0);
    r.step(90 * PERIOD);
    let (n, xf) = r.written();
    assert!(
        n == 90 && near(xf, turned(&IDENTITY, PIVOT, FRAC_PI_2, false)),
        "{n} {xf:?}"
    );
    assert_eq!(
        r.press([400.0, 320.0]),
        NodeRef(7),
        "the control went round with its node"
    );
    assert_eq!(
        r.press([480.0, 240.0]),
        NodeRef(1),
        "the body where the control was"
    );
    r.wait_box(card, "the card below the face", ([0.0, 130.0], CARD));
    r.stage.stop().expect("clean stop");
}

/// Measures the Stage's own side of a turn (build with `--features measure`, `-- --ignored
/// --nocapture`): the look a turn of the Stage pays while a node turns and no write is due, and a
/// write — the node's table entry and the damage — alone and with 12 cards resting beside the
/// node's points, each placed again. Three runs of 200,000 looks and 2,000 writes each; the clock
/// is the test's, moved on by one interval before each write.
#[test]
#[cfg(feature = "measure")]
#[ignore = "a measurement: build with --features measure"]
fn measure_a_look_and_a_write_of_a_node_the_stage_turns() {
    for cards in [0u64, 12] {
        let mut r = start();
        let dial = r.dial;
        if cards > 0 {
            let rows: Vec<SpawnRow> = (1..=cards)
                .map(|key| SpawnRow {
                    key,
                    record: key,
                    order: key as u32,
                    group: [lince_wire::NO_GROUP; 2],
                    size: CARD,
                    title: "card".into(),
                    colour: 0xFF30_3030,
                })
                .collect();
            r.request(ShellRequest::Spawn {
                owner: dial,
                batch: 1,
                rows,
                mode: SpawnMode::AtSource,
            });
            let layout = AnchoredLayout {
                node: NODE,
                centre: PIVOT,
                radius: 80.0,
                slide: false,
                string: Some(StyleId(2)),
                ..AnchoredLayout::default()
            };
            r.request(ShellRequest::Arrange {
                owner: dial,
                arrangement: Arrangement::Anchored(layout),
            });
            let points = (1..=cards).map(|key| {
                let a = key as f32 / cards as f32 * std::f32::consts::TAU;
                CardPoint {
                    key,
                    node: None,
                    at: [100.0 + 80.0 * a.cos(), 100.0 + 80.0 * a.sin()],
                    colour: 0x7340_4040,
                }
            });
            r.request(ShellRequest::CardAnchors {
                owner: dial,
                points: points.collect(),
            });
            r.step(4 * PERIOD);
        }
        let t0 = r.clock.now();
        r.spin(0.01, t0, 100.0);
        let (mut looks, mut writes) = (Vec::new(), Vec::new());
        for _ in 0..3 {
            let clock = r.clock.clone();
            let (look, write) = r.call(move |s| {
                let t = Instant::now();
                for _ in 0..200_000 {
                    assert!(
                        !std::hint::black_box(s.spins_due()),
                        "nothing is due while the clock stands"
                    );
                }
                let look = t.elapsed().as_nanos() as f64 / 200_000.0;
                let t = Instant::now();
                for _ in 0..2_000 {
                    clock.advance(500_000_000);
                    assert!(s.spins_due(), "one write per interval");
                }
                (look, t.elapsed().as_nanos() as f64 / 2_000.0)
            });
            looks.push(look);
            writes.push(write);
            r.step(4 * PERIOD);
        }
        looks.sort_by(f64::total_cmp);
        writes.sort_by(f64::total_cmp);
        println!(
            "{cards} cards beside the node: a look with nothing due {:.0} ns [{:.0}–{:.0}]; a write {:.2} µs [{:.2}–{:.2}]",
            looks[1],
            looks[0],
            looks[2],
            writes[1] / 1e3,
            writes[0] / 1e3,
            writes[2] / 1e3
        );
        r.stage.stop().expect("clean stop");
    }
}
