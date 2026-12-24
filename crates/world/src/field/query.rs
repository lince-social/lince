use super::extract::Products;
use super::{BrickKey, DistanceField, SIDE};
use crate::math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub point: Vec3,
    pub normal: Vec3,
    pub depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub floor: f32,
    pub ceiling: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figure {
    pub radius: f32,
    pub height: f32,
    pub step: f32,
    pub min_up: f32,
}

impl Figure {
    pub fn segment(&self, feet: Vec3) -> (Vec3, Vec3) {
        (
            feet + Vec3::Z * self.radius,
            feet + Vec3::Z * (self.height - self.radius).max(self.radius),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rest {
    pub feet: Vec3,
    pub normal: Vec3,
    pub clearance: f32,
}

impl DistanceField {
    fn cell(&self, p: Vec3) -> ([f32; 8], Vec3) {
        let s = p * (1.0 / self.sample);
        let base = [s.x.floor(), s.y.floor(), s.z.floor()];
        let f = Vec3::new(s.x - base[0], s.y - base[1], s.z - base[2]);
        let b = base.map(|v| v as i32);
        let mut c = [0f32; 8];
        for (n, v) in c.iter_mut().enumerate() {
            let at = [
                b[0] + (n & 1) as i32,
                b[1] + ((n >> 1) & 1) as i32,
                b[2] + ((n >> 2) & 1) as i32,
            ];
            *v = self.metres(self.value(at));
        }
        (c, f)
    }

    pub fn distance(&self, p: Vec3) -> f32 {
        let (c, f) = self.cell(p);
        let x00 = c[0] + (c[1] - c[0]) * f.x;
        let x10 = c[2] + (c[3] - c[2]) * f.x;
        let x01 = c[4] + (c[5] - c[4]) * f.x;
        let x11 = c[6] + (c[7] - c[6]) * f.x;
        let y0 = x00 + (x10 - x00) * f.y;
        let y1 = x01 + (x11 - x01) * f.y;
        y0 + (y1 - y0) * f.z
    }

    pub fn gradient(&self, p: Vec3) -> Vec3 {
        let (c, f) = self.cell(p);
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let gx = lerp(
            lerp(c[1] - c[0], c[3] - c[2], f.y),
            lerp(c[5] - c[4], c[7] - c[6], f.y),
            f.z,
        );
        let gy = lerp(
            lerp(c[2] - c[0], c[3] - c[1], f.x),
            lerp(c[6] - c[4], c[7] - c[5], f.x),
            f.z,
        );
        let gz = lerp(
            lerp(c[4] - c[0], c[5] - c[1], f.x),
            lerp(c[6] - c[2], c[7] - c[3], f.x),
            f.y,
        );
        let g = Vec3::new(gx, gy, gz);
        if g.length_squared() > 0.0 {
            g.normalize_or_zero()
        } else {
            let e = self.sample;
            Vec3::new(
                self.distance(p + Vec3::X * e) - self.distance(p - Vec3::X * e),
                self.distance(p + Vec3::Y * e) - self.distance(p - Vec3::Y * e),
                self.distance(p + Vec3::Z * e) - self.distance(p - Vec3::Z * e),
            )
            .normalize_or_zero()
        }
    }

    pub fn max_radius(&self) -> f32 {
        self.band - self.sample
    }

    pub fn sphere_contact(&self, centre: Vec3, radius: f32) -> Option<Contact> {
        let d = self.distance(centre);
        if d >= radius {
            return None;
        }
        let normal = self.gradient(centre);
        Some(Contact {
            point: centre - normal * d,
            normal,
            depth: radius - d,
        })
    }

    pub fn ray(&self, origin: Vec3, dir: Vec3, t_max: f32) -> Option<(f32, Vec3)> {
        let mut t = 0.0f32;
        let mut prev = self.distance(origin);
        if prev < 0.0 {
            return Some((0.0, -dir));
        }
        let min_step = self.sample * 0.25;
        while t < t_max {
            let step = prev.max(min_step);
            let next_t = (t + step).min(t_max);
            let d = self.distance(origin + dir * next_t);
            if d < 0.0 {
                let (mut lo, mut hi) = (t, next_t);
                for _ in 0..24 {
                    let mid = 0.5 * (lo + hi);
                    if self.distance(origin + dir * mid) < 0.0 {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                return Some((hi, self.gradient(origin + dir * lo)));
            }
            if next_t >= t_max {
                break;
            }
            t = next_t;
            prev = d;
        }
        None
    }

    fn sample_z_range(&self) -> Option<(i32, i32)> {
        let side = SIDE as i32;
        let (lo, hi) = self
            .bricks
            .keys()
            .fold((i32::MAX, i32::MIN), |(lo, hi), k| {
                (lo.min(k.0[2]), hi.max(k.0[2]))
            });
        if lo > hi {
            return None;
        }
        Some((lo * side - 1, hi * side + side))
    }

    pub fn column(&self, x: i32, y: i32) -> Vec<Span> {
        let Some((z0, z1)) = self.sample_z_range() else {
            return Vec::new();
        };
        self.column_in(x, y, z0, z1)
    }

    fn column_in(&self, x: i32, y: i32, z0: i32, z1: i32) -> Vec<Span> {
        let h = self.sample;
        let mut spans = Vec::new();
        let mut floor: Option<f32> = None;
        let mut prev = self.metres(self.value([x, y, z0]));
        for z in z0 + 1..=z1 {
            let v = self.metres(self.value([x, y, z]));
            if (prev < 0.0) != (v < 0.0) {
                let at = (z as f32 - 1.0 + prev / (prev - v)) * h;
                if prev < 0.0 {
                    floor = Some(at);
                } else if let Some(f) = floor.take() {
                    spans.push(Span {
                        floor: f,
                        ceiling: at,
                    });
                }
            }
            prev = v;
        }
        if let Some(f) = floor {
            spans.push(Span {
                floor: f,
                ceiling: f32::INFINITY,
            });
        }
        spans
    }

    pub fn walkable(&self, x: f32, y: f32, figure: &Figure) -> Vec<Span> {
        let (sx, sy) = (
            (x / self.sample).round() as i32,
            (y / self.sample).round() as i32,
        );
        self.column(sx, sy)
            .into_iter()
            .filter(|s| s.ceiling - s.floor >= figure.height)
            .filter(|s| {
                let p = Vec3::new(x, y, s.floor);
                self.gradient(p).z >= figure.min_up
            })
            .collect()
    }

    pub fn spans(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<([i32; 2], Vec<Span>)> {
        let Some((z0, z1)) = self.sample_z_range() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for y in y0..=y1 {
            for x in x0..=x1 {
                let s = self.column_in(x, y, z0, z1);
                if !s.is_empty() {
                    out.push(([x, y], s));
                }
            }
        }
        out
    }
}

pub fn nearest(
    field: &DistanceField,
    products: &Products,
    p: Vec3,
    max: f32,
) -> Option<(f32, Vec3, Vec3)> {
    let side = SIDE as f32 * field.sample();
    let lo = ((p - Vec3::splat(max)) * (1.0 / side))
        .to_array()
        .map(|v| v.floor() as i32);
    let hi = ((p + Vec3::splat(max)) * (1.0 / side))
        .to_array()
        .map(|v| v.floor() as i32);
    let mut best: Option<crate::bvh::Contact> = None;
    let mut limit = max;
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let Some(b) = products.get(BrickKey([x, y, z])) else {
                    continue;
                };
                if let Some(c) = b.collider.nearest(p, limit) {
                    limit = c.distance;
                    best = Some(c);
                }
            }
        }
    }
    let c = best?;
    let inside = field.distance(p) < 0.0;
    let normal = if inside { -c.normal } else { c.normal };
    let d = if inside { -c.distance } else { c.distance };
    Some((d, normal, c.point))
}

pub fn capsule_contact(
    field: &DistanceField,
    products: &Products,
    a: Vec3,
    b: Vec3,
    radius: f32,
) -> Option<Contact> {
    let spacing = (radius * 0.25).min(field.sample()).max(1e-6);
    let n = ((b - a).length() / spacing).ceil().max(1.0) as usize;
    let mut deepest: Option<Contact> = None;
    for i in 0..=n {
        let p = a.lerp(b, i as f32 / n as f32);
        let found = if radius <= field.max_radius() {
            field.sphere_contact(p, radius)
        } else {
            nearest(field, products, p, radius)
                .filter(|(d, _, _)| *d < radius)
                .map(|(d, normal, point)| Contact {
                    point,
                    normal,
                    depth: radius - d,
                })
        };
        if let Some(c) = found
            && deepest.is_none_or(|e| c.depth > e.depth)
        {
            deepest = Some(c);
        }
    }
    deepest
}

fn clearance(
    field: &DistanceField,
    products: &Products,
    a: Vec3,
    b: Vec3,
    radius: f32,
    max: f32,
) -> (f32, Option<Vec3>) {
    let spacing = (radius * 0.25).min(field.sample()).max(1e-6);
    let n = ((b - a).length() / spacing).ceil().max(1.0) as usize;
    let mut least = max;
    let mut normal = None;
    for i in 0..=n {
        let p = a.lerp(b, i as f32 / n as f32);
        if let Some((d, nrm, _)) = nearest(field, products, p, radius + max) {
            let gap = d - radius;
            if gap < least {
                least = gap;
                normal = Some(nrm);
            }
        } else if field.distance(p) < 0.0 {
            return (-radius, Some(Vec3::Z));
        }
    }
    (least, normal)
}

pub fn drop_figure(
    field: &DistanceField,
    products: &Products,
    figure: &Figure,
    feet: Vec3,
    fall: f32,
) -> Option<Rest> {
    let tolerance = field.sample() * 0.05;
    let reach = field.sample() * 4.0;
    let mut z = feet.z;
    let floor = feet.z - fall;
    let at = |z: f32| Vec3::new(feet.x, feet.y, z);
    let (a, b) = figure.segment(at(z));
    let (mut gap, _) = clearance(field, products, a, b, figure.radius, reach);
    if gap < 0.0 {
        return None;
    }
    loop {
        if gap <= tolerance {
            let (a, b) = figure.segment(at(z));
            let (g, n) = clearance(field, products, a, b, figure.radius, reach);
            return Some(Rest {
                feet: at(z),
                normal: n.unwrap_or(Vec3::Z),
                clearance: g.max(0.0),
            });
        }
        if z <= floor {
            return None;
        }
        z = (z - (gap - tolerance * 0.5).max(tolerance * 0.5)).max(floor);
        let (a, b) = figure.segment(at(z));
        gap = clearance(field, products, a, b, figure.radius, reach).0;
        if gap < 0.0 {
            z -= gap;
            gap = 0.0;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Route {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub start_z: f32,
    pub stride: f32,
    pub fall: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Walk {
    pub path: Vec<Rest>,
    pub blocked: Option<&'static str>,
}

pub fn walk(field: &DistanceField, products: &Products, figure: &Figure, route: &Route) -> Walk {
    let Route {
        from,
        to,
        start_z,
        stride,
        fall,
    } = *route;
    let total = ((to[0] - from[0]).powi(2) + (to[1] - from[1]).powi(2)).sqrt();
    let steps = (total / stride).ceil().max(1.0) as usize;
    let mut path = Vec::new();
    let mut z = start_z;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let (x, y) = (
            from[0] + (to[0] - from[0]) * t,
            from[1] + (to[1] - from[1]) * t,
        );
        let ok = field
            .walkable(x, y, figure)
            .iter()
            .any(|s| (z - fall..=z + figure.step).contains(&s.floor));
        if !ok {
            return Walk {
                path,
                blocked: Some("no walkable floor within a step"),
            };
        }
        match drop_figure(
            field,
            products,
            figure,
            Vec3::new(x, y, z + figure.step),
            figure.step + fall,
        ) {
            Some(rest) => {
                z = rest.feet.z;
                path.push(rest);
            }
            None => {
                return Walk {
                    path,
                    blocked: Some("a wall higher than a step"),
                };
            }
        }
    }
    Walk {
        path,
        blocked: None,
    }
}
