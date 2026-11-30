//! The Organ component library (CC13) through the stage double: its query of Sand Records, a
//! component inspected on a worker, added to the canvas through the Program, deleted, and a
//! composition saved into the Organ with the allowlisted action.

use lince_components::organ::{OrganDef, OrganOp, QUERY};
use lince_components::{Kind, Tools};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Request, Row, Snapshot, Value};
use lince_content::harness::{headless_content, StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

const COUNTER: &str = r#"{"format":"lince.custom_component","composition":{"name":"Day counter","parts":[
  {"id":"days","size":[200,30],"component":{"kind":"text","text":"0"}},
  {"id":"plus","position":[0,40],"size":[80,30],"component":{"kind":"button","label":"+1","action":{"action":"increment","record":7}}}
]}}"#;

#[test]
fn the_organ_lists_inspects_adds_deletes_and_saves() {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = FieldCatalogue::new(&[("head", 1), ("body", 2), ("quantity", 3), ("kind", 4)]);
    let tools = Tools::install(d.w());
    d.w().add_item(1, "Organ", tools.builder(Kind::Organ(OrganDef { sub: 900 })));
    // Tall enough for the old library's rows (the packages first, then the components).
    d.place(1, [0.0, 0.0], [640.0, 1060.0], Lod::Live);
    d.pump();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: 900, query, .. } if &**query == QUERY)), "the Sand query");
    let row = Row { key: 5, record: 77, rev: 1, values: smallvec::smallvec![(1, Value::Text("Day counter".into())), (2, Value::Text(COUNTER.into()))] };
    d.w().apply_envelope(&Envelope { stamp: 1, body: Body::Snapshot(Box::new(Snapshot { sub: 900, rev: 1, total: 1, keys: Arc::from([5u64]), window: 0..1, rows: Arc::from([row]) })) });
    d.pump();
    d.attach();
    d.click(Role::Button, "Select Day counter").expect("inspect");
    d.pump();
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Label, "inspected".into()), 4).expect("the inspected line");
    let shown = d.c.w.text_of(d.find(Role::Label, "inspected").unwrap()).unwrap_or_default();
    assert!(shown.contains("Day counter") && shown.contains("2 parts"), "{shown}");
    d.click(Role::Button, "Add independent local copy").expect("add");
    assert_eq!(tools.organ.take_ops(), vec![OrganOp::Add { name: "Day counter".into(), body: COUNTER.into() }]);
    d.w().store.out.clear();
    d.click(Role::Button, "Delete component").expect("delete");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Delete { record: 77, .. })));
    // Saving checks the document first, then asks with the allowlisted action.
    assert!(tools.organ.save(d.w(), "Broken", "{not json").is_err());
    let id = tools.organ.save(d.w(), "Day counter 2", COUNTER).expect("saved");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Action { id: i, record: None, action } if *i == id && action.contains("\"kind\":\"sand\"") && action.contains("create-record"))));
}

/// A contact's packages (CC13): the catalogue, one package shown with what it asks for, its
/// licences and credits, and received only once that has been shown.
#[test]
fn a_contacts_package_shows_what_it_asks_for_before_it_is_received() {
    use lince_components::organ::{asks_for, package_query, receive_action, PACKAGES};
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = FieldCatalogue::new(&[("head", 1), ("body", 2), ("kind", 4), ("name", 29), ("origin", 32), ("author", 46), ("execution", 47), ("public", 48), ("origin_verified", 49), ("version", 50), ("licenses", 51), ("credits", 52), ("permissions", 53), ("payload", 54)]);
    let tools = Tools::install(d.w());
    d.w().add_item(1, "Organ", tools.builder(Kind::Organ(OrganDef { sub: 900 })));
    d.place(1, [0.0, 0.0], [640.0, 720.0], Lod::Live);
    d.pump();
    let sub_of = |d: &StageDouble, q: &str| d.c.w.store.out.iter().find_map(|r| match r {
        Request::Subscribe { sub, query, .. } if &**query == q => Some(*sub),
        _ => None,
    });
    let psub = sub_of(&d, PACKAGES).expect("the catalogue is asked for");
    let snapshot = |d: &mut StageDouble, sub: u32, key: u64, record: u64, values: Vec<(u32, &str)>| {
        let row = Row { key, record, rev: 1, values: values.into_iter().map(|(f, v)| (f, Value::Text(v.into()))).collect() };
        d.w().apply_envelope(&Envelope { stamp: 1, body: Body::Snapshot(Box::new(Snapshot { sub, rev: 1, total: 1, keys: Arc::from([key]), window: 0..1, rows: Arc::from([row]) })) });
        d.pump();
    };
    snapshot(&mut d, psub, 12, 500, vec![(29, "Pomodoro"), (46, "Ana"), (50, "1.2"), (49, "true")]);
    d.attach();
    let line = d.c.w.text_of(d.find(Role::Label, "Pomodoro").expect("the package's line")).unwrap_or_default();
    assert_eq!(line.as_ref(), "Pomodoro by Ana · 1.2 · origin verified");
    d.click(Role::Button, "Show package Pomodoro").expect("show");
    let msub = sub_of(&d, &package_query(12)).expect("its manifest is asked for, by its row id");
    d.attach();
    assert!(d.find(Role::Button, "Receive Pomodoro").is_none(), "nothing to receive before the manifest is shown");
    assert!(tools.organ.receive(d.w()).is_none());
    snapshot(&mut d, msub, 12, 501, vec![(29, "Pomodoro"), (53, r#"["network","clipboard"]"#), (51, "MIT"), (52, "Ana, after the Pomodoro technique")]);
    d.attach();
    let asks = d.c.w.text_of(d.find(Role::Label, "asks for").expect("what it asks for")).unwrap_or_default();
    assert_eq!(asks.as_ref(), "“Pomodoro”. It asks for: network, clipboard.");
    assert!(d.find(Role::Label, "licences").is_some() && d.find(Role::Label, "credits").is_some());
    d.w().store.out.clear();
    d.click(Role::Button, "Receive Pomodoro").expect("receive");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Action { record: None, action, .. } if **action == *receive_action(12))), "{:?}", d.c.w.store.out);
    assert_eq!(asks_for("[]"), "It asks for no permissions.");
}
