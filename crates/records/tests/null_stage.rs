//! The Record components through the real Stage on its null host: input routed by the Stage (its
//! keyboard focus, `Tab` into the item's first control), frames composed only when something
//! changed (`04` principle 6). Content runs its real loop on its own thread; backend messages
//! come through the live bus.

mod common;

use lince_content::bus::{Body, BusEnds, Envelope, Request, Snapshot, Value};
use lince_content::content::Content;
use lince_records::create::CastleDef;
use lince_records::ext::ExtensionsDef;
use lince_records::view::ViewDef;
use lince_records::{Kind, Records};
use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::proto::StageCtl;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const SUB: u32 = 40;
const R: u64 = 7;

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

fn glyphs(stage: &mut StageHandle) -> usize {
    let probe = stage.probe(0).expect("the Stage answers");
    probe
        .prims
        .iter()
        .filter(|p| p.kind_bits() == lince_wire::Kind::Glyph as u32)
        .count()
}

/// What Content's thread reports when it stops: its state stays on its thread.
#[derive(Debug)]
struct Facts {
    title: Value,
    /// The text of the first field named "Title" (a castle's form).
    typed: Option<String>,
    /// The text of the field named "Schema name" (an Extension Editor's schema form).
    schema_name: Option<String>,
}

/// One Record view on the null host's 800 × 480 output (world = device: the camera at the
/// output's centre), Content on its own thread, the backend's end of the bus here.
struct Rig {
    stage: StageHandle,
    content: JoinHandle<Facts>,
    bus: lince_wire::Sender<Envelope>,
    requests: Arc<Mutex<Vec<Request>>>,
    item: lince_wire::ItemId,
    _dynamics: lince_wire::DynamicsEnds,
}

fn start() -> Rig {
    start_with(Kind::RecordView(ViewDef::new(R, SUB)))
}

/// One item of `kind` on the null host, as [`start`].
fn start_with(kind: Kind) -> Rig {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let (stage_ends, content_ends, dynamics) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let (stage, grants, item) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [400.0, 240.0], 1.0);
        stage
            .add_item(
                ws,
                Pose::flat(280.0, 240.0),
                [260.0, 220.0, 0.0],
                0x0000_0000,
                Authority::Authored,
            )
            .unwrap()
    })
    .expect("the null host starts");
    let (bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = common::catalogue();
        let records = Records::install(&mut c.w);
        c.w.add_item(item, "Record", records.builder(kind));
        let ends = BusEnds {
            rx: bus_rx,
            req: Box::new(move |r| r2.lock().unwrap().push(r)),
            acked: None,
            access: None,
            access_actions: None,
        };
        let c = c.run(content_ends, Some(ends));
        let field = |name: &str| {
            c.w.rows
                .semantics
                .iter()
                .find(|(_, s)| {
                    s.role == lince_content::rows::Role::TextInput
                        && s.name.as_deref() == Some(name)
                })
                .and_then(|(n, _)| c.w.field_text(*n))
                .map(str::to_string)
        };
        Facts {
            title: c.w.store.peek(R, common::field("head")),
            typed: field("Title"),
            schema_name: field("Schema name"),
        }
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
    fn subscribed(&self) {
        let opened = || {
            self.requests.lock().unwrap().iter().any(|r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == "record 7"))
        };
        assert!(wait(opened), "the view's query is open");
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

    fn stop(self) -> (Facts, Vec<Request>) {
        self.stage.stop().unwrap();
        let facts = self.content.join().unwrap();
        let requests = std::mem::take(&mut *self.requests.lock().unwrap());
        (facts, requests)
    }
}

#[test]
fn the_record_view_takes_the_keyboard_through_the_real_stage_and_an_idle_view_composes_nothing() {
    let mut rig = start();
    rig.subscribed();
    let row = common::row(
        R,
        &[
            ("head", common::text("Buy milk")),
            ("slug", common::text("buy-milk")),
            ("quantity", Value::Int(-1)),
            ("body", common::text("Two litres.")),
        ],
    );
    rig.bus.send(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: SUB,
            rev: 1,
            total: 1,
            keys: Arc::from(vec![R]),
            window: 0..1,
            rows: Arc::from(vec![row]),
        })),
    });
    rig.settle();
    let shown = glyphs(&mut rig.stage);
    assert!(
        shown > 40,
        "the card's title, fields, description and actions were drawn: {shown} glyphs"
    );
    let f0 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f0, "an idle view composes nothing");
    rig.stage.send(StageCtl::Focus { item: rig.item });
    rig.stage.send(StageCtl::Key {
        code: 0xff09,
        t_dev: lince_wire::now_ns(),
    });
    rig.stage.send(StageCtl::Key {
        code: '!' as u32,
        t_dev: lince_wire::now_ns(),
    });
    assert!(
        rig.stage
            .wait_until(Duration::from_secs(10), |s| s.frames[0]
                .load(Ordering::Relaxed)
                > f0),
        "the key caused a frame"
    );
    rig.settle();
    let f1 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f1, "idle again: nothing composed");
    let (facts, requests) = rig.stop();
    assert_eq!(
        facts.title,
        Value::Text("Buy milk!".into()),
        "the typed text reached the title"
    );
    assert!(
        requests.iter().any(|r| matches!(
            r,
            Request::TextOps {
                record: R,
                field: 1,
                ..
            }
        )),
        "the title's operation left for the backend"
    );
}

#[test]
fn the_record_castle_takes_the_keyboard_through_the_real_stage_and_narrows_its_query() {
    let find = SUB + 1;
    let mut rig = start_with(Kind::Castle(CastleDef {
        record: None,
        sub: SUB,
        find,
        mode: Default::default(),
    }));
    let first = || {
        rig.requests.lock().unwrap().iter().any(|r| matches!(r, Request::Subscribe { sub, query, .. } if *sub == find && &**query == "find records: {}"))
    };
    assert!(wait(first), "the form's query is open");
    rig.settle();
    assert!(glyphs(&mut rig.stage) > 40, "the form was drawn");
    let f0 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f0, "an idle form composes nothing");
    rig.stage.send(StageCtl::Focus { item: rig.item });
    for ch in "milk".chars() {
        rig.stage.send(StageCtl::Key {
            code: ch as u32,
            t_dev: lince_wire::now_ns(),
        });
    }
    let narrowed = || {
        rig.requests.lock().unwrap().iter().any(|r| matches!(r, Request::Subscribe { sub, query, .. } if *sub == find && &**query == r#"find records: {"head":"milk"}"#))
    };
    assert!(wait(narrowed), "the matches follow what is typed in Title");
    rig.settle();
    let f1 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f1, "idle again: nothing composed");
    let (facts, _) = rig.stop();
    assert_eq!(facts.typed.as_deref(), Some("milk"));
}

#[test]
fn the_extension_editor_opens_its_schema_form_from_the_keyboard_through_the_real_stage() {
    let mut rig = start_with(Kind::Extensions(ExtensionsDef::editor(None, SUB, None)));
    let asked = || {
        rig.requests.lock().unwrap().iter().any(|r| matches!(r, Request::Subscribe { sub: SUB, query, .. } if &**query == "extension schemas"))
    };
    assert!(wait(asked), "the editor's query is open");
    rig.bus.send(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: SUB,
            rev: 1,
            total: 0,
            keys: Arc::from(Vec::<u64>::new()),
            window: 0..0,
            rows: Arc::from(Vec::new()),
        })),
    });
    rig.settle();
    let before = glyphs(&mut rig.stage);
    assert!(before > 20, "the editor was drawn: {before} glyphs");
    let f0 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f0, "an idle editor composes nothing");
    rig.stage.send(StageCtl::Focus { item: rig.item });
    for _ in 0..4 {
        rig.stage.send(StageCtl::Key {
            code: 0xff09,
            t_dev: lince_wire::now_ns(),
        });
    }
    rig.stage.send(StageCtl::Key {
        code: 0xff0d,
        t_dev: lince_wire::now_ns(),
    });
    assert!(
        rig.stage
            .wait_until(Duration::from_secs(10), |s| s.frames[0]
                .load(Ordering::Relaxed)
                > f0),
        "the form caused a frame"
    );
    rig.settle();
    assert!(
        glyphs(&mut rig.stage) > before,
        "the schema form shows more than the empty list did"
    );
    rig.stage.send(StageCtl::Key {
        code: '!' as u32,
        t_dev: lince_wire::now_ns(),
    });
    rig.settle();
    let f1 = rig.frames();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(rig.frames(), f1, "idle again: nothing composed");
    let (facts, _) = rig.stop();
    assert!(
        facts
            .schema_name
            .as_deref()
            .is_some_and(|n| n.contains('!')),
        "the typed character reached the schema's name: {:?}",
        facts.schema_name
    );
}
