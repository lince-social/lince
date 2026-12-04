//! The overlay of a workspace (render's DR-101): what items ask the Stage to draw around its
//! items — a relation's name on its arrow, Inspection's outlines, connection lines and labels
//! (`lince_wire::OverlayShape`, `ShellRequest::SetOverlay`).
//!
//! Content knows no positions, so a shape names the items it hangs on; this module turns the
//! shapes into world geometry from the placement table as it is now, and into prims the Stage
//! already draws:
//!
//! | What | Prims | Root | When an item moves |
//! | --- | --- | --- | --- |
//! | outlines, connection lines | `Line`, style 0 (one device px) | one root per workspace | re-encoded (they are few) |
//! | a label's text | `Glyph`, screen-sized | one root per label, at its point | the root is written again, nothing re-encoded |
//!
//! Two streams per workspace: `under` (arrow labels, drawn after the edge stream, under the
//! items) and `over` (everything else, drawn after the marks). Both are ordinary commands of the
//! general pipeline (`DrawCmd::quads`), as a stand-in summary's are.
//!
//! The whole of it is behind the gate of unvalidated GPU paths
//! (`lince_wire::unvalidated::path::OVERLAY`): with the gate closed the Stage keeps no shapes, so
//! nothing here runs and nothing is drawn.

use super::types::{Kind, Prim, RootGpu, Style, StyleId, prim_flags, root_flags};
use crate::shell::Stream;
use crate::shell::placements::{Placements, Row, frame_of, pl_flags};
use lince_wire::{GlyphUses, ItemId, OverlayShape};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// The first root slot of the overlay's own roots: past the live rectangles' (one per workspace,
/// and a workspace's index is a byte).
pub const OVERLAY_ROOT_BASE: u32 = super::streams::RECT_ROOT_BASE + 256;
/// Roots the overlays of all workspaces share: one per label drawn, one per workspace with lines.
pub const OVERLAY_ROOTS: u32 = 1024;
/// Shapes kept of one owner; the rest are left out.
pub const MAX_SHAPES: usize = 2048;
/// Prims of one overlay stream at most: one arena range, well inside a block.
pub const MAX_STREAM_PRIMS: usize = 4096;
/// Line segments drawn at most (an outline is four).
pub const MAX_SEGMENTS: usize = 2048;
/// Glyphs drawn of one label at most.
pub const MAX_LABEL_GLYPHS: usize = 96;
/// Volumes drawn of one workspace at most (three roots each).
pub const MAX_VOLUMES: usize = 64;
/// The height of a label's line, logical px: what is damaged around a label, and how far a
/// centred label's top lies above its point (half of it).
pub const LABEL_LINE_PX: f32 = 15.0;

const _: () = assert!(
    OVERLAY_ROOT_BASE.checked_add(OVERLAY_ROOTS).is_some()
        && MAX_STREAM_PRIMS as u32 <= lince_wire::gpu::BLOCK_PRIMS,
    "the overlay's roots and its streams fit their tables"
);

/// A line the overlay draws, in the workspace's world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub colour: u32,
    pub arrow: bool,
    /// Drawn in [`FORCE_STYLE`] (an Area's force arrow, `stage::area_watch`), else one device px.
    pub force: bool,
}

/// The style of the force arrows of the watched drawn Area (`stage::area_watch`): a line
/// [`FORCE_PX`] logical px wide, as the old arrows were, whatever the zoom (its width in world
/// units is written again when the zoom changes). Past the shadows', before the outlines'.
pub const FORCE_STYLE: StyleId = StyleId(super::streams::OUTLINE_STYLE.0 - 1);
const _: () = assert!(
    FORCE_STYLE.0 > SHADOW_STYLE_BASE + SHADOW_RADIUS_MAX,
    "the force arrows' style lies between the shadows' and the outlines'"
);
/// A force arrow's width, logical px of the view that shows it (the old arrows' 2 px).
pub const FORCE_PX: f64 = 2.0;

/// [`FORCE_STYLE`]'s record for a line `width` world units wide.
pub fn force_style(width: f32) -> Style {
    Style {
        params: [width, 0.0],
        ..Default::default()
    }
}

/// A label the overlay draws: where its point is now and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelAt {
    /// The world point it hangs on.
    pub at: [f64; 2],
    pub text: Arc<str>,
    pub colour: u32,
    /// Its top-left corner from the point, logical px; `None`: centred on the point.
    pub offset: Option<[f32; 2]>,
    /// Drawn under the workspace's items (an arrow's label).
    pub under: bool,
    /// A row it hangs on: the placement named when its glyphs are asked for.
    pub row: Row,
}

/// A label as it was encoded: its root and what was last written there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelRec {
    pub root: u32,
    pub at: [f64; 2],
    /// The box of its text around the root's origin, logical px: x0, y0, x1, y1.
    pub px: [f32; 4],
}

/// A volume the overlay draws in a 3D view: the box below a placement's face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeAt {
    pub row: Row,
    /// The face's size, item units.
    pub size: [f32; 2],
    /// How far below the face the box reaches, item units.
    pub depth: f32,
    pub colour: u32,
}

/// A volume as it was encoded: its three roots (the bottom's plane, the planes of the two faces
/// through the top and the bottom edge of the item's face) and the placement's root they were
/// last written from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeRec {
    pub row: Row,
    pub roots: [u32; 3],
    pub from: RootGpu,
    pub size: [f32; 2],
    pub depth: f32,
}

/// The overlay of one workspace.
#[derive(Debug, Default)]
pub struct Overlay {
    /// The shapes, by the item that owns them.
    pub sets: Vec<(ItemId, Vec<OverlayShape>)>,
    /// Arrow labels: drawn under the items.
    pub under: Stream,
    /// Everything else: drawn above the items and the marks.
    pub over: Stream,
    /// The labels encoded, one root each.
    pub labels: Vec<LabelRec>,
    /// The volumes encoded (3D views only), three roots each.
    pub volumes: Vec<VolumeRec>,
    /// The root of the lines; 0 while there is none.
    pub line_root: u32,
    /// What the streams were encoded from: the lines' world geometry and the labels' texts.
    pub encoded: u64,
    /// The labels' glyphs, for the text ensure.
    pub uses: Arc<GlyphUses>,
    /// The label contexts the glyphs were ensured at since they were encoded.
    pub ensured: Vec<u32>,
    /// The placement named in the glyphs' raster requests: when its rasters land the workspace is
    /// drawn again ([`Overlay::waits_on`]).
    pub text_row: Option<Row>,
    /// A label's text is not shaped yet: encoded again when the worker answers.
    pub waiting: bool,
    /// The shapes changed since the streams were encoded.
    pub dirty: bool,
    /// The shadows under the workspace's rows (render's DR-103): one `Shadow` prim per row, in
    /// stacking order as the proxy stream is. Empty while the user's radius is 0 or the path's
    /// gate is closed. Apart from the shapes above: `is_empty` does not look at it.
    pub shadows: Stream,
    /// The whole radius the shadow stream was encoded for; 0: none.
    pub shadow_radius: u32,
    /// How far a shadow reaches beyond its row's box, world units; 0 with no shadows. What the
    /// damage of a row is grown by ([`shadow_pad_px`]).
    pub shadow_extent: f32,
    /// The force of the drawn Area watched in edit mode on each body within its reach, from the
    /// newest snapshot (`stage::area_watch`): drawn as arrows with the lines. Empty while none is.
    pub forces: Vec<(Row, [f32; 2])>,
    /// Scratch of the per-frame pass, kept so it allocates nothing.
    pub segments: Vec<Segment>,
    pub points: Vec<LabelAt>,
    pub boxes: Vec<VolumeAt>,
}

impl Overlay {
    /// Whether nothing is kept: the per-frame pass is one branch.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.sets.is_empty()
            && self.forces.is_empty()
            && self.labels.is_empty()
            && self.volumes.is_empty()
            && self.under.range.is_empty()
            && self.over.range.is_empty()
    }

    /// Replaces `owner`'s shapes (at most [`MAX_SHAPES`]); an empty list removes its entry.
    pub fn set(&mut self, owner: ItemId, mut shapes: Vec<OverlayShape>) {
        shapes.truncate(MAX_SHAPES);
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

    /// Whether `owner` has shapes here.
    pub fn has(&self, owner: ItemId) -> bool {
        self.sets.iter().any(|(o, _)| *o == owner)
    }

    /// Whether the labels' rasters were asked for in the name of one of `rows`.
    pub fn waits_on(&self, rows: &[Row]) -> bool {
        self.text_row.is_some_and(|r| rows.contains(&r))
    }
}

/// The overlay's root slots, shared by every workspace: handed out from [`OVERLAY_ROOT_BASE`],
/// given back for reuse. A slot may be reused at once: a frame already recorded drew the old
/// prims with the table as it was copied for it.
#[derive(Debug, Default)]
pub struct RootPool {
    next: u32,
    free: Vec<u32>,
}

impl RootPool {
    /// A free root slot; `None` when all [`OVERLAY_ROOTS`] are in use.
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

    /// Gives a slot back; one that is not the pool's, or is free already, is ignored.
    pub fn give(&mut self, slot: u32) {
        let own = slot >= OVERLAY_ROOT_BASE && slot - OVERLAY_ROOT_BASE < self.next;
        if own && !self.free.contains(&slot) {
            self.free.push(slot);
        }
    }
}

/// The largest whole shadow radius (the edit panel's range, `stage::appearance`).
pub const SHADOW_RADIUS_MAX: u32 = 32;
/// The Stage's styles of the shadows: style `SHADOW_STYLE_BASE + r` for the whole radius `r`
/// (1 to [`SHADOW_RADIUS_MAX`]), past the default style and the arrows', before the outlines'.
pub const SHADOW_STYLE_BASE: u32 = 2;
/// A shadow's colour: black at about a third, premultiplied.
pub const SHADOW_COLOUR: u32 = 0x5900_0000;
/// The corner radius a shadow is drawn with, units: the Stage does not know an item's own.
pub const SHADOW_CORNER: f32 = 4.0;

const _: () = assert!(
    SHADOW_STYLE_BASE > 1
        && SHADOW_STYLE_BASE + SHADOW_RADIUS_MAX < super::streams::OUTLINE_STYLE.0,
    "the shadows' styles are the Stage's, between the arrows' and the outlines'"
);

/// The style of the shadow of whole radius `radius`: a third of the radius as the Gaussian's
/// sigma (so the shadow has faded out one radius from the box), a quarter of it as the offset
/// downwards, no spread.
pub fn shadow_style(radius: u32) -> Style {
    let r = radius.min(SHADOW_RADIUS_MAX) as f32;
    Style {
        radii: [SHADOW_CORNER; 4],
        border: [0.0, 0.25 * r, r / 3.0, 0.0],
        colour2: SHADOW_COLOUR,
        ..Default::default()
    }
}

/// The style id of the shadow of whole radius `radius` (1 to [`SHADOW_RADIUS_MAX`]).
pub fn shadow_style_id(radius: u32) -> StyleId {
    StyleId(SHADOW_STYLE_BASE + radius.clamp(1, SHADOW_RADIUS_MAX))
}

/// How far the shadow of whole radius `radius` reaches beyond its box, units: three sigmas and
/// the offset, as the shader grows the quad.
pub fn shadow_extent(radius: u32) -> f32 {
    let r = radius.min(SHADOW_RADIUS_MAX) as f32;
    if radius == 0 { 0.0 } else { 1.25 * r }
}

/// What a row's damage is grown by for its shadow, device px, at `ppu` px per unit: 0 with no
/// shadows.
#[inline]
pub fn shadow_pad_px(extent: f32, ppu: f64) -> i32 {
    if extent > 0.0 && ppu.is_finite() {
        (extent as f64 * ppu).ceil().clamp(0.0, 4096.0) as i32
    } else {
        0
    }
}

/// One `Shadow` prim per placement, in stacking order: stream index = stacking rank, as the proxy
/// stream. A shadow follows its row's root and is hidden with it; the shader draws only what lies
/// outside the box.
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

/// The world point `at` of placement `row` (item units from its top-left corner; `None`: the
/// centre of its box).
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

/// Pushes the four sides of the quadrilateral `c` (corners in turn).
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

/// The world geometry of the shapes as the placements are now: the lines into `segments`, the
/// labels into `labels` (both cleared first). `row_of` gives the row of an item of this workspace,
/// `None` for any other item, whose shapes are left out; `z_list` is the workspace's stacking
/// order (for [`OverlayShape::Outlines`]). O(shapes).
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
                OverlayShape::EdgeLabel { a, b, text, colour } => {
                    let (Some(ra), Some(rb)) = (row_of(*a), row_of(*b)) else {
                        continue;
                    };
                    let (pa, pb) = (point(pl, ra, None), point(pl, rb, None));
                    let at = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5];
                    if finite(at) && !text.is_empty() {
                        labels.push(LabelAt {
                            at,
                            text: text.clone(),
                            colour: *colour,
                            offset: None,
                            under: true,
                            row: ra,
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
                            text: text.clone(),
                            colour: *colour,
                            offset: Some(*offset),
                            under: false,
                            row,
                        });
                    }
                }
                OverlayShape::Volume { .. } => {}
            }
        }
    }
    labels.truncate(OVERLAY_ROOTS as usize / 2);
}

/// The volumes of the shapes (cleared first), for a workspace shown in 3D: each
/// [`OverlayShape::Volume`] whose item is a placement of the workspace, with a finite positive
/// depth and size. At most [`MAX_VOLUMES`].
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

/// The volumes' part of what the streams are encoded from (not where their placements are: a
/// volume that moves has its roots written again).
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

/// A root at world point `origin` with the given axes (each scaled as a placement's are) and
/// scale: the origin split into cell and offset on all three axes.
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

/// The three roots of a volume below the face whose root is `base` (a placement's, in a 3D
/// view), `height` the face's height and `depth` the box's, in item units:
///
/// 0. the bottom's plane: the face's own axes, `depth` below it along its normal;
/// 1. the plane of the box's face through the top edge of the item's face: x along the face, y
///    down into the depth;
/// 2. the same through the bottom edge of the item's face.
///
/// `None` when the root is not finite. A hidden placement hides its volume; the roots are not
/// marked for captures, glide or scaling (their lines are drawn where they are written).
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

/// A volume's lines on its three roots (`volume_roots`): the bottom's outline, then the two
/// upright edges of each of the two faces. Appended to `out`, at most up to
/// [`MAX_STREAM_PRIMS`] prims in it.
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

/// What the streams are encoded from, as one number: the lines' geometry, and each label's text,
/// colour, placing and layer (not its point: a label that moves has its root written again).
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
        )
            .hash(&mut h);
    }
    h.finish() | 1
}

/// The root of something the overlay places at world point `(x, y)`: unit axes and scale, its
/// origin split into cell and offset as a placement's is. Not marked for captures: a label shows
/// content.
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

/// The lines as `Line` prims of style 0 (one device px wide), a force arrow's of [`FORCE_STYLE`], on `root`, whose origin is `origin`:
/// appended to `out`, at most up to [`MAX_STREAM_PRIMS`] prims in it.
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

/// The lines' origin: their first point, on a whole unit, so the prims' coordinates stay small
/// and exact far from the world's origin.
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
