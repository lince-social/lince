use super::types::{Kind, Prim, RootGpu, Style, StyleId, prim_flags, root_flags};
use crate::shell::Stream;
use crate::shell::placements::{Placements, Row, frame_of, pl_flags};
use lince_wire::{GlyphUses, ItemId, OverlayShape};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

pub const OVERLAY_ROOT_BASE: u32 = super::streams::RECT_ROOT_BASE + 256;
pub const OVERLAY_ROOTS: u32 = 4096;
pub const MAX_SHAPES: usize = 2048;
pub const MAX_STREAM_PRIMS: usize = lince_wire::gpu::BLOCK_PRIMS as usize;
pub const MAX_SEGMENTS: usize = 2048;
pub const MAX_LABEL_GLYPHS: usize = 96;
pub const MAX_VOLUMES: usize = 64;
pub const LABEL_LINE_PX: f32 = 15.0;

const _: () = assert!(
    OVERLAY_ROOT_BASE.checked_add(OVERLAY_ROOTS).is_some()
        && MAX_STREAM_PRIMS as u32 <= lince_wire::gpu::BLOCK_PRIMS,
    "the overlay's roots and its streams fit their tables"
);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub colour: u32,
    pub arrow: bool,
    pub force: bool,
}

pub const FORCE_STYLE: StyleId = StyleId(super::streams::OUTLINE_STYLE.0 - 1);
const _: () = assert!(
    FORCE_STYLE.0 > SHADOW_STYLE_BASE + SHADOW_RADIUS_MAX,
    "the force arrows' style lies between the shadows' and the outlines'"
);
pub const FORCE_PX: f64 = 2.0;

pub fn force_style(width: f32) -> Style {
    Style {
        params: [width, 0.0],
        ..Default::default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LabelAt {
    pub at: [f64; 2],
    pub z: f64,
    pub link: Option<[f32; 3]>,
    pub text: Arc<str>,
    pub colour: u32,
    pub offset: Option<[f32; 2]>,
    pub under: bool,
    pub orbit: bool,
    pub row: Row,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelRec {
    pub root: u32,
    pub at: [f64; 2],
    pub z: f64,
    pub px: [f32; 4],
    pub opacity: f32,
}

impl LabelAt {
    pub fn root(&self, opacity: f32) -> RootGpu {
        let mut root = overlay_root(self.at[0], self.at[1]);
        (root.cell[2], root.off[2]) = crate::geom::split_cell(self.z);
        root.opacity = opacity;
        root
    }
}

#[derive(Debug)]
pub struct LabelCamera {
    eye: lince_world::math::DVec3,
    projection: lince_world::math::Mat4,
    half: [f32; 2],
}

impl LabelCamera {
    pub fn new(camera: &lince_world::camera::Camera, width: f32, height: f32) -> Self {
        Self {
            eye: camera.pos,
            projection: camera.rel_to_clip(),
            half: [0.5 * width.max(1.), 0.5 * height.max(1.)],
        }
    }

    fn screen(&self, at: [f64; 2], z: f64) -> Option<[f64; 2]> {
        let rel = [
            (at[0] - self.eye.x) as f32,
            (at[1] - self.eye.y) as f32,
            (z - self.eye.z) as f32,
            1.,
        ];
        let [x, y, z, w] = lince_world::math::mat4_mul_vec4(&self.projection, rel);
        (w >= z && w > 0.).then(|| {
            [
                f64::from(x / w * self.half[0]),
                f64::from(y / w * self.half[1]),
            ]
        })
    }

    fn sees(&self, p: &LabelAt) -> bool {
        self.screen(p.at, p.z).is_some_and(|[x, y]| {
            x.abs() <= f64::from(self.half[0]) + 320. && y.abs() <= f64::from(self.half[1]) + 64.
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeAt {
    pub row: Row,
    pub size: [f32; 2],
    pub depth: f32,
    pub colour: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeRec {
    pub row: Row,
    pub roots: [u32; 3],
    pub from: RootGpu,
    pub size: [f32; 2],
    pub depth: f32,
}

#[derive(Debug, Default)]
pub struct Overlay {
    pub sets: Vec<(ItemId, Vec<OverlayShape>)>,
    pub under: Stream,
    pub over: Stream,
    pub labels: Vec<LabelRec>,
    pub volumes: Vec<VolumeRec>,
    pub line_root: u32,
    pub encoded: u64,
    pub uses: Arc<GlyphUses>,
    pub ensured: Vec<u32>,
    pub text_row: Option<Row>,
    pub waiting: bool,
    pub dirty: bool,
    pub shadows: Stream,
    pub shadow_radius: u32,
    pub shadow_extent: f32,
    pub forces: Vec<(Row, [f32; 2])>,
    pub gesture: Vec<Segment>,
    pub segments: Vec<Segment>,
    pub points: Vec<LabelAt>,
    pub orbit: OrbitTitles,
    pub boxes: Vec<VolumeAt>,
}

#[derive(Debug, Default)]
pub struct OrbitTitles {
    zoom: f64,
    visible: std::collections::HashSet<Row>,
}

impl OrbitTitles {
    pub fn filter(&mut self, points: &mut Vec<LabelAt>, zoom: f64, dirty: bool) {
        if !points.iter().any(|p| p.orbit) {
            return;
        }
        let alpha = ((zoom - 0.14) / 0.65).clamp(0., 1.).powf(0.65);
        if alpha >= 1. {
            self.zoom = zoom;
            self.visible.clear();
            return;
        }
        if alpha <= 0.01 {
            points.retain(|p| !p.orbit);
            self.visible.clear();
            return;
        }
        if self.zoom != zoom || dirty || self.visible.is_empty() {
            self.zoom = zoom;
            self.visible.clear();
            let mut placed = Vec::<[f64; 3]>::new();
            for p in points.iter().filter(|p| p.orbit) {
                let (x, y) = (p.at[0] * zoom, p.at[1] * zoom);
                let half = 3. * p.text.chars().count().min(MAX_LABEL_GLYPHS) as f64;
                if placed
                    .iter()
                    .any(|q| (x - q[0]).abs() < q[2] + half + 5. && (y - q[1]).abs() < 16.)
                {
                    continue;
                }
                self.visible.insert(p.row);
                placed.push([x, y, half]);
            }
        }
        points.retain_mut(|p| {
            if !p.orbit {
                return true;
            }
            if !self.visible.contains(&p.row) {
                return false;
            }
            p.colour = u32::from_le_bytes(
                p.colour
                    .to_le_bytes()
                    .map(|c| (f64::from(c) * alpha).round() as u8),
            );
            true
        });
    }
}

impl Overlay {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
            && self.forces.is_empty()
            && self.gesture.is_empty()
            && self.labels.is_empty()
            && self.volumes.is_empty()
            && self.under.range.is_empty()
            && self.over.range.is_empty()
    }

    pub fn set(&mut self, owner: ItemId, mut shapes: Vec<OverlayShape>) {
        if shapes.len() > MAX_SHAPES {
            let mut titles = 0;
            let mut others = 0;
            shapes.retain(|shape| {
                if matches!(shape, OverlayShape::OrbitTitle { .. }) {
                    titles += 1;
                    titles <= crate::shell::placements::ROW_CAPACITY
                } else {
                    others += 1;
                    others <= MAX_SHAPES
                }
            });
        }
        match self.sets.iter().position(|(o, _)| *o == owner) {
            Some(i) if shapes.is_empty() => {
                self.sets.remove(i);
            }
            Some(i) => self.sets[i].1 = shapes,
            None if shapes.is_empty() => return,
            None => self.sets.push((owner, shapes)),
        }
        self.dirty = true;
    }

    pub fn has(&self, owner: ItemId) -> bool {
        self.sets.iter().any(|(o, _)| *o == owner)
    }

    pub fn waits_on(&self, rows: &[Row]) -> bool {
        self.text_row.is_some_and(|r| rows.contains(&r))
    }
}

#[derive(Debug, Default)]
pub struct RootPool {
    next: u32,
    free: Vec<u32>,
}

impl RootPool {
    pub fn take(&mut self) -> Option<u32> {
        if let Some(slot) = self.free.pop() {
            return Some(slot);
        }
        if self.next >= OVERLAY_ROOTS {
            return None;
        }
        let slot = OVERLAY_ROOT_BASE.checked_add(self.next)?;
        self.next += 1;
        Some(slot)
    }

    pub fn give(&mut self, slot: u32) {
        let own = slot >= OVERLAY_ROOT_BASE && slot - OVERLAY_ROOT_BASE < self.next;
        if own && !self.free.contains(&slot) {
            self.free.push(slot);
        }
    }
}

pub const SHADOW_RADIUS_MAX: u32 = 32;
pub const SHADOW_STYLE_BASE: u32 = 2;
pub const SHADOW_COLOUR: u32 = 0x5900_0000;
pub const SHADOW_CORNER: f32 = 4.0;

const _: () = assert!(
    SHADOW_STYLE_BASE > 1 && SHADOW_STYLE_BASE + SHADOW_RADIUS_MAX < super::streams::ORBIT_STYLE.0,
    "the shadows' styles are the Stage's, between the arrows' and the outlines'"
);

pub fn shadow_style(radius: u32) -> Style {
    let r = radius.min(SHADOW_RADIUS_MAX) as f32;
    Style {
        radii: [SHADOW_CORNER; 4],
        border: [0.0, 0.25 * r, r / 3.0, 0.0],
        colour2: SHADOW_COLOUR,
        ..Default::default()
    }
}

pub fn shadow_style_id(radius: u32) -> StyleId {
    StyleId(SHADOW_STYLE_BASE + radius.clamp(1, SHADOW_RADIUS_MAX))
}

pub fn shadow_extent(radius: u32) -> f32 {
    let r = radius.min(SHADOW_RADIUS_MAX) as f32;
    if radius == 0 { 0.0 } else { 1.25 * r }
}

#[inline]
pub fn shadow_pad_px(extent: f32, ppu: f64) -> i32 {
    if extent > 0.0 && ppu.is_finite() {
        (extent as f64 * ppu).ceil().clamp(0.0, 4096.0) as i32
    } else {
        0
    }
}

pub fn encode_shadows(pl: &Placements, z_list: &[Row], style: StyleId, out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(z_list.len());
    for &r in z_list {
        let h = pl.half_ext[r as usize];
        out.push(Prim::rect(
            Kind::Shadow,
            [0.0, 0.0, 2.0 * h[0], 2.0 * h[1]],
            0,
            prim_flags::ROOT_DIRECT,
            style,
            r,
            0,
        ));
    }
}

pub fn point(pl: &Placements, row: Row, at: Option<[f32; 2]>) -> [f64; 2] {
    let i = row as usize;
    let p = &pl.resolved[i];
    match at {
        None => [p.pos[0], p.pos[1]],
        Some([x, y]) => {
            let (o, m0, m1) = frame_of(p, pl.half_ext[i]);
            [
                o[0] + (m0[0] * x + m1[0] * y) as f64,
                o[1] + (m0[1] * x + m1[1] * y) as f64,
            ]
        }
    }
}

fn finite(p: [f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite()
}

fn outline(c: [[f64; 2]; 4], colour: u32, out: &mut Vec<Segment>) {
    if !c.iter().all(|p| finite(*p)) {
        return;
    }
    for k in 0..4 {
        if out.len() >= MAX_SEGMENTS {
            return;
        }
        out.push(Segment {
            a: c[k],
            b: c[(k + 1) % 4],
            colour,
            arrow: false,
            force: false,
        });
    }
}

pub fn resolve(
    pl: &Placements,
    z_list: &[Row],
    sets: &[(ItemId, Vec<OverlayShape>)],
    row_of: &dyn Fn(ItemId) -> Option<Row>,
    segments: &mut Vec<Segment>,
    labels: &mut Vec<LabelAt>,
) {
    segments.clear();
    labels.clear();
    for (_, shapes) in sets {
        for shape in shapes {
            match shape {
                OverlayShape::OrbitTitle { item, text, colour } => {
                    let Some(row) = row_of(*item) else { continue };
                    let i = row as usize;
                    if pl.flags[i] & pl_flags::HIDDEN != 0 || text.is_empty() {
                        continue;
                    }
                    let h = pl.half_ext[i];
                    let at = point(pl, row, Some([h[0], 2. * h[1]]));
                    if finite(at) {
                        labels.push(LabelAt {
                            at,
                            z: pl.resolved[i].pos[2],
                            link: None,
                            text: text.clone(),
                            colour: *colour,
                            offset: None,
                            under: false,
                            orbit: true,
                            row,
                        });
                    }
                }
                OverlayShape::EdgeLabel { a, b, text, colour } => {
                    let (Some(ra), Some(rb)) = (row_of(*a), row_of(*b)) else {
                        continue;
                    };
                    let (pa, pb) = (point(pl, ra, None), point(pl, rb, None));
                    let at = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5];
                    if finite(at) && !text.is_empty() {
                        let za = pl.resolved[ra as usize].pos[2];
                        let zb = pl.resolved[rb as usize].pos[2];
                        labels.push(LabelAt {
                            at,
                            z: (za + zb) * 0.5,
                            link: (pl.flags[ra as usize] & pl_flags::ORBIT != 0).then_some([
                                (pb[0] - pa[0]) as f32,
                                (pb[1] - pa[1]) as f32,
                                (zb - za) as f32,
                            ]),
                            text: text.clone(),
                            colour: *colour,
                            offset: None,
                            under: true,
                            orbit: false,
                            row: if pl.opacity[ra as usize] <= pl.opacity[rb as usize] {
                                ra
                            } else {
                                rb
                            },
                        });
                    }
                }
                OverlayShape::Outline { item, rect, colour } => {
                    let Some(row) = row_of(*item) else { continue };
                    let i = row as usize;
                    let h = pl.half_ext[i];
                    let [x, y, w, hgt] = rect.unwrap_or([0.0, 0.0, 2.0 * h[0], 2.0 * h[1]]);
                    let c = [
                        point(pl, row, Some([x, y])),
                        point(pl, row, Some([x + w, y])),
                        point(pl, row, Some([x + w, y + hgt])),
                        point(pl, row, Some([x, y + hgt])),
                    ];
                    outline(c, *colour, segments);
                }
                OverlayShape::Outlines { colour, hidden } => {
                    for &row in z_list {
                        let i = row as usize;
                        if pl
                            .flags
                            .get(i)
                            .is_none_or(|f| (f & pl_flags::HIDDEN != 0) != *hidden)
                            || i >= pl.resolved.len()
                            || i >= pl.half_ext.len()
                        {
                            continue;
                        }
                        let h = pl.half_ext[i];
                        let (w, hgt) = (2.0 * h[0], 2.0 * h[1]);
                        let c = [
                            point(pl, row, Some([0.0, 0.0])),
                            point(pl, row, Some([w, 0.0])),
                            point(pl, row, Some([w, hgt])),
                            point(pl, row, Some([0.0, hgt])),
                        ];
                        outline(c, *colour, segments);
                    }
                }
                OverlayShape::Line {
                    a,
                    b,
                    colour,
                    arrow,
                } => {
                    let (Some(ra), Some(rb)) = (row_of(a.item), row_of(b.item)) else {
                        continue;
                    };
                    let (pa, pb) = (point(pl, ra, a.at), point(pl, rb, b.at));
                    if finite(pa) && finite(pb) && segments.len() < MAX_SEGMENTS {
                        segments.push(Segment {
                            a: pa,
                            b: pb,
                            colour: *colour,
                            arrow: *arrow,
                            force: false,
                        });
                    }
                }
                OverlayShape::Label {
                    at,
                    offset,
                    text,
                    colour,
                } => {
                    let Some(row) = row_of(at.item) else { continue };
                    let p = point(pl, row, at.at);
                    if finite(p) && !text.is_empty() && offset.iter().all(|o| o.is_finite()) {
                        labels.push(LabelAt {
                            at: p,
                            z: 0.,
                            link: None,
                            text: text.clone(),
                            colour: *colour,
                            offset: Some(*offset),
                            under: false,
                            orbit: false,
                            row,
                        });
                    }
                }
                OverlayShape::Volume { .. } => {}
            }
        }
    }
}

pub fn visible_labels(
    labels: &mut Vec<LabelAt>,
    window: Option<crate::geom::DRect>,
    cameras: &[LabelCamera],
) {
    if window.is_some() || !cameras.is_empty() {
        labels.retain(|p| {
            (!p.orbit && !p.under)
                || window.is_some_and(|bounds| {
                    p.at[0] >= bounds.x0
                        && p.at[0] <= bounds.x1
                        && p.at[1] >= bounds.y0
                        && p.at[1] <= bounds.y1
                })
                || cameras.iter().any(|cam| cam.sees(p))
        });
    }
    let limit = OVERLAY_ROOTS as usize / 2;
    if labels.len() > limit {
        labels.sort_by_key(|p| !p.orbit);
        labels.truncate(limit);
    }
}

pub fn place_link_names(labels: &mut [LabelAt], zoom: f64, camera: Option<&LabelCamera>) {
    if !labels.iter().any(|p| p.link.is_some()) {
        return;
    }
    let screen = |at: [f64; 2], z| match camera {
        Some(cam) => cam.screen(at, z),
        None => Some([at[0] * zoom, at[1] * zoom]),
    };
    let line = f64::from(LABEL_LINE_PX);
    let band = |y: f64| (y / line).floor() as i64;
    let half = |p: &LabelAt| 3. * p.text.chars().take(MAX_LABEL_GLYPHS).count() as f64 + 2.;
    let mut occupied = std::collections::BTreeMap::<i64, Vec<[f64; 3]>>::new();
    for p in labels.iter().filter(|p| p.orbit) {
        if let Some([x, y]) = screen(p.at, p.z) {
            let y = y + 6. + line * 0.5;
            occupied.entry(band(y)).or_default().push([x, y, half(p)]);
        }
    }
    for p in labels {
        let Some([dx, dy, dz]) = p.link else { continue };
        let width = half(p);
        let Some(mid) = screen(p.at, p.z) else {
            continue;
        };
        let mut anchor = mid;
        for t in [0., -0.12, 0.12, -0.23, 0.23] {
            let at = [p.at[0] + t * f64::from(dx), p.at[1] + t * f64::from(dy)];
            let z = p.z + t * f64::from(dz);
            let Some([x, y]) = (if t == 0. { Some(mid) } else { screen(at, z) }) else {
                continue;
            };
            let b = band(y);
            let mut nearby = occupied.range(b.saturating_sub(1)..=b.saturating_add(1));
            if !nearby.any(|(_, row)| {
                row.iter()
                    .any(|q| (x - q[0]).abs() < width + q[2] && (y - q[1]).abs() < line)
            }) {
                p.at = at;
                p.z = z;
                anchor = [x, y];
                break;
            }
        }
        let [x, y] = anchor;
        occupied.entry(band(y)).or_default().push([x, y, width]);
    }
}

pub fn resolve_volumes(
    pl: &Placements,
    sets: &[(ItemId, Vec<OverlayShape>)],
    row_of: &dyn Fn(ItemId) -> Option<Row>,
    volumes: &mut Vec<VolumeAt>,
) {
    volumes.clear();
    for (_, shapes) in sets {
        for shape in shapes {
            let OverlayShape::Volume {
                item,
                depth,
                colour,
            } = shape
            else {
                continue;
            };
            let Some(row) = row_of(*item) else { continue };
            let h = pl.half_ext[row as usize];
            let size = [2.0 * h[0], 2.0 * h[1]];
            if volumes.len() < MAX_VOLUMES
                && depth.is_finite()
                && *depth > 0.0
                && size.iter().all(|s| s.is_finite() && *s > 0.0)
            {
                volumes.push(VolumeAt {
                    row,
                    size,
                    depth: *depth,
                    colour: *colour,
                });
            }
        }
    }
}

pub fn volumes_fingerprint(volumes: &[VolumeAt]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    volumes.len().hash(&mut h);
    for v in volumes {
        (
            v.row,
            v.size[0].to_bits(),
            v.size[1].to_bits(),
            v.depth.to_bits(),
            v.colour,
        )
            .hash(&mut h);
    }
    h.finish()
}

fn root_at(
    origin: [f64; 3],
    flags: u32,
    m0: [f32; 3],
    m1: [f32; 3],
    m2: [f32; 3],
    scale: f32,
) -> RootGpu {
    let (cx, fx) = crate::geom::split_cell(origin[0]);
    let (cy, fy) = crate::geom::split_cell(origin[1]);
    let (cz, fz) = crate::geom::split_cell(origin[2]);
    RootGpu {
        cell: [cx, cy, cz],
        flags,
        off: [fx, fy, fz],
        opacity: 1.0,
        m0: [m0[0], m0[1], m0[2], 0.0],
        m1: [m1[0], m1[1], m1[2], scale],
        m2: [m2[0], m2[1], m2[2], 0.0],
    }
}

pub fn volume_roots(base: &RootGpu, height: f32, depth: f32) -> Option<[RootGpu; 3]> {
    let (x, y, n) = (
        [base.m0[0], base.m0[1], base.m0[2]],
        [base.m1[0], base.m1[1], base.m1[2]],
        [base.m2[0], base.m2[1], base.m2[2]],
    );
    let scale = base.m1[3];
    let all = [x, y, n];
    if !all.iter().flatten().all(|c| c.is_finite())
        || !base.off.iter().all(|c| c.is_finite())
        || !scale.is_finite()
        || !height.is_finite()
        || !depth.is_finite()
    {
        return None;
    }
    let cell = crate::geom::CELL;
    let origin = [
        base.cell[0] as f64 * cell + base.off[0] as f64,
        base.cell[1] as f64 * cell + base.off[1] as f64,
        base.cell[2] as f64 * cell + base.off[2] as f64,
    ];
    let along = |v: [f32; 3], d: f32| {
        [
            origin[0] + (v[0] * d) as f64,
            origin[1] + (v[1] * d) as f64,
            origin[2] + (v[2] * d) as f64,
        ]
    };
    let flags = (base.flags & root_flags::HIDDEN)
        | root_flags::ROTATED
        | if scale != 1.0 { root_flags::SCALED } else { 0 };
    let down = [-n[0], -n[1], -n[2]];
    Some([
        root_at(along(n, -depth), flags, x, y, n, scale),
        root_at(origin, flags, x, down, y, scale),
        root_at(along(y, height), flags, x, down, y, scale),
    ])
}

pub fn encode_volume(v: &VolumeAt, roots: [u32; 3], out: &mut Vec<Prim>) {
    let [w, h] = v.size;
    let d = v.depth;
    let line = |a: [f32; 2], b: [f32; 2], root: u32| {
        Prim::line(a, b, v.colour, prim_flags::ROOT_DIRECT, StyleId(0), root, 0)
    };
    let prims = [
        line([0.0, 0.0], [w, 0.0], roots[0]),
        line([w, 0.0], [w, h], roots[0]),
        line([w, h], [0.0, h], roots[0]),
        line([0.0, h], [0.0, 0.0], roots[0]),
        line([0.0, 0.0], [0.0, d], roots[1]),
        line([w, 0.0], [w, d], roots[1]),
        line([0.0, 0.0], [0.0, d], roots[2]),
        line([w, 0.0], [w, d], roots[2]),
    ];
    if out.len() + prims.len() <= MAX_STREAM_PRIMS {
        out.extend_from_slice(&prims);
    }
}

pub fn fingerprint(segments: &[Segment], labels: &[LabelAt]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    segments.len().hash(&mut h);
    for s in segments {
        (
            s.a[0].to_bits(),
            s.a[1].to_bits(),
            s.b[0].to_bits(),
            s.b[1].to_bits(),
            s.colour,
            s.arrow,
            s.force,
        )
            .hash(&mut h);
    }
    labels.len().hash(&mut h);
    for l in labels {
        l.text.hash(&mut h);
        (
            l.colour,
            l.offset.map(|o| [o[0].to_bits(), o[1].to_bits()]),
            l.under,
            l.orbit,
        )
            .hash(&mut h);
    }
    h.finish() | 1
}

pub fn overlay_root(x: f64, y: f64) -> RootGpu {
    let (cx, fx) = crate::geom::split_cell(x);
    let (cy, fy) = crate::geom::split_cell(y);
    RootGpu {
        cell: [cx, cy, 0],
        flags: 0,
        off: [fx, fy, 0.0],
        opacity: 1.0,
        m0: [1.0, 0.0, 0.0, 0.0],
        m1: [0.0, 1.0, 0.0, 1.0],
        m2: [0.0, 0.0, 1.0, 0.0],
    }
}

pub fn encode_segments(segments: &[Segment], origin: [f64; 2], root: u32, out: &mut Vec<Prim>) {
    for s in segments {
        if out.len() >= MAX_STREAM_PRIMS {
            return;
        }
        let p = |w: [f64; 2]| [(w[0] - origin[0]) as f32, (w[1] - origin[1]) as f32];
        let (a, b) = (p(s.a), p(s.b));
        if !(a[0].is_finite() && a[1].is_finite() && b[0].is_finite() && b[1].is_finite()) {
            continue;
        }
        let flags = prim_flags::ROOT_DIRECT | if s.arrow { prim_flags::ARROW_B } else { 0 };
        out.push(Prim::line(
            a,
            b,
            s.colour,
            flags,
            if s.force { FORCE_STYLE } else { StyleId(0) },
            root,
            0,
        ));
    }
}

pub fn origin_of(segments: &[Segment]) -> [f64; 2] {
    segments
        .first()
        .map_or([0.0, 0.0], |s| [s.a[0].floor(), s.a[1].floor()])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::placements::{Authority, Pose};
    use lince_wire::OverlayAt;

    #[test]
    fn orbit_titles_fade_with_zoom_and_stay_visible_when_another_record_passes() {
        let point = |row, x| LabelAt {
            at: [x, 0.],
            z: 0.,
            link: None,
            text: "Lince".into(),
            colour: u32::MAX,
            offset: None,
            under: false,
            orbit: true,
            row,
        };
        let mut filter = OrbitTitles::default();
        let mut pts = vec![point(1, 0.), point(2, 200.)];
        filter.filter(&mut pts, 1., true);
        assert_eq!(pts.len(), 2);
        pts[1].at = [1., 0.];
        filter.filter(&mut pts, 1., false);
        assert_eq!(pts.len(), 2);
        filter.filter(&mut pts, 0.5, false);
        assert_eq!(pts.len(), 1);
        assert!((1..u32::MAX).contains(&pts[0].colour));
        filter.filter(&mut pts, 0.1, false);
        assert!(pts.is_empty());
        let mut crowded = (0..1000).map(|i| point(i, 2.)).collect::<Vec<_>>();
        filter.filter(&mut crowded, 1.2, true);
        assert_eq!(crowded.len(), 1000);
        assert!(crowded.iter().all(|p| p.colour == u32::MAX));
        assert!(MAX_STREAM_PRIMS >= crowded.len() * MAX_LABEL_GLYPHS);
        let mut offscreen = (0..3000).map(|i| point(i, 5000.)).collect::<Vec<_>>();
        offscreen.extend(crowded);
        visible_labels(
            &mut offscreen,
            Some(crate::geom::DRect {
                x0: 0.,
                x1: 100.,
                y0: -10.,
                y1: 10.,
            }),
            &[],
        );
        assert_eq!(offscreen.len(), 1000);
        assert_eq!(offscreen.last().unwrap().row, 999);
    }

    fn table() -> (Placements, Row, Row) {
        let mut pl = Placements::default();
        let a = pl
            .push(
                0,
                Pose::flat(100.0, 100.0),
                [10.0, 5.0, 0.0],
                0x11,
                Authority::Authored,
            )
            .unwrap();
        let b = pl
            .push(
                0,
                Pose::flat(300.0, 200.0),
                [20.0, 8.0, 0.0],
                0x22,
                Authority::Authored,
            )
            .unwrap();
        (pl, a, b)
    }

    #[test]
    fn crossing_link_names_can_slide_along_their_links_in_either_view() {
        let label = |link| LabelAt {
            at: [0., 0.],
            z: 0.,
            link: Some(link),
            text: "supplies".into(),
            colour: u32::MAX,
            offset: None,
            under: true,
            orbit: false,
            row: 1,
        };
        let cam = lince_world::camera::Camera::from_yaw_pitch(
            lince_world::math::DVec3::new(0., 0., 1000.),
            0.,
            -std::f32::consts::FRAC_PI_2,
            1.,
            0.5,
            1.5,
        );
        let room = LabelCamera::new(&cam, 1500., 1000.);
        for camera in [None, Some(&room)] {
            let mut names = [label([200., 0., 0.]), label([0., 200., 0.])];
            let print = fingerprint(&[], &names);
            place_link_names(&mut names, 1., camera);
            assert_eq!(names[0].at, [0., 0.]);
            assert_eq!(names[1].at[0], 0.);
            assert!((15.0..50.).contains(&names[1].at[1].abs()));
            assert_eq!(fingerprint(&[], &names), print);
        }
    }

    #[test]
    fn an_arrows_label_hangs_on_the_middle_between_its_ends() {
        let (pl, a, b) = table();
        let sets = vec![(
            9,
            vec![
                OverlayShape::EdgeLabel {
                    a: 1,
                    b: 2,
                    text: Arc::from("supplies"),
                    colour: 7,
                },
                OverlayShape::EdgeLabel {
                    a: 1,
                    b: 77,
                    text: Arc::from("gone"),
                    colour: 7,
                },
            ],
        )];
        let row_of = |item: ItemId| match item {
            1 => Some(a),
            2 => Some(b),
            _ => None,
        };
        let (mut segs, mut labels) = (Vec::new(), Vec::new());
        resolve(&pl, &[a, b], &sets, &row_of, &mut segs, &mut labels);
        assert!(segs.is_empty());
        assert_eq!(
            labels.len(),
            1,
            "a label whose end is no item of the workspace is left out"
        );
        assert_eq!(
            (
                labels[0].at,
                labels[0].under,
                labels[0].offset,
                labels[0].row
            ),
            ([200.0, 150.0], true, None, a)
        );
    }

    #[test]
    fn an_outline_is_four_lines_around_the_box_and_a_line_joins_two_points() {
        let (pl, a, b) = table();
        let sets = vec![(
            9,
            vec![
                OverlayShape::Outline {
                    item: 1,
                    rect: None,
                    colour: 3,
                },
                OverlayShape::Line {
                    a: OverlayAt::centre(1),
                    b: OverlayAt::point(2, [0.0, 0.0]),
                    colour: 4,
                    arrow: true,
                },
            ],
        )];
        let row_of = |item: ItemId| if item == 1 { Some(a) } else { Some(b) };
        let (mut segs, mut labels) = (Vec::new(), Vec::new());
        resolve(&pl, &[a, b], &sets, &row_of, &mut segs, &mut labels);
        assert_eq!(segs.len(), 5);
        assert_eq!(
            (segs[0].a, segs[0].b),
            ([90.0, 95.0], [110.0, 95.0]),
            "the top side first"
        );
        assert_eq!(
            (segs[4].a, segs[4].b, segs[4].arrow),
            ([100.0, 100.0], [280.0, 192.0], true)
        );
        let origin = origin_of(&segs);
        let mut prims = Vec::new();
        encode_segments(&segs, origin, OVERLAY_ROOT_BASE, &mut prims);
        assert_eq!(prims.len(), 5);
        assert_eq!(prims[0].kind_bits(), Kind::Line as u32);
        assert_eq!(
            prims[0].flags() & prim_flags::ROOT_DIRECT,
            prim_flags::ROOT_DIRECT
        );
        assert_eq!(prims[4].flags() & prim_flags::ARROW_B, prim_flags::ARROW_B);
        assert_eq!(
            (prims[0].a, prims[0].node),
            ([0.0, 0.0, 20.0, 0.0], OVERLAY_ROOT_BASE)
        );
    }

    #[test]
    fn the_fingerprint_follows_the_lines_and_the_texts_but_not_a_labels_point() {
        let (mut pl, a, b) = table();
        let sets = vec![(
            9,
            vec![
                OverlayShape::EdgeLabel {
                    a: 1,
                    b: 2,
                    text: Arc::from("supplies"),
                    colour: 7,
                },
                OverlayShape::Outlines {
                    colour: 1,
                    hidden: false,
                },
            ],
        )];
        let row_of = |item: ItemId| if item == 1 { Some(a) } else { Some(b) };
        let (mut segs, mut labels) = (Vec::new(), Vec::new());
        resolve(&pl, &[a, b], &sets, &row_of, &mut segs, &mut labels);
        assert_eq!(segs.len(), 8, "every item of the workspace outlined");
        let hidden = vec![(
            9,
            vec![OverlayShape::Outlines {
                colour: 1,
                hidden: true,
            }],
        )];
        let (mut none, mut no_labels) = (Vec::new(), Vec::new());
        resolve(&pl, &[a, b], &hidden, &row_of, &mut none, &mut no_labels);
        assert!(none.is_empty(), "no row is hidden");
        let before = fingerprint(&segs, &labels);
        assert_ne!(before, 0);
        let only_labels = fingerprint(&[], &labels);
        pl.resolved[b as usize].pos[0] += 10.0;
        resolve(&pl, &[a, b], &sets, &row_of, &mut segs, &mut labels);
        assert_ne!(
            fingerprint(&segs, &labels),
            before,
            "an outlined item moved"
        );
        assert_eq!(
            fingerprint(&[], &labels),
            only_labels,
            "a label that moved keeps its prims"
        );
    }

    #[test]
    fn a_volume_hangs_below_its_face_on_three_roots() {
        let (pl, a, _) = table();
        let sets = vec![(
            9,
            vec![
                OverlayShape::Volume {
                    item: 1,
                    depth: 30.0,
                    colour: 5,
                },
                OverlayShape::Volume {
                    item: 1,
                    depth: f32::NAN,
                    colour: 5,
                },
            ],
        )];
        let row_of = |item: ItemId| (item == 1).then_some(a);
        let mut volumes = Vec::new();
        resolve_volumes(&pl, &sets, &row_of, &mut volumes);
        assert_eq!(
            volumes,
            vec![VolumeAt {
                row: a,
                size: [20.0, 10.0],
                depth: 30.0,
                colour: 5
            }],
            "a depth that is no number is left out"
        );
        let base = pl.root(a);
        let roots = volume_roots(&base, 10.0, 30.0).expect("a finite root");
        let z = |r: &RootGpu| r.cell[2] as f64 * crate::geom::CELL + r.off[2] as f64;
        let xy = |r: &RootGpu| {
            [
                r.cell[0] as f64 * crate::geom::CELL + r.off[0] as f64,
                r.cell[1] as f64 * crate::geom::CELL + r.off[1] as f64,
            ]
        };
        assert_eq!((xy(&roots[0]), z(&roots[0])), ([90.0, 95.0], -30.0));
        assert_eq!((xy(&roots[1]), z(&roots[1])), ([90.0, 95.0], 0.0));
        assert_eq!((xy(&roots[2]), z(&roots[2])), ([90.0, 105.0], 0.0));
        assert_eq!(
            [roots[1].m1[0], roots[1].m1[1], roots[1].m1[2]],
            [0.0, 0.0, -1.0]
        );
        let mut prims = Vec::new();
        encode_volume(
            &volumes[0],
            [
                OVERLAY_ROOT_BASE,
                OVERLAY_ROOT_BASE + 1,
                OVERLAY_ROOT_BASE + 2,
            ],
            &mut prims,
        );
        assert_eq!(prims.len(), 8);
        assert_eq!(
            (prims[4].a, prims[4].node),
            ([0.0, 0.0, 0.0, 30.0], OVERLAY_ROOT_BASE + 1)
        );
        assert_ne!(volumes_fingerprint(&volumes), volumes_fingerprint(&[]));
    }

    #[test]
    fn a_shadow_per_row_in_stacking_order_reaching_a_radius_and_its_offset() {
        let (pl, a, b) = table();
        let mut out = Vec::new();
        encode_shadows(&pl, &[b, a], shadow_style_id(12), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(
            (out[0].node, out[0].a, out[0].kind_bits()),
            (b, [0.0, 0.0, 40.0, 16.0], Kind::Shadow as u32)
        );
        assert_eq!(out[1].style_id(), StyleId(SHADOW_STYLE_BASE + 12));
        let st = shadow_style(12);
        assert_eq!(
            (st.border, st.colour2),
            ([0.0, 3.0, 4.0, 0.0], SHADOW_COLOUR)
        );
        assert_eq!(shadow_extent(12), 3.0 + 3.0 * 4.0);
        assert_eq!(
            (
                shadow_extent(0),
                shadow_pad_px(0.0, 2.0),
                shadow_pad_px(15.0, 2.0)
            ),
            (0.0, 0, 30)
        );
        assert_eq!(
            shadow_style_id(99),
            StyleId(SHADOW_STYLE_BASE + SHADOW_RADIUS_MAX)
        );
    }

    #[test]
    fn root_slots_are_handed_out_once_and_reused_when_given_back() {
        let mut pool = RootPool::default();
        let (a, b) = (pool.take().unwrap(), pool.take().unwrap());
        assert_eq!((a, b), (OVERLAY_ROOT_BASE, OVERLAY_ROOT_BASE + 1));
        pool.give(a);
        pool.give(a);
        pool.give(7);
        assert_eq!(pool.take(), Some(a));
        assert_eq!(
            pool.take(),
            Some(OVERLAY_ROOT_BASE + 2),
            "a slot given back twice is free once"
        );
        let mut n = 3;
        while pool.take().is_some() {
            n += 1;
        }
        assert_eq!(n, OVERLAY_ROOTS);
    }

    #[test]
    fn an_owners_shapes_are_replaced_whole_and_an_empty_list_removes_them() {
        let mut o = Overlay::default();
        assert!(o.is_empty());
        o.set(
            4,
            vec![OverlayShape::Outlines {
                colour: 1,
                hidden: false,
            }],
        );
        assert!(o.has(4) && o.dirty && !o.is_empty());
        o.dirty = false;
        o.set(5, Vec::new());
        assert!(!o.dirty, "nothing kept, nothing changed");
        o.set(4, Vec::new());
        assert!(!o.has(4) && o.dirty);
    }
}
