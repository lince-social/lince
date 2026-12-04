//! An element closed and its id declared again (the item action bar's recycled id), through the
//! stage double.

use lince_content::harness::{StageDouble, headless_content};
use lince_content::rows::NodeKind;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual, rgba};
use lince_content::text::face_from_bytes;
use lince_content::world::World;
use lince_wire::{FontDb, Lod, UiEvent};
use std::rc::Rc;
use std::sync::Arc;

const LATO: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
));

fn double() -> StageDouble {
    let mut db = FontDb::default();
    db.push(face_from_bytes(Arc::new(LATO.to_vec()), 0).unwrap());
    let (c, block) = headless_content(Arc::new(db)).unwrap();
    StageDouble::new(c, block, [1280.0, 800.0])
}

fn ink(size: f32) -> TextStyle {
    TextStyle {
        face: 0,
        size,
        line_height: 1.3,
        colour: rgba(20, 22, 28, 255),
    }
}

fn panel() -> Visual {
    Visual {
        fill: rgba(250, 250, 252, 255),
        ..Visual::NONE
    }
}

/// An element closed as a popup closes (`World::remove_item` with no Stage removal: the Stage
/// keeps its placement) and its id declared again: the Stage holds the new element's chunks and
/// inner nodes only, and every range and slot of the closed one comes back. Before, Content forgot
/// the closed element's chunks without removing them, so the item action bar opened again after a
/// theme change drew its old chunks over the new ones, with styles and icon pictures that had gone
/// since (29 November).
#[test]
fn an_element_declared_again_after_it_closed_draws_only_its_new_chunks() {
    use lince_content::world::{Builder, DeclareAt};
    use lince_wire::dynamics::Pose;
    let fields = |n: usize| -> Builder {
        Rc::new(move |w: &mut World, _, root| {
            let col = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad(4.0),
                panel(),
            );
            for _ in 0..n {
                w.field(
                    col,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    panel(),
                    ink(14.0),
                    lince_content::world::FieldBinding::Local,
                    false,
                );
            }
        })
    };
    let at = DeclareAt {
        workspace: 0,
        pose: Pose::flat(0.0, 0.0),
        size: [300.0, 200.0],
        layer: 0,
    };
    let mut d = double();
    let free0 = d.c.w.enc.alloc.free_prims();
    d.w().declare(1, "Bar", fields(3), at);
    d.place(1, [0.0, 0.0], [300.0, 200.0], Lod::Live);
    d.pump();
    let first = d.items[&1].chunks.len();
    assert!(first >= 4, "the root and each field are chunks: {first}");
    assert!(!d.items[&1].nodes.is_empty());
    let summary_nodes = d.c.w.items[&1]
        .summary_slots
        .map_or(vec![], |(id, label, _)| vec![id, label]);
    d.w().dismiss(1);
    d.w().remove_item(1);
    d.pump();
    d.pump();
    assert!(
        d.items[&1].chunks.is_empty(),
        "the Stage holds none of the closed element's chunks"
    );
    assert!(
        d.items[&1].nodes.keys().all(|s| summary_nodes.contains(s)),
        "nor its Live inner nodes"
    );
    let summary = d.items[&1].summary.map_or(0, |r| {
        lince_content::encode::RangeAlloc::held(r.count) as u64
    });
    assert_eq!(
        d.c.w.enc.alloc.free_prims(),
        free0 - summary,
        "every Live range came back"
    );
    d.w().declare(1, "Bar", fields(1), at);
    d.send(UiEvent::Configure {
        item: 1,
        size_serial: 1,
        size: [300.0, 200.0],
        px_per_logical: 1.0,
    });
    d.send(UiEvent::Demand {
        item: 1,
        level: Lod::Live,
        scale: 1.0,
        moving: false,
    });
    d.pump();
    assert!(d.c.w.items[&1].is_live());
    assert_eq!(
        d.items[&1].chunks.len(),
        d.c.w.items[&1].chunks.len(),
        "the Stage draws what Content encoded, nothing more"
    );
    assert!(d.items[&1].chunks.len() < first);
}
