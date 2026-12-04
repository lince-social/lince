//! Round 2 measurements (no GPU, Content's time only; the stage double's work is excluded):
//!
//! 1. Building the 1,000-card relation view: a 1,000-row snapshot taken in, 1,000 placements
//!    spawned (no pages), the links among members published as edges, and the cards large enough
//!    to read built (view scale 0.45, C3).
//! 2. A typed edit reaching every card that shows the same field: a field bound to a Record's
//!    title while 1, 10 or 100 cards show the same title; Content's time per key.
//!
//! `cargo run -p lince-components --profile fast --features measure --example measure`

use lince_components::card::{CardDef, Property};
use lince_components::protein::{ProteinDef, View};
use lince_components::{Components, Kind};
use lince_content::bus::{Body, Envelope, FieldCatalogue, Patch, Row, Snapshot, Value};
use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::{NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::vocab::Lod;
use lince_content::world::{FieldBinding, World};
use smallvec::smallvec;
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn setup() -> (StageDouble, Components) {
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
        ("links", 16),
    ]);
    let t = Components::install(d.w());
    (d, t)
}

fn relation_view() -> (f64, usize, usize, usize) {
    let (mut d, components) = setup();
    let mut def = ProteinDef::new("Relations", "graph", 7);
    def.view = View::Relation;
    def.columns = 8;
    def.card = CardDef {
        width: 320.0,
        properties: vec![
            Property::text("head"),
            Property::text("quantity"),
            Property::text("kind"),
        ],
        delete: false,
    };
    d.w()
        .add_item(1, "Relations", components.builder(Kind::ProteinArea(def)));
    d.place(1, [0.0, 0.0], [600.0, 60.0], Lod::Live);
    d.zoom = 0.45;
    d.pump();
    let rows: Vec<Row> = (1..=1000u64)
        .map(|r| {
            let links: Vec<u64> = [r * 7 % 1000 + 1, r * 13 % 1000 + 1]
                .into_iter()
                .filter(|x| *x != r)
                .collect();
            Row {
                key: r,
                record: r,
                rev: 1,
                values: smallvec![
                    (1, Value::Text(format!("Node {r}").into())),
                    (3, Value::Int(-(r as i64 % 5))),
                    (4, Value::Text("task".into())),
                    (16, Value::Ids(Arc::from(links)))
                ],
            }
        })
        .collect();
    let keys: Vec<u64> = (1..=1000).collect();
    d.c.bus.push_back(Envelope {
        stamp: 1,
        body: Body::Snapshot(Box::new(Snapshot {
            sub: 7,
            rev: 1,
            total: 1000,
            keys: Arc::from(keys),
            window: 0..1000,
            rows: Arc::from(rows),
        })),
    });
    let c0 = d.content_ns;
    d.pump();
    let ms = (d.content_ns - c0) as f64 / 1e6;
    let placed = d.owned.get(&1).map_or(0, |m| m.len());
    let live =
        d.c.w
            .items
            .values()
            .filter(|i| i.owner == Some(1) && i.is_live())
            .count();
    (ms, placed, live, d.edges_of(1).unwrap_or(0))
}

fn typed_edit(views: usize, keys: usize) -> Vec<f64> {
    let (mut d, _components) = setup();
    let def = CardDef {
        width: 320.0,
        properties: vec![Property::text("head"), Property::text("quantity")],
        delete: false,
    };
    let tpl = lince_components::card::compile(d.w(), &def, None);
    d.w().store_patch(&Patch {
        record: 1,
        rev: 1,
        field: 1,
        value: Value::Text("Shared title".into()),
    });
    for k in 0..views as u32 {
        d.w().add_item(
            10 + k,
            "Card",
            Rc::new(move |w: &mut World, _, root| {
                w.instantiate(tpl, root, 1);
            }),
        );
        d.place(
            10 + k,
            [(k % 10) as f32 * 330.0, 200.0 + (k / 10) as f32 * 110.0],
            [320.0, 100.0],
            Lod::Live,
        );
    }
    d.w().add_item(
        1,
        "Form",
        Rc::new(|w: &mut World, _, root| {
            let f = w.field(
                root,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0),
                Visual {
                    fill: rgba(255, 255, 255, 255),
                    ..Visual::NONE
                },
                lince_components::card::text(14.0, lince_components::card::INK),
                FieldBinding::Cell {
                    record: 1,
                    field: 1,
                },
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some("Title".into()),
                    ..Default::default()
                },
            );
            let _ = NodeKind::Box;
        }),
    );
    d.place(1, [0.0, 0.0], [600.0, 40.0], Lod::Live);
    d.pump();
    d.attach();
    d.click(Role::TextInput, "Title")
        .expect("the field takes a click");
    let mut out = Vec::new();
    for k in 0..keys {
        let ch = (b'a' + (k % 26) as u8) as char;
        d.type_keys(&ch.to_string());
        let c0 = d.content_ns;
        d.pump();
        out.push((d.content_ns - c0) as f64 / 1e3);
        if k % 20 == 19 {
            d.press(0xff08);
            for _ in 0..19 {
                d.press(0xff08);
            }
        }
    }
    out
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let mut rel = Vec::new();
    for run in 0..3 {
        let (ms, placed, live, edges) = relation_view();
        println!(
            "run {run}: 1,000-card relation view: {ms:.2} ms of Content time; {placed} placements, {live} cards built (readable at scale 0.45), {edges} edges"
        );
        rel.push(ms);
    }
    let spread = |v: &[f64]| {
        v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
    };
    println!(
        "relation view: median {:.2} ms, spread {:.2} ms",
        median(&mut rel.clone()),
        spread(&rel)
    );
    for views in [1usize, 10, 100] {
        let mut meds = Vec::new();
        for _ in 0..3 {
            let mut k = typed_edit(views, 100);
            meds.push(median(&mut k));
        }
        println!(
            "typed edit reaching {views} cards (+ the field): median {:.1} µs per key, spread {:.1} µs",
            median(&mut meds.clone()),
            spread(&meds)
        );
    }
}
