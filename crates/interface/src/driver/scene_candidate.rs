//! The Laboratory's generated scene (Workspace stage 092): a Fiote worker turns a prompt into an
//! editable scene candidate that keeps a named landmark, and the operator edits it by hand.
//!
//! `lince_journal::model::generation`'s village square on a new store in a scratch directory: a
//! square 24 metres a side and 8 high with a fountain in its middle, and a catalogue of a bench,
//! a tree, a kiosk, a lantern and a tower (the tower supplied, not permitted). The worker, a
//! scripted one that answers from its job alone, first gives a recipe with an asset not permitted,
//! an unsupported operation and an unsupported relation: it is refused line by line and the
//! worker is asked again with why. The repaired recipe is laid out around the fountain and
//! settled, held as a native preview, and adopted through the square's furnishing delegation, one
//! receipt an object; the operator moves one generated bench by hand. No model provider is
//! contacted, and nothing is kept: the scratch directory goes with the run.

pub(crate) mod live;

use std::path::Path;

use lince_journal::model::ModelStore;
use lince_journal::model::delegation::{Desk, Operation};
use lince_journal::model::generation::{self, Capabilities, Job, Request, ScriptedWorker, Worker};
use lince_scene::doc::{Coordinate, Decimal};
use lince_scene::model::Text;

/// The panel's button.
pub const TITLE: &str = "Generate a scene";
/// The status while the run is under way.
pub const WORKING: &str = "Generate a scene: Fiote's worker is composing the village square…";
/// The status when the run's thread could not start.
pub const NO_THREAD: &str = "Generate a scene: the run could not start.";

const OPERATOR: &str = "Local operator";
const AGENT: &str = "Fiote";
const SEED: u64 = 92;
const PROMPT: &str =
    "A quiet village square: a kiosk, two benches, two trees and a lantern; keep the fountain.";
/// The worker's first answer: an asset not permitted, an operation and a relation it may not use.
const REFUSED: &str = "place kiosk as kiosk-1 size 3 3 2 against north
place tower as tower-1 size 4 6 4 at 4 4
explode fountain
place bench as bench-1 size 2 0.9 0.6 hanging from kiosk-1
";
/// The worker's repaired answer.
const REPAIRED: &str = "# A quiet village square
place kiosk as kiosk-1 size 3 3 2 against north
place bench as bench-1 size 2 0.9 0.6 near fountain clearance 1
place bench as bench-2 size 2 0.9 0.6 near bench-1 clearance 1
place tree as tree-1 size 2 6 2 at 4 4
place tree as tree-2 size 2 6 2 at 20 4
place lantern as lantern-1 size 0.4 0.8 0.4 on kiosk-1
";
/// The generated object moved by hand, and where to, in millimetres of the square.
const EDITED: &str = "bench-2";
const BY_HAND: [i128; 3] = [19_000, 0, 14_000];

/// The run: the status line and the lines under it. Blocks its thread (call it off the Content
/// thread).
pub fn showcase() -> (String, Vec<String>) {
    let mut lines = Vec::new();
    let dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(e) => return (format!("{TITLE}: {e}"), lines),
    };
    match run(dir.path(), &mut lines) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn number(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn triple(v: [f64; 3], separator: &str) -> String {
    v.map(number).join(separator)
}

fn run(dir: &Path, lines: &mut Vec<String>) -> Result<String, String> {
    let (doc, ids) = generation::village_square();
    let mut store = ModelStore::create_dir(&dir.join("store"), doc).map_err(|e| e.to_string())?;
    let room = generation::square_grant(&ids);
    let mut desk = Desk::default();
    let d = desk
        .furnish(&store, OPERATOR, AGENT, room.clone(), 16)
        .map_err(|e| e.to_string())?;
    let landmarks = [generation::fountain(&ids)];
    let fountain_at = store
        .document()
        .placements
        .get(&ids.fountain)
        .map(|p| p.pose.metres())
        .ok_or("the fountain is missing")?;

    let capabilities = Capabilities::scripted();
    lines.push(format!("Prompt · {PROMPT}"));
    lines.push(format!(
        "Worker · {} {} · {} only · {} · relations {} · seed {SEED}",
        capabilities.model,
        capabilities.version,
        capabilities.modalities.join(", "),
        capabilities.operations.join(", "),
        capabilities.relations.join(", ")
    ));
    lines.push(format!(
        "Target · Square {} m · keeps the Fountain at {} m",
        triple(room.size(), " × "),
        triple(fountain_at, ", ")
    ));

    let mut worker = ScriptedWorker {
        capabilities,
        script: |job: &Job| -> Result<Text, Text> {
            Ok(Text::from(if job.attempt == 1 {
                REFUSED
            } else {
                REPAIRED
            }))
        },
    };
    let request = Request {
        prompt: PROMPT,
        room: &room,
        landmarks: &landmarks,
        seed: Some(SEED),
    };
    let candidate = generation::generate(&store, Some(&mut worker as &mut dyn Worker), &request)
        .map_err(|e| e.to_string())?;
    for failure in &candidate.failures {
        lines.push(format!("Refused · {failure}"));
    }
    lines.push(format!(
        "Candidate · {} objects · attempt {} · {} · recipe {}",
        candidate.objects.len(),
        candidate.attempts,
        if candidate.method.reproducible {
            "reproducible from its seed"
        } else {
            "not reproducible"
        },
        candidate.recipe_revision.short()
    ));
    for o in &candidate.objects {
        let at = o.at.map(|c| c.metres);
        lines.push(format!(
            "{} {} · at {} m · {} m · {} · generated, estimated · step {}",
            o.name,
            o.key,
            triple(at, ", "),
            triple(o.size, " × "),
            o.on.as_deref()
                .map_or_else(|| "on the floor".to_string(), |s| format!("on {s}")),
            o.provenance.step
        ));
    }
    lines.push(format!(
        "Settled · {} on the floor · {} stacked",
        candidate.settled.floor, candidate.settled.stacked
    ));

    let preview = candidate.preview(&store).map_err(|e| e.to_string())?;
    let shown = preview.overlay.document();
    let extra = shown
        .placements
        .len()
        .saturating_sub(store.document().placements.len());
    if store.revision() != candidate.target {
        return Err("the preview changed the document".into());
    }
    lines.push(format!(
        "Preview · {extra} objects over the held revision · the document unchanged · Fountain {}",
        if candidate.landmarks_kept(shown) {
            "kept"
        } else {
            "moved"
        }
    ));

    let adopted = candidate
        .adopt(&mut desk, &mut store, &d.id)
        .map_err(|e| e.to_string())?;
    let first = adopted.receipts.first().map_or(0, |r| r.receipt.seq);
    let last = adopted.receipts.last().map_or(0, |r| r.receipt.seq);
    lines.push(format!(
        "Adopted · {} receipts · entries {first} to {last} · {AGENT} for {OPERATOR}",
        adopted.receipts.len()
    ));

    let bench = adopted
        .slots
        .iter()
        .find(|(k, _)| &**k == EDITED)
        .map(|(_, s)| *s)
        .ok_or("the bench was not adopted")?;
    let to = BY_HAND.map(|mantissa| Coordinate::typed(Decimal { mantissa, scale: 3 }));
    let moved = desk
        .native(&mut store, &Operation::Move { target: bench, to })
        .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Entry {} · {OPERATOR} · moved {EDITED} to {} m by hand",
        moved.receipt.seq,
        triple(to.map(|c| c.metres), ", ")
    ));
    let kept = candidate.landmarks_kept(store.document());
    lines.push(format!(
        "Fountain {} at {} m",
        if kept { "kept" } else { "moved" },
        triple(fountain_at, ", ")
    ));
    if !kept {
        return Err("the fountain moved".into());
    }
    Ok(format!(
        "{TITLE}: {} objects generated around the Fountain, 1 recipe refused and repaired, {EDITED} moved by hand",
        candidate.objects.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The showcase end to end, the card's check among it.
    #[test]
    fn a_scene_is_generated_around_the_fountain_and_edited_by_hand() {
        let (status, lines) = showcase();
        assert_eq!(
            status,
            "Generate a scene: 6 objects generated around the Fountain, 1 recipe refused and repaired, bench-2 moved by hand",
            "{lines:?}"
        );
        let expected = [
            "Target · Square 24 × 8 × 24 m · keeps the Fountain at 12, 0, 12 m",
            "Refused · attempt 1: line 2: `tower` is not a permitted asset",
            "Refused · attempt 1: line 3: unsupported operation `explode`",
            "Refused · attempt 1: line 4: unsupported relation `hanging`",
            "Kiosk kiosk-1 · at 12, 0, 23 m · 3 × 3 × 2 m · on the floor · generated, estimated · step 2",
            "Bench bench-1 · at 16, 0, 12 m · 2 × 0.9 × 0.6 m · on the floor · generated, estimated · step 3",
            "Lantern lantern-1 · at 12, 3, 23 m · 0.4 × 0.8 × 0.4 m · on kiosk-1 · generated, estimated · step 7",
            "Settled · 5 on the floor · 1 stacked",
            "Preview · 6 objects over the held revision · the document unchanged · Fountain kept",
            "Adopted · 6 receipts · entries 1 to 6 · Fiote for Local operator",
            "Entry 7 · Local operator · moved bench-2 to 19, 0, 14 m by hand",
            "Fountain kept at 12, 0, 12 m",
        ];
        for line in expected {
            assert!(lines.iter().any(|l| l == line), "{line} in {lines:?}");
        }
    }
}
