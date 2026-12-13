//! Placements: struct of arrays, Stage-owned, one table per canvas (design: `02a` §2.1, `04c` C3).
//!
//! A placement's root slot is its row (C2.4). The hot columns are read every frame for visible
//! rows; the four bounds columns are what the visibility scan reads.
//!
//! Invariant W3: `resolved` is the only pose the scene, hit testing and visibility use.

use crate::geom::{DRect, split_cell};
use crate::scene::types::{RootGpu, root_flags};
use std::sync::Arc;

/// Row of the placement table; also the placement's `RootGpu` slot. Resolved pose: position of
/// the box centre in world units, orientation, uniform scale. Both cross to Dynamics.
pub use lince_wire::dynamics::{Pose, Row};

/// Rows per canvas today.
pub const ROW_CAPACITY: u32 = 16_384;

/// The row of an item that has no placement yet: an id granted to Content for an element it will
/// declare (`UiEvent::ItemBlock`).
pub const NO_ROW: Row = Row::MAX;

/// Who decides a placement's pose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authority {
    Authored,
    Tile,
    Physics,
    Held,
    Spring,
}

/// What a placement shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentRef {
    None,
    /// A native item, by its slot in the scene's item table.
    Native(u32),
    /// A program window, by its id (`Stage::map_window`).
    Window(u32),
}

pub mod pl_flags {
    pub const LIVE_SLOT: u32 = 1;
    /// Minimised, or a non-active member of a compact group.
    pub const HIDDEN: u32 = 2;
    pub const PINNED: u32 = 4;
    pub const MUST_BE_LIVE: u32 = 8;
    pub const CAPTURE_OK: u32 = 16;
    /// Removed by the user (`ShellRequest::Remove`, DS-36): hidden for good, never hit; nothing the
    /// Stage does shows it again (declaring its id again makes a new element).
    pub const REMOVED: u32 = 32;
    /// Pinned to a program window, or a window with an element pinned to it
    /// (`ShellRequest::PinToWindow`, DS-74): a change to the row's box or visibility has the
    /// elements pinned to windows placed again before the next screen layer is composed.
    pub const ANCHORED: u32 = 64;
    /// A runtime visual attached to another placement. Selection, input and
    /// workspace listings belong to the owner.
    pub const PRESENTATION: u32 = 128;
}

/// The placement table.
#[derive(Debug, Default)]
pub struct Placements {
    pub flags: Vec<u32>,
    pub workspace: Vec<u8>,
    pub resolved: Vec<Pose>,
    /// Half width, half height, half slab depth, in units.
    pub half_ext: Vec<[f32; 3]>,
    pub content: Vec<ContentRef>,
    /// Dense rank inside the workspace's stacking order.
    pub z_rank: Vec<u32>,
    pub bx0: Vec<f64>,
    pub by0: Vec<f64>,
    pub bx1: Vec<f64>,
    pub by1: Vec<f64>,
    /// Bounding radius for spatial views.
    pub sphere_r: Vec<f32>,
    pub authority: Vec<Authority>,
    /// Summary colour: what a proxy quad shows (premultiplied literal).
    pub summary_colour: Vec<u32>,
    /// `ClipGpu` slot of the placement-level clip, 0 = none.
    pub clip: Vec<u32>,
    /// Root flags the Stage currently holds for the row (GLIDE, SCALING, ...), beyond those
    /// derived from the pose.
    pub motion_flags: Vec<u32>,
    /// When the pose last changed, for the 150 ms GLIDE rule (C6.4).
    pub last_move_ns: Vec<u64>,
    pub opacity: Vec<f32>,
    /// The row's stored title (`05f` §11), for the summary a view draws without Content while
    /// Content has built none (render's proxy stream, DS-59): a card's from its Spawn row and
    /// `ShellRequest::SetSummary`. A change dirties its workspace's proxy stream.
    pub summary_title: Vec<Option<Arc<str>>>,
    /// Rows given back (DS-60): `push` takes the newest before the table grows.
    free: Vec<Row>,
}

impl Placements {
    pub fn len(&self) -> u32 {
        self.flags.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.flags.is_empty()
    }

    /// Appends a row. The caller adds it to its workspace's stacking order.
    pub fn push(
        &mut self,
        workspace: u8,
        pose: Pose,
        half_ext: [f32; 3],
        colour: u32,
        authority: Authority,
    ) -> Option<Row> {
        if let Some(row) = self.free.pop() {
            let i = row as usize;
            self.flags[i] = pl_flags::LIVE_SLOT;
            self.workspace[i] = workspace;
            self.resolved[i] = pose;
            self.half_ext[i] = half_ext;
            self.content[i] = ContentRef::None;
            self.z_rank[i] = 0;
            self.sphere_r[i] = 0.0;
            self.authority[i] = authority;
            self.summary_colour[i] = colour;
            self.clip[i] = 0;
            self.motion_flags[i] = 0;
            self.last_move_ns[i] = 0;
            self.opacity[i] = 1.0;
            self.summary_title[i] = None;
            self.refresh_bounds(row);
            return Some(row);
        }
        if self.len() >= ROW_CAPACITY {
            return None;
        }
        let row = self.len();
        self.flags.push(pl_flags::LIVE_SLOT);
        self.workspace.push(workspace);
        self.resolved.push(pose);
        self.half_ext.push(half_ext);
        self.content.push(ContentRef::None);
        self.z_rank.push(0);
        self.bx0.push(0.0);
        self.by0.push(0.0);
        self.bx1.push(0.0);
        self.by1.push(0.0);
        self.sphere_r.push(0.0);
        self.authority.push(authority);
        self.summary_colour.push(colour);
        self.clip.push(0);
        self.motion_flags.push(0);
        self.last_move_ns.push(0);
        self.opacity.push(1.0);
        self.summary_title.push(None);
        self.refresh_bounds(row);
        Some(row)
    }

    /// Gives row `row` back (DS-60): it shows nothing, hidden and removed, until `push` makes it
    /// new. The caller has taken it out of its workspace.
    pub(crate) fn give_back(&mut self, row: Row) {
        let i = row as usize;
        if i >= self.flags.len() || self.free.contains(&row) {
            return;
        }
        self.flags[i] = pl_flags::HIDDEN | pl_flags::REMOVED;
        self.content[i] = ContentRef::None;
        self.summary_title[i] = None;
        self.motion_flags[i] = 0;
        self.free.push(row);
    }

    /// Rows given back and not yet used again.
    pub fn free_rows(&self) -> usize {
        self.free.len()
    }

    #[inline]
    pub fn hidden(&self, row: Row) -> bool {
        self.flags[row as usize] & pl_flags::HIDDEN != 0
    }

    /// Recomputes the four bounds columns and the bounding radius of a row from its pose.
    #[inline]
    pub fn refresh_bounds(&mut self, row: Row) {
        let i = row as usize;
        let p = self.resolved[i];
        let h = self.half_ext[i];
        let b = bounds_of(&p, h);
        self.bx0[i] = b.x0;
        self.bx1[i] = b.x1;
        self.by0[i] = b.y0;
        self.by1[i] = b.y1;
        self.sphere_r[i] = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt() * p.scale;
    }

    pub fn bounds(&self, row: Row) -> DRect {
        let i = row as usize;
        DRect {
            x0: self.bx0[i],
            y0: self.by0[i],
            x1: self.bx1[i],
            y1: self.by1[i],
        }
    }

    #[inline]
    fn base_root_flags(&self, i: usize) -> u32 {
        let mut flags = self.motion_flags[i];
        if self.flags[i] & pl_flags::HIDDEN != 0 {
            flags |= root_flags::HIDDEN;
        }
        if self.flags[i] & pl_flags::CAPTURE_OK != 0 {
            flags |= root_flags::CAPTURE_OK;
        }
        flags
    }

    /// Resolve a sampled pose and form its root together, after updating motion flags.
    /// For a flat translation the fresh bounds give the exact origin. Never accumulate
    /// deltas into old bounds or reuse a previous root's axes, clip or visibility.
    #[inline(always)]
    pub(crate) fn resolve_motion(&mut self, row: Row, pose: Pose) -> RootGpu {
        let mut root = RootGpu::default();
        self.resolve_motion_into(row, pose, None, &mut root);
        root
    }

    /// Fill the table slot directly. The previous cell is only a split hint.
    #[inline(always)]
    pub(crate) fn resolve_motion_into(
        &mut self,
        row: Row,
        pose: Pose,
        hint: Option<[i32; 3]>,
        root: &mut RootGpu,
    ) {
        let i = row as usize;
        self.resolved[i] = pose;
        let h = self.half_ext[i];
        // With other scales the bounds round h * scale in f32 and the root uses f64.
        if pose.scale != 1.0
            || pose.pos[2] != 0.0
            || pose.is_rotated()
            || !h[0].is_finite()
            || !h[1].is_finite()
        {
            self.resolve_transformed_root(row, root);
            return;
        }
        let (hx, hy) = (f64::from(h[0]), f64::from(h[1]));
        let x = pose.pos[0] - hx;
        let y = pose.pos[1] - hy;
        self.bx0[i] = x;
        self.by0[i] = y;
        self.bx1[i] = pose.pos[0] + hx;
        self.by1[i] = pose.pos[1] + hy;
        self.sphere_r[i] = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
        let (cx, fx) = motion_cell(x, hint.map(|c| c[0]));
        let (cy, fy) = motion_cell(y, hint.map(|c| c[1]));
        *root = RootGpu {
            cell: [cx, cy, 0],
            flags: self.base_root_flags(i),
            off: [fx, fy, 0.0],
            opacity: self.opacity[i],
            m0: [1.0, 0.0, 0.0, f32::from_bits(self.clip[i])],
            m1: [0.0, 1.0, 0.0, 1.0],
            m2: [0.0, 0.0, 1.0, 0.0],
        };
    }

    // Keep quaternion and general scale work out of the flat pose loop.
    #[inline(never)]
    fn resolve_transformed_root(&mut self, row: Row, root: &mut RootGpu) {
        self.refresh_bounds(row);
        *root = self.root(row);
    }

    /// The root record of a row: where its box's top-left corner is and how item-local units
    /// map to the world. Everything that can change without content changing lives here (G4).
    #[inline]
    pub fn root(&self, row: Row) -> RootGpu {
        let i = row as usize;
        let p = &self.resolved[i];
        let h = self.half_ext[i];
        let s = p.scale;
        let mut flags = self.base_root_flags(i);
        if s != 1.0 {
            flags |= root_flags::SCALED;
        }
        let (m0, m1, m2) = if p.is_rotated() {
            flags |= root_flags::ROTATED;
            quat_columns(p.rot)
        } else {
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
        };
        let ox = p.pos[0] - (m0[0] * h[0] + m1[0] * h[1]) as f64 * s as f64;
        let oy = p.pos[1] - (m0[1] * h[0] + m1[1] * h[1]) as f64 * s as f64;
        let oz = p.pos[2] - (m0[2] * h[0] + m1[2] * h[1]) as f64 * s as f64;
        let (cx, fx) = split_cell(ox);
        let (cy, fy) = split_cell(oy);
        let (cz, fz) = split_cell(oz);
        RootGpu {
            cell: [cx, cy, cz],
            flags,
            off: [fx, fy, fz],
            opacity: self.opacity[i],
            m0: [
                m0[0] * s,
                m0[1] * s,
                m0[2] * s,
                f32::from_bits(self.clip[i]),
            ],
            m1: [m1[0] * s, m1[1] * s, m1[2] * s, s],
            m2: [m2[0] * s, m2[1] * s, m2[2] * s, 0.0],
        }
    }
}

/// For small steps the old integer cell often still contains the new origin.
/// Its base is exactly representable. Use the very same f64 subtraction as
/// split_cell, never adding a delta to a rounded GPU offset. Even a stale
/// hint is safe: a point outside the cell cannot round into its open interior.
/// Defer endpoints (including signed zeros) to the ordinary splitter.
#[inline(always)]
fn motion_cell(p: f64, hint: Option<i32>) -> (i32, f32) {
    use crate::geom::CELL;
    if let Some(cell) = hint {
        let offset = p - f64::from(cell) * CELL;
        if offset > 0.0 && offset < CELL {
            return (cell, offset as f32);
        }
    }
    translation_cell(p)
}

/// A bounded coordinate can use integer truncation and one correction instead
/// of a floor call. Compute the residual in f64, including at negative cell edges.
/// The general split also handles zero (including -0), infinities and large jumps.
#[inline(always)]
fn translation_cell(p: f64) -> (i32, f32) {
    use crate::geom::CELL;
    let q = p / CELL;
    if q.abs() < 2_147_483_648.0 && p != 0.0 {
        let truncated = q as i32;
        let cell = truncated - i32::from(q < f64::from(truncated));
        return (cell, (p - f64::from(cell) * CELL) as f32);
    }
    split_cell(p)
}

/// The flat world bounds of a box of half extents `h` at pose `p` (the axis-aligned box of the
/// face when it is rotated).
#[inline]
pub fn bounds_of(p: &Pose, h: [f32; 3]) -> DRect {
    let (hx, hy) = if p.is_rotated() {
        let (m0, m1, _) = quat_columns(p.rot);
        let ex = (m0[0] * h[0]).abs() + (m1[0] * h[1]).abs();
        let ey = (m0[1] * h[0]).abs() + (m1[1] * h[1]).abs();
        ((ex * p.scale) as f64, (ey * p.scale) as f64)
    } else {
        ((h[0] * p.scale) as f64, (h[1] * p.scale) as f64)
    };
    DRect {
        x0: p.pos[0] - hx,
        y0: p.pos[1] - hy,
        x1: p.pos[0] + hx,
        y1: p.pos[1] + hy,
    }
}

/// How item-local units map to the flat world for a box of half extents `h` at pose `p`: the
/// box's top-left corner and the two scaled axes (the 2-D part of [`Placements::root`]).
#[inline]
pub fn frame_of(p: &Pose, h: [f32; 3]) -> ([f64; 2], [f32; 2], [f32; 2]) {
    let s = p.scale;
    let (m0, m1, _) = if p.is_rotated() {
        quat_columns(p.rot)
    } else {
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
    };
    let ox = p.pos[0] - (m0[0] * h[0] + m1[0] * h[1]) as f64 * s as f64;
    let oy = p.pos[1] - (m0[1] * h[0] + m1[1] * h[1]) as f64 * s as f64;
    ([ox, oy], [m0[0] * s, m0[1] * s], [m1[0] * s, m1[1] * s])
}

/// Columns of the rotation matrix of a unit quaternion (x, y, z, w).
fn quat_columns(q: [f32; 4]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    let [x, y, z, w] = q;
    (
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + z * w),
            2.0 * (x * z - y * w),
        ],
        [
            2.0 * (x * y - z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + x * w),
        ],
        [
            2.0 * (x * z + y * w),
            2.0 * (y * z - x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::CELL;

    #[test]
    fn a_row_given_back_is_taken_again_made_new() {
        let mut pl = Placements::default();
        let a = pl
            .push(
                0,
                Pose::flat(1.0, 2.0),
                [5.0, 5.0, 0.0],
                7,
                Authority::Physics,
            )
            .expect("a");
        let b = pl
            .push(
                0,
                Pose::flat(3.0, 4.0),
                [5.0, 5.0, 0.0],
                7,
                Authority::Authored,
            )
            .expect("b");
        pl.summary_title[a as usize] = Some("A".into());
        pl.flags[a as usize] |= pl_flags::MUST_BE_LIVE;
        pl.give_back(a);
        pl.give_back(a);
        assert_eq!(pl.free_rows(), 1, "given back once");
        assert!(pl.hidden(a) && pl.flags[a as usize] & pl_flags::REMOVED != 0);
        let c = pl
            .push(
                2,
                Pose::flat(9.0, 9.0),
                [1.0, 2.0, 0.0],
                3,
                Authority::Authored,
            )
            .expect("c");
        assert_eq!(c, a, "the row given back is taken first");
        assert_eq!((pl.len(), pl.free_rows()), (2, 0), "the table did not grow");
        assert_eq!(
            (
                pl.flags[c as usize],
                pl.workspace[c as usize],
                pl.summary_title[c as usize].clone()
            ),
            (pl_flags::LIVE_SLOT, 2, None)
        );
        assert_eq!(
            (
                pl.authority[c as usize],
                pl.summary_colour[c as usize],
                pl.content[c as usize]
            ),
            (Authority::Authored, 3, ContentRef::None)
        );
        assert_eq!(
            pl.bounds(c),
            DRect {
                x0: 8.0,
                y0: 7.0,
                x1: 10.0,
                y1: 11.0
            }
        );
        assert_ne!(b, c);
    }

    #[test]
    fn translation_cells_match_floor_to_the_bit_at_edges_and_outside_the_fast_range() {
        for cell in [
            i32::MIN,
            i32::MIN + 1,
            -99,
            -1,
            0,
            1,
            73,
            i32::MAX - 1,
            i32::MAX,
        ] {
            let edge = f64::from(cell) * CELL;
            for p in [
                edge.next_down(),
                edge,
                edge.next_up(),
                edge + 0.25,
                edge + CELL,
                edge * 2.0,
                -0.0,
                f64::MIN_POSITIVE,
                -f64::MIN_POSITIVE,
            ] {
                let actual = translation_cell(p);
                let expected = split_cell(p);
                assert_eq!(
                    (actual.0, actual.1.to_bits()),
                    (expected.0, expected.1.to_bits()),
                    "{p:?}"
                );
            }
        }
    }

    #[test]
    fn motion_cell_hints_accept_only_exact_splits_including_after_jumps() {
        for hint in [i32::MIN, -123, -1, 0, 1, 123, i32::MAX] {
            let base = f64::from(hint) * CELL;
            let end = base + CELL;
            for p in [
                base.next_down(),
                base,
                base.next_up(),
                base + 0.125,
                end.next_down(),
                end,
                end.next_up(),
                base * -2.,
                -0.,
                0.,
                f64::from_bits(1),
                -f64::from_bits(1),
                0.25,
            ] {
                let (cell, off) = motion_cell(p, Some(hint));
                let expected = split_cell(p);
                assert_eq!(
                    (cell, off.to_bits()),
                    (expected.0, expected.1.to_bits()),
                    "{p:?}, hint {hint}"
                );
            }
        }
    }

    #[test]
    fn sampled_motion_matches_fresh_bounds_and_root_across_transitions() {
        let mut pl = Placements::default();
        let mut slot = RootGpu::default();
        let row = pl
            .push(0, Pose::flat(0., 0.), [3.1, 5.2, 1.], 0, Authority::Physics)
            .unwrap();
        for k in 0..512 {
            // Repeated sub-cell steps across negative and positive boundaries, then
            // a jump large enough to lose the fractional origin in a single float.
            let x = (k as f64 - 256.) * 0.31;
            let mut pose = Pose::flat(x, -x);
            match k {
                30 => pose.scale = 1.3,
                60 => pose.rot = [0., 0., 1., 0.],
                90 => pose.pos[2] = -63.25,
                120 => pl.half_ext[0] = [5.5, 6.25, 8.],
                150 => pl.motion_flags[0] = root_flags::GLIDE,
                180 => pl.flags[0] |= pl_flags::HIDDEN | pl_flags::CAPTURE_OK,
                210 => pl.clip[0] = 79,
                240 => pl.opacity[0] = 0.4,
                270 => pl.motion_flags[0] = 0,
                300 => pl.flags[0] = pl_flags::LIVE_SLOT,
                330 => pose.pos[0] += 34_359_738_368.,
                _ => {}
            }
            let root = pl.resolve_motion(row, pose);
            assert_eq!(pl.resolved[0], pose);
            assert_eq!(pl.bounds(row), bounds_of(&pose, pl.half_ext[0]));
            assert_eq!(
                bytemuck::bytes_of(&root),
                bytemuck::bytes_of(&pl.root(row)),
                "step {k}"
            );
            let radius = pl.sphere_r[0];
            pl.refresh_bounds(row);
            assert_eq!(radius, pl.sphere_r[0]);
            // Carry the entire previous slot across every transition, including
            // changes of clip, scale, rotation and depth followed by flat motion.
            pl.resolve_motion_into(row, pose, Some(slot.cell), &mut slot);
            assert_eq!(
                bytemuck::bytes_of(&slot),
                bytemuck::bytes_of(&root),
                "step {k}"
            );
        }
    }

    #[test]
    fn root_origin_is_the_top_left_corner() {
        let mut p = Placements::default();
        let row = p
            .push(
                0,
                Pose::flat(1000.0, -500.0),
                [140.0, 56.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        let r = p.root(row);
        let ox = r.cell[0] as f64 * CELL + r.off[0] as f64;
        let oy = r.cell[1] as f64 * CELL + r.off[1] as f64;
        assert!((ox - 860.0).abs() < 1e-4 && (oy + 556.0).abs() < 1e-4);
        assert_eq!(r.flags & (root_flags::SCALED | root_flags::ROTATED), 0);
        assert_eq!(r.m1[3], 1.0);
        assert_eq!(
            p.bounds(row),
            DRect {
                x0: 860.0,
                y0: -556.0,
                x1: 1140.0,
                y1: -444.0
            }
        );
    }

    #[test]
    fn scale_and_rotation_set_their_flags_and_bounds() {
        let mut p = Placements::default();
        let mut pose = Pose::flat(0.0, 0.0);
        pose.scale = 2.0;
        let h = std::f32::consts::FRAC_1_SQRT_2;
        pose.rot = [0.0, 0.0, h, h];
        let row = p
            .push(0, pose, [10.0, 20.0, 0.0], 0, Authority::Authored)
            .unwrap();
        let r = p.root(row);
        assert_ne!(r.flags & root_flags::SCALED, 0);
        assert_ne!(r.flags & root_flags::ROTATED, 0);
        let b = p.bounds(row);
        assert!((b.x1 - b.x0 - 80.0).abs() < 1e-3, "{b:?}");
        assert!((b.y1 - b.y0 - 40.0).abs() < 1e-3, "{b:?}");
    }

    #[test]
    fn far_from_the_origin_the_split_stays_exact() {
        let mut p = Placements::default();
        let row = p
            .push(
                0,
                Pose::flat(3.0e8 + 0.25, -7.0e7 - 0.5),
                [1.0, 1.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        let r = p.root(row);
        let ox = r.cell[0] as f64 * CELL + r.off[0] as f64;
        assert!((ox - (3.0e8 + 0.25 - 1.0)).abs() < 1e-4);
        assert!((0.0..64.0).contains(&r.off[0]) && (0.0..64.0).contains(&r.off[1]));
    }
}
