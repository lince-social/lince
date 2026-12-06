//! Workspace stage 023: Orbit, Fly and Walk switched in a standalone room, as pure controller
//! tests (no Stage, no GPU). The room is `navigate::room`: two rooms joined by a doorway, an
//! item in the first. The check sequence: orbit the item, fly to the doorway, walk through it,
//! switch back; absent support, focus loss and the return to the previous viewpoint; the room's
//! input settings within their bounds.

use lince_stage::input::camera3d::CameraInput;
use lince_stage::stage::spatial::navigate::{
    FOCUS_LOST, InputSettings, Mode, Navigator, Refusal, Room, SUPPORT_MISSING, room,
};
use lince_wire::screen::command;
use lince_world::camera::Camera;
use lince_world::math::{DVec3, Vec3};

/// One frame at 60 Hz, ns.
const FRAME_NS: u64 = 16_666_667;

const fn bit(cmd: u32) -> u16 {
    match command::camera_bit(cmd) {
        Some(b) => b,
        None => 0,
    }
}
const FORWARD: u16 = bit(command::CAMERA_FORWARD);

/// The default look rate, radians per logical px.
const LOOK: f32 = 0.005;

/// A camera at `pos` looking at `at`.
fn looking_at(pos: DVec3, at: DVec3) -> Camera {
    let (yaw, pitch) = heading(pos, at);
    Camera::from_yaw_pitch(pos, yaw, pitch, 1.0, 0.5, 1.5)
}

/// The heading and elevation from `pos` towards `at`, as `Camera::from_yaw_pitch` counts them.
fn heading(pos: DVec3, at: DVec3) -> (f32, f32) {
    let d = at - pos;
    let flat = (d.x * d.x + d.y * d.y).sqrt();
    (d.x.atan2(-d.y) as f32, d.z.atan2(flat) as f32)
}

/// A camera's heading and elevation.
fn yaw_pitch(c: &Camera) -> (f32, f32) {
    let (r, f) = (c.right(), c.forward());
    (r.y.atan2(r.x), f.z.clamp(-1.0, 1.0).asin())
}

/// `a` − `b` as an angle within ±π.
fn turn(a: f32, b: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a - b + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

/// One frame of `held` and `look` (device px at one px a logical px).
fn frame(nav: &mut Navigator, room: &Room, held: u16, look: [f32; 2], t: &mut u64) -> bool {
    *t += FRAME_NS;
    let input = CameraInput {
        held,
        look,
        wheel: 0.0,
        since: *t - FRAME_NS,
    };
    nav.frame(room, &input, *t, 1.0)
}

/// One frame of look that turns the camera towards `at` (level when `level`).
fn face(nav: &mut Navigator, room: &Room, at: DVec3, level: bool, t: &mut u64) {
    let c = nav.camera();
    let (yaw, pitch) = heading(c.pos, at);
    let pitch = if level { 0.0 } else { pitch };
    let (yaw0, pitch0) = yaw_pitch(&c);
    let look = [turn(yaw, yaw0) / LOOK, -(pitch - pitch0) / LOOK];
    frame(nav, room, 0, look, t);
}

fn flat_distance(a: DVec3, b: DVec3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// The angle between the camera's view and the direction to `at`.
fn off_target(c: &Camera, at: DVec3) -> f32 {
    let to = (at - c.pos).as_vec3().normalize_or_zero();
    c.forward().dot(to).clamp(-1.0, 1.0).acos()
}

/// Walks forward until the feet are past `y` metres or `frames` frames went; whether it got
/// there, and every feet position.
fn walk_to(
    nav: &mut Navigator,
    room: &Room,
    y: f32,
    frames: usize,
    t: &mut u64,
) -> (bool, Vec<Vec3>) {
    let mut path = Vec::new();
    for _ in 0..frames {
        frame(nav, room, FORWARD, [0.0; 2], t);
        let feet = nav.feet().expect("walking");
        path.push(feet);
        if feet.y >= y {
            return (true, path);
        }
    }
    (false, path)
}

/// Completion check 1: orbit an item, fly to a doorway, walk through it and switch back; the
/// selected subject is kept by every switch, and each switch keeps the pose but Walk's.
#[test]
fn orbit_an_item_fly_to_the_doorway_walk_through_it_and_switch_back() {
    let room = room::doorway_room(true);
    let item = room::item();
    let start = looking_at(room::START, item.at);
    let mut nav = Navigator::new(start);
    nav.select(Some(item));
    let mut t = 0u64;

    // Orbit the item: 0.6 rad round it, at the same distance, still looking at it.
    nav.switch(&room, Mode::Orbit).expect("orbit starts");
    assert_eq!(nav.camera(), start, "the switch keeps the pose");
    let r0 = (start.pos - item.at).length();
    let (yaw0, _) = yaw_pitch(&start);
    for _ in 0..12 {
        assert!(frame(&mut nav, &room, 0, [-0.05 / LOOK, 0.0], &mut t));
        let c = nav.camera();
        assert!(
            ((c.pos - item.at).length() - r0).abs() < 0.05,
            "the same distance: {} against {r0}",
            (c.pos - item.at).length()
        );
        assert!(off_target(&c, item.at) < 2e-3, "still looking at the item");
    }
    let orbited = nav.camera();
    let (yaw1, _) = yaw_pitch(&orbited);
    assert!(
        (turn(yaw1, yaw0) + 0.6).abs() < 2e-3,
        "turned 0.6 rad round it: {}",
        turn(yaw1, yaw0)
    );
    assert!(
        (orbited.pos.z - start.pos.z).abs() < 0.05,
        "a turn about the vertical"
    );
    assert_eq!(nav.subject(), Some(item));
    assert_eq!(nav.status(), None);

    // Fly to the doorway.
    nav.switch(&room, Mode::Fly).expect("fly starts");
    assert_eq!(nav.camera(), orbited, "the switch keeps the pose");
    assert_eq!(nav.subject(), Some(item), "and the subject");
    face(&mut nav, &room, room::DOOR_FRONT, true, &mut t);
    let mut frames = 0;
    while flat_distance(nav.camera().pos, room::DOOR_FRONT) > 8.0 {
        frame(&mut nav, &room, FORWARD, [0.0; 2], &mut t);
        frames += 1;
        assert!(
            frames < 400,
            "it reached the doorway: {:?}",
            nav.camera().pos
        );
    }
    let flown = nav.camera();
    assert!(
        (flown.pos.z - 160.0).abs() < 1.0,
        "level flight: {:?}",
        flown.pos
    );
    assert!(
        flown.pos.y < room::WALL_NEAR as f64 * 100.0,
        "in front of the wall"
    );

    // Walk through it.
    nav.switch(&room, Mode::Walk)
        .expect("walk starts on the floor");
    assert_eq!(nav.previous(), Some((Mode::Fly, flown)));
    let feet = nav.feet().expect("standing");
    assert!(feet.z.abs() < 0.02, "on the floor: {feet:?}");
    assert!(
        (nav.camera().pos.z - (feet.z as f64 * 100.0 + 160.0)).abs() < 1e-3,
        "the eye 1.6 m over the feet"
    );
    assert!(
        turn(yaw_pitch(&nav.camera()).0, yaw_pitch(&flown).0).abs() < 1e-4,
        "the heading kept"
    );
    let eye = nav.camera().pos.z;
    face(&mut nav, &room, DVec3::new(0.0, 400.0, eye), true, &mut t);
    let (through, path) = walk_to(&mut nav, &room, room::INSIDE_Y, 600, &mut t);
    assert!(
        through,
        "walked into the second room: stopped at {:?} ({:?})",
        path.last(),
        nav.status()
    );
    assert_eq!(nav.stopped(), 0, "never stopped: {:?}", nav.status());
    for f in &path {
        assert!(f.z.abs() < 0.02, "on the floor all the way: {f:?}");
        if (room::WALL_NEAR - 0.25..=room::WALL_FAR + 0.25).contains(&f.y) {
            assert!(f.x.abs() < 0.35, "through the doorway: {f:?}");
        }
    }
    let walked = nav.camera();
    let stood = nav.feet().expect("standing");
    assert!(walked.pos.z < 220.0, "the eye passed under the lintel");

    // Switch back to Orbit: the subject is still the item, the pose kept, the feet let go.
    nav.switch(&room, Mode::Orbit).expect("orbit again");
    assert_eq!(nav.subject(), Some(item));
    assert_eq!(nav.camera(), walked);
    assert_eq!(nav.feet(), None);
    assert_eq!(nav.previous(), Some((Mode::Walk, walked)));

    // Return to the previous viewpoint: walking where the walk stopped.
    nav.back(&room).expect("back to walking");
    assert_eq!(nav.mode(), Mode::Walk);
    assert_eq!(nav.camera(), walked);
    let again = nav.feet().expect("standing again");
    assert!(
        (again - stood).length() < 0.01,
        "{again:?} against {stood:?}"
    );
    assert_eq!(nav.previous().map(|p| p.0), Some(Mode::Orbit));
}

/// Absent support and other refusals: the mode, the pose and the subject stay, with the reason.
#[test]
fn walk_refuses_without_support_or_floor_and_pauses_when_support_goes() {
    let item = room::item();
    let bare = room::doorway_room(false);
    let cam = looking_at(room::DOOR_FRONT, DVec3::new(0.0, 400.0, 160.0));
    let mut nav = Navigator::new(cam);
    assert_eq!(
        nav.switch(&bare, Mode::Orbit),
        Err(Refusal::NoSubject),
        "nothing selected"
    );
    nav.select(Some(item));
    assert_eq!(nav.switch(&bare, Mode::Walk), Err(Refusal::NoSupport));
    assert_eq!(nav.mode(), Mode::Fly);
    assert_eq!(nav.camera(), cam, "no teleport");
    assert_eq!(nav.subject(), Some(item));
    assert_eq!(nav.status(), Some(Refusal::NoSupport.reason()));
    assert_eq!(nav.previous(), None, "a refused switch leaves no viewpoint");

    let room = room::doorway_room(true);
    let mut outside = Navigator::new(looking_at(room::OUTSIDE, room::DOOR_FRONT));
    assert_eq!(outside.switch(&room, Mode::Walk), Err(Refusal::NoFloor));
    assert_eq!(outside.mode(), Mode::Fly);
    let mut at_wall = Navigator::new(looking_at(room::AT_WALL, room::DOOR_FRONT));
    assert_eq!(at_wall.switch(&room, Mode::Walk), Err(Refusal::Wall));
    assert_eq!(at_wall.camera().pos, room::AT_WALL);

    // The support goes while walking: the walk pauses with its reason, then goes on.
    let mut t = 0u64;
    nav.switch(&room, Mode::Walk).expect("walk with support");
    let stood = (nav.camera(), nav.feet());
    for _ in 0..10 {
        assert!(!frame(&mut nav, &bare, FORWARD, [0.0; 2], &mut t));
    }
    assert_eq!((nav.camera(), nav.feet()), stood, "it did not fall or move");
    assert_eq!(nav.status(), Some(SUPPORT_MISSING));
    assert_eq!(nav.mode(), Mode::Walk);
    assert!(frame(&mut nav, &room, FORWARD, [0.0; 2], &mut t));
    assert_eq!(nav.status(), None);

    // Walking into the dividing wall beside the doorway stops at it.
    let mut by_wall = Navigator::new(looking_at(
        DVec3::new(-200.0, 0.0, 160.0),
        DVec3::new(-200.0, 400.0, 160.0),
    ));
    by_wall
        .switch(&room, Mode::Walk)
        .expect("walk beside the doorway");
    let (through, path) = walk_to(&mut by_wall, &room, room::WALL_FAR, 200, &mut t);
    assert!(!through, "the wall stops it");
    assert!(by_wall.stopped() > 0 && by_wall.status().is_some());
    for f in &path {
        assert!(f.y < room::WALL_NEAR - 0.2, "never into the wall: {f:?}");
    }
}

/// Focus loss holds everything; the return to the previous viewpoint gives back the pose the
/// switch left exactly.
#[test]
fn focus_loss_holds_the_pose_and_back_returns_to_the_previous_viewpoint() {
    let room = room::doorway_room(true);
    let item = room::item();
    let high = DVec3::new(0.0, -100.0, 250.0);
    let flying = looking_at(high, DVec3::new(0.0, 400.0, 250.0));
    let mut nav = Navigator::new(flying);
    nav.select(Some(item));
    let mut t = 0u64;

    nav.switch(&room, Mode::Walk)
        .expect("walk under the camera");
    let standing = nav.camera();
    assert!(
        (standing.pos.z - 160.0).abs() < 2.0,
        "down to the eye: {:?}",
        standing.pos
    );

    nav.set_focus(false);
    for _ in 0..30 {
        assert!(!frame(&mut nav, &room, FORWARD, [40.0, 0.0], &mut t));
    }
    assert_eq!(nav.camera(), standing, "nothing moved without the focus");
    assert_eq!(nav.status(), Some(FOCUS_LOST));
    assert_eq!((nav.mode(), nav.subject()), (Mode::Walk, Some(item)));
    nav.set_focus(true);
    assert_eq!(nav.status(), None);
    assert!(frame(&mut nav, &room, FORWARD, [0.0; 2], &mut t));
    let walked = nav.camera();
    assert!(walked.pos.y > standing.pos.y, "walking again, forward");

    nav.back(&room).expect("back to flying");
    assert_eq!(nav.mode(), Mode::Fly);
    assert_eq!(
        nav.camera(),
        flying,
        "the viewpoint the switch left, exactly"
    );
    assert_eq!(nav.feet(), None);
    assert_eq!(nav.subject(), Some(item));
    nav.back(&room).expect("and back to walking");
    assert_eq!(nav.mode(), Mode::Walk);
    assert_eq!(nav.camera(), walked);

    let mut lone = Navigator::new(flying);
    assert_eq!(lone.back(&room), Err(Refusal::NoPrevious));
}

/// The room's input settings: held within bounds, and flight at the declared speed.
#[test]
fn the_rooms_input_settings_are_bounded_and_used() {
    let wild = InputSettings {
        fly_speed: 1e12,
        walk_speed: -1.0,
        look_rate: f32::NAN,
    }
    .bounded();
    assert_eq!(wild.fly_speed, InputSettings::FLY_SPEED.1);
    assert_eq!(wild.walk_speed, InputSettings::WALK_SPEED.0);
    assert_eq!(wild.look_rate, InputSettings::default().look_rate);

    let cam = looking_at(room::DOOR_FRONT, room::START);
    let fast = room::doorway_room(false);
    let slow = Room {
        input: InputSettings {
            fly_speed: 200.0,
            ..InputSettings::default()
        },
        ..room::doorway_room(false)
    };
    let mut t = 0u64;
    let mut a = Navigator::new(cam);
    frame(&mut a, &fast, FORWARD, [0.0; 2], &mut t);
    let mut b = Navigator::new(cam);
    t -= FRAME_NS;
    frame(&mut b, &slow, FORWARD, [0.0; 2], &mut t);
    let (da, db) = (
        (a.camera().pos - cam.pos).length(),
        (b.camera().pos - cam.pos).length(),
    );
    assert!(
        (da - 400.0 / 60.0).abs() < 0.01,
        "the live controller's 400 units/s: {da}"
    );
    assert!(
        (db - da * 0.5).abs() < 0.01,
        "half as fast: {db} against {da}"
    );
}
