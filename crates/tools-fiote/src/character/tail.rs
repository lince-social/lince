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
    let holder = w.node(row, NodeKind::Box, LayoutStyle { padding: [LEFT, 0., 0., BOTTOM], ..LayoutStyle::column().align(Align::Start, Align::End) }, Visual::NONE);
    w.glyph_image(holder, LayoutStyle::default().fixed(SIZE[0], SIZE[1]), key, look::SURFACE);
}

/// A point toward the left: full height at the right edge, its tip at the middle of the left.
fn png() -> Arc<[u8]> {
    let (wd, ht) = ((SIZE[0] as u32) * SCALE, (SIZE[1] as u32) * SCALE);
    let mut raw = Vec::with_capacity(((wd * 4 + 1) * ht) as usize);
    for y in 0..ht {
        raw.push(0); // no filter
        let dy = ((y as f32 + 0.5) - ht as f32 * 0.5).abs() / (ht as f32 * 0.5);
        for x in 0..wd {
            // Inside when the distance from the tip along x covers the half height at that x.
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
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_tail_is_a_png_the_decoder_reads() {
        let bytes = super::png();
        let decoded = lince_content::image::decode(&bytes, [88, 160]);
        assert!(decoded.is_ok());
    }
}
