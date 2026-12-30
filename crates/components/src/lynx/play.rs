use super::gait::{Ground, Walk, add, bearing, facing, length, mix, rotate, scale, smooth, sub};
use super::skeleton::Rig;

pub const COLORS: [[u8; 3]; 4] = [
    [250, 174, 85],
    [89, 186, 166],
    [144, 159, 255],
    [232, 119, 137],
];
pub const ARRANGEMENT: [Ground; 4] = [[-0.09, -0.716], [1.16, 0.04], [-0.92, 0.81], [0.64, -1.25]];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Objects {
    positions: [Ground; 4],
    count: u8,
}

impl Default for Objects {
    fn default() -> Self {
        Self {
            positions: ARRANGEMENT,
            count: 1,
        }
    }
}

impl Objects {
    pub fn new(points: &[Ground]) -> Result<Self, &'static str> {
        if points.len() > 4 {
            return Err("Choose up to four play objects");
        }
        let mut out = Self {
            count: points.len() as u8,
            ..Self::default()
        };
        for (i, &p) in points.iter().enumerate() {
            if !(0.65..=12.).contains(&length(p))
                || points[..i].iter().any(|&q| length(sub(q, p)) < 0.20)
            {
                return Err("Space objects 20 cm apart, between 0.65 and 12 metres from home");
            }
            out.positions[i] = p;
        }
        Ok(out)
    }

    pub fn positions(&self) -> &[Ground] {
        &self.positions[..self.count as usize]
    }

    pub fn nearest(&self, p: Ground) -> Option<u8> {
        self.positions()
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| length(sub(**a, p)).total_cmp(&length(sub(**b, p))))
            .map(|(i, _)| i as u8)
    }

    pub(crate) fn get(self, index: u8) -> Ground {
        self.positions[index as usize]
    }

    pub(crate) fn set(&mut self, index: u8, p: Ground) {
        self.positions[index as usize] = p;
    }

    pub(crate) fn move_to(self, index: u8, end: Ground, radius: Option<f32>) -> Ground {
        let mut p = end;
        for (i, &other) in self.positions().iter().enumerate() {
            if i == index as usize {
                continue;
            }
            let gap = sub(p, other);
            if length(gap) < 0.15 {
                p = add(other, scale(facing(bearing(gap)), 0.15));
            }
        }
        if let Some(r) = radius {
            p = scale(p, ((r - 0.12) / length(p).max(0.001)).min(1.));
        }
        p
    }
}

#[derive(Default)]
pub(super) struct Rolling {
    tick: usize,
    velocity: [Ground; 4],
}

impl Rolling {
    pub fn clear_velocity(&mut self) {
        self.velocity = [[0., 0.]; 4];
    }

    pub fn step(
        &mut self,
        rig: &Rig,
        walk: &Walk,
        elapsed: f32,
        objects: &mut Objects,
        aim: Option<u8>,
        radius: Option<f32>,
    ) {
        const HZ: f32 = 60.;
        let end = (elapsed * HZ + 0.0001) as usize;
        while self.tick < end {
            self.tick += 1;
            let time = self.tick as f32 / HZ;
            let (sample, position, angle) = walk.at(rig, time);
            let mut feet = None;
            for i in 0..objects.count {
                let mut object = objects.get(i);
                let v = &mut self.velocity[i as usize];
                if length(sub(object, position)) > 1.2 && *v == [0., 0.] {
                    continue;
                }
                let offset = rotate(sub(object, position), -angle);
                let side = if offset[0] < 0. { -1. } else { 1. };
                if offset[0].abs() < 0.38 && offset[1].abs() < 0.86 {
                    let pads = feet.get_or_insert_with(|| {
                        let p = rig.pads(sample);
                        let shift = sample.paws.unwrap();
                        std::array::from_fn::<_, 4, _>(|j| {
                            let [x, y, z] = p[j];
                            let [a, b, c] = shift[j].shift;
                            [x + a, y + b - 0.04, z + c]
                        })
                    });
                    for &[x, y, z] in pads.iter() {
                        let delta = sub(offset, [x, y]);
                        let gap = length(delta);
                        if gap
                            < (if aim == Some(i) { 0.142 } else { 0.184 })
                                + 0.08 * (0.21 - z).max(0.)
                        {
                            let normal = scale(delta, 1. / gap.max(0.01));
                            let outward = if offset[0].abs() < 0.10 {
                                if delta[0] < 0. { -1. } else { 1. }
                            } else {
                                side
                            };
                            let push = add(scale(normal, 0.62), [outward * 1.12, -0.39]);
                            *v =
                                rotate(scale(push, (1.5 / length(push).max(0.001)).min(1.)), angle);
                            if gap < 0.126 {
                                object = add(
                                    object,
                                    rotate(scale(normal, (0.126 - gap).min(0.006)), angle),
                                );
                            }
                            break;
                        }
                    }
                    if offset[0].abs() < 0.16 && offset[1].abs() < 0.45 {
                        *v = rotate([side * 1.22, -0.29], angle);
                    }
                }
                if *v == [0., 0.] {
                    continue;
                }
                let dt = smooth((walk.duration - time) / 0.27) / HZ;
                object = objects.move_to(i, add(object, scale(*v, dt)), radius);
                objects.set(i, object);
                *v = scale(*v, 0.944);
                if length(*v) < 0.018 {
                    *v = [0., 0.];
                }
            }
        }
    }
}

pub(super) fn reach(origin: Ground, heading: f32) -> Ground {
    add(origin, rotate(ARRANGEMENT[0], heading))
}

pub(super) fn toss(origin: Ground, heading: f32, start: Ground, push: bool, mind: bool) -> Ground {
    let delta = sub(start, origin);
    let bearing = if length(delta) > 0.01 {
        bearing(delta)
    } else {
        heading
    };
    if push {
        add(
            start,
            scale(facing(bearing), if mind { 1.26 } else { 0.92 }),
        )
    } else if mind {
        reach(origin, heading)
    } else {
        add(origin, rotate([0.266, -0.426], heading))
    }
}

pub(super) fn in_flight(
    start: Ground,
    end: Ground,
    t: f32,
    push: bool,
    mind: bool,
) -> (Ground, f32) {
    let u = if mind {
        smooth((t - 0.16) / 1.57)
    } else {
        let u = ((t - 0.45) / 0.55).clamp(0., 1.);
        if push {
            1. - (1. - u).powi(3)
        } else {
            smooth(u)
        }
    };
    let lift = if mind { 0.37 * (4. * u * (1. - u)) } else { 0. };
    (mix(start, end, u), lift)
}
