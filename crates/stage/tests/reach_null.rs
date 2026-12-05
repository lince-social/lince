//! Workspace stage 024: content used from inside the room, as pure tests (no Stage, no GPU). The
//! room is stage 023's (`navigate::room`, two rooms joined by a doorway); its panels are
//! `navigate::reach::panels`: a small clock with a control on the dividing wall, facing the first
//! room, and a large screen on the second room's north wall, behind the dividing wall from the
//! first room. The walker is stage 023's `Navigator` in Walk.
//!
//! Check 1: approach the wall panel, use its control, walk away and resume navigation; the hit
//! target and the keys at both distances. Check 2: a panel occluded or beyond its readable
//! density gets no frame callback and costs no Content work. Also: two views of one panel list
//! (D03.3), the buffer scale and popups (D07.9), the keys going back when their panel is hidden.

use lince_stage::input::camera3d::CameraInput;
use lince_stage::stage::spatial::navigate::reach::{
    AWAY, Contents, FAR_SPOT, FAR_YAW, Key, NEAR, NORTH_PANEL, OUT_OF_REACH, RELEASED, Reach,
    Routed, SECOND_ROOM, TOO_FAR, Target, WALL_PANEL, eye, panels, partition,
};
use lince_stage::stage::spatial::navigate::{Mode, Navigator, Room, room};
use lince_wire::Lod;
use lince_wire::screen::command;
use lince_world::camera::Camera;
use lince_world::math::DVec3;

/// One frame at 60 Hz, ns.
const FRAME_NS: u64 = 16_666_667;
/// The most frames a walk takes.
const MOST_FRAMES: usize = 600;

const fn bit(cmd: u32) -> u16 {
    match command::camera_bit(cmd) {
        Some(b) => b,
        None => 0,
    }
}
const FORWARD: u16 = bit(command::CAMERA_FORWARD);
const BACK: u16 = bit(command::CAMERA_BACK);

/// A camera at `pos` with heading `yaw`, level, as the fixture's views have it.
fn camera(pos: DVec3, yaw: f32) -> Camera {
    Camera::from_yaw_pitch(pos, yaw, 0.0, 1.0, 0.5, 1.5)
}

/// A camera at `pos` looking at `at`.
fn looking_at(pos: DVec3, at: DVec3) -> Camera {
    let d = at - pos;
    let flat = (d.x * d.x + d.y * d.y).sqrt();
    Camera::from_yaw_pitch(
        pos,
        d.x.atan2(-d.y) as f32,
        d.z.atan2(flat) as f32,
        1.0,
        0.5,
        1.5,
    )
}

/// In front of the wall panel, `d` units from its face, at eye height.
fn before_panel(d: f64) -> DVec3 {
    DVec3::new(230.0, 84.0 - d, 160.0)
}

/// One frame: the walk keys `held` through the router to the navigator, then the content's
/// frame in the walker's view. Returns whether the camera moved.
fn frame(nav: &mut Navigator, c: &mut Contents, room: &Room, held: u16, t: &mut u64) -> bool {
    *t += FRAME_NS;
    let raw = CameraInput {
        held,
        look: [0.0; 2],
        wheel: 0.0,
        since: *t - FRAME_NS,
    };
    let input = c.camera_input(&raw);
    let moved = nav.frame(room, &input, *t, 1.0);
    c.frame(room, &[eye(nav.camera())]);
    moved
}

/// Units from the walker's eye to the centre of panel `id`.
fn distance(nav: &Navigator, c: &Contents, id: u64) -> f64 {
    let p = c.panel(id).expect("panel");
    (nav.camera().pos - p.centre()).length()
}

/// The device point of the wall panel's control in the walker's view.
fn control_point(nav: &Navigator, c: &Contents) -> [f64; 2] {
    let p = c.panel(WALL_PANEL).expect("panel");
    eye(nav.camera())
        .screen(p.point(p.control_centre()))
        .expect("in front")
}

#[test]
fn approach_the_panel_use_its_control_walk_away_and_resume_navigation() {
    let room = room::doorway_room(true);
    let mut nav = Navigator::new(camera(FAR_SPOT, FAR_YAW));
    nav.switch(&room, Mode::Walk)
        .expect("walk in the first room");
    let mut c = Contents::new(panels());
    let mut t = 0u64;
    frame(&mut nav, &mut c, &room, 0, &mut t);

    // Far: the panel is a marker; a press on its control names it and leaves the keys with
    // navigation.
    assert!(distance(&nav, &c, WALL_PANEL) > 450.0);
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::Marker));
    let at = control_point(&nav, &c);
    assert_eq!(
        c.press(&room, &eye(nav.camera()), at),
        Target::Marker { panel: WALL_PANEL }
    );
    assert_eq!(c.focus(), None);
    assert_eq!(c.status(), Some(TOO_FAR));
    assert_eq!(c.uses(WALL_PANEL), Some(0));
    assert_eq!(c.key(Key::Text('x')), Routed::Navigation);
    assert_eq!(c.typed(WALL_PANEL), Some(""));

    // Approach: the walk keys reach the navigator until the panel reads.
    let mut frames = 0usize;
    while distance(&nav, &c, WALL_PANEL) > NEAR {
        assert!(
            frame(&mut nav, &mut c, &room, FORWARD, &mut t),
            "walking towards the panel at {:?}: {:?}",
            nav.camera().pos,
            nav.status()
        );
        frames += 1;
        assert!(frames < MOST_FRAMES, "reached the panel");
    }
    assert_eq!(nav.mode(), Mode::Walk);
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::Readable));
    let seen = c.seen(0)[0];
    assert!(seen.density >= 0.6, "{seen:?}");

    // Near: a press on the wall beside the panel is navigation's; a press on the control is the
    // content's, at the control, and gives the panel the keys.
    let near = eye(nav.camera());
    assert_eq!(c.press(&room, &near, [810.0, 40.0]), Target::Navigation);
    assert_eq!(c.focus(), None);
    let at = control_point(&nav, &c);
    match c.press(&room, &near, at) {
        Target::Content { panel, local } => {
            assert_eq!(panel, WALL_PANEL);
            assert!(
                (local[0] - 100.0).abs() < 0.5 && (local[1] - 230.0).abs() < 0.5,
                "{local:?}"
            );
        }
        other => panic!("the content takes the press: {other:?}"),
    }
    assert_eq!(c.focus(), Some(WALL_PANEL));
    assert_eq!(c.uses(WALL_PANEL), Some(1));
    assert_eq!(c.key(Key::Text('o')), Routed::Content(WALL_PANEL));
    assert_eq!(c.key(Key::Text('k')), Routed::Content(WALL_PANEL));
    assert_eq!(c.typed(WALL_PANEL), Some("ok"));
    // While the panel has the keys the walk keys move nothing.
    let before = nav.camera();
    for _ in 0..10 {
        assert!(!frame(&mut nav, &mut c, &room, FORWARD, &mut t));
    }
    assert_eq!(nav.camera(), before);
    assert_eq!(c.focus(), Some(WALL_PANEL));

    // Escape gives the keys back; walking away goes on until the panel is a marker again.
    assert_eq!(c.key(Key::Escape), Routed::Navigation);
    assert_eq!(c.focus(), None);
    assert_eq!(c.status(), Some(RELEASED));
    let mut frames = 0usize;
    while distance(&nav, &c, WALL_PANEL) < AWAY {
        assert!(frame(&mut nav, &mut c, &room, BACK, &mut t), "walking away");
        frames += 1;
        assert!(frames < MOST_FRAMES, "walked away");
    }
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::Marker));
    let at = control_point(&nav, &c);
    assert_eq!(
        c.press(&room, &eye(nav.camera()), at),
        Target::Marker { panel: WALL_PANEL }
    );
    assert_eq!(c.focus(), None);
    assert_eq!(
        c.uses(WALL_PANEL),
        Some(1),
        "the control is not used from afar"
    );
    assert_eq!(c.key(Key::Text('!')), Routed::Navigation);
    assert_eq!(c.typed(WALL_PANEL), Some("ok"));
    // Navigation resumed.
    assert!(frame(&mut nav, &mut c, &room, FORWARD, &mut t));
    assert_eq!(nav.mode(), Mode::Walk);
}

#[test]
fn an_occluded_or_distant_panel_gets_no_redraw_and_costs_no_content_work() {
    let room = room::doorway_room(true);
    let mut c = Contents::new(panels());
    let far = eye(camera(FAR_SPOT, FAR_YAW));

    // Far: the wall panel is beyond its readable density, the north panel behind the dividing
    // wall. Both want a frame on every frame; neither gets one.
    for _ in 0..60 {
        let s = c.frame(&room, &[far]);
        assert_eq!((s.callbacks, s.withheld), (0, 2));
        assert!(s.rays <= 10, "{s:?}");
    }
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::Marker));
    assert_eq!(c.reach(0, NORTH_PANEL), Some(Reach::Occluded));
    for id in [WALL_PANEL, NORTH_PANEL] {
        let w = c.work(id).expect("work");
        assert_eq!((w.callbacks, w.mips, w.withheld), (0, 0, 60), "{id}: {w:?}");
        assert_eq!((w.scale_asks, w.scale_q), (0, None), "{id}: {w:?}");
    }

    // Near the wall panel: it reads and draws every frame. The north panel is close enough to
    // read (its density is above its readable density) but hidden: still nothing.
    let near = eye(camera(before_panel(130.0), FAR_YAW));
    for _ in 0..60 {
        c.frame(&room, &[near]);
    }
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::Readable));
    assert_eq!(c.reach(0, NORTH_PANEL), Some(Reach::Occluded));
    let north_seen = c.seen(0)[1];
    assert!(north_seen.density >= 0.6, "{north_seen:?}");
    let w = c.work(WALL_PANEL).expect("work");
    assert_eq!((w.callbacks, w.mips, w.withheld), (60, 60, 60), "{w:?}");
    assert_eq!(w.scale_asks, 1);
    let n = c.work(NORTH_PANEL).expect("work");
    assert_eq!((n.callbacks, n.mips, n.withheld), (0, 0, 120), "{n:?}");

    // A partition carried in front of the wall panel hides it: its frames stop; taken away, they
    // come back.
    let mut screened = room.clone();
    screened.colliders.add_box(partition());
    for _ in 0..30 {
        let s = c.frame(&screened, &[near]);
        assert_eq!(s.callbacks, 0);
    }
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::Occluded));
    let w = c.work(WALL_PANEL).expect("work");
    assert_eq!((w.callbacks, w.mips, w.withheld), (60, 60, 90), "{w:?}");
    for _ in 0..30 {
        c.frame(&room, &[near]);
    }
    let w = c.work(WALL_PANEL).expect("work");
    assert_eq!((w.callbacks, w.withheld), (90, 90), "{w:?}");

    // In the second room the north panel is in plain sight and reads; the wall panel is seen
    // from behind.
    let second = eye(looking_at(
        SECOND_ROOM,
        c.panel(NORTH_PANEL).expect("panel").centre(),
    ));
    for _ in 0..30 {
        c.frame(&room, &[second]);
    }
    assert_eq!(c.reach(0, NORTH_PANEL), Some(Reach::Readable));
    assert_eq!(c.reach(0, WALL_PANEL), Some(Reach::OffScreen));
    assert_eq!(c.work(NORTH_PANEL).expect("work").callbacks, 30);
    assert_eq!(c.work(WALL_PANEL).expect("work").callbacks, 90);
    assert_eq!(Reach::Occluded.lod(), Lod::Hidden);
    assert_eq!(Reach::Marker.lod(), Lod::Proxy);
    assert_eq!(Reach::Readable.lod(), Lod::Live);
}

#[test]
fn two_views_share_the_panels_and_keep_their_own_visibility_and_input() {
    let room = room::doorway_room(true);
    let mut c = Contents::new(panels());
    let near = eye(camera(before_panel(130.0), FAR_YAW));
    let far = eye(camera(FAR_SPOT, FAR_YAW));
    let s = c.frame(&room, &[near, far]);
    // One panel list, two visibilities: the same ids, readable in one view, a marker in the
    // other, one frame callback (not one a view).
    assert_eq!(c.seen(0).len(), 2);
    assert_eq!(c.seen(1).len(), 2);
    assert_eq!(c.seen(0)[0].reach, Reach::Readable);
    assert_eq!(c.seen(1)[0].reach, Reach::Marker);
    assert_eq!(c.panels()[0].id, WALL_PANEL);
    assert_eq!((s.readable, s.occluded, s.callbacks), (1, 1, 1), "{s:?}");
    let w = c.work(WALL_PANEL).expect("work");
    assert_eq!(w.callbacks, 1);
    assert_eq!(w.scale_q, Some(c.seen(0)[0].scale_q));
    assert!(c.seen(0)[0].scale_q > c.seen(1)[0].scale_q);

    // The keys follow the input view (the first): with the panel readable only in the second
    // view they go back to navigation, while the second view keeps drawing it.
    let at = near
        .screen({
            let p = c.panel(WALL_PANEL).expect("panel");
            p.point(p.control_centre())
        })
        .expect("in front");
    assert!(matches!(
        c.press(&room, &near, at),
        Target::Content {
            panel: WALL_PANEL,
            ..
        }
    ));
    assert_eq!(c.focus(), Some(WALL_PANEL));
    let s = c.frame(&room, &[far, near]);
    assert_eq!(c.focus(), None);
    assert_eq!(c.status(), Some(OUT_OF_REACH));
    assert_eq!(s.callbacks, 1);
    assert_eq!(c.work(WALL_PANEL).expect("work").callbacks, 2);
}

#[test]
fn the_keys_go_back_when_their_panel_is_hidden() {
    let room = room::doorway_room(true);
    let mut c = Contents::new(panels());
    let near = eye(camera(before_panel(130.0), FAR_YAW));
    c.frame(&room, &[near]);
    let at = near
        .screen({
            let p = c.panel(WALL_PANEL).expect("panel");
            p.point(p.control_centre())
        })
        .expect("in front");
    assert!(matches!(
        c.press(&room, &near, at),
        Target::Content {
            panel: WALL_PANEL,
            ..
        }
    ));
    let held = CameraInput {
        held: FORWARD,
        look: [3.0, 0.0],
        wheel: 1.0,
        since: 5,
    };
    assert_eq!(
        c.camera_input(&held),
        CameraInput {
            since: 5,
            ..CameraInput::default()
        }
    );
    let mut screened = room.clone();
    screened.colliders.add_box(partition());
    // Hidden, the panel cannot be pressed either.
    assert_eq!(c.pointer(&screened, &near, at), Target::Navigation);
    c.frame(&screened, &[near]);
    assert_eq!(c.focus(), None);
    assert_eq!(c.status(), Some(OUT_OF_REACH));
    assert_eq!(c.key(Key::Text('a')), Routed::Navigation);
    assert_eq!(c.camera_input(&held), held);
}

#[test]
fn the_buffer_scale_follows_projected_density_and_popups_stay_on_the_panel() {
    let room = room::doorway_room(true);
    let mut c = Contents::new(panels());
    let cam = camera(before_panel(130.0), FAR_YAW);
    c.frame(&room, &[eye(cam)]);
    let device = 0.1 * f64::from(cam.focal_px(1080.0)) / 130.0;
    let want = (8.0 * device.log2()).round() as i8;
    let w = c.work(WALL_PANEL).expect("work");
    assert_eq!((w.scale_q, w.scale_asks), (Some(want), 1), "{w:?}");
    // The same density asks nothing again.
    c.frame(&room, &[eye(cam)]);
    assert_eq!(c.work(WALL_PANEL).expect("work").scale_asks, 1);
    // Closer: a larger scale, asked once.
    let closer = camera(before_panel(60.0), FAR_YAW);
    c.frame(&room, &[eye(closer)]);
    let w = c.work(WALL_PANEL).expect("work");
    assert_eq!(w.scale_asks, 2);
    assert!(w.scale_q.expect("asked") > want, "{w:?}");

    // A popup that would leave the 400 × 300 panel is moved onto it, and cut to it when larger.
    assert_eq!(
        c.popup(WALL_PANEL, [350.0, 280.0], [100.0, 60.0]),
        Some([300.0, 240.0, 400.0, 300.0])
    );
    assert_eq!(
        c.popup(WALL_PANEL, [-20.0, 10.0], [500.0, 20.0]),
        Some([0.0, 10.0, 400.0, 30.0])
    );
    assert_eq!(c.popup(99, [0.0; 2], [1.0; 2]), None);
}
