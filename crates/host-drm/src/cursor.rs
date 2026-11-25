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
    plane_side_for(ARROW.len() as u32 * scale.max(1), cap)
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
    /// The image the newest successful commit put up.
    shown: usize,
    /// The image the next commit puts up: `shown`, or the other one after a new image.
    next: usize,
    /// Images replaced by larger ones, freed once a commit no longer shows them.
    retired: Vec<(DumbBuffer, u32)>,
    pub size: [u32; 2],
    /// The image's hot spot, in its px.
    pub hotspot: [i32; 2],
    /// Where the image's top-left corner should be (device px), or hidden.
    pub want: Option<[i32; 2]>,
    /// What the newest successful commit carries; `None` with `known == false` after a mode set
    /// or a resume, when the plane's state is not ours.
    pub committed: Option<[i32; 2]>,
    pub known: bool,
    /// The device's cursor size cap.
    cap: u64,
}

fn make_bufs(dev: &dyn KmsDevice, side: u32, scale: u32) -> io::Result<Vec<(DumbBuffer, u32)>> {
    let mut bufs: Vec<(DumbBuffer, u32)> = Vec::with_capacity(2);
    for _ in 0..2 {
        let made = dev.create_dumb(side, side).and_then(|mut d| {
            let pitch = d.pitch;
            paint_arrow(d.pixels.bytes_mut(), pitch, [side, side], scale);
            match dev.add_fb(&d.fb_planes(ARGB8888)) {
                Ok(fb) => Ok((d, fb)),
                Err(e) => {
                    dev.destroy_dumb(d);
                    Err(e)
                }
            }
        });
        match made {
            Ok(b) => bufs.push(b),
            Err(e) => {
                for (b, fb) in bufs {
                    dev.remove_fb(fb);
                    dev.destroy_dumb(b);
                }
                return Err(e);
            }
        }
    }
    Ok(bufs)
}

/// Writes premultiplied ARGB8888 rows of `width` px into a buffer of `side` px, transparent
/// around them.
fn write_image(bytes: &mut [u8], pitch: u32, side: u32, width: u32, height: u32, argb: &[u32]) {
    bytes.fill(0);
    for y in 0..height.min(side) {
        for x in 0..width.min(side) {
            let Some(&px) = argb.get((y * width + x) as usize) else {
                return;
            };
            let at = (y * pitch + x * 4) as usize;
            if let Some(d) = bytes.get_mut(at..at + 4) {
                d.copy_from_slice(&px.to_ne_bytes());
            }
        }
    }
}

impl Cursor {
    /// Makes the two images (`size` square, within the device's cap `cap`) on `dev`, painted
    /// with the arrow at `scale`.
    pub fn new(dev: &dyn KmsDevice, size: [u32; 2], scale: u32, cap: u64) -> io::Result<Cursor> {
        let bufs = make_bufs(dev, size[0], scale)?;
        Ok(Cursor { bufs, shown: 0, next: 0, retired: Vec::new(), size, hotspot: [0, 0], want: None, committed: None, known: false, cap })
    }

    /// An output without a cursor plane.
    pub fn none() -> Cursor {
        Cursor::default()
    }

    pub fn exists(&self) -> bool {
        !self.bufs.is_empty()
    }

    /// The framebuffers of the two images, in order.
    pub fn fbs(&self) -> Vec<u32> {
        self.bufs.iter().map(|b| b.1).collect()
    }

    /// The pointer (the image's hot spot) is at `pos` (device px) on this output, or the cursor
    /// is hidden (`None`).
    pub fn point_at(&mut self, pos: Option<[f64; 2]>) {
        self.want = pos.map(|p| [p[0].floor() as i32 - self.hotspot[0], p[1].floor() as i32 - self.hotspot[1]]);
    }

    /// A new image (`CursorUpdate::Image`): written into the image the plane does not show, so
    /// the next commit swaps it in. An image larger than the plane gets larger buffers (the old
    /// ones are freed once a commit no longer shows them); one larger than the device allows is
    /// cut.
    pub fn set_image(&mut self, dev: &dyn KmsDevice, width: u32, height: u32, hotspot: [i32; 2], argb: &[u32]) -> io::Result<()> {
        if !self.exists() {
            return Ok(());
        }
        let need = width.max(height);
        if need > self.size[0] && u64::from(self.size[0]) < self.cap.min(256) {
            let side = plane_side_for(need, self.cap);
            let fresh = make_bufs(dev, side, 1)?;
            self.retired.extend(std::mem::replace(&mut self.bufs, fresh));
            self.size = [side, side];
            self.shown = 0;
            // The plane shows a retired buffer until the next commit: its size and buffer change.
            self.known = false;
        }
        let idle = if self.next != self.shown || !self.known { self.next } else { 1 - self.shown };
        let side = self.size[0];
        let (buf, _) = &mut self.bufs[idle];
        let pitch = buf.pitch;
        write_image(buf.pixels.bytes_mut(), pitch, side, width, height, argb);
        self.next = idle;
        self.hotspot = hotspot;
        Ok(())
    }

    /// Whether a commit must carry the plane.
    pub fn dirty(&self) -> bool {
        self.exists() && (!self.known || self.want != self.committed || (self.want.is_some() && self.next != self.shown))
    }

    /// The plane as a commit carries it now.
    pub fn plane(&self) -> CursorPlane {
        match (self.want, self.bufs.get(self.next)) {
            (Some(pos), Some(&(_, fb))) => CursorPlane::Show { fb, pos, size: self.size },
            _ => CursorPlane::Hide,
        }
    }

    /// A commit carrying [`Cursor::plane`] succeeded. Returns images that no commit shows any
    /// more, for the caller to free.
    pub fn committed_now(&mut self) -> Vec<(DumbBuffer, u32)> {
        self.committed = self.want;
        self.known = true;
        if self.want.is_some() {
            self.shown = self.next;
        }
        std::mem::take(&mut self.retired)
    }

    /// The plane's state is no longer known (mode set, resume).
    pub fn forget(&mut self) {
        self.known = false;
        self.committed = None;
    }

    /// Frees the images.
    pub fn destroy(&mut self, dev: &dyn KmsDevice) {
        for (b, fb) in self.bufs.drain(..).chain(self.retired.drain(..)) {
            dev.remove_fb(fb);
            dev.destroy_dumb(b);
        }
    }
}

/// The smallest of 64, 128 and 256 px that holds `need` px, within the cap.
fn plane_side_for(need: u32, cap: u64) -> u32 {
    [64u32, 128, 256].into_iter().find(|&s| s >= need && u64::from(s) <= cap).unwrap_or(cap.min(256) as u32)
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
