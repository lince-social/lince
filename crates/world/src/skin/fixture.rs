use std::f32::consts::TAU;

use super::bind::{Attachment, Bind, BindError, Driver, Influences, Morph, Surface, one, two};
use super::rig::{Joint, Pose, Rig, Xform};
use crate::math::{Quat, Vec3};

pub const SHOULDER: u16 = 0;
pub const ELBOW: u16 = 1;
pub const WRIST: u16 = 2;
pub const THUMB: u16 = 3;
pub const FINGER: u16 = 4;
pub const BEND_AXIS: Vec3 = Vec3::Z;

pub const RADIUS: f32 = 0.04;
pub const SEGMENTS: usize = 8;
pub const ARM_RINGS: [f32; 13] = [
    0.0, 0.05, 0.10, 0.15, 0.20, 0.25, 0.30, 0.35, 0.40, 0.45, 0.50, 0.55, 0.60,
];
pub const PRONG_RADIUS: f32 = 0.012;
pub const PRONG_SEGMENTS: usize = 6;
pub const PRONG_RINGS: [f32; 4] = [0.60, 0.64, 0.68, 0.72];
pub const PRONG_Y: f32 = 0.024;
pub const LOOP_AT: f32 = 0.325;
pub const BRIDGE: Vec3 = Vec3::new(0.70, 0.0, 0.0);
pub const CLIP_FRAMES: usize = 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tube {
    Arm,
    Thumb,
    Finger,
    Bridge,
}

impl Tube {
    pub fn name(self) -> &'static str {
        match self {
            Tube::Arm => "Arm",
            Tube::Thumb => "Thumb",
            Tube::Finger => "Finger",
            Tube::Bridge => "Bridge",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub tube: Tube,
    pub number: usize,
    pub x: f32,
    pub vertices: Vec<u32>,
}

impl Ring {
    pub fn label(&self) -> String {
        format!(
            "{} ring {} at {:.3} m",
            self.tube.name(),
            self.number,
            self.x
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub looped: bool,
    pub bridged: bool,
}

impl Shape {
    pub fn of(surface: &Surface) -> Shape {
        Shape {
            looped: surface
                .positions
                .iter()
                .any(|p| (p.x - LOOP_AT).abs() < 1e-6),
            bridged: surface
                .positions
                .iter()
                .any(|p| (*p - BRIDGE).length() < 1e-6),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    pub surface: Surface,
    pub rings: Vec<Ring>,
}

pub fn rig() -> Rig {
    let joint = |name: &str, parent: Option<u16>, at: Vec3| Joint {
        name: name.to_string(),
        parent,
        rest: Xform::at(at),
    };
    Rig {
        joints: vec![
            joint("Shoulder", None, Vec3::ZERO),
            joint("Elbow", Some(SHOULDER), Vec3::new(0.30, 0.0, 0.0)),
            joint("Wrist", Some(ELBOW), Vec3::new(0.25, 0.0, 0.0)),
            joint("Thumb", Some(WRIST), Vec3::new(0.05, PRONG_Y, 0.0)),
            joint("Finger", Some(WRIST), Vec3::new(0.05, -PRONG_Y, 0.0)),
        ],
    }
}

pub fn arm() -> Arm {
    arm_shaped(Shape::default())
}

pub fn arm_shaped(shape: Shape) -> Arm {
    let mut xs: Vec<f32> = ARM_RINGS.to_vec();
    if shape.looped {
        let at = xs.iter().position(|&x| x > LOOP_AT).unwrap_or(xs.len());
        xs.insert(at, LOOP_AT);
    }
    let mut arm = Arm {
        surface: Surface::default(),
        rings: Vec::new(),
    };
    tube(&mut arm, Tube::Arm, &xs, 0.0, RADIUS, SEGMENTS);
    tube(
        &mut arm,
        Tube::Thumb,
        &PRONG_RINGS,
        PRONG_Y,
        PRONG_RADIUS,
        PRONG_SEGMENTS,
    );
    tube(
        &mut arm,
        Tube::Finger,
        &PRONG_RINGS,
        -PRONG_Y,
        PRONG_RADIUS,
        PRONG_SEGMENTS,
    );
    if shape.bridged {
        bridge(&mut arm);
    }
    arm
}

fn tube(arm: &mut Arm, which: Tube, xs: &[f32], y: f32, r: f32, segments: usize) {
    let first = arm.surface.positions.len();
    for (n, &x) in xs.iter().enumerate() {
        let start = arm.surface.positions.len();
        for k in 0..segments {
            let a = TAU * k as f32 / segments as f32;
            arm.surface
                .positions
                .push(Vec3::new(x, y + r * a.cos(), r * a.sin()));
        }
        arm.rings.push(Ring {
            tube: which,
            number: n + 1,
            x,
            vertices: (start..start + segments).map(|i| i as u32).collect(),
        });
    }
    for n in 0..xs.len().saturating_sub(1) {
        for k in 0..segments {
            let a = (first + n * segments + k) as u32;
            let b = (first + n * segments + (k + 1) % segments) as u32;
            let c = a + segments as u32;
            let d = b + segments as u32;
            arm.surface.triangles.push([a, b, d]);
            arm.surface.triangles.push([a, d, c]);
        }
    }
}

fn bridge(arm: &mut Arm) {
    let facing = |arm: &Arm, tube: Tube, x: f32, k: usize| {
        arm.rings
            .iter()
            .find(|r| r.tube == tube && (r.x - x).abs() < 1e-6)
            .and_then(|r| r.vertices.get(k).copied())
    };
    let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
        facing(arm, Tube::Thumb, 0.68, 3),
        facing(arm, Tube::Thumb, 0.72, 3),
        facing(arm, Tube::Finger, 0.68, 0),
        facing(arm, Tube::Finger, 0.72, 0),
    ) else {
        return;
    };
    let v = arm.surface.positions.len() as u32;
    arm.surface.positions.push(BRIDGE);
    arm.surface.triangles.push([a0, a1, v]);
    arm.surface.triangles.push([b1, b0, v]);
    arm.rings.push(Ring {
        tube: Tube::Bridge,
        number: 1,
        x: BRIDGE.x,
        vertices: vec![v],
    });
}

pub fn ring_weights(tube: Tube, x: f32) -> Influences {
    match tube {
        Tube::Arm => {
            if x <= 0.25 {
                one(SHOULDER)
            } else if x < 0.35 {
                let t = (x - 0.25) / 0.10;
                two(SHOULDER, 1.0 - t, ELBOW, t)
            } else if x <= 0.50 {
                one(ELBOW)
            } else if x < 0.60 {
                let t = (x - 0.50) / 0.10;
                two(ELBOW, 1.0 - t, WRIST, t)
            } else {
                one(WRIST)
            }
        }
        Tube::Thumb | Tube::Finger => {
            let digit = if tube == Tube::Thumb { THUMB } else { FINGER };
            if x <= 0.60 + 1e-6 {
                two(WRIST, 0.5, digit, 0.5)
            } else {
                one(digit)
            }
        }
        Tube::Bridge => one(WRIST),
    }
}

pub fn influences(arm: &Arm) -> Vec<Influences> {
    let mut out = vec![Influences::default(); arm.surface.positions.len()];
    for ring in &arm.rings {
        let w = ring_weights(ring.tube, ring.x);
        for &v in &ring.vertices {
            if let Some(slot) = out.get_mut(v as usize) {
                *slot = w;
            }
        }
    }
    out
}

pub fn corrective(arm: &Arm) -> Morph {
    let mut deltas = Vec::new();
    for ring in arm.rings.iter().filter(|r| r.tube == Tube::Arm) {
        let fall = 1.0 - (ring.x - 0.30).abs() / 0.05;
        if fall <= 1e-3 {
            continue;
        }
        for &v in &ring.vertices {
            let Some(p) = arm.surface.positions.get(v as usize) else {
                continue;
            };
            if p.y < -1e-6 {
                let normal = Vec3::new(0.0, p.y, p.z).normalize_or_zero();
                deltas.push((v, normal * (0.008 * fall)));
            }
        }
    }
    deltas.sort_by_key(|d| d.0);
    Morph {
        name: "Elbow-corrective".to_string(),
        deltas,
        driver: Some(Driver {
            joint: ELBOW,
            axis: BEND_AXIS,
            full_at: 90.0,
        }),
    }
}

pub fn bracelet() -> Attachment {
    Attachment {
        name: "Bracelet".to_string(),
        joint: WRIST,
        offset: Xform::at(Vec3::new(-0.03, 0.0, 0.0)),
        radius: 0.05,
    }
}

pub fn bind(rig: &Rig, arm: &Arm) -> Result<Bind, BindError> {
    let mut bind = Bind::new(rig, &arm.surface, influences(arm))?;
    bind.morphs.push(corrective(arm));
    bind.attachments.push(bracelet());
    bind.validate(rig)?;
    Ok(bind)
}

pub fn longer_forearm(rig: &Rig) -> Rig {
    let mut out = rig.clone();
    if let Some(w) = out.joints.get_mut(usize::from(WRIST)) {
        w.rest.translation.x += 0.02;
    }
    out
}

const SWING: [(Vec3, f32, f32); 5] = [
    (Vec3::Z, 10.0, 40.0),
    (Vec3::Z, 70.0, 65.0),
    (Vec3::X, 0.0, 60.0),
    (Vec3::Z, 10.0, 20.0),
    (Vec3::Z, -10.0, 20.0),
];

pub fn clip(rig: &Rig) -> Vec<Pose> {
    (0..CLIP_FRAMES)
        .map(|f| {
            let t = f as f32 / (CLIP_FRAMES - 1) as f32;
            let mut pose = Pose::rest(rig.len());
            for (j, (axis, middle, amplitude)) in SWING.iter().enumerate() {
                let phase = TAU * t + j as f32 * 0.7;
                if let Some(r) = pose.rotations.get_mut(j) {
                    *r = Quat::from_axis_angle(
                        *axis,
                        (middle + amplitude * phase.sin()).to_radians(),
                    );
                }
            }
            pose
        })
        .collect()
}
