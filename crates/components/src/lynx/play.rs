use super::behavior::{Motion, Scene};
use super::gait::{
    Ground, Paw, Sample, Walk, add, bearing, facing, length, mix, rotate, scale, smooth, sub, turn,
};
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
            p = scale(
                p,
                ((r + 0.70).max(length(self.get(index))) / length(p).max(0.001)).min(1.),
            );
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
        add(origin, rotate([-0.266, -0.426], heading))
    }
}

pub(super) fn in_flight(
    origin: Ground,
    start: Ground,
    end: Ground,
    t: f32,
    push: bool,
    mind: bool,
) -> (Ground, f32) {
    let u = if mind {
        smooth((t - 0.16) / 1.57)
    } else if push {
        let u = ((t - 0.402) / 0.581).clamp(0., 1.);
        1. - (1. - u).powi(2)
    } else {
        smooth((t - 0.5) / 0.215)
    };
    let height = 4. * u * (1. - u);
    if mind && !push && u > 0. && u < 1. {
        let a = sub(start, origin);
        let b = sub(end, origin);
        let arc = turn(bearing(a), bearing(b));
        let r = length(b) + (length(a) - length(b)) * (1. - u).powi(2);
        let distance = r + 0.21 * height * arc.abs().min(1.);
        let dir = bearing(a) + arc * u * u;
        return (add(origin, scale(facing(dir), distance)), 0.37 * height);
    }
    (mix(start, end, u), if mind { 0.37 * height } else { 0. })
}

pub(super) fn guide(sample: &mut Sample, offset: Ground, t: f32, pull: bool) {
    let pulse =
        |a: f32, b: f32, c: f32, d: f32| smooth((t - a) / (b - a)) * smooth((d - t) / (d - c));
    let steer = pulse(0.19, 0.385, 0.545, 0.765);
    let mut paw = [Paw::default(); 4];
    let mut x = steer * offset[0];
    let mut y = steer * offset[1];
    let mut z = 0.;
    if pull {
        x -= 0.13 * pulse(0.424, 0.511, 0.591, 0.719);
        y -= 0.052 * pulse(0.367, 0.507, 0.590, 0.701);
        z = 0.125 * pulse(0.245, 0.45, 0.565, 0.74) + 0.011 * pulse(0.598, 0.635, 0.65, 0.71)
            - 0.011 * pulse(0.526, 0.577, 0.585, 0.627);
    }
    paw[1].shift = [x, y, z];
    sample.paws = Some(paw);
}

pub(super) fn avoid(scene: &mut Scene, score: &Rig, motion: Motion) {
    if !scene.show_objects || scene.objects.positions().is_empty() {
        return;
    }
    if let Some(mut paws) = scene.sample.paws {
        let mut pads = None;
        let mut raise = [0f32; 4];
        for &object in scene.objects.positions() {
            let delta = sub(object, scene.position);
            if length(delta) > 1.2 {
                continue;
            }
            let local = rotate(delta, -scene.heading);
            let points = pads.get_or_insert_with(|| score.pads(scene.sample));
            for (i, paw) in paws.iter().enumerate() {
                let [x, y, z] = points[i];
                let [a, b, c] = paw.shift;
                let pad = add([x + a, y + b], rotate([0., -0.045], paw.yaw));
                let near = smooth((0.434 - length(sub(local, pad))) / 0.30);
                let lift = ((z + c - 0.046) / 0.174).clamp(0., 1.);
                raise[i] = raise[i].max(near * lift * (1. - 0.86 * lift) * 0.271);
            }
        }
        for (paw, lift) in paws.iter_mut().zip(raise) {
            paw.shift[2] += lift;
        }
        scene.sample.paws = Some(paws);
        return;
    }
    let pulse = |clip: usize, a: f32, b: f32, c: f32, d: f32| {
        let t = scene.sample.frame - score.starts[clip] as f32;
        smooth((t - a) / (b - a)) * smooth((d - t) / (d - c))
    };
    let clearance = match motion {
        Motion::Jump => [(0.817, pulse(3, 13., 20., 22., 27.)); 2],
        Motion::Reach => [(0.658, pulse(8, 23., 28., 31., 39.)); 2],
        Motion::Swat => [(0., 0.), (0.838, pulse(2, 5., 9., 13., 18.))],
        Motion::Lowering | Motion::Lying | Motion::Rising => [
            (0.750, pulse(4, 1., 10., 131., 143.)),
            (0.715, pulse(4, 13.5, 22.5, 120., 130.)),
        ],
        _ => return,
    };
    for &object in scene.objects.positions() {
        let [x, y] = rotate(sub(object, scene.position), -scene.heading);
        if y > -0.47 || x.abs() > 0.27 {
            continue;
        }
        for (i, (reach, weight)) in clearance.into_iter().enumerate() {
            if weight <= 0. || -y >= reach {
                continue;
            }
            let paws = scene.sample.paws.get_or_insert_with(Default::default);
            let shift = &mut paws[i].shift;
            if motion == Motion::Swat {
                let across = (x - x.clamp(-0.134, 0.035)).abs();
                let up =
                    0.147 * weight * smooth((0.172 - across) / 0.061) * smooth((reach + y) / 0.044);
                shift[2] = shift[2].max(up);
            } else {
                let across = (x - [0.098, -0.098][i]).abs();
                let near = smooth((0.165 - across) / 0.086);
                let move_back = (reach + y).min(0.178) * near * weight;
                shift[1] = shift[1].max(move_back);
            }
        }
    }
}
