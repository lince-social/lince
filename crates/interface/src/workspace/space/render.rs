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

fn texture_mix(background: Colour, weight: f64) -> u32 {
    let [r, g, b, _] = pack(background).to_le_bytes();
    u32::from_le_bytes([r, g, b, (255. * weight.clamp(0., 1.)).round() as u8])
}

fn overview_weight(clearance: f64, facing: f64, border: f64) -> f64 {
    let smooth = |v: f64| {
        let x = v.clamp(0., 1.);
        x * x * (3. - 2. * x)
    };
    let altitude = smooth((6_000_000. - clearance) / 3_000_000.);
    altitude * smooth(facing / 0.48) * smooth(border * 6.)
}

fn atmosphere(vertices: &mut [Vertex], textured: bool, range: f64) {
    let limit = range.max(1e-12).powi(2);
    for v in vertices {
        let t = (V::from_array(v.pos.map(f64::from)).length_squared() / limit).min(1.) * 0.7;
        let [r, g, b, opacity] = v.colour.to_le_bytes();
        let source = V::new(r as f64, g as f64, b as f64);
        v.colour = if textured {
            let weight = (1. - t) * f64::from(opacity) / 255.;
            let air = t / (1. - weight).max(1e-9);
            texture_mix(source.lerp(rgb(0xbacada), air), weight)
        } else {
            pack(source.lerp(rgb(0xbacada), t))
        };
    }
}

#[test]
fn fog_keeps_nearby_detail_and_attenuates_every_surface_by_range() {
    let mut plain = [0., 5., 10., 20.].map(|z| Vertex {
        pos: [0., 0., z],
        colour: 0xff000000,
        ..Default::default()
    });
    let mut textured = plain;
    atmosphere(&mut plain, false, 10.);
    atmosphere(&mut textured, true, 10.);
    assert_eq!(plain[0].colour, 0xff000000);
    assert_eq!(textured[0].colour, 0xff000000);
    assert!(plain[1].colour < plain[2].colour);
    assert!(textured[1].colour > textured[2].colour);
    assert_eq!(plain[2].colour, plain[3].colour);
    assert_eq!(textured[2].colour, textured[3].colour);
}

#[test]
fn regional_imagery_fades_into_the_globe_at_the_limb_and_missing_coverage() {
    assert_eq!(overview_weight(6_000_000., 1., 1.), 0.);
    assert_eq!(overview_weight(2_000_000., 0., 1.), 0.);
    assert_eq!(overview_weight(2_000_000., 1., 0.), 0.);
    assert_eq!(overview_weight(2_000_000., 1., 1.), 1.);
    assert_eq!(overview_weight(4_500_000., 1., 1.), 0.5);
    let mut mixed = [Vertex {
        pos: [0., 0., 10.],
        colour: texture_mix(V::ZERO, 0.5),
        ..Default::default()
    }];
    atmosphere(&mut mixed, true, 10.);
    let [r, _, _, a] = mixed[0].colour.to_le_bytes();
    assert!((37..=39).contains(&a));
    assert!((152..=154).contains(&r));
}

mod mosaic;
pub(super) use mosaic::marble;

fn backdrop_depth(clearance: f64) -> f64 {
    1. + 32_000. / clearance.max(50_000.)
}

#[test]
fn the_backdrop_keeps_the_globes_outline_behind_every_regional_vertex() {
    use lince_world::scale::geodesy::Ellipsoid;
    let body = Ellipsoid(V::new(6378137., 6356752., 6378137.));
    for height in [50_000., 830_000., 4_400_000., 6_000_000.] {
        let frame = Rel {
            trans: V::new(0., 0., -6378137. - height),
            ..Rel::IDENTITY
        };
        let ground = overview(body, frame, height, 1.);
        let background = overview(body, frame, height, backdrop_depth(height));
        assert_eq!(ground.indices, background.indices);
        for (a, b) in ground.vertices.iter().zip(background.vertices.iter()) {
            let a = V::from_array(a.pos.map(f64::from));
            let b = V::from_array(b.pos.map(f64::from));
            assert!(((a / a.z) - (b / b.z)).length() < 1e-5);
            assert!((a.z - b.z) * height > 31_900.);
        }
    }
}

fn overview(
    body: lince_world::scale::geodesy::Ellipsoid,
    frame: Rel,
    unit: f64,
    depth_scale: f64,
) -> ScaleMesh {
    let mut vertices = Vec::with_capacity(193 * 97);
    let mut indices = Vec::with_capacity(192 * 96 * 6);
    for j in 0..=96 {
        let v = j as f64 / 96.;
        for i in 0..=192 {
            let u = i as f64 / 192.;
            let site = body.site([90. - v * 180., u * 360. - 180., 0.]);
            let point = frame.apply(site.trans);
            let normal = frame.rot.rotate(site.rot.rotate(V::Y));
            let rim = (1. + normal.dot(point.normalize_or_zero()))
                .clamp(0., 1.)
                .powi(6);
            let colour = pack(V::new(246., 248., 255.).lerp(rgb(0x83c1fa), rim * 0.83));
            vertices.push(Vertex {
                pos: (point * (depth_scale / unit)).as_vec3().to_array(),
                uv: [u as f32, v as f32],
                colour,
                normal: 0,
            });
            if i > 0 && j > 0 {
                let d = vertices.len() as u32 - 1;
                let a = d - 194;
                if normal.dot(point) < body.0.x.min(point.length()) * 0.08 {
                    indices.extend_from_slice(&[
                        a,
                        a + 1,
                        d,
                        a,
                        d,
                        d - 1,
                        d,
                        a + 1,
                        a,
                        d - 1,
                        d,
                        a,
                    ]);
                }
            }
        }
    }
    ScaleMesh {
        vertices: vertices.into(),
        indices: indices.into(),
    }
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
        let first = self.vertices.len();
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
        for sky in &mut self.vertices[first..] {
            sky.uv = [-1.; 2];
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
                    c = rgb(marble(lat.to_degrees(), lon.to_degrees()));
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

#[cfg(test)]
pub fn draw(s: &Space, v: &View, size: [u32; 2], moving: bool) -> Arc<ScaleView> {
    render(s, v, size, moving, None, None, false)
}

pub(super) fn scene(
    h: &super::Surface,
    camera: &View,
    size: [u32; 2],
    moving: bool,
    plan: Option<&super::earth::Plan>,
) -> Arc<ScaleView> {
    scene_pass(h, camera, size, moving, plan, true)
}

pub(super) fn scene_pass(
    h: &super::Surface,
    camera: &View,
    size: [u32; 2],
    moving: bool,
    plan: Option<&super::earth::Plan>,
    doors: bool,
) -> Arc<ScaleView> {
    let mut view = render(&h.data.borrow(), camera, size, moving, plan, Some(h), doors);
    let mut map = h.earth.borrow_mut();
    if plan.is_none() {
        map.range = 0.;
    }
    if let Some(plan) = plan {
        earth_mesh(
            h,
            &mut map,
            plan,
            Arc::make_mut(&mut view),
            moving,
            camera.fov,
        );
    }
    view
}

fn render(
    s: &Space,
    v: &View,
    size: [u32; 2],
    moving: bool,
    plan: Option<&super::earth::Plan>,
    surface: Option<&super::Surface>,
    doors: bool,
) -> Arc<ScaleView> {
    let refs = surface.map_or_else(|| navigation::camera(s, v), |h| h.frames(s, v));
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
    let mut globe = None;
    let show_site = s.diorama(v.node) && v.distance < 2000.;
    let mut visible = Vec::new();
    for (i, (n, &f)) in s.nodes.iter().zip(&refs).enumerate() {
        if (!show_site && s.diorama(i))
            || plan.is_some_and(|p| n.mount.is_some() && f.trans.length() > p.range)
        {
            continue;
        }
        if !n.land.is_empty() && !show_site && f.trans.length() < n.size[0] * 90. {
            if plan.is_none_or(|p| p.clearance > 50000.) {
                globe = Some((
                    lince_world::scale::geodesy::Ellipsoid(V::from_array(n.size) * 0.5),
                    f,
                ));
            }
            continue;
        }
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
    if let (Some(plan), Some(h)) = (plan, surface) {
        let volumes = h.earth.borrow().volumes(s, &h.terrain.borrow());
        for solid in volumes {
            let [x, y, z] = solid.half;
            let at = |a, b, c| {
                let site = super::frame::coordinates(s, solid.world([a, b, c]));
                plan.frame.apply(plan.body.site(site).trans)
            };
            if !draw.visible(at(0., 0., 0.), (x + y) / 100.) {
                continue;
            }
            let corners = |z| [[-x, -y], [x, -y], [x, y], [-x, y]].map(|[a, b]| at(a, b, z));
            let top = corners(z);
            let bottom = corners(-z);
            for (mut face, ink) in [(top, 0x80766a), (bottom, 0x363331)] {
                draw.quad(face, [rgb(ink); 4]);
                face.reverse();
                draw.quad(face, [rgb(ink); 4]);
            }
            for i in 0..4 {
                let j = (i + 1) % 4;
                let mut face = [top[i], bottom[i], bottom[j], top[j]];
                draw.quad(face, [rgb(0x584e44); 4]);
                face.reverse();
                draw.quad(face, [rgb(0x584e44); 4]);
            }
        }
    }
    let frames = surface.filter(|_| doors).map(|h| h.doors.frames.borrow());
    for portal in frames.iter().flat_map(|frames| frames.iter()) {
        let Some(e) = s.globe.entrances.get(portal.index) else {
            continue;
        };
        let f = portal.site;
        let (a, b) = (e.width * 0.5, e.height);
        if !draw.visible(f.trans, b.max(a)) {
            continue;
        }
        let mut rect = |left: f64, low: f64, right: f64, top: f64, z: f64, c: u32| {
            draw.quad(
                [[left, low], [left, top], [right, top], [right, low]]
                    .map(|[x, y]| f.apply(V::new(x, y, z))),
                [rgb(c); 4],
            );
        };
        let [trim, edge, shade] = surface.unwrap().doors.colours.get();
        let t = (e.width * 0.035).clamp(0.025, 0.16);
        rect(-a, 0., a, b, 0., shade);
        rect(-a - t, 0., -a, b, 0., trim);
        rect(a, 0., a + t, b, 0., trim);
        rect(-a - t, b, a + t, b + t, 0., trim);
        let lip = t * 0.22;
        rect(-a, 0., -a + lip, b, 0.003, edge);
        rect(a - lip, 0., a, b, 0.003, edge);
        rect(-a, b - lip, a, b, 0.003, edge);
        rect(-a - t, 0., a + t, lip, 0.003, edge);
        if let Some(window) = &portal.window {
            rect(-a, 0., a, b, 0.0001, 0x85bfda);
            for &(points, colour) in &window.faces {
                let [p, q, r] = points.map(|p| f.apply(p));
                draw.quad([p, q, r, r], [rgb(colour); 4]);
            }
        } else if let Some(shapes) = &portal.shapes
            && !e.organ.is_empty()
        {
            let scale = a.min(b * 0.5) / e.radius;
            let viewer = f.inverse().trans;
            let shift = viewer.x.clamp(-a, a) * 0.15;
            for &[x, y, width, height] in shapes {
                let px = (x - e.arrival[0]) * scale + shift;
                let py = b * 0.5 - (y - e.arrival[1]) * scale;
                let left = (px - width * scale * 0.5).max(-a);
                let right = (px + width * scale * 0.5).min(a);
                let top = (py + height * scale * 0.5).min(b);
                let bottom = (py - height * scale * 0.5).max(0.);
                if left < right && bottom < top {
                    rect(left, bottom, right, top, 0.005, edge);
                }
            }
        }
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
    let mut instances = vec![instance];
    if let Some((body, frame)) = globe {
        let mesh = match plan {
            Some(p) => overview(p.body, p.frame, unit, backdrop_depth(p.clearance)),
            None => overview(body, frame, unit, 1.),
        };
        mosaic::append(
            &mut instances,
            mesh,
            [inv_x, inv_y],
            size[1],
            plan.is_some(),
        );
    }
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
        instances: instances.into(),
    })
}

fn on_patch(points: &[Vertex], columns: &[f64], rows: &[f64], [u, v]: [f64; 2]) -> V {
    let span = |axis: &[f64], t: f64| {
        let j = axis.partition_point(|&a| a < t).clamp(1, axis.len() - 1);
        let f = ((t - axis[j - 1]) / (axis[j] - axis[j - 1])).clamp(0., 1.);
        (j - 1, f)
    };
    let (x, tx) = span(columns, u);
    let (y, ty) = span(rows, v);
    let index = x + y * columns.len();
    let at = |i: usize| V::from_array(points[i].pos.map(f64::from));
    let a = at(index);
    let d = at(index + columns.len() + 1);
    if tx >= ty {
        a * (1. - tx) + at(index + 1) * (tx - ty) + d * ty
    } else {
        a * (1. - ty) + at(index + columns.len()) * (ty - tx) + d * tx
    }
}

fn clip_face(points: &mut [V; 8], length: usize, plane: V) -> usize {
    if length == 0 {
        return 0;
    }
    let input = *points;
    let mut last = input[length - 1];
    let mut a = last.dot(plane);
    let mut count = 0;
    for &p in &input[..length] {
        let b = p.dot(plane);
        if a * b < 0. {
            points[count] = last.lerp(p, a / (a - b));
            count += 1;
        }
        if b >= 0. {
            points[count] = p;
            count += 1;
        }
        a = b;
        last = p;
    }
    count
}

const MAP_BIAS: f64 = 0.0004;
const MAP_BIAS_LIMIT: f64 = 0.001;

fn ground_outcode([u, v, z]: [f32; 3], [x, y]: [f32; 2]) -> u8 {
    u8::from(z > 0.)
        | (u8::from(u < z * x) << 1)
        | (u8::from(u > -z * x) << 2)
        | (u8::from(v < z * y) << 3)
        | (u8::from(v > -z * y) << 4)
}

fn drape(
    base: &[Vertex],
    columns: &[f64],
    rows: &[f64],
    mesh: &lince_map::vector::Mesh,
    points: &mut Vec<Vertex>,
    faces: &mut Vec<u32>,
    budget: usize,
    frustum: Option<[f32; 2]>,
) -> bool {
    let cols = columns.len();
    let outside: Vec<u8> = frustum.map_or_else(Vec::new, |limits| {
        base.iter()
            .take(cols * rows.len())
            .map(|v| ground_outcode(v.pos, limits))
            .collect()
    });
    let mut remaining = 12000usize;
    let mut previous = None;
    let mut bias = MAP_BIAS;
    let mut polygon = [V::ZERO; 8];
    for t in mesh.indices.chunks_exact(3) {
        let colour = mesh.vertices[t[0] as usize].1;
        if previous.replace(colour).is_some_and(|c| c != colour) {
            bias = (bias + 0.00004).min(MAP_BIAS_LIMIT);
        }
        let uv = [t[0], t[1], t[2]].map(|id| {
            let [u, v] = mesh.vertices[id as usize].0;
            V::new(f64::from(u) / 256., f64::from(v) / 256., 1.)
        });
        let lo = uv[0].min(uv[1]).min(uv[2]);
        let hi = uv[0].max(uv[1]).max(uv[2]);
        let cells = |axis: &[f64], a: f64, b: f64| {
            let start = axis.partition_point(|&n| n <= a).saturating_sub(1);
            let end = axis.partition_point(|&n| n < b).min(axis.len() - 1);
            start..end
        };
        for y in cells(rows, lo.y, hi.y) {
            for x in cells(columns, lo.x, hi.x) {
                let index = x + y * cols;
                if !outside.is_empty()
                    && outside[index]
                        & outside[index + 1]
                        & outside[index + cols]
                        & outside[index + cols + 1]
                        != 0
                {
                    continue;
                }
                if remaining == 0 {
                    return false;
                }
                remaining -= 1;
                let corner = V::new(columns[x], rows[y], 0.);
                let span = V::new(columns[x + 1] - columns[x], rows[y + 1] - rows[y], 1.);
                let local =
                    uv.map(|p| V::new((p.x - corner.x) / span.x, (p.y - corner.y) / span.y, 1.));
                let at = |i: usize| V::from_array(base[i].pos.map(f64::from));
                let a = at(index);
                let d = at(index + columns.len() + 1);
                for (dx, planes) in [
                    (1, [V::Y, V::Z - V::X, V::X - V::Y]),
                    (columns.len(), [V::X, V::Z - V::Y, V::Y - V::X]),
                ] {
                    if !outside.is_empty()
                        && outside[index] & outside[index + dx] & outside[index + cols + 1] != 0
                    {
                        continue;
                    }
                    polygon[..3].copy_from_slice(&local);
                    let n = planes
                        .into_iter()
                        .fold(3, |len, plane| clip_face(&mut polygon, len, plane));
                    if n < 3 {
                        continue;
                    }
                    let b = at(index + dx);
                    for q in &mut polygon[..n] {
                        *q = a * (1. - q.x.max(q.y)) + b * (q.x - q.y).abs() + d * q.x.min(q.y);
                    }
                    if let Some(limits) = frustum
                        && outside[index] | outside[index + dx] | outside[index + cols + 1] != 0
                        && polygon[..n].iter().fold(u8::MAX, |mask, p| {
                            mask & ground_outcode(p.as_vec3().to_array(), limits)
                        }) != 0
                    {
                        continue;
                    }
                    if points.len() + n > budget {
                        return false;
                    }
                    let first = points.len() as u32;
                    for &p in &polygon[..n] {
                        points.push(Vertex {
                            pos: (p * (1. - bias)).as_vec3().to_array(),
                            colour,
                            ..Default::default()
                        });
                    }
                    for j in 2..n as u32 {
                        let b = first + j;
                        faces.extend([first, b - 1, b, b, b - 1, first]);
                    }
                }
            }
        }
    }
    true
}

fn earth_mesh(
    h: &super::Surface,
    map: &mut super::earth::Map,
    plan: &super::earth::Plan,
    view: &mut ScaleView,
    moving: bool,
    fov: f64,
) {
    use super::earth::painted;
    let s = h.data.borrow();
    let field = h.terrain.borrow();
    let mut instances = view.instances.to_vec();
    let mut pages = std::collections::HashSet::new();
    let mut vertices = instances
        .iter()
        .map(|i| i.mesh.vertices.len() + i.texels.len().div_ceil(7))
        .sum::<usize>();
    let mut indices = instances
        .iter()
        .map(|i| i.mesh.indices.len())
        .sum::<usize>();
    let globe = map.style_for(&s.globe);
    let mut labels: Vec<(String, [f64; 4])> = vec![];
    let mut grids = std::collections::HashMap::new();
    let mut sources = std::collections::HashSet::new();
    let mut names = Vec::new();
    let mut vector_count = 0usize;
    let mut symbols = 0;
    let [width, height] = view.size.map(f64::from);
    let focal = height * 0.5 / (fov.to_radians() * 0.5).tan();
    let point = |p: lince_map::Coordinate| {
        let y = map.height(&s, &field, p.latitude, p.longitude);
        plan.frame
            .apply(plan.body.site([p.latitude, p.longitude, y]).trans)
    };
    let orbital = instances.iter().any(|m| mosaic::is_page(m.index));
    let coverage = |c: lince_map::Coordinate| {
        let (fine, _) = super::earth::Patch::containing(c, 18);
        plan.patches
            .iter()
            .any(|&p| fine.parent(p.z) == p && map.image(p, false).is_some())
    };
    let mut upgrades = Vec::new();
    let mut assigned = std::collections::HashMap::new();
    let map_budget: usize = if globe.city || globe.strokes.iter().any(|b| b.city == Some(true)) {
        202000
    } else {
        247000
    };
    let mut available = map_budget.saturating_sub(vertices);
    for (i, &patch) in plan.patches.iter().enumerate() {
        let city = painted(&globe, patch.at(0.5, 0.5)) && map.image(patch, true).is_some();
        let Some((parent, data)) = map.image(patch, city) else {
            continue;
        };
        let key = data.pixels.as_ptr();
        if assigned.contains_key(&key) || data.pages.is_empty() {
            continue;
        }
        let coarse = data.pages.len() - 1;
        let base = data.pages[coarse].len().div_ceil(7);
        if base > available {
            continue;
        }
        available -= base;
        assigned.insert(key, coarse);
        let centre = parent.at(0.5, 0.5);
        let side = 40_075_017. * centre.latitude.to_radians().cos() / f64::from(1u32 << parent.z);
        let centre = point(centre);
        let distance = centre.length().max(0.1);
        let half = side * 0.72;
        let outside = -centre.z < -half
            || (centre.x.abs() - half) * focal > (-centre.z + half) * width * 0.5
            || (centre.y.abs() - half) * focal > (-centre.z + half) * height * 0.5;
        if outside && i >= 3 {
            continue;
        }
        let pixels = (side * focal / distance).max(if i < 3 { 256. } else { 0. });
        for level in (0..coarse).rev() {
            let next = 32usize << (coarse - level);
            let priority = pixels / next as f64;
            if priority < 0.6 {
                break;
            }
            let cost =
                data.pages[level].len().div_ceil(7) - data.pages[level + 1].len().div_ceil(7);
            upgrades.push((priority, key, level, cost));
        }
    }
    upgrades.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, key, level, cost) in upgrades {
        if cost <= available && assigned[&key] == level + 1 {
            assigned.insert(key, level);
            available -= cost;
        }
    }
    for (i, &patch) in plan.patches.iter().enumerate() {
        let city = painted(&globe, patch.at(0.5, 0.5)) && map.image(patch, true).is_some();
        let image = map.image(patch, city);
        if orbital && image.is_none() {
            continue;
        }
        let texture = image.and_then(|(_, data)| {
            let level = *assigned.get(&data.pixels.as_ptr())?;
            data.pages[level..].iter().find(|page| {
                pages.contains(&page.as_ptr()) || vertices + page.len().div_ceil(7) < 261000
            })
        });
        let shared = texture.is_some_and(|t| pages.contains(&t.as_ptr()));
        let textured = texture.is_some();
        let cost = texture.map_or(0, |t| t.len().div_ceil(7));
        let side: usize = if i < 8 {
            24
        } else if i < 24 {
            12
        } else {
            6
        };
        let side = side.max((192_usize >> patch.z).min(64));
        let [columns, rows] = patch.grid(side, plan, &s.globe, &field);
        let count = columns.len() * rows.len();
        let grid_indices = (columns.len() - 1) * (rows.len() - 1) * 12;
        if vertices + count + if !shared { cost } else { 0 } > 299900
            || indices + grid_indices > MAX_INDICES
        {
            break;
        }
        let mut points = Vec::with_capacity(count);
        let mut faces = Vec::with_capacity(grid_indices);
        let mut texels = texture.cloned().unwrap_or_default();
        let mut mixed = false;
        if textured
            && vertices + 9363 < 256000
            && (s.globe.strokes.iter().any(|b| b.city.is_some()) || (1..16).contains(&map.city_mix))
            && let (Some(a), Some(b)) = (map.image(patch, true), map.image(patch, false))
        {
            if (1..16).contains(&map.city_mix)
                || s.globe
                    .strokes
                    .iter()
                    .any(|stroke| stroke.city.is_some() && patch.intersects(stroke))
            {
                mixed = true;
                let mut cache = map.composites.borrow_mut();
                let sources = [a, b].map(|(p, d)| (p, d.pixels.clone()));
                if let Some(c) = cache.get(&patch).filter(|c| {
                    c.mix == map.city_mix
                        && c.strokes == s.globe.strokes
                        && c.sources
                            .iter()
                            .zip(&sources)
                            .all(|((p, a), (q, b))| p == q && Arc::ptr_eq(a, b))
                }) {
                    texels = c.pixels.clone();
                } else {
                    texels = (0..65536)
                        .map(|k| {
                            let u = ((k % 256) as f64 + 0.5) / 256.;
                            let v = ((k / 256) as f64 + 0.5) / 256.;
                            let weight = super::earth::mix_at(&globe, patch.at(u, v), map.city_mix);
                            let sample = |(parent, tile): (_, &super::earth::Data)| {
                                let [x, y] = patch.sub(parent, u, v);
                                tile.pixels[(y * 256.) as usize * 256 + (x * 256.) as usize]
                                    .to_le_bytes()
                            };
                            let [photo, city] = [b, a].map(sample);
                            u32::from_le_bytes(std::array::from_fn(|i| {
                                (photo[i] as f64 * (1. - weight) + city[i] as f64 * weight).round()
                                    as u8
                            }))
                        })
                        .collect();
                    cache.insert(
                        patch,
                        super::earth::Composite {
                            mix: map.city_mix,
                            strokes: s.globe.strokes.clone(),
                            sources,
                            pixels: texels.clone(),
                        },
                    );
                }
            }
        }
        let fade = orbital && !city && !mixed;
        let edges = if fade {
            [[-1e-5, 0.5], [1.00001, 0.5], [0.5, -1e-5], [0.5, 1.00001]]
                .map(|[u, v]| !coverage(patch.at(u, v)))
        } else {
            [false; 4]
        };
        for (y, &v) in rows.iter().enumerate() {
            for (x, &u) in columns.iter().enumerate() {
                let coord = patch.at(u, v);
                let p = point(coord);
                let uv = if mixed {
                    [u, v]
                } else {
                    image.map_or([u, v], |(parent, _)| patch.sub(parent, u, v))
                };
                let col = if textured {
                    V::new(255., 255., 255.)
                } else if let Some((_, data)) = image {
                    let [tx, ty] = uv.map(|a| ((a * 256.) as usize).min(255));
                    let [r, g, b, _] = data.pixels[ty * 256 + tx].to_le_bytes();
                    V::new(r as f64, g as f64, b as f64)
                } else {
                    let c = patch.at(u, v);
                    rgb(marble(c.latitude, c.longitude))
                };
                let colour = if fade {
                    let facing = -(p - plan.frame.trans)
                        .normalize_or_zero()
                        .dot(p.normalize_or_zero());
                    let border = [u, 1. - u, v, 1. - v]
                        .into_iter()
                        .zip(edges)
                        .filter_map(|(t, edge)| edge.then_some(t))
                        .fold(1., f64::min);
                    let weight = overview_weight(plan.clearance, facing, border);
                    let background = rgb(marble(coord.latitude, coord.longitude));
                    if textured {
                        texture_mix(background, weight)
                    } else {
                        pack(background.lerp(col, weight))
                    }
                } else {
                    pack(col)
                };
                points.push(Vertex {
                    pos: (p / view.metres_per_unit).as_vec3().to_array(),
                    colour,
                    uv: uv.map(|t| t as f32),
                    normal: 0,
                });
                if x > 0 && y > 0 {
                    let d = (points.len() - 1) as u32;
                    let a = d - columns.len() as u32 - 1;
                    let b = a + 1;
                    let c = d - 1;
                    if [a, b, c, d].iter().any(|&id| {
                        V::from_array(points[id as usize].pos.map(f64::from)).length()
                            * view.metres_per_unit
                            <= plan.range
                    }) {
                        faces.extend_from_slice(&[a, b, d, a, d, c, d, b, a, c, d, a]);
                    }
                }
            }
        }
        if !faces.is_empty() {
            let cols = columns.len();
            let last = rows.len() - 1;
            let edges = (0..cols)
                .chain((1..=last).map(|r| r * cols + cols - 1))
                .chain((0..cols - 1).rev().map(|c| last * cols + c))
                .chain((0..last).rev().map(|r| r * cols));
            let mut previous = None;
            let depth =
                (40_075_017. / f64::from(1u32 << patch.z) / side as f64 * 0.18).clamp(0.15, 8000.);
            for index in edges {
                let mut vert = points[index];
                let p = V::from_array(vert.pos.map(f64::from)) * view.metres_per_unit;
                vert.pos = ((p - (p - plan.frame.trans).normalize_or_zero() * depth)
                    / view.metres_per_unit)
                    .as_vec3()
                    .to_array();
                let b = index as u32;
                let d = points.len() as u32;
                points.push(vert);
                if let Some((a, c)) = previous {
                    faces.extend_from_slice(&[a, b, d, a, d, c, d, b, a, c, d, a]);
                }
                previous = Some((b, d));
            }
            if vertices
                + points.len()
                + if textured && (!shared || mixed) {
                    texels.len().div_ceil(7)
                } else {
                    0
                }
                > 299999
                || indices + faces.len() > MAX_INDICES
            {
                break;
            }
        }
        if faces.is_empty() {
            continue;
        }
        if city
            && !mixed
            && let Some((parent, tile)) = image
            && parent == patch
            && !tile.mesh.indices.is_empty()
        {
            let centre = point(patch.at(0.5, 0.5));
            let tile_size =
                40_075_017. * plan.origin.latitude.to_radians().cos() / f64::from(1u32 << patch.z);
            if tile_size * focal > 690. * centre.length() && vector_count < 38000 {
                let first = points.len();
                let count = faces.len();
                let room = (299900usize).saturating_sub(vertices + first);
                let budget = room.min(38000 - vector_count);
                let mut draped = Vec::new();
                if drape(
                    &points,
                    &columns,
                    &rows,
                    &tile.mesh,
                    &mut draped,
                    &mut faces,
                    budget,
                    Some([width, height].map(|s| (0.52 * s / focal) as f32)),
                ) && indices + faces.len() <= MAX_INDICES
                {
                    for id in &mut faces[count..] {
                        *id += first as u32;
                    }

                    texels = Arc::default();
                    for v in &mut points {
                        v.colour = map.theme[0] | 0xff00_0000;
                    }
                    vector_count += draped.len();
                    points.extend(draped);
                } else {
                    faces.truncate(count);
                }
            }
        }
        if city
            && (s.globe.labels || s.globe.places || s.globe.symbols)
            && let Some((parent, tile)) = image
            && sources.insert(parent)
        {
            names.push((parent, tile));
        }

        if s.globe.fog {
            atmosphere(
                &mut points,
                !texels.is_empty(),
                plan.range / view.metres_per_unit,
            );
        }
        vertices += points.len();
        if !texels.is_empty() && pages.insert(texels.as_ptr()) {
            vertices += texels.len().div_ceil(7);
        }
        indices += faces.len();
        let mesh_points: Arc<[Vertex]> = points.into();
        grids.insert(patch, (mesh_points.clone(), columns, rows));
        instances.push(ScaleInstance {
            texels,
            mesh: Arc::new(ScaleMesh {
                vertices: mesh_points,
                indices: faces.into(),
            }),
            index: i as u32 + 1,
            ..instances[0].clone()
        });
    }
    let surface = |c: lince_map::Coordinate| {
        let (top, _) = super::earth::Patch::containing(c, 18);
        for z in (1..=18).rev() {
            if let Some((mesh, cols, rows)) = grids.get(&top.parent(z)) {
                let (_, uv) = super::earth::Patch::containing(c, z);
                return Some(on_patch(mesh, cols, rows, uv) * view.metres_per_unit);
            }
        }
        None
    };
    let mut candidates = names
        .into_iter()
        .flat_map(|(p, t)| t.labels.iter().map(move |l| (p, l)))
        .collect::<Vec<_>>();
    candidates.sort_unstable_by(|(a, left), (b, right)| {
        left.rank
            .cmp(&right.rank)
            .then_with(|| b.z.cmp(&a.z))
            .then_with(|| (a.x, a.y).cmp(&(b.x, b.y)))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.at[0].total_cmp(&right.at[0]))
            .then_with(|| left.at[1].total_cmp(&right.at[1]))
    });
    'label: for (parent, l) in candidates {
        if labels.len() >= 42 || vertices >= 299800 {
            break;
        }
        if l.symbol && (parent.z < 16 || symbols >= 6) {
            continue;
        }
        let c = parent.at(l.at[0] as f64 / 256., l.at[1] as f64 / 256.);
        if !painted(&globe, c) {
            continue;
        }
        let Some(p) = surface(c) else { continue };
        if p.z >= -0.05
            || p.x.abs() * focal > -p.z * (width * 0.5 - 2.)
            || p.y.abs() * focal > -p.z * (height * 0.5 - 2.)
            || p.length() > plan.range.min(18000.)
            || h.doors.obscures(&s, p)
        {
            continue;
        }
        if labels.iter().any(|(name, _)| name == &l.name) {
            continue;
        }
        let up = (p - plan.frame.trans).normalize_or_zero();
        let cosine = (-up.dot(p.normalize_or_zero())).max(0.);
        let metre =
            40_075_017. * c.latitude.to_radians().cos() / f64::from(1u32 << parent.z) / 256.;
        let target = match l.rank {
            0 => 19.,
            1 => 17.,
            2 => 16.,
            3 => 15.,
            _ => 14.,
        };
        let pixels = (metre * focal / -p.z * target).clamp(0., target);
        if cosine * pixels < 9.0 || pixels < 12.0 {
            continue;
        }
        let size = pixels * -p.z / focal;
        let em = size / metre;
        let Some(text) = map.caption(l) else { continue };
        let length = text.em[0] * 0.5 * em;
        if l.symbol && text.em[0] * pixels > (width * 0.21).min(245.) {
            continue;
        }
        if !l.road.fits(length as f32) {
            continue;
        }
        let coord = |x: f64, y: f64| {
            let [u, v] = l.offset(x, y, em);
            parent.at(u / 256., v / 256.)
        };
        let (Some(left), Some(right)) = (surface(coord(-length, 0.)), surface(coord(length, 0.)))
        else {
            continue;
        };
        let flip = if left.x * right.z < right.x * left.z {
            -1.
        } else {
            1.
        };
        let site = |dx: f64, dy: f64| coord(dx * flip, dy * flip);
        let mut rect = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        let half = em * 0.5 * text.em[1];
        if [
            [0., 0.],
            [-length, -half],
            [-length, half],
            [-length * 0.5, -half],
            [-length * 0.5, half],
            [length * 0.5, -half],
            [length * 0.5, half],
            [length, half],
            [length, -half],
        ]
        .into_iter()
        .any(|[along, across]| {
            let q = site(along, across);
            let Some(d) = surface(q) else { return true };
            if d.z >= -0.05 || !painted(&globe, q) || h.doors.obscures(&s, d) {
                return true;
            }
            let x = width * 0.5 - d.x * focal / d.z;
            let y = height * 0.5 + d.y * focal / d.z;
            if x < 2. || x > width - 2. || y < 2. || y > height - 2. {
                return true;
            }
            rect[0] = rect[0].min(x - 4.);
            rect[1] = rect[1].min(y - 3.);
            rect[2] = rect[2].max(x + 4.);
            rect[3] = rect[3].max(y + 3.);
            (1..12).any(|j| {
                let [lat, lon, alt] = plan
                    .body
                    .geographic(plan.frame.inverse().apply(d * (j as f64 / 12.)));
                alt + 0.12 < map.height(&s, &field, lat, lon)
            })
        }) || labels
            .iter()
            .any(|(_, r)| r[0] < rect[2] && rect[0] < r[2] && r[1] < rect[3] && rect[1] < r[3])
        {
            continue;
        }
        let bias = ((0.06 * size).clamp(0.044, 3.) / p.length()).max(MAP_BIAS_LIMIT + MAP_BIAS);
        let steps = (text.em[0] * 2.).ceil().clamp(4., 64.) as u32;
        let mut details = Vec::with_capacity((steps as usize + 1) * 2);
        let mut triangles = Vec::with_capacity(steps as usize * 12);
        for k in 0..=steps {
            let u = f64::from(k) / f64::from(steps);
            for v in [0., 1.] {
                let xy = site((2. * u - 1.) * length, (2. * v - 1.) * half);
                let Some(q) = surface(xy) else {
                    continue 'label;
                };
                details.push(Vertex {
                    pos: (q * ((1. - bias) / view.metres_per_unit))
                        .as_vec3()
                        .to_array(),
                    uv: [u as f32, v as f32],
                    colour: u32::MAX,
                    ..Default::default()
                });
            }
            if k > 0 {
                let a = 2 * k - 2;
                triangles.extend_from_slice(&[
                    a,
                    a + 1,
                    a + 2,
                    a + 2,
                    a + 1,
                    a + 3,
                    a + 2,
                    a + 1,
                    a,
                    a + 3,
                    a + 1,
                    a + 2,
                ]);
            }
        }
        let cost = details.len() + text.texels.len().div_ceil(7);
        if vertices + cost > 299900 || indices + triangles.len() > MAX_INDICES {
            continue;
        }
        vertices += cost;
        indices += triangles.len();
        instances.push(ScaleInstance {
            texels: text.texels.clone(),
            mesh: Arc::new(ScaleMesh {
                vertices: details.into(),
                indices: triangles.into(),
            }),
            index: u32::MAX - 16 - labels.len() as u32,
            tint: 0xfeffffff,
            ..instances[0].clone()
        });
        labels.push((l.name.clone(), rect));
        symbols += usize::from(l.symbol);
    }
    {
        let path_point = |c: lince_map::Coordinate| {
            let p = surface(c).unwrap_or_else(|| point(c));
            p + (p - plan.frame.trans).normalize_or_zero() * (0.12 + p.length() * 0.0001)
        };
        let mut verts = vec![];
        let mut faces = vec![];
        let [r, g, b, _] = map.theme[2].to_le_bytes();
        let ink = pack(V::new(r as f64, g as f64, b as f64));
        let mut add = |corners: [V; 4], colour| {
            let i = verts.len() as u32;
            if vertices + verts.len() + 4 > 299999 || indices + faces.len() + 12 > MAX_INDICES {
                return;
            }
            verts.extend(corners.map(|p| Vertex {
                pos: (p / view.metres_per_unit).as_vec3().to_array(),
                colour,
                ..Default::default()
            }));
            faces.extend_from_slice(&[
                i,
                i + 1,
                i + 2,
                i,
                i + 2,
                i + 3,
                i + 2,
                i + 1,
                i,
                i + 3,
                i + 2,
                i,
            ]);
        };
        if s.globe.buildings && s.globe.tagged_heights {
            let mut visited = std::collections::HashSet::new();
            let mut remaining = if moving { 1000 } else { 4000 };
            let [r, g, b, _] = map.building_ink().to_le_bytes();
            let colour = V::new(r as f64, g as f64, b as f64);
            'height: for &patch in &plan.patches {
                let Some((parent, tile)) = map.image(patch, true) else {
                    continue;
                };
                if !visited.insert(parent) {
                    continue;
                }
                for outline in &tile.outlines {
                    let Some(first) = outline.path.first() else {
                        continue;
                    };
                    let at = |[x, y]: [f32; 2]| parent.at(x as f64 / 256., y as f64 / 256.);
                    let c = at(*first);
                    if !painted(&globe, c) {
                        continue;
                    }
                    let start = point(c);
                    let scale = outline.metres;
                    if start.length() > plan.range.min(5000.)
                        || start.z > scale + 100.
                        || scale * focal < start.length() * 1.5
                    {
                        continue;
                    }
                    let up = (start - plan.frame.trans).normalize_or_zero();
                    let mut a = start;
                    for &p in outline.path.iter().skip(1) {
                        if remaining == 0 {
                            break 'height;
                        }
                        remaining -= 1;
                        let b = point(at(p));
                        let normal = (b - a).cross(up).normalize_or_zero();
                        let shade = 0.68 + 0.32 * normal.dot(V::X).abs();
                        add([a, b, b + up * scale, a + up * scale], pack(colour * shade));
                        a = b;
                    }
                }
            }
        }
        let pinned = h.pinned.borrow();
        let projected = h.journey.borrow();
        for overlay in pinned.iter().chain(
            projected
                .iter()
                .map(|j| &j.geometry)
                .filter(|o| Some(*o) != pinned.as_ref()),
        ) {
            for segment in overlay.path.windows(2) {
                let a = path_point(segment[0]);
                let b = path_point(segment[1]);
                if a.length().min(b.length()) > plan.range || a.z.min(b.z) > 0. {
                    continue;
                }
                let up = (a - plan.frame.trans).normalize_or_zero();
                let offset = (b - a).cross(up).normalize_or_zero()
                    * (a.length().min(b.length()) * 2. / focal).max(0.18);
                add([a - offset, a + offset, b + offset, b - offset], ink);
            }
            for (i, c) in overlay
                .stops
                .iter()
                .copied()
                .chain(
                    overlay
                        .live
                        .filter(|(_, until)| *until > std::time::Instant::now())
                        .map(|x| x.0),
                )
                .enumerate()
            {
                let p = path_point(c);
                if p.length() > plan.range || p.z >= 0. {
                    continue;
                }
                let rot = plan.frame.rot * plan.body.site([c.latitude, c.longitude, 0.]).rot;
                let scale = if overlay.selected == Some(i) { 1.7 } else { 1. };
                let size = (-p.z * 8. / focal).max(0.4) * scale;
                let u = rot.rotate(V::Z) * size;
                let v = rot.rotate(V::X) * size;
                add(
                    [p - u, p + v, p + u, p - v],
                    if overlay.selected == Some(i) {
                        map.theme[1] | 0xff000000
                    } else if i == overlay.stops.len() {
                        if map.live != 0 {
                            map.live
                        } else {
                            pack(rgb(0x38d68c))
                        }
                    } else {
                        ink
                    },
                );
            }
        }
        if !faces.is_empty() {
            instances.push(ScaleInstance {
                mesh: Arc::new(ScaleMesh {
                    vertices: verts.into(),
                    indices: faces.into(),
                }),
                index: u32::MAX,
                ..instances[0].clone()
            });
        }
    }
    view.instances = instances.into();
}

#[test]
fn a_vector_crossing_a_ridge_follows_the_ground_and_falls_back_as_one_patch() {
    let x = [0_f32, 0.5, 1.];
    let y = [0_f32, 1.];
    let base: Vec<_> = y
        .iter()
        .flat_map(|&v| {
            x.map(|u| Vertex {
                pos: [u, v, if u == 0.5 { 1. } else { 0. }],
                ..Default::default()
            })
        })
        .collect();
    let mesh = lince_map::vector::Mesh {
        vertices: vec![([0., 0.], 42), ([256., 0.], 42), ([256., 256.], 42)],
        indices: vec![0, 1, 2],
    };
    let mut points = Vec::new();
    let mut faces = Vec::new();
    assert!(!drape(
        &base,
        &[0., 0.5, 1.],
        &[0., 1.],
        &mesh,
        &mut points,
        &mut faces,
        1,
        None,
    ));
    assert!(drape(
        &base,
        &[0., 0.5, 1.],
        &[0., 1.],
        &mesh,
        &mut points,
        &mut faces,
        100,
        None,
    ));
    let mut culled = Vec::new();
    let mut hidden = base.clone();
    for p in &mut hidden {
        p.pos[2] = 1.;
    }
    assert!(drape(
        &hidden,
        &[0., 0.5, 1.],
        &[0., 1.],
        &mesh,
        &mut culled,
        &mut Vec::new(),
        1,
        Some([1., 1.])
    ));
    assert!(culled.is_empty());
    assert!(points.iter().any(|v| v.pos[2] > 0.99));
    let mut area = 0.;
    for t in faces.chunks_exact(6) {
        let [a, b, c] = [t[0], t[1], t[2]]
            .map(|i| V::from_array(points[i as usize].pos.map(f64::from)) / (1. - MAP_BIAS));
        area += (b - a).cross(c - a).z.abs() * 0.5;
        let p = (a + b + c) / 3.;
        assert!((p.z - (1. - (2. * p.x - 1.).abs())).abs() < 0.0001);
    }
    assert!((area - 0.5_f64).abs() < 0.0001);
}

#[test]
fn offscreen_buildings_in_a_visible_cell_leave_room_for_a_crossing_street() {
    let base = [[-8., -8.], [8., -8.], [-8., 8.], [8., 8.]].map(|[x, y]| Vertex {
        pos: [x, y, -1.],
        ..Default::default()
    });
    let mut mesh = lince_map::vector::Mesh {
        vertices: vec![
            ([220., 70.], 1),
            ([235., 70.], 1),
            ([235., 88.], 1),
            ([110., 92.], 2),
            ([180., 126.], 2),
            ([124., 122.], 2),
        ],
        indices: [0, 1, 2].repeat(100),
    };
    mesh.indices.extend([3, 4, 5]);
    let mut points = Vec::new();
    let mut faces = Vec::new();
    assert!(drape(
        &base,
        &[0., 1.],
        &[0., 1.],
        &mesh,
        &mut points,
        &mut faces,
        3,
        Some([1., 1.])
    ));
    assert_eq!(points.len(), 3);
    assert!(points.iter().all(|p| p.colour == 2));
    assert_eq!(faces.len(), 6);
}

#[test]
fn street_detail_follows_both_triangles_of_a_sculpted_cell() {
    let axis = [0., 1.];
    let points = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 4.]].map(|pos| Vertex {
        pos,
        ..Default::default()
    });
    for [u, v] in [[0., 0.], [1., 1.], [0.125, 0.5], [0.5, 0.125]] {
        assert_eq!(
            on_patch(&points, &axis, &axis, [u, v]),
            V::new(u, v, 4. * u.min(v))
        );
    }
}
