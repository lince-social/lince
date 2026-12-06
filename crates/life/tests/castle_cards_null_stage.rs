//! The Time Castle's floating cards and its turned dial through the real Stage on its null host
//! (stage DS-93, DS-94; DECISIONS LF-29, LF-30): the Stage itself places each card beside its
//! point of the dial, clear of the face and of the other cards, and joins each to its band with a
//! string; a real press on a card, routed by the Stage's own hit test, selects its entry; and a
//! fixed cursor's dial with its twelve labels are nodes the Stage turns. Content runs its real
//! loop on its own thread; the schedule comes through the live bus; the wall clock is frozen.

mod common;

use lince_content::bus::{Body, BusEnds, Envelope, Request, Snapshot, Value};
use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_life::castle::geometry::Cursor;
use lince_life::castle::{CastleDef, RECORD_SELECTED};
use lince_life::civil::MINUTE;
use lince_life::{Kind, Life};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null_with};
use lince_stage::host::null::NullHost;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, Stage};
use lince_stage::surfaces::{StageExtension, SurfaceEvent};
use lince_wire::{ItemId, button};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const SUB: u32 = 70;
const PATIENCE: Duration = Duration::from_secs(30);
/// The face's centre on the output (world = device), and the disc the cards stay clear of: the
/// rim (168 px) with its first lane of bands.
const CENTRE: [f64; 2] = [400.0, 240.0];
const FACE: f64 = 176.0;

type Call = Box<dyn FnOnce(&mut Stage<NullHost>) + Send>;

/// Runs the test's closures on the Stage thread.
struct CallExt {
    woken: UnixStream,
    calls: Arc<Mutex<VecDeque<Call>>>,
}

impl StageExtension<NullHost> for CallExt {
    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        vec![self.woken.as_fd()]
    }
    fn dispatch(&mut self, stage: &mut Stage<NullHost>, _now: lince_stage::time::Ns) {
        let mut buf = [0u8; 64];
        let _ = (&self.woken).read(&mut buf);
        while let Some(f) = self.calls.lock().expect("calls").pop_front() {
            f(stage);
        }
    }
    fn surface_events(&mut self, _stage: &mut Stage<NullHost>, _events: &[SurfaceEvent]) {}
}

struct Rig {
    stage: StageHandle,
    content: JoinHandle<Vec<u64>>,
    bus: lince_wire::Sender<Envelope>,
    requests: Arc<Mutex<Vec<Request>>>,
    /// The cards Content was told of: (entry key, item).
    cards: Arc<Mutex<Vec<(u64, ItemId)>>>,
    calls: Arc<Mutex<VecDeque<Call>>>,
    kick: UnixStream,
    _now: Arc<AtomicI64>,
    _dynamics: lince_wire::DynamicsEnds,
}

/// A 420 × 420 clock centred on the null host's 800 × 480 output, frozen at 10:00.
fn start(cursor: Cursor) -> Rig {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let (kick, woken) = UnixStream::pair().expect("a socket pair");
    woken.set_nonblocking(true).expect("nonblocking");
    let calls: Arc<Mutex<VecDeque<Call>>> = Arc::default();
    let ext = CallExt {
        woken,
        calls: calls.clone(),
    };
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (stage, grants, items) = spawn_null_with(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, CENTRE, 1.0);
        (
            [stage
                .add_item(
                    ws,
                    Pose::flat(CENTRE[0], CENTRE[1]),
                    [210.0, 210.0, 0.0],
                    0x0000_0000,
                    Authority::Authored,
                )
                .unwrap()],
            ext,
        )
    })
    .expect("the null host starts");
    let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let now = Arc::new(AtomicI64::new(common::T0));
    let n2 = now.clone();
    let cards: Arc<Mutex<Vec<(u64, ItemId)>>> = Arc::default();
    let seen = cards.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = common::catalogue();
        let life = Life::install(&mut c.w);
        life.clock()
            .set_source(std::rc::Rc::new(move || n2.load(Ordering::Relaxed)));
        let heard: std::rc::Rc<std::cell::RefCell<Vec<u64>>> = Default::default();
        let h2 = heard.clone();
        let name = c.w.rt.event_name(RECORD_SELECTED);
        c.w.listen(name, move |_, m| {
            h2.borrow_mut()
                .extend(m.payload.downcast_ref::<u64>().copied())
        });
        let clock = items[0];
        c.w.add_item(
            clock,
            "Time Castle",
            life.builder(Kind::TimeCastle(CastleDef {
                cursor,
                ..CastleDef::new(SUB, SUB + 1, "UTC")
            })),
        );
        c.w.on_turn_end(std::rc::Rc::new(move |w| {
            let found: Vec<(u64, ItemId)> = [1u64, 2]
                .iter()
                .filter_map(|key| w.item_of_row(clock, *key).map(|item| (*key, item)))
                .collect();
            *seen.lock().unwrap() = found;
        }));
        let ends = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: None,
            access: None,
            access_actions: None,
        };
        let _c = c.run(content_ends, Some(ends));
        heard.borrow().clone()
    });
    Rig {
        stage,
        content,
        bus,
        requests,
        cards,
        calls,
        kick,
        _now: now,
        _dynamics: dynamics,
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// How far a box (centre, size) is from the face's centre: 0 inside it.
fn distance(b: ([f64; 2], [f32; 2])) -> f64 {
    let d = |i: usize| ((b.0[i] - CENTRE[i]).abs() - f64::from(b.1[i]) * 0.5).max(0.0);
    (d(0) * d(0) + d(1) * d(1)).sqrt()
}

/// The gap between two boxes: 0 when they touch or overlap.
fn gap(a: ([f64; 2], [f32; 2]), b: ([f64; 2], [f32; 2])) -> f64 {
    let d = |i: usize| ((a.0[i] - b.0[i]).abs() - f64::from(a.1[i] + b.1[i]) * 0.5).max(0.0);
    d(0).max(d(1))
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
        self.kick.write_all(&[1]).expect("kick");
        rx.recv_timeout(PATIENCE).expect("the Stage ran the call")
    }

    fn item_box(&mut self, item: ItemId) -> Option<([f64; 2], [f32; 2])> {
        let (tx, rx) = mpsc::channel();
        self.stage.send(StageCtl::ItemBox { item, reply: tx });
        rx.recv_timeout(PATIENCE).expect("the Stage answers")
    }

    /// The day: Stand-up runs until 10:05, Review is ahead from 10:20 to 10:30.
    fn day(&mut self) {
        until("the schedule's query is open", || {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Subscribe { sub: SUB, .. }))
        });
        let entry = |key: u64, title: &str, from: i64, until: i64| {
            common::row(
                key,
                &[
                    ("head", Value::Text(title.into())),
                    ("origin", Value::Text("manual".into())),
                    ("schedule_category", Value::Text("timed".into())),
                    ("from_ms", Value::Int(common::T0 + from * MINUTE)),
                    ("until_ms", Value::Int(common::T0 + until * MINUTE)),
                    ("source_record", Value::Ids(Arc::from(vec![key + 1000]))),
                ],
            )
        };
        let rows = vec![entry(1, "Stand-up", -10, 5), entry(2, "Review", 20, 30)];
        self.bus.send(Envelope {
            stamp: 1,
            body: Body::Snapshot(Box::new(Snapshot {
                sub: SUB,
                rev: 1,
                total: 2,
                keys: Arc::from(vec![1u64, 2]),
                window: 0..2,
                rows: Arc::from(rows),
            })),
        });
    }

    /// The two cards' boxes, once the Stage has put both beside the face.
    fn placed(&mut self) -> [([f64; 2], [f32; 2]); 2] {
        let cards = self.cards.clone();
        until("Content hears of both cards", || {
            cards.lock().unwrap().len() == 2
        });
        let items = cards.lock().unwrap().clone();
        let deadline = Instant::now() + PATIENCE;
        loop {
            let mut boxes = [([0.0; 2], [0.0; 2]); 2];
            let mut all = true;
            for (key, item) in &items {
                match self.item_box(*item) {
                    Some(b) => boxes[*key as usize - 1] = b,
                    None => all = false,
                }
            }
            if all && boxes.iter().all(|b| distance(*b) >= FACE + 17.5) {
                return boxes;
            }
            assert!(
                Instant::now() < deadline,
                "the Stage puts both cards beside the face: {boxes:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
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

    fn settle(&self) {
        assert!(
            self.stage.settle(Duration::from_millis(25), PATIENCE),
            "the cards settle between dial updates"
        );
    }

    fn stop(self) -> Vec<u64> {
        self.stage.stop().unwrap();
        self.content.join().unwrap()
    }
}

#[test]
fn the_stage_places_the_cards_and_a_real_press_on_one_selects_its_entry() {
    let mut rig = start(Cursor::Moving);
    rig.day();
    rig.placed();
    rig.settle();
    let [stand_up, review] = rig.placed();
    assert!(
        distance(stand_up) >= FACE + 17.5 && distance(review) >= FACE + 17.5,
        "clear of the face: {stand_up:?} {review:?}"
    );
    assert!(
        gap(stand_up, review) >= 7.5,
        "apart: {stand_up:?} {review:?}"
    );
    assert!(
        stand_up.0[0] > CENTRE[0] && stand_up.0[1] < CENTRE[1],
        "Stand-up's card is up and to the right: {stand_up:?}"
    );
    assert!(
        review.0[0] > CENTRE[0] && review.0[1] > CENTRE[1],
        "Review's card is down and to the right: {review:?}"
    );
    assert!(
        review.1 != lince_life::castle::cards::SIZE,
        "as wide and as tall as its text: {:?}",
        review.1
    );
    let strings = rig.call(|s| {
        s.shell()
            .workspaces
            .iter()
            .map(|ws| ws.edges.len())
            .sum::<usize>()
    });
    assert_eq!(strings, 2);
    rig.click(review.0);
    rig.settle();
    let heard = rig.stop();
    assert_eq!(
        heard,
        [1002],
        "the press on the card selected Review's Record"
    );
}

#[test]
fn the_stage_turns_a_fixed_cursors_dial_its_labels_and_its_cards() {
    let mut rig = start(Cursor::Fixed);
    rig.day();
    let [stand_up, review] = rig.placed();
    assert!(
        stand_up.0[1] < CENTRE[1] && review.0[1] > CENTRE[1],
        "{stand_up:?} {review:?}"
    );
    let deadline = Instant::now() + PATIENCE;
    while rig.call(|s| s.spinning()) != 13 {
        assert!(
            Instant::now() < deadline,
            "the Stage turns the dial and its labels"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    rig.settle();
    let [_, review] = rig.placed();
    rig.click(review.0);
    rig.settle();
    let heard = rig.stop();
    assert_eq!(heard, [1002]);
}
