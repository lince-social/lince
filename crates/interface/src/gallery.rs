//! The store's gallery: what the edit panel's store rows show in their miniatures, as the old
//! store showed a scaled live copy of each component (`sand_store::preview` at `51684cbe`).
//!
//! The first time the store shows (`Op::OpenGallery`), the Program places one copy of each kind
//! the store offers, in its default size and starting settings, in a new Stage workspace that no
//! canvas shows and nothing saves (no persistent ids, no scene operations, not in the user's
//! order of workspaces). Each copy is declared like the store's own placement, but inert
//! (`World::set_inert`): left out of the accessibility tree, never focused, its component told so that
//! it starts nothing, and nothing saved of it. The copies lie far apart, so a miniature's view
//! never reaches a neighbour. The store's rows ask the Stage for a live preview of their kind's
//! part of it (`World::preview_part`), which builds what it shows: only the rows in view have a
//! preview (the Stage shows at most eight on an output and takes off those scrolled away), so
//! only their copies are built, and Content releases a copy 2 s after its row leaves. The
//! copies are ordinary items: they follow the theme, and nothing is drawn while nothing changes.
//!
//! The Kanban and the Relation Castle, which the store places as Areas of influence (a Kanban's
//! columns, a Relation's circle) that would act on the gallery's workspace, have a still picture
//! of their look there instead ([`look`]): no Area, no query, no force — the Kanban's seven
//! headers over its purple columns, the Relation's circle. Each at the size the store places it
//! (the owner's choice of 2 December 2026: the old Relation miniature was a 320 × 120 card for a 1,200 × 1,200
//! circle).

use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::Content;
use lince_stage::host::Host;
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::Stage;
use lince_workspace::model::Gallery;

use crate::adding::{self, NewItem};
use crate::store::{self, Entry, Placing};

/// What runs on Content's thread once the gallery is placed: its Stage workspace and its items,
/// in the order asked (`None` where the Stage made none).
pub type Done = Box<dyn FnOnce(&mut World, u8, Vec<Option<ItemId>>) + Send>;

/// Between two copies' centres, world units: a miniature's view of its copy (fitted to the copy,
/// widened to the box's proportions, then the Stage's visible set reaching 25 % further) stays
/// clear of every neighbour for any copy up to 6,000 units a side.
pub const CELL: f64 = 16_000.0;
/// Copies to a row of the gallery.
pub const COLUMNS: usize = 8;

/// Marks that the gallery was asked for (once a run).
struct Asked;

/// Whether the store's kind `e` is shown in the gallery as a still picture of its look ([`look`]).
fn pictured(e: &Entry) -> bool {
    e.kind == "kanban" || e.kind == crate::records::RELATION
}

/// The copy of kind `e` at gallery place `k`: the store's own placement of it, centred there (a
/// pictured kind too: the miniature shows what the store places, at its real size).
fn copy(e: &Entry, k: usize) -> NewItem {
    let at = [(k % COLUMNS) as f64 * CELL, (k / COLUMNS) as f64 * CELL];
    let size = if e.kind == crate::records::RELATION {
        crate::records::RELATION_SIZE
    } else {
        e.size
    };
    NewItem {
        placement: adding::new_placement(
            Content::Native {
                kind: lince_scene::Text::from(e.kind),
            },
            at,
            size,
            e.name,
        ),
        area: None,
        settings: store::starting_settings(e.kind),
    }
}

/// The still picture of a pictured kind: the Kanban's seven columns, each its header (the
/// Surface, as the old header Sands) over its column (the old Area's default colour); the
/// Relation Castle's circle Area as it is placed, in the Area's default colour and edge, its
/// caption on a plate at the top.
fn look(kind: &str) -> lince_content::world::Builder {
    use lince_content::rows::NodeKind;
    use lince_content::style::{LayoutStyle, Sizing, Visual};
    use lince_controls::look;
    if kind == "kanban" {
        return Rc::new(|w: &mut World, _, root| {
            let row = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::row().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)),
                Visual::NONE,
            );
            let [width, height] = crate::canvas_host::kanban::COLUMN;
            for _ in 0..7 {
                let column = w.node(
                    row,
                    NodeKind::Box,
                    LayoutStyle::column().fixed(width, height + crate::canvas_host::kanban::HEADER),
                    Visual::NONE,
                );
                w.node(
                    column,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fixed(crate::canvas_host::kanban::HEADER)),
                    look::castle_visual(),
                );
                w.node(
                    column,
                    NodeKind::Box,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .h(Sizing::Fill(1.0)),
                    Visual {
                        fill: lince_components::protein::AREA_FILL,
                        ..Visual::NONE
                    },
                );
            }
        });
    }
    Rc::new(|w: &mut World, _, root| {
        use lince_components::protein::{AREA_EDGE, AREA_FILL};
        let half = crate::records::RELATION_SIZE[0] * 0.5;
        let circle = w.node(
            root,
            NodeKind::Box,
            look::column_layout()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(half * 0.3),
            Visual {
                fill: AREA_FILL,
                border: 1.0,
                border_colour: AREA_EDGE,
                radius: half,
                shadow: None,
            },
        );
        look::label(w, circle, 22.0, look::INK, "Relation Castle · No force");
    })
}

/// The world rectangle (x, y, w, h) item `n` covers in the gallery.
fn part(n: &NewItem) -> [f32; 4] {
    let at = n.placement.pos.to_units();
    let [w, h] = n.placement.natural;
    [
        (at[0] - f64::from(w) * 0.5) as f32,
        (at[1] - f64::from(h) * 0.5) as f32,
        w,
        h,
    ]
}

/// `Op::OpenGallery`: the gallery is placed on the Stage thread, once a run; then each copy is
/// declared inert and the store's model learns of it ([`lince_workspace::model::Model::gallery`]).
pub fn open(w: &mut World) {
    if w.ext::<Asked>().is_some() {
        return;
    }
    let Some(p) = w.ext::<Placing>() else { return };
    let Some(adder) = p.adder.clone() else { return };
    w.set_ext(Rc::new(Asked));
    let kinds: Vec<(Arc<str>, NewItem)> = store::KINDS
        .iter()
        .enumerate()
        .map(|(k, e)| (Arc::from(e.kind), copy(e, k)))
        .collect();
    let items: Vec<NewItem> = kinds.iter().map(|(_, n)| n.clone()).collect();
    adder.gallery(
        items,
        w.poster(),
        Box::new(move |w: &mut World, ws: u8, ids: Vec<Option<ItemId>>| {
            let mut parts = Vec::with_capacity(kinds.len());
            for ((kind, n), id) in kinds.iter().zip(ids) {
                let Some(item) = id else { continue };
                w.set_inert(item);
                if store::KINDS
                    .iter()
                    .any(|e| *e.kind == **kind && pictured(e))
                {
                    w.add_item(item, &n.placement.summary.title.to_string(), look(kind));
                } else {
                    store::declare_in(w, item, n, Some(ws));
                }
                parts.push((kind.clone(), part(n)));
            }
            let Some(p) = w.ext::<Placing>() else { return };
            let m = p.workspace.model();
            w.set(
                m.gallery,
                Some(Gallery {
                    workspace: ws,
                    parts,
                }),
            );
        }),
    );
}

/// On the Stage thread: a new workspace, never saved and in no canvas's order, with `items` at
/// their places (flat, authored, no persistent id). Its index and the items, in order.
pub fn place<H: Host>(stage: &mut Stage<H>, items: &[NewItem]) -> (u8, Vec<Option<ItemId>>) {
    let ws = stage.add_workspace();
    let ids = items
        .iter()
        .map(|n| {
            let p = &n.placement;
            let at = p.pos.to_units();
            stage.add_item(
                ws,
                Pose::flat(at[0], at[1]),
                [p.natural[0] / 2.0, p.natural[1] / 2.0, 0.0],
                crate::window::literal_colour(p.summary.colour),
                Authority::Authored,
            )
        })
        .collect();
    (ws, ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_lie_apart_on_their_own_places_and_the_boards_areas_are_pictured() {
        let kinds: Vec<&Entry> = store::KINDS.iter().collect();
        assert_eq!(
            kinds.iter().filter(|e| pictured(e)).count(),
            2,
            "the Kanban and the Relation Castle"
        );
        let parts: Vec<[f32; 4]> = kinds
            .iter()
            .enumerate()
            .map(|(k, e)| part(&copy(e, k)))
            .collect();
        for (k, (a, e)) in parts.iter().zip(&kinds).enumerate() {
            assert_eq!(
                [a[2], a[3]],
                if e.kind == crate::records::RELATION {
                    crate::records::RELATION_SIZE
                } else {
                    e.size
                }
            );
            assert_eq!(
                [f64::from(a[0] + a[2] * 0.5), f64::from(a[1] + a[3] * 0.5)],
                [(k % COLUMNS) as f64 * CELL, (k / COLUMNS) as f64 * CELL]
            );
            assert!(a[2].max(a[3]) <= 6_000.0, "{}", e.name);
        }
    }
}
