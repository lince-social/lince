//! A face's demand in a spatial view carries the scale it is shown at (render's round 12, main's
//! one-off in the 3D workstream's `spatial.rs`): the projected logical px per logical px of its
//! content, in eighth octaves, sent at the camera's rest when it changed and never during a
//! flight. Content decodes the face's pictures for it and measures drags on the face with it, so
//! it must be close to exact (within 5 %), not a power of two.

use lince_stage::harness::{NullStageConfig, StageHandle, spawn_null};
use lince_stage::shell::placements::{Authority, Pose};
use lince_stage::stage::PointerCtl;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::spatial::{CameraProbe, WorldCtl};
use lince_wire::screen::command;
use lince_wire::{ContentEnds, ItemId, Mods, UiEvent};
use lince_world::camera::{Camera, yaw_pitch_orient};
use lince_world::collide::Colliders;
use lince_world::math::DVec3;
use lince_world::mesh::Meshes;
use lince_world::world::World;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(30);
const KEY_S: u32 = 31;
const XK_S: u32 = 0x73;
const FOV: f32 = 1.05;
/// The card's half extents: its smaller side is 100 logical px.
const HALF: [f32; 3] = [100.0, 50.0, 10.0];
const CARD_Y: f64 = -600.0;

/// One output of 800 × 480 at scale 1; workspace C in 3D through a camera at `pos` looking north,
/// a card upright at (0, −600, 150) facing it. `S` flies backwards.
fn start(pos: DVec3) -> (StageHandle, ContentEnds, ItemId) {
    let (ends, content, dynamics) = lince_wire::channels().expect("channels");
    std::mem::forget(dynamics);
    let (stage, _grants, card) = spawn_null(NullStageConfig::default(), ends, move |s| {
        let c = s.add_workspace();
        let v = s.add_view(0, c);
        s.set_camera(v, [0.0, 0.0], 1.0);
        let r = yaw_pitch_orient(0.0, 0.0);
        let card = s
            .add_item(
                c,
                Pose {
                    pos: [0.0, CARD_Y, 150.0],
                    rot: [r.x, r.y, r.z, r.w],
                    scale: 1.0,
                },
                HALF,
                0xFF30_3030,
                Authority::Authored,
            )
            .expect("card");
        let world = s.add_world(World::new(), Meshes::default());
        s.set_colliders(
            world,
            Arc::new(Colliders {
                version: 1,
                ..Colliders::default()
            }),
        );
        s.set_workspace_spatial(
            c,
            Some((
                world,
                Camera::from_yaw_pitch(pos, 0.0, 0.0, FOV, 0.5, 800.0 / 480.0),
            )),
        );
        s.set_binding(Mods(0), XK_S, Some(command::CAMERA_BACK));
        card
    })
    .expect("stage");
    (stage, content, card)
}

fn camera(stage: &mut StageHandle) -> Camera {
    let (tx, rx) = mpsc::channel();
    stage.send(StageCtl::World(WorldCtl::Camera {
        view: 0,
        reset: false,
        reply: tx,
    }));
    let p: CameraProbe = rx.recv_timeout(PATIENCE).expect("the Stage answers");
    p.camera.expect("a spatial view")
}

/// The card's exact projected scale from camera `c`: logical px on the output per logical px of
/// its content (the output's scale is 1).
fn projected(c: &Camera) -> f32 {
    let focal = Camera::from_yaw_pitch(c.pos, 0.0, 0.0, FOV, 0.5, 800.0 / 480.0).focal_px(480.0);
    focal / (c.pos.y - CARD_Y) as f32
}

/// The card's demands that came since the last call: their scales.
fn demands(content: &mut ContentEnds, card: ItemId) -> Vec<f32> {
    let mut out = Vec::new();
    while let Some(ev) = content.ui_rx.recv() {
        if let UiEvent::Demand { item, scale, .. } = ev
            && item == card
        {
            out.push(scale);
        }
    }
    out
}

fn wait_demand(
    content: &mut ContentEnds,
    card: ItemId,
    what: &str,
    pred: impl Fn(f32) -> bool,
) -> f32 {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(s) = demands(content, card).into_iter().rev().find(|&s| pred(s)) {
            return s;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_face_demand_carries_its_projected_scale_at_rest_and_none_changes_during_a_flight() {
    let (mut stage, mut content, card) = start(DVec3::new(0.0, CARD_Y + 103.5, 150.0));
    let near = camera(&mut stage);
    let want = projected(&near);
    assert!((3.6..4.4).contains(&want), "the set-up: {want}");
    let got = wait_demand(
        &mut content,
        card,
        "a demand with the card's scale at rest",
        |s| s > 2.0,
    );
    assert!(
        (got / want - 1.0).abs() < 0.05,
        "within 5 % of the exact scale: {got} for {want}"
    );
    stage.send(StageCtl::Pointer {
        output: 0,
        pos: [400.0, 240.0],
        kind: PointerCtl::Motion,
    });
    stage.send(StageCtl::RawKey {
        code: KEY_S,
        pressed: true,
        t_dev: lince_wire::now_ns(),
    });
    let flight_end = Instant::now() + Duration::from_millis(2_800);
    let mut during = Vec::new();
    while Instant::now() < flight_end {
        during.extend(demands(&mut content, card));
        std::thread::sleep(Duration::from_millis(10));
    }
    stage.send(StageCtl::RawKey {
        code: KEY_S,
        pressed: false,
        t_dev: lince_wire::now_ns(),
    });
    assert!(
        during.iter().all(|&s| s == got),
        "no new scale during the flight: {during:?}"
    );
    let deadline = Instant::now() + PATIENCE;
    let far = loop {
        let c = camera(&mut stage);
        std::thread::sleep(Duration::from_millis(250));
        if camera(&mut stage).pos == c.pos {
            break c;
        }
        assert!(Instant::now() < deadline, "the camera rests");
    };
    let want = projected(&far);
    assert!(want < 0.5, "the set-up: {want} at {:?}", far.pos);
    let got = wait_demand(
        &mut content,
        card,
        "a demand with the card's new scale at rest",
        |s| s < 1.0,
    );
    assert!(
        (got / want - 1.0).abs() < 0.05,
        "within 5 % of the exact scale: {got} for {want}"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        demands(&mut content, card).iter().all(|&s| s == got),
        "nothing more at rest"
    );
    stage.stop().expect("clean stop");
}
