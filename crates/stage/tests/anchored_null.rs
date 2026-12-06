//! Cards anchored to points of their owner (C2 i; DS-93 — the Time Castle's floating cards) on a
//! Stage with no GPU: each card beside its point, clear of the owner's disc and of the others; a
//! card with no point hidden; a card that grows; the owner moved; a node that turns; strings; a
//! card dropped on another side, never saved. The test plays Content.

use lince_scene::{Batch, BatchSink, Pid};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::gpu::NONE;
use lince_wire::{
    AnchoredLayout, Arrangement, CardPoint, ContentEnds, ItemId, ItemUpdate, PropPatch,
    ShellRequest, SpawnMode, SpawnRow, StyleId, Txn, UiEvent, button, slots,
};
use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const CARD: [f32; 2] = [120.0, 40.0];

struct ChanSink(mpsc::Sender<Batch>);

impl BatchSink for ChanSink {
    fn push(&mut self, batch: Batch) {
        let _ = self.0.send(batch);
    }
    fn pump(&mut self) -> bool {
        true
    }
}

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
    calls: Arc<Mutex<VecDeque<Call>>>,
    kick: OwnedFd,
    batches: mpsc::Receiver<Batch>,
    turn: u64,
    owner: ItemId,
    ws: u8,
}

type Box2 = ([f64; 2], [f32; 2]);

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

    fn txn(&mut self, f: impl FnOnce(&mut Txn)) {
        self.turn += 1;
        let mut t = Box::new(Txn {
            turn: self.turn,
            ..Default::default()
        });
        f(&mut t);
        self.content.txn_tx.send(t);
        self.content.txn_tx.flush();
    }

    fn request(&mut self, req: ShellRequest) {
        self.txn(|t| t.shell.push(req));
    }

    /// An item's box and whether it is hidden.
    fn state(&mut self, item: ItemId) -> (Box2, bool) {
        self.call(move |s| {
            let row = s.item_row(item).expect("row") as usize;
            let pl = &s.shell().placements;
            (
                (
                    [pl.resolved[row].pos[0], pl.resolved[row].pos[1]],
                    [2.0 * pl.half_ext[row][0], 2.0 * pl.half_ext[row][1]],
                ),
                pl.hidden(row as u32),
            )
        })
    }

    fn wait_box(&mut self, item: ItemId, what: &str, want: Box2) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let (b, hidden) = self.state(item);
            if !hidden
                && (b.0[0] - want.0[0]).abs() < 0.05
                && (b.0[1] - want.0[1]).abs() < 0.05
                && (b.1[0] - want.1[0]).abs() < 0.05
                && (b.1[1] - want.1[1]).abs() < 0.05
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{what}: {b:?} hidden {hidden}, want {want:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_hidden(&mut self, item: ItemId, what: &str, hidden: bool) {
        let deadline = Instant::now() + PATIENCE;
        while self.state(item).1 != hidden {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn barrier(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::HitProbe { item: 0, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers");
    }

    /// The strings drawn in the workspace: for each, where it starts (its point) and the card it
    /// ends at.
    fn strings(&mut self) -> Vec<([f64; 2], Option<ItemId>)> {
        let ws = self.ws;
        self.call(move |s| {
            let pl = &s.shell().placements;
            let mut out: Vec<([f64; 2], Option<ItemId>)> = s.shell().workspaces[ws as usize]
                .edges
                .iter()
                .map(|e| {
                    let p = pl.resolved[e.a as usize].pos;
                    let card = match pl.content[e.b as usize] {
                        lince_stage::shell::placements::ContentRef::Native(i) => Some(i),
                        _ => None,
                    };
                    ([p[0], p[1]], card)
                })
                .collect();
            out.sort_by_key(|a| a.1);
            out
        })
    }

    /// Spawns cards for `keys` and returns their items, in that order.
    fn spawn(&mut self, keys: &[u64]) -> Vec<ItemId> {
        let owner = self.owner;
        let rows: Vec<SpawnRow> = keys
            .iter()
            .map(|&key| SpawnRow {
                key,
                record: key,
                order: key as u32,
                group: [lince_wire::NO_GROUP; 2],
                size: CARD,
                title: "card".into(),
                colour: 0xFF30_3030,
            })
            .collect();
        self.request(ShellRequest::Spawn {
            owner,
            batch: 1,
            rows,
            mode: SpawnMode::AtSource,
        });
        let deadline = Instant::now() + PATIENCE;
        loop {
            while let Some(e) = self.content.ui_rx.recv() {
                if let UiEvent::Spawned {
                    owner: o, items, ..
                } = e
                    && o == owner
                {
                    return keys
                        .iter()
                        .map(|k| items.iter().find(|(key, _)| key == k).expect("spawned").1)
                        .collect();
                }
            }
            assert!(Instant::now() < deadline, "the cards are spawned");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// The owner's layout: its face a disc of radius 80 about the middle of its 200 × 200 box, the
/// product's distances.
fn layout(node: u32) -> AnchoredLayout {
    AnchoredLayout {
        node,
        centre: [100.0, 100.0],
        radius: 80.0,
        slide: false,
        string: Some(StyleId(2)),
        ..AnchoredLayout::default()
    }
}

fn points(at: &[(u64, [f32; 2])]) -> Vec<CardPoint> {
    at.iter()
        .map(|&(key, at)| CardPoint {
            key,
            node: None,
            at,
            colour: 0x7340_4040,
        })
        .collect()
}

/// The canvas (view 0, 800 × 480 at zoom 1 on the origin) with the owner, 200 × 200 at the
/// origin: its space starts at world (−100, −100).
fn start() -> Rig {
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
    let (tx, batches) = mpsc::channel();
    let (stage, _grants, (owner, ws)) =
        spawn_null_with(NullStageConfig::default(), ends, move |s| {
            let ws = s.add_workspace();
            let v = s.add_view(0, ws);
            s.set_camera(v, [0.0, 0.0], 1.0);
            s.set_workspace_pid(ws, Pid(0xC00));
            let owner = s
                .add_item(
                    ws,
                    Pose::flat(0.0, 0.0),
                    [100.0, 100.0, 0.0],
                    0xFF20_2020,
                    Authority::Authored,
                )
                .expect("owner");
            s.set_item_pid(owner, Pid(0xA00));
            s.set_batch_sink(Box::new(ChanSink(tx)));
            ((owner, ws), ext)
        })
        .expect("stage");
    let mut r = Rig {
        stage,
        content,
        calls,
        kick,
        batches,
        turn: 0,
        owner,
        ws,
    };
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    while r.content.ui_rx.recv().is_some() {}
    r
}

#[test]
fn cards_rest_beside_their_points_and_go_with_their_owner() {
    let mut r = start();
    let owner = r.owner;
    let cards = r.spawn(&[1, 2, 3, 4]);
    let [a, b, c, d] = [cards[0], cards[1], cards[2], cards[3]];
    r.request(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::Anchored(layout(0)),
    });
    r.request(ShellRequest::CardAnchors {
        owner,
        points: points(&[
            (1, [180.0, 100.0]),
            (2, [100.0, 180.0]),
            (3, [180.0, 100.0]),
        ]),
    });
    r.wait_box(
        a,
        "A right of the face",
        ([-100.0 + 180.0 + 30.0 + 60.0, 0.0], CARD),
    );
    r.wait_box(
        b,
        "B below the face",
        ([0.0, -100.0 + 180.0 + 30.0 + 20.0], CARD),
    );
    r.wait_box(c, "C off A", ([170.0, 48.1], CARD));
    r.wait_hidden(d, "a card with no point is hidden", true);
    assert_eq!(r.strings(), {
        let mut s = vec![
            ([80.0, 0.0], Some(a)),
            ([0.0, 80.0], Some(b)),
            ([80.0, 0.0], Some(c)),
        ];
        s.sort_by_key(|x| x.1);
        s
    });
    r.txn(|t| {
        t.items.push(ItemUpdate {
            item: a,
            natural: Some([120.0, 80.0]),
            ..Default::default()
        })
    });
    r.wait_box(a, "A taller", ([170.0, 0.0], [120.0, 80.0]));
    r.wait_box(c, "C further down", ([170.0, 68.1], CARD));
    r.request(ShellRequest::CardAnchors {
        owner,
        points: points(&[(1, [180.0, 100.0]), (2, [100.0, 180.0]), (4, [20.0, 100.0])]),
    });
    r.wait_hidden(c, "C hides", true);
    r.wait_box(
        d,
        "D left of the face",
        ([-100.0 + 20.0 - 30.0 - 60.0, 0.0], CARD),
    );
    assert_eq!(r.strings().len(), 3);
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [430.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [460.0, 240.0],
        kind: PointerCtl::Motion,
    });
    r.wait_box(a, "A rides with the owner", ([230.0, 0.0], [120.0, 80.0]));
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [460.0, 240.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    r.wait_box(b, "B went with it", ([60.0, 130.0], CARD));
    r.wait_box(d, "and D", ([-110.0, 0.0], CARD));
    r.barrier();
    let saved: Vec<Pid> = r
        .batches
        .try_iter()
        .flat_map(|b| b.ops)
        .map(|op| match op {
            lince_scene::SceneOp::SetPlacement { pid, .. } => pid,
            other => panic!("only the owner's place is saved: {other:?}"),
        })
        .collect();
    assert!(!saved.is_empty() && saved.iter().all(|p| *p == Pid(0xA00)));
    r.stage.stop().expect("clean stop");
}

#[test]
fn cards_follow_a_node_that_turns_and_keep_the_side_they_were_dropped_on() {
    let mut r = start();
    let owner = r.owner;
    let cards = r.spawn(&[1]);
    let a = cards[0];
    let node = slots::INNER;
    r.txn(|t| {
        t.items.push(ItemUpdate {
            item: owner,
            props: vec![PropPatch::Add {
                slot: node,
                parent: NONE,
                xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                flags: 0,
                opacity: 1.0,
            }],
            ..Default::default()
        })
    });
    r.request(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::Anchored(layout(node)),
    });
    r.request(ShellRequest::CardAnchors {
        owner,
        points: points(&[(1, [180.0, 100.0])]),
    });
    r.wait_box(a, "A right of the face", ([170.0, 0.0], CARD));
    r.txn(|t| {
        t.items.push(ItemUpdate {
            item: owner,
            props: vec![PropPatch::SetLocal {
                slot: node,
                xf: [0.0, 1.0, -1.0, 0.0, 200.0, 0.0],
            }],
            ..Default::default()
        })
    });
    r.wait_box(a, "A below the face", ([0.0, 130.0], CARD));
    assert_eq!(
        r.strings(),
        vec![([0.0, 80.0], Some(a))],
        "its string starts at the turned point"
    );
    assert!(r.stage.settle(Duration::from_millis(20), PATIENCE));
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 370.0],
        kind: PointerCtl::Press {
            button: button::RIGHT,
        },
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [500.0, 330.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [550.0, 310.0],
        kind: PointerCtl::Motion,
    });
    r.stage.send(StageCtl::Pointer {
        output: 0,
        pos: [550.0, 310.0],
        kind: PointerCtl::Release {
            button: button::RIGHT,
        },
    });
    r.barrier();
    r.barrier();
    let rested = r.state(a).0.0;
    assert!(
        rested[0] > 100.0 && rested[1] < 125.0 && rested != [150.0, 70.0],
        "A rests right of its point: {rested:?}"
    );
    assert_eq!(
        r.batches.try_iter().count(),
        0,
        "a card beside a point is never saved"
    );
    r.request(ShellRequest::CardAnchors {
        owner,
        points: points(&[(1, [180.0, 100.0])]),
    });
    r.barrier();
    r.barrier();
    assert_eq!(
        r.state(a).0.0,
        rested,
        "the same side when its point comes again"
    );
    r.stage.stop().expect("clean stop");
}

#[test]
fn a_turning_anchor_does_not_shuffle_cards_at_the_same_side_of_the_clock() {
    let mut r = start();
    let owner = r.owner;
    let cards = r.spawn(&[1, 2]);
    let node = slots::INNER;
    let pivot = [100.0, 100.0];
    r.txn(|t| {
        t.items.push(ItemUpdate {
            item: owner,
            props: vec![PropPatch::Add {
                slot: node,
                parent: NONE,
                xf: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                flags: 0,
                opacity: 1.0,
            }],
            ..Default::default()
        })
    });
    r.request(ShellRequest::Arrange {
        owner,
        arrangement: Arrangement::Anchored(layout(0)),
    });
    let mut anchors = points(&[(1, [180.0, 100.0]), (2, [180.0, 100.0])]);
    anchors[0].node = Some(node);
    r.request(ShellRequest::CardAnchors {
        owner,
        points: anchors,
    });
    r.wait_box(
        cards[1],
        "the fixed card settles below its neighbour",
        ([170.0, 48.1], CARD),
    );
    let fixed = r.state(cards[1]).0;
    for step in 1..=12 {
        let xf = lince_stage::shell::spin::turned(
            &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            pivot,
            step as f64 * 0.002,
            false,
        );
        r.txn(|t| {
            t.items.push(ItemUpdate {
                item: owner,
                props: vec![PropPatch::SetLocal { slot: node, xf }],
                ..Default::default()
            })
        });
        r.barrier();
        assert_eq!(r.state(cards[1]).0, fixed, "the fixed card keeps its slot");
        let (([x, y], _), _) = r.state(cards[0]);
        assert!(
            (x - 170.0).abs() < 1.0 && y.abs() < 1.0,
            "small motion: {x}, {y}"
        );
        assert!(fixed.0[1] - y >= 47.99, "the cards stay apart");
    }
    let string = r
        .strings()
        .into_iter()
        .find(|(_, item)| *item == Some(cards[0]))
        .unwrap();
    assert!(string.0[1] > 1.0, "the string follows the turning anchor");
    r.stage.stop().expect("clean stop");
}
