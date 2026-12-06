//! The Laboratory's "What recomputed" bench (Workspace stage 012a, fixture B47): the incremental
//! engine of `lince-incremental` over a scene of 10,000 placements of four definitions in chunks
//! of 64, with its open views (the scene's bounds, its count, the "Brackets" named selection) and
//! an inspector showing one placement's effective colour. Placement 4321 is moved: the short list
//! of queries that ran is shown, under the recorded bound. Moved back, every entry is recalled
//! without running. An inspector left unasked is only marked; closed, it is not even marked. A
//! mesh's faces are reordered and one face split through operators that return the map from old
//! elements to new: a named selection follows the map, and the split face reports the policy its
//! selector declared.

use lince_incremental::mesh::{Mesh, reorder_faces, split_face};
use lince_incremental::placements::{
    EDIT_RUN_BOUND, Elem, Field, Pose, Prop, Query, SceneRules, SelId, Selector, Value,
};
use lince_incremental::query::{Engine, Entry, Outcome};
use lince_incremental::{Bitmap, NamedSelection, OnSplit};

/// The panel's button that runs the bench.
pub const BENCH: &str = "What recomputed";

const PLACEMENTS: u32 = 10_000;
const CHUNK: u32 = 64;
const DEFINITIONS: u32 = 4;
const COLOR: Prop = Prop(1);
const BRACKETS: SelId = SelId(0);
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

/// "Bounds(4321) ran, ChunkBounds(67) ran": the log as the view lists it.
fn listed(log: &[Entry<Query>]) -> String {
    if log.is_empty() {
        return "nothing".to_owned();
    }
    log.iter()
        .map(|e| {
            let outcome = match e.outcome {
                Outcome::Ran => "ran",
                Outcome::Unchanged => "ran, unchanged",
                Outcome::Reused => "reused",
                Outcome::Recalled => "recalled",
            };
            format!("{:?} {outcome}", e.query)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn number(v: &Value) -> String {
    match v {
        Value::Number(n) => n.to_string(),
        other => format!("{other:?}"),
    }
}

fn ids(b: &Bitmap) -> String {
    b.iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A 4 × 4 grid of squares, two triangles each: faces 0 to 31.
fn grid() -> Mesh {
    let mut positions = Vec::new();
    for y in 0..5u32 {
        for x in 0..5u32 {
            positions.push([f64::from(x), f64::from(y), 0.0]);
        }
    }
    let mut triangles = Vec::new();
    for y in 0..4u32 {
        for x in 0..4u32 {
            let a = y * 5 + x;
            triangles.push([a, a + 1, a + 6]);
            triangles.push([a, a + 6, a + 5]);
        }
    }
    Mesh::new(positions, triangles)
}

fn run() -> Result<(String, Vec<String>), String> {
    let mut lines = Vec::new();
    let mut engine = scene();
    let before = views(&mut engine);
    let inspected = Query::Effective(MOVED, COLOR);
    let colour = engine.get(&SceneRules, inspected);
    let (count, selected) = match (&before[1], &before[2]) {
        (Value::Count(n), Value::Selection(b)) => (*n, b.len()),
        _ => return Err("the views did not resolve".into()),
    };
    lines.push(format!(
        "Scene · {PLACEMENTS} placements in {} chunks of {CHUNK} · count {count} · Brackets {selected} · inspector: placement {MOVED} colour {}",
        PLACEMENTS.div_ceil(CHUNK),
        number(&colour)
    ));
    engine.take_log();
    engine.take_stats();

    // One placement moved: the short list of what ran.
    engine.set(
        Field::Pose(MOVED),
        Value::Pose(Pose::at([5_000.0, 0.0, 0.0])),
    );
    let moved = views(&mut engine);
    let log = engine.take_log();
    let stats = engine.take_stats();
    lines.push(format!(
        "Moved placement {MOVED} to (5000, 0, 0) · {} · {} ran, {} marked (bound {EDIT_RUN_BOUND}) · count and selection {}",
        listed(&log),
        stats.ran,
        stats.marked,
        if moved[1..] == before[1..] {
            "unchanged"
        } else {
            "changed"
        }
    ));
    let within = stats.ran <= EDIT_RUN_BOUND && stats.marked <= EDIT_RUN_BOUND;

    // Moved back: recalled, nothing runs.
    engine.set(Field::Pose(MOVED), Value::Pose(spot(MOVED)));
    let back = views(&mut engine);
    let log = engine.take_log();
    let stats = engine.take_stats();
    lines.push(format!(
        "Moved it back · {} · {} ran, {} recalled · views {}",
        listed(&log),
        stats.ran,
        stats.recalled,
        if back == before {
            "as before"
        } else {
            "changed"
        }
    ));
    let recalled = stats.ran == 0 && back == before;

    // An inspector left unasked is only marked; closed, it is not even marked.
    engine.set(Field::Override(MOVED, COLOR), Value::Number(7.0));
    views(&mut engine);
    let log = engine.take_log();
    let dirty = engine.state(inspected) == Some(true);
    lines.push(format!(
        "Colour overridden to 7 with the inspector unasked · {} ran · inspector {}",
        listed(&log),
        if dirty {
            "marked, not run"
        } else {
            "not marked"
        }
    ));
    let shown = engine.get(&SceneRules, inspected);
    let closed = engine.release(inspected);
    engine.take_log();
    engine.take_stats();
    engine.remove(Field::Override(MOVED, COLOR));
    views(&mut engine);
    let stats = engine.take_stats();
    let log = engine.take_log();
    lines.push(format!(
        "Inspector showed {} and was {} · override removed · {} ran, {} marked",
        number(&shown),
        if closed { "closed" } else { "still read" },
        listed(&log),
        stats.marked
    ));
    let quiet = log.is_empty() && stats.marked == 0 && engine.state(inspected).is_none();

    // Operators that return their map: a named selection follows it.
    let mesh = grid();
    let faces = mesh.triangles.len();
    let chosen: Bitmap = [3u32, 17, 30].into_iter().collect();
    let mut follow = NamedSelection::new("Window rim", chosen.clone(), OnSplit::Follow);
    let mut strict = NamedSelection::new("Window rim, strict", chosen.clone(), OnSplit::Repair);
    let order: Vec<usize> = (0..faces).rev().collect();
    let reordered = reorder_faces(&mesh, &order).ok_or("the reorder is not a permutation")?;
    follow.carry(&reordered.map);
    strict.carry(&reordered.map);
    lines.push(format!(
        "Reordered {faces} faces (reversed) · {} keeps {} · {} keeps {}",
        follow.name,
        ids(follow.members()),
        strict.name,
        ids(strict.members())
    ));
    let split = split_face(&reordered.result, 17).ok_or("face 17 is gone")?;
    let pieces = split
        .map
        .image(17)
        .map(|image| image.targets.clone())
        .unwrap_or_default();
    let policy = |rows: &[lince_incremental::correspond::Carried]| {
        rows.iter()
            .find(|row| row.element == 17)
            .and_then(|row| row.policy)
            .map_or("none", |p| match p {
                OnSplit::Follow => "follow",
                OnSplit::Repair => "repair",
            })
    };
    let report = follow.carry(&split.map);
    lines.push(format!(
        "Split face 17 into {} · {} reports policy {} · now {}",
        pieces
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        follow.name,
        policy(&report),
        ids(follow.members())
    ));
    let report = strict.carry(&split.map);
    let repair = !matches!(
        strict.state(),
        lince_incremental::correspond::State::Resolved
    );
    lines.push(format!(
        "{} reports policy {} · {} · keeps {}",
        strict.name,
        policy(&report),
        if repair { "needs repair" } else { "resolved" },
        ids(strict.members())
    ));

    let status = if within && recalled && quiet && repair {
        "What recomputed: one move among 10,000 placements ran 3 queries and its reversal recalled them; a closed inspector rebuilt nothing; the selections followed the operators' maps"
    } else {
        "What recomputed: a check did not hold"
    };
    Ok((status.to_owned(), lines))
}

/// "What recomputed": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    run().unwrap_or_else(|e| (format!("What recomputed: {e}"), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_runs_three_and_its_reversal_recalls_them() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "What recomputed: one move among 10,000 placements ran 3 queries and its reversal recalled them; a closed inspector rebuilt nothing; the selections followed the operators' maps"
        );
        assert_eq!(
            lines,
            [
                "Scene · 10000 placements in 157 chunks of 64 · count 10000 · Brackets 2500 · inspector: placement 4321 colour 1",
                "Moved placement 4321 to (5000, 0, 0) · Bounds(4321) ran, ChunkBounds(67) ran, SceneBounds ran · 3 ran, 3 marked (bound 3) · count and selection unchanged",
                "Moved it back · Bounds(4321) recalled, ChunkBounds(67) recalled, SceneBounds recalled · 0 ran, 3 recalled · views as before",
                "Colour overridden to 7 with the inspector unasked · nothing ran · inspector marked, not run",
                "Inspector showed 7 and was closed · override removed · nothing ran, 0 marked",
                "Reordered 32 faces (reversed) · Window rim keeps 3, 17, 30 · Window rim, strict keeps 3, 17, 30",
                "Split face 17 into 32, 33, 34 · Window rim reports policy follow · now 3, 30, 32, 33, 34",
                "Window rim, strict reports policy repair · needs repair · keeps 3, 17, 30",
            ]
        );
    }
}
