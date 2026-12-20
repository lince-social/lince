//! Axle-relative rigid articulation. One rigid body per occurrence. The
//! three floor reactions are evaluated separately by the rolling model.
//! The selected chassis is at rest in this translating coordinate system.
pub mod motor;
mod principal;
use crate::jointed::{
    BodyState, Mode,
    assembly::{Assembly, Source},
    driven::{Driven, Initial, Load},
    study::{self, InitialBody, MateKind, StudySettings},
};
use lince_scene::doc::{multiply, rotate};
pub use principal::{Principal, principal};
use serde::{Deserialize, Serialize};

pub const PRECISION: &str = if cfg!(feature = "f32") { "f32" } else { "f64" };
pub type V3 = [f64; 3];
pub fn inverse([x, y, z, w]: [f64; 4]) -> [f64; 4] {
    [-x, -y, -z, w]
}
fn add(a: V3, b: V3) -> V3 {
    [0, 1, 2].map(|i| a[i] + b[i])
}
fn sub(a: V3, b: V3) -> V3 {
    [0, 1, 2].map(|i| a[i] - b[i])
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn initial(a: &Assembly) -> Result<Vec<InitialBody>, String> {
    a.bodies
        .iter()
        .map(|body| {
            let rotation_xyzw = if body.is_ground() {
                [0., 0., 0., 1.]
            } else {
                principal(body.inertia_kg_m2)?.rotation
            };
            Ok(InitialBody {
                centre_m: body.centre_m,
                rotation_xyzw,
                ..Default::default()
            })
        })
        .collect()
}

#[derive(Clone)]
struct Joint {
    kind: MateKind,
    ends: [usize; 2],
    anchors: [V3; 2],
    axis: V3,
    limits: Option<(f64, f64)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub mate: usize,
    pub q: f64,
    pub rate: f64,
    pub limit: bool,
    pub axis: V3,
    pub point_m: V3,
    /// Free motion outside the editor's single travel coordinate. Planar
    /// joints have two translations, cylindrical joints have a free twist.
    pub free_translation_m: V3,
    pub free_rotation_rad: f64,
    /// Reaction acting on the second occurrence. Moment is about the anchor.
    pub force_n: V3,
    pub moment_nm: V3,
    pub joint_power_w: f64,
}

pub struct Support {
    pub body: usize,
    pub point_m: V3,
    pub force_n: V3,
}

pub struct Mechanism {
    support: Vec<[f64; 6]>,
    driven: Driven,
    joints: Vec<Joint>,
    initial: Vec<InitialBody>,
    // (child body, parent body, index of their mate) in tree order.
    tree: Vec<(usize, usize, usize)>,
    root: usize,
    dt_ns: u64,
    tick: u64,
}

impl Mechanism {
    /// Half extents are for inertial envelopes. Contact at the wheels is
    /// resolved in the floor study, so a bounding box cannot invent a collision.
    pub fn new(
        a: &Assembly,
        root: usize,
        settings: &StudySettings,
        half: &[V3],
    ) -> Result<Self, String> {
        if root >= a.bodies.len() || a.bodies[root].is_ground() || a.bodies.len() > 65 {
            return Err("Select one of up to 64 moving bodies as the chassis".into());
        }
        let mut bodies = a.bodies.clone();
        let initial = initial(a)?;
        if !settings.initial.bodies.is_empty() && settings.initial.bodies != initial {
            return Err("The initial poses or inertia changed. Save the study again".into());
        }
        for body in &mut bodies {
            if body.is_ground() {
                continue;
            }
            let p = principal(body.inertia_kg_m2)?;
            body.inertia_kg_m2 =
                [0, 1, 2].map(|i| [0, 1, 2].map(|j| if i == j { p.inertia[i] } else { 0. }));
        }
        let constraints = a
            .constraints
            .iter()
            .zip(&a.sources)
            .filter_map(|(constraint, source)| {
                matches!(source, Source::Mate(_)).then_some(constraint.clone())
            })
            .collect::<Vec<_>>();
        let mut f =
            study::to_fixture(&bodies, &constraints, settings, half).map_err(|e| e.to_string())?;
        f.bodies[root].mode = Mode::Fixed;
        let mut axes = Vec::new();
        let mut joints = Vec::new();
        for (m, c) in f.mates.iter_mut().zip(&constraints) {
            let axis = c.anchor_a.axis(2);
            for (i, &body) in m.bodies.iter().enumerate() {
                let back = inverse(initial[body].rotation_xyzw);
                m.anchors[i] = rotate(back, m.anchors[i]);
                m.axes[i] = rotate(back, axis);
            }
            axes.push(axis);
            joints.push(Joint {
                kind: c.kind,
                ends: m.bodies,
                anchors: m.anchors,
                axis: m.axes[0],
                limits: c.limits,
            });
        }
        let mut seen = vec![false; bodies.len()];
        seen[root] = true;
        let mut queue = std::collections::VecDeque::from([root]);
        let mut tree = vec![];
        let mut walked = vec![false; joints.len()];
        while let Some(parent) = queue.pop_front() {
            for (i, joint) in joints.iter().enumerate() {
                if walked[i] || !joint.ends.contains(&parent) {
                    continue;
                }
                let child = if joint.ends[0] == parent {
                    joint.ends[1]
                } else {
                    joint.ends[0]
                };
                if seen[child] {
                    return Err(format!(
                        "Mate {} closes a redundant load path. Unique joint reactions require a tree",
                        i + 1
                    ));
                }
                seen[child] = true;
                walked[i] = true;
                tree.push((child, parent, i));
                queue.push_back(child);
            }
        }
        if let Some(i) = bodies
            .iter()
            .enumerate()
            .position(|(i, b)| !b.is_ground() && !seen[i])
        {
            return Err(format!(
                "Join body {i} to the chassis before prescribing a common base motion"
            ));
        }
        let starts = initial
            .iter()
            .map(|b| Initial {
                rotation: b.rotation_xyzw,
                velocity: b.velocity_m_s,
                spin: b.spin_rad_s,
                damping: 0.,
                memberships: 1,
                filter: 0,
            })
            .collect::<Vec<_>>();
        let mut driven = Driven::new(f, &starts, 12).map_err(|e| e.to_string())?;
        driven.align_mates(&axes).map_err(|e| e.to_string())?;
        Ok(Self {
            driven,
            support: vec![[0.; 6]; bodies.len()],
            joints,
            tree,
            initial,
            root,
            dt_ns: settings.step_ns,
            tick: 0,
        })
    }

    pub fn state(&self, body: usize) -> Result<BodyState, String> {
        let s = self.driven.state(body).ok_or("Missing mapped body")?;
        if s.at
            .iter()
            .chain(&s.rotation)
            .chain(&s.velocity)
            .chain(&s.spin)
            .any(|v| !v.is_finite())
        {
            return Err(format!(
                "Body {body} became nonfinite at tick {}",
                self.tick
            ));
        }
        Ok(s)
    }
    pub fn orientation_change(&self, i: usize) -> Result<[f64; 4], String> {
        let current = self.state(i)?;
        Ok(multiply(
            current.rotation,
            inverse(self.initial[i].rotation_xyzw),
        ))
    }
    pub fn centres(&self) -> Result<Vec<V3>, String> {
        (0..self.initial.len())
            .map(|i| self.state(i).map(|v| v.at))
            .collect()
    }
    pub fn at_rest(&self) -> bool {
        (0..self.initial.len()).all(|i| {
            self.state(i)
                .is_ok_and(|b| dot(b.velocity, b.velocity) < 1e-12 && dot(b.spin, b.spin) < 1e-12)
        })
    }

    pub fn readings(&self) -> Result<Vec<Reading>, String> {
        let mut sums = vec![[0.; 6]; self.initial.len()];
        let mut reactions = vec![[0.; 6]; self.joints.len()];
        if self.tick > 0 {
            for &(child, parent, i) in self.tree.iter().rev() {
                let local = self
                    .driven
                    .balance(child)
                    .ok_or("Missing momentum balance")?;
                let sign = if self.joints[i].ends[1] == child {
                    1.
                } else {
                    -1.
                };
                for d in 0..6 {
                    let carried = sums[child][d] + local[d] - self.support[child][d];
                    reactions[i][d] = sign * carried;
                    sums[parent][d] += carried;
                }
            }
        }
        let mut readings = vec![];
        for (i, j) in self.joints.iter().enumerate() {
            let [a, b] = j.ends;
            let before = self.state(a)?;
            let after = self.state(b)?;
            let axis = rotate(before.rotation, j.axis);
            let arm1 = rotate(before.rotation, j.anchors[0]);
            let arm2 = rotate(after.rotation, j.anchors[1]);
            let point_m = add(after.at, arm2);
            let delta = sub(point_m, add(before.at, arm1));
            let v = sub(
                add(after.velocity, cross(after.spin, arm2)),
                add(before.velocity, cross(before.spin, arm1)),
            );
            let omega = sub(after.spin, before.spin);
            let change = multiply(
                self.orientation_change(b)?,
                inverse(self.orientation_change(a)?),
            );
            let vector = [change[0], change[1], change[2]];
            let angle = 2. * dot(vector, vector).sqrt().atan2(change[3].abs());
            let (q, rate) = match j.kind {
                MateKind::Revolute | MateKind::Planar => {
                    let theta = 2. * dot([change[0], change[1], change[2]], axis).atan2(change[3]);
                    (theta.sin().atan2(theta.cos()), dot(omega, axis))
                }
                MateKind::Prismatic | MateKind::Cylindrical => (dot(delta, axis), dot(v, axis)),
                MateKind::Spherical => (angle, dot(omega, omega).sqrt()),
                MateKind::Fixed => (0., 0.),
            };
            let limit = j
                .limits
                .is_some_and(|(lo, hi)| q <= lo + 1e-7 || q >= hi - 1e-7);
            let [x, y, z, rx, ry, rz] = reactions[i];
            let force_n = [x, y, z];
            let moment_nm = sub([rx, ry, rz], cross(point_m, force_n));
            // Compare twists at the same point as the wrench. The two
            // attachment points can be separated along a translating mate.
            let relative = sub(v, cross(before.spin, delta));
            let joint_power_w = dot(force_n, relative) + dot(moment_nm, omega);
            if !joint_power_w.is_finite() {
                return Err(format!("Nonfinite joint balance on mate {}", i + 1));
            }
            readings.push(Reading {
                mate: i,
                q,
                rate,
                limit,
                axis,
                point_m,
                free_translation_m: if j.kind == MateKind::Planar { delta } else { [0.; 3] },
                free_rotation_rad: match j.kind {
                    MateKind::Planar | MateKind::Cylindrical | MateKind::Spherical => angle,
                    _ => 0.,
                },
                force_n,
                moment_nm,
                joint_power_w,
            });
        }
        Ok(readings)
    }

    /// A positive effort acts from the first body on the second.
    pub fn advance(&mut self, gravity: V3, efforts: &[f64]) -> Result<(), String> {
        self.advance_supported(gravity, efforts, &[])
    }
    /// Floor forces enter the pod dynamics at their contact points. They are
    /// external to the tree and must be removed from its momentum residual.
    pub fn advance_supported(
        &mut self,
        gravity: V3,
        efforts: &[f64],
        supports: &[Support],
    ) -> Result<(), String> {
        if efforts.len() != self.joints.len() {
            return Err("Give one effort per mapped mate".into());
        }
        let mut loads = vec![Load::default(); self.initial.len()];
        self.support.fill([0.; 6]);
        for s in supports {
            let i = s.body;
            let arm = sub(s.point_m, self.state(i)?.at);
            loads[i].force = add(loads[i].force, s.force_n);
            loads[i].torque = add(loads[i].torque, cross(arm, s.force_n));
            let about_origin = cross(s.point_m, s.force_n);
            for d in 0..3 {
                self.support[i][d] += s.force_n[d];
                self.support[i][d + 3] += about_origin[d]
            }
        }
        for (j, &effort) in self.joints.iter().zip(efforts) {
            if effort == 0. {
                continue;
            }
            let axis = rotate(self.state(j.ends[0])?.rotation, j.axis);
            for (n, &body) in j.ends.iter().enumerate() {
                let action = axis.map(|v| v * effort * if n == 1 { 1. } else { -1. });
                match j.kind {
                    MateKind::Revolute => loads[body].torque = add(loads[body].torque, action),
                    MateKind::Prismatic => {
                        let arm = rotate(self.state(body)?.rotation, j.anchors[n]);
                        loads[body].force = add(loads[body].force, action);
                        loads[body].torque = add(loads[body].torque, cross(arm, action));
                    }
                    _ => {
                        return Err(
                            "Apply motor efforts only to revolute or prismatic mates".into()
                        );
                    }
                }
            }
        }
        for &(i, _, _) in &self.tree {
            self.driven.load(i, loads[i]).map_err(|e| e.to_string())?;
        }
        self.driven.gravity(gravity).map_err(|e| e.to_string())?;
        self.driven.step(self.dt_ns).map_err(|e| e.to_string())?;
        self.tick += 1;
        Ok(())
    }
    pub fn root(&self) -> usize {
        self.root
    }
}
