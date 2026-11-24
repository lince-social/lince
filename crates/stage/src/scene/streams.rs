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

use super::types::{Kind, Prim, StyleId, prim_flags};
use crate::shell::EdgeRec;
use crate::shell::placements::{Placements, Row};

/// One flat quad per placement, in stacking order. Stream index = stacking rank.
pub fn encode_proxies(pl: &Placements, z_list: &[Row], style: StyleId, out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(z_list.len());
    for &r in z_list {
        let h = pl.half_ext[r as usize];
        out.push(Prim::rect(Kind::Rect, [0.0, 0.0, 2.0 * h[0], 2.0 * h[1]], pl.summary_colour[r as usize], prim_flags::ROOT_DIRECT, style, r, 0));
    }
}

/// One `Edge` prim per relation: the half extents of both boxes and the two root slots. The
/// vertex stage computes both ends (C5).
pub fn encode_edges(pl: &Placements, edges: &[EdgeRec], out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(edges.len());
    for e in edges {
        let (ha, hb) = (pl.half_ext[e.a as usize], pl.half_ext[e.b as usize]);
        out.push(Prim::edge([ha[0], ha[1]], [hb[0], hb[1]], e.colour, e.flags, e.style, e.a, e.b));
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
        let a = pl.push(0, Pose::flat(0.0, 0.0), [10.0, 5.0, 0.0], 0x11, Authority::Authored).unwrap();
        let b = pl.push(0, Pose::flat(9.0, 9.0), [20.0, 8.0, 0.0], 0x22, Authority::Authored).unwrap();
        let mut out = Vec::new();
        encode_proxies(&pl, &[b, a], StyleId(3), &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].node, out[0].colour, out[0].a), (b, 0x22, [0.0, 0.0, 40.0, 16.0]));
        assert_eq!((out[1].node, out[1].colour), (a, 0x11));
        assert_eq!(out[0].flags() & prim_flags::ROOT_DIRECT, prim_flags::ROOT_DIRECT);
        assert_eq!(out[0].kind_bits(), Kind::Rect as u32);
        assert_eq!(out[0].style_id(), StyleId(3));
    }

    #[test]
    fn edges_name_two_roots_and_carry_no_position() {
        let mut pl = Placements::default();
        let a = pl.push(0, Pose::flat(0.0, 0.0), [10.0, 5.0, 0.0], 0, Authority::Authored).unwrap();
        let b = pl.push(0, Pose::flat(500.0, 100.0), [20.0, 8.0, 0.0], 0, Authority::Authored).unwrap();
        let edges = [EdgeRec { a, b, style: StyleId(2), colour: 0xFF00_FF00, flags: prim_flags::ARROW_B }];
        let mut out = Vec::new();
        encode_edges(&pl, &edges, &mut out);
        let before = out.clone();
        // Moving an end changes nothing in the stream.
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
