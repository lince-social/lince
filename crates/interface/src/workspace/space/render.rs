use super::{Form, Node, Space, View, navigation};
use lince_wire::scale::{ScaleInstance, ScaleMesh, ScaleView, Vertex};
use lince_world::{math::DVec3 as V, scale::frame::Rel};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

const MAX_INDICES: usize = 1_048_576;

type Colour = V;

fn rgb(n: u32) -> Colour {
    V::new(
        (n >> 16 & 255) as f64,
        (n >> 8 & 255) as f64,
        (n & 255) as f64,
    )
}

fn pack(c: Colour) -> u32 {
    u32::from_le_bytes([c.x as u8, c.y as u8, c.z as u8, 255])
}

struct Draw {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    focal: f64,
    half: [f64; 2],
    unit: f64,
    light: V,
    sky: Colour,
    haze: f64,
    moving: bool,
}

impl Draw {
    fn point(&mut self, p: V, c: Colour) {
        self.vertices.push(Vertex {
            pos: (p / self.unit).as_vec3().to_array(),
            normal: 0,
            colour: pack(c),
            uv: [0.; 2],
        });
    }

    fn face(&mut self, [a, b, c, d]: [u32; 4]) {
        if self.indices.len() + 12 > MAX_INDICES {
            return;
        }
        self.indices
            .extend_from_slice(&[a, b, c, a, c, d, c, b, a, d, c, a]);
    }

    fn quad(&mut self, points: [V; 4], col: [Colour; 4]) {
        if self.vertices.len() + 4 > 240000 || self.indices.len() + 12 > MAX_INDICES {
            return;
        }
        let i = self.vertices.len() as u32;
        for (p, c) in points.into_iter().zip(col) {
            self.point(p, c)
        }
        self.face([i, i + 1, i + 2, i + 3]);
    }

    fn visible(&self, p: V, r: f64) -> bool {
        -p.z + r > self.unit * 0.00001
            && p.x.abs() < (-p.z + r) * self.half[0] + r
            && p.y.abs() < (-p.z + r) * self.half[1] + r
    }

    fn line(&mut self, p: V, q: V, width: f64, c: Colour) {
        let size = (p.length() + q.length()) * 0.25 * width / self.focal;
        let e = p.cross(q).normalize_or_zero() * size;
        self.quad([p - e, p + e, q + e, q - e], [c; 4]);
    }

    fn spark(&mut self, p: V, radius: f64, c: Colour) {
        if !self.visible(p, 0.) {
            return;
        }
        let r = -p.z * radius / self.focal;
        let x = V::X * r;
        let y = V::Y * r;
        self.quad([p - x, p - y, p + x, p + y], [c; 4]);
    }

    fn background(&mut self, s: &Space, view: &View, refs: &[Rel]) {
        let mut up = V::Y;
        for (n, f) in s.nodes.iter().zip(refs) {
            if let Some(air) = n.atmosphere {
                let v = f.rot.conjugate().rotate(-f.trans);
                let ell = V::new(v.x / n.size[0], v.y / n.size[1], v.z / n.size[2]);
                let height = (ell.length() * 2. - 1.).max(0.);
                let haze = (-height * 60.).exp();
                if haze > self.haze {
                    up = (-f.trans).normalize_or_zero();
                    self.sky = rgb(s.sky).lerp(rgb(air), haze);
                    self.haze = haze;
                }
            }
        }
        let sky_point =
            |x: f64, y: f64| V::new(x * self.half[0], y * self.half[1], -1.) * (self.unit * 1e6);
        let at = |p: V| {
            self.sky.lerp(
                rgb(0xffeed4),
                self.haze * (1. - up.dot(p.normalize_or_zero()).abs()).powi(5) * 0.69,
            )
        };
        let mut background = Vec::new();
        for j in -5..5 {
            for k in -5..5 {
                let (x, y) = (j as f64 / 5., k as f64 / 5.);
                let q = [
                    sky_point(x, y),
                    sky_point(x + 0.2, y),
                    sky_point(x + 0.2, y + 0.2),
                    sky_point(x, y + 0.2),
                ];
                background.push((q, q.map(at)));
            }
        }
        for (p, c) in background {
            self.quad(p, c);
        }
        if self.haze < 0.995 {
            let mut r = Random(861);
            for _ in 0..5600 {
                let y = 2. * r.next() - 1.;
                let a = TAU * r.next();
                let h = (1. - y * y).sqrt();
                let p =
                    refs[0].rot.rotate(V::new(h * a.cos(), y, h * a.sin())) * (view.distance * 5e5);
                let b = r.next().powi(5);
                let c = rgb(0xb1d5ff).lerp(rgb(0xffd593), r.next()) * (0.36 + b * 0.64);
                self.spark(p, 0.76 + 1.06 * b, c.lerp(self.sky, self.haze));
            }
        }
    }

    fn swarm(&mut self, n: &Node, f: Rel, i: usize, px: f64) {
        let mut r = Random(i as u64 + 7);
        let half = V::from_array(n.size) * 0.5;
        let fade = (self.unit / half.max_element() * 36.).min(1.);
        if fade < 0.02 || px < 1. {
            return;
        }
        let base = rgb(n.colour);
        let hot = rgb(n.secondary.unwrap_or(0xffecd9));
        let count = if self.moving { 3600 } else { 6400 };
        let mut from = V::ZERO;
        let mut to = V::ZERO;
        for j in 0..count {
            let u = r.next();
            let a = TAU * r.next();
            let mut b = r.next();
            let q = match n.form {
                Form::Web => {
                    if j % 64 == 0 {
                        from = if j % 320 == 0 { r.vector() } else { to };
                        to = r.vector();
                    }
                    let k = (j % 64) as f64 / 64.;
                    let ripple = V::new(from.z - to.x, from.y + to.z, from.x - to.y);
                    let t = from.lerp(to, k) + ripple * (0.051 * (PI * k).sin());
                    if j % 64 > 0 && j % 64 < 63 {
                        let p = f.apply(t.mul_elem(half));
                        let prev = f.apply((t - (to - from) / 64.).mul_elem(half));
                        if self.visible(p, 0.) {
                            self.line(prev, p, 0.8, base * 0.38);
                        }
                    }
                    b = b.powi(4) + (k - 0.5).abs().powi(4) * 4.;
                    t + r.vector() * (0.009 + u * u * 0.044)
                }
                Form::Spiral => {
                    let v = u.powf(0.82);
                    let theta =
                        (j % 4) as f64 * PI / 2. + v * 6.1 + (a - PI) * (0.1 + 0.8 * b.powi(4));
                    b = (1. - v).powi(4) + r.next() * 0.27;
                    V::new(
                        v * theta.cos(),
                        (r.next() - 0.5) * (1.1 - v),
                        v * theta.sin(),
                    )
                }
                _ => {
                    b = b.powi(8);
                    r.vector() * u.sqrt()
                }
            };
            let p = f.apply(q.mul_elem(half));
            let size = (px / 340.).sqrt().clamp(0.48, 1.45) * (0.82 + 1.53 * b);
            let c = base.lerp(hot, b.min(1.)) * (0.43 + 0.68 * b) * fade;
            self.spark(p, size, c);
        }
    }

    fn solid(&mut self, n: &Node, f: Rel, c: Colour) {
        let half = V::from_array(n.size) * 0.5;
        for (axis, x, y) in [(V::X, V::Y, V::Z), (V::Y, V::Z, V::X), (V::Z, V::X, V::Y)] {
            for sign in [-1., 1.] {
                let norm = f.rot.rotate(axis * sign);
                let centre = f.apply((axis * sign).mul_elem(half));
                if norm.dot(centre) > 0. {
                    continue;
                }
                let a = f.rot.rotate(x.mul_elem(half));
                let b = f.rot.rotate(y.mul_elem(half));
                let lit = c * (0.72 + 0.36 * norm.dot(self.light).max(0.));
                self.quad(
                    [
                        centre - a - b,
                        centre + a - b,
                        centre + a + b,
                        centre - a + b,
                    ],
                    [lit * 0.94, lit * 0.97, lit * 1.04, lit],
                );
            }
        }
    }

    fn ring(&mut self, n: &Node, f: Rel, c: Colour, px: f64) {
        let count = (px.sqrt() * 9.).clamp(32., 192.) as usize;
        let point = |k: usize| {
            let a = k as f64 * TAU / count as f64;
            f.apply(V::new(
                a.cos() * n.size[0] * 0.5,
                0.,
                a.sin() * n.size[2] * 0.5,
            ))
        };
        let width = (px * n.size[1] / n.size[0] * 2.).clamp(1.2, 24.);
        for k in 0..count {
            self.line(point(k), point(k + 1), width, c);
        }
    }

    fn sphere(&mut self, n: &Node, f: Rel, base: Colour, px: f64, grid: bool) {
        let r = V::from_array(n.size) * 0.5;
        let inv = V::new(1. / r.x, 1. / r.y, 1. / r.z);
        let p = f.rot.conjugate().rotate(-f.trans).mul_elem(inv);
        let range = p.length();
        if range <= 1. {
            return;
        }
        let axis = p / range;
        let side = axis
            .cross(if axis.y.abs() > 0.95 { V::Z } else { V::Y })
            .normalize_or_zero();
        let top = side.cross(axis);
        let horizon = (1. / range).acos();
        let detailed = !n.land.is_empty();
        let scale = if detailed { 2.2 } else { 1. };
        let cap = if self.moving { 40. } else { 78. };
        let rings = ((px.sqrt() * scale * 1.8).clamp(4., cap * scale)) as u32;
        let remaining = ((MAX_INDICES - self.indices.len()) / 36).isqrt() as u32;
        let rings = rings.min(128).min(remaining);
        if rings < 4 {
            return;
        }
        let steps = (rings * 3).max(12);
        if self.vertices.len() + ((rings + 1) * steps) as usize > 218000 {
            return;
        }
        let tint = rgb(n.secondary.unwrap_or(n.colour));
        let sun = f.rot.conjugate().rotate(self.light);
        let emission = n.emission.unwrap_or(0.);
        let start = self.vertices.len() as u32;
        let near = (range - 1.).min(1.);
        let exponent = (1. - near.log10() * 0.3).min(4.);
        let directions: Vec<_> = (0..steps)
            .map(|j| {
                let a = j as f64 / steps as f64 * TAU;
                side * a.cos() + top * a.sin()
            })
            .collect();
        for i in 0..=rings {
            let angle = horizon * (i as f64 / rings as f64).powf(exponent);
            let (sin, cos) = angle.sin_cos();
            for (j, &tangent) in directions.iter().enumerate() {
                let d = axis * cos + tangent * sin;
                let normal = d.mul_elem(inv).normalize_or_zero();
                let point = f.apply(d.mul_elem(r));
                let incidence = normal.dot(sun).max(0.);
                let mut c = base;
                let lat = normal.y.clamp(-1., 1.).asin();
                let lon = normal.x.atan2(normal.z);
                if detailed {
                    let row = ((0.5 - lat / PI) * n.land.len() as f64) as usize;
                    let row = &n.land[row.min(n.land.len() - 1)];
                    let col = ((lon / TAU + 0.5) * 65535.) as u16;
                    let land = row.partition_point(|v| *v <= col) % 2 == 1;
                    let grain = (lon * 41.).sin() * (lat * 56.).cos()
                        + (lon * 95. + lat * 31.).cos() * 0.43;
                    if land {
                        c = tint.lerp(
                            rgb(0xd5bb7f),
                            ((lat.abs() - 0.34).abs() * -4. + 0.58 + grain * 0.13).clamp(0., 0.76),
                        );
                        c = c * (0.91 + 0.06 * grain);
                    } else {
                        c = base.lerp(rgb(0x123366), 0.24 + 0.18 * grain);
                    }
                    if lat.abs() > 1.32 {
                        c = c.lerp(rgb(0xe7f8ff), 0.93);
                    }
                    let cloud = (19. * lon + 3. * (lat * 23.).sin()).sin()
                        * (55. * lat + (lon * 12.).sin()).cos();
                    c = c.lerp(rgb(0xffffff), (cloud - 0.50).max(0.) * near.min(0.3) * 2.);
                } else if n.secondary.is_some() {
                    let band =
                        (36. * lat + 1.5 * (8. * lon).cos() + (lat * 15. + lon * 4.).sin()).sin();
                    c = base.lerp(tint, 0.38 + 0.26 * band);
                }
                if grid && ((lat * 12.).sin().abs() < 0.045 || (lon * 12.).sin().abs() < 0.045) {
                    c = c.lerp(rgb(0xffeaac), 0.69);
                }
                let lit = 0.54 + 0.61 * incidence;
                c = c * (lit + (1. - lit) * emission);
                if let Some(air) = n.atmosphere {
                    let rim = (1.
                        - normal
                            .dot(f.rot.conjugate().rotate(-point).normalize_or_zero())
                            .abs())
                    .clamp(0., 1.);
                    let mist = self.haze * (point.length() / 2600.).min(1.) * 0.7;
                    c = c.lerp(rgb(air), (rim.powi(4) * 0.8 + mist).min(0.92));
                }
                self.point(point, c);
                if i > 0 {
                    let j = j as u32;
                    let a = start + i * steps + j;
                    let b = start + i * steps + (j + 1) % steps;
                    self.face([a - steps, a, b, b - steps]);
                }
            }
        }
    }

    fn grid(&mut self, f: Rel, spacing: f64, c: Colour) {
        let count = 20;
        let z = (-f.inverse().trans.z / spacing).round();
        let x = (-f.inverse().trans.x / spacing).round();
        let at = |a: f64, b: f64| f.apply(V::new((a - x) * spacing, 0., (b - z) * spacing));
        for i in -count..=count {
            let i = i as f64;
            self.line(at(i, -20.), at(i, 20.), 1., c);
            self.line(at(-20., i), at(20., i), 1., c);
        }
    }
}

struct Random(u64);
impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as f64 / u32::MAX as f64
    }
    fn vector(&mut self) -> V {
        V::new(
            self.next() * 2. - 1.,
            self.next() * 2. - 1.,
            self.next() * 2. - 1.,
        )
    }
}

pub fn draw(s: &Space, v: &View, size: [u32; 2], moving: bool) -> Arc<ScaleView> {
    let refs = navigation::camera(s, v);
    let inv_y = (v.fov.to_radians() * 0.5).tan();
    let inv_x = inv_y * size[0] as f64 / size[1] as f64;
    let unit = v.distance;
    let mut draw = Draw {
        vertices: vec![],
        indices: vec![],
        focal: 0.5 * size[1] as f64 / inv_y,
        half: [inv_x, inv_y],
        unit,
        light: refs[0]
            .rot
            .rotate(V::from_array(s.light))
            .normalize_or_zero(),
        sky: rgb(s.sky),
        haze: 0.,
        moving,
    };
    draw.background(s, v, &refs);
    let mut visible = Vec::new();
    for (i, (n, &f)) in s.nodes.iter().zip(&refs).enumerate() {
        if n.form == Form::Frame {
            continue;
        }
        let r = 0.5 * V::from_array(n.size).length();
        if !draw.visible(f.trans, r) {
            continue;
        }
        let distance = f.trans.length();
        let px = draw.focal * r / distance.max(1e-35);
        if px < 0.42 || (n.form == Form::Ring && r > unit * 32.) || (distance - r) / unit > 2e6 {
            continue;
        }
        visible.push((i, distance, px));
    }
    visible.sort_by(|a, b| a.1.total_cmp(&b.1));
    for (i, _, px) in visible {
        let n = &s.nodes[i];
        let f = refs[i];
        let mut c = rgb(n.colour);
        if v.selected == Some(i) {
            c = c.lerp(rgb(0xffcd5e), 0.22);
        }
        match n.form {
            Form::Cloud | Form::Web | Form::Spiral => draw.swarm(n, f, i, px),
            Form::Body => draw.sphere(n, f, c, px, s.grids[2] && !n.land.is_empty()),
            Form::Box | Form::Panel | Form::Plane => draw.solid(n, f, c),
            Form::Terrain | Form::Blocks => {
                let tint = rgb(n.secondary.unwrap_or(n.colour));
                for q in navigation::terrain(n) {
                    let pts = q.map(|p| f.apply(p));
                    if !draw.visible(pts[0], (pts[0] - pts[2]).length()) {
                        continue;
                    }
                    let normal = (pts[1] - pts[0]).cross(pts[3] - pts[0]).normalize_or_zero();
                    if normal.dot(pts[0]) > 0. {
                        continue;
                    }
                    let light = 0.63 + 0.45 * normal.dot(draw.light).max(0.);
                    let colours = q.map(|p| c.lerp(tint, p.y / n.size[1]) * light);
                    draw.quad(pts, colours);
                }
            }
            Form::Ring => draw.ring(n, f, c, px),
            Form::Frame => {}
        }
    }
    let step = navigation::grid_step(v);
    if s.grids[0] {
        draw.grid(refs[v.node], step, rgb(0xa5c5db));
    }
    if s.grids[1] {
        let i = v.selected.unwrap_or(v.node);
        let mut grid = refs[i];
        grid.trans = grid.apply(V::Y * (navigation::plane(&s.nodes[i]) + 0.001 * step));
        draw.grid(grid, step, rgb(0x59e2cc));
    }
    if s.grids[3] {
        draw.grid(refs[0], step, rgb(0xeeaa6c));
    }
    let near = 0.00001;
    let mesh = ScaleMesh {
        vertices: draw.vertices.into(),
        indices: draw.indices.into(),
    };
    let instance = ScaleInstance {
        texels: Default::default(),
        unlit: true,
        frame: v.node as u64,
        index: 0,
        cell: [0; 3],
        model: [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0.],
        tint: u32::MAX,
        mesh: Arc::new(mesh),
    };
    Arc::new(ScaleView {
        atoms: None,
        tiles: Default::default(),
        root: v.node as u64,
        metres_per_unit: unit,
        cell: [0; 3],
        off: [0.; 3],
        projection: [
            [inv_x.recip() as f32, 0., 0., 0.],
            [0., -inv_y.recip() as f32, 0., 0.],
            [0., 0., 0., -1.],
            [0., 0., near, 0.],
        ],
        near,
        size,
        instances: vec![instance].into(),
    })
}
