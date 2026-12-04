//! The Time Castle through the real Stage on its null host: a real press routed by the Stage's own
//! hit test selects a band; frames are composed only when something changed (`04` principle 6): a
//! clock whose second does not change composes nothing, and one second passing composes the frame
//! of its countdowns. Content runs its real loop on its own thread; the schedule comes through the
//! live bus; the wall clock is frozen, then moved by the test.

mod common;

use lince_content::bus::{Body, BusEnds, Envelope, Request, Snapshot, Value};
use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_life::castle::{CastleDef, RECORD_SELECTED};
use lince_life::civil::MINUTE;
use lince_life::{Kind, Life};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::button;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const SUB: u32 = 70;

fn wait(mut pred: impl FnMut() -> bool) -> bool {
    for _ in 0..500 {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// What Content's thread reports when it stops.
#[derive(Debug)]
struct Facts {
    selected: Vec<u64>,
    ticks: u64,
}

struct Rig {
    stage: StageHandle,
    content: JoinHandle<Facts>,
    bus: lince_wire::Sender<Envelope>,
    requests: Arc<Mutex<Vec<Request>>>,
    now: Arc<AtomicI64>,
    _dynamics: lince_wire::DynamicsEnds,
}

/// A 420 × 420 clock centred on the null host's 800 × 480 output (world = device), its item's
/// origin at (190, 30).
fn start() -> Rig {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (stage, grants, items) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        [stage
            .add_item(
                ws,
                Pose::flat(400.0, 240.0),
                [210.0, 210.0, 0.0],
                0x0000_0000,
                Authority::Authored,
            )
            .unwrap()]
    })
    .expect("the null host starts");
    let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let now = Arc::new(AtomicI64::new(common::T0));
    let n2 = now.clone();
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
        c.w.add_item(
            items[0],
            "Time Castle",
            life.builder(Kind::TimeCastle(CastleDef::new(SUB, SUB + 1, "UTC"))),
        );
        let ends = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: None,
            access: None,
            access_actions: None,
        };
        let _c = c.run(content_ends, Some(ends));
        let selected = heard.borrow().clone();
        Facts {
            selected,
            ticks: life.clock().ticks(),
        }
    });
    Rig {
        stage,
        content,
        bus,
        requests,
        now,
        _dynamics: dynamics,
    }
}

impl Rig {
    fn settle(&self) {
        assert!(
            self.stage
                .settle(Duration::from_millis(250), Duration::from_secs(30)),
            "the scene comes to rest"
        );
    }

    fn frames(&self) -> u64 {
        self.stage.status.frames[0].load(Ordering::Relaxed)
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

    fn stop(self) -> Facts {
        self.stage.stop().unwrap();
        self.content.join().unwrap()
    }
}

#[test]
fn a_press_selects_through_the_real_stage_and_only_a_changed_second_composes() {
    let mut rig = start();
    assert!(
        wait(|| rig
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r, Request::Subscribe { sub: SUB, .. }))),
        "the schedule's query is open"
    );
    let review = common::row(
        2,
        &[
            ("head", Value::Text("Review".into())),
            ("origin", Value::Text("manual".into())),
            ("schedule_category", Value::Text("timed".into())),
            ("from_ms", Value::Int(common::T0 + 20 * MINUTE)),
            ("until_ms", Value::Int(common::T0 + 30 * MINUTE)),
            ("source_record", Value::Ids(Arc::from(vec![1002u64]))),
        ],
    );
    rig.bus.send(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: SUB,
            rev: 1,
            total: 1,
            keys: Arc::from(vec![2u64]),
            window: 0..1,
            rows: Arc::from(vec![review]),
        })),
    });
    rig.settle();
    let f0 = rig.frames();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        rig.frames(),
        f0,
        "a clock whose second does not change composes nothing"
    );
    let a = 150f64.to_radians();
    rig.click([400.0 + 174.0 * a.sin() + 2.0, 240.0 - 174.0 * a.cos() + 2.0]);
    rig.settle();
    let f1 = rig.frames();
    rig.now.fetch_add(1000, Ordering::Relaxed);
    assert!(
        rig.stage.wait_until(Duration::from_secs(5), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > f1),
        "the second's text was composed"
    );
    rig.settle();
    let f2 = rig.frames();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(rig.frames(), f2, "rest again");
    let facts = rig.stop();
    assert_eq!(
        facts.selected,
        [1002],
        "the real press selected Review's Record"
    );
    assert!(facts.ticks >= 1, "the clock ticked");
}
