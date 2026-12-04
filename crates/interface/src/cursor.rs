//! The pointer's arrow for hosts that draw the cursor on a display plane of their own (render's
//! DR-47; P-42). The Stage reads no files (I1), and a cursor plane has no arrow of its own: without
//! an image for `CursorShape::Default`, a program's cursor image would stay on the plane after the
//! pointer leaves its window. So the Program loads the cursor theme's arrow once at start
//! (`XCURSOR_THEME`, `XCURSOR_SIZE`, the theme's inheritance through `XCURSOR_PATH`) and gives it
//! to the Stage before its first frame. Hosts without a cursor plane keep their own named cursors.

use std::sync::Arc;

use lince_stage::host::CursorImage;

/// The size asked for when `XCURSOR_SIZE` says nothing (logical px).
const DEFAULT_SIZE: u32 = 24;
/// The largest image a cursor plane takes.
const MAX_SIDE: u32 = 256;
/// The most a cursor file may hold (every size and frame of one cursor).
const MAX_FILE: u64 = 4 << 20;

/// The theme's arrow (`left_ptr`, else `default`) at the nominal size nearest the asked size times
/// `scale`; `None` when the theme has none that reads.
pub fn default_arrow(scale: f32) -> Option<CursorImage> {
    let theme = std::env::var("XCURSOR_THEME")
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "default".into());
    let size = std::env::var("XCURSOR_SIZE")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|s| (8..=MAX_SIDE).contains(s))
        .unwrap_or(DEFAULT_SIZE);
    let want = (size as f32 * scale.clamp(1.0, 4.0)).round() as u32;
    let t = xcursor::CursorTheme::load(&theme);
    let path = t.load_icon("left_ptr").or_else(|| t.load_icon("default"))?;
    if std::fs::metadata(&path).ok()?.len() > MAX_FILE {
        return None;
    }
    image_of(&std::fs::read(path).ok()?, want)
}

/// The image of an XCursor file nearest nominal size `want`, its first frame (an animated arrow is
/// shown still): each pixel the file's little-endian word, premultiplied ARGB, as the Stage takes
/// it; the hotspot inside the image.
pub fn image_of(bytes: &[u8], want: u32) -> Option<CursorImage> {
    let images = xcursor::parser::parse_xcursor(bytes)?;
    let best = images.iter().min_by_key(|i| i.size.abs_diff(want))?;
    let (w, h) = (best.width, best.height);
    if w == 0
        || h == 0
        || w > MAX_SIDE
        || h > MAX_SIDE
        || best.xhot >= w
        || best.yhot >= h
        || best.pixels_rgba.len() != (w * h * 4) as usize
    {
        return None;
    }
    let argb: Arc<[u32]> = best
        .pixels_rgba
        .chunks_exact(4)
        .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
        .collect();
    Some(CursorImage {
        width: w,
        height: h,
        hotspot: [best.xhot as i32, best.yhot as i32],
        argb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An XCursor file of one cursor at two sizes: (size, width, height, xhot, yhot, pixel word).
    fn file(images: &[(u32, u32, u32, u32, u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        let n = images.len() as u32;
        let header = 16u32;
        out.extend_from_slice(b"Xcur");
        out.extend_from_slice(&header.to_le_bytes());
        out.extend_from_slice(&0x0001_0000u32.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        let mut pos = header + n * 12;
        for &(size, w, h, ..) in images {
            out.extend_from_slice(&0xfffd_0002u32.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&pos.to_le_bytes());
            pos += 36 + w * h * 4;
        }
        for &(size, w, h, xhot, yhot, pixel) in images {
            for v in [36, 0xfffd_0002, size, 1, w, h, xhot, yhot, 0u32] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for _ in 0..w * h {
                out.extend_from_slice(&pixel.to_le_bytes());
            }
        }
        out
    }

    /// The size nearest the asked one is taken, its pixels as the file's words (premultiplied
    /// ARGB), its hotspot; a file that does not read, or a hotspot outside its image, gives none.
    #[test]
    fn the_nearest_size_is_taken_with_its_hotspot_and_pixels() {
        let bytes = file(&[
            (24, 24, 24, 4, 3, 0x8040_2010),
            (48, 48, 48, 8, 6, 0xff00_00ff),
        ]);
        let small = image_of(&bytes, 24).expect("the 24 px arrow");
        assert_eq!((small.width, small.height, small.hotspot), (24, 24, [4, 3]));
        assert_eq!(small.argb.len(), 24 * 24);
        assert!(
            small.argb.iter().all(|&p| p == 0x8040_2010),
            "the file's words as they are"
        );
        let big = image_of(&bytes, 40).expect("nearest is 48");
        assert_eq!(
            (big.width, big.hotspot, big.argb[0]),
            (48, [8, 6], 0xff00_00ff)
        );
        assert!(image_of(b"not a cursor", 24).is_none());
        assert!(
            image_of(&file(&[(24, 24, 24, 30, 3, 0)]), 24).is_none(),
            "a hotspot outside the image"
        );
    }
}
