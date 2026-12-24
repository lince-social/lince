use super::frame::{ElementKey, FrameId, Frames, Rel, Shape};
use super::unit::{NEAR_UNITS, RenderUnit, far_factor};
use crate::camera::{Camera, OrthoCamera};
use crate::coords;
use crate::cull::TOLERANCE_PX;
use crate::math::{DVec3, Quat, Vec3, mat4_mul_vec4};
use std::collections::HashMap;

pub const GRID: u32 = 16;
pub const MAX_LEVEL: u8 = 22;
pub const PATCH_BYTES: usize = 17 * 17 * 12 + 16 * 16 * 6 * 2;
pub const NOT_A_PATCH: u64 = u64::MAX;
pub const ENTER: f64 = 0.9;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Projection {
    #[default]
    Perspective,
    Orthographic { half_height: f64, depth: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub fov_y: f32,
    pub aspect: f32,
    pub height_px: f32,
    pub projection: Projection,
}

impl Default for Lens {
    fn default() -> Lens {
        Lens {
            fov_y: 1.0,
            aspect: 16.0 / 9.0,
            height_px: 1080.0,
            projection: Projection::Perspective,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    pub frame: FrameId,
    pub pos: DVec3,
    pub forward: DVec3,
    pub up: DVec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drawn {
    pub element: ElementKey,
    pub patch: u64,
    pub cell: [i32; 3],
    pub off: [f32; 3],
    pub rot: [f32; 4],
    pub scale: f32,
    pub far: bool,
}

impl Drawn {
    pub fn gpu_point(&self, view: ([i32; 3], [f32; 3]), local: Vec3) -> Vec3 {
        coords::rel(self.cell, self.off, view.0, view.1)
            + Quat::from_array(self.rot).rotate(local * self.scale)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub frames_visited: u32,
    pub elements_tested: u32,
    pub patches_tested: u32,
    pub drawn: u32,
    pub patches: u32,
    pub far: u32,
    pub small: u32,
    pub outside: u32,
    pub bytes: u64,
}

impl FrameStats {
    pub fn rows(&self) -> u32 {
        self.frames_visited + self.drawn
    }
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub root: FrameId,
    pub unit: RenderUnit,
    pub camera: Camera,
    pub ortho: Option<OrthoCamera>,
    pub view: ([i32; 3], [f32; 3]),
    pub drawn: Vec<Drawn>,
    pub stats: FrameStats,
    pub ok: bool,
}

impl Picture {
    pub fn new(root: FrameId) -> Picture {
        Picture {
            root,
            unit: RenderUnit::FIXED,
            camera: Camera::from_yaw_pitch(DVec3::ZERO, 0.0, 0.0, 1.0, NEAR_UNITS, 1.0),
            ortho: None,
            view: ([0; 3], [0.0; 3]),
            drawn: Vec::new(),
            stats: FrameStats::default(),
            ok: false,
        }
    }

    pub fn pixel(&self, d: &Drawn, lens: Lens) -> Option<[f32; 2]> {
        self.project(coords::rel(d.cell, d.off, self.view.0, self.view.1), lens)
    }

    pub fn project(&self, rel: Vec3, lens: Lens) -> Option<[f32; 2]> {
        let ndc = match &self.ortho {
            Some(o) => {
                let c = mat4_mul_vec4(&o.rel_to_clip(), [rel.x, rel.y, rel.z, 1.0]);
                [c[0], c[1]]
            }
            None => {
                let p = self.camera.project(rel)?;
                [p[0], p[1]]
            }
        };
        Some([
            ndc[0] * 0.5 * lens.height_px * lens.aspect,
            ndc[1] * 0.5 * lens.height_px,
        ])
    }

    pub fn digest(&self) -> u64 {
        let mut h = Fnv::default();
        h.u64(self.unit.metres.to_bits());
        for d in &self.drawn {
            h.u64(d.element.frame.0);
            h.u64(d.element.index as u64);
            h.u64(d.patch);
            for c in d.cell {
                h.u64(c as u32 as u64);
            }
            for v in d.off.iter().chain(d.rot.iter()) {
                h.u64(v.to_bits() as u64);
            }
            h.u64(d.scale.to_bits() as u64 | (d.far as u64) << 32);
        }
        h.0
    }

    pub fn entry(&self, key: ElementKey) -> Option<&Drawn> {
        self.drawn
            .iter()
            .find(|d| d.element == key && d.patch == NOT_A_PATCH)
    }
}

struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn u64(&mut self, v: u64) {
        for b in v.to_le_bytes() {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scratch {
    stack: Vec<(FrameId, Rel)>,
    patches: Vec<u64>,
}

pub fn look_orient(forward: DVec3, up: DVec3) -> Quat {
    let f = forward.normalize_or_zero();
    let mut right = up.normalize_or_zero().cross(f);
    if right.length() < 1e-9 {
        right = DVec3::new(1.0, 0.0, 0.0).cross(f);
        if right.length() < 1e-9 {
            right = DVec3::new(0.0, 1.0, 0.0).cross(f);
        }
    }
    let right = right.normalize_or_zero();
    let back = -f;
    let down = back.cross(right);
    super::frame::DQuat::from_basis(right, down, back).as_quat()
}

pub fn choose_root(frames: &Frames, prev: FrameId, cam: &CameraPose) -> FrameId {
    let inside = |f: FrameId, k: f64| {
        frames
            .rel(cam.frame, f)
            .is_ok_and(|t| t.apply(cam.pos).length() <= frames.get(f).reach * k)
    };
    let mut r = if frames.path_len(cam.frame, prev).is_some() {
        prev
    } else {
        cam.frame
    };
    while !inside(r, 1.0) {
        match frames.get(r).parent {
            Some(p) => r = p,
            None => break,
        }
    }
    'down: loop {
        for &c in &frames.get(r).children {
            if inside(c, ENTER) {
                r = c;
                continue 'down;
            }
        }
        break;
    }
    r
}

struct Ctx {
    pos: DVec3,
    frustum: crate::camera::Frustum,
    focal_px: f64,
    ortho_px: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vis {
    Shown,
    Small,
    Outside,
}

impl Ctx {
    fn px(&self, size: f64, dist: f64) -> f64 {
        match self.ortho_px {
            Some(k) => size * k,
            None => size * self.focal_px / dist,
        }
    }

    fn sphere(&self, centre: DVec3, r: f64) -> Vis {
        let v = centre - self.pos;
        let d = v.length();
        if d <= r {
            return Vis::Shown;
        }
        if !self.frustum.sphere(v.as_vec3(), r as f32) {
            return Vis::Outside;
        }
        if self.px(r, d) < TOLERANCE_PX as f64 {
            Vis::Small
        } else {
            Vis::Shown
        }
    }

    fn place(
        &self,
        p: DVec3,
        scale: f64,
        rot: Quat,
        element: ElementKey,
        patch: u64,
        out: &mut Picture,
    ) {
        let v = p - self.pos;
        let k = far_factor(v.length());
        let q = if k < 1.0 { self.pos + v * k } else { p };
        let (cell, off) = coords::split3(q);
        out.drawn.push(Drawn {
            element,
            patch,
            cell,
            off,
            rot: rot.to_array(),
            scale: (scale * k) as f32,
            far: k < 1.0,
        });
        out.stats.drawn += 1;
        out.stats.bytes += size_of::<Drawn>() as u64;
        if k < 1.0 {
            out.stats.far += 1;
        }
    }
}

pub fn draw(
    frames: &Frames,
    cam: &CameraPose,
    root: FrameId,
    lens: Lens,
    scratch: &mut Scratch,
    out: &mut Picture,
) {
    out.drawn.clear();
    out.stats = FrameStats::default();
    out.ortho = None;
    out.root = root;
    out.unit = RenderUnit::of(frames.get(root));
    let Ok(to_root) = frames.rel(cam.frame, root) else {
        out.ok = false;
        return;
    };
    out.ok = true;
    let pos = to_root.apply(cam.pos);
    let forward = to_root.rot.rotate(cam.forward);
    let up = to_root.rot.rotate(cam.up);
    out.camera = Camera {
        pos,
        orient: look_orient(forward, up),
        fov_y: lens.fov_y,
        near: NEAR_UNITS,
        aspect: lens.aspect,
    };
    out.view = out.camera.split();
    let focal_px = out.camera.focal_px(lens.height_px) as f64;
    let ctx = match lens.projection {
        Projection::Perspective => Ctx {
            pos,
            frustum: out.camera.frustum(),
            focal_px,
            ortho_px: None,
        },
        Projection::Orthographic { half_height, depth } => {
            let half = half_height * to_root.scale;
            let depth = depth * to_root.scale;
            let ortho = OrthoCamera {
                centre: pos,
                orient: out.camera.orient,
                half: [(half * lens.aspect as f64) as f32, half as f32],
                depth: [NEAR_UNITS, depth as f32],
            };
            out.ortho = Some(ortho);
            Ctx {
                pos,
                frustum: ortho.frustum(),
                focal_px,
                ortho_px: Some(lens.height_px as f64 / (2.0 * half)),
            }
        }
    };
    scratch.stack.clear();
    scratch.stack.push((root, Rel::IDENTITY));
    walk(frames, &ctx, scratch, out);
    let (mut cur, mut t_cur) = (root, Rel::IDENTITY);
    while let Some(p) = frames.get(cur).parent {
        let t_p = t_cur.compose(&frames.to_parent(cur).inverse());
        out.stats.frames_visited += 1;
        elements(frames, p, &t_p, &ctx, &mut scratch.patches, out);
        for &c in &frames.get(p).children {
            if c != cur {
                scratch.stack.push((c, t_p.compose(&frames.to_parent(c))));
            }
        }
        walk(frames, &ctx, scratch, out);
        cur = p;
        t_cur = t_p;
    }
}

fn walk(frames: &Frames, ctx: &Ctx, scratch: &mut Scratch, out: &mut Picture) {
    while let Some((f, t)) = scratch.stack.pop() {
        out.stats.frames_visited += 1;
        let frame = frames.get(f);
        match ctx.sphere(t.trans, frame.reach * t.scale) {
            Vis::Outside => {
                out.stats.outside += 1;
                continue;
            }
            Vis::Small => {
                out.stats.small += 1;
                continue;
            }
            Vis::Shown => {}
        }
        elements(frames, f, &t, ctx, &mut scratch.patches, out);
        for &c in &frame.children {
            scratch.stack.push((c, t.compose(&frames.to_parent(c))));
        }
    }
}

fn elements(
    frames: &Frames,
    f: FrameId,
    t: &Rel,
    ctx: &Ctx,
    patches: &mut Vec<u64>,
    out: &mut Picture,
) {
    let rot = t.rot.as_quat();
    for e in &frames.get(f).elements {
        out.stats.elements_tested += 1;
        let centre = t.apply(e.centre);
        match ctx.sphere(centre, e.radius() * t.scale) {
            Vis::Outside => out.stats.outside += 1,
            Vis::Small => out.stats.small += 1,
            Vis::Shown => match e.shape {
                Shape::Ellipsoid { radii } => {
                    ellipsoid(radii, e.centre, e.key, t, ctx, patches, out);
                }
                Shape::Box { .. } | Shape::Ball { .. } => {
                    ctx.place(centre, t.scale, rot, e.key, NOT_A_PATCH, out);
                }
            },
        }
    }
}

const FACES: [(DVec3, DVec3, DVec3); 6] = [
    (
        DVec3::new(1.0, 0.0, 0.0),
        DVec3::new(0.0, 1.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
    ),
    (
        DVec3::new(-1.0, 0.0, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
    ),
    (
        DVec3::new(0.0, 1.0, 0.0),
        DVec3::new(-1.0, 0.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
    ),
    (
        DVec3::new(0.0, -1.0, 0.0),
        DVec3::new(1.0, 0.0, 0.0),
        DVec3::new(0.0, 0.0, 1.0),
    ),
    (
        DVec3::new(0.0, 0.0, 1.0),
        DVec3::new(1.0, 0.0, 0.0),
        DVec3::new(0.0, 1.0, 0.0),
    ),
    (
        DVec3::new(0.0, 0.0, -1.0),
        DVec3::new(1.0, 0.0, 0.0),
        DVec3::new(0.0, -1.0, 0.0),
    ),
];

pub fn surface(radii: DVec3, face: usize, s: f64, t: f64) -> DVec3 {
    let (n, u, v) = FACES[face % 6];
    (n + u * s + v * t).normalize_or_zero().mul_elem(radii)
}

pub fn patch_code(face: u8, level: u8, i: u32, j: u32) -> u64 {
    (face as u64) << 61 | (level as u64) << 56 | (i as u64) << 28 | j as u64
}

pub fn patch_parts(code: u64) -> (u8, u8, u32, u32) {
    (
        (code >> 61) as u8,
        ((code >> 56) & 0x1f) as u8,
        ((code >> 28) & 0x0fff_ffff) as u32,
        (code & 0x0fff_ffff) as u32,
    )
}

pub fn patch_bounds(radii: DVec3, code: u64) -> (DVec3, f64, f64) {
    let (face, level, i, j) = patch_parts(code);
    let n = (1u64 << level) as f64;
    let size = 2.0 / n;
    let (s0, t0) = (-1.0 + size * i as f64, -1.0 + size * j as f64);
    let centre = surface(radii, face as usize, s0 + 0.5 * size, t0 + 0.5 * size);
    let mut r = 0.0f64;
    for a in 0..3 {
        for b in 0..3 {
            let p = surface(
                radii,
                face as usize,
                s0 + 0.5 * size * a as f64,
                t0 + 0.5 * size * b as f64,
            );
            r = r.max((p - centre).length());
        }
    }
    let theta = size / GRID as f64;
    let curvature = radii.max_element() * radii.max_element() / radii.min_element();
    let error = curvature * theta * theta / 8.0;
    (centre, r * 1.1 + error, error)
}

fn height_over(radii: DVec3, p: DVec3) -> f64 {
    let d = p.length();
    if d <= 0.0 {
        return -radii.min_element();
    }
    let u = p * (1.0 / d);
    let k = (u.x / radii.x).powi(2) + (u.y / radii.y).powi(2) + (u.z / radii.z).powi(2);
    d - 1.0 / k.sqrt()
}

fn ellipsoid(
    radii: DVec3,
    centre_e: DVec3,
    key: ElementKey,
    t: &Rel,
    ctx: &Ctx,
    stack: &mut Vec<u64>,
    out: &mut Picture,
) {
    let rot = t.rot.as_quat();
    let cam_e = t.inverse().apply(ctx.pos) - centre_e;
    let floor = (height_over(radii, cam_e) * 0.9 * t.scale).max(NEAR_UNITS as f64);
    stack.clear();
    for face in 0..6u8 {
        stack.push(patch_code(face, 0, 0, 0));
    }
    while let Some(code) = stack.pop() {
        out.stats.patches_tested += 1;
        let (c, r, e) = patch_bounds(radii, code);
        let centre = t.apply(centre_e + c);
        let (r, e) = (r * t.scale, e * t.scale);
        let v = centre - ctx.pos;
        let d = v.length();
        if d > r && !ctx.frustum.sphere(v.as_vec3(), r as f32) {
            out.stats.outside += 1;
            continue;
        }
        let (face, level, i, j) = patch_parts(code);
        let dist = (d - r).max(floor);
        if level < MAX_LEVEL && ctx.px(e, dist) > TOLERANCE_PX as f64 {
            for (di, dj) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                stack.push(patch_code(face, level + 1, 2 * i + di, 2 * j + dj));
            }
            continue;
        }
        ctx.place(centre, t.scale, rot, key, code, out);
        out.stats.patches += 1;
        out.stats.bytes += PATCH_BYTES as u64;
    }
}

pub fn probe_error(frames: &Frames, pic: &Picture, key: ElementKey) -> Option<f64> {
    let d = pic.entry(key).filter(|d| !d.far)?;
    let (fid, e) = frames.element(key)?;
    let t = frames.rel(fid, pic.root).ok()?;
    let mut worst = 0.0f64;
    for p in e.probes() {
        let exact = t.apply(e.centre + p) - pic.camera.pos;
        let gpu = d.gpu_point(pic.view, p.as_vec3());
        worst = worst.max((gpu.as_dvec3() - exact).length());
    }
    Some(worst)
}

pub fn shift_px(a: &Picture, b: &Picture, lens: Lens) -> (f32, u32) {
    let mut at: HashMap<(ElementKey, u64), [f32; 2]> = HashMap::with_capacity(a.drawn.len());
    for d in &a.drawn {
        if let Some(p) = a.pixel(d, lens) {
            at.insert((d.element, d.patch), p);
        }
    }
    let (mut worst, mut common) = (0.0f32, 0u32);
    for d in &b.drawn {
        if let (Some(p), Some(q)) = (b.pixel(d, lens), at.get(&(d.element, d.patch))) {
            if p[0].abs() > 4.0 * lens.height_px || p[1].abs() > 4.0 * lens.height_px {
                continue;
            }
            common += 1;
            worst = worst.max((p[0] - q[0]).abs().max((p[1] - q[1]).abs()));
        }
    }
    (worst, common)
}
