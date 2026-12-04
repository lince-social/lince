//! A user-authored composition on the real Stage (its null host), `05e` §9–§10: a click on the
//! calendar (a built-in component of the boards) emits "Date selected"; the "Habit tracker"
//! composition hears it, shows the day and emits "Habit day"; the "Day counter" composition hears
//! that and counts; its button sends an ordinary Action to the backend. Content runs its real loop
//! on its own thread; the click is routed by the Stage's hit test.

use lince_boards::calendar::CalendarDef;
use lince_boards::date::days_from_civil;
use lince_boards::{Boards, Kind as Board};
use lince_components::composition::CompositionDef;
use lince_components::{Components, Kind as Component};
use lince_content::bus::{BusEnds, FieldCatalogue, Request};
use lince_content::content::Content;
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::Role;
use lince_content::vocab::Lod;
use lince_stage::harness::{NullStageConfig, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_wire::button;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TRACKER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Habit tracker","parts":[
  {"id":"title","size":[260,24],"component":{"kind":"text","text":"Pick a day"},
   "settings":{"text":"=day == \"\" ? \"Pick a day\" : \"Habits on \" + day"},
   "events":[
     {"event":"Date selected","action":{"action":"composition.set","value":"day","to":"=event"}},
     {"event":"Date selected","action":{"action":"composition.emit","event":"Habit day","payload":"=event"}}
   ]}
]}}"#;

const COUNTER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[
  {"id":"count","size":[200,24],"component":{"kind":"text","text":""},
   "settings":{"text":"=\"Days chosen: \" + num(days)"},
   "events":[{"event":"Habit day","action":{"action":"composition.set","value":"days","to":"=num(days) + 1"}}]},
  {"id":"plus","position":[0,40],"size":[80,30],"component":{"kind":"button","label":"+1","action":{"action":"increment","record":7}}}
]}}"#;

fn catalogue() -> FieldCatalogue {
    FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", 3),
        ("kind", 4),
        ("slug", 5),
        ("start_date", 10),
        ("due_date", 11),
    ])
}

/// Where a calendar day's button is in the calendar item (item-local px), from the same layout
/// on the stage double with the same fonts.
fn day_rect(fonts: &Arc<lince_wire::FontDb>, day: &str) -> [f32; 4] {
    let (c, block) = headless_content(fonts.clone()).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = catalogue();
    let boards = Boards::install(d.w());
    boards.set_today(d.w(), days_from_civil(2026, 11, 24));
    d.w().add_item(
        1,
        "Calendar",
        boards.builder(Board::Calendar(CalendarDef::new(80))),
    );
    d.place(1, [0.0, 0.0], [840.0, 680.0], Lod::Live);
    d.pump();
    d.attach();
    let n = d
        .find(Role::Button, &format!("Select {day}"))
        .expect("the day's button");
    d.node_rect(n).expect("its box")
}

/// What Content's thread reports when it stops.
#[derive(Debug)]
struct Facts {
    tracker: Vec<String>,
    counter: Vec<String>,
    #[cfg(feature = "measure")]
    turns: u64,
    #[cfg(feature = "measure")]
    content_ns: u64,
}

/// A click at a device point: motion, press and release, routed by the Stage.
fn click(stage: &mut lince_stage::harness::StageHandle, pos: [f64; 2]) {
    for kind in [
        PointerCtl::Motion,
        PointerCtl::Press {
            button: button::LEFT,
        },
        PointerCtl::Release {
            button: button::LEFT,
        },
    ] {
        stage.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }
}

fn texts(c: &Content, item: u32) -> Vec<String> {
    let Some(root) = c.w.items.get(&item).map(|i| i.root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(t) = c.w.rows.text.get(&n) {
            out.push(t.text.to_string());
        }
        stack.extend(c.w.rows.children(n));
    }
    out
}

#[test]
fn a_composition_hears_the_calendar_and_drives_another_on_the_real_stage() {
    let fonts = lince_stage::text::font::ui_font_db().unwrap();
    let rect = day_rect(&fonts, "2026-11-10");
    let (stage_ends, content_ends, _dynamics_ends) = lince_wire::channels().unwrap();
    let cfg = NullStageConfig {
        fonts: Some(fonts.clone()),
        ..NullStageConfig::default()
    };
    let z = 0.5;
    let (mut stage, grants, items) = spawn_null(cfg, stage_ends, move |stage| {
        let ws = stage.add_workspace();
        let view = stage.add_view(0, ws);
        stage.set_camera(view, [800.0, 480.0], z);
        let cal = stage
            .add_item(
                ws,
                Pose::flat(420.0, 340.0),
                [420.0, 340.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .unwrap();
        let tracker = stage
            .add_item(
                ws,
                Pose::flat(1050.0, 60.0),
                [150.0, 60.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .unwrap();
        let counter = stage
            .add_item(
                ws,
                Pose::flat(1050.0, 220.0),
                [150.0, 60.0, 0.0],
                0xFF20_2020,
                Authority::Authored,
            )
            .unwrap();
        (cal, tracker, counter)
    })
    .expect("the null host starts");
    let (cal, tracker, counter) = items;
    let (_bus, bus_rx) = lince_content::bus::bus_ring(&content_ends.wake, 64);
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let r2 = requests.clone();
    let content = std::thread::spawn(move || {
        let mut c = Content::new(grants, fonts).expect("content");
        c.w.schema = catalogue();
        let components = Components::install(&mut c.w);
        let boards = Boards::install(&mut c.w);
        boards.set_today(&mut c.w, days_from_civil(2026, 11, 24));
        c.w.add_item(
            cal,
            "Calendar",
            boards.builder(Board::Calendar(CalendarDef::new(80))),
        );
        c.w.add_item(
            tracker,
            "Habit tracker",
            components.builder(Component::Composition(CompositionDef {
                body: Arc::from(TRACKER),
            })),
        );
        c.w.add_item(
            counter,
            "Day counter",
            components.builder(Component::Composition(CompositionDef {
                body: Arc::from(COUNTER),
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
        Facts {
            tracker: texts(&c, tracker),
            counter: texts(&c, counter),
            #[cfg(feature = "measure")]
            turns: c.turns_total,
            #[cfg(feature = "measure")]
            content_ns: c.busy_ns,
        }
    });
    assert!(
        stage.settle(Duration::from_millis(250), Duration::from_secs(30)),
        "the scene comes to rest"
    );
    let at = [
        (rect[0] + rect[2] * 0.5) as f64 * z,
        (rect[1] + rect[3] * 0.5) as f64 * z,
    ];
    click(&mut stage, at);
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)));
    click(&mut stage, [(900.0 + 40.0) * z, (160.0 + 55.0) * z]);
    let sent = || {
        requests.lock().unwrap().iter().any(|r| matches!(r, Request::Action { record: Some(7), action, .. } if action.contains("\"increment\"")))
    };
    let mut ok = false;
    for _ in 0..300 {
        if sent() {
            ok = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(stage.settle(Duration::from_millis(250), Duration::from_secs(30)));
    stage.stop().unwrap();
    let facts = content.join().unwrap();
    assert!(
        facts.tracker.contains(&"Habits on 2026-11-10".to_string()),
        "the tracker heard the calendar: {facts:?}"
    );
    assert!(
        facts.counter.contains(&"Days chosen: 1".to_string()),
        "the counter heard the tracker: {facts:?}"
    );
    assert!(ok, "the counter's button sent its Action to the backend");
    #[cfg(feature = "measure")]
    eprintln!(
        "composition on the real Stage: {} turns, {:.2} ms of Content time over the run (build included)",
        facts.turns,
        facts.content_ns as f64 / 1e6
    );
}
