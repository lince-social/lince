//! Workspace stage 043: Observe and Follow on ordinary selections, as pure tests (no Stage, no
//! GPU), in stage 023's room with stage 023's navigator. The subjects are
//! `navigate::observe::moving_box` (no viewpoint: the bounds anchor) going round `circuit`, and
//! `navigate::observe::lamp` (a declared viewpoint).
//!
//! The check: follow the moving box, release it and compare its source and pose with the initial
//! state; lose the subject, and lose access to it. Also: Observe from a declared viewpoint and
//! from the bounds anchor, object- and world-relative; an observed subject at rest moves nothing;
//! the navigation input is held while looking.

use std::collections::BTreeMap;

use lince_scene::doc::{Coordinate, Definition, DefinitionKind, Document, Placement, Pose};
use lince_scene::ids::{ObjectId, RevisionId, SlotId};
use lince_scene::model::Text;
use lince_stage::input::camera3d::CameraInput;
use lince_stage::stage::spatial::navigate::observe::{
    ABOVE, ACCESS_LOST, FOLLOW_RADII, FOLLOW_RISE, Look, LookRefusal, Observed, Orientation,
    SUBJECT_GONE, Sighting, Source, SubjectPose, anchor, circuit, lamp, lamp_pose, moving_box,
};
use lince_stage::stage::spatial::navigate::{Mode, Navigator, room};
use lince_wire::screen::command;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Vec3};

/// One frame at 60 Hz, ns.
const FRAME_NS: u64 = 16_666_667;

/// The angle between the camera's view and the direction to `at`.
fn off_axis(c: &Camera, at: DVec3) -> f64 {
    let to = (at - c.pos).as_vec3().normalize_or_zero();
    f64::from(c.forward().dot(to).clamp(-1.0, 1.0).acos())
}

/// A navigator flying at the room's start, looking at the item.
fn flying() -> Navigator {
    let start = room::START;
    let at = room::item().at;
    let d = at - start;
    let flat = (d.x * d.x + d.y * d.y).sqrt();
    let cam = Camera::from_yaw_pitch(
        start,
        d.x.atan2(-d.y) as f32,
        d.z.atan2(flat) as f32,
        1.0,
        0.5,
        1.5,
    );
    let mut nav = Navigator::new(cam);
    nav.select(Some(room::item()));
    nav
}

/// A document holding the box's occurrence where it was accepted: the source the following
/// must leave alone.
fn box_source() -> (Document, SlotId) {
    let part = RevisionId::generate();
    let slot = SlotId::generate();
    let mut doc = Document::new();
    doc.definitions.insert(
        part,
        Definition {
            part: ObjectId::generate(),
            name: Text::from("Box"),
            kind: DefinitionKind::Part,
            source: None,
            requires: Vec::new(),
            local_only: false,
            slots: BTreeMap::new(),
        },
    );
    let p = circuit(0).pos;
    let metres = [p.x / 100.0, p.y / 100.0, p.z / 100.0];
    doc.placements.insert(
        slot,
        Placement::new(part, Pose::at(metres.map(Coordinate::binary))),
    );
    (doc, slot)
}

#[test]
fn follow_a_moving_box_release_it_and_find_its_source_and_pose_unchanged() {
    let (doc, slot) = box_source();
    let source = doc.clone();
    let accepted = doc.placements[&slot].pose;
    let mut nav = flying();
    let initial = nav.camera();
    let subject = moving_box();
    nav.look(Look::Follow, Orientation::Object, &subject, circuit(0))
        .expect("follow");
    let l = *nav.looking().expect("following");
    assert_eq!(l.anchor.source, Source::Follow);
    let d = subject.radius() * FOLLOW_RADII;
    let distance = (d * d + (d * FOLLOW_RISE).powi(2)).sqrt();
    // A useful distance at the box's scale: four bounding radii behind, a little above.
    assert!((l.anchor.at.y - d).abs() < 1e-9 && (l.anchor.at.z - d * FOLLOW_RISE).abs() < 1e-9);
    let mut moved = 0;
    for frame in 0..=300u64 {
        let p = circuit(frame);
        if nav.track(Sighting::At(p)) {
            moved += 1;
        }
        let c = nav.camera();
        let gap = (c.pos - p.pos).length();
        assert!(
            (gap - distance).abs() < 1e-3,
            "frame {frame}: {gap} vs {distance}"
        );
        assert!(
            off_axis(&c, p.pos) < 2e-3,
            "frame {frame}: looking at the box"
        );
        // Behind it: on the side opposite its heading (its −Y), turned with it.
        let behind = p.rot.rotate(Vec3::Y).as_dvec3();
        assert!((c.pos - p.pos).dot(behind) > 0.9 * d, "frame {frame}");
    }
    assert_eq!(
        moved, 300,
        "every frame of the round moved the camera, the first did not"
    );
    // The box went round; its accepted source and pose did not move.
    assert!((circuit(150).pos - circuit(0).pos).length() > 200.0);
    nav.release().expect("released");
    assert_eq!(nav.camera(), initial, "back to the view before, exactly");
    assert_eq!(nav.mode(), Mode::Fly);
    assert!(nav.looking().is_none());
    assert_eq!(doc, source);
    assert_eq!(doc.placements[&slot].pose, accepted);
    assert_eq!(nav.release(), Err(LookRefusal::NotLooking));
}

#[test]
fn observe_from_a_declared_viewpoint_or_from_the_bounds_object_or_world_relative() {
    let mut nav = flying();
    let initial = nav.camera();
    // The lamp's author declared its viewpoint: the camera stands there in its frame.
    let lamp = lamp();
    let a = anchor(&lamp, Look::Observe);
    assert_eq!(a.source, Source::Declared);
    nav.look(Look::Observe, Orientation::Object, &lamp, lamp_pose())
        .expect("observe");
    let p = lamp_pose();
    let want = p.pos + p.rot.rotate_d(DVec3::new(0.0, -10.0, 70.0));
    assert!((nav.camera().pos - want).length() < 1e-6);
    // Looking along the lamp's −Y, 0.3 rad down.
    let ahead = p.rot.rotate(Vec3::new(0.0, -1.0, 0.0));
    let f = nav.camera().forward();
    assert!((f.z - (-0.3f32).sin()).abs() < 1e-4, "{f:?}");
    let flat = Vec3::new(f.x, f.y, 0.0).normalize_or_zero();
    assert!(flat.dot(ahead) > 0.9999, "{flat:?} {ahead:?}");

    // The box declares none: the anchor is the top of its bounds, looking along its −Y.
    let subject = moving_box();
    let b = anchor(&subject, Look::Observe);
    assert_eq!(b.source, Source::Bounds);
    assert_eq!(b.at, DVec3::new(0.0, 0.0, 20.0 + ABOVE));
    // Object-relative, the camera turns with the box; looking again keeps the view to return to.
    nav.look(Look::Observe, Orientation::Object, &subject, circuit(0))
        .expect("observe");
    let turned0 = nav.camera().orient;
    nav.track(Sighting::At(circuit(50)));
    assert_ne!(nav.camera().orient, turned0);
    let p = circuit(50);
    assert!((nav.camera().pos - (p.pos + DVec3::new(0.0, 0.0, 30.0))).length() < 1e-6);
    // World-relative, it keeps its orientation and its offset while the box goes round.
    nav.look(Look::Observe, Orientation::World, &subject, circuit(50))
        .expect("observe");
    let held = nav.camera().orient;
    for frame in 51..=150 {
        nav.track(Sighting::At(circuit(frame)));
        assert_eq!(nav.camera().orient, held);
        let p = circuit(frame);
        assert!((nav.camera().pos - (p.pos + DVec3::new(0.0, 0.0, 30.0))).length() < 1e-6);
    }
    nav.release().expect("released");
    assert_eq!(nav.camera(), initial);

    // A subject with no usable bounds, or an unreadable pose, is refused; nothing changes.
    let flat = Observed {
        half: Vec3::new(10.0, 0.0, 10.0),
        ..subject
    };
    assert_eq!(
        nav.look(Look::Observe, Orientation::Object, &flat, circuit(0)),
        Err(LookRefusal::NoBounds)
    );
    let lost = SubjectPose {
        pos: DVec3::new(f64::NAN, 0.0, 0.0),
        ..circuit(0)
    };
    assert_eq!(
        nav.look(Look::Follow, Orientation::Object, &subject, lost),
        Err(LookRefusal::NoPose)
    );
    assert_eq!(nav.camera(), initial);
    assert!(nav.looking().is_none());
}

#[test]
fn an_observed_subject_at_rest_moves_nothing_and_input_is_held() {
    let mut nav = flying();
    let subject = moving_box();
    nav.look(Look::Follow, Orientation::Object, &subject, circuit(10))
        .expect("follow");
    let camera = nav.camera();
    let moved = nav.moved();
    for _ in 0..120 {
        assert!(!nav.track(Sighting::At(circuit(10))), "no wake-up at rest");
    }
    assert_eq!(nav.camera(), camera);
    assert_eq!(nav.moved(), moved);
    // The walk and flight keys move nothing while looking.
    let forward = command::camera_bit(command::CAMERA_FORWARD).unwrap_or(0);
    let input = CameraInput {
        held: forward,
        look: [10.0, 0.0],
        wheel: 0.0,
        since: 0,
    };
    let room = room::doorway_room(true);
    assert!(!nav.frame(&room, &input, FRAME_NS, 1.0));
    assert_eq!(nav.camera(), camera);
    // Released, the same input flies.
    nav.release().expect("released");
    assert!(nav.frame(&room, &input, FRAME_NS, 1.0));
}

#[test]
fn losing_the_subject_or_access_holds_the_view_until_release() {
    let subject = moving_box();
    for (loss, status) in [
        (Sighting::Gone, SUBJECT_GONE),
        (Sighting::Denied, ACCESS_LOST),
    ] {
        let mut nav = flying();
        let initial = nav.camera();
        nav.look(Look::Follow, Orientation::Object, &subject, circuit(0))
            .expect("follow");
        for frame in 1..=30 {
            nav.track(Sighting::At(circuit(frame)));
        }
        let held = nav.camera();
        assert!(!nav.track(loss));
        assert_eq!(nav.status(), Some(status));
        assert_eq!(nav.camera(), held, "no jump");
        // Poses that still arrive are not read.
        for frame in 31..=60 {
            assert!(!nav.track(Sighting::At(circuit(frame))));
        }
        assert_eq!(nav.camera(), held);
        assert!(nav.looking().is_some_and(|l| l.lost.is_some()));
        nav.release().expect("released");
        assert_eq!(nav.camera(), initial);
        assert_eq!(nav.status(), None);
    }

    // From Walk, release returns to Walk with its feet.
    let room = room::doorway_room(true);
    let mut nav = flying();
    nav.switch(&room, Mode::Walk).expect("walk");
    let (camera, feet) = (nav.camera(), nav.feet());
    nav.look(Look::Observe, Orientation::Object, &subject, circuit(0))
        .expect("observe");
    nav.release().expect("released");
    assert_eq!(
        (nav.mode(), nav.camera(), nav.feet()),
        (Mode::Walk, camera, feet)
    );
}
