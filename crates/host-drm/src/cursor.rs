//! The pointer on the cursor plane (design: `04c` C7 points 2 and 6; C4 step 7): a small image
//! the display composes over the frame, moved by a commit that renders nothing.
//!
//! Each output with a cursor plane has two cursor buffers (an image is never rewritten while it
//! is shown) and the state of the plane: where the image should be (`want`) and what the last
//! commit carried (`committed`). A commit of the output carries the cursor whenever the two
//! differ; an output with nothing else to commit gets a cursor-only commit (`host.rs`).
//!
//! **On a picture that shows turned a quarter turn** (H-30) the plane itself is not turned: the
//! image is written into its buffer turned the same way (`Cursor::set_turn`), from the image
//! last given, which is kept for that, or from the built-in arrow. Where the plane then goes is
//! `host::arrange::Asked::cursor`.

use crate::kms::commit::CursorPlane;
use crate::kms::device::{DumbBuffer, KmsDevice};
use crate::kms::formats::ARGB8888;
use lince_stage::host::magnify::QuarterTurn;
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
    /// The upright image's width and height as the buffers hold it (cut to the plane's side):
    /// the built-in arrow's until an image is given. A picture turned a quarter turn places
    /// the plane by it (H-30).
    pub image: [u32; 2],
    /// How the image is written into the buffers: turned with a picture that shows turned a
    /// quarter turn (H-30); `Normal` otherwise, a half turn included (the plane turns then).
    turn: QuarterTurn,
    /// The image last given, upright — width, height, pixels — kept so that a turn can write
    /// it again; none: the built-in arrow at `arrow` px a cell.
    last: Option<(u32, u32, Vec<u32>)>,
    arrow: u32,
}

/// The built-in arrow at `scale` px a cell as an image, cut to `side` px: width, height, pixels.
fn arrow_image(scale: u32, side: u32) -> (u32, u32, Vec<u32>) {
    let scale = scale.max(1);
    let cells = [ARROW[0].len() as u32, ARROW.len() as u32];
    let (width, height) = (
        cells[0].saturating_mul(scale).min(side),
        cells[1].saturating_mul(scale).min(side),
    );
    let mut argb = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        for x in 0..width {
            argb.push(
                match ARROW
                    .get((y / scale) as usize)
                    .and_then(|row| row.as_bytes().get((x / scale) as usize))
                {
                    Some(b'X') => 0xff00_0000,
                    Some(b'.') => 0xffff_ffff,
                    _ => 0,
                },
            );
        }
    }
    (width, height, argb)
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
/// around them: the image cut to `side` px each way, upright or — for a picture that shows
/// turned a quarter turn (H-30) — turned the way the picture is, in the buffer's top-left
/// corner either way. Its pixel (x, y) goes to (h − 1 − y, x) turned 90° clockwise and to
/// (y, w − 1 − x) turned 270°, w and h the cut image's sides (`QuarterTurn::point`).
fn write_image(
    bytes: &mut [u8],
    pitch: u32,
    side: u32,
    width: u32,
    height: u32,
    argb: &[u32],
    turn: QuarterTurn,
) {
    bytes.fill(0);
    let (w, h) = (width.min(side), height.min(side));
    for y in 0..h {
        for x in 0..w {
            let Some(&px) = (y as usize)
                .checked_mul(width as usize)
                .and_then(|row| row.checked_add(x as usize))
                .and_then(|i| argb.get(i))
            else {
                return;
            };
            let (tx, ty) = match turn {
                QuarterTurn::Clockwise90 => (h - 1 - y, x),
                QuarterTurn::Clockwise270 => (y, w - 1 - x),
                QuarterTurn::Normal | QuarterTurn::UpsideDown => (x, y),
            };
            let at = (ty as usize)
                .checked_mul(pitch as usize)
                .and_then(|row| row.checked_add((tx as usize).checked_mul(4)?));
            let Some((at, end)) = at.and_then(|at| Some((at, at.checked_add(4)?))) else {
                continue;
            };
            if let Some(d) = bytes.get_mut(at..end) {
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
        let (width, height, _) = arrow_image(scale, size[0]);
        Ok(Cursor {
            bufs,
            shown: 0,
            next: 0,
            retired: Vec::new(),
            size,
            hotspot: [0, 0],
            want: None,
            committed: None,
            known: false,
            cap,
            image: [width, height],
            turn: QuarterTurn::Normal,
            last: None,
            arrow: scale,
        })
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
        self.want = pos.map(|p| {
            [
                p[0].floor() as i32 - self.hotspot[0],
                p[1].floor() as i32 - self.hotspot[1],
            ]
        });
    }

    /// A new image (`CursorUpdate::Image`): written into the image the plane does not show, so
    /// the next commit swaps it in. An image larger than the plane gets larger buffers (the old
    /// ones are freed once a commit no longer shows them); one larger than the device allows is
    /// cut.
    pub fn set_image(
        &mut self,
        dev: &dyn KmsDevice,
        width: u32,
        height: u32,
        hotspot: [i32; 2],
        argb: &[u32],
    ) -> io::Result<()> {
        if !self.exists() {
            return Ok(());
        }
        let need = width.max(height);
        if need > self.size[0] && u64::from(self.size[0]) < self.cap.min(256) {
            let side = plane_side_for(need, self.cap);
            let fresh = make_bufs(dev, side, 1)?;
            self.retired
                .extend(std::mem::replace(&mut self.bufs, fresh));
            self.size = [side, side];
            self.shown = 0;
            self.known = false;
        }
        self.write(width, height, argb);
        self.hotspot = hotspot;
        let (w, h, kept) = self.last.get_or_insert_with(|| (0, 0, Vec::new()));
        (*w, *h) = (width, height);
        kept.clear();
        kept.extend_from_slice(argb);
        Ok(())
    }

    /// Writes an image into the buffer the plane does not show, turned as the picture is, so
    /// the next commit swaps it in.
    fn write(&mut self, width: u32, height: u32, argb: &[u32]) {
        let idle = if self.next != self.shown || !self.known {
            self.next
        } else {
            1 - self.shown
        };
        let (side, turn) = (self.size[0], self.turn);
        let Some((buf, _)) = self.bufs.get_mut(idle) else {
            return;
        };
        let pitch = buf.pitch;
        write_image(
            buf.pixels.bytes_mut(),
            pitch,
            side,
            width,
            height,
            argb,
            turn,
        );
        self.next = idle;
        self.image = [width.min(side), height.min(side)];
    }

    /// The output's picture shows turned by `turn` from now on (H-30). For a quarter turn the
    /// image — the one last given, else the built-in arrow — is written again turned the same
    /// way, and upright again when the picture is; half a turn leaves it upright, since the
    /// plane turns then. Nothing when the image is already written that way.
    pub fn set_turn(&mut self, turn: QuarterTurn) {
        let turn = if turn.swaps_axes() {
            turn
        } else {
            QuarterTurn::Normal
        };
        if turn == self.turn {
            return;
        }
        self.turn = turn;
        if !self.exists() {
            return;
        }
        let last = self.last.take();
        match &last {
            Some((width, height, argb)) => self.write(*width, *height, argb),
            None => {
                let (width, height, argb) = arrow_image(self.arrow, self.size[0]);
                self.write(width, height, &argb);
            }
        }
        self.last = last;
    }

    /// Whether a commit must carry the plane.
    pub fn dirty(&self) -> bool {
        self.exists()
            && (!self.known
                || self.want != self.committed
                || (self.want.is_some() && self.next != self.shown))
    }

    /// The plane as a commit carries it now.
    pub fn plane(&self) -> CursorPlane {
        match (self.want, self.bufs.get(self.next)) {
            (Some(pos), Some(&(_, fb))) => CursorPlane::Show {
                fb,
                pos,
                size: self.size,
            },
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
    [64u32, 128, 256]
        .into_iter()
        .find(|&s| s >= need && u64::from(s) <= cap)
        .unwrap_or(cap.min(256) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_has_an_outline_a_fill_and_transparency() {
        let size = [64u32, 64];
        let mut b = vec![0u8; 64 * 64 * 4];
        let px = |b: &[u8], x: usize, y: usize| {
            u32::from_ne_bytes([
                b[y * 256 + x * 4],
                b[y * 256 + x * 4 + 1],
                b[y * 256 + x * 4 + 2],
                b[y * 256 + x * 4 + 3],
            ])
        };
        paint_arrow(&mut b, 256, size, 1);
        assert_eq!(px(&b, 0, 0), 0xff00_0000, "tip outline");
        assert_eq!(px(&b, 1, 2), 0xffff_ffff, "fill");
        assert_eq!(px(&b, 11, 0), 0, "transparent");
        assert_eq!(px(&b, 40, 40), 0, "outside the arrow");
        paint_arrow(&mut b, 256, size, 2);
        assert_eq!(px(&b, 2, 4), 0xffff_ffff);
    }

    #[test]
    fn an_image_is_written_turned_with_a_picture_that_shows_turned_a_quarter_turn() {
        let argb: Vec<u32> = (1..=6).collect();
        let side = 4u32;
        let written = |turn: QuarterTurn| {
            let mut bytes = vec![0xffu8; 4 * 4 * 4];
            write_image(&mut bytes, 16, side, 3, 2, &argb, turn);
            let px = |x: usize, y: usize| {
                u32::from_ne_bytes([
                    bytes[y * 16 + x * 4],
                    bytes[y * 16 + x * 4 + 1],
                    bytes[y * 16 + x * 4 + 2],
                    bytes[y * 16 + x * 4 + 3],
                ])
            };
            (0..4)
                .map(|y| (0..4).map(|x| px(x, y)).collect::<Vec<u32>>())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            written(QuarterTurn::Normal),
            [[1, 2, 3, 0], [4, 5, 6, 0], [0, 0, 0, 0], [0, 0, 0, 0]]
        );
        assert_eq!(
            written(QuarterTurn::Clockwise90),
            [[4, 1, 0, 0], [5, 2, 0, 0], [6, 3, 0, 0], [0, 0, 0, 0]]
        );
        assert_eq!(
            written(QuarterTurn::Clockwise270),
            [[3, 6, 0, 0], [2, 5, 0, 0], [1, 4, 0, 0], [0, 0, 0, 0]]
        );
        for turn in [QuarterTurn::Clockwise90, QuarterTurn::Clockwise270] {
            let rows = written(turn);
            for (y, x) in [(0u32, 0u32), (0, 2), (1, 0), (1, 2)] {
                let at = turn
                    .point([f64::from(x) + 0.5, f64::from(y) + 0.5], [3, 2])
                    .expect("a point");
                assert_eq!(
                    rows[at[1].floor() as usize][at[0].floor() as usize],
                    y * 3 + x + 1,
                    "{turn:?} {x},{y}"
                );
            }
        }
        let mut bytes = vec![0u8; 2 * 2 * 4];
        write_image(&mut bytes, 8, 2, 3, 2, &argb, QuarterTurn::Clockwise90);
        assert_eq!(
            u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            4
        );
        let (width, height, arrow) = arrow_image(2, 32);
        assert_eq!(
            (width, height, arrow.len(), arrow[0]),
            (24, 32, 24 * 32, 0xff00_0000)
        );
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
        let mut c = Cursor {
            bufs: Vec::new(),
            size: [64, 64],
            ..Cursor::default()
        };
        assert!(!c.dirty(), "no plane, nothing to commit");
        c.point_at(Some([10.7, 20.2]));
        assert_eq!(c.want, Some([10, 20]));
        assert_eq!(
            c.plane(),
            CursorPlane::Hide,
            "no image to show without a plane"
        );
        c.point_at(None);
        assert_eq!(c.want, None);
    }
}
