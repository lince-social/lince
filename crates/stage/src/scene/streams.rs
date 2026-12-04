//! Stage-encoded streams (design: `04c` C3 table).
//!
//! One arena range each per workspace, `ROOT_DIRECT` prims, re-encoded only when their inputs
//! change:
//!
//! | Stream | One prim per | Re-encoded when | Never re-encoded when |
//! | --- | --- | --- | --- |
//! | proxies | placement, in z order | z order, size, summary colour change | anything moves |
//! | edges | relation arrow or force arrow | the edge set changes, an end is resized, style changes | an end moves |
//! | marks | selection mark, handle, Area outline | selection or Area shape changes | the selection moves |
//!
//! Moving costs nothing here: a proxy reads its root, an `Edge` reads the two roots it names.

use super::types::{Kind, Prim, RootGpu, Style, StyleId, prim_flags};
use crate::shell::placements::{Placements, ROW_CAPACITY, Row};
use crate::shell::{EdgeRec, MarksSrc};

/// The Stage's style of the selection's outlines and the live rectangle (DR-56): a border of one
/// logical px of the output (the shader scales the ring form's widths by `px_per_logical`) in the
/// accent colour, nothing inside. The last of the Stage's style ids.
pub const OUTLINE_STYLE: StyleId = StyleId(crate::scene::STAGE_STYLE_SLOTS - 1);
const _: () = assert!(
    OUTLINE_STYLE.0 < crate::scene::STAGE_STYLE_SLOTS && OUTLINE_STYLE.0 > 1,
    "a style of the Stage's, past the proxies' and the arrows'"
);

/// The root slots of the live rectangles, one per workspace, past the placement rows and the
/// capture root (`stage::capture`'s `ROW_CAPACITY`).
pub const RECT_ROOT_BASE: u32 = ROW_CAPACITY + 1;

/// [`OUTLINE_STYLE`]'s record: written when the Stage is made, in the default colour.
pub fn outline_style() -> Style {
    outline_style_in(crate::shell::select::OUTLINE_COLOUR)
}

/// [`OUTLINE_STYLE`]'s record in `colour` (the theme's accent, `Stage::set_outline_colour`):
/// only the colour differs from the record it replaces.
pub fn outline_style_in(colour: u32) -> Style {
    Style {
        border: [1.0; 4],
        colour2: colour,
        ..Default::default()
    }
}

/// The marks stream (`05al` §2, DS-49): one outline per selected row, through the row's root so it
/// follows the row with nothing re-encoded, then the live rectangle's through `rect_root` (placed at
/// its corner by [`mark_root`]). Each is a `Rect` of its box's size in [`OUTLINE_STYLE`], drawn in
/// the ring form (`DrawCmd::rings`): one logical px inside the box, and nothing else. Hidden rows
/// keep their outline, which their root hides with them. Prim k is outline k; the rectangle is last.
pub fn encode_marks(pl: &Placements, src: &MarksSrc, rect_root: u32, out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(src.outlines.len() + 1);
    for &r in &src.outlines {
        let h = pl.half_ext.get(r as usize).copied().unwrap_or_default();
        out.push(Prim::rect(
            Kind::Rect,
            [0.0, 0.0, 2.0 * h[0], 2.0 * h[1]],
            0,
            prim_flags::ROOT_DIRECT,
            OUTLINE_STYLE,
            r,
            0,
        ));
    }
    if let Some([x0, y0, x1, y1]) = src.rect {
        out.push(Prim::rect(
            Kind::Rect,
            [0.0, 0.0, (x1 - x0).abs() as f32, (y1 - y0).abs() as f32],
            0,
            prim_flags::ROOT_DIRECT,
            OUTLINE_STYLE,
            rect_root,
            0,
        ));
    }
}

/// The root of a mark the Stage places at world point `(x, y)`: unit axes and scale, its origin
/// split into cell and offset as a placement's is, so it stays exact far from the origin. Allowed
/// in captures (it shows nothing of any content).
pub fn mark_root(x: f64, y: f64) -> RootGpu {
    let (cx, fx) = crate::geom::split_cell(x);
    let (cy, fy) = crate::geom::split_cell(y);
    RootGpu {
        cell: [cx, cy, 0],
        flags: super::types::root_flags::CAPTURE_OK,
        off: [fx, fy, 0.0],
        opacity: 1.0,
        m0: [1.0, 0.0, 0.0, 0.0],
        m1: [0.0, 1.0, 0.0, 1.0],
        m2: [0.0, 0.0, 1.0, 0.0],
    }
}

/// One flat quad per placement, in stacking order. Stream index = stacking rank.
pub fn encode_proxies(pl: &Placements, z_list: &[Row], style: StyleId, out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(z_list.len());
    for &r in z_list {
        let h = pl.half_ext[r as usize];
        out.push(Prim::rect(
            Kind::Rect,
            [0.0, 0.0, 2.0 * h[0], 2.0 * h[1]],
            pl.summary_colour[r as usize],
            prim_flags::ROOT_DIRECT,
            style,
            r,
            0,
        ));
    }
}

/// One `Edge` prim per relation: the half extents of both boxes and the two root slots. The
/// vertex stage computes both ends (C5).
pub fn encode_edges(pl: &Placements, edges: &[EdgeRec], out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(edges.len());
    for e in edges {
        let (ha, hb) = (pl.half_ext[e.a as usize], pl.half_ext[e.b as usize]);
        out.push(Prim::edge(
            [ha[0], ha[1]],
            [hb[0], hb[1]],
            e.colour,
            e.flags,
            e.style,
            e.a,
            e.b,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::types::Kind;
    use crate::shell::placements::{Authority, Pose};

    #[test]
    fn proxies_follow_the_stacking_order() {
        let mut pl = Placements::default();
        let a = pl
            .push(
                0,
                Pose::flat(0.0, 0.0),
                [10.0, 5.0, 0.0],
                0x11,
                Authority::Authored,
            )
            .unwrap();
        let b = pl
            .push(
                0,
                Pose::flat(9.0, 9.0),
                [20.0, 8.0, 0.0],
                0x22,
                Authority::Authored,
            )
            .unwrap();
        let mut out = Vec::new();
        encode_proxies(&pl, &[b, a], StyleId(3), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(
            (out[0].node, out[0].colour, out[0].a),
            (b, 0x22, [0.0, 0.0, 40.0, 16.0])
        );
        assert_eq!((out[1].node, out[1].colour), (a, 0x11));
        assert_eq!(
            out[0].flags() & prim_flags::ROOT_DIRECT,
            prim_flags::ROOT_DIRECT
        );
        assert_eq!(out[0].kind_bits(), Kind::Rect as u32);
        assert_eq!(out[0].style_id(), StyleId(3));
    }

    #[test]
    fn marks_outline_each_selected_row_through_its_root_and_the_rectangle_last() {
        let mut pl = Placements::default();
        let a = pl
            .push(
                0,
                Pose::flat(0.0, 0.0),
                [10.0, 5.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        let b = pl
            .push(
                0,
                Pose::flat(90.0, 9.0),
                [20.0, 8.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        let src = MarksSrc {
            outlines: vec![b, a],
            rect: Some([50.0, 40.0, -10.0, 10.0]),
        };
        let mut out = Vec::new();
        encode_marks(&pl, &src, RECT_ROOT_BASE + 3, &mut out);
        assert_eq!(out.len(), 3);
        assert_eq!(
            (out[0].node, out[0].a),
            (b, [0.0, 0.0, 40.0, 16.0]),
            "outline k is row k's box, from its origin"
        );
        assert_eq!((out[1].node, out[1].a), (a, [0.0, 0.0, 20.0, 10.0]));
        assert_eq!(
            (out[2].node, out[2].a),
            (RECT_ROOT_BASE + 3, [0.0, 0.0, 60.0, 30.0]),
            "the rectangle from its corner, whichever way it was drawn"
        );
        for p in &out {
            assert_eq!(
                (p.kind_bits(), p.style_id(), p.colour),
                (Kind::Rect as u32, OUTLINE_STYLE, 0),
                "a border alone"
            );
            assert_ne!(p.flags() & prim_flags::ROOT_DIRECT, 0);
        }
        let before = out.clone();
        pl.resolved[a as usize].pos = [500.0, -70.0, 0.0];
        encode_marks(&pl, &src, RECT_ROOT_BASE + 3, &mut out);
        assert_eq!(out, before);
        encode_marks(&pl, &MarksSrc::default(), RECT_ROOT_BASE, &mut out);
        assert!(
            out.is_empty(),
            "nothing selected, no rectangle: an empty stream"
        );
        let st = outline_style();
        assert_eq!(
            (st.border, st.colour2),
            ([1.0; 4], crate::shell::select::OUTLINE_COLOUR)
        );
    }

    #[test]
    fn a_marks_root_is_exact_far_from_the_origin() {
        let r = mark_root(1.0e9 + 0.25, -3.5);
        assert_eq!(
            r.cell[0] as f64 * crate::geom::CELL + r.off[0] as f64,
            1.0e9 + 0.25
        );
        assert_eq!(r.cell[1] as f64 * crate::geom::CELL + r.off[1] as f64, -3.5);
        assert_eq!(
            (r.m0, r.m1, r.opacity),
            ([1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 1.0], 1.0)
        );
    }

    #[test]
    fn edges_name_two_roots_and_carry_no_position() {
        let mut pl = Placements::default();
        let a = pl
            .push(
                0,
                Pose::flat(0.0, 0.0),
                [10.0, 5.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        let b = pl
            .push(
                0,
                Pose::flat(500.0, 100.0),
                [20.0, 8.0, 0.0],
                0,
                Authority::Authored,
            )
            .unwrap();
        let edges = [EdgeRec {
            a,
            b,
            style: StyleId(2),
            colour: 0xFF00_FF00,
            flags: prim_flags::ARROW_B,
        }];
        let mut out = Vec::new();
        encode_edges(&pl, &edges, &mut out);
        let before = out.clone();
        pl.resolved[b as usize].pos = [-900.0, 77.0, 0.0];
        pl.refresh_bounds(b);
        encode_edges(&pl, &edges, &mut out);
        assert_eq!(out, before);
        assert_eq!((out[0].node, out[0].clip), (a, b));
        assert_eq!(out[0].a, [10.0, 5.0, 20.0, 8.0]);
        assert_eq!(out[0].kind_bits(), Kind::Edge as u32);
        assert_ne!(out[0].flags() & prim_flags::ARROW_B, 0);
    }
}
