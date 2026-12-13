//! The Laboratory's character detail (Workspace stage 042): a low-detail occurrence of stage
//! 038's arm walks (stage 039's clip) while another viewer inspects its anatomy (stage 040's pack,
//! generated in code); the detailed view closes and what it releases is measured; the edited pose
//! and the annotation are recovered after a reopen.
//!
//! `lince_world::character` with three viewers: the owner (control, anatomy, private notes), an
//! inspector (anatomy, no control, no private notes) and a visitor (neither). No dataset is read
//! and nothing is kept: the pose and the notes are written to a scratch directory and read back.

use std::path::Path;

use lince_wire::stepping::SECOND;
use lince_world::anatomy::{self, Recovery, Target};
use lince_world::character::{
    self, Appearance, Calculation, Character, Coverage, Grant, Payload, Profile, Refusal,
};
use lince_world::motion;
use lince_world::skin::Pose;
use lince_world::skin::fixture::{BEND_AXIS, ELBOW};

/// The panel's button.
pub const TITLE: &str = "Character detail";

const WALKER: &str = "Walker";
const INSPECTOR: &str = "Inspector";
const VISITOR: &str = "Visitor";

/// The bench: the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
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

fn run(dir: &Path, lines: &mut Vec<String>) -> Result<String, String> {
    let fail = |e: Refusal| e.to_string();
    let mut c = Character::fixture(WALKER).map_err(fail)?;
    for (name, anatomy, private, control) in [
        (WALKER, true, true, true),
        (INSPECTOR, true, false, false),
        (VISITOR, false, false, false),
    ] {
        c.add_viewer(
            name,
            Grant {
                anatomy,
                private,
                control,
            },
        )
        .map_err(fail)?;
    }
    lines.push(format!(
        "Character · arm of {} joints · {} vertices · {} B a skinned vertex · owned by {WALKER}",
        c.rig.len(),
        c.budget.vertices,
        c.budget.gpu_per_vertex()
    ));

    let low_walk = Profile {
        coverage: Coverage::Surface,
        appearance: Appearance::Low,
        calculation: Calculation::Kinematic,
    };
    let walking = c.open(WALKER, low_walk, 3.0).map_err(fail)?;
    lines.push(format!(
        "{WALKER}'s view · surface, low proxy, kinematic at 3 m · {} B resident",
        c.slabs.resident_bytes()
    ));
    c.control(WALKER, motion::fixture::WALK).map_err(fail)?;

    let anatomy_view = Profile {
        coverage: Coverage::Anatomy,
        appearance: Appearance::High,
        calculation: Calculation::None,
    };
    let inspecting = c.open(INSPECTOR, anatomy_view, 1.0).map_err(fail)?;
    lines.push(format!(
        "{INSPECTOR}'s view · anatomy, full surface, no calculation at 1 m · {} of {} slots · {} B resident",
        character::SLOTS - c.slabs.free(),
        character::SLOTS,
        c.slabs.resident_bytes()
    ));
    let denied = c
        .open(VISITOR, anatomy_view, 10.0)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_else(|| "allowed".into());
    let visiting = c
        .open(
            VISITOR,
            Profile {
                calculation: Calculation::None,
                ..low_walk
            },
            10.0,
        )
        .map_err(fail)?;
    lines.push(format!(
        "{VISITOR} · anatomy {denied} · the low proxy shared, {} demands",
        c.slabs.demand(Payload::LowProxy)
    ));
    let control = c
        .control(INSPECTOR, motion::fixture::IDLE)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_else(|| "allowed".into());
    lines.push(format!("Control · {INSPECTOR} {control}"));

    c.advance(SECOND);
    let found = c.inspect(inspecting, "Biceps brachii").map_err(fail)?;
    lines.push(format!(
        "Walked 1 s · {} updates · Biceps brachii found by the {INSPECTOR} on the walking pose{}",
        c.updates(),
        if found.behind.is_none() {
            ", in front"
        } else {
            ", behind another structure"
        }
    ));

    let mut held = Pose::rest(c.rig.len());
    held.set_bend(usize::from(ELBOW), BEND_AXIS, 60.0);
    let note = c
        .annotate(
            WALKER,
            &held,
            &Target::Structure("Radius".into()),
            "ache at 60 degrees",
            true,
        )
        .map_err(fail)?;
    let withheld = c
        .context(INSPECTOR)
        .map_err(fail)?
        .iter()
        .any(|l| l.ends_with("private note withheld"));
    lines.push(format!(
        "Annotation {} · {} on the edited pose, elbow at 60° · private · the {INSPECTOR}'s context {}",
        note.id,
        note.structure.as_deref().unwrap_or("-"),
        if withheld { "withholds it" } else { "shows it" }
    ));

    let updates = c.updates();
    let released = c.close(inspecting).map_err(fail)?;
    lines.push(format!(
        "Closed the {INSPECTOR}'s view · anatomy detail {} · {} slots released · {} B resident · {} B released",
        if released.detail { "hidden" } else { "kept" },
        released.slots,
        c.slabs.resident_bytes(),
        released.bytes
    ));
    c.advance(SECOND + SECOND / 2);
    lines.push(format!(
        "Walked on to 1.5 s · {} more updates at the low detail",
        c.updates().saturating_sub(updates)
    ));

    let pose_file = dir.join("pose");
    let notes_file = dir.join("annotations");
    std::fs::write(&pose_file, character::pose_text(&c.rig, &held)).map_err(|e| e.to_string())?;
    std::fs::write(
        &notes_file,
        anatomy::annotations_text(c.reference.annotations()),
    )
    .map_err(|e| e.to_string())?;
    let (_, pose) =
        character::read_pose(&std::fs::read_to_string(&pose_file).map_err(|e| e.to_string())?)
            .map_err(fail)?;
    let notes = anatomy::read_annotations(
        &std::fs::read_to_string(&notes_file).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut reopened = Character::fixture(WALKER).map_err(fail)?;
    reopened.reference.restore(notes);
    let recovered = reopened
        .reference
        .annotations()
        .iter()
        .filter(|a| reopened.reference.recover(&reopened.rig, a) == Recovery::Recovered)
        .count();
    lines.push(format!(
        "Reopened · edited pose {} · {recovered} of {} annotations recovered",
        if pose == held { "recovered" } else { "changed" },
        reopened.reference.annotations().len()
    ));

    // Re-resolve both grants on the restored character. A recovered structure alone
    // says nothing about the joint-local anchor, the saved pose or disclosure.
    for (name, private) in [(WALKER, true), (INSPECTOR, false)] {
        reopened
            .add_viewer(
                name,
                Grant {
                    anatomy: true,
                    private,
                    control: name == WALKER,
                },
            )
            .map_err(fail)?;
    }
    let owner = reopened.context(WALKER).map_err(fail)?;
    let limited = reopened.context(INSPECTOR).map_err(fail)?;
    if reopened.reference.annotations() != std::slice::from_ref(&note)
        || !note.private
        || !owner.iter().any(|line| line.ends_with(&note.note))
        || !limited.iter().any(|line| line == "private note withheld")
        || limited.iter().any(|line| line.contains(&note.note))
    {
        return Err("The reopened annotation or its disclosure changed.".into());
    }
    lines.push(
        "Reopened · same joint, anchor and pose · Walker sees the note · Inspector withheld".into(),
    );

    let one = c.budgets(1).map_err(fail)?;
    let ten = c.budgets(10).map_err(fail)?;
    lines.push(format!(
        "Budgets · {} B a skinned vertex · {} joints · {} of {} at the full rate; at ten times, {} of {}",
        one.bytes_per_vertex,
        one.joints,
        one.full_rate,
        one.occurrences,
        ten.full_rate,
        ten.occurrences
    ));
    c.close(visiting).map_err(fail)?;
    c.close(walking).map_err(fail)?;
    Ok(format!(
        "{TITLE}: the walker kept walking while its anatomy was inspected; {} B released on closing; the pose and {recovered} annotation recovered",
        released.bytes
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bench end to end, the card's check among it.
    #[test]
    fn the_bench_walks_inspects_releases_and_recovers() {
        let (status, lines) = bench();
        assert!(
            status.starts_with(
                "Character detail: the walker kept walking while its anatomy was inspected; "
            ),
            "{status} {lines:?}"
        );
        assert!(status.ends_with("B released on closing; the pose and 1 annotation recovered"));
        let expected = [
            "Character · arm of 5 joints · 152 vertices · 44 B a skinned vertex · owned by Walker",
            "Walker's view · surface, low proxy, kinematic at 3 m · 1376 B resident",
            "Visitor · anatomy denied: this viewer may not see the anatomy · the low proxy shared, 2 demands",
            "Control · Inspector denied: seeing the character gives no control of it",
            "Annotation 1 · S04 on the edited pose, elbow at 60° · private · the Inspector's context withholds it",
            "Reopened · edited pose recovered · 1 of 1 annotations recovered",
            "Reopened · same joint, anchor and pose · Walker sees the note · Inspector withheld",
            "Budgets · 44 B a skinned vertex · 5 joints · 1 of 1 at the full rate; at ten times, 5 of 10",
        ];
        for line in expected {
            assert!(lines.iter().any(|l| l == line), "{line} in {lines:?}");
        }
        assert!(lines.iter().any(|l| l.starts_with(
            "Closed the Inspector's view · anatomy detail hidden · 2 slots released · 1376 B resident · "
        )));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Walked 1 s · ") && l.ends_with(", in front"))
        );
    }
}
