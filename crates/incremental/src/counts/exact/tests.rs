use std::f64::consts::PI;

use lince_scene::doc::DocOp;

use super::*;
use crate::counts::{
    Count, ExactSolid, Missing, Pick, Provenance, Quantity, Query, Recipe, Repair, Takeoff,
    closed_cube, history_digest,
};

/// An independent kernel for the fixture's two kinds of history, its faces added up by hand: a
/// block, and a block with a row of through holes. It refuses anything else, and holes that
/// leave the plate.
fn reference(shape: &Shape) -> Result<ExactSolid, String> {
    let (size, holes) = match shape.features.as_slice() {
        [Feature::Block { size }] => (*size, None),
        [
            Feature::Block { size },
            Feature::Pattern {
                count,
                pitch,
                diameter,
            },
        ] => (*size, Some((*count, *pitch, *diameter))),
        _ => return Err("the reference kernel measures blocks and rows of holes".into()),
    };
    let [l, w, h] = size;
    let mut area = 2.0 * (l * w + l * h + w * h);
    let mut volume = l * w * h;
    if let Some((n, pitch, d)) = holes {
        let n = f64::from(n);
        let span = (n - 1.0) * pitch + d;
        if span >= l {
            return Err(format!("holes spanning {span} m leave the {l} m plate"));
        }
        let disc = PI * d * d / 4.0;
        area += n * (PI * d * h - 2.0 * disc);
        volume -= n * disc * h;
    }
    Ok(ExactSolid { size, area, volume })
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * b.abs().max(1.0)
}

fn known(quantity: Quantity) -> f64 {
    match quantity {
        Quantity::Known(value) => value,
        Quantity::Unknown(missing) => panic!("unknown: {missing:?}"),
    }
}

fn row(table: &Table, key: RevisionId) -> Row {
    table
        .rows
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, row)| *row)
        .expect("the definition is listed")
}

/// Fixture B50 measured with the reference kernel, read once.
fn measured() -> (DoorSet, Takeoff) {
    let set = door_set();
    let mut takeoff = Takeoff::new(Recipe::parts());
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("fixture B50 validates");
    (set, takeoff)
}

/// The reference measure of one history.
fn solid(shape: &Shape) -> ExactSolid {
    reference(shape).expect("the reference measures it")
}

/// Completion check, first half: add one instance, verify the exact count change and read both
/// the old and the new takeoff. The new panel's history was measured already, so the kernel is
/// not asked again, and no other line changes.
#[test]
fn adding_one_instance_changes_the_exact_count_and_keeps_both_takeoffs() {
    let (mut set, mut takeoff) = measured();
    let mut kept = Revisions::default();
    let old = takeoff.table();
    assert_eq!(takeoff.take_kernel_calls(), 2, "one call for each history");
    assert!(kept.keep(old.clone()));
    assert!(old.repair.is_empty());
    let keys: BTreeSet<RevisionId> = old.rows.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        keys,
        BTreeSet::from([set.panel, set.bracket, set.handle]),
        "the parts recipe lists the parts, not the handle pair"
    );

    // Four panels, independently: 900 × 40 × 2100 mm each.
    let panel = row(&old, set.panel);
    assert_eq!(panel.count, Count::Exact(4));
    assert!(close(known(panel.length), 3.6));
    assert!(close(known(panel.area), 4.0 * 4.02));
    assert!(close(known(panel.volume), 4.0 * 0.0756));
    assert_eq!(
        panel.provenance,
        Provenance::Exact(history_digest(&panel_shape()))
    );
    // Eight brackets, two on each panel, not counted twice through their frame parents.
    let bracket = row(&old, set.bracket);
    let one = solid(&bracket_shape());
    assert_eq!(bracket.count, Count::Exact(8));
    assert!(close(known(bracket.area), 8.0 * one.area));
    assert!(close(known(bracket.volume), 8.0 * one.volume));
    // Four handles through two handle pairs: counted, never measured.
    let handle = row(&old, set.handle);
    assert_eq!(handle.count, Count::Exact(4));
    assert_eq!(handle.area, Quantity::Unknown(Missing::MeshUnloaded));
    assert_eq!(handle.provenance, Provenance::Unmeasured);
    takeoff.take_log();

    let slot = SlotId::generate();
    let undo = DocOp::Place {
        slot,
        placement: panel_placement(set.panel, 4.0),
    }
    .apply(&mut set.doc)
    .expect("the fifth panel is placed");
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("valid");
    assert_eq!(takeoff.take_kernel_calls(), 0, "the history was measured");
    let new = takeoff.table();
    let panel = row(&new, set.panel);
    assert_eq!(panel.count, Count::Exact(5));
    assert!(close(known(panel.length), 4.5));
    assert!(close(known(panel.area), 5.0 * 4.02));
    assert!(close(known(panel.volume), 5.0 * 0.0756));
    assert_eq!(row(&new, set.bracket), row(&old, set.bracket));
    assert_eq!(row(&new, set.handle), row(&old, set.handle));
    assert_ne!(new.revision, old.revision);
    let log = takeoff.take_log();
    assert!(
        log.iter()
            .all(|e| !(matches!(e.query, Query::Tally(_) | Query::Measure(_)) && e.outcome.ran())),
        "no definition was recounted and nothing remeasured: {log:?}"
    );

    // Both takeoffs stay readable, and they differ by the panel's line alone.
    assert!(kept.keep(new.clone()));
    assert!(!kept.keep(new.clone()), "an unchanged takeoff is kept once");
    assert_eq!(kept.len(), 2);
    assert_eq!(kept.get(old.revision), Some(&old));
    assert_eq!(kept.previous(), Some(&old));
    assert_eq!(kept.latest(), Some(&new));
    let deltas = compare(&old, &new);
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].definition, set.panel);
    assert_eq!(deltas[0].before.map(|r| r.count), Some(Count::Exact(4)));
    assert_eq!(deltas[0].after.map(|r| r.count), Some(Count::Exact(5)));

    // Undo: the old takeoff comes back whole.
    undo.apply(&mut set.doc).expect("the undo applies");
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("valid");
    assert_eq!(takeoff.table(), old);
}

/// Completion check, second half: one panel given another history makes the panel's measure
/// ambiguous. The line stays listed with its exact count and the table names the placements to
/// repair; a picked placement no longer in the document is named too. Repaired, it measures
/// again.
#[test]
fn an_ambiguous_selection_stays_listed_for_repair() {
    let (mut set, mut takeoff) = measured();
    let before = takeoff.table();
    takeoff.take_kernel_calls();
    let odd = set.panels[1];
    let repair = DocOp::Shape {
        slot: odd,
        from: Some(panel_shape()),
        to: Some(panel_of(0.045)),
    }
    .apply(&mut set.doc)
    .expect("one panel is made 45 mm thick");
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("valid");
    assert_eq!(
        takeoff.take_kernel_calls(),
        0,
        "an ambiguous line asks no kernel"
    );
    let table = takeoff.table();
    let panel = row(&table, set.panel);
    assert_eq!(panel.count, Count::Exact(4), "the count stays exact");
    assert_eq!(panel.area, Quantity::Unknown(Missing::Ambiguous));
    assert_eq!(panel.volume, Quantity::Unknown(Missing::Ambiguous));
    assert_eq!(panel.provenance, Provenance::Unmeasured);
    assert_eq!(row(&table, set.bracket), row(&before, set.bracket));
    let [
        Repair::Ambiguous {
            definition,
            placements,
        },
    ] = table.repair.as_slice()
    else {
        panic!("one ambiguous definition: {:?}", table.repair);
    };
    assert_eq!(*definition, set.panel);
    assert_eq!(placements.len(), 4);
    assert!(placements.contains(&odd));
    assert_ne!(table.revision, before.revision);

    // Repaired: the panel's history is one again, its measure comes back.
    repair.apply(&mut set.doc).expect("the repair applies");
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("valid");
    let repaired = takeoff.table();
    assert!(repaired.repair.is_empty());
    assert_eq!(repaired, before);

    // A picked placement deleted since: named, not dropped in silence.
    let gone = set.panels[3];
    let was = set.doc.placements[&gone].clone();
    let mut children = Vec::new();
    for (slot, placement) in &set.doc.placements {
        if placement.parent == Some(gone) {
            children.push((*slot, placement.clone()));
        }
    }
    for (slot, was) in children {
        DocOp::Remove { slot, was }
            .apply(&mut set.doc)
            .expect("its brackets go first");
    }
    DocOp::Remove { slot: gone, was }
        .apply(&mut set.doc)
        .expect("the panel is deleted");
    let pick = Pick::Placements(BTreeSet::from([set.panels[0], gone]));
    takeoff
        .sync_exact(&set.doc, &pick, &reference)
        .expect("valid");
    let table = takeoff.table();
    assert_eq!(row(&table, set.panel).count, Count::Exact(1));
    assert_eq!(table.repair, vec![Repair::Gone(gone)]);
}

/// A history the kernel refuses leaves the line counted and its measures unknown, with the
/// kernel's reason named for repair.
#[test]
fn a_history_the_kernel_refuses_is_named() {
    let mut set = door_set();
    let wide = Shape {
        features: vec![
            Feature::Block {
                size: [0.12, 0.04, 0.006],
            },
            Feature::Pattern {
                count: 3,
                pitch: 0.06,
                diameter: 0.008,
            },
        ],
        anchors: Vec::new(),
    };
    for slot in &set.brackets {
        if let Some(placement) = set.doc.placements.get_mut(slot) {
            placement.shape = Some(wide.clone());
        }
    }
    let mut takeoff = Takeoff::new(Recipe::parts());
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("the store's bounds hold: only the kernel refuses it");
    let table = takeoff.table();
    let bracket = row(&table, set.bracket);
    assert_eq!(bracket.count, Count::Exact(8));
    assert_eq!(bracket.volume, Quantity::Unknown(Missing::KernelFailed));
    assert!(matches!(
        table.repair.as_slice(),
        [Repair::Failed { definition, why }] if *definition == set.bracket && why.contains("leave")
    ));
}

/// Without a kernel the rows read meshes as at stage 030a, and a mesh gives no exact length.
#[test]
fn without_a_kernel_the_lines_fall_back_to_meshes() {
    let set = door_set();
    let mut takeoff = Takeoff::new(Recipe::parts());
    takeoff.sync(&set.doc, &Pick::Everything).expect("valid");
    takeoff.load_mesh(set.handle, closed_cube());
    let table = takeoff.table();
    assert_eq!(
        row(&table, set.panel).area,
        Quantity::Unknown(Missing::MeshUnloaded)
    );
    let handle = row(&table, set.handle);
    assert_eq!(handle.provenance, Provenance::Mesh);
    assert_eq!(handle.provenance.class(), Some("mesh-measured"));
    assert_eq!(handle.length, Quantity::Unknown(Missing::NotExact));
    assert!(close(known(handle.area), 4.0 * 1.5));

    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("valid");
    let exact = takeoff.table();
    assert_eq!(
        row(&exact, set.panel).provenance.class(),
        Some("exact"),
        "the kernel's measure replaces the unknown"
    );
    assert_eq!(row(&exact, set.handle), handle, "the handle keeps its mesh");
    takeoff.sync(&set.doc, &Pick::Everything).expect("valid");
    assert_eq!(
        takeoff.table(),
        table,
        "the exact measures go with the kernel"
    );
}

/// A scaled occurrence scales its exact length once, its area twice and its volume three times;
/// its count not at all.
#[test]
fn scale_reaches_exact_lengths_areas_and_volumes() {
    let mut set = door_set();
    let slot = set.panels[0];
    let from = set.doc.placements[&slot].pose;
    let to = Pose { scale: 2.0, ..from };
    DocOp::Move { slot, from, to }
        .apply(&mut set.doc)
        .expect("the panel is scaled");
    let mut takeoff = Takeoff::new(Recipe::parts());
    takeoff
        .sync_exact(&set.doc, &Pick::Everything, &reference)
        .expect("valid");
    let table = takeoff.table();
    let panel = row(&table, set.panel);
    assert_eq!(panel.count, Count::Exact(4));
    assert!(close(known(panel.length), 0.9 * 5.0));
    assert!(close(known(panel.area), 4.02 * 7.0));
    assert!(close(known(panel.volume), 0.0756 * 11.0));
    // Its brackets stand in its frame: scaled with it.
    let one = solid(&bracket_shape());
    assert!(close(
        known(row(&table, set.bracket).volume),
        one.volume * (6.0 + 2.0 * 8.0)
    ));
}

#[test]
fn revisions_keep_the_latest_thirty_two() {
    let table = |i: u8| Table {
        revision: Digest([i; 32]),
        recipe: Recipe::parts(),
        rows: Vec::new(),
        unknown: Vec::new(),
        repair: Vec::new(),
    };
    let mut kept = Revisions::default();
    assert!(kept.is_empty() && kept.previous().is_none());
    for i in 0..40 {
        assert!(kept.keep(table(i)));
    }
    assert_eq!(kept.len(), Revisions::LIMIT);
    assert!(kept.get(Digest([7; 32])).is_none(), "the oldest went first");
    assert_eq!(kept.get(Digest([8; 32])), Some(&table(8)));
    assert_eq!(kept.previous(), Some(&table(38)));
}
