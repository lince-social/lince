use std::sync::Arc;

use lince_stage::host::CursorImage;

const DEFAULT_SIZE: u32 = 24;
const MAX_SIDE: u32 = 256;
const MAX_FILE: u64 = 4 << 20;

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
