//! Stage 040's completion check on the fixture pack, generated in code over stage 038's fixture
//! arm: no anatomical dataset is read.

use super::*;
use crate::skin::fixture::{self, BEND_AXIS, ELBOW, SHOULDER, WRIST};

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).length() < 1e-5
}

fn bent(rig: &Rig, degrees: f32) -> Pose {
    let mut pose = Pose::rest(rig.len());
    pose.set_bend(usize::from(ELBOW), BEND_AXIS, degrees);
    pose
}

fn joint_world(rig: &Rig, pose: &Pose, joint: u16) -> Xform {
    rig.world(pose)[usize::from(joint)]
}

/// The card's check: the structure found in two views; annotations attached to a structure, to
/// an ambiguous point once a candidate is chosen, and to the uncovered hand with its coverage
/// missing; the detail hidden while the annotations follow the pose; reopened and recovered.
#[test]
fn a_structure_is_found_in_two_views_annotated_hidden_and_recovered() {
    let rig = fixture::rig();
    let mut reference = Reference::open(&pack_text()).expect("the pack's header");
    assert!(!reference.shown(), "the detail waits until it is asked for");
    assert_eq!(reference.header.id, FIXTURE_PACK);
    assert!(reference.header.rights.starts_with("CC0-1.0"));
    assert_eq!(reference.header.structures.len(), 5);
    assert!(
        reference
            .header
            .regions
            .iter()
            .any(|r| r.name == "hand" && !r.covered)
    );
    let pose = bent(&rig, 45.0);
    assert_eq!(
        reference.locate(&rig, &pose, View::Side, "Biceps brachii"),
        Err(Refused::Hidden)
    );
    reference.show().expect("the detail");

    // Found in two views: in front in both, and picked back at its middle.
    for view in [View::Side, View::Top] {
        let found = reference
            .locate(&rig, &pose, view, "Biceps brachii")
            .expect("located");
        assert_eq!(found.behind, None, "in front in the {} view", view.name());
        let picked = reference
            .pick(&rig, &pose, view, found.middle)
            .expect("picked")
            .expect("something there");
        assert_eq!(picked.front, "S02");
        if view == View::Top {
            assert_eq!(picked.behind, ["S01", "S03"], "humerus, then triceps");
        }
    }
    // The ulna is behind the radius from the side, and in front from above.
    let side = reference
        .locate(&rig, &pose, View::Side, "Ulna")
        .expect("located");
    assert_eq!(side.behind.as_deref(), Some("S04"));
    let top = reference
        .locate(&rig, &pose, View::Top, "Ulna")
        .expect("located");
    assert_eq!(top.behind, None);

    // Annotated on the structure, privately.
    let biceps = reference
        .annotate(
            &rig,
            &pose,
            &Target::Structure("Biceps brachii".into()),
            None,
            "tender after lifting",
            true,
        )
        .expect("annotated")
        .clone();
    assert_eq!(biceps.structure.as_deref(), Some("S02"));
    assert_eq!(biceps.joint, "Shoulder");
    assert!(close(biceps.anchor, Vec3::new(0.16, 0.022, 0.0)));
    assert_eq!(biceps.coverage, Coverage::Covered);
    assert_eq!(biceps.rig, rig.revision());
    assert_eq!(biceps.pose, pose.rotations);
    assert_eq!(biceps.detail, reference.header.detail);

    // A point between the radius and the ulna is ambiguous until one is chosen.
    let elbow = joint_world(&rig, &pose, ELBOW);
    let between = elbow.apply(Vec3::new(0.12, 0.0, 0.0));
    assert_eq!(
        reference.correspond(&rig, &pose, between),
        Ok(Correspondence::Ambiguous(vec!["S04".into(), "S05".into()]))
    );
    assert_eq!(
        reference
            .annotate(
                &rig,
                &pose,
                &Target::Point(between),
                None,
                "which bone?",
                false
            )
            .map(|a| a.id),
        Err(Refused::Ambiguous(vec!["S04".into(), "S05".into()]))
    );
    let ulna = reference
        .annotate(
            &rig,
            &pose,
            &Target::Point(between),
            Some("S05"),
            "the ulna",
            false,
        )
        .expect("annotated with a choice")
        .clone();
    assert_eq!(ulna.structure.as_deref(), Some("S05"));
    assert_eq!(ulna.joint, "Elbow");
    assert!(close(ulna.anchor, Vec3::new(0.12, 0.0, 0.0)));

    // The hand is not covered: the correspondence is missing, and so is the note's coverage.
    let thumb = joint_world(&rig, &pose, WRIST).apply(Vec3::new(0.11, 0.024, 0.0));
    assert_eq!(
        reference.correspond(&rig, &pose, thumb),
        Ok(Correspondence::Missing(Some("hand".into())))
    );
    let hand = reference
        .annotate(
            &rig,
            &pose,
            &Target::Point(thumb),
            None,
            "stiff thumb",
            false,
        )
        .expect("annotated, unsupported")
        .clone();
    assert_eq!(hand.structure, None);
    assert_eq!(hand.coverage, Coverage::Missing);
    assert_eq!(hand.joint, "Wrist");
    assert_eq!(
        reference.correspond(&rig, &pose, Vec3::new(0.15, 0.2, 0.0)),
        Ok(Correspondence::Missing(None)),
        "outside every declared region"
    );
    let empty = joint_world(&rig, &pose, ELBOW).apply(Vec3::new(0.12, 0.035, 0.0));
    assert_eq!(
        reference.correspond(&rig, &pose, empty),
        Ok(Correspondence::Outside("forearm".into()))
    );

    // The detail hidden: the annotations stay and follow the pose through their joints.
    reference.hide();
    assert_eq!(
        reference.locate(&rig, &pose, View::Top, "Ulna"),
        Err(Refused::Hidden)
    );
    assert_eq!(reference.annotations().len(), 3);
    let straight = bent(&rig, 90.0);
    let at = reference.place(&rig, &straight, &ulna).expect("placed");
    assert!(close(
        at,
        joint_world(&rig, &straight, ELBOW).apply(Vec3::new(0.12, 0.0, 0.0))
    ));
    let at = reference.place(&rig, &straight, &biceps).expect("placed");
    assert!(close(
        at,
        joint_world(&rig, &straight, SHOULDER).apply(biceps.anchor)
    ));

    // Reopened: read back the same, recovered against the same pack and rig.
    let text = annotations_text(reference.annotations());
    let read = read_annotations(&text).expect("read back");
    assert_eq!(read, reference.annotations());
    let mut reopened = Reference::open(&pack_text()).expect("reopened");
    reopened.restore(read);
    for a in reopened.annotations() {
        assert_eq!(reopened.recover(&rig, a), Recovery::Recovered);
    }
    let withheld = reopened.context(false);
    assert!(withheld.iter().any(|l| l == "private note withheld"));
    assert!(
        !withheld
            .iter()
            .any(|line| line.starts_with("annotation 1 ") || line.contains("tender after lifting"))
    );
    assert!(
        withheld
            .iter()
            .any(|l| l == "S02 Biceps brachii · muscle · controls Shoulder, Elbow")
    );
    assert!(withheld.iter().any(|l| l == "region hand · not covered"));
    assert!(
        reopened
            .context(true)
            .iter()
            .any(|l| l == "annotation 1 on S02 · tender after lifting")
    );
    reopened.show().expect("the detail again");
    assert!(reopened.locate(&rig, &pose, View::Side, "S02").is_ok());
    let next = reopened
        .annotate(
            &rig,
            &pose,
            &Target::Structure("S01".into()),
            None,
            "",
            false,
        )
        .expect("annotated after the reopen");
    assert_eq!(next.id, 4, "numbered after the restored ones");

    // Another pack version without the ulna, and a rig of another revision.
    let changed = pack_text()
        .replace(
            "pack lince-upper-limb-reference 1",
            "pack lince-upper-limb-reference 2",
        )
        .lines()
        .filter(|l| !l.contains("S05"))
        .collect::<Vec<_>>()
        .join("\n");
    let other = Reference::open(&changed).expect("another version");
    assert_eq!(other.recover(&rig, &ulna), Recovery::StructureMissing);
    assert_eq!(other.recover(&rig, &biceps), Recovery::PackChanged);
    let longer = fixture::longer_forearm(&rig);
    assert_eq!(reopened.recover(&longer, &biceps), Recovery::RigChanged);
}

/// The pack pins its detail: a changed shape is refused when the detail is read; the mapping to
/// rig controls is explicit, partial and many-to-many; bad texts are refused at their line.
#[test]
fn the_pack_pins_its_detail_and_maps_structures_to_controls() {
    let text = pack_text();
    assert_eq!(text, pack_text(), "the same text each time");
    let tampered = text.replacen("0.008", "0.009", 1);
    let mut wrong = Reference::open(&tampered).expect("the header reads");
    assert_eq!(wrong.show(), Err(Refused::Detail));

    let reference = Reference::open(&text).expect("opened");
    let names = |joint: &str| -> Vec<String> {
        reference
            .moved_by(joint)
            .iter()
            .map(|s| s.id.clone())
            .collect()
    };
    assert_eq!(names("Elbow"), ["S01", "S02", "S03", "S04", "S05"]);
    assert_eq!(names("Wrist"), ["S04"]);
    assert!(names("Thumb").is_empty(), "the hand maps to nothing");
    assert_eq!(reference.find("radius").map(|s| s.id.as_str()), Some("S04"));
    assert_eq!(reference.find("S03").map(|s| s.kind), Some(Kind::Muscle));

    assert!(matches!(
        Reference::open("lince-anatomy 2\n"),
        Err(Refused::Text { line: 1, .. })
    ));
    assert!(matches!(
        Reference::open(&text.replace("structure S02 muscle", "structure S02 gland")),
        Err(Refused::Text { .. })
    ));
    assert!(matches!(
        read_annotations("lince-annotations 1\nnote 1 p 1 x\n"),
        Err(Refused::Text { line: 2, .. })
    ));
    let mut reference = reference;
    reference.show().expect("shown");
    let rig = fixture::rig();
    let pose = Pose::rest(rig.len());
    assert_eq!(
        reference
            .annotate(
                &rig,
                &pose,
                &Target::Structure("Deltoid".into()),
                None,
                "",
                false
            )
            .map(|a| a.id),
        Err(Refused::Unknown("Deltoid".into()))
    );
    assert_eq!(
        reference
            .annotate(
                &rig,
                &pose,
                &Target::Structure("S01".into()),
                None,
                "\u{7}",
                false
            )
            .map(|a| a.id),
        Err(Refused::Note)
    );
}
