use super::{Form, Node, Space, View};
use lince_world::{
    math::DVec3 as V,
    scale::frame::{DQuat as Q, Rel},
};

pub fn angles([pitch, yaw, roll]: [f64; 3]) -> Q {
    Q::from_axis_angle(V::Y, yaw.to_radians())
        * Q::from_axis_angle(V::X, -pitch.to_radians())
        * Q::from_axis_angle(V::Z, roll.to_radians())
}

pub fn rotation(v: &View) -> Q {
    v.orientation.map_or_else(
        || angles(v.angles),
        |[x, y, z, w]| Q { x, y, z, w }.normalize(),
    )
}

fn set_rotation(v: &mut View, q: Q) {
    let q = q.normalize();
    v.orientation = Some([q.x, q.y, q.z, q.w]);
}

fn surface(body: &Node, [latitude, longitude, h]: [f64; 3]) -> Rel {
    let (s, c) = latitude.to_radians().sin_cos();
    let (u, v) = longitude.to_radians().sin_cos();
    let normal = V::new(c * u, s, c * v);
    let east = V::new(v, 0., -u);
    let radii = V::from_array(body.size) * 0.5;
    let point = radii.mul_elem(normal);
    Rel {
        trans: radii.mul_elem(point) / point.length() + normal * h,
        rot: Q::from_basis(east, normal, east.cross(normal)),
        scale: 1.,
    }
}

pub fn frames(s: &Space, anchor: usize) -> Vec<Rel> {
    let mut frames: Vec<_> = s
        .nodes
        .iter()
        .map(|n| {
            let r = Rel {
                trans: V::from_array(n.position),
                rot: angles(n.angles),
                scale: 1.,
            };
            n.surface
                .map_or(r, |at| surface(&s.nodes[n.parent], at).compose(&r))
        })
        .collect();
    let mut path = vec![false; frames.len()];
    let mut i = anchor;
    let mut up = Rel::IDENTITY;
    loop {
        path[i] = true;
        let local = frames[i];
        frames[i] = up;
        if i == 0 {
            break;
        }
        up = up.compose(&local.inverse());
        i = s.nodes[i].parent;
    }
    for (i, node) in s.nodes.iter().enumerate() {
        if !path[i] {
            frames[i] = frames[node.parent].compose(&frames[i]);
        }
    }
    frames
}

pub fn eye(view: &View) -> V {
    V::from_array(view.offset) + rotation(view).rotate(V::Z) * view.distance
}

pub fn camera(s: &Space, v: &View) -> Vec<Rel> {
    let mut all = frames(s, v.node);
    let rot = rotation(v).conjugate();
    let origin = eye(v);
    for f in &mut all {
        f.trans = rot.rotate(f.trans - origin);
        f.rot = (rot * f.rot).normalize();
    }
    all
}

fn between(a: Q, b: Q, t: f64) -> Q {
    let f = 1. - t;
    let g = if a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w < 0. {
        -t
    } else {
        t
    };
    Q {
        x: a.x * f + b.x * g,
        y: a.y * f + b.y * g,
        z: a.z * f + b.z * g,
        w: a.w * f + b.w * g,
    }
    .normalize()
}

pub struct Flight {
    start: View,
    pub goal: View,
    ab: Rel,
    peak: f64,
    split: f64,
    pub seconds: f64,
}

impl Flight {
    pub fn new(s: &Space, a: &View, b: View) -> Self {
        let ab = frames(s, b.node)[a.node];
        let sep = (ab.apply(V::from_array(a.offset)) - V::from_array(b.offset)).length();
        let peak = a.distance.max(b.distance).max(sep * 0.95);
        let rise = (peak / a.distance).ln() + 0.25;
        let fall = (peak / b.distance).ln() + 0.25;
        Self {
            start: a.clone(),
            goal: b,
            ab,
            peak,
            split: rise / (rise + fall),
            seconds: 0.6 + (rise + fall).sqrt() * 0.51,
        }
    }

    pub fn sample(&self, t: f64) -> View {
        let Self {
            start: a,
            goal: b,
            ab,
            peak,
            split,
            ..
        } = self;
        if t <= 0. {
            return a.clone();
        }
        if t >= 1. {
            return b.clone();
        }
        let t = t * t * (3. - 2. * t);
        let outgoing = t < *split;
        let (mut v, target, frame, k) = if outgoing {
            (a.clone(), b, ab.inverse(), t / split)
        } else {
            (b.clone(), a, *ab, (1. - t) / (1. - split))
        };
        let d = v.distance;
        let factor = (peak / d).powf(k);
        let partial = if peak / d < 1.00001 {
            k
        } else {
            (factor - 1.) / (peak / d - 1.)
        };
        let mix = partial * 0.5;
        let new_rot = between(rotation(&v), frame.rot * rotation(target), mix);
        set_rotation(&mut v, new_rot);
        v.distance = d * factor;
        v.offset = V::from_array(v.offset)
            .lerp(frame.apply(V::from_array(target.offset)), mix)
            .to_array();
        v.fov = a.fov + (b.fov - a.fov) * t;
        v.selected = b.selected;
        v
    }
}

pub fn turn(v: &mut View, yaw: f64, pitch: f64, look: bool) {
    let old = eye(v);
    let q = Q::from_axis_angle(V::Y, yaw) * rotation(v) * Q::from_axis_angle(V::X, pitch);
    set_rotation(v, q);
    if look {
        v.offset = (old - q.rotate(V::Z) * v.distance).to_array();
    }
}

pub fn translate(s: &Space, v: &mut View, dir: V, walk: bool) {
    let mut delta = rotation(v).rotate(dir);
    if !walk {
        v.offset = (V::from_array(v.offset) + delta * (v.distance * 0.12)).to_array();
        return;
    }
    let p = eye(v);
    let refs = frames(s, v.node);
    let mut surfaces = vec![false; s.nodes.len()];
    for n in &s.nodes {
        if n.surface.is_some() {
            surfaces[n.parent] = true;
        }
    }
    let world = s
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            (
                n,
                n.form == Form::Body && (n.atmosphere.is_some() || surfaces[i]),
            )
        })
        .zip(refs)
        .filter_map(|((n, walkable), f)| walkable.then_some((n, f)))
        .min_by(|(a, x), (b, y)| {
            ((p - x.trans).length() - a.size[0] * 0.5)
                .abs()
                .total_cmp(&((p - y.trans).length() - b.size[0] * 0.5).abs())
        });
    let mut q = rotation(v);
    if let Some((n, f)) = world {
        let r = V::from_array(n.size) * 0.5;
        let inv = V::new(1. / r.x, 1. / r.y, 1. / r.z);
        let along = |p| f.inverse().apply(p).mul_elem(inv);
        let normal = |p| f.rot.rotate(along(p).mul_elem(inv).normalize_or_zero());
        let up = normal(p);
        let tangent = (delta - up * delta.dot(up)).normalize_or_zero() * 0.65;
        let test = p + tangent;
        let new_up = normal(test);
        let height = (p - f.apply(along(p).normalize_or_zero().mul_elem(r))).dot(up);
        if height.abs() > 8. {
            v.offset = (V::from_array(v.offset) + delta * (v.distance * 0.12)).to_array();
            return;
        }
        let h = height.clamp(1.65, 2.1);
        delta = f.apply(along(test).normalize_or_zero().mul_elem(r)) + new_up * h - p;
        let right = new_up.cross(q.rotate(V::Z)).normalize_or_zero();
        if right.length() > 0. {
            q = Q::from_basis(right, new_up, right.cross(new_up))
                * Q::from_axis_angle(V::X, -q.rotate(V::Z).dot(up).clamp(-1., 1.).asin());
        }
    } else {
        delta = delta * 0.65
    }
    set_rotation(v, q);
    v.offset = (p + delta - q.rotate(V::Z) * v.distance).to_array();
}

pub fn grid_step(v: &View) -> f64 {
    10f64.powf((v.distance * 0.14).log10().floor())
}

pub fn plane(n: &Node) -> f64 {
    if matches!(n.form, Form::Box | Form::Plane) {
        n.size[1] * 0.5
    } else {
        0.
    }
}

pub fn on_grid(s: &Space, v: &View, direction: V) -> Option<(usize, V)> {
    let i = v.selected.unwrap_or(v.node);
    let local = camera(s, v)[i].inverse();
    let origin = local.trans;
    let ray = local.rot.rotate(direction);
    let y = plane(&s.nodes[i]);
    let distance = (y - origin.y) / ray.y;
    if !(0.0..=v.distance * 100.).contains(&distance) {
        return None;
    }
    let p = origin + ray * distance;
    let step = grid_step(v);
    let snap = |x: f64| (x / step).round() * step;
    Some((i, V::new(snap(p.x), y, snap(p.z))))
}

pub fn zoom(s: &Space, v: &mut View, factor: f64) {
    if factor < 1. {
        let front = s
            .nodes
            .iter()
            .zip(camera(s, v))
            .filter_map(|(n, f)| hit(n, &f, -V::Z))
            .min_by(f64::total_cmp);
        if let Some(d) = front
            && d < v.distance * 0.46
        {
            v.offset = (eye(v) - rotation(v).rotate(V::Z) * d).to_array();
            v.distance = d;
        }
    }
    v.distance = (v.distance * factor).clamp(1e-10, 1e31);
}

pub fn ray(view: &View, [x, y]: [f32; 2], aspect: f64) -> V {
    let half = (view.fov.to_radians() * 0.5).tan();
    V::new(
        (2. * x as f64 - 1.) * aspect * half,
        (1. - 2. * y as f64) * half,
        -1.,
    )
    .normalize_or_zero()
}

pub fn terrain(n: &Node) -> impl Iterator<Item = [V; 4]> + '_ {
    let [sx, sy, sz] = n.size;
    let blocks = n.form == Form::Blocks;
    let m = n.heights.len() - usize::from(!blocks);
    let k = n.heights[0].len() - usize::from(!blocks);
    let (dx, dz) = (sx / k as f64, sz / m as f64);
    let point = move |x: usize, z: usize| {
        V::new(
            x as f64 * dx - sx * 0.5,
            n.heights[z][x] as f64 * sy / 255.,
            z as f64 * dz - sz * 0.5,
        )
    };
    (0..m).flat_map(move |z| {
        (0..k).flat_map(move |x| {
            let mut faces = [[V::ZERO; 4]; 5];
            let a = point(x, z);
            let count = if !blocks {
                faces[0] = [a, point(x, z + 1), point(x + 1, z + 1), point(x + 1, z)];
                1
            } else if a.y > 0. {
                let a = a + V::new(dx * 0.09, 0., dz * 0.09);
                let u = V::X * (dx * 0.82);
                let v = V::Z * (dz * 0.82);
                let h = V::Y * a.y;
                let top = [a, a + v, a + v + u, a + u];
                faces[0] = top;
                for i in 0..4 {
                    let (p, q) = (top[i], top[(i + 1) % 4]);
                    faces[i + 1] = [p, p - h, q - h, q];
                }
                5
            } else {
                0
            };
            faces.into_iter().take(count)
        })
    })
}

fn triangle(p: V, d: V, a: V, b: V, c: V) -> Option<f64> {
    let (u, v) = (b - a, c - a);
    let det = u.dot(d.cross(v));
    if det == 0. {
        return None;
    }
    let w = p - a;
    let x = w.dot(d.cross(v)) / det;
    let y = d.dot(w.cross(u)) / det;
    let t = v.dot(w.cross(u)) / det;
    (x >= 0. && y >= 0. && x + y <= 1. && t > 0.).then_some(t)
}

pub fn hit(n: &Node, f: &Rel, ray: V) -> Option<f64> {
    let inv = f.rot.conjugate();
    let d = inv.rotate(ray);
    let half = V::from_array(n.size) * 0.5;
    let p = inv.rotate(-f.trans);
    match n.form {
        Form::Terrain | Form::Blocks => {
            let extent = half.length() + half.y;
            if p.cross(d).length() > extent || p.dot(d) > extent {
                return None;
            }
            terrain(n)
                .filter_map(|[a, b, c, e]| {
                    triangle(p, d, a, b, c).or_else(|| triangle(p, d, a, c, e))
                })
                .min_by(f64::total_cmp)
        }
        Form::Body => {
            let scale = V::new(1. / half.x, 1. / half.y, 1. / half.z);
            let o = p.mul_elem(scale);
            let d = d.mul_elem(scale);
            let b = -o.dot(d);
            let disc = b * b - d.length_squared() * (o.length_squared() - 1.);
            if disc < 0. {
                return None;
            }
            let t = (b - disc.sqrt()) / d.length_squared();
            (t > 0.).then_some(t)
        }
        Form::Box | Form::Panel | Form::Plane => {
            let mut near = 0f64;
            let mut far = f64::INFINITY;
            for ((p, d), r) in p
                .to_array()
                .into_iter()
                .zip(d.to_array())
                .zip(half.to_array())
            {
                if d.abs() < 1e-15 {
                    if p.abs() > r {
                        return None;
                    }
                    continue;
                }
                let (a, b) = ((-r - p) / d, (r - p) / d);
                near = near.max(a.min(b));
                far = far.min(a.max(b));
            }
            (near > 0. && near < far).then_some(near)
        }
        _ => None,
    }
}

pub fn pick(s: &Space, v: &View, d: V) -> Option<usize> {
    s.nodes
        .iter()
        .zip(camera(s, v))
        .enumerate()
        .filter_map(|(i, (n, f))| hit(n, &f, d).map(|t| (i, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

pub fn focus(v: &View, s: &Space, i: usize) -> View {
    let mut out = v.clone();
    out.node = i;
    out.selected = Some(i);
    out.offset = [0.; 3];
    out.distance = (V::from_array(s.nodes[i].size).max_element() * 1.7).clamp(1e-9, 1e31);
    let rel = frames(s, i)[v.node];
    let from = rel.apply(eye(v)).normalize_or_zero();
    let right = rel
        .rot
        .rotate(rotation(v).rotate(V::Y))
        .cross(from)
        .normalize_or_zero();
    if right.length() > 0. {
        set_rotation(&mut out, Q::from_basis(right, from.cross(right), from));
    }
    out
}
