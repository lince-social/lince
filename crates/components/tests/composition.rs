//! User-authored compositions through the stage double (`05e` §9–§10, E7): a document checked on
//! a worker and built as real rows; a composition that listens to the calendar's "Date selected"
//! and drives another; a button whose action goes to the backend; hostile documents rejected.

use lince_boards::calendar::CalendarDef;
use lince_boards::date::days_from_civil;
use lince_boards::{Boards, Kind as Board};
use lince_components::composition::{CompositionDef, MAX_BYTES};
use lince_components::{Components, Kind as Component};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Request, Row, Snapshot, Value};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::reactive::RtExt;
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn setup() -> (StageDouble, Components, Boards) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", 3),
        ("kind", 4),
        ("slug", 5),
        ("start_date", 10),
        ("due_date", 11),
    ]);
    let components = Components::install(d.w());
    let boards = Boards::install(d.w());
    (d, components, boards)
}

/// "Habit tracker": hears the calendar's date, shows it, and tells the counter.
const TRACKER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Habit tracker","parts":[
  {"id":"title","size":[260,24],"component":{"kind":"text","text":"Pick a day"},
   "settings":{"text":"=day == \"\" ? \"Pick a day\" : \"Habits on \" + day"},
   "events":[
     {"event":"Date selected","action":{"action":"composition.set","value":"day","to":"=event"}},
     {"event":"Date selected","action":{"action":"composition.emit","event":"Habit day","payload":"=event"}}
   ]}
]}}"#;

/// "Day counter": driven by the tracker; its button is an ordinary Action on the counter's Record.
const COUNTER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[
  {"id":"count","size":[200,24],"component":{"kind":"text","text":""},
   "settings":{"text":"=\"Days chosen: \" + num(days)","record":7},
   "events":[{"event":"Habit day","action":{"action":"composition.set","value":"days","to":"=num(days) + 1"}}]},
  {"id":"plus","position":[0,40],"size":[80,30],"component":{"kind":"button","label":"+1","action":{"action":"increment","record":7}}}
]}}"#;

fn open(d: &mut StageDouble, components: &Components, item: u32, body: &str, x: f32) {
    d.w().add_item(
        item,
        "Composition",
        components.builder(Component::Composition(CompositionDef {
            body: Arc::from(body),
        })),
    );
    d.place(item, [x, 0.0], [300.0, 120.0], Lod::Live);
    d.pump();
    d.pump();
}

fn text_of(d: &StageDouble, item: u32) -> Vec<String> {
    let Some(root) =
        d.c.w
            .items
            .get(&item)
            .map(|i| i.root)
            .filter(|r| *r != lince_content::rows::NIL)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if let Some(t) = d.c.w.rows.text.get(&n) {
            out.push(t.text.to_string());
        }
        if let Some(t) = d.c.w.field_text(n) {
            out.push(t.to_string());
        }
        stack.extend(d.c.w.rows.children(n));
    }
    out
}

#[test]
fn a_composition_hears_the_calendar_and_drives_another() {
    let (mut d, components, boards) = setup();
    boards.set_today(d.w(), days_from_civil(2026, 11, 24));
    d.w().add_item(
        1,
        "Calendar",
        boards.builder(Board::Calendar(CalendarDef::new(80))),
    );
    d.place(1, [0.0, 200.0], [840.0, 680.0], Lod::Live);
    d.pump();
    open(&mut d, &components, 2, TRACKER, 900.0);
    open(&mut d, &components, 3, COUNTER, 1250.0);
    d.attach();
    assert!(
        text_of(&d, 2).contains(&"Pick a day".to_string()),
        "{:?}",
        text_of(&d, 2)
    );
    assert!(
        text_of(&d, 3).contains(&"Days chosen: 0".to_string()),
        "{:?}",
        text_of(&d, 3)
    );
    d.click(Role::Button, "Select 2026-11-10").unwrap();
    d.pump();
    assert!(
        text_of(&d, 2).contains(&"Habits on 2026-11-10".to_string()),
        "{:?}",
        text_of(&d, 2)
    );
    assert!(
        text_of(&d, 3).contains(&"Days chosen: 1".to_string()),
        "{:?}",
        text_of(&d, 3)
    );
    d.click(Role::Button, "Select 2026-11-12").unwrap();
    d.pump();
    assert!(text_of(&d, 3).contains(&"Days chosen: 2".to_string()));
    d.click(Role::Button, "+1").unwrap();
    let sent = d.c.w.store.out.iter().any(|r| matches!(r, Request::Action { record: Some(7), action, .. } if action.contains("\"increment\"")));
    assert!(
        sent,
        "the action goes to the backend: {:?}",
        d.c.w.store.out
    );
}

#[test]
fn a_hostile_composition_shows_why_it_is_rejected_and_builds_nothing() {
    let (mut d, components, _boards) = setup();
    let hostile = r#"{"format":"lince.custom_component","composition":{"name":"x","parts":[{"id":"a","size":[1,1],"component":{"kind":"text","text":"x"},"settings":{"text":"=steal(\"keys\")"}}]}}"#;
    open(&mut d, &components, 2, hostile, 0.0);
    let shown = text_of(&d, 2).join(" ");
    assert!(
        shown.contains("cannot be shown") && shown.contains("Unknown function"),
        "{shown}"
    );
    assert!(matches!(
        components.compositions.checked(d.w(), 2),
        Some(Err(_))
    ));
    let huge = " ".repeat(MAX_BYTES + 1);
    open(&mut d, &components, 3, &huge, 400.0);
    assert!(text_of(&d, 3).join(" ").contains("256 KiB"));
}

/// A part of a kind another crate's component provides is built by the component the Program registered: a
/// calendar part inside a composition, heard by the composition's own text part.
#[test]
fn a_calendar_part_is_built_by_the_component_the_program_registered() {
    let (mut d, components, boards) = setup();
    boards.set_today(d.w(), days_from_civil(2026, 11, 24));
    components.compositions.parts.register(
        "calendar",
        boards.builder(Board::Calendar(CalendarDef::new(81))),
    );
    let doc = r#"{"format":"lince.custom_component","composition":{"name":"Habit calendar","parts":[
      {"id":"cal","size":[840,680],"component":{"kind":"calendar"}},
      {"id":"title","position":[0,690],"size":[260,24],"component":{"kind":"text","text":""},
       "settings":{"text":"=\"Chosen: \" + day"},
       "events":[{"event":"Date selected","action":{"action":"composition.set","value":"day","to":"=event"}}]}
    ]}}"#;
    d.w().add_item(
        2,
        "Composition",
        components.builder(Component::Composition(CompositionDef {
            body: Arc::from(doc),
        })),
    );
    d.place(2, [0.0, 0.0], [860.0, 730.0], Lod::Live);
    d.pump();
    d.pump();
    d.attach();
    d.click(Role::Button, "Select 2026-11-10").unwrap();
    d.pump();
    assert!(
        text_of(&d, 2).contains(&"Chosen: 2026-11-10".to_string()),
        "{:?}",
        text_of(&d, 2)
    );
}

/// A Record part resolves its reference (a Record UID) through a query of its own and shows the
/// Record card; until the backend answers it shows the reference. A binding's ordinary Action
/// that names no Record takes the part's Record as its argument (CC16).
#[test]
fn a_record_part_resolves_its_reference_and_shows_the_record_card() {
    let (mut d, components, _boards) = setup();
    let doc = r#"{"format":"lince.custom_component","composition":{"name":"Pinned","parts":[
      {"id":"r","size":[300,80],"component":{"kind":"record","record":"r_ABC","mode":"full"},
       "events":[{"event":"Ping","action":{"action":"touch"}}]},
      {"id":"b","position":[0,85],"size":[80,30],"component":{"kind":"button","label":"Ping","action":{"action":"composition.emit","event":"Ping"}}}
    ]}}"#;
    open(&mut d, &components, 3, doc, 0.0);
    assert!(
        text_of(&d, 3).iter().any(|t| t == "Record r_ABC"),
        "the reference until it resolves: {:?}",
        text_of(&d, 3)
    );
    let sub = d.c.w.store.out.iter().find_map(|r| match r {
        Request::Subscribe { sub, query, .. } if query.contains("\"uid_eq\":\"r_ABC\"") => {
            Some(*sub)
        }
        _ => None,
    });
    let sub = sub.expect("a query by UID");
    assert!(sub >= lince_content::store::OWN_SUBS);
    let row = Row {
        key: 9,
        record: 42,
        rev: 1,
        values: smallvec::smallvec![(1, Value::Text("Buy milk".into()))],
    };
    d.w().apply_envelope(&Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub,
            rev: 1,
            total: 1,
            keys: Arc::from([9u64]),
            window: 0..1,
            rows: Arc::from([row]),
        })),
    });
    d.pump();
    let texts = text_of(&d, 3);
    assert!(
        texts.iter().any(|t| t == "Buy milk"),
        "the Record card's title: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t == "Record r_ABC"),
        "the reference is gone"
    );
    d.w().store.out.clear();
    d.attach();
    d.click(Role::Button, "Ping").unwrap();
    assert!(
        d.c.w.store.out.iter().any(|r| matches!(
            r,
            Request::Action {
                record: Some(42),
                ..
            }
        )),
        "{:?}",
        d.c.w.store.out
    );
}

/// A placed composition lives in an Area of its own over its whole box: nothing crosses its
/// boundary, it attracts nothing and has no rules (CC11); a resize declares it again.
#[test]
fn a_composition_lives_in_an_isolating_area_of_its_own() {
    let (mut d, components, _boards) = setup();
    open(&mut d, &components, 1, COUNTER, 0.0);
    let areas = d
        .areas_of
        .get(&1)
        .cloned()
        .expect("the composition declared its Area");
    assert_eq!(areas.len(), 1);
    let a = &areas[0];
    assert_eq!(a.rect, [0.0, 0.0, 300.0, 120.0], "over the whole box");
    assert_eq!(a.immunity, lince_content::vocab::Immunity::Isolation);
    assert!(!a.attract && a.sort.is_none());
    d.resize(1, [1000.0, 900.0]);
    d.pump();
    assert_eq!(
        d.areas_of[&1][0].rect,
        [0.0, 0.0, 1000.0, 900.0],
        "it follows the box"
    );
}

/// One document shown by many items is checked once on a worker and compiled into one template
/// (CC14, C-116): every item is an instance of it. A composition's values belong to its item and
/// outlive its rows: released and built again, the count stays. A text that reads `event` shows
/// the payload of the last event it acted on.
#[test]
fn items_of_one_document_share_its_check_and_template_and_keep_their_values() {
    let (mut d, components, _boards) = setup();
    let doc = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[
      {"id":"count","size":[200,24],"component":{"kind":"text","text":""},
       "settings":{"text":"=\"Days chosen: \" + num(days)"},
       "events":[{"event":"Habit day","action":{"action":"composition.set","value":"days","to":"=num(days) + 1"}}]},
      {"id":"last","position":[0,30],"size":[200,24],"component":{"kind":"text","text":""},
       "settings":{"text":"=\"Last: \" + event"}}
    ]}}"#;
    let (jobs0, templates0) = (d.c.w.jobs.stats.started, d.c.w.templates.len());
    for item in 1..=12u32 {
        d.w().add_item(
            item,
            "Composition",
            components.builder(Component::Composition(CompositionDef {
                body: Arc::from(doc),
            })),
        );
        d.place(
            item,
            [(item % 6) as f32 * 310.0, (item / 6) as f32 * 130.0],
            [300.0, 120.0],
            Lod::Live,
        );
    }
    d.pump();
    d.pump();
    assert_eq!(
        d.c.w.jobs.stats.started - jobs0,
        1,
        "one check for the document"
    );
    assert_eq!(
        d.c.w.templates.len() - templates0,
        1,
        "one template for every item"
    );
    for item in 1..=12 {
        assert!(
            text_of(&d, item).contains(&"Days chosen: 0".to_string()),
            "{item}: {:?}",
            text_of(&d, item)
        );
    }
    let name = d.w().rt.event_name("Habit day");
    let root = d.w().rt.root();
    for day in ["2026-11-10", "2026-11-12"] {
        d.w()
            .emit(root, name, std::rc::Rc::new(Arc::<str>::from(day)));
        d.pump();
    }
    assert!(
        text_of(&d, 3).contains(&"Days chosen: 2".to_string()),
        "{:?}",
        text_of(&d, 3)
    );
    assert!(
        text_of(&d, 3).contains(&"Last: 2026-11-12".to_string()),
        "{:?}",
        text_of(&d, 3)
    );
    d.demand(3, Lod::Summary);
    d.pump();
    d.c.w.items.get_mut(&3).unwrap().release_at = Some(0);
    d.send(lince_wire::UiEvent::Demand {
        item: 3,
        level: Lod::Summary,
        scale: 1.0,
        moving: false,
    });
    d.pump();
    d.pump();
    assert!(!d.c.w.items[&3].is_live());
    assert!(text_of(&d, 3).is_empty());
    d.demand(3, Lod::Live);
    d.pump();
    assert!(
        text_of(&d, 3).contains(&"Days chosen: 2".to_string()),
        "kept: {:?}",
        text_of(&d, 3)
    );
    assert!(
        text_of(&d, 3).contains(&"Last: 2026-11-12".to_string()),
        "{:?}",
        text_of(&d, 3)
    );
    assert_eq!(
        d.c.w.jobs.stats.started - jobs0,
        1,
        "built again without a second check"
    );
    components.close(d.w(), 3);
    assert!(components.compositions.checked(d.w(), 3).is_none());
}
