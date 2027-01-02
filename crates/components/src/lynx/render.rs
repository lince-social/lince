use super::gait::{Ground, length, sub};
use super::model::{Model, Point, Skeleton};
use super::{Palette, Scene, Style};

type Color = [u8; 4];

fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn diff(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn unit(a: Point) -> Point {
    let s = 1. / dot(a, a).max(1e-22).sqrt();
    a.map(|v| v * s)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

struct View {
    eye: Point,
    right: Point,
    up: Point,
    center: Point,
    scale: f32,
    half: f32,
    half_vector: Point,
    style: Style,
    palette: Palette,
}

const KEY: Point = [-0.558, -0.52, 0.646];

#[derive(Clone, Copy, Default)]
pub(super) struct Framing {
    center: Point,
    span: f32,
}

impl Framing {
    pub fn at(model: &Model, frame: f32) -> Self {
        let s = &model.starts;
        let action = |clip: usize| {
            let t = (frame - s[clip] as f32) / (s[clip + 1] - s[clip]) as f32;
            smooth(t * 3.) * smooth((1. - t) * 3.)
        };
        let strike = action(2);
        let leap = action(3);
        let sit = action(7);
        let reach = action(8);
        let down = smooth((frame - s[4] as f32) / 33.) * smooth((s[7] as f32 - frame) / 33.);
        let center = [
            0.,
            -0.036 - 0.067 * strike + 0.036 * leap - 0.08 * down - 0.04 * reach,
            0.433 + 0.134 * leap + 0.315 * reach + 0.088 * sit - 0.12 * down,
        ];
        let span = 1.21 + 0.154 * strike + 0.438 * leap + 0.178 * sit + 0.769 * reach;
        Self { center, span }
    }
}

impl View {
    fn new(
        framing: Framing,
        yaw: f32,
        edge: usize,
        style: Style,
        palette: Palette,
        wide: f32,
    ) -> Self {
        let (sin, cos) = yaw.sin_cos();
        let (tilt, flat) = (0.115_f32 + 0.38 * wide).sin_cos();
        let eye = [sin * flat, -cos * flat, tilt];
        let center = framing.center;
        let span = framing.span + 0.382 * sin * sin + wide * 1.64;
        Self {
            eye,
            right: [cos, sin, 0.],
            up: [-sin * tilt, cos * tilt, flat],
            center,
            scale: edge as f32 / span,
            half: (edge - 1) as f32 * 0.5,
            half_vector: unit(std::array::from_fn(|i| eye[i] + KEY[i])),
            style,
            palette,
        }
    }

    fn project(&self, point: Point) -> Point {
        let d = diff(point, self.center);
        let z = 1. / (1. - dot(d, self.eye) / 5.44);
        let scale = self.scale * z;
        [
            self.half + dot(d, self.right) * scale,
            self.half - dot(d, self.up) * scale,
            z,
        ]
    }

    fn shade(&self, [a, b, c]: [Point; 3]) -> Color {
        let [x, y, z] = diff(b, a);
        let [p, q, r] = diff(c, a);
        let mut n = unit([y * r - z * q, z * p - x * r, x * q - y * p]);
        let facing = dot(n, self.eye);
        if facing < 0. {
            n = n.map(|v| -v);
        }
        let edge = (1. - facing.abs()).powi(2);
        let top = n[2] * 0.5 + 0.5;
        let light = dot(n, KEY).max(0.);
        let bounce = dot(n, [0.45, 0.73, 0.52]).max(0.);
        let gloss = dot(n, self.half_vector).max(0.).powi(15);
        let ground = 0.85 + 0.15 * smooth((a[2] + b[2] + c[2]) / 0.435);
        let tone =
            (0.47 + 0.236 * top + 0.31 * light + 0.143 * bounce + 0.062 * gloss + 0.039 * edge)
                * ground;
        let Palette {
            light: white,
            dark,
            accent,
        } = self.palette;
        match self.style {
            Style::White => {
                let [r, g, b] = white.map(|v| (tone * f32::from(v)) as u8);
                [r, g, b, 255]
            }
            Style::Ghost => {
                let alpha = 0.1 + 0.55 * edge + 0.16 * gloss;
                let t = (tone - 0.55 + 0.36 * edge + 0.1 * gloss).clamp(0., 0.7);
                let [r, g, b]: [u8; 3] = std::array::from_fn(|i| {
                    ((f32::from(accent[i]) * (1. - t) + f32::from(white[i]) * t) * alpha) as u8
                });
                [r, g, b, (255. * alpha).round() as u8]
            }
            Style::Black => {
                let v = (0.009
                    + 0.042 * top
                    + 0.084 * light
                    + 0.132 * bounce
                    + 0.062 * gloss
                    + 0.064 * edge)
                    * ground;
                let [r, g, b]: [u8; 3] = std::array::from_fn(|i| {
                    (f32::from(dark[i]) * (1. - v) + f32::from(white[i]) * v) as u8
                });
                [r, g, b, 255]
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    world: Point,
    screen: Point,
}

#[derive(Default)]
pub(super) struct Raster {
    depth: Vec<f32>,
    projected: Vec<Vertex>,
    ghost: Vec<Color>,
    material: Vec<u32>,
    background: Vec<u8>,
}

struct Target<'a> {
    edge: usize,
    depth: &'a mut [f32],
    pixels: &'a mut [Color],
}

impl Target<'_> {
    fn triangle(&mut self, points: [Point; 3], fill: Color) {
        self.fill(points, |_, _, _| fill)
    }
    fn fill(
        &mut self,
        [mut a, mut b, mut c]: [Point; 3],
        mut color: impl FnMut(usize, usize, usize) -> Color,
    ) {
        if a[1] > b[1] {
            std::mem::swap(&mut a, &mut b);
        }
        if b[1] > c[1] {
            std::mem::swap(&mut b, &mut c);
        }
        if a[1] > b[1] {
            std::mem::swap(&mut a, &mut b);
        }
        let u = diff(b, a);
        let v = diff(c, a);
        let area = u[0] * v[1] - u[1] * v[0];
        if area.abs() < 0.0001 {
            return;
        }
        let dz = (u[2] * v[1] - u[1] * v[2]) / area;
        for (l, r) in [(a, b), (b, c)] {
            let from = (l[1].ceil() as usize).min(self.edge);
            let to = (r[1].ceil() as usize).min(self.edge);
            if from >= to {
                continue;
            }
            let slope = (r[0] - l[0]) / (r[1] - l[1]);
            for j in from..to {
                let t = (j as f32 - a[1]) / v[1];
                let x = a[0] + t * v[0];
                let other = l[0] + (j as f32 - l[1]) * slope;
                let start = (x.min(other).ceil() as usize).min(self.edge);
                let stop = (x.max(other).ceil() as usize).min(self.edge);
                let row = j * self.edge + start..j * self.edge + stop;
                let mut z = a[2] + t * v[2] + (start as f32 - x) * dz;
                for (x, (depth, pixel)) in self.depth[row.clone()]
                    .iter_mut()
                    .zip(&mut self.pixels[row])
                    .enumerate()
                {
                    if z > *depth {
                        *depth = z;
                        *pixel = color(j * self.edge + start + x, start + x, j);
                    }
                    z += dz;
                }
            }
        }
    }

    fn toy(&mut self, view: &View, p: Ground, lift: f32, tint: [u8; 3]) {
        self.shadow(view, [p[0], p[1], lift * 0.36 + 0.01]);
        let mut points = [[0.; 3]; 12];
        for (i, point) in points.iter_mut().enumerate() {
            let a = (i % 10) as f32 * std::f32::consts::TAU / 5. + if i >= 5 { 0.6283 } else { 0. };
            let [x, y, z] = if i >= 10 {
                [0., 0., if i == 10 { 1. } else { -1. }]
            } else {
                [
                    a.cos() * 0.8944,
                    a.sin() * 0.8944,
                    if i < 5 { 0.4472 } else { -0.4472 },
                ]
            };
            *point = [p[0] + x * 0.066, p[1] + y * 0.066, lift + 0.066 * (1. + z)];
        }
        for i in 0..5 {
            let j = (i + 1) % 5;
            for tri in [
                [10, i, j],
                [i, i + 5, j],
                [i + 5, j + 5, j],
                [11, j + 5, i + 5],
            ] {
                let [a, b, c] = tri.map(|k| points[k]);
                let n = unit(std::array::from_fn(|k| {
                    a[k] + b[k] + c[k] - 3. * [p[0], p[1], lift + 0.066][k]
                }));
                let lit = 0.55 + 0.45 * dot(n, KEY).max(0.);
                self.triangle(
                    tri.map(|k| view.project(points[k])),
                    [
                        (tint[0] as f32 * lit) as u8,
                        (tint[1] as f32 * lit) as u8,
                        (tint[2] as f32 * lit) as u8,
                        255,
                    ],
                );
            }
        }
    }

    fn shadow(&mut self, view: &View, p: Point) {
        if p[2] > 0.15 {
            return;
        }
        let [x, y, z] = view.project([p[0], p[1], 0.]);
        let w = view.scale * z * 0.123;
        let h = w * 0.32;
        let strength = 93. * smooth((0.15 - p[2]) / 0.14);
        let left = (x - w) as usize;
        let right = ((x + w).ceil() as usize).min(self.edge);
        for j in (y - h) as usize..((y + h).ceil() as usize).min(self.edge) {
            let arc = 1. - ((j as f32 - y) / h).powi(2);
            for i in left..right {
                let coverage = (arc - ((i as f32 - x) / w).powi(2)).max(0.);
                let alpha = &mut self.pixels[j * self.edge + i][3];
                *alpha = (*alpha).max((strength * coverage * coverage) as u8);
            }
        }
    }
}

impl Raster {
    pub fn recolor(&self, coat: &super::Coat, rgba: &mut [u8]) {
        for ((pixel, &index), base) in rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&self.material)
            .zip(self.background.as_chunks::<4>().0)
        {
            *pixel = if index == 0 { *base } else { coat.color(index) };
        }
    }
    pub fn draw(
        &mut self,
        model: &Model,
        pose: &Skeleton,
        scene: Scene,
        yaw: f32,
        style: Style,
        palette: Palette,
        coat: Option<&super::Coat>,
        zoom: f32,
        edge: usize,
        rgba: &mut [u8],
    ) {
        let len = edge * edge;
        let pixels = rgba[..len * 4].as_chunks_mut::<4>().0;
        pixels.fill([0; 4]);
        self.depth.resize(len, 0.);
        self.depth.fill(0.);
        let mut target = Target {
            depth: &mut self.depth,
            pixels,
            edge,
        };
        let (s, c) = scene.heading.sin_cos();
        let local = |p: Ground| {
            let [x, y] = sub(p, scene.position);
            [c * x + s * y, c * y - s * x]
        };
        let wide = scene.distance_view;
        let framing = Framing::at(model, scene.sample.frame);
        let style = if coat.is_some() { Style::White } else { style };
        let mut view = View::new(framing, yaw - scene.heading, edge, style, palette, wide);
        view.scale *= zoom;
        if wide > 0. {
            let [x, y] = scene.position.map(|v| v.round() as i32);
            for dx in -3..=3 {
                for dy in -3..=3 {
                    let p = local([(x + dx) as f32, (y + dy) as f32]);
                    let opacity = 0.29 * wide * smooth((3. - length(p)) * 0.86);
                    if opacity <= 0. {
                        continue;
                    }
                    let [px, py, _] = view.project([p[0], p[1], 0.]);
                    let r = (edge as f32 * 0.0045).max(1.);
                    for j in (py - r) as usize..((py + r).ceil() as usize).min(edge) {
                        for i in (px - r) as usize..((px + r).ceil() as usize).min(edge) {
                            let f = opacity
                                * (1.
                                    - ((i as f32 - px).powi(2) + 2. * (j as f32 - py).powi(2))
                                        / r.powi(2))
                                .max(0.);
                            target.pixels[j * edge + i] = [(255. * f) as u8; 4];
                        }
                    }
                }
            }
        }
        let level = if edge >= 420 {
            0
        } else if edge >= 204 {
            1
        } else {
            2
        };
        let mesh = &model.meshes[level];
        self.projected.clear();
        self.projected.extend(mesh.vertices.iter().map(|v| {
            let world = v.skin(&pose.joints, pose.blink);
            Vertex {
                screen: view.project(world),
                world,
            }
        }));
        if style != Style::Ghost {
            for (i, joint) in model.paws.iter().enumerate() {
                let x = if i % 2 == 0 { 0.084 } else { -0.084 };
                let y = if i < 2 { -0.343 } else { 0.27 };
                let p = pose.joints[*joint].map(|[a, b, c, d]| a * x + b * y + c * 0.016 + d);
                target.shadow(&view, p);
            }
        }
        if scene.show_objects {
            for (index, &point) in scene.objects.positions().iter().enumerate() {
                let p = local(point);
                if length(p) < 3. {
                    let height = if scene.active == Some(index as u8) {
                        scene.lift
                    } else {
                        0.
                    };
                    target.toy(&view, p, height, super::play::COLORS[index]);
                }
            }
        }
        let background = if style == Style::Ghost {
            self.ghost.resize(len, [0; 4]);
            self.ghost.fill([0; 4]);
            Some(std::mem::replace(&mut target.pixels, &mut self.ghost))
        } else {
            None
        };
        let [r, g, b] = if style == Style::White {
            palette.accent
        } else {
            palette.light
        };
        let mut eyes = [r, g, b, 255];
        if scene.mind_active {
            for channel in &mut eyes[..3] {
                *channel = 255 - *channel;
            }
        }
        if let Some(coat) = coat {
            let uv = super::coat::coordinates(level);
            self.material.clear();
            self.material.resize(len, 0);
            for (i, tri) in mesh.triangles.iter().enumerate() {
                let v = tri.map(|k| self.projected[k as usize]);
                let screen = v.map(|p| p.screen);
                let shade = view.shade(v.map(|q| q.world))[0];
                let sample =
                    super::coat::projection(screen, tri.map(|k| uv[k as usize]), coat.side, shade);
                target.fill(screen, |index, x, y| {
                    let texel = if i < mesh.body {
                        sample(x as f32, y as f32)
                    } else {
                        u32::MAX
                    };
                    self.material[index] = texel;
                    coat.color(texel)
                });
            }
            self.background.clear();
            self.background.extend_from_slice(rgba);
            return;
        }
        for (i, tri) in mesh.triangles.iter().enumerate() {
            let v = tri.map(|k| self.projected[k as usize]);
            let color = if i < mesh.body {
                view.shade(v.map(|q| q.world))
            } else {
                eyes
            };
            target.triangle(v.map(|q| q.screen), color);
        }
        if let Some(background) = background {
            for (dst, src) in background.iter_mut().zip(target.pixels.iter()) {
                if src[3] == 0 {
                    continue;
                }
                let through = 255 - u16::from(src[3]);
                for (out, &front) in dst.iter_mut().zip(src) {
                    *out = front + ((u16::from(*out) * through + 127) / 255) as u8;
                }
            }
        }
    }
}
