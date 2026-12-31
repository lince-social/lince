use lince_components::card::{CardDef, Fit, Property};
use lince_components::kanban::KanbanDef;
use lince_components::protein::{ProteinDef, View};
use lince_components::todo::TodoDef;
use lince_components::{Components, Kind};
use lince_content::bus::{
    Body, Delta, Envelope, FieldCatalogue, ListOp, MutationOk, Patch, Receipt, Request, Row,
    Snapshot, Value,
};
use lince_content::harness::{StageDouble, Wait, headless_content};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use smallvec::smallvec;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

pub fn catalogue() -> FieldCatalogue {
    FieldCatalogue::new(&[
        ("head", 1),
        ("body", 2),
        ("quantity", 3),
        ("kind", 4),
        ("slug", 5),
        ("concept", 6),
        ("unit", 7),
        ("place", 8),
        ("organ", 9),
        ("start_date", 10),
        ("due_date", 11),
        ("assertions", 15),
        ("links", 16),
        ("extension", 17),
    ])
}

fn setup() -> (StageDouble, Components) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = catalogue();
    let t = Components::install(d.w());
    (d, t)
}

fn row(r: u64, head: &str, qty: i64, kind: &str, links: &[u64]) -> Row {
    Row {
        key: r,
        record: r,
        rev: 1,
        values: smallvec![
            (1, Value::Text(head.into())),
            (3, Value::Int(qty)),
            (4, Value::Text(kind.into())),
            (16, Value::Ids(Arc::from(links.to_vec())))
        ],
    }
}

fn snapshot(d: &mut StageDouble, sub: u32, rows: Vec<Row>) {
    let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub,
            rev: 1,
            total: keys.len() as u32,
            keys: Arc::from(keys.clone()),
            window: 0..keys.len() as u32,
            rows: Arc::from(rows),
        })),
    });
}

#[test]
fn a_template_card_from_a_field_list() {
    let (mut d, _t) = setup();
    let def = CardDef {
        width: 320.0,
        properties: vec![
            Property::text("head").square(),
            Property::text("quantity").edit(),
            Property::text("unit").local("kg"),
            Property::text("body").fit(Fit::Clip),
            Property::text("kind").fit(Fit::GrowDown),
        ],
        delete: true,
    };
    let tpl = lince_components::card::compile(d.w(), &def, None);
    d.w().store_patch(&Patch {
        record: 7,
        rev: 1,
        field: 1,
        value: Value::Text("Buy milk".into()),
    });
    d.w().store_patch(&Patch {
        record: 7,
        rev: 1,
        field: 3,
        value: Value::Int(-1),
    });
    d.w().add_item(
        1,
        "Card",
        std::rc::Rc::new(move |w: &mut lince_content::world::World, _, root| {
            w.instantiate(tpl, root, 7);
        }),
    );
    d.place(1, [0.0, 0.0], [320.0, 300.0], Lod::Live);
    d.pump();
    d.attach();
    let unit = d.find(Role::Label, "unit").expect("the unit property");
    assert_eq!(d.c.w.text_of(unit).as_deref(), Some("kg"));
    assert_eq!(d.c.w.store.peek(7, 7), Value::None);
    d.wait(
        Wait::Value(Role::TextInput, "quantity".into(), "\u{2212}1".into()),
        3,
    )
    .unwrap();
    assert!(d.glyph_count(1) > 10);
    assert!(
        d.find(Role::Label, "Delete this Record").is_none(),
        "no delete action given: no button"
    );
}

#[test]
fn the_record_card_keeps_its_accordion_per_record() {
    let (mut d, components) = setup();
    for (r, title) in [(1u64, "Buy milk"), (2, "Call the plumber")] {
        d.w().store_patch(&Patch {
            record: r,
            rev: 1,
            field: 1,
            value: Value::Text(title.into()),
        });
        d.w().store_patch(&Patch {
            record: r,
            rev: 1,
            field: 3,
            value: Value::Int(-1),
        });
        d.w()
            .add_item(r as u32, title, components.builder(Kind::RecordCard));
        d.w().items.get_mut(&(r as u32)).unwrap().record = Some(r);
        d.place(r as u32, [r as f32 * 400.0, 0.0], [380.0, 400.0], Lod::Live);
    }
    d.pump();
    d.attach();
    assert!(d.find(Role::Label, "quantity").is_some());
    assert!(
        d.find(Role::Label, "Planning").is_none(),
        "the accordion starts closed"
    );
    let b = d.find(Role::Button, "Show or hide properties").unwrap();
    let [_, _, width, height] = d.node_rect(b).unwrap();
    assert!(width >= 24.0 && height >= 24.0, "{width} × {height}");
    d.click(Role::Button, "Show or hide properties").unwrap();
    assert!(
        d.find(Role::Label, "Planning").is_some(),
        "open: the four groups"
    );
    let saved = components.views.snapshot(&d.c.w);
    assert_eq!(
        saved.len(),
        1,
        "only the card that was opened has state to save: {saved:?}"
    );
    let opened = saved[0].0 as u32;
    d.w().release_item(opened);
    d.pump();
    d.w().build_item(opened);
    d.pump();
    d.attach();
    assert!(d.find(Role::Label, "Planning").is_some(), "rebuilt open");
}

#[test]
fn the_record_card_hosts_the_assertion_editor_the_program_installed() {
    use lince_content::rows::{NodeKind, Semantics};
    use lince_content::style::{LayoutStyle, Visual};
    use std::cell::RefCell;
    use std::rc::Rc;
    let (mut d, components) = setup();
    let built: Rc<RefCell<Vec<(u64, bool)>>> = Rc::default();
    let b = built.clone();
    d.w()
        .set_ext(Rc::new(lince_component_hosts::AssertionEditor(Rc::new(
            move |w: &mut lince_content::world::World, parent, record, editable| {
                b.borrow_mut().push((record, editable));
                let n = w.node(
                    parent,
                    NodeKind::Box,
                    LayoutStyle::default().fixed(100.0, 20.0),
                    Visual::NONE,
                );
                w.semantics(
                    n,
                    Semantics {
                        role: Role::Group,
                        name: Some("hosted assertions".into()),
                        ..Default::default()
                    },
                );
            },
        ))));
    d.w().store_patch(&Patch {
        record: 1,
        rev: 1,
        field: 1,
        value: Value::Text("Buy milk".into()),
    });
    d.w().store_patch(&Patch {
        record: 1,
        rev: 1,
        field: 15,
        value: Value::Text("#shopping".into()),
    });
    d.w()
        .add_item(1, "Buy milk", components.builder(Kind::RecordCard));
    d.w().items.get_mut(&1).unwrap().record = Some(1);
    d.place(1, [0.0, 0.0], [380.0, 400.0], Lod::Live);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Group, "hosted assertions").is_some(),
        "the hosted editor"
    );
    assert_eq!(
        *built.borrow(),
        [(1, true)],
        "for the card's Record, editable"
    );
    assert!(
        d.find(Role::Label, "#shopping").is_none(),
        "in place of the text"
    );
}

#[test]
fn a_relation_title_is_a_clipped_draggable_button_that_picks_its_record() {
    use lince_content::reactive::RtExt;
    use std::rc::Rc;
    let (mut d, _) = setup();
    let title = "Lince, the philosophy ".repeat(32);
    d.w().store_patch(&Patch {
        record: 7,
        rev: 1,
        field: 1,
        value: Value::Text(title.clone().into()),
    });
    let picked = Rc::new(std::cell::Cell::new(None));
    let read = picked.clone();
    let name = d.w().rt.event_name(lince_components::protein::PICK_RECORD);
    d.w().listen(name, move |_, msg| {
        read.set(msg.payload.downcast_ref::<(u32, u64)>().copied())
    });
    d.w().add_item(
        1,
        "Trail",
        Rc::new(|w, _, root| {
            let active = w.signal(Some(7));
            lince_components::card::record_card_title(w, root, 7, 3, active);
        }),
    );
    d.place(1, [0., 0.], [320., 64.], Lod::Live);
    d.pump();
    d.attach();
    let button = d.find(Role::Button, &title).unwrap();
    assert!(d.c.w.rows.handlers[&button].drag);
    assert!(d.c.w.fields.is_empty());
    let [_, _, width, height] = d.node_rect(button).unwrap();
    assert!(width <= 320. && height <= 64.);
    d.click(Role::Button, &title).unwrap();
    assert_eq!(picked.get(), Some((3, 7)));
}

#[test]
fn orbit_starts_without_a_subscription_and_keeps_the_same_nodes_across_edit_mode() {
    use lince_components::protein::{Areas, PICK_RECORD, relation_area};
    use lince_content::reactive::RtExt;
    use lince_content::world::BodyHit;
    use std::rc::Rc;
    let (mut d, _) = setup();
    let edit = d.w().signal(false);
    let mut def = ProteinDef::new("Orbit", "", 7);
    def.view = View::Relation;
    def.orbit = true;
    d.w().add_item(1, "Orbit", relation_area(def, edit));
    d.place(1, [0., 0.], [900., 900.], Lod::Live);
    d.pump();
    d.attach();
    assert_eq!(d.c.w.items[&1].body, BodyHit::None);
    assert!(d.find(Role::Label, "status").is_none());
    d.w().set(edit, true);
    d.pump();
    assert_eq!(d.c.w.items[&1].body, BodyHit::Whole);
    assert!(d.find(Role::Label, "status").is_some());
    assert_eq!(&*Areas::status(d.w(), 1), "No Protein selected");
    assert!(!d.c.w.store.subs.contains_key(&7));
    assert!(Areas::edit(d.w(), 1, |def| def.query = "chosen".into()));
    d.pump();
    snapshot(&mut d, 7, vec![row(9, "Example", 1, "plain", &[])]);
    d.pump();
    let node = d.c.w.item_of_row(1, 9).unwrap();
    assert_eq!(d.items[&node].size, [22., 22.]);
    for editing in [false, true, false] {
        d.w().set(edit, editing);
        d.pump();
        assert_eq!(d.find(Role::Label, "status").is_some(), editing);
        assert_eq!(d.c.w.item_of_row(1, 9), Some(node));
    }
    assert_eq!(
        d.c.w
            .store
            .out
            .iter()
            .filter(|req| matches!(req, Request::Subscribe { sub: 7, .. }))
            .count(),
        1
    );
    let picked = Rc::new(std::cell::Cell::new(None));
    let read = picked.clone();
    let name = d.w().rt.event_name(PICK_RECORD);
    d.w().listen(name, move |_, msg| {
        read.set(msg.payload.downcast_ref::<(u32, u64)>().copied())
    });
    d.c.handle(lince_wire::UiEvent::PickRecord { item: node });
    d.pump();
    assert_eq!(picked.get(), Some((1, 9)));
}

#[test]
fn orbit_paging_keeps_the_records_in_common_when_every_result_key_changes() {
    use lince_components::protein::relation_area;
    use lince_content::reactive::RtExt;
    let (mut d, _) = setup();
    let edit = d.w().signal(false);
    let mut def = ProteinDef::new("Trail", r#"{"include":{"trail_root":"first"}}"#, 7);
    def.view = View::Relation;
    def.orbit = true;
    d.w().add_item(1, "Trail", relation_area(def, edit));
    d.place(1, [0., 0.], [900., 900.], Lod::Live);
    d.pump();
    d.attach();
    let page = |first: u64, offset: u64| {
        (first..first + 500)
            .enumerate()
            .map(|(i, r)| {
                let mut data = row(r, &r.to_string(), 0, "task", &[r + 1]);
                data.key = offset + i as u64;
                data
            })
            .collect::<Vec<_>>()
    };
    snapshot(&mut d, 7, page(1, 10_000));
    d.pump();
    let nodes = |d: &StageDouble| {
        (1..=500).map(|r| d.c.w.item_of_row(1, r)).collect::<Vec<_>>()
    };
    let initial = nodes(&d);
    assert!(initial.iter().all(Option::is_some));
    assert_eq!(d.edges_of(1), Some(499));
    for (name, offset, shift) in [("same", 20_000, 0), ("next", 30_000, 12)] {
        let demand = d.w().store.subs[&7].demand.clone();
        let query = format!(r#"{{"include":{{"trail_root":"{name}"}}}}"#);
        d.w().keep_rows_on_reissue(7);
        d.w().hold_query(1, 7, query.into(), demand);
        d.w().expect_trail_root(7, 126 + shift);
        snapshot(&mut d, 7, vec![row(900, "Superseded", 0, "task", &[])]);
        d.pump();
        assert!(d.c.w.store.subs[&7].reissued);
        assert_eq!(nodes(&d), initial);
        assert_eq!(d.edges_of(1), Some(499));
        let mut rows = page(1 + shift, offset);
        rows.rotate_left(125);
        snapshot(&mut d, 7, rows);
        d.pump();
        let next = nodes(&d);
        let start = shift as usize;
        assert!(next[..start].iter().all(Option::is_none));
        assert_eq!(&next[start..], &initial[start..]);
        assert_eq!(d.owned[&1].len(), 500);
        assert_eq!(d.edges_of(1), Some(499));
    }
    assert!(d.c.w.item_of_row(1, 512).is_some());
    snapshot(&mut d, 7, page(14_501, 40_000));
    d.pump();
    assert!(nodes(&d).iter().all(Option::is_none));
    assert!(d.c.w.item_of_row(1, 15_000).is_some());
    assert_eq!(d.edges_of(1), Some(499));
    snapshot(&mut d, 7, Vec::new());
    d.pump();
    assert!(d.owned.get(&1).is_none_or(|m| m.is_empty()));
    assert_eq!(d.edges_of(1).unwrap_or_default(), 0);
}

#[test]
fn a_relation_view_arranges_by_the_graph_and_links_its_members() {
    let (mut d, components) = setup();
    let mut def = ProteinDef::new("Tasks", "tasks", 7);
    def.view = View::Relation;
    d.w()
        .add_item(1, "Tasks", components.builder(Kind::ProteinArea(def)));
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.zoom = 0.45;
    d.pump();
    let rows: Vec<Row> = (1..=1000u64)
        .map(|r| {
            let links: Vec<u64> = if r > 1 { vec![r - 1] } else { Vec::new() };
            row(r, &format!("Task {r}"), -1, "task", &links)
        })
        .collect();
    snapshot(&mut d, 7, rows);
    d.pump();
    assert!(
        matches!(
            d.arrangement.get(&1),
            Some(lince_content::place::Arrangement::Graph(_))
        ),
        "{:?}",
        d.arrangement.get(&1)
    );
    assert_eq!(
        d.owned.get(&1).map_or(0, |m| m.len()),
        1000,
        "every member is a placement"
    );
    assert_eq!(d.edges_of(1), Some(999), "999 links among members");
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Delta(Box::new(Delta {
            sub: 7,
            base: 1,
            rev: 2,
            total: 999,
            list: smallvec![ListOp::Remove { at: 0 }],
            patches: smallvec![],
        })),
    });
    d.pump();
    assert_eq!(d.edges_of(1), Some(998));
}

#[test]
fn a_listening_area_shows_the_selected_record_unless_edits_are_unsaved() {
    use lince_components::protein::{RECORD_SELECTED, UNSAVED_EDITS};
    use lince_content::reactive::RtExt;
    let (mut d, components) = setup();
    let mut def = ProteinDef::new("Tasks", "tasks", 7);
    def.listen_record_selection = true;
    d.w()
        .add_item(1, "Tasks", components.builder(Kind::ProteinArea(def)));
    d.w().add_item(
        2,
        "Quiet",
        components.builder(Kind::ProteinArea(ProteinDef::new("Quiet", "tasks", 8))),
    );
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.place(2, [0.0, 400.0], [600.0, 60.0], Lod::Live);
    d.pump();
    snapshot(
        &mut d,
        7,
        vec![
            row(1, "Buy milk", -1, "task", &[]),
            row(2, "Review", -1, "task", &[]),
        ],
    );
    d.pump();
    let queries = |d: &StageDouble, sub: u32| -> Vec<String> {
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| match r {
                Request::Subscribe { sub: s, query, .. } if *s == sub => Some(query.to_string()),
                _ => None,
            })
            .collect()
    };
    let select = |d: &mut StageDouble, record: u64| {
        let name = d.w().rt.event_name(RECORD_SELECTED);
        let root = d.w().rt.root();
        d.w().emit(root, name, std::rc::Rc::new(record));
        d.pump();
    };
    let pending = d.w().mutate(1, 3, Value::Int(0));
    select(&mut d, 42);
    assert_eq!(queries(&d, 7), ["tasks"], "the query stays");
    d.attach();
    assert!(
        d.c.w
            .rows
            .semantics
            .iter()
            .any(|(n, s)| s.name.as_deref() == Some("status")
                && d.c.w.rows.is_live(*n)
                && d.c.w.text_of(*n).as_deref() == Some(UNSAVED_EDITS)),
        "TC61"
    );
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Receipt(Receipt::Mutation {
            id: pending,
            result: Ok(MutationOk {
                record_rev: 2,
                warnings: vec![],
                created: None,
            }),
        }),
    });
    d.pump();
    select(&mut d, 42);
    assert_eq!(queries(&d, 7), ["tasks", "record 42"], "TC60");
    assert!(
        !d.c.w
            .rows
            .semantics
            .iter()
            .any(|(n, s)| s.name.as_deref() == Some("status")
                && d.c.w.rows.is_live(*n)
                && d.c.w.text_of(*n).as_deref() == Some(UNSAVED_EDITS)),
        "the notice is gone"
    );
    assert_eq!(queries(&d, 8), ["tasks"]);
}

#[test]
fn a_match_only_filter_places_nothing_and_hands_its_matches_to_dynamics() {
    let (mut d, components) = setup();
    let mut mo = ProteinDef::new("Match", "filter", 9);
    mo.view = View::MatchOnly;
    d.w()
        .add_item(2, "Match", components.builder(Kind::ProteinArea(mo)));
    d.place(2, [0.0, 400.0], [300.0, 60.0], Lod::Live);
    d.w().areas(
        2,
        vec![lince_content::place::AreaDef {
            key: 0,
            rect: [0.0, 0.0, 300.0, 60.0],
            sort: None,
            attract: false,
            ..Default::default()
        }],
    );
    d.pump();
    snapshot(&mut d, 9, vec![row(2, "b", -1, "plain", &[])]);
    d.pump();
    assert!(
        d.owned.get(&2).is_none_or(|m| m.is_empty()),
        "a match-only filter places nothing"
    );
    assert_eq!(
        d.rules_sent().last().copied().flatten(),
        Some(1),
        "its one match went to Dynamics as the Area's filter"
    );
}

#[test]
fn the_todo_completes_at_once_and_undoes() {
    let (mut d, components) = setup();
    d.w().add_item(
        1,
        "Todo",
        components.builder(Kind::Todo(TodoDef {
            sub: 3,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], [420.0, 500.0], Lod::Live);
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Label, "Todo focus".into()), 3)
        .unwrap();
    snapshot(
        &mut d,
        3,
        (1..=60u64)
            .map(|r| row(r, &format!("Task {r}"), -1, "plain", &[]))
            .collect(),
    );
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Task 1".into()), 5)
        .unwrap();
    let undo = d.find(Role::Button, "Undo completion").unwrap();
    let previous = d.find(Role::Button, "Previous").unwrap();
    let next = d.find(Role::Button, "Next").unwrap();
    assert!(d.c.w.rows.semantics[&previous].disabled);
    assert!(!d.c.w.rows.semantics[&next].disabled);
    d.click(Role::Button, "Next").unwrap();
    d.pump();
    assert!(!d.c.w.rows.semantics[&previous].disabled);
    d.click(Role::Button, "Next").unwrap();
    d.pump();
    assert!(d.c.w.rows.semantics[&next].disabled);
    d.click(Role::Button, "Previous").unwrap();
    d.click(Role::Button, "Previous").unwrap();
    d.pump();
    assert!(d.c.w.rows.semantics[&previous].disabled);
    assert!(d.c.w.rows.semantics[&undo].disabled);
    d.click(Role::Button, "Task 1").unwrap();
    let list = d.find(Role::List, "tasks").unwrap();
    d.w().set_focus(Some(list));
    d.press(0x6a);
    d.press(keysym::SPACE);
    assert_eq!(
        d.c.w.store.peek(2, 3),
        Value::Int(0),
        "Task 2 completed: quantity is exactly 0"
    );
    d.pump();
    assert!(
        d.find(Role::Button, "Task 2").is_none(),
        "the row left the list at once"
    );
    assert!(!d.c.w.rows.semantics[&undo].disabled);
    d.click(Role::Button, "Undo completion").unwrap();
    d.pump();
    assert!(d.c.w.rows.semantics[&undo].disabled);
    assert_eq!(
        d.c.w.store.peek(2, 3),
        Value::Int(-1),
        "undo restored the earlier quantity"
    );
    d.click(Role::TextInput, "New task").unwrap();
    d.text("  write the report  ");
    d.click(Role::Button, "Add task").unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Create { values, .. } if values.contains(&(1, Value::Text("write the report".into()))) && values.contains(&(3, Value::Int(-1))))));
}

#[test]
fn the_todo_keeps_its_settings_and_its_query_belongs_to_it() {
    let (mut d, components) = setup();
    let def = TodoDef {
        sub: 5,
        protein: "Groceries".into(),
        show_ids: true,
        new_task: "half typed".into(),
    };
    d.w()
        .add_item(1, "Todo", components.builder(Kind::Todo(def.clone())));
    d.pump();
    let subscribes = |d: &StageDouble| {
        d.c.w.store.out.iter().filter(|r| matches!(r, Request::Subscribe { sub: 5, query, .. } if &**query == "Groceries")).count()
    };
    assert_eq!(subscribes(&d), 0, "restoring started no query");
    d.place(1, [0.0, 0.0], [420.0, 500.0], Lod::Live);
    d.pump();
    d.attach();
    assert_eq!(subscribes(&d), 1, "shown: the saved Protein's query");
    let ids = d.find(Role::Button, "Show ids").unwrap();
    assert_eq!(d.c.w.text_of(ids).as_deref(), Some("Show ids: on"));
    d.wait(
        Wait::Value(Role::TextInput, "New task".into(), "half typed".into()),
        3,
    )
    .unwrap();
    d.click(Role::TextInput, "New task").unwrap();
    d.text(" more");
    let saved = |d: &StageDouble| match components.settings(&d.c.w, 1) {
        Some(Kind::Todo(s)) => Some(s),
        _ => None,
    };
    assert_eq!(
        saved(&d),
        Some(TodoDef {
            new_task: "half typed more".into(),
            ..def.clone()
        })
    );
    let demands = |d: &StageDouble| {
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| {
                if let Request::SetDemand { sub: 5, demand } = r {
                    Some(demand.live)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    d.w().release_item(1);
    d.pump();
    assert_eq!(demands(&d), vec![false], "no rows: nothing live");
    d.w().build_item(1);
    d.pump();
    d.attach();
    assert_eq!(
        demands(&d),
        vec![false, true],
        "built again: resumed, not issued again"
    );
    assert_eq!(subscribes(&d), 1);
    d.wait(
        Wait::Value(Role::TextInput, "New task".into(), "half typed more".into()),
        3,
    )
    .unwrap();
    components.close(d.w(), 1);
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Unsubscribe { sub: 5 })),
        "closing ended its subscription"
    );
    assert!(saved(&d).is_none());
}

#[test]
fn the_todo_refuses_with_its_reasons_and_reports_its_operations() {
    let (mut d, components) = setup();
    d.w().add_item(
        1,
        "Todo",
        components.builder(Kind::Todo(TodoDef {
            sub: 3,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], [420.0, 500.0], Lod::Live);
    d.pump();
    d.attach();
    let status = |d: &mut StageDouble, s: &str| {
        d.wait(Wait::Value(Role::Label, "status".into(), s.into()), 3)
    };
    d.wait(Wait::Visible(Role::Label, "Waiting for tasks…".into()), 3)
        .unwrap();
    let list = d.find(Role::List, "tasks").unwrap();
    d.focus = Some(1);
    d.w().set_focus(Some(list));
    d.press(keysym::SPACE);
    status(&mut d, "Wait for the task queue to load").unwrap();
    let long = format!("{}end", "lorem ipsum dolor ".repeat(80));
    let mut rows: Vec<Row> = (1..=5u64)
        .map(|r| row(r, &format!("Task {r}"), -1, "plain", &[]))
        .collect();
    rows[0].values.push((2, Value::Text(long.clone().into())));
    snapshot(&mut d, 3, rows);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::Label, &long.chars().take(1000).collect::<String>())
            .is_some(),
        "the body's first 1,000 characters"
    );
    assert!(d.find(Role::Label, "Waiting for tasks…").is_none());
    status(
        &mut d,
        "Live · j/k or arrows select; Enter or Space completes",
    )
    .unwrap();
    d.w()
        .ops
        .forbidden
        .insert(lince_components::todo::OP_COMPLETE.into());
    d.press(keysym::SPACE);
    status(&mut d, "The tutorial does not allow completing a task now").unwrap();
    assert_eq!(d.c.w.store.peek(1, 3), Value::Int(-1));
    d.w().ops.forbidden.clear();
    d.press(keysym::SPACE);
    assert_eq!(d.c.w.store.peek(1, 3), Value::Int(0));
    status(&mut d, "Saving locally…").unwrap();
    d.click(Role::Button, "Undo completion").unwrap();
    let done: Vec<&str> = d.c.w.ops.done.iter().map(|o| &*o.1).collect();
    assert_eq!(done, vec!["complete a task", "undo a task"]);
    d.pump();
    let title = d.find(Role::Button, "Task 1").unwrap();
    let line = d.c.w.rows.parent[title as usize];
    let done_b = d.c.w.rows.first[line as usize];
    d.c.w.apply_envelope(&Envelope {
        stamp: 9,
        body: Body::Delta(Box::new(Delta {
            sub: 3,
            base: 1,
            rev: 2,
            total: 4,
            list: smallvec![ListOp::Remove { at: 0 }],
            patches: smallvec![],
        })),
    });
    let Some(lince_content::rows::Action::Fn(f)) =
        d.c.w
            .rows
            .handlers
            .get(&done_b)
            .and_then(|h| h.click.clone())
    else {
        panic!("Done has an action")
    };
    f(&mut d.c.w, done_b);
    d.pump();
    status(&mut d, "The task is no longer in this queue").unwrap();
    d.click(
        Role::TextInput,
        "Saved Protein name, slug or uid (blank uses the focus queue)",
    )
    .unwrap();
    d.text(&"p".repeat(1025));
    d.click(Role::Button, "Use Protein").unwrap();
    status(&mut d, "Protein reference is too long").unwrap();
    let pf = d
        .find(
            Role::TextInput,
            "Saved Protein name, slug or uid (blank uses the focus queue)",
        )
        .unwrap();
    d.w().set_field_text(pf, "Groceries");
    d.click(Role::Button, "Use Protein").unwrap();
    assert!(
        d.c.w.store.out.iter().any(
            |r| matches!(r, Request::Subscribe { sub: 3, query, .. } if &**query == "Groceries")
        )
    );
    status(&mut d, "Loading tasks…").unwrap();
    assert!(
        d.find(Role::Button, "Task 2").is_none(),
        "an empty list until the new result"
    );
    d.wait(Wait::Visible(Role::Label, "Waiting for tasks…".into()), 3)
        .unwrap();
}

#[test]
fn a_new_task_clears_its_field_only_if_it_still_holds_what_was_sent() {
    let (mut d, components) = setup();
    d.w().add_item(
        1,
        "Todo",
        components.builder(Kind::Todo(TodoDef {
            sub: 3,
            ..Default::default()
        })),
    );
    d.place(1, [0.0, 0.0], [420.0, 500.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(&mut d, 3, vec![row(1, "Task 1", -1, "plain", &[])]);
    d.pump();
    let creates = |d: &StageDouble| {
        d.c.w
            .store
            .out
            .iter()
            .filter_map(|r| {
                if let Request::Create { id, .. } = r {
                    Some(*id)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    let receipt = |d: &mut StageDouble, id| {
        d.c.bus.push_back(Envelope {
            stamp: 7,
            body: Body::Receipt(Receipt::Mutation {
                id,
                result: Ok(MutationOk {
                    record_rev: 1,
                    warnings: Vec::new(),
                    created: None,
                }),
            }),
        });
        d.pump();
    };
    d.click(Role::TextInput, "New task").unwrap();
    let add = d.find(Role::Button, "Add task").unwrap();
    assert!(d.c.w.rows.semantics[&add].disabled);
    d.text("write the report");
    d.pump();
    assert!(!d.c.w.rows.semantics[&add].disabled);
    d.press(keysym::RETURN);
    d.press(keysym::RETURN);
    d.pump();
    assert!(d.c.w.rows.semantics[&add].disabled);
    let first = creates(&d);
    assert_eq!(first.len(), 1, "Enter sent the task once");
    d.text(" now");
    receipt(&mut d, first[0]);
    d.wait(
        Wait::Value(
            Role::TextInput,
            "New task".into(),
            "write the report now".into(),
        ),
        3,
    )
    .unwrap();
    d.wait(Wait::Value(Role::Label, "status".into(), "Saved".into()), 3)
        .unwrap();
    d.click(Role::Button, "Add task").unwrap();
    let second = creates(&d);
    assert_eq!(second.len(), 2);
    d.c.bus.push_back(Envelope {
        stamp: 8,
        body: Body::Receipt(Receipt::Mutation {
            id: second[1],
            result: Err("Cannot save task".into()),
        }),
    });
    d.pump();
    assert!(!d.c.w.rows.semantics[&add].disabled);
    d.wait(Wait::Value(Role::Label, "status".into(), "Cannot save task".into()), 3).unwrap();
    d.click(Role::Button, "Add task").unwrap();
    let retry = creates(&d);
    assert_eq!(retry.len(), 3);
    receipt(&mut d, retry[2]);
    d.wait(
        Wait::Value(Role::TextInput, "New task".into(), "".into()),
        3,
    )
    .unwrap();
}

#[test]
fn the_kanban_names_its_columns_sends_their_rules_and_counts() {
    let (mut d, components) = setup();
    d.w().add_item(
        1,
        "Board",
        components.builder(Kind::Kanban(KanbanDef {
            sub: 4,
            query: "tasks".into(),
        })),
    );
    d.place(1, [0.0, 0.0], [1900.0, 700.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(
        &mut d,
        4,
        vec![
            row(1, "a", -1, "task", &[]),
            row(2, "b", -1, "task", &[]),
            row(3, "c", -4, "task", &[]),
        ],
    );
    d.pump();
    assert_eq!(
        d.rules_sent().len(),
        7,
        "the seven columns' rules went to Dynamics, once each"
    );
    d.wait(Wait::Value(Role::Label, "Todo count".into(), "2".into()), 3)
        .unwrap();
    d.wait(
        Wait::Value(Role::Label, "Review count".into(), "1".into()),
        3,
    )
    .unwrap();
    d.c.bus.push_back(Envelope {
        stamp: 2,
        body: Body::Delta(Box::new(Delta {
            sub: 4,
            base: 1,
            rev: 2,
            total: 4,
            list: smallvec![ListOp::Insert {
                at: 3,
                key: 4,
                row: Some(Box::new(row(4, "d", 0, "task", &[])))
            }],
            patches: smallvec![],
        })),
    });
    d.pump();
    assert_eq!(
        d.rules_sent().len(),
        7,
        "unchanged rules are not sent again"
    );
    d.wait(
        Wait::Value(Role::Label, "Backlog count".into(), "1".into()),
        3,
    )
    .unwrap();
}

#[test]
fn a_drop_through_the_dynamics_ring_is_one_edit_with_its_receipt_back() {
    use lince_content::vocab::{Decimal, QuantityOp};
    use lince_wire::DynCmd;
    use lince_wire::dynamics::{Change, DynContentEvent};
    let (mut d, components) = setup();
    d.w().add_item(
        1,
        "Board",
        components.builder(Kind::Kanban(KanbanDef {
            sub: 4,
            query: "tasks".into(),
        })),
    );
    d.place(1, [0.0, 0.0], [1900.0, 700.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(
        &mut d,
        4,
        vec![
            row(1, "a", -1, "task", &[]),
            row(2, "b", -1, "task", &[]),
            row(3, "c", -4, "task", &[]),
        ],
    );
    d.pump();
    d.c.w.dyn_out.clear();
    let change = Change {
        record: 1,
        quantity: Some(QuantityOp::Set(Decimal::int(-4))),
        assert: vec!["review".into()],
        retract: vec!["todo".into()],
        assign: vec![],
        unassign: vec![],
        fired: vec![],
    };
    d.c.dynamics(DynContentEvent::Write {
        world: 1,
        tick: 40,
        row: 7,
        change,
    });
    d.pump();
    d.wait(Wait::Value(Role::Label, "Todo count".into(), "1".into()), 3)
        .unwrap();
    d.wait(
        Wait::Value(Role::Label, "Review count".into(), "2".into()),
        3,
    )
    .unwrap();
    let id = match d
        .c
        .w
        .store
        .out
        .iter()
        .rev()
        .find(|r| matches!(r, Request::Change { .. }))
    {
        Some(Request::Change {
            id,
            record: 1,
            quantity: Some((3, Value::Int(-4))),
            assert,
            retract,
            ..
        }) if &*assert[0] == "review" && &*retract[0] == "todo" => *id,
        other => panic!("one edit with the quantity and both concepts: {other:?}"),
    };
    d.c.bus.push_back(Envelope {
        stamp: 3,
        body: Body::Receipt(Receipt::Mutation {
            id,
            result: Ok(MutationOk {
                record_rev: 2,
                warnings: Vec::new(),
                created: None,
            }),
        }),
    });
    d.pump();
    assert!(
        d.c.w.dyn_out.iter().any(|c| matches!(
            c,
            DynCmd::Receipt {
                world: 1,
                record: 1,
                accepted: true
            }
        )),
        "the receipt went back to Dynamics"
    );
}

#[test]
fn the_kanban_settings_choose_its_protein_and_are_saved() {
    let (mut d, components) = setup();
    d.w().add_item(
        1,
        "Board",
        components.builder(Kind::Kanban(KanbanDef {
            sub: 4,
            query: "tasks".into(),
        })),
    );
    d.place(1, [0.0, 0.0], [1900.0, 700.0], Lod::Live);
    d.pump();
    d.attach();
    assert!(
        d.find(Role::TextInput, "Protein name, slug or uid")
            .is_none(),
        "settings start closed"
    );
    d.click(Role::Button, "Settings").unwrap();
    d.wait(
        Wait::Value(
            Role::TextInput,
            "Protein name, slug or uid".into(),
            "tasks".into(),
        ),
        3,
    )
    .unwrap();
    let f = d
        .find(Role::TextInput, "Protein name, slug or uid")
        .unwrap();
    d.w().set_field_text(f, &"p".repeat(1025));
    d.click(Role::Button, "Apply").unwrap();
    d.wait(
        Wait::Value(
            Role::Label,
            "settings status".into(),
            "Protein reference is too long".into(),
        ),
        3,
    )
    .unwrap();
    let f = d
        .find(Role::TextInput, "Protein name, slug or uid")
        .unwrap();
    d.w().set_field_text(f, "Sprint 12");
    d.click(Role::Button, "Apply").unwrap();
    assert!(
        d.c.w.store.out.iter().any(
            |r| matches!(r, Request::Subscribe { sub: 4, query, .. } if &**query == "Sprint 12")
        ),
        "the board's query was issued again"
    );
    d.wait(
        Wait::Absent(Role::TextInput, "Protein name, slug or uid".into()),
        3,
    )
    .unwrap();
    match components.settings(&d.c.w, 1) {
        Some(Kind::Kanban(k)) => assert_eq!(
            k,
            KanbanDef {
                sub: 4,
                query: "Sprint 12".into()
            }
        ),
        other => panic!("{other:?}"),
    }
    d.w().release_item(1);
    d.pump();
    d.w().build_item(1);
    d.pump();
    assert_eq!(
        d.c.w
            .store
            .out
            .iter()
            .filter(|r| matches!(r, Request::Subscribe { sub: 4, .. }))
            .count(),
        2,
        "no query issued again by the rebuild"
    );
}

#[test]
fn a_declared_area_places_its_cards_while_shown_as_a_summary() {
    let (mut d, components) = setup();
    components.declare(
        d.w(),
        1,
        "Tasks",
        Kind::ProteinArea(ProteinDef::new("Tasks", "tasks", 7)),
    );
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Summary);
    d.pump();
    assert!(
        d.c.w
            .store
            .out
            .iter()
            .any(|r| matches!(r, Request::Subscribe { sub: 7, .. })),
        "the query opened at declaration"
    );
    assert!(
        !d.c.w.items[&1].is_live(),
        "the Area's own rows were never built"
    );
    snapshot(
        &mut d,
        7,
        (1..=5u64)
            .map(|r| row(r, &format!("Task {r}"), -1, "task", &[]))
            .collect(),
    );
    d.pump();
    assert_eq!(
        d.owned.get(&1).map_or(0, |m| m.len()),
        5,
        "a card per member"
    );
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.pump();
    assert_eq!(
        d.c.w
            .store
            .out
            .iter()
            .filter(|r| matches!(r, Request::Subscribe { sub: 7, .. }))
            .count(),
        1
    );
}
