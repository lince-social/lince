//! The built-in tools through the stage double and the test protocol.

use lince_components::card::{CardDef, Fit, Property};
use lince_components::kanban::KanbanDef;
use lince_components::protein::{ProteinDef, View};
use lince_components::todo::TodoDef;
use lince_components::{Kind, Tools};
use lince_content::bus::{Body, Delta, Envelope, FieldCatalogue, ListOp, Patch, Request, Row, Snapshot, Value};
use lince_content::harness::{headless_content, StageDouble, Wait};
use lince_content::rows::Role;
use lince_content::text::face_from_bytes;
use lince_content::text::keys::keysym;
use lince_content::vocab::Lod;
use smallvec::smallvec;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"));

/// The Program's interim field numbering (`crates/next/src/fields.rs`).
pub fn catalogue() -> FieldCatalogue {
    FieldCatalogue::new(&[("head", 1), ("body", 2), ("quantity", 3), ("kind", 4), ("slug", 5), ("concept", 6), ("unit", 7), ("place", 8), ("organ", 9), ("start_date", 10), ("due_date", 11), ("assertions", 15), ("links", 16), ("extension", 17)])
}

fn setup() -> (StageDouble, Tools) {
    let mut db = lince_content::text::FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    let mut d = StageDouble::new(c, block, [1920.0, 1080.0]);
    d.w().schema = catalogue();
    let t = Tools::install(d.w());
    (d, t)
}

fn row(r: u64, head: &str, qty: i64, kind: &str, links: &[u64]) -> Row {
    Row { key: r, record: r, rev: 1, values: smallvec![(1, Value::Text(head.into())), (3, Value::Int(qty)), (4, Value::Text(kind.into())), (16, Value::Ids(Arc::from(links.to_vec())))] }
}

fn snapshot(d: &mut StageDouble, sub: u32, rows: Vec<Row>) {
    let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
    d.c.bus.push_back(Envelope { stamp: 1, body: Body::Snapshot(Box::new(Snapshot { sub, rev: 1, total: keys.len() as u32, keys: Arc::from(keys.clone()), window: 0..keys.len() as u32, rows: Arc::from(rows) })) });
}

#[test]
fn a_template_card_from_a_field_list() {
    let (mut d, _t) = setup();
    let def = CardDef { width: 320.0, properties: vec![Property::text("head").square(), Property::text("quantity").edit(), Property::text("unit").local("kg"), Property::text("body").fit(Fit::Clip), Property::text("kind").fit(Fit::GrowDown)], delete: true };
    let tpl = lince_components::card::compile(d.w(), &def, None);
    d.w().store_patch(&Patch { record: 7, rev: 1, field: 1, value: Value::Text("Buy milk".into()) });
    d.w().store_patch(&Patch { record: 7, rev: 1, field: 3, value: Value::Int(-1) });
    d.w().add_item(1, "Card", std::rc::Rc::new(move |w: &mut lince_content::world::World, _, root| {
        w.instantiate(tpl, root, 7);
    }));
    d.place(1, [0.0, 0.0], [320.0, 300.0], Lod::Live);
    d.pump();
    d.attach();
    // The local value fills the field the Record does not have; it is the item's, not the Record's.
    let unit = d.find(Role::Label, "unit").expect("the unit property");
    assert_eq!(d.c.w.text_of(unit).as_deref(), Some("kg"));
    assert_eq!(d.c.w.store.peek(7, 7), Value::None);
    // The editable property is a field on the Record's cell.
    d.wait(Wait::Value(Role::TextInput, "quantity".into(), "\u{2212}1".into()), 3).unwrap();
    assert!(d.glyph_count(1) > 10);
    assert!(d.find(Role::Label, "Delete this Record").is_none(), "no delete action given: no button");
}

#[test]
fn the_record_card_keeps_its_accordion_per_record() {
    let (mut d, tools) = setup();
    for (r, title) in [(1u64, "Buy milk"), (2, "Call the plumber")] {
        d.w().store_patch(&Patch { record: r, rev: 1, field: 1, value: Value::Text(title.into()) });
        d.w().store_patch(&Patch { record: r, rev: 1, field: 3, value: Value::Int(-1) });
        d.w().add_item(r as u32, title, tools.builder(Kind::RecordCard));
        d.w().items.get_mut(&(r as u32)).unwrap().record = Some(r);
        d.place(r as u32, [r as f32 * 400.0, 0.0], [380.0, 400.0], Lod::Live);
    }
    d.pump();
    d.attach();
    // Filled: quantity is in the filled section; due_date is unfilled.
    assert!(d.find(Role::Label, "quantity").is_some());
    assert!(d.find(Role::Label, "Planning").is_none(), "the accordion starts closed");
    d.click(Role::Button, "Show or hide properties").unwrap();
    assert!(d.find(Role::Label, "Planning").is_some(), "open: the four groups");
    let saved = tools.views.snapshot(&d.c.w);
    assert_eq!(saved.len(), 1, "only the card that was opened has state to save: {saved:?}");
    // Released and rebuilt: the state survives, kept apart from the rows.
    let opened = saved[0].0 as u32;
    d.w().release_item(opened);
    d.pump();
    d.w().build_item(opened);
    d.pump();
    d.attach();
    assert!(d.find(Role::Label, "Planning").is_some(), "rebuilt open");
}

#[test]
fn a_protein_area_places_every_result_and_builds_only_readable_cards() {
    let (mut d, tools) = setup();
    let mut def = ProteinDef::new("Tasks", "tasks", 7);
    def.columns = 8;
    def.arrows = true;
    d.w().add_item(1, "Tasks", tools.builder(Kind::ProteinArea(def)));
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.zoom = 0.45;
    // The Area is built and subscribes; the backend answers with a snapshot.
    d.pump();
    let rows: Vec<Row> = (1..=1000u64)
        .map(|r| {
            let links: Vec<u64> = if r > 1 { vec![r - 1] } else { Vec::new() };
            row(r, &format!("Task {r}"), -1, if r % 2 == 0 { "task" } else { "plain" }, &links)
        })
        .collect();
    snapshot(&mut d, 7, rows);
    d.pump();
    // The Area's interior is canvas: no region there; its band and title take input.
    let it = d.items[&1].clone();
    assert!(d.hit([it.pos[0] + it.size[0] * 0.5, it.pos[1] + it.size[1] - 20.0]).is_none() || it.size[1] < 40.0, "nothing to hit inside the Area");
    assert!(d.hit([it.pos[0] + 3.0, it.pos[1] + 3.0]).is_some(), "its outline band takes input");
    // A card's body is one region: a press anywhere on it hits the card.
    let card = d.c.w.items.values().find(|i| i.owner == Some(1) && i.is_live()).map(|i| i.id);
    if let Some(card) = card {
        let c = d.items[&card].clone();
        assert!(d.hit([c.pos[0] + c.size[0] - 6.0, c.pos[1] + c.size[1] - 6.0]).is_some(), "a press on the card's body hits the card");
    }
    // No pages: 1,000 placements.
    assert_eq!(d.owned.get(&1).map_or(0, |m| m.len()), 1000);
    let live = d.c.w.items.values().filter(|i| i.owner == Some(1) && i.is_live()).count();
    assert!(live > 0 && live <= 250, "only the cards large enough to read are built: {live}");
    // Arrows between linked members, by item.
    assert_eq!(d.edges_of(1), Some(999), "999 links among members, drawn by the Stage as edges");
    // A membership change costs its operations: one removed, one inserted, one moved.
    let before = d.owned[&1].len();
    d.c.bus.push_back(Envelope { stamp: 2, body: Body::Delta(Box::new(Delta { sub: 7, base: 1, rev: 2, total: 1000, list: smallvec![ListOp::Remove { at: 0 }, ListOp::Insert { at: 5, key: 5000, row: Some(Box::new(row(5000, "New task", -1, "task", &[]))) }, ListOp::Move { from: 10, to: 2 }], patches: smallvec![] })) });
    d.pump();
    assert_eq!(d.owned[&1].len(), before, "one out, one in");
    assert!(d.owned[&1].contains_key(&5000) && !d.owned[&1].contains_key(&1));
}

#[test]
fn grouping_and_the_match_only_filter() {
    let (mut d, tools) = setup();
    let mut def = ProteinDef::new("By kind", "tasks", 8);
    def.group_x = Some("kind".into());
    d.w().add_item(1, "By kind", tools.builder(Kind::ProteinArea(def)));
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.pump();
    snapshot(&mut d, 8, vec![row(1, "a", -1, "task", &[]), row(2, "b", -1, "plain", &[]), row(3, "c", -1, "task", &[])]);
    d.pump();
    match d.arrangement.get(&1) {
        Some(lince_content::place::Arrangement::Groups { x, .. }) => assert_eq!(x.iter().map(|s| &**s).collect::<Vec<_>>(), vec!["plain", "task"], "alphabetical"),
        other => panic!("{other:?}"),
    }
    // The backend arranges: its groups replace the client's.
    d.c.bus.push_back(Envelope { stamp: 5, body: Body::Groups { sub: 8, groups: Arc::new(lince_content::bus::Groups { x: vec!["Idea".into(), "Task".into(), "Note".into()], y: Vec::new(), cells: Arc::from(vec![(1, [1, u32::MAX]), (2, [0, u32::MAX]), (3, [1, u32::MAX])]) }) } });
    d.pump();
    match d.arrangement.get(&1) {
        Some(lince_content::place::Arrangement::Groups { x, .. }) => assert_eq!(x.len(), 3, "the backend's three groups, in its order"),
        other => panic!("{other:?}"),
    }
    let mut mo = ProteinDef::new("Match", "filter", 9);
    mo.view = View::MatchOnly;
    d.w().add_item(2, "Match", tools.builder(Kind::ProteinArea(mo)));
    d.place(2, [0.0, 400.0], [300.0, 60.0], Lod::Live);
    d.w().areas(2, vec![lince_content::place::AreaDef { key: 0, rect: [0.0, 0.0, 300.0, 60.0], sort: None, attract: false }]);
    d.pump();
    snapshot(&mut d, 9, vec![row(2, "b", -1, "plain", &[])]);
    d.pump();
    assert!(d.owned.get(&2).is_none_or(|m| m.is_empty()), "a match-only filter places nothing");
    assert_eq!(d.rules_sent().last().copied().flatten(), Some(1), "its one match went to Dynamics as the Area's filter");
}

#[test]
fn the_todo_completes_at_once_and_undoes() {
    let (mut d, tools) = setup();
    d.w().add_item(1, "Todo", tools.builder(Kind::Todo(TodoDef { sub: 3, ..Default::default() })));
    d.place(1, [0.0, 0.0], [420.0, 500.0], Lod::Live);
    d.pump();
    d.attach();
    d.wait(Wait::Visible(Role::Label, "Todo focus".into()), 3).unwrap();
    snapshot(&mut d, 3, (1..=60u64).map(|r| row(r, &format!("Task {r}"), -1, "plain", &[])).collect());
    d.pump();
    d.wait(Wait::Visible(Role::Button, "Task 1".into()), 5).unwrap();
    // The list takes the keyboard; j moves the selection; Space completes, not its repeat.
    d.click(Role::Button, "Task 1").unwrap();
    let list = d.find(Role::List, "tasks").unwrap();
    d.w().set_focus(Some(list));
    d.press(0x6a);
    d.press(keysym::SPACE);
    assert_eq!(d.c.w.store.peek(2, 3), Value::Int(0), "Task 2 completed: quantity is exactly 0");
    d.pump();
    assert!(d.find(Role::Button, "Task 2").is_none(), "the row left the list at once");
    d.click(Role::Button, "Undo completion").unwrap();
    assert_eq!(d.c.w.store.peek(2, 3), Value::Int(-1), "undo restored the earlier quantity");
    // A new task: trimmed, 1–4,096 characters, a plain Record with quantity −1.
    d.click(Role::TextInput, "New task").unwrap();
    d.text("  write the report  ");
    d.click(Role::Button, "Add task").unwrap();
    assert!(d.c.w.store.out.iter().any(|r| matches!(r, Request::Create { values, .. } if values.contains(&(1, Value::Text("write the report".into()))) && values.contains(&(3, Value::Int(-1))))));
}

#[test]
fn the_kanban_names_its_columns_sends_their_rules_and_counts() {
    let (mut d, tools) = setup();
    d.w().add_item(1, "Board", tools.builder(Kind::Kanban(KanbanDef { sub: 4, query: "tasks".into() })));
    d.place(1, [0.0, 0.0], [1900.0, 700.0], Lod::Live);
    d.pump();
    d.attach();
    snapshot(&mut d, 4, vec![row(1, "a", -1, "task", &[]), row(2, "b", -1, "task", &[]), row(3, "c", -4, "task", &[])]);
    d.pump();
    let rules = d.rules_sent().len();
    assert!(rules >= 7, "the seven columns' rules went to Dynamics: {rules}");
    d.wait(Wait::Value(Role::Label, "Todo count".into(), "2".into()), 3).unwrap();
    d.wait(Wait::Value(Role::Label, "Review count".into(), "1".into()), 3).unwrap();
    // A drop from Todo into Review: Dynamics' write is one edit; both counts follow in its turn.
    d.w().mutate(1, 3, Value::Int(-4));
    d.pump();
    d.wait(Wait::Value(Role::Label, "Todo count".into(), "1".into()), 3).unwrap();
    d.wait(Wait::Value(Role::Label, "Review count".into(), "2".into()), 3).unwrap();
}
