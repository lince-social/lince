//! Workspace stage 028 in stage 023's room, as pure tests (no Stage, no GPU): the east part of
//! the dividing wall is the analytic wall of `lince_scene::doc::wall::room_wall`, its solid
//! blocks the room's colliders in place of the box it was. A measured opening made in it is
//! inspected from both rooms with stage 024's content router and sight lines: the second room's
//! north panel, hidden behind the wall, reads through the opening from the first room; a sight
//! line from the second room reaches the first through it; beside it the first room meets the
//! wall's front and the second its back. Undoing the opening hides the panel again.

use lince_scene::doc::wall::{Length, Wall, room_wall};
use lince_scene::doc::{DocOp, Pose};
use lince_stage::stage::spatial::navigate::Room;
use lince_stage::stage::spatial::navigate::reach::{Contents, NORTH_PANEL, Reach, eye, panels};
use lince_stage::stage::spatial::navigate::room::{BEFORE_WALL, BEHIND_WALL, with_wall};
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Vec3};

/// The opening of the case: 1 m wide and 1.2 m high, 2 m along the wall from its start (2.6 m
/// east in the room), its sill 0.9 m up.
fn with_opening(wall: &Wall) -> Wall {
    let mm = Length::mm;
    wall.with_opening(mm(2_000), mm(900), mm(1_000), mm(1_200))
        .expect("opening")
        .0
}

/// What the north panel is from the first room.
fn north_from_first(room: &Room) -> Reach {
    let mut c = Contents::new(panels());
    let cam = Camera::from_yaw_pitch(BEFORE_WALL, std::f32::consts::PI, 0.0, 1.0, 0.5, 1.5);
    c.frame(room, &[eye(cam)]);
    c.reach(0, NORTH_PANEL).expect("seen")
}

/// Units from `from` along `dir` to the first collider, within `reach`.
fn sight(room: &Room, from: DVec3, dir: Vec3, reach: f64) -> Option<f64> {
    room.colliders.ray(from, dir, reach)
}

#[test]
fn a_measured_opening_lets_the_room_be_seen_through_from_both_sides() {
    let (mut doc, ids) = room_wall();
    let pose = doc.placements[&ids.wall].pose;
    let plain = doc.placements[&ids.wall].wall.clone().expect("a wall");

    // The analytic wall stands where the box stood: the north panel is hidden from the first
    // room, and the rooms do not see each other through it.
    let closed = with_wall(&plain, &pose);
    assert_eq!(north_from_first(&closed), Reach::Occluded);
    let south = Vec3::new(0.0, -1.0, 0.0);
    let north = Vec3::new(0.0, 1.0, 0.0);
    let met = sight(&closed, BEHIND_WALL, south, 600.0).expect("the wall");
    assert!(
        (met - 135.0).abs() < 0.05,
        "the back face at y = 1.15 m: {met}"
    );

    // The opening, as one edit of the document.
    let opened_wall = with_opening(&plain);
    let op = DocOp::Shape {
        slot: ids.wall,
        from: Some(plain.clone()),
        to: Some(opened_wall.clone()),
    };
    let undo = op.apply(&mut doc).expect("opened");
    let opened = with_wall(
        doc.placements[&ids.wall].wall.as_ref().expect("a wall"),
        &pose,
    );
    // From the first room the north panel reads through the opening.
    assert_eq!(north_from_first(&opened), Reach::Readable);
    // From the second room the sight line reaches the first room's south wall through it.
    let far = sight(&opened, BEHIND_WALL, south, 1_000.0).expect("the south wall");
    assert!((far - (250.0 + 570.0)).abs() < 0.05, "{far}");
    // From the first room straight through it to the north wall.
    let through = sight(&opened, BEFORE_WALL, north, 1_000.0).expect("the north wall");
    assert!((through - 670.0).abs() < 0.05, "{through}");
    // Beside the opening: the front from the first room, the back from the second.
    let beside_first = DVec3::new(230.0, -100.0, 160.0);
    let beside_second = DVec3::new(230.0, 250.0, 160.0);
    let front = sight(&opened, beside_first, north, 1_000.0).expect("the front");
    assert!(
        (front - 185.0).abs() < 0.05,
        "the front at y = 0.85 m: {front}"
    );
    let back = sight(&opened, beside_second, south, 1_000.0).expect("the back");
    assert!(
        (back - 135.0).abs() < 0.05,
        "the back at y = 1.15 m: {back}"
    );

    // Undone: the panel is hidden again.
    undo.apply(&mut doc).expect("undone");
    assert_eq!(doc.placements[&ids.wall].wall.as_ref(), Some(&plain));
    let again = with_wall(&plain, &pose);
    assert_eq!(north_from_first(&again), Reach::Occluded);
}
