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
    d.place(1, [0.0, 0.0], [640.0, 480.0], Lod::Live);
    d.pump();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Subscribe { sub: 900, query, .. } if &**query == QUERY)), "the Sand query");
    let row = Row { key: 5, record: 77, rev: 1, values: smallvec::smallvec![(1, Value::Text("Day counter".into())), (2, Value::Text(COUNTER.into()))] };
    d.w().apply_envelope(&Envelope { stamp: 1, body: Body::Snapshot(Box::new(Snapshot { sub: 900, rev: 1, total: 1, keys: Arc::from([5u64]), window: 0..1, rows: Arc::from([row]) })) });
    d.pump();
    d.attach();
    d.click(Role::Button, "Inspect Day counter").expect("inspect");
    d.pump();
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Label, "inspected".into()), 4).expect("the inspected line");
    let shown = d.c.w.text_of(d.find(Role::Label, "inspected").unwrap()).unwrap_or_default();
    assert!(shown.contains("Day counter") && shown.contains("2 parts"), "{shown}");
    d.click(Role::Button, "Add Day counter").expect("add");
    assert_eq!(tools.organ.take_ops(), vec![OrganOp::Add { name: "Day counter".into(), body: COUNTER.into() }]);
    d.w().store.out.clear();
    d.click(Role::Button, "Delete Day counter").expect("delete");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Delete { record: 77, .. })));
    // Saving checks the document first, then asks with the allowlisted action.
    assert!(tools.organ.save(d.w(), "Broken", "{not json").is_err());
    let id = tools.organ.save(d.w(), "Day counter 2", COUNTER).expect("saved");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Action { id: i, record: None, action } if *i == id && action.contains("\"kind\":\"sand\"") && action.contains("create-record"))));
}
