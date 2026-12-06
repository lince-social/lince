//! The Laboratory's object trial bench (Workspace stage 048): play as a placement in a temporary
//! trial (`lince_world::possession::Trial`) over the bracket assembly document, whose two
//! placements are the shared assembly at the origin and 0.5 m along x. A trial drives the first
//! with a held input, loses focus (held input released, later events refused) and is discarded:
//! the accepted document and revision are unchanged and no operation is written. A second trial
//! drives the other placement and keeps its pose as one guarded move, which is applied and
//! undone. A third is revoked mid-trial: the held input clears, the old grant and a stale
//! generation are refused, a fresh grant moves only on new input, and a keep after the document
//! changed is refused as stale.

use lince_scene::doc::{DocOp, Document, Pose, bracket_assembly};
use lince_world::possession::{Failure, Fence, Trial};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Trial as an object";

/// The accepted revision the bench's document is at.
const REVISION: u64 = 2;

/// "(0.5, 1, 0) m": a pose's place in metres.
fn place(p: Pose) -> String {
    let [x, y, z] = p.metres().map(|v| (v * 1000.).round() / 1000.);
    format!("({x}, {y}, {z}) m")
}

fn why(f: Failure) -> &'static str {
    match f {
        Failure::Unavailable => "unavailable",
        Failure::Stale => "stale",
        Failure::Revoked => "revoked",
        Failure::QueueFull => "queue full",
        Failure::InvalidInput => "invalid input",
    }
}

fn outcome<T>(r: Result<T, Failure>) -> String {
    match r {
        Ok(_) => "accepted".to_owned(),
        Err(f) => format!("refused: {}", why(f)),
    }
}

fn run() -> Result<(String, Vec<String>), String> {
    let (mut doc, ids) = bracket_assembly();
    let accepted: Document = doc.clone();
    let failed = |f: Failure| why(f).to_owned();
    let mut lines = Vec::new();

    // Driven, focus lost, discarded: nothing written.
    let grant = Fence(1);
    let mut trial = Trial::start(&doc, REVISION, ids.first, grant).map_err(failed)?;
    trial.input(grant, 1, [1, 0, 0]).map_err(failed)?;
    let pose = trial.advance(2.).map_err(failed)?;
    lines.push(format!(
        "Trial on Bracket assembly 1 · held +x, advanced 2 m · proposed {} · document {}",
        place(pose),
        if doc == accepted {
            "unchanged"
        } else {
            "changed"
        }
    ));
    trial.release();
    let late = trial.input(grant, 2, [1, 0, 0]);
    let held = trial.advance(1.);
    lines.push(format!(
        "Focus released · a later input {} · advancing {} · pose {}",
        outcome(late),
        outcome(held),
        place(trial.pose())
    ));
    trial.discard();
    lines.push(format!(
        "Discarded · document {} at revision {REVISION} · no operation written",
        if doc == accepted {
            "equal to the accepted one"
        } else {
            "changed"
        }
    ));

    // Driven and kept: one guarded move, applied and undone.
    let mut trial = Trial::start(&doc, REVISION, ids.second, grant).map_err(failed)?;
    trial.input(grant, 1, [0, 1, 0]).map_err(failed)?;
    trial.advance(1.).map_err(failed)?;
    let kept = trial.keep(&doc, REVISION, grant).map_err(failed)?;
    let Some(op) = kept else {
        return Err("the kept trial wrote no move".into());
    };
    let line = match &op {
        DocOp::Move { from, to, .. } => format!(
            "Kept Bracket assembly 2 · one guarded move from {} to {}",
            place(*from),
            place(*to)
        ),
        _ => "Kept Bracket assembly 2 · an operation other than a move".to_owned(),
    };
    lines.push(line);
    let inverse = op.apply(&mut doc).map_err(|e| e.to_string())?;
    let moved = doc != accepted;
    inverse.apply(&mut doc).map_err(|e| e.to_string())?;
    lines.push(format!(
        "Applied ({}) and undone · document {}",
        if moved { "changed" } else { "unchanged" },
        if doc == accepted {
            "equal to the accepted one"
        } else {
            "changed"
        }
    ));

    // Revoked mid-trial: held input cleared, old grants refused.
    let mut trial = Trial::start(&doc, REVISION, ids.first, grant).map_err(failed)?;
    trial.input(grant, 1, [1, 0, 0]).map_err(failed)?;
    trial.advance(1.).map_err(failed)?;
    trial.release();
    let after = trial.advance(1.);
    let old = trial.resume(Fence(1));
    let fresh = trial.resume(Fence(2));
    let still = trial.advance(1.).map_err(failed)?;
    lines.push(format!(
        "Revoked mid-trial at {} · advancing {} · the old grant {} · grant 2 {} · held input cleared, still at {}",
        place(trial.pose()),
        outcome(after),
        outcome(old),
        outcome(fresh),
        place(still)
    ));
    let mut changed = doc.clone();
    if let Some(p) = changed.placements.get_mut(&ids.first) {
        p.pose.at.offset[2] = 0.25;
    }
    let stale = trial.keep(&changed, REVISION + 1, Fence(2));
    lines.push(format!(
        "Kept after the document changed · {}",
        outcome(stale)
    ));

    let status = if doc == accepted {
        "Trial as an object: discarded and undone trials left the accepted document as it was"
    } else {
        "Trial as an object: the accepted document changed"
    };
    Ok((status.to_owned(), lines))
}

/// "Trial as an object": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    run().unwrap_or_else(|e| (format!("Trial as an object: {e}"), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trials_discard_keep_and_revoke() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Trial as an object: discarded and undone trials left the accepted document as it was"
        );
        assert_eq!(
            lines,
            [
                "Trial on Bracket assembly 1 · held +x, advanced 2 m · proposed (2, 0, 0) m · document unchanged",
                "Focus released · a later input refused: revoked · advancing refused: revoked · pose (2, 0, 0) m",
                "Discarded · document equal to the accepted one at revision 2 · no operation written",
                "Kept Bracket assembly 2 · one guarded move from (0.5, 0, 0) m to (0.5, 1, 0) m",
                "Applied (changed) and undone · document equal to the accepted one",
                "Revoked mid-trial at (1, 0, 0) m · advancing refused: revoked · the old grant refused: stale · grant 2 accepted · held input cleared, still at (1, 0, 0) m",
                "Kept after the document changed · refused: stale",
            ]
        );
    }
}
