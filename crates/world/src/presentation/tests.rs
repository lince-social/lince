use super::*;
use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{Coordinate, Decimal, DocOp, grid};
use lince_scene::model::Text;

/// The surface presentation: on Part 1 of the model, 0.75 × 0.5 m, 48 characters a line.
fn surface_at(frame: SlotId) -> (Anchor, Layout) {
    (
        Anchor::Model {
            frame,
            at: [0.0, 0.25, 0.0],
        },
        Layout {
            size: [0.75, 0.5],
            advance: 1.0 / 64.0,
            line: 1.0 / 32.0,
            scale: 1.0,
        },
    )
}

/// The HUD: pinned 24 px in from the view's top right, 320 × 160 logical px at scale 2.
fn hud_place() -> (Anchor, Layout) {
    (
        Anchor::Screen {
            corner: Corner::TopRight,
            offset: [24.0, 24.0],
        },
        Layout {
            size: [320.0, 160.0],
            advance: 8.0,
            line: 20.0,
            scale: 2.0,
        },
    )
}

fn slot_named(doc: &Document, name: &str) -> SlotId {
    doc.placements
        .iter()
        .find(|(_, p)| {
            doc.definitions
                .get(&p.definition)
                .is_some_and(|d| &*d.name == name)
        })
        .map(|(slot, _)| *slot)
        .expect("placed")
}

fn has(lines: &[String], line: &str) -> bool {
    lines.iter().any(|l| l == line)
}

/// Completion check of stage 009, first part: the content is edited through the surface (which
/// owns input, at its own focus) and read on the HUD at the same accepted revision, each in its
/// own layout; one draw product serves both. Closing the HUD keeps the surface's lease; closing
/// the surface leaves no lease, and once its last frame completed nothing is resident. The
/// source is one store whose document and revision no presentation wrote.
#[test]
fn an_edit_on_the_surface_reads_on_the_hud_and_closing_releases_only_what_no_view_leases() {
    let dir = tempfile::tempdir().expect("scratch");
    let path = dir.path().join("board");
    let mut store = ModelStore::create_dir(&path, grid(4, 4)).expect("store");
    let source = store.document().id.pid().0;
    let part1 = slot_named(store.document(), "Part 1");
    let part2 = slot_named(store.document(), "Part 2");
    let part3 = slot_named(store.document(), "Part 3");
    let anchored = store.document().placements[&part1].pose;

    let mut p = Presentations::new(source);
    let (anchor, layout) = surface_at(part1);
    let surface = p.open("Surface", anchor, layout);
    let (anchor, layout) = hud_place();
    let hud = p.open("HUD", anchor, layout);
    let rev0 = store.seen();
    p.frame(rev0, &|| readout(store.document()));

    // One content, one draw product leased by both: the second presentation reused it.
    assert_eq!(p.leases(rev0), 2);
    assert_eq!(p.leases_held(), 2);
    assert_eq!(p.resident(), 1);
    assert_eq!((p.stats().made, p.stats().reused), (1, 1));
    // Input stays with the first; opening the HUD did not take it.
    assert_eq!(p.input(), Some(surface));
    // Each its own focus.
    assert!(p.focus(surface, Some(part2)));
    assert!(p.focus(hud, Some(part3)));
    assert_eq!(p.target(), Some((surface, part2)));
    assert_eq!(p.get(hud).and_then(|h| h.focus), Some(part3));
    // Each its own anchor and layout of the same readout.
    let s = p.get(surface).expect("open");
    assert_eq!((s.layout.columns(), s.layout.rows()), (48, 16));
    assert_eq!(s.anchor, anchor_of(part1));
    let h = p.get(hud).expect("open");
    assert_eq!((h.layout.columns(), h.layout.rows()), (40, 8));
    assert_eq!(h.layout.pixels(), [640.0, 320.0]);
    let (r, lines) = p.shown(surface).expect("the surface reads");
    assert_eq!(r, rev0);
    assert!(has(&lines, "Part 2 at (0.5, 0, 0) m"), "{lines:?}");
    assert_eq!(p.shown(hud), Some((rev0, lines)));

    // Typed on the surface, which owns input: one edit accepted by the store.
    let (_, slot) = p.target().expect("a target");
    assert_eq!(slot, part2);
    let from = store.document().placements[&slot].pose;
    let [_, y, z] = from.coordinates();
    let x = Coordinate::typed(Decimal {
        mantissa: 75,
        scale: 2,
    });
    store
        .accept(&Edit {
            request: Text::from("stage-009-typed-on-the-surface"),
            actor: None,
            ops: vec![DocOp::Move {
                slot,
                from,
                to: from.moved_to([x, y, z]),
            }],
        })
        .expect("accepted");
    let rev1 = store.seen();
    assert_ne!(rev1, rev0);
    p.frame(rev1, &|| readout(store.document()));

    // Read on the HUD: the same accepted revision, the edit in it.
    let (r, lines) = p.shown(hud).expect("the HUD reads");
    assert_eq!(r, rev1);
    assert!(has(&lines, "Part 2 at (0.75, 0, 0) m"), "{lines:?}");
    assert_eq!(p.shown(surface).map(|(r, _)| r), Some(rev1));
    assert_eq!((p.stats().made, p.stats().reused), (2, 2));
    assert_eq!((p.leases(rev1), p.leases(rev0)), (2, 0));
    assert_eq!(p.retiring(), 1, "the old revision waits for its last frame");
    assert_eq!(p.settle(rev1, &|| readout(store.document())), IN_FLIGHT);
    assert_eq!((p.resident(), p.stats().released), (1, 1));
    // The surface's anchor frame and the document's placements are as they were: nothing of a
    // presentation is in the source.
    assert_eq!(store.document().placements[&part1].pose, anchored);
    assert_eq!(store.document().placements.len(), 4);

    // Input moves to the HUD explicitly; its own focus is the target.
    assert!(p.give_input(hud));
    assert_eq!(p.target(), Some((hud, part3)));

    // Close the HUD: the surface keeps its lease, its focus and input comes back to it.
    let source_now = (store.seen(), store.document().clone());
    assert!(p.close(hud));
    assert_eq!(p.input(), Some(surface));
    p.frame(rev1, &|| readout(store.document()));
    assert_eq!((p.leases(rev1), p.leases_held()), (1, 1));
    assert_eq!(p.resident(), 1, "the surface still leases the readout");
    assert_eq!(p.shown(surface).map(|(r, _)| r), Some(rev1));
    assert_eq!(p.get(surface).and_then(|s| s.focus), Some(part2));
    assert!(p.shown(hud).is_none());

    // Close the surface: no lease; released after its last frame completed.
    assert!(p.close(surface));
    assert_eq!(p.input(), None);
    assert_eq!((p.leases(rev1), p.leases_held()), (0, 0));
    assert_eq!(p.retiring(), 1, "left to its last frame");
    p.frame(rev1, &|| readout(store.document()));
    p.settle(rev1, &|| readout(store.document()));
    assert_eq!((p.resident(), p.resident_bytes(), p.retiring()), (0, 0, 0));
    assert_eq!(p.stats().released, 2);
    assert!(!p.close(surface));

    // The source is untouched, also as the store reopens it.
    assert_eq!((store.seen(), store.document().clone()), source_now);
    drop(store);
    let (store, _) = ModelStore::open_dir(&path).expect("reopened");
    assert_eq!(store.document(), &source_now.1);
}

fn anchor_of(frame: SlotId) -> Anchor {
    surface_at(frame).0
}

#[test]
fn each_layout_wraps_the_same_readout_its_own_way() {
    let lines = vec!["Part 2 at (0.75, 0, 0) m".to_string()];
    let narrow = Layout {
        size: [80.0, 40.0],
        advance: 8.0,
        line: 20.0,
        scale: 1.0,
    };
    assert_eq!((narrow.columns(), narrow.rows()), (10, 2));
    assert_eq!(narrow.lay_out(&lines), vec!["Part 2 at", "(0.75, 0,"]);
    let wide = Layout {
        size: [400.0, 40.0],
        ..narrow
    };
    assert_eq!(wide.lay_out(&lines), lines);
    let tiny = Layout {
        size: [32.0, 100.0],
        ..narrow
    };
    assert_eq!(
        tiny.lay_out(&["abcdefghij".to_string()]),
        vec!["abcd", "efgh", "ij"]
    );
    let broken = Layout {
        advance: 0.0,
        line: f64::NAN,
        ..narrow
    };
    assert_eq!((broken.columns(), broken.rows()), (1, 1));
    assert_eq!(grouped(10_000), "10,000");
    assert_eq!(grouped(720), "720");
    assert_eq!(grouped(1_244_288), "1,244,288");
}

/// Completion check of stage 009, second part: a scene of 10,000 occurrences is one instance
/// table, its object rows and the instance list allocated once. A second view, then eight, each
/// cull into their own list and allocate nothing; the rows are uploaded once. Render copies per
/// view would have grown by a row per occurrence for each.
#[test]
fn a_second_view_of_ten_thousand_occurrences_allocates_no_instance_memory() {
    let mut scene = SharedScene::of(&grid(10_000, 1));
    assert_eq!(scene.occurrences(), 10_000);
    let made = (scene.memory.bytes(), scene.memory.allocations);
    assert_eq!(made.1, 2, "the object rows and the instance list");
    assert!(scene.memory.of(Held::ObjectRows) >= 10_000 * size_of::<ObjectGpu>() as u64);
    assert_eq!(
        scene.memory.of(Held::InstanceList),
        u64::from(INSTANCE_LIST_CAPACITY) * 4
    );
    let uploaded = scene.memory.row_bytes_uploaded;
    assert!(uploaded >= 10_000 * size_of::<ObjectGpu>() as u64);

    let first = scene.open_view(scene.camera(DVec3::new(0.0, -1.0, 0.8)));
    let one = scene.frame();
    assert_eq!(one.len(), 1);
    assert!(one[0].drawn > 0 && one[0].dropped == 0, "{one:?}");
    assert_eq!((scene.memory.bytes(), scene.memory.allocations), made);

    let second = scene.open_view(scene.camera(DVec3::new(0.15, 0.1, 0.08)));
    let two = scene.frame();
    assert_eq!(two.len(), 2);
    assert_eq!(two[0], one[0], "the first view draws as it did");
    assert!(two[1].drawn > 0 && two[1].dropped == 0, "{two:?}");
    assert_ne!(
        scene.list(first),
        scene.list(second),
        "each view keeps its own visibility"
    );
    assert_eq!(
        (scene.memory.bytes(), scene.memory.allocations),
        made,
        "the second view allocated no instance memory"
    );
    assert_eq!(
        scene.memory.row_bytes_uploaded, uploaded,
        "rows uploaded once"
    );
    assert_eq!(
        scene.memory.view_bytes_written,
        3 * size_of::<WorldViewGpu>() as u64
    );
    assert_eq!(
        scene.memory.list_bytes_written,
        u64::from(one[0].list + two[0].list + two[1].list) * 4
    );
    assert_eq!(scene.copies_bytes(2) - scene.copies_bytes(1), 720_000);

    for k in 0..6u32 {
        let a = f64::from(k) * 0.9;
        let camera = scene.camera(DVec3::new(a.cos(), a.sin(), 0.5 + 0.1 * f64::from(k)));
        scene.open_view(camera);
    }
    let eight = scene.frame();
    assert_eq!(eight.len(), 8);
    assert!(
        eight
            .iter()
            .all(|v| v.dropped == 0 && v.drawn == v.list && v.list <= INSTANCE_LIST_CAPACITY),
        "{eight:?}"
    );
    assert_eq!((scene.memory.bytes(), scene.memory.allocations), made);

    // Closing a view frees its own state only; the shared buffers stay with the scene.
    for k in 0..8 {
        assert!(scene.close_view(k));
    }
    assert!(!scene.close_view(0));
    assert_eq!(scene.open_views(), 0);
    assert!(scene.frame().is_empty());
    assert_eq!((scene.memory.bytes(), scene.memory.allocations), made);
}
