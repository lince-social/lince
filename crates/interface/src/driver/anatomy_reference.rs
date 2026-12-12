//! The Laboratory's anatomical reference (Workspace stage 040): a named structure found in two
//! views of stage 038's rigged arm, annotated with source- and pose-linked notes, the detail
//! hidden, and the notes reopened and recovered; the uncovered hand and an ambiguous point shown
//! as such.
//!
//! The reference is `lince_world::anatomy`'s fixture pack: a small rights-clear region generated
//! in code (humerus, biceps, triceps, radius, ulna; the hand declared not covered). No anatomical
//! dataset is downloaded or read. The annotations are written to a scratch directory and read
//! back from it; nothing is kept after the run.

pub(crate) mod local;
use std::path::Path;

use lince_world::anatomy::{
    self, Correspondence, Coverage, Recovery, Reference, Refused, Target, View,
};
use lince_world::math::Vec3;
use lince_world::skin::fixture::{self, BEND_AXIS, ELBOW, WRIST};
use lince_world::skin::{Pose, Rig};

/// The panel's button.
pub const TITLE: &str = "Anatomy reference";
/// The status when the run fails to start.
pub const NO_DIRECTORY: &str = "Anatomy reference: no scratch directory could be made.";

const STRUCTURE: &str = "Biceps brachii";

fn number(v: f32) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

fn point(p: Vec3) -> String {
    format!("{}, {}, {}", number(p.x), number(p.y), number(p.z))
}

fn bent(rig: &Rig, degrees: f32) -> Pose {
    let mut pose = Pose::rest(rig.len());
    pose.set_bend(usize::from(ELBOW), BEND_AXIS, degrees);
    pose
}

/// The bench: the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    let mut lines = Vec::new();
    let dir = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(_) => return (NO_DIRECTORY.into(), lines),
    };
    match run(dir.path(), &mut lines) {
        Ok(status) => (status, lines),
        Err(e) => (format!("{TITLE}: {e}"), lines),
    }
}

fn run(dir: &Path, lines: &mut Vec<String>) -> Result<String, String> {
    let rig = fixture::rig();
    let text = anatomy::pack_text();
    let mut reference = Reference::open(&text).map_err(|e| e.to_string())?;
    let h = &reference.header;
    lines.push(format!("Pack · {} {} · {}", h.id, h.version, h.rights));
    lines.push(format!(
        "Coverage · {}",
        h.regions
            .iter()
            .map(|r| format!(
                "{} {}",
                r.name,
                if r.covered { "covered" } else { "not covered" }
            ))
            .collect::<Vec<_>>()
            .join(" · ")
    ));
    let pose = bent(&rig, 45.0);
    let hidden = matches!(
        reference.locate(&rig, &pose, View::Side, STRUCTURE),
        Err(Refused::Hidden)
    );
    reference.show().map_err(|e| e.to_string())?;
    lines.push(format!(
        "Detail · {} until asked for, then read and checked against revision {}",
        if hidden { "hidden" } else { "loaded" },
        reference.header.detail.short()
    ));

    // Found in two views.
    let id = reference
        .find(STRUCTURE)
        .map(|s| s.id.clone())
        .ok_or("the pack names no biceps")?;
    let mut views = 0;
    for view in [View::Side, View::Top] {
        let found = reference
            .locate(&rig, &pose, view, STRUCTURE)
            .map_err(|e| e.to_string())?;
        let picked = reference
            .pick(&rig, &pose, view, found.middle)
            .map_err(|e| e.to_string())?
            .ok_or("nothing at the structure's middle")?;
        if picked.front == id && found.behind.is_none() {
            views += 1;
        }
        lines.push(format!(
            "{} view · {STRUCTURE} ({}) in front at {}, {}{}",
            match view {
                View::Side => "Side",
                View::Top => "Top",
            },
            picked.front,
            number(found.middle[0]),
            number(found.middle[1]),
            if picked.behind.is_empty() {
                String::new()
            } else {
                format!(" · behind it {}", picked.behind.join(", "))
            }
        ));
    }

    // Annotated: the structure, an ambiguous point with a choice, the uncovered hand.
    let biceps = reference
        .annotate(
            &rig,
            &pose,
            &Target::Structure(STRUCTURE.into()),
            None,
            "tender after lifting",
            true,
        )
        .map_err(|e| e.to_string())?
        .clone();
    lines.push(format!(
        "Annotation {} · {} {STRUCTURE} · {} frame at {} m · covered · private",
        biceps.id,
        id,
        biceps.joint,
        point(biceps.anchor)
    ));
    let elbow = rig.world(&pose)[usize::from(ELBOW)];
    let between = elbow.apply(Vec3::new(0.12, 0.0, 0.0));
    match reference.annotate(&rig, &pose, &Target::Point(between), None, "", false) {
        Err(why @ Refused::Ambiguous(_)) => lines.push(format!("Ambiguous · {why}")),
        Err(why) => return Err(why.to_string()),
        Ok(_) => return Err("an ambiguous point was annotated without a choice".into()),
    }
    let ulna = reference
        .annotate(
            &rig,
            &pose,
            &Target::Point(between),
            Some("S05"),
            "the ulna",
            false,
        )
        .map_err(|e| e.to_string())?
        .clone();
    lines.push(format!(
        "Annotation {} · {} chosen · {} frame at {} m · covered",
        ulna.id,
        ulna.structure.as_deref().unwrap_or("-"),
        ulna.joint,
        point(ulna.anchor)
    ));
    let thumb = rig.world(&pose)[usize::from(WRIST)].apply(Vec3::new(0.11, 0.024, 0.0));
    if let Ok(Correspondence::Missing(Some(region))) = reference.correspond(&rig, &pose, thumb) {
        lines.push(format!("Missing · the {region} is not covered by the pack"));
    }
    let hand = reference
        .annotate(
            &rig,
            &pose,
            &Target::Point(thumb),
            None,
            "stiff thumb",
            false,
        )
        .map_err(|e| e.to_string())?
        .clone();
    lines.push(format!(
        "Annotation {} · no structure · {} frame · coverage {}",
        hand.id,
        hand.joint,
        match hand.coverage {
            Coverage::Covered => "covered",
            Coverage::Missing => "missing",
        }
    ));

    // The detail hidden: the notes stay and follow the pose.
    reference.hide();
    let straight = bent(&rig, 90.0);
    let at = reference
        .place(&rig, &straight, &ulna)
        .map_err(|e| e.to_string())?;
    lines.push(format!(
        "Detail hidden · {} annotations kept · the ulna note at {} m with the elbow at 90°",
        reference.annotations().len(),
        point(at)
    ));

    // Reopened from disk and recovered.
    let file = dir.join("annotations");
    std::fs::write(&file, anatomy::annotations_text(reference.annotations()))
        .map_err(|e| e.to_string())?;
    let read = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let notes = anatomy::read_annotations(&read).map_err(|e| e.to_string())?;
    let mut reopened = Reference::open(&text).map_err(|e| e.to_string())?;
    reopened.restore(notes);
    let recovered = reopened
        .annotations()
        .iter()
        .filter(|a| reopened.recover(&rig, a) == Recovery::Recovered)
        .count();
    let withheld = reopened
        .context(false)
        .iter()
        .any(|l| l.ends_with("private note withheld"));
    lines.push(format!(
        "Reopened · {recovered} of {} annotations recovered · Fiote's context {}",
        reopened.annotations().len(),
        if withheld {
            "withholds the private note"
        } else {
            "shows every note"
        }
    ));
    Ok(format!(
        "{TITLE}: {STRUCTURE} found in {views} views, {recovered} annotations recovered after the detail was hidden, the hand shown as missing"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bench end to end, the card's check among it.
    #[test]
    fn the_bench_finds_annotates_hides_and_recovers() {
        let (status, lines) = bench();
        assert_eq!(
            status,
            "Anatomy reference: Biceps brachii found in 2 views, 3 annotations recovered after the detail was hidden, the hand shown as missing",
            "{lines:?}"
        );
        let expected = [
            "Coverage · upper-arm covered · forearm covered · hand not covered",
            "Side view · Biceps brachii (S02) in front at 0.16, 0.022",
            "Top view · Biceps brachii (S02) in front at 0.16, 0 · behind it S01, S03",
            "Annotation 1 · S02 Biceps brachii · Shoulder frame at 0.16, 0.022, 0 m · covered · private",
            "Ambiguous · the point is as near S04 and S05: choose one",
            "Annotation 2 · S05 chosen · Elbow frame at 0.12, 0, 0 m · covered",
            "Missing · the hand is not covered by the pack",
            "Annotation 3 · no structure · Wrist frame · coverage missing",
            "Reopened · 3 of 3 annotations recovered · Fiote's context withholds the private note",
        ];
        for line in expected {
            assert!(lines.iter().any(|l| l == line), "{line} in {lines:?}");
        }
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Detail · hidden until asked for"))
        );
    }
}
