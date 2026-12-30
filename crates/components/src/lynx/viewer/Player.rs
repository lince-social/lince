#![crate_name = "lynx_player"]

#[path = "../behavior.rs"]
mod behavior;
#[path = "../gait.rs"]
mod gait;

#[path = "../play.rs"]
mod play;
#[path = "../skeleton.rs"]
mod skeleton;

use behavior::{Action, Behavior, Command, Mode, Motion, Posture, Rules};
use gait::{Ground, Sample};
use play::{ARRANGEMENT, COLORS, Objects};
use skeleton::{Rig, Skeleton};
use std::cell::RefCell;

struct Player {
    rig: Rig,
    skeleton: Skeleton,
    offset: usize,
    brain: Behavior,
    locations: [Ground; 4],
    view: [f32; 24],
}

static DATA: &[u8] = include_bytes!(env!("LYNX_MODEL"));

thread_local! {
    static PLAYER:RefCell<Player>=RefCell::new({
        let (rig, mesh)=Rig::read(DATA);
        Player{
            rig,
            skeleton:Skeleton::default(),
            offset:DATA.len()-mesh.0.len(),
            brain:Behavior::new(Rules::default(),1).unwrap(),
            locations:ARRANGEMENT,
            view:[0.;24],
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn data() -> *const u8 {
    DATA.as_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn size() -> usize {
    DATA.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn geometry() -> usize {
    PLAYER.with_borrow(|p| p.offset)
}

#[unsafe(no_mangle)]
pub extern "C" fn pose(frame: f32) -> *const f32 {
    PLAYER.with_borrow_mut(|p| {
        let (sample, gaze, blink) = if frame < 0. {
            let s = p.brain.scene(&p.rig);
            (s.sample, s.gaze, s.blink)
        } else {
            (
                Sample {
                    frame: frame.min(p.rig.starts[10] as f32),
                    ..Sample::default()
                },
                0.,
                0.,
            )
        };
        p.skeleton.perform(&p.rig, sample, gaze, blink);
        p.skeleton.joints.as_ptr().cast()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn eyelids() -> f32 {
    PLAYER.with_borrow(|p| p.skeleton.blink)
}

#[unsafe(no_mangle)]
pub extern "C" fn name(kind: usize, index: usize, offset: usize) -> u8 {
    let word = match kind {
        0 => Mode::ALL.get(index).map(|m| m.name()),
        1 => Posture::ALL.get(index).map(|p| p.name()),
        2 => Action::ALL.get(index).map(|a| a.name()),
        3 => Motion::ALL.get(index).map(|m| m.name()),
        _ => PLAYER.with_borrow(|p| p.rig.tracks.get(index).map(|t| t.name)),
    };
    word.and_then(|s| s.as_bytes().get(offset))
        .copied()
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn init(seed: u32) {
    PLAYER.with_borrow_mut(|p| p.brain = Behavior::new(Rules::default(), seed).unwrap());
}

#[unsafe(no_mangle)]
pub extern "C" fn input() -> *mut f32 {
    PLAYER.with_borrow_mut(|p| p.locations.as_mut_ptr().cast())
}

#[unsafe(no_mangle)]
pub extern "C" fn color(i: usize, component: usize) -> u8 {
    COLORS[i][component]
}

#[unsafe(no_mangle)]
pub extern "C" fn config(
    mode: usize,
    pose: usize,
    min: f32,
    max: f32,
    first: f32,
    last: f32,
    idle: u8,
    walk: u8,
    play: u8,
    radius: f32,
    paw: u32,
    mind: u32,
    count: usize,
) -> bool {
    let (Some(&mode), Some(&pose)) = (Mode::ALL.get(mode), Posture::ALL.get(pose)) else {
        return false;
    };
    let Some(objects) = PLAYER.with_borrow(|p| Objects::new(p.locations.get(..count)?).ok()) else {
        return false;
    };
    let rules = Rules {
        objects,
        mode,
        pose,
        hold_seconds: [min, max],
        glance_seconds: [first, last],
        weights: [idle, walk, play],
        radius,
        paw: paw != 0,
        mind: mind != 0,
    };
    PLAYER.with_borrow_mut(|p| p.brain.configure(&p.rig, rules).is_ok())
}

#[unsafe(no_mangle)]
pub extern "C" fn setting(k: usize) -> f32 {
    PLAYER.with_borrow(|p| {
        let r = p.brain.rules();
        [
            r.mode as u8 as f32,
            r.pose as u8 as f32,
            r.hold_seconds[0],
            r.hold_seconds[1],
            r.glance_seconds[0],
            r.glance_seconds[1],
            r.weights[0] as f32,
            r.weights[1] as f32,
            r.weights[2] as f32,
            r.radius,
            u8::from(r.paw) as f32,
            u8::from(r.mind) as f32,
            r.objects.positions().len() as f32,
        ][k]
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn command(id: usize, x: f32, y: f32, index: i32) -> bool {
    let Some(&action) = Action::ALL.get(id) else {
        return false;
    };
    let cmd = Command {
        action,
        object: u8::try_from(index).ok(),
        target: (action == Action::Move).then_some([x, y]),
    };
    PLAYER.with_borrow_mut(|p| p.brain.command(&p.rig, cmd).is_ok())
}

#[unsafe(no_mangle)]
pub extern "C" fn advance(seconds: f64) -> *const f32 {
    PLAYER.with_borrow_mut(|p| {
        p.brain.advance(&p.rig, seconds);
        let s = p.brain.scene(&p.rig);
        p.view[..16].copy_from_slice(&[
            s.sample.frame + 1.,
            s.sample.blend_frame + 1.,
            s.sample.blend,
            s.position[0],
            s.position[1],
            s.heading,
            s.gaze,
            s.blink,
            s.active.map_or(-1., f32::from),
            s.objects.positions().len() as f32,
            s.lift,
            s.distance_view,
            u8::from(s.show_objects) as f32,
            p.brain.motion() as u8 as f32,
            p.brain.pending().map_or(-1., |c| c.action as u8 as f32),
            p.brain.contact().map_or(-1., |a| a as u8 as f32),
        ]);
        let positions = s.objects.positions().as_flattened();
        p.view[16..16 + positions.len()].copy_from_slice(positions);
        p.view.as_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn delay() -> f64 {
    PLAYER.with_borrow(|p| p.brain.delay().unwrap_or(-1.))
}

#[unsafe(no_mangle)]
pub extern "C" fn decision() -> f64 {
    PLAYER.with_borrow(|p| {
        if p.brain.paused() {
            -1.
        } else {
            p.brain.decision_in().unwrap_or(-1.)
        }
    })
}
