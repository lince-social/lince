//! The boards through the real Stage on its null host: pointer input routed by the Stage's own
//! hit test against Content's hit maps, frames composed only when something changed (`04`
//! principle 6). Content runs its real loop on its own thread; backend messages come through the
//! live bus.

mod common;

use lince_boards::notifications::NoticesDef;
use lince_boards::{Boards, Kind};
use lince_content::bus::{Body, BusEnds, Delta, Envelope, ListOp, Request, Row, Snapshot, Value};
use lince_content::content::Content;
use lince_content::reactive::RtExt;
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::button;
use smallvec::smallvec;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Polls `pred` for up to five seconds.
fn wait(mut pred: impl FnMut() -> bool) -> bool {
    for _ in 0..500 {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// The glyphs drawn on the output: its canvas view's and its screen layer's (the panel covers the
/// output as a screen element, as the product's panel ran from the top to above the bell).
fn glyphs(stage: &mut StageHandle) -> usize {
    (0..4)
        .map(|v| {
            stage
                .probe(v)
                .expect("the Stage answers")
                .prims
                .iter()
                .filter(|p| p.kind_bits() == lince_wire::Kind::Glyph as u32)
                .count()
        })
        .sum()
}

/// What Content's thread reports when it stops.
#[derive(Debug)]
struct Facts {
    panel_open: bool,
    toasts: usize,
}

/// The bell, the panel and the toasts on the null host's 800 × 480 output (world = device: the
/// camera at the output's centre), Content on its own thread, the backend's end of the bus here.
struct Rig {
    stage: StageHandle,
    content: JoinHandle<Facts>,
    bus: lince_wire::Sender<Envelope>,
    requests: Arc<Mutex<Vec<Request>>>,
    _dynamics: lince_wire::DynamicsEnds,
}

const SUB: u32 = 50;

fn start() -> Rig {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let boxes: [([f64; 2], [f32; 2]); 3] = [
        ([34.0, 444.0], [48.0, 48.0]),
        ([580.0, 240.0], [420.0, 464.0]),
        ([198.0, 260.0], [376.0, 280.0]),
    ];
    let (stage, grants, items) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        boxes.map(|(c, s)| {
            stage
                .add_item(
                    ws,
                    Pose::flat(c[0], c[1]),
                    [s[0] * 0.5, s[1] * 0.5, 0.0],
                    0x0000_0000,
                    Authority::Authored,
                )
                .unwrap()
        })
    })
    .expect("the null host starts");
    let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = common::catalogue();
        let boards = Boards::install(&mut c.w);
        let def = NoticesDef { sub: SUB };
        let kinds = [
            Kind::NotificationBell(def),
            Kind::NotificationPanel(def),
            Kind::NotificationToasts(def),
        ];
        for (item, kind) in items.iter().zip(kinds) {
            c.w.add_item(*item, "Notifications", boards.builder(kind));
        }
        let ends = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: None,
            access: None,
            access_actions: None,
        };
        let mut c = c.run(content_ends, Some(ends));
        let log = boards.notices(&mut c.w, SUB);
        Facts {
            panel_open: c.w.peek(log.panel_open).unwrap_or(false),
            toasts: c.w.peek(log.toasts).map_or(0, |t| t.len()),
        }
    });
    Rig {
        stage,
        content,
        bus,
        requests,
        _dynamics: dynamics,
    }
}

impl Rig {
    fn subscribed(&self) {
        let opened = || {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Subscribe { sub: SUB, .. }))
        };
        assert!(wait(opened), "the log's query is open");
    }

    fn send(&mut self, stamp: u64, body: Body) {
        self.bus.send(Envelope { stamp, body });
    }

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

    /// A click at a device point: motion, press and release, routed by the Stage.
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

fn notice(key: u64, message: &str) -> Row {
    common::row(
        key,
        &[
            ("source", Value::Text("Protein Area".into())),
            ("message", Value::Text(message.into())),
            ("occurrences", Value::Int(1)),
        ],
    )
}

#[test]
fn the_bell_opens_the_panel_through_the_real_stage_and_an_idle_scene_composes_nothing() {
    let mut rig = start();
    rig.subscribed();
    let rows = vec![
        notice(1001, "First problem"),
        notice(1002, "Second problem"),
    ];
    rig.send(
        1,
        Body::Snapshot(Box::new(Snapshot {
            sub: SUB,
            rev: 1,
            total: 2,
            keys: Arc::from(vec![1001u64, 1002]),
            window: 0..2,
            rows: Arc::from(rows),
        })),
    );
    rig.settle();
    let closed = glyphs(&mut rig.stage);
    let f0 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f0, "an idle scene composes nothing");
    rig.click([30.0, 448.0]);
    assert!(
        rig.stage.wait_until(Duration::from_secs(5), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > f0),
        "the click caused a frame"
    );
    rig.settle();
    let open = glyphs(&mut rig.stage);
    assert!(
        open > closed + 40,
        "the panel's heading, controls and two cards were drawn: {closed} → {open}"
    );
    let f1 = rig.frames();
    let row = notice(1003, "Third problem");
    rig.send(
        2,
        Body::Delta(Box::new(Delta {
            sub: SUB,
            base: 1,
            rev: 2,
            total: 3,
            list: smallvec![ListOp::Insert {
                at: 2,
                key: 1003,
                row: Some(Box::new(row))
            }],
            patches: smallvec![],
        })),
    );
    assert!(
        rig.stage.wait_until(Duration::from_secs(5), |s| s.frames[0]
            .load(Ordering::Relaxed)
            > f1),
        "the notice caused a frame"
    );
    rig.settle();
    assert!(
        glyphs(&mut rig.stage) > open,
        "the toast and its card were drawn"
    );
    let f2 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f2, "idle again: nothing composed");
    let facts = rig.stop();
    assert!(facts.panel_open, "the real click opened the panel");
    assert_eq!(
        facts.toasts, 1,
        "one toast: the notice that arrived after the start"
    );
}
