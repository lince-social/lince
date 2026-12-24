//! The Fiote bubble's tail. The old one was a 14 px "Panel background" square turned 45°, 9 px
//! out of the bubble's left side and 20 px above its bottom: outside the bubble, a point 11 px
//! long and 20 px high. Content turns no box, so the point is a glyph (white with alpha, made
//! once, tinted "Panel background" like an icon) in the 12 px between the portrait and the bubble.
use lince_content::{
    image::ImageKey,
    rows::{NodeIdx, NodeKind},
    style::{Align, LayoutStyle, Visual},
    world::World,
};
use lince_controls::look;
use std::{rc::Rc, sync::Arc};

/// The point's size, and its place: 1 px after the portrait, its bottom 18 px above the
/// bubble's (the turned square's corner, 20 px above the bubble's inside, less its half diagonal).
const SIZE: [f32; 2] = [11., 20.];
const LEFT: f32 = 1.;
const BOTTOM: f32 = 18.;
/// Raster scale: the point is drawn 8 times its size, then fitted, for smooth edges.
const SCALE: u32 = 8;

struct Key(ImageKey);

pub(super) fn draw(w: &mut World, row: NodeIdx) {
    let key = match w.ext::<Key>() {
        Some(k) => k.0,
        None => {
            let k = w.image_from_bytes(png());
            w.set_ext(Rc::new(Key(k)));
            k
        }
    };
    let holder = w.node(
        row,
        NodeKind::Box,
        LayoutStyle {
            padding: [LEFT, 0., 0., BOTTOM],
            ..LayoutStyle::column().align(Align::Start, Align::End)
        },
        Visual::NONE,
    );
    w.glyph_image(
        holder,
        LayoutStyle::default().fixed(SIZE[0], SIZE[1]),
        key,
        look::SURFACE,
    );
}

/// The bubble's line where the point joins it, covered as the old turned square covered it: a
/// "Panel background" strip as high as the point's base, over the bubble's left line. It is the
/// first child of `bubble` (a row on its bottom, its left padding less by the line's width: see
/// [`BUBBLE_PAD`]), so it is drawn after the bubble's line and the bubble's contents follow it
/// where they always began.
pub(super) fn cover(w: &mut World, bubble: NodeIdx) {
    let holder = w.node(
        bubble,
        NodeKind::Box,
        LayoutStyle {
            padding: [0., 0., 0., BOTTOM - LINE],
            ..LayoutStyle::column()
        },
        Visual::NONE,
    );
    w.node(
        holder,
        NodeKind::Box,
        LayoutStyle {
            padding: [LINE, 0., 0., 0.],
            ..LayoutStyle::default().h(lince_content::style::Sizing::Fixed(SIZE[1]))
        },
        Visual {
            fill: look::SURFACE,
            ..Visual::NONE
        },
    );
}

/// The bubble's line (the old 1 px accent border).
pub(super) const LINE: f32 = 1.;
/// The bubble's padding as a row holding [`cover`] and its contents: its left side starts on its
/// line, where the strip goes.
pub(super) const BUBBLE_PAD: [f32; 4] = [-LINE, 0., 0., 0.];

/// A point toward the left: full height at the right edge, its tip at the middle of the left.
fn png() -> Arc<[u8]> {
    let (wd, ht) = ((SIZE[0] as u32) * SCALE, (SIZE[1] as u32) * SCALE);
    let mut raw = Vec::with_capacity(((wd * 4 + 1) * ht) as usize);
    for y in 0..ht {
        raw.push(0);
        let dy = ((y as f32 + 0.5) - ht as f32 * 0.5).abs() / (ht as f32 * 0.5);
        for x in 0..wd {
            let fx = (x as f32 + 0.5) / wd as f32;
            let a = ((fx - dy) * wd as f32).clamp(0., 1.);
            raw.extend_from_slice(&[255, 255, 255, (a * 255.).round() as u8]);
        }
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&wd.to_be_bytes());
    ihdr.extend_from_slice(&ht.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    chunk(&mut out, b"IEND", &[]);
    out.into()
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Zlib with stored (uncompressed) blocks: the picture is a few kilobytes, made once.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(65535).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::rows::{NIL, NodeIdx};
    use lince_content::vocab::Lod;
    use lince_content::world::World;
    use std::{cell::Cell, rc::Rc, sync::Arc};

    const LATO: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../institute/assets/fonts/Lato/Lato-Regular.ttf"
    ));

    /// The point ends where the bubble begins; the strip, the bubble's first child, lies on the
    /// bubble's left line as high as the point's base and as far above the bottom; the contents
    /// begin inside the line, as before.
    #[test]
    fn the_point_covers_the_bubbles_line_where_it_joins() {
        let mut db = lince_content::text::FontDb::default();
        db.push(
            lince_content::text::face_from_bytes(Arc::new(LATO.to_vec()), 0).expect("Lato loads"),
        );
        let (c, block) = headless_content(Arc::new(db)).expect("headless content");
        let mut d = StageDouble::new(c, block, [1280.0, 800.0]);
        let panel = Rc::new(Cell::new(NIL));
        let p = panel.clone();
        d.w().add_item(
            1,
            "Fiote",
            Rc::new(move |w: &mut World, _, root| {
                let inside = super::super::balloon(w, root);
                w.label(
                    inside,
                    lince_content::style::LayoutStyle::default(),
                    lince_controls::look::text(lince_controls::look::BODY, lince_controls::look::INK),
                    "Hello",
                );
                p.set(inside);
            }),
        );
        d.place(1, [0.0, 0.0], [600.0, 400.0], Lod::Live);
        d.pump();
        let w = &d.c.w;
        let boxed = |n: NodeIdx| w.rows.lbox[n as usize];
        let panel = panel.get();
        let bubble = w.rows.parent[panel as usize];
        let row = w.rows.parent[bubble as usize];
        let point = w.rows.children(row).next().expect("the point's holder");
        assert_eq!(
            boxed(point).x + boxed(point).w,
            boxed(bubble).x,
            "the point ends where the bubble begins"
        );
        let holder = w.rows.children(bubble).next().expect("the strip's holder");
        let strip = w.rows.children(holder).next().expect("the strip");
        assert_eq!(
            boxed(holder).x + boxed(strip).x,
            0.0,
            "on the bubble's line"
        );
        assert_eq!(
            (boxed(strip).w, boxed(strip).h),
            (super::LINE, super::SIZE[1])
        );
        assert_eq!(
            boxed(bubble).h - (boxed(holder).y + boxed(strip).y + boxed(strip).h),
            super::BOTTOM,
            "as far above the bottom as the point"
        );
        let point_glyph = w.rows.children(point).next().expect("the point");
        assert_eq!(
            boxed(row).h - (boxed(point).y + boxed(point_glyph).y + boxed(point_glyph).h),
            super::BOTTOM
        );
        assert_eq!(
            (boxed(panel).x, boxed(panel).w),
            (super::LINE, boxed(bubble).w - 2. * super::LINE),
            "the contents inside the line"
        );
    }

    #[test]
    fn the_tail_is_a_png_the_decoder_reads() {
        let bytes = super::png();
        let decoded = lince_content::image::decode(&bytes, [88, 160]);
        assert!(decoded.is_ok());
    }
}
