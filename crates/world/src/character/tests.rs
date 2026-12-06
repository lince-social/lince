//! Stage 042's completion check on the fixture arm, its clips and its anatomy pack generated in
//! code.

use lince_wire::stepping::SECOND;

use super::*;
use crate::anatomy::{Recovery, annotations_text, read_annotations};
use crate::skin::fixture::{BEND_AXIS, ELBOW};

const WALKER: &str = "Walker";
const INSPECTOR: &str = "Inspector";
const VISITOR: &str = "Visitor";

const LOW_WALK: Profile = Profile {
    coverage: Coverage::Surface,
    appearance: Appearance::Low,
    calculation: Calculation::Kinematic,
};
const ANATOMY: Profile = Profile {
    coverage: Coverage::Anatomy,
    appearance: Appearance::High,
    calculation: Calculation::None,
};

fn character() -> Character {
    let mut c = Character::fixture(WALKER).expect("the fixture character");
    c.add_viewer(
        WALKER,
        Grant {
            anatomy: true,
            private: true,
            control: true,
        },
    )
    .expect("walker");
    c.add_viewer(
        INSPECTOR,
        Grant {
            anatomy: true,
            private: false,
            control: false,
        },
    )
    .expect("inspector");
    c.add_viewer(
        VISITOR,
        Grant {
            anatomy: false,
            private: false,
            control: false,
        },
    )
    .expect("visitor");
    c
}

/// The card's check: a low-detail occurrence walks while another viewer inspects its anatomy;
/// the detailed view closes and its release is measured; the edited pose and the annotation are
/// recovered after a reopen.
#[test]
fn a_low_detail_walker_while_its_anatomy_is_inspected_then_released_and_recovered() {
    let mut c = character();
    let low = c.bytes(Payload::LowProxy);
    let high = c.bytes(Payload::Skinned);
    let anatomy = c.bytes(Payload::Anatomy);
    assert_eq!(low, 44 * LOW_VERTICES + 64 * 5);
    assert_eq!(high, 44 * 152 + 16 * 3 + 64 * 5);
    assert!(anatomy > 0);

    // The walker's own low-detail view, and its walk.
    let walking = c.open(WALKER, LOW_WALK, 3.0).expect("the walker's view");
    assert_eq!(c.slabs.resident_bytes(), low);
    assert!(!c.reference.shown(), "no anatomy is resident yet");
    assert_eq!(c.control(WALKER, motion::fixture::WALK), Ok(true));
    assert!(matches!(
        c.control(INSPECTOR, motion::fixture::IDLE),
        Err(Refusal::Denied(_))
    ));

    // Another viewer inspects the anatomy in full detail; a visitor may not, but shares the proxy.
    let inspecting = c
        .open(INSPECTOR, ANATOMY, 1.0)
        .expect("the inspector's view");
    assert!(c.reference.shown());
    assert_eq!(c.slabs.resident_bytes(), low + high + anatomy);
    assert_eq!(c.slabs.free(), SLOTS - 3);
    assert!(matches!(
        c.open(VISITOR, ANATOMY, 10.0),
        Err(Refusal::Denied(_))
    ));
    let visiting = c
        .open(
            VISITOR,
            Profile {
                calculation: Calculation::None,
                ..LOW_WALK
            },
            10.0,
        )
        .expect("the visitor's low view");
    assert_eq!(c.slabs.demand(Payload::LowProxy), 2);
    assert_eq!(
        c.slabs.resident_bytes(),
        low + high + anatomy,
        "no second copy"
    );
    assert!(matches!(c.context(VISITOR), Err(Refusal::Denied(_))));

    c.advance(SECOND);
    assert!(
        c.updates() >= 60,
        "kept at the full rate by the walker's view"
    );
    assert_ne!(c.pose(), Pose::rest(c.rig.len()), "walking");
    let found = c
        .inspect(inspecting, "Biceps brachii")
        .expect("found on the walking pose");
    assert_eq!(found.behind, None);
    assert!(matches!(
        c.inspect(walking, "Biceps brachii"),
        Err(Refusal::Denied(_))
    ));

    // The owner edits a pose and annotates it privately; the inspector's context withholds it.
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
        .expect("annotated");
    assert!(matches!(
        c.annotate(
            INSPECTOR,
            &held,
            &Target::Structure("Ulna".into()),
            "private?",
            true
        ),
        Err(Refusal::Denied(_))
    ));
    let told = c.context(INSPECTOR).expect("the inspector's context");
    assert!(told.iter().any(|l| l.ends_with("private note withheld")));
    assert!(
        c.context(WALKER)
            .expect("the owner's context")
            .iter()
            .any(|l| l.ends_with("ache at 60 degrees"))
    );

    // The detailed view closes: the skinned surface and the anatomy go, the proxy stays.
    let updates = c.updates();
    let released = c.close(inspecting).expect("closed");
    assert_eq!(
        released,
        Released {
            bytes: high + anatomy,
            slots: 2,
            detail: true,
        }
    );
    assert!(!c.reference.shown());
    assert_eq!(c.slabs.resident_bytes(), low);
    assert_eq!(c.slabs.free(), SLOTS - 1);
    assert_eq!(c.close(inspecting), Err(Refusal::Unknown));
    c.advance(SECOND + SECOND / 2);
    assert!(c.updates() >= updates + 30, "the walk goes on");
    let annotation_place = c.reference.place(&c.rig, &held, &note).expect("placed");
    assert!(annotation_place.is_finite());

    // Saved and reopened: the edited pose and the annotation.
    let dir = tempfile::tempdir().expect("temp dir");
    let pose_file = dir.path().join("pose");
    let notes_file = dir.path().join("annotations");
    std::fs::write(&pose_file, pose_text(&c.rig, &held)).expect("pose saved");
    std::fs::write(&notes_file, annotations_text(c.reference.annotations())).expect("notes saved");
    let (rig, pose) = read_pose(&std::fs::read_to_string(&pose_file).expect("pose read"))
        .expect("pose read back");
    assert_eq!(rig, c.rig.revision());
    assert_eq!(pose, held);
    let notes = read_annotations(&std::fs::read_to_string(&notes_file).expect("notes read"))
        .expect("notes read back");
    let mut reopened = Character::fixture(WALKER).expect("reopened");
    reopened.reference.restore(notes);
    let restored = reopened.reference.annotations();
    assert_eq!(restored, [note.clone()]);
    assert_eq!(
        reopened.reference.recover(&reopened.rig, &restored[0]),
        Recovery::Recovered
    );
    assert!(
        reopened
            .reference
            .place(&reopened.rig, &pose, &restored[0])
            .is_ok_and(|p| (p - annotation_place).length() < 1e-6)
    );

    c.close(visiting).expect("visitor gone");
    c.close(walking).expect("walker gone");
    assert_eq!(c.slabs.resident_bytes(), 0, "released on the last demand");
}

/// D11.10 and D05.5: the budgets on the fixture and at ten times its count; a full pool refuses
/// admission without a partial admission; independent choices give independent payloads.
#[test]
fn budgets_slab_admission_and_independent_choices() {
    let c = character();
    let one = c.budgets(1).expect("fixture budgets");
    assert_eq!(one.bytes_per_vertex, 44);
    assert_eq!(one.joints, 5);
    assert_eq!((one.occurrences, one.full_rate), (1, 1));
    let ten = c.budgets(10).expect("ten times");
    assert_eq!(ten.occurrences, 10);
    assert_eq!(
        ten.full_rate, 5,
        "0 to 20 m at the full rate, 25 to 45 m reduced"
    );
    assert!(one.all_per_vertex > 44.0);

    let mut slabs = Slabs::new(2, 100);
    assert_eq!(slabs.admit(Payload::LowProxy, 50), Ok(true));
    assert_eq!(slabs.admit(Payload::LowProxy, 50), Ok(false));
    assert_eq!(
        slabs.admit(Payload::Skinned, 101),
        Err(Refusal::Full(Payload::Skinned))
    );
    assert_eq!(slabs.admit(Payload::Skinned, 100), Ok(true));
    assert_eq!(
        slabs.admit(Payload::Anatomy, 10),
        Err(Refusal::Full(Payload::Anatomy))
    );
    assert_eq!(slabs.release(Payload::LowProxy), Some(0));
    assert_eq!(slabs.release(Payload::LowProxy), Some(50));
    assert_eq!(slabs.release(Payload::LowProxy), None);

    let profiles = [
        (Coverage::Surface, Appearance::Low, vec![Payload::LowProxy]),
        (Coverage::Surface, Appearance::High, vec![Payload::Skinned]),
        (
            Coverage::Anatomy,
            Appearance::Low,
            vec![Payload::LowProxy, Payload::Anatomy],
        ),
        (
            Coverage::Anatomy,
            Appearance::High,
            vec![Payload::Skinned, Payload::Anatomy],
        ),
    ];
    for (coverage, appearance, payloads) in profiles {
        for calculation in [Calculation::None, Calculation::Kinematic] {
            let p = Profile {
                coverage,
                appearance,
                calculation,
            };
            assert_eq!(p.payloads(), payloads);
        }
    }

    // A pool too small for the anatomy view refuses it whole.
    let mut small = character();
    small.slabs = Slabs::new(1, SLOT_BYTES);
    assert!(matches!(
        small.open(INSPECTOR, ANATOMY, 1.0),
        Err(Refusal::Full(Payload::Anatomy))
    ));
    assert_eq!(small.slabs.resident_bytes(), 0, "nothing half admitted");
    assert!(!small.reference.shown());
    assert!(read_pose("lince-pose 1\nrig nothing\n").is_err());
}
