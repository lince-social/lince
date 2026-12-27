use crate::kms::commit::CursorPlane;
use crate::kms::device::{DumbBuffer, KmsDevice};
use crate::kms::formats::ARGB8888;
use lince_stage::host::magnify::QuarterTurn;
use std::io;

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

pub fn plane_side(scale: u32, cap: u64) -> u32 {
    plane_side_for(ARROW.len() as u32 * scale.max(1), cap)
}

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

#[derive(Debug, Default)]
pub struct Cursor {
    bufs: Vec<(DumbBuffer, u32)>,
    shown: usize,
    next: usize,
    retired: Vec<(DumbBuffer, u32)>,
    pub size: [u32; 2],
    pub hotspot: [i32; 2],
    pub want: Option<[i32; 2]>,
    pub committed: Option<[i32; 2]>,
    pub known: bool,
    cap: u64,
    pub image: [u32; 2],
    turn: QuarterTurn,
    last: Option<(u32, u32, Vec<u32>)>,
    arrow: u32,
}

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

    pub fn none() -> Cursor {
        Cursor::default()
    }

    pub fn exists(&self) -> bool {
        !self.bufs.is_empty()
    }

    pub fn fbs(&self) -> Vec<u32> {
        self.bufs.iter().map(|b| b.1).collect()
    }

    pub fn point_at(&mut self, pos: Option<[f64; 2]>) {
        self.want = pos.map(|p| {
            [
                (p[0].floor() as i32).saturating_sub(self.hotspot[0]),
                (p[1].floor() as i32).saturating_sub(self.hotspot[1]),
            ]
        });
    }

    pub fn fallback_image(&self) -> lince_stage::host::CursorImage {
        let (width, height, argb) = arrow_image(self.arrow, self.size[0]);
        lince_stage::host::CursorImage {
            width,
            height,
            hotspot: [0, 0],
            argb: argb.into(),
        }
    }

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

    pub fn dirty(&self) -> bool {
        self.exists()
            && (!self.known
                || self.want != self.committed
                || (self.want.is_some() && self.next != self.shown))
    }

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

    pub fn committed_now(&mut self) -> Vec<(DumbBuffer, u32)> {
        self.committed = self.want;
        self.known = true;
        if self.want.is_some() {
            self.shown = self.next;
        }
        std::mem::take(&mut self.retired)
    }

    pub fn forget(&mut self) {
        self.known = false;
        self.committed = None;
    }

    pub fn destroy(&mut self, dev: &dyn KmsDevice) {
        for (b, fb) in self.bufs.drain(..).chain(self.retired.drain(..)) {
            dev.remove_fb(fb);
            dev.destroy_dumb(b);
        }
    }
}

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
