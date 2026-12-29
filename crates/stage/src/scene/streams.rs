use super::types::{Kind, Prim, RootGpu, Style, StyleId, prim_flags};
use crate::shell::placements::{Placements, ROW_CAPACITY, Row};
use crate::shell::{EdgeRec, MarksSrc};

pub const OUTLINE_STYLE: StyleId = StyleId(crate::scene::STAGE_STYLE_SLOTS - 1);
const _: () = assert!(
    OUTLINE_STYLE.0 < crate::scene::STAGE_STYLE_SLOTS && OUTLINE_STYLE.0 > 1,
    "a style of the Stage's, past the proxies' and the arrows'"
);

pub const ORBIT_STYLE: StyleId = StyleId(OUTLINE_STYLE.0 - 2);
pub const RECT_ROOT_BASE: u32 = ROW_CAPACITY + 1;

pub fn outline_style() -> Style {
    outline_style_in(crate::shell::select::OUTLINE_COLOUR)
}

pub fn outline_style_in(colour: u32) -> Style {
    Style {
        border: [1.0; 4],
        colour2: colour,
        ..Default::default()
    }
}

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
            if pl.flags[r as usize] & crate::shell::placements::pl_flags::ORBIT != 0 {
                ORBIT_STYLE
            } else {
                style
            },
            r,
            0,
        ));
    }
}

pub fn encode_edges(pl: &Placements, edges: &[EdgeRec], out: &mut Vec<Prim>) {
    out.clear();
    out.reserve(edges.len());
    let mut seen = std::collections::HashMap::<(Row, Row), (Row, usize)>::new();
    for e in edges {
        if pl.flags[e.a as usize] & crate::shell::placements::pl_flags::ORBIT != 0 {
            let key = (e.a.min(e.b), e.a.max(e.b));
            if let Some(&(first, at)) = seen.get(&key) {
                if first != e.a {
                    out[at].style |= Prim::pack_style(Kind::Edge, prim_flags::ARROW_A, 0);
                }
                continue;
            }
            seen.insert(key, (e.a, out.len()));
        }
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

        let pair = [
            edges[0],
            EdgeRec {
                a: b,
                b: a,
                ..edges[0]
            },
        ];
        encode_edges(&pl, &pair, &mut out);
        assert_eq!(out.len(), 2);
        pl.flags[a as usize] |= crate::shell::placements::pl_flags::ORBIT;
        pl.flags[b as usize] |= crate::shell::placements::pl_flags::ORBIT;
        encode_edges(&pl, &pair, &mut out);
        assert_eq!(out.len(), 1);
        let both = prim_flags::ARROW_A | prim_flags::ARROW_B;
        assert_eq!(out[0].flags() & both, both);
    }
}
