use super::bind::{Bind, Surface};
use super::rig::{Rig, Xform};
use crate::math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sphere {
    pub centre: Vec3,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub fn around(points: impl IntoIterator<Item = Vec3>) -> Option<Aabb> {
        let mut it = points.into_iter();
        let first = it.next()?;
        Some(it.fold(
            Aabb {
                min: first,
                max: first,
            },
            |b, p| Aabb {
                min: b.min.min(p),
                max: b.max.max(p),
            },
        ))
    }

    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x
            && p.y >= self.min.y
            && p.z >= self.min.z
            && p.x <= self.max.x
            && p.y <= self.max.y
            && p.z <= self.max.z
    }

    pub fn holds(&self, s: &Sphere) -> bool {
        let r = Vec3::splat(s.radius);
        self.contains(s.centre - r) && self.contains(s.centre + r)
    }

    pub fn volume(&self) -> f32 {
        let d = (self.max - self.min).max(Vec3::ZERO);
        d.x * d.y * d.z
    }

    pub fn margin(&self, p: Vec3) -> f32 {
        let lo = p - self.min;
        let hi = self.max - p;
        lo.min(hi).min_element()
    }
}

const PAD: f32 = 1e-5;
const PAD_FRACTION: f32 = 1e-5;

#[derive(Clone, Debug, PartialEq)]
pub struct JointSpheres {
    pub spheres: Vec<Option<Sphere>>,
}

impl JointSpheres {
    pub fn of(bind: &Bind, rig: &Rig, surface: &Surface) -> JointSpheres {
        let mut slack = vec![0.0f32; surface.positions.len()];
        for m in &bind.morphs {
            for &(i, d) in &m.deltas {
                if let Some(s) = slack.get_mut(i as usize) {
                    *s += d.length();
                }
            }
        }
        let spheres = (0..rig.len())
            .map(|j| {
                let ib = bind.inverse_bind.get(j)?;
                let mut points: Vec<(Vec3, f32)> = surface
                    .positions
                    .iter()
                    .zip(&bind.influences)
                    .zip(&slack)
                    .filter(|((_, inf), _)| {
                        inf.iter()
                            .any(|x| x.weight > 0.0 && usize::from(x.joint) == j)
                    })
                    .map(|((p, _), s)| (ib.apply(*p), *s))
                    .collect();
                points.extend(
                    bind.attachments
                        .iter()
                        .filter(|a| usize::from(a.joint) == j)
                        .map(|a| (a.offset.translation, a.radius)),
                );
                let lo = points
                    .iter()
                    .map(|(p, s)| *p - Vec3::splat(*s))
                    .reduce(Vec3::min)?;
                let hi = points
                    .iter()
                    .map(|(p, s)| *p + Vec3::splat(*s))
                    .reduce(Vec3::max)?;
                let centre = (lo + hi) * 0.5;
                let radius = points
                    .iter()
                    .map(|(p, s)| (*p - centre).length() + s)
                    .fold(0.0f32, f32::max);
                Some(Sphere {
                    centre,
                    radius: radius * (1.0 + PAD_FRACTION) + PAD,
                })
            })
            .collect();
        JointSpheres { spheres }
    }

    pub fn carried(&self, joints: &[Xform]) -> Vec<Sphere> {
        self.spheres
            .iter()
            .zip(joints)
            .filter_map(|(s, j)| {
                s.map(|s| Sphere {
                    centre: j.apply(s.centre),
                    radius: s.radius,
                })
            })
            .collect()
    }

    pub fn bounds(&self, joints: &[Xform]) -> Option<Aabb> {
        let carried = self.carried(joints);
        let lo = carried
            .iter()
            .map(|s| s.centre - Vec3::splat(s.radius))
            .reduce(Vec3::min)?;
        let hi = carried
            .iter()
            .map(|s| s.centre + Vec3::splat(s.radius))
            .reduce(Vec3::max)?;
        Some(Aabb { min: lo, max: hi })
    }
}
