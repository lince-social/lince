use super::*;

use lince_scene::doc::{DocOp, Pose};

use crate::query::Outcome;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

/// Fixture B49 synced into a takeoff with both meshes loaded, read once.
fn counted() -> (LampRoom, Takeoff) {
    let room = lamp_room();
    let mut takeoff = Takeoff::new(Recipe::parts());
    takeoff
        .sync(&room.doc, &Pick::Everything)
        .expect("fixture B49 validates");
    takeoff.load_mesh(room.housing, room.housing_mesh.clone());
    takeoff.load_mesh(room.shade, room.shade_mesh.clone());
    takeoff.table();
    takeoff.take_log();
    takeoff.take_stats();
    (room, takeoff)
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

#[test]
fn the_cube_is_closed_and_the_box_is_open() {
    let Measured::Shell { area, volume } = measure(&closed_cube()) else {
        panic!("the cube is well formed");
    };
    assert!(close(area, 1.5));
    assert!(volume.is_some_and(|v| close(v, 0.125)));
    let Measured::Shell { area, volume } = measure(&open_box()) else {
        panic!("the box is well formed");
    };
    assert!(close(area, 1.25));
    assert_eq!(volume, None, "an open mesh reports no volume");
    let mut flipped = closed_cube();
    for t in &mut flipped.triangles {
        t.swap(1, 2);
    }
    assert!(
        matches!(measure(&flipped), Measured::Shell { volume: Some(v), .. } if close(v, 0.125)),
        "a shell facing in measures the same"
    );
    let mut torn = closed_cube();
    torn.triangles[0].swap(1, 2);
    assert!(
        matches!(measure(&torn), Measured::Shell { volume: None, .. }),
        "a shell whose triangles disagree on orientation bounds no volume"
    );
    let bad = Mesh::new(cube_positions(), vec![[0, 1, 9]]);
    assert_eq!(measure(&bad), Measured::Invalid);
    let degenerate = Mesh::new(cube_positions(), vec![[0, 0, 1]]);
    assert_eq!(measure(&degenerate), Measured::Invalid);
}

/// CNT.W01, first check: three copies of the housing, two inside a module placed twice, count
/// five.
#[test]
fn five_housings_through_nesting() {
    let (room, mut takeoff) = counted();
    assert_eq!(takeoff.count(room.housing), Count::Exact(5));
    let table = takeoff.table();
    assert_eq!(table.recipe, Recipe::parts());
    assert!(table.unknown.is_empty());
    let keys: BTreeSet<RevisionId> = table.rows.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        keys,
        BTreeSet::from([room.housing, room.shade]),
        "the parts recipe lists parts, not the module"
    );
    let housing = row(&table, room.housing);
    assert_eq!(housing.count, Count::Exact(5));
    assert_eq!(housing.area, Quantity::Known(7.5));
    assert!(close(known(housing.volume), 0.625));
    let shade = row(&table, room.shade);
    assert_eq!(shade.count, Count::Exact(1));
    assert_eq!(shade.area, Quantity::Known(1.25));
    assert_eq!(shade.volume, Quantity::Unknown(Missing::OpenMesh));

    takeoff.set_recipe(Recipe::every_definition());
    let every = takeoff.table();
    assert_eq!(row(&every, room.module).count, Count::Exact(2));
    assert_eq!(
        row(&every, room.module).area,
        Quantity::Unknown(Missing::MeshUnloaded),
        "the module has no mesh of its own"
    );
    assert_ne!(
        every.revision, table.revision,
        "the revision names the recipe"
    );
}

/// CNT.W01, second check: deleting one module placement drops the count by two and recomputes
/// nothing else: no definition's tally and no mesh measure runs, the shade's line runs and keeps
/// its value.
#[test]
fn deleting_a_module_placement_drops_two_and_recomputes_nothing_else() {
    let (mut room, mut takeoff) = counted();
    let before = takeoff.table();
    takeoff.take_log();
    let was = room.doc.placements[&room.modules[0]].clone();
    let undo = DocOp::Remove {
        slot: room.modules[0],
        was,
    }
    .apply(&mut room.doc)
    .expect("the module placement is removed");
    takeoff.sync(&room.doc, &Pick::Everything).expect("valid");
    let marked = takeoff.take_stats().marked;
    assert!(marked <= 4, "the edit marked {marked} memos");
    let after = takeoff.table();
    assert_eq!(row(&after, room.housing).count, Count::Exact(3));
    assert_eq!(row(&after, room.housing).area, Quantity::Known(4.5));
    assert_eq!(row(&after, room.shade), row(&before, room.shade));
    assert_ne!(after.revision, before.revision);

    let log = takeoff.take_log();
    let housing = takeoff.definition(room.housing).expect("seen");
    let shade = takeoff.definition(room.shade).expect("seen");
    let ran: BTreeSet<String> = log
        .iter()
        .filter(|e| e.outcome.ran())
        .map(|e| format!("{:?}", e.query))
        .collect();
    let expected: BTreeSet<String> = [
        Query::Selected(0),
        Query::Header(0),
        Query::Row(0, housing),
        Query::Row(0, shade),
    ]
    .iter()
    .map(|q| format!("{q:?}"))
    .collect();
    assert_eq!(
        ran, expected,
        "only the selection's tally and its lines ran"
    );
    assert!(
        log.iter()
            .any(|e| e.query == Query::Row(0, shade) && e.outcome == Outcome::Unchanged),
        "the shade's line ran and kept its value"
    );
    assert!(
        log.iter()
            .all(|e| !matches!(e.query, Query::Tally(_) | Query::Measure(_))),
        "no definition was recounted and no mesh remeasured"
    );

    // Undo: the earlier results come back without running.
    undo.apply(&mut room.doc).expect("the undo applies");
    takeoff.sync(&room.doc, &Pick::Everything).expect("valid");
    let back = takeoff.table();
    assert_eq!(back, before);
    let log = takeoff.take_log();
    assert!(
        log.iter().all(|e| e.outcome != Outcome::Ran),
        "every changed result came back from history: {log:?}"
    );
    assert!(
        log.iter()
            .any(|e| e.query == Query::Row(0, housing) && e.outcome == Outcome::Recalled),
        "the housing's line was recalled"
    );
}

/// CNT.W01, third check: the count needs no display geometry. Unloading the meshes marks no
/// count, and the counts read the same; only the measures become unknown.
#[test]
fn unloading_the_meshes_leaves_the_counts() {
    let (room, mut takeoff) = counted();
    let before = takeoff.table();
    takeoff.unload_meshes();
    assert!(!takeoff.meshes_loaded());
    for query in [Query::Selected(0), Query::Header(0)] {
        assert!(query.is_count());
        assert!(takeoff.is_current(query), "{query:?} was not marked");
    }
    let module = takeoff.definition(room.module).expect("seen");
    assert!(takeoff.is_current(Query::Tally(module)));
    let after = takeoff.table();
    assert_eq!(after.revision, before.revision);
    let housing = row(&after, room.housing);
    assert_eq!(housing.count, Count::Exact(5));
    assert_eq!(housing.area, Quantity::Unknown(Missing::MeshUnloaded));
    assert!(
        takeoff
            .take_log()
            .iter()
            .all(|e| !matches!(e.query, Query::Tally(_) | Query::Selected(_))),
        "no count ran"
    );

    // A takeoff that never had a mesh counts the same.
    let mut bare = Takeoff::new(Recipe::parts());
    bare.sync(&room.doc, &Pick::Everything).expect("valid");
    assert_eq!(bare.count(room.housing), Count::Exact(5));
}

#[test]
fn a_picked_selection_counts_only_its_placements() {
    let room = lamp_room();
    let mut takeoff = Takeoff::new(Recipe::parts());
    let pick = Pick::Placements(BTreeSet::from([room.modules[1], room.lone_housing]));
    takeoff.sync(&room.doc, &pick).expect("valid");
    assert_eq!(takeoff.count(room.housing), Count::Exact(3));
    assert_eq!(takeoff.count(room.shade), Count::Exact(0));
}

#[test]
fn scale_reaches_the_measures_not_the_counts() {
    let mut room = lamp_room();
    let slot = room.modules[0];
    let from = room.doc.placements[&slot].pose;
    let to = Pose {
        scale: 2.0,
        ..Pose::IDENTITY
    };
    DocOp::Move { slot, from, to }
        .apply(&mut room.doc)
        .expect("the module is scaled");
    let mut takeoff = Takeoff::new(Recipe::parts());
    takeoff.sync(&room.doc, &Pick::Everything).expect("valid");
    takeoff.load_mesh(room.housing, closed_cube());
    let table = takeoff.table();
    let housing = row(&table, room.housing);
    assert_eq!(housing.count, Count::Exact(5));
    // Three at scale one, two at scale two: 3 + 2·4 areas, 3 + 2·8 volumes.
    assert_eq!(housing.area, Quantity::Known(1.5 * 11.0));
    assert!(close(known(housing.volume), 0.125 * 19.0));
}

#[test]
fn an_unknown_definition_keeps_the_count_open() {
    let mut engine: Engine<CountRules> = Engine::new();
    // The room selects the module twice; the module holds a housing and a definition whose
    // contents were never given.
    engine.set(
        Field::Selection(0),
        Value::Children(vec![
            Child {
                definition: 1,
                scale: 1.0,
            };
            2
        ]),
    );
    engine.set(
        Field::Slots(1),
        Value::Children(vec![
            Child {
                definition: 2,
                scale: 1.0,
            },
            Child {
                definition: 3,
                scale: 1.0,
            },
        ]),
    );
    engine.set(Field::Slots(2), Value::Children(Vec::new()));
    engine.set(Field::Mesh(2), Value::Mesh(Arc::new(closed_cube())));
    let Value::Row(row) = engine.get(&CountRules, Query::Row(0, 2)) else {
        panic!("a row");
    };
    assert_eq!(row.count, Count::AtLeast(2));
    assert_eq!(row.area, Quantity::Unknown(Missing::Incomplete));
    let Value::Header(header) = engine.get(&CountRules, Query::Header(0)) else {
        panic!("a header");
    };
    assert_eq!(header.unknown, vec![3]);
    assert_eq!(
        header.rows,
        vec![2],
        "the unknown definition is not a known part"
    );
    engine.set(Field::Slots(3), Value::Children(Vec::new()));
    let Value::Row(row) = engine.get(&CountRules, Query::Row(0, 2)) else {
        panic!("a row");
    };
    assert_eq!(row.count, Count::Exact(2));
    assert_eq!(row.area, Quantity::Known(3.0));
}

#[test]
fn a_document_with_a_cycle_is_refused() {
    let mut room = lamp_room();
    let slot = SlotId::generate();
    if let Some(module) = room.doc.definitions.get_mut(&room.module) {
        module.slots.insert(
            slot,
            lince_scene::doc::Slot {
                definition: room.module,
                pose: Pose::IDENTITY,
                parent: None,
            },
        );
    }
    let mut takeoff = Takeoff::new(Recipe::parts());
    assert!(matches!(
        takeoff.sync(&room.doc, &Pick::Everything),
        Err(DocError::Cycle(_))
    ));
}
