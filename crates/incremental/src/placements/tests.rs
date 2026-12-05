//! B47's scene: 10,000 placements of four definitions in chunks of 64, one named selection,
//! bounds, a count and an inspector's effective value.

use super::*;
use crate::query::{Engine, Outcome};

const PLACEMENTS: u32 = 10_000;
const CHUNK: u32 = 64;
const DEFINITIONS: u32 = 4;
const COLOR: Prop = Prop(1);
const BRACKETS: SelId = SelId(0);
/// The placement the tests move.
const MOVED: Elem = 4_321;

fn spot(i: u32) -> Pose {
    Pose::at([f64::from(i % 100) * 10.0, f64::from(i / 100) * 10.0, 0.0])
}

fn scene() -> Engine<SceneRules> {
    let mut engine = Engine::new();
    for definition in 0..DEFINITIONS {
        let width = 1.0 + f64::from(definition);
        engine.set(Field::Extent(definition), Value::Extent([width, 1.0, 0.5]));
        engine.set(
            Field::Default(definition, COLOR),
            Value::Number(f64::from(definition)),
        );
    }
    for i in 0..PLACEMENTS {
        engine.set(Field::Pose(i), Value::Pose(spot(i)));
        engine.set(Field::Definition(i), Value::Id(i % DEFINITIONS));
    }
    let chunks = PLACEMENTS.div_ceil(CHUNK);
    for chunk in 0..chunks {
        let members = (chunk * CHUNK..((chunk + 1) * CHUNK).min(PLACEMENTS)).collect();
        engine.set(Field::Chunk(chunk), Value::Members(members));
    }
    engine.set(Field::Chunks, Value::Count(u64::from(chunks)));
    engine.set(
        Field::Selector(BRACKETS),
        Value::Selector(Selector::OfDefinition(2)),
    );
    engine
}

/// What the open views show: the scene's bounds, its count, the named selection.
fn views(engine: &mut Engine<SceneRules>) -> Vec<Value> {
    [Query::SceneBounds, Query::Count, Query::Selection(BRACKETS)]
        .into_iter()
        .map(|query| engine.get(&SceneRules, query))
        .collect()
}

#[test]
fn the_fixture_answers() {
    let mut engine = scene();
    let shown = views(&mut engine);
    assert_eq!(shown[1], Value::Count(u64::from(PLACEMENTS)));
    let Value::Selection(brackets) = &shown[2] else {
        panic!("the selection resolves to ids, not {:?}", shown[2]);
    };
    assert_eq!(brackets.len(), (PLACEMENTS / DEFINITIONS) as usize);
    assert!(brackets.contains(2) && !brackets.contains(3));
    let Value::Bounds(bounds) = shown[0] else {
        panic!("the scene has bounds, not {:?}", shown[0]);
    };
    assert_eq!(bounds.max[0], 990.0 + 4.0);
    assert_eq!(bounds.min[1], -1.0);
}

/// INC.W01, first check: one edit among 10,000 placements runs at most [`EDIT_RUN_BOUND`]
/// queries and marks no more; changing the value back runs none and recalls each.
#[test]
fn moving_one_of_ten_thousand_runs_a_constant_number_of_queries() {
    let mut engine = scene();
    let before = views(&mut engine);
    engine.take_log();
    engine.take_stats();

    engine.set(
        Field::Pose(MOVED),
        Value::Pose(Pose::at([5_000.0, 0.0, 0.0])),
    );
    let moved = views(&mut engine);
    let log = engine.take_log();
    let stats = engine.take_stats();
    let ran: Vec<Query> = log
        .iter()
        .filter(|entry| entry.outcome.ran())
        .map(|entry| entry.query)
        .collect();
    assert_eq!(
        ran,
        [
            Query::Bounds(MOVED),
            Query::ChunkBounds(MOVED / CHUNK),
            Query::SceneBounds
        ]
    );
    assert!(stats.ran <= EDIT_RUN_BOUND, "{stats:?}");
    assert!(stats.marked <= EDIT_RUN_BOUND, "{stats:?}");
    assert_eq!(moved[1..], before[1..], "the count and the selection hold");
    assert_ne!(moved[0], before[0]);

    engine.set(Field::Pose(MOVED), Value::Pose(spot(MOVED)));
    let reverted = views(&mut engine);
    assert_eq!(reverted, before);
    let log = engine.take_log();
    let stats = engine.take_stats();
    assert_eq!(stats.ran, 0, "{log:?}");
    assert_eq!(stats.recalled, 3, "{log:?}");
    assert!(log.iter().all(|entry| entry.outcome == Outcome::Recalled));
}

/// A move that stays inside its chunk's bounds stops at the chunk: the scene is reused.
#[test]
fn a_move_inside_the_chunk_stops_at_the_chunk() {
    let mut engine = scene();
    views(&mut engine);
    engine.take_log();
    let mut pose = spot(MOVED);
    pose.translation[0] += 0.5;
    engine.set(Field::Pose(MOVED), Value::Pose(pose));
    views(&mut engine);
    let log: Vec<(Query, Outcome)> = engine
        .take_log()
        .into_iter()
        .map(|entry| (entry.query, entry.outcome))
        .collect();
    assert_eq!(
        log,
        [
            (Query::Bounds(MOVED), Outcome::Ran),
            (Query::ChunkBounds(MOVED / CHUNK), Outcome::Unchanged),
            (Query::SceneBounds, Outcome::Reused),
        ]
    );
}

/// INC.W01: an inspector that is closed rebuilds nothing. Unasked, its query is only marked;
/// released, it is not even marked.
#[test]
fn a_closed_inspector_rebuilds_nothing() {
    let mut engine = scene();
    views(&mut engine);
    let inspected = Query::Effective(MOVED, COLOR);
    assert_eq!(engine.get(&SceneRules, inspected), Value::Number(1.0));

    engine.take_log();
    engine.set(Field::Override(MOVED, COLOR), Value::Number(7.0));
    views(&mut engine);
    assert!(
        engine.take_log().is_empty(),
        "nothing the views read changed"
    );
    assert_eq!(engine.state(inspected), Some(true));

    assert_eq!(engine.get(&SceneRules, inspected), Value::Number(7.0));
    assert!(engine.release(inspected));
    engine.take_log();
    engine.take_stats();
    engine.remove(Field::Override(MOVED, COLOR));
    views(&mut engine);
    assert_eq!(engine.take_stats().marked, 0);
    assert!(engine.take_log().is_empty());
    assert_eq!(engine.state(inspected), None);
}

/// The effective value follows an override and falls back when it is removed (recalled).
#[test]
fn an_override_wins_until_removed() {
    let mut engine = scene();
    let inspected = Query::Effective(MOVED, COLOR);
    assert_eq!(engine.get(&SceneRules, inspected), Value::Number(1.0));
    engine.set(Field::Override(MOVED, COLOR), Value::Number(9.0));
    assert_eq!(engine.get(&SceneRules, inspected), Value::Number(9.0));
    engine.take_log();
    engine.remove(Field::Override(MOVED, COLOR));
    assert_eq!(engine.get(&SceneRules, inspected), Value::Number(1.0));
    let log = engine.take_log();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].outcome, Outcome::Recalled);
}

/// Changing one occurrence's definition re-resolves the named selection through its chunk only.
#[test]
fn a_definition_change_re_resolves_the_selection_by_chunk() {
    let mut engine = scene();
    views(&mut engine);
    engine.take_log();
    engine.set(Field::Definition(MOVED), Value::Id(2));
    let shown = views(&mut engine);
    let Value::Selection(brackets) = &shown[2] else {
        panic!("the selection resolves to ids");
    };
    assert!(brackets.contains(MOVED));
    let ran: Vec<Query> = engine
        .take_log()
        .into_iter()
        .filter(|entry| entry.outcome.ran())
        .map(|entry| entry.query)
        .collect();
    assert!(ran.contains(&Query::ChunkSelection(BRACKETS, MOVED / CHUNK)));
    assert!(ran.contains(&Query::Selection(BRACKETS)));
    assert!(
        !ran.iter().any(
            |query| matches!(query, Query::ChunkSelection(_, chunk) if *chunk != MOVED / CHUNK)
        )
    );
    assert!(!ran.contains(&Query::Count));
}
