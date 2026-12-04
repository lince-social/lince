//! The Karma Castle's Simulation through the real Stage on its null host: real keys routed by the
//! Stage reach the panel, a run and its Stop; frames are composed only when something changed (`04`
//! principle 6) — a run under way composes nothing while nothing arrives, a progress report
//! composes its own frame, and Stop shows before the Program has answered. Content runs its real
//! loop on its own thread; the rules and the run's answers come through the live bus.

mod common;

use lince_content::bus::{Body, BusEnds, Envelope, Progress, Receipt, Request, Snapshot, Value};
use lince_content::content::Content;
use lince_content::rows::Role;
use lince_life::karma::KarmaDef;
use lince_life::runs::LifeRun;
use lince_life::{Kind, Life};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::host::headless::HeadlessOutput;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const SUB: u32 = 80;
const TAB: u32 = 0xff09;
const ENTER: u32 = 0xff0d;

fn wait(mut pred: impl FnMut() -> bool) -> bool {
    for _ in 0..1000 {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

/// What Content's thread reports when it stops: the result's line, and where the keyboard is.
#[derive(Debug)]
struct Facts {
    result: Option<String>,
    focus: String,
}

struct Rig {
    stage: StageHandle,
    content: JoinHandle<Facts>,
    bus: lince_wire::Sender<Envelope>,
    requests: Arc<Mutex<Vec<Request>>>,
    item: u32,
    _dynamics: lince_wire::DynamicsEnds,
}

/// A 980 × 620 castle filling a 1,000 × 640 output (world = device).
fn start() -> Rig {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let outputs = vec![HeadlessOutput {
        name: "N".into(),
        width: 1000,
        height: 640,
        period_ns: 4_166_667,
        scale: 1.0,
        phase_offset_ns: 0,
    }];
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        outputs,
        ..NullStageConfig::default()
    };
    let (stage, grants, items) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [500.0, 320.0], 1.0);
        [stage
            .add_item(
                ws,
                Pose::flat(500.0, 320.0),
                [490.0, 310.0, 0.0],
                0x0000_0000,
                Authority::Authored,
            )
            .unwrap()]
    })
    .expect("the null host starts");
    let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let item = items[0];
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = common::catalogue();
        let life = Life::install(&mut c.w);
        c.w.add_item(
            item,
            "Karma",
            life.builder(Kind::Karma(KarmaDef {
                sub: SUB,
                ..Default::default()
            })),
        );
        let ends = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: None,
            access: None,
            access_actions: None,
        };
        let c = c.run(content_ends, Some(ends));
        let w = &c.w;
        let result = w
            .rows
            .semantics
            .iter()
            .find(|(n, s)| {
                s.role == Role::Label
                    && w.rows.is_live(**n)
                    && s.name.as_deref() == Some("Simulation result")
            })
            .and_then(|(n, _)| w.text_of(*n))
            .map(|t| t.to_string());
        let focus = w
            .focus
            .and_then(|(_, n)| {
                w.rows
                    .semantics
                    .get(&n)
                    .and_then(|s| s.name.clone())
                    .or_else(|| w.text_of(n))
            })
            .map(|t| t.to_string())
            .unwrap_or_default();
        Facts { result, focus }
    });
    Rig {
        stage,
        content,
        bus,
        requests,
        item,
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

    fn keys(&mut self, codes: &[u32]) {
        for &code in codes {
            self.stage.send(StageCtl::Key {
                code,
                t_dev: lince_wire::now_ns(),
            });
        }
    }

    /// Asserts nothing is composed for a while.
    fn rests(&self, why: &str) {
        let f = self.frames();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(self.frames(), f, "{why}");
    }

    fn stop(self) -> Facts {
        self.stage.stop().unwrap();
        self.content.join().unwrap()
    }
}

#[test]
fn a_simulation_runs_and_stops_through_the_real_stage_and_composes_only_what_changed() {
    let mut rig = start();
    assert!(
        wait(|| rig
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r, Request::Subscribe { sub: SUB, .. }))),
        "the rules' query is open"
    );
    let rule = common::row(
        11,
        &[
            ("name", Value::Text("Weekly pay".into())),
            ("slug", Value::Text("pay".into())),
            ("revision", Value::Int(4)),
            ("rule_state", Value::Text("active".into())),
            ("karma_condition", Value::Text("@balance".into())),
            ("karma_threshold", Value::Text(">0".into())),
            ("karma_consequence", Value::Text("@savings".into())),
        ],
    );
    rig.bus.send(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: SUB,
            rev: 1,
            total: 1,
            keys: Arc::from(vec![11u64]),
            window: 0..1,
            rows: Arc::from(vec![rule]),
        })),
    });
    rig.settle();
    rig.rests("an idle castle composes nothing");
    rig.stage.send(StageCtl::Focus { item: rig.item });
    rig.keys(&[TAB, TAB, TAB, TAB, TAB, ENTER]);
    rig.keys(&[
        TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, ENTER, '2' as u32,
    ]);
    rig.keys(&[TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, TAB, ENTER]);
    let run = || {
        rig.requests.lock().unwrap().iter().find_map(|r| match r {
            Request::Run { id, spec, .. } => Some((*id, LifeRun::parse(spec)))
                .filter(|(_, s)| matches!(s, Some(LifeRun::Simulate(_)))),
            _ => None,
        })
    };
    if !wait(|| run().is_some()) {
        let facts = rig.stop();
        panic!(
            "the run did not leave for the Program: the keyboard is on {:?}",
            facts.focus
        );
    }
    let (id, spec) = run().expect("the run");
    match spec {
        Some(LifeRun::Simulate(s)) => assert_eq!(
            (
                s.proposals.len(),
                &*s.proposals[0].condition,
                s.proposals[0].rule
            ),
            (1, "@balance2", Some(11))
        ),
        other => panic!("{other:?}"),
    }
    rig.settle();
    rig.rests("a run under way composes nothing while nothing arrives");
    let f0 = rig.frames();
    rig.bus.send(Envelope {
        stamp: 2,
        body: Body::Progress {
            id,
            progress: Progress {
                done: 30,
                total: 100,
                note: None,
                partial: None,
            },
        },
    });
    assert!(
        rig.stage
            .wait_until(Duration::from_secs(10), |s| s.frames[0]
                .load(Ordering::Relaxed)
                > f0),
        "the progress was composed"
    );
    rig.settle();
    rig.rests("rest again after the progress");
    let f1 = rig.frames();
    let pressed = Instant::now();
    rig.keys(&[ENTER]);
    let stopped = || {
        rig.requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r, Request::Stop { id: s } if *s == id))
    };
    if !wait(stopped) {
        let n = rig
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| matches!(r, Request::Run { .. }))
            .count();
        let facts = rig.stop();
        panic!(
            "Stop did not leave for the Program: the keyboard is on {:?}, {n} runs were asked, the result reads {:?}",
            facts.focus, facts.result
        );
    }
    let asked = pressed.elapsed();
    assert!(
        rig.stage
            .wait_until(Duration::from_secs(10), |s| s.frames[0]
                .load(Ordering::Relaxed)
                > f1),
        "Stopping… was composed"
    );
    #[cfg(feature = "measure")]
    println!(
        "Stop: the request left {:.2} ms after the key, its frame was composed within {:.2} ms",
        asked.as_secs_f64() * 1e3,
        pressed.elapsed().as_secs_f64() * 1e3
    );
    assert!(
        asked < Duration::from_millis(250),
        "Stop is immediate: {asked:?}"
    );
    rig.bus.send(Envelope {
        stamp: 3,
        body: Body::Receipt(Receipt::Stopped { id, partial: None }),
    });
    rig.settle();
    rig.rests("rest after the run ended");
    let stops = rig
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| matches!(r, Request::Stop { id: s } if *s == id))
        .count();
    let facts = rig.stop();
    assert_eq!(stops, 1, "one Stop");
    assert_eq!(facts.result.as_deref(), Some("Stopped by request"));
    assert_eq!(
        facts.focus, "Run unsaved Rules",
        "the keyboard stayed on the button"
    );
}
