//! The Laboratory's scale entry bench (Workspace stage 044): Enter, Surroundings and Back over
//! the declared, permitted views of the Showoff room (`crate::tour::showoff`: the room, the
//! bracket assembly and its screw, a lamp, a private safe and an archive shelf not available
//! offline) through `lince_world::scale::navigation`. One view enters the assembly and its screw
//! and returns to each prior subject with its framing; the screw has no declared interior; the
//! private safe and the offline shelf are refused; an entry during an edit is refused; with
//! reduced motion the change is immediate; the screw's source is revoked while it is shown and
//! the view recovers at the assembly, the revoked view gone from its history.

use lince_world::scale::navigation::{Change, Failure, Navigation, ViewId};

use crate::tour::{Atlas, showoff, view};

/// The panel's button that runs the bench.
pub const BENCH: &str = "Enter and return";

const ROOM: u64 = 0;
const ASSEMBLY: u64 = 1;
const SCREW: u64 = 2;
const LAMP: u64 = 3;
const SAFE: u64 = 4;
const SHELF: u64 = 5;

/// "Bracket screw (view 2)": where a view is, by name and framing.
fn at(atlas: &Atlas, v: Option<ViewId>) -> String {
    v.map_or_else(
        || "nowhere".to_owned(),
        |v| format!("{} (view {})", atlas.name(v.context), v.context),
    )
}

fn why(f: Failure) -> &'static str {
    match f {
        Failure::NoCurrentView => "no current view",
        Failure::NoDeclaredInterior => "no declared interior",
        Failure::NoSurroundings => "no surroundings",
        Failure::NoHistory => "no history",
        Failure::Unavailable => "not available to this viewer",
        Failure::Editing => "an edit is active",
    }
}

/// One line for a command's outcome and where the view is after it.
fn said(atlas: &Atlas, what: &str, r: Result<Change, Failure>, nav: &Navigation) -> String {
    let outcome = match r {
        Ok(c) if c.immediate => "moved at once".to_owned(),
        Ok(_) => "moved with a scale transition".to_owned(),
        Err(f) => format!("refused: {}", why(f)),
    };
    format!("{what} · {outcome} · at {}", at(atlas, nav.current()))
}

fn run() -> Result<(String, Vec<String>), String> {
    let mut atlas = showoff();
    let mut nav =
        Navigation::new(view(ROOM), &atlas).map_err(|f| format!("the room is {}", why(f)))?;
    let mut lines = vec![format!("Start · at {}", at(&atlas, nav.current()))];

    let r = nav.enter(view(ASSEMBLY), &atlas, false, false);
    lines.push(said(&atlas, "Enter Bracket assembly", r, &nav));
    let r = nav.enter(view(SCREW), &atlas, false, false);
    lines.push(said(&atlas, "Enter Bracket screw", r, &nav));
    let r = nav.enter(view(LAMP), &atlas, false, false);
    lines.push(said(&atlas, "Enter Lamp from the screw", r, &nav));
    let r = nav.back(&atlas, false, false);
    lines.push(said(&atlas, "Back", r, &nav));
    let r = nav.back(&atlas, false, false);
    lines.push(said(&atlas, "Back", r, &nav));
    let r = nav.back(&atlas, false, false);
    lines.push(said(&atlas, "Back", r, &nav));
    let r = nav.enter(view(SAFE), &atlas, false, false);
    lines.push(said(&atlas, "Enter the private safe", r, &nav));
    let r = nav.enter(view(SHELF), &atlas, false, false);
    lines.push(said(&atlas, "Enter the archive shelf (offline)", r, &nav));
    let r = nav.enter(view(ASSEMBLY), &atlas, false, true);
    lines.push(said(
        &atlas,
        "Enter Bracket assembly while editing",
        r,
        &nav,
    ));
    let r = nav.enter(view(ASSEMBLY), &atlas, true, false);
    lines.push(said(
        &atlas,
        "Enter Bracket assembly with reduced motion",
        r,
        &nav,
    ));
    let r = nav.surroundings(&atlas, false, false);
    lines.push(said(&atlas, "Surroundings", r, &nav));
    let r = nav.surroundings(&atlas, false, false);
    lines.push(said(&atlas, "Surroundings", r, &nav));
    let prefetched: Vec<&str> = nav
        .prefetch(
            &atlas,
            &[SAFE, SCREW, ASSEMBLY, SHELF, LAMP, ASSEMBLY].map(view),
        )
        .iter()
        .map(|v| atlas.name(v.context))
        .collect();
    lines.push(format!(
        "Prefetch from {} · {} (declared, permitted neighbours, at most two)",
        at(&atlas, nav.current()),
        prefetched.join(", ")
    ));

    // The screw's source revoked while it is shown: recovered at the prior subject.
    nav.enter(view(ASSEMBLY), &atlas, true, false)
        .map_err(|f| why(f).to_owned())?;
    nav.enter(view(SCREW), &atlas, true, false)
        .map_err(|f| why(f).to_owned())?;
    atlas.revoked.push(SCREW);
    let recovered = nav.recover(&atlas, Some(view(ROOM)));
    lines.push(format!(
        "Bracket screw revoked while shown · recovered at {}",
        at(&atlas, recovered)
    ));
    let r = nav.back(&atlas, false, false);
    lines.push(said(&atlas, "Back", r, &nav));
    let r = nav.back(&atlas, false, false);
    lines.push(said(&atlas, "Back", r, &nav));
    let r = nav.back(&atlas, false, false);
    lines.push(said(&atlas, "Back", r, &nav));

    let status = format!(
        "Enter and return: back at {} after entering, returning, refusals and a revocation",
        at(&atlas, nav.current())
    );
    Ok((status, lines))
}

/// "Enter and return": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    run().unwrap_or_else(|e| (format!("Enter and return: {e}"), Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_enters_returns_and_recovers() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Enter and return: back at Showoff room (view 0) after entering, returning, refusals and a revocation"
        );
        assert_eq!(
            lines,
            [
                "Start · at Showoff room (view 0)",
                "Enter Bracket assembly · moved with a scale transition · at Bracket assembly (view 1)",
                "Enter Bracket screw · moved with a scale transition · at Bracket screw (view 2)",
                "Enter Lamp from the screw · refused: no declared interior · at Bracket screw (view 2)",
                "Back · moved with a scale transition · at Bracket assembly (view 1)",
                "Back · moved with a scale transition · at Showoff room (view 0)",
                "Back · refused: no history · at Showoff room (view 0)",
                "Enter the private safe · refused: not available to this viewer · at Showoff room (view 0)",
                "Enter the archive shelf (offline) · refused: not available to this viewer · at Showoff room (view 0)",
                "Enter Bracket assembly while editing · refused: an edit is active · at Showoff room (view 0)",
                "Enter Bracket assembly with reduced motion · moved at once · at Bracket assembly (view 1)",
                "Surroundings · moved with a scale transition · at Showoff room (view 0)",
                "Surroundings · refused: no surroundings · at Showoff room (view 0)",
                "Prefetch from Showoff room (view 0) · Bracket assembly, Lamp (declared, permitted neighbours, at most two)",
                "Bracket screw revoked while shown · recovered at Bracket assembly (view 1)",
                "Back · moved with a scale transition · at Showoff room (view 0)",
                "Back · moved with a scale transition · at Bracket assembly (view 1)",
                "Back · moved with a scale transition · at Showoff room (view 0)",
            ]
        );
    }
}
