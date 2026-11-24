//! The pointer on the cursor plane (design: `04c` C7 points 2 and 6; C4 step 7): a small image
//! the display composes over the frame, moved by a commit that renders nothing.
//!
//! Each output with a cursor plane has two cursor buffers (an image is never rewritten while it
//! is shown) and the state of the plane: where the image should be (`want`) and what the last
//! commit carried (`committed`). A commit of the output carries the cursor whenever the two
//! differ; an output with nothing else to commit gets a cursor-only commit (`host.rs`).

use crate::kms::commit::CursorPlane;
use crate::kms::device::{DumbBuffer, KmsDevice};
use crate::kms::formats::ARGB8888;
use std::io;

/// The built-in arrow: `X` outline, `.` fill, space transparent. Its hot spot is the tip.
const ARROW: [&str; 19] = [
    "X           ",
    "XX          ",
    "X.X         ",
    "X..X        ",
    "X...X       ",
    "X....X      ",
    "X.....X     ",
    "X......X    ",
    "X.......X   ",
    "X........X  ",
    "X.........X ",
    "X......XXXXX",
    "X...X..X    ",
    "X..XX..X    ",
    "X.X  X..X   ",
    "XX   X..X   ",
    "X     X..X  ",
    "      X..X  ",
    "       XX   ",
];

/// The side of the cursor plane: the smallest of 64, 128 and 256 px that holds the arrow at
/// `scale`, within the device's cap. The display reads the whole plane every refresh, so a
/// small one costs less memory traffic.
pub fn plane_side(scale: u32, cap: u64) -> u32 {
    let need = ARROW.len() as u32 * scale.max(1);
    [64u32, 128, 256].into_iter().find(|&s| s >= need && u64::from(s) <= cap).unwrap_or(cap.min(256) as u32)
}

/// Paints the arrow at `scale` into ARGB8888 rows (premultiplied; transparent elsewhere).
pub fn paint_arrow(bytes: &mut [u8], pitch: u32, size: [u32; 2], scale: u32) {
    let scale = scale.max(1);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let (ax, ay) = ((x / scale) as usize, (y / scale) as usize);
            let px: u32 = match ARROW.get(ay).and_then(|row| row.as_bytes().get(ax)) {
                Some(b'X') => 0xff00_0000,
                Some(b'.') => 0xffff_ffff,
                _ => 0,
            };
            let at = (y * pitch + x * 4) as usize;
            if let Some(dst) = bytes.get_mut(at..at + 4) {
                dst.copy_from_slice(&px.to_ne_bytes());
            }
        }
    }
}

/// The cursor plane of one output.
#[derive(Debug, Default)]
pub struct Cursor {
    /// Two images and their framebuffers; empty when the output has no cursor plane.
    bufs: Vec<(DumbBuffer, u32)>,
    /// The image the plane shows.
    shown: usize,
    pub size: [u32; 2],
    /// The image's hot spot, in its px.
    pub hotspot: [i32; 2],
    /// Where the image's top-left corner should be (device px), or hidden.
    pub want: Option<[i32; 2]>,
    /// What the newest successful commit carries; `None` with `known == false` after a mode set
    /// or a resume, when the plane's state is not ours.
    pub committed: Option<[i32; 2]>,
    pub known: bool,
}

impl Cursor {
    /// Makes the two images (`size` from the device's cursor caps) on `dev`, painted with the
    /// arrow at `scale`.
    pub fn new(dev: &dyn KmsDevice, size: [u32; 2], scale: u32) -> io::Result<Cursor> {
        let mut bufs = Vec::with_capacity(2);
        for _ in 0..2 {
            let mut d = dev.create_dumb(size[0], size[1])?;
            let pitch = d.pitch;
            paint_arrow(d.pixels.bytes_mut(), pitch, size, scale);
            let fb = match dev.add_fb(&d.fb_planes(ARGB8888)) {
                Ok(fb) => fb,
                Err(e) => {
                    dev.destroy_dumb(d);
                    for (b, fb) in bufs {
                        dev.remove_fb(fb);
                        dev.destroy_dumb(b);
                    }
                    return Err(e);
                }
            };
            bufs.push((d, fb));
        }
        Ok(Cursor { bufs, shown: 0, size, hotspot: [0, 0], want: None, committed: None, known: false })
    }

    /// An output without a cursor plane.
    pub fn none() -> Cursor {
        Cursor::default()
    }

    pub fn exists(&self) -> bool {
        !self.bufs.is_empty()
    }

    /// The pointer is at `pos` (device px) on this output, or elsewhere (`None`).
    pub fn point_at(&mut self, pos: Option<[f64; 2]>) {
        self.want = pos.map(|p| [p[0].floor() as i32 - self.hotspot[0], p[1].floor() as i32 - self.hotspot[1]]);
    }

    /// Whether a commit must carry the plane.
    pub fn dirty(&self) -> bool {
        self.exists() && (!self.known || self.want != self.committed)
    }

    /// The plane as a commit carries it now.
    pub fn plane(&self) -> CursorPlane {
        match (self.want, self.bufs.get(self.shown)) {
            (Some(pos), Some(&(_, fb))) => CursorPlane::Show { fb, pos, size: self.size },
            _ => CursorPlane::Hide,
        }
    }

    /// A commit carrying [`Cursor::plane`] succeeded.
    pub fn committed_now(&mut self) {
        self.committed = self.want;
        self.known = true;
    }

    /// The plane's state is no longer known (mode set, resume).
    pub fn forget(&mut self) {
        self.known = false;
        self.committed = None;
    }

    /// Frees the images.
    pub fn destroy(&mut self, dev: &dyn KmsDevice) {
        for (b, fb) in self.bufs.drain(..) {
            dev.remove_fb(fb);
            dev.destroy_dumb(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_has_an_outline_a_fill_and_transparency() {
        let size = [64u32, 64];
        let mut b = vec![0u8; 64 * 64 * 4];
        let px = |b: &[u8], x: usize, y: usize| u32::from_ne_bytes([b[y * 256 + x * 4], b[y * 256 + x * 4 + 1], b[y * 256 + x * 4 + 2], b[y * 256 + x * 4 + 3]]);
        paint_arrow(&mut b, 256, size, 1);
        assert_eq!(px(&b, 0, 0), 0xff00_0000, "tip outline");
        assert_eq!(px(&b, 1, 2), 0xffff_ffff, "fill");
        assert_eq!(px(&b, 11, 0), 0, "transparent");
        assert_eq!(px(&b, 40, 40), 0, "outside the arrow");
        // Doubled for a scale-2 output.
        paint_arrow(&mut b, 256, size, 2);
        assert_eq!(px(&b, 2, 4), 0xffff_ffff);
    }

    #[test]
    fn the_plane_is_the_smallest_size_that_holds_the_arrow() {
        assert_eq!(plane_side(1, 256), 64);
        assert_eq!(plane_side(3, 256), 64);
        assert_eq!(plane_side(4, 256), 128);
        assert_eq!(plane_side(8, 256), 256);
        assert_eq!(plane_side(1, 32), 32, "a device that caps below 64");
    }

    #[test]
    fn a_cursor_is_dirty_until_a_commit_carries_where_it_wants_to_be() {
        let mut c = Cursor { bufs: Vec::new(), size: [64, 64], ..Cursor::default() };
        assert!(!c.dirty(), "no plane, nothing to commit");
        c.point_at(Some([10.7, 20.2]));
        assert_eq!(c.want, Some([10, 20]));
        assert_eq!(c.plane(), CursorPlane::Hide, "no image to show without a plane");
        c.point_at(None);
        assert_eq!(c.want, None);
    }
}
