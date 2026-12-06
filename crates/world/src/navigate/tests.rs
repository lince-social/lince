//! Stage 035's completion check: the supplied character walked through the room while a second
//! participant observes; the local camera, the movement owner and the remote presence stay apart.

use super::*;
use lince_scene::doc::{Coordinate, Pose};

const ANA: Participant = Participant(1);
const BEN: Participant = Participant(2);
const DT: f32 = 0.1;

fn setup() -> (Document, [SlotId; 2], Room, Navigation) {
    let (doc, copies) = character::starter_character();
    let anchors = Anchors::of_starter(&doc).expect("the starter's anchors");
    (
        doc,
        copies,
        Room::starter(),
        Navigation::new(anchors, STARTER_LIMITS),
    )
}

#[test]
fn the_starter_declares_its_eye_and_forward() {
    let (doc, ..) = setup();
    let a = Anchors::of_starter(&doc).unwrap();
    assert!((a.eye - 1.6).abs() < 1e-6, "{a:?}");
    assert!(
        a.forward[0].abs() < 1e-6 && (a.forward[1] - 1.0).abs() < 1e-6,
        "{a:?}"
    );
    assert_eq!((a.up, a.foot), (Vec3::Z, 0.0));
    assert!(Anchors::of_starter(&Document::new()).is_none());
}

#[test]
fn walking_through_the_room_keeps_camera_owner_and_presence_apart() {
    let (doc, [copy, other], room, mut nav) = setup();
    let start = nav.claim(&doc, &room, ANA, copy).expect("claimed");
    assert_eq!(start.support, Support::Standing);
    assert!((start.heading - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert!(start.feet.z.abs() < 0.05, "{:?}", start.feet);
    // The observer may neither take nor move nor release it.
    assert_eq!(
        nav.claim(&doc, &room, BEN, copy),
        Err(Refused::NotOwner { owner: ANA })
    );
    assert_eq!(
        nav.drive(
            &room,
            BEN,
            copy,
            Intent {
                forward: 1.0,
                ..Intent::default()
            },
            DT
        ),
        Err(Refused::NotOwner { owner: ANA })
    );
    assert_eq!(
        nav.release(BEN, copy),
        Err(Refused::NotOwner { owner: ANA })
    );
    assert_eq!(
        nav.drive(&room, ANA, other, Intent::default(), DT),
        Err(Refused::Unclaimed)
    );

    // Each participant's own camera.
    let mut ana_view = View::new(
        Mode::ThirdPerson {
            distance: 3.0,
            height: 0.5,
        },
        Vec3::ZERO,
        Vec3::Y,
    );
    let ben_view = View::new(
        Mode::Fly,
        Vec3::new(2.5, -2.5, 3.0),
        Vec3::new(-0.5, 1.0, -0.5),
    );
    let ben_before = ben_view;
    ana_view.follow(&room, &start, nav.anchors());
    assert!(!ana_view.obstructed);
    assert!((ana_view.at.y - (-3.0)).abs() < 1e-4, "{:?}", ana_view.at);

    // Ana walks forward through the doorway and over the step; Ben gets her presence.
    let mut ben = Remote::default();
    let mut highest = 0.0f32;
    let mut sent = 0;
    for _ in 0..40 {
        let body = nav
            .drive(
                &room,
                ANA,
                copy,
                Intent {
                    forward: 1.0,
                    ..Intent::default()
                },
                DT,
            )
            .expect("driven");
        assert_ne!(body.support, Support::Missing);
        highest = highest.max(body.feet.z);
        ana_view.follow(&room, &body, nav.anchors());
        let update = nav.presence(copy).expect("owned").encode();
        assert_eq!(update.len(), Presence::BYTES);
        assert!(ben.apply(&update));
        sent += 1;
    }
    let body = *nav.body(copy).unwrap();
    assert!(
        body.feet.y > 5.0,
        "walked through the doorway and past the step: {:?}",
        body.feet
    );
    assert!(body.feet.x.abs() < 0.05);
    assert!(
        (highest - 0.2).abs() < 0.05,
        "it climbed the 0.2 m step: {highest}"
    );
    assert_eq!(body.support, Support::Standing);
    assert!(body.presentation().starts_with("walking"));
    // Ben sees where she is, through presence alone; his camera did not move.
    let seen = *ben.get(copy).expect("seen");
    assert_eq!(seen.feet, body.feet.to_array());
    assert_eq!((seen.owner, ben.applied), (ANA, sent));
    assert_eq!(ben_view, ben_before);
    // A repeated or older update is dropped; a damaged one too.
    let old = Presence { seq: 1, ..seen }.encode();
    assert!(!ben.apply(&old));
    assert!(!ben.apply(&[0u8; 7]));
    assert_eq!(ben.dropped, 2);
    // Ana switches her camera: her body and Ben's picture do not change.
    ana_view.switch(Mode::FirstPerson);
    ana_view.follow(&room, &body, nav.anchors());
    let eye = body.feet + Vec3::Z * 1.6;
    assert!((ana_view.at - eye).length() < 1e-5);
    assert_eq!(*nav.body(copy).unwrap(), body);
    assert_eq!(ben.get(copy).unwrap().seq, seen.seq);
    // Free fly moves her view only.
    ana_view.switch(Mode::Fly);
    ana_view.fly(Vec3::new(0.0, 0.0, 1.0));
    ana_view.follow(&room, &body, nav.anchors());
    assert!((ana_view.at - (eye + Vec3::Z)).length() < 1e-5);
    assert_eq!(*nav.body(copy).unwrap(), body);
    // No solver island was made for any of it (D05.6, DEX.2).
    assert_eq!(nav.solver_starts, 0);
}

#[test]
fn a_third_person_camera_stays_on_the_near_side_of_a_wall() {
    let (doc, _, room, _) = setup();
    let anchors = Anchors::of_starter(&doc).unwrap();
    let body = Body {
        occurrence: SlotId::generate(),
        feet: Vec3::new(2.0, 2.6, 0.0),
        heading: std::f32::consts::FRAC_PI_2,
        velocity: [0.0; 2],
        support: Support::Standing,
    };
    let mut view = View::new(
        Mode::ThirdPerson {
            distance: 3.0,
            height: 0.5,
        },
        Vec3::ZERO,
        Vec3::Y,
    );
    view.follow(&room, &body, &anchors);
    assert!(view.obstructed);
    assert!(view.at.y > 2.15 && view.at.y < 2.6, "{:?}", view.at);
}

#[test]
fn a_copy_off_the_floor_is_shown_unsupported_and_does_not_move() {
    let (mut doc, [_, other], room, mut nav) = setup();
    let far = [10.0, 10.0, 0.0].map(Coordinate::binary);
    if let Some(p) = doc.placements.get_mut(&other) {
        p.pose = Pose::at(far);
    }
    let body = nav.claim(&doc, &room, BEN, other).expect("claimed");
    assert_eq!(body.support, Support::Missing);
    let after = nav
        .drive(
            &room,
            BEN,
            other,
            Intent {
                forward: 1.0,
                ..Intent::default()
            },
            DT,
        )
        .unwrap();
    assert_eq!(after.feet, body.feet);
    assert_eq!(after.support, Support::Missing);
    // A placement that is not the character is not controlled.
    assert_eq!(
        nav.claim(&doc, &room, BEN, SlotId::generate()),
        Err(Refused::NotACharacter)
    );
}
