//! The Organ component library (CC13) through the stage double: its query of Sand Records, a
//! component inspected on a worker, added to the canvas through the Program, deleted, and a
//! composition saved into the Organ with the allowlisted action.

use lince_components::organ::{OrganDef, OrganOp, QUERY};
use lince_components::{Components, Kind};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Request, Row, Snapshot, Value};
use lince_content::harness::{StageDouble, Wait, headless_content};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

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
    let components = Components::install(d.w());
    d.w().add_item(
        1,
        "Organ",
        components.builder(Kind::Organ(OrganDef { sub: 900 })),
    );
    d.place(1, [0.0, 0.0], [640.0, 1060.0], Lod::Live);
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Subscribe { sub: 900, query, .. } if &**query == QUERY)),
        "the Sand query"
    );
    let row = Row {
        key: 5,
        record: 77,
        rev: 1,
        values: smallvec::smallvec![
            (1, Value::Text("Day counter".into())),
            (2, Value::Text(COUNTER.into()))
        ],
    };
    d.w().apply_envelope(&Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: 900,
            rev: 1,
            total: 1,
            keys: Arc::from([5u64]),
            window: 0..1,
            rows: Arc::from([row]),
        })),
    });
    d.pump();
    d.attach();
    d.click(Role::Button, "Select Day counter")
        .expect("inspect");
    d.pump();
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Label, "inspected".into()), 4)
        .expect("the inspected line");
    let shown =
        d.c.w
            .text_of(d.find(Role::Label, "inspected").unwrap())
            .unwrap_or_default();
    assert!(
        shown.contains("Day counter") && shown.contains("2 parts"),
        "{shown}"
    );
    d.click(Role::Button, "Add independent local copy")
        .expect("add");
    assert_eq!(
        components.organ.take_ops(),
        vec![OrganOp::Add {
            name: "Day counter".into(),
            body: COUNTER.into()
        }]
    );
    d.w().store.out.clear();
    d.click(Role::Button, "Delete component").expect("delete");
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Delete { record: 77, .. }))
    );
    assert!(components.organ.save(d.w(), "Broken", "{not json").is_err());
    let id = components
        .organ
        .save(d.w(), "Day counter 2", COUNTER)
        .expect("saved");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Action { id: i, record: None, action } if *i == id && action.contains("\"kind\":\"sand\"") && action.contains("create-record"))));
}

/// A contact's packages (CC13): the catalogue, one package shown with what it asks for, its
/// licences and credits, and received only once that has been shown.
#[test]
fn a_contacts_package_shows_what_it_asks_for_before_it_is_received() {
    use lince_components::organ::{PACKAGES, asks_for, package_query, receive_action};
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("kind", 4),
        ("name", 29),
        ("origin", 32),
        ("author", 46),
        ("execution", 47),
        ("public", 48),
        ("origin_verified", 49),
        ("version", 50),
        ("licenses", 51),
        ("credits", 52),
        ("permissions", 53),
        ("payload", 54),
    ]);
    let components = Components::install(d.w());
    d.w().add_item(
        1,
        "Organ",
        components.builder(Kind::Organ(OrganDef { sub: 900 })),
    );
    d.place(1, [0.0, 0.0], [640.0, 720.0], Lod::Live);
    d.pump();
    let sub_of = |d: &StageDouble, q: &str| {
        d.c.w.store.out.iter().find_map(|r| match r {
            Request::Subscribe { sub, query, .. } if &**query == q => Some(*sub),
            _ => None,
        })
    };
    let psub = sub_of(&d, PACKAGES).expect("the catalogue is asked for");
    let snapshot =
        |d: &mut StageDouble, sub: u32, key: u64, record: u64, values: Vec<(u32, &str)>| {
            let row = Row {
                key,
                record,
                rev: 1,
                values: values
                    .into_iter()
                    .map(|(f, v)| (f, Value::Text(v.into())))
                    .collect(),
            };
            d.w().apply_envelope(&Envelope {
                stamp: 1,
                body: Body::Snapshot(Box::new(Snapshot {
                    sub,
                    rev: 1,
                    total: 1,
                    keys: Arc::from([key]),
                    window: 0..1,
                    rows: Arc::from([row]),
                })),
            });
            d.pump();
        };
    snapshot(
        &mut d,
        psub,
        12,
        500,
        vec![(29, "Pomodoro"), (46, "Ana"), (50, "1.2"), (49, "true")],
    );
    d.attach();
    let line =
        d.c.w
            .text_of(d.find(Role::Label, "Pomodoro").expect("the package's line"))
            .unwrap_or_default();
    assert_eq!(line.as_ref(), "Pomodoro by Ana · 1.2 · origin verified");
    d.click(Role::Button, "Show package Pomodoro")
        .expect("show");
    let msub = sub_of(&d, &package_query(12)).expect("its manifest is asked for, by its row id");
    d.attach();
    assert!(
        d.find(Role::Button, "Receive Pomodoro").is_none(),
        "nothing to receive before the manifest is shown"
    );
    assert!(components.organ.receive(d.w()).is_none());
    snapshot(
        &mut d,
        msub,
        12,
        501,
        vec![
            (29, "Pomodoro"),
            (53, r#"["network","clipboard"]"#),
            (51, "MIT"),
            (52, "Ana, after the Pomodoro technique"),
        ],
    );
    d.attach();
    let asks =
        d.c.w
            .text_of(d.find(Role::Label, "asks for").expect("what it asks for"))
            .unwrap_or_default();
    assert_eq!(
        asks.as_ref(),
        "“Pomodoro”. It asks for: network, clipboard."
    );
    assert!(d.find(Role::Label, "licences").is_some() && d.find(Role::Label, "credits").is_some());
    d.w().store.out.clear();
    d.click(Role::Button, "Receive Pomodoro").expect("receive");
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Action { record: None, action, .. } if **action == *receive_action(12))), "{:?}", d.c.w.store.out);
    assert_eq!(asks_for("[]"), "It asks for no permissions.");
}

/// Another Organ's library is changed there (through the Program's connection, `RemoteOrgan`):
/// a component renamed, the selection saved as a new one, a component deleted, each a change of
/// that Organ's components, then its list asked for again.
#[test]
fn another_organs_components_are_renamed_saved_and_deleted_there() {
    use lince_components::organ::{RemoteAsk, RemoteOrgan};
    use lince_content::reactive::RtExt;
    use std::cell::RefCell;
    use std::rc::Rc;
    type Asked = Vec<(Arc<str>, RemoteAsk)>;
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = FieldCatalogue::new(&[("head", 1), ("body", 2), ("quantity", 3), ("kind", 4)]);
    let components = Components::install(d.w());
    let asked: Rc<RefCell<Asked>> = Rc::default();
    let log = asked.clone();
    d.w().set_ext(Rc::new(RemoteOrgan {
        ask: Rc::new(move |w, _item, organ, ask, answer| {
            let reply = match &ask {
                RemoteAsk::Connect => serde_json::json!({"login_required": false}),
                RemoteAsk::Query(_) => serde_json::json!([{"uid": "r_counter", "head": "Day counter", "body": COUNTER}]),
                _ => serde_json::json!({}),
            };
            log.borrow_mut().push((organ, ask));
            answer(w, &reply);
        }),
        uid: Rc::new(|_, _| None),
    }));
    d.w().add_item(
        1,
        "Organ",
        components.builder(Kind::Organ(OrganDef { sub: 900 })),
    );
    d.place(1, [0.0, 0.0], [640.0, 1060.0], Lod::Live);
    d.pump();
    components
        .organ
        .choose(d.w(), 1, Some(("r_other".into(), "Other Organ".into())));
    d.pump();
    d.attach();
    d.click(Role::Button, "Select Day counter").expect("chosen");
    d.pump();
    d.attach();
    let acts = |asked: &Rc<RefCell<Asked>>| {
        asked
            .borrow()
            .iter()
            .filter_map(|(o, a)| match a {
                RemoteAsk::Act(v) => Some((o.clone(), v.clone())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    d.click(Role::Button, "Rename").expect("rename");
    assert_eq!(
        acts(&asked),
        vec![(
            "r_other".into(),
            serde_json::json!({"action":"edit-record-text","target":"r_counter","head":"Day counter"})
        )]
    );
    d.w().set(components.organ.selection, vec![7]);
    d.click(Role::Button, "Save selection as new component")
        .expect("save");
    assert!(matches!(
        components.organ.take_ops().as_slice(),
        [OrganOp::Save { .. }]
    ));
    components
        .organ
        .composed(d.w(), None, "Day counter 2", Ok(COUNTER.to_string()));
    let last = acts(&asked).pop().expect("a change").1;
    assert_eq!(
        (&last["action"], &last["kind"], &last["head"]),
        (
            &serde_json::json!("create-record"),
            &serde_json::json!("sand"),
            &serde_json::json!("Day counter 2")
        )
    );
    d.pump();
    d.attach();
    d.click(Role::Button, "Select Day counter")
        .expect("chosen again");
    d.click(Role::Button, "Delete component").expect("delete");
    assert_eq!(
        acts(&asked).pop().expect("a change").1,
        serde_json::json!({"action":"delete-record","target":"r_counter"})
    );
    assert!(
        asked
            .borrow()
            .iter()
            .filter(|(_, a)| matches!(a, RemoteAsk::Query(_)))
            .count()
            >= 4
    );
}
