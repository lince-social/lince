//! Damage of one output (design: `02d` §9.2 "Damage", `04c` C4).
//!
//! Damage is derived only by the Stage and only from things it applied: chunk swaps, table
//! writes, view changes (invariant E3). A region holds at most 16 rectangles in device pixels;
//! beyond that, or beyond 60 % of the output, it is "full". Once full, adding is O(1): that
//! early exit is what bounds the damage step when a thousand items move (`04d` §1.1).
//!
//! Each rectangle carries the lowest stacking rank that caused it (C4), for backdrop-blur
//! validity in a later package.

use crate::geom::IRect;

/// Rectangles per region before it becomes full.
pub const MAX_DAMAGE_RECTS: usize = 16;
/// Number of past frames whose damage is kept for buffer age: a target up to this many
/// frames plus one old is redrawn partially. The design keeps four, enough for the three
/// scan-out buffers of a display plane; a window's swapchain of five images hands out images
/// up to six frames old, which four turned into full redraws (DECISIONS.md D-49).
pub const DAMAGE_HISTORY: usize = 8;
/// Scissor rectangles used when recording; more than this collapses to the bounding box.
pub const MAX_SCISSORS: usize = 4;

/// One damaged rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DamageRect {
    pub rect: IRect,
    /// Lowest stacking rank that caused it.
    pub rank: u32,
}

/// A set of damaged rectangles on one output, or "everything".
#[derive(Clone, Copy, Debug)]
pub struct Region {
    rects: [DamageRect; MAX_DAMAGE_RECTS],
    n: usize,
    full: bool,
    /// Sum of the rectangle areas (an overestimate where they overlap).
    area: i64,
}

impl Default for Region {
    fn default() -> Self {
        Region {
            rects: [DamageRect::default(); MAX_DAMAGE_RECTS],
            n: 0,
            full: false,
            area: 0,
        }
    }
}

impl Region {
    pub const fn empty() -> Region {
        Region {
            rects: [DamageRect {
                rect: IRect {
                    x0: 0,
                    y0: 0,
                    x1: 0,
                    y1: 0,
                },
                rank: 0,
            }; MAX_DAMAGE_RECTS],
            n: 0,
            full: false,
            area: 0,
        }
    }

    #[inline]
    pub fn is_full(&self) -> bool {
        self.full
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        !self.full && self.n == 0
    }

    pub fn rects(&self) -> &[DamageRect] {
        &self.rects[..self.n]
    }

    pub fn clear(&mut self) {
        self.n = 0;
        self.full = false;
        self.area = 0;
    }

    pub fn set_full(&mut self) {
        self.full = true;
        self.n = 0;
        self.area = 0;
    }

    /// Adds a rectangle, clipped to `output`. Returns `true` if the region is now full, so
    /// that callers adding many rectangles can stop early.
    #[inline]
    pub fn add(&mut self, rect: IRect, rank: u32, output: IRect) -> bool {
        if self.full {
            return true;
        }
        let r = rect.intersect(&output);
        if r.is_empty() {
            return false;
        }
        for d in &mut self.rects[..self.n] {
            if d.rect.contains_rect(&r) {
                d.rank = d.rank.min(rank);
                return false;
            }
        }
        let mut k = 0;
        let mut rank = rank;
        while k < self.n {
            if r.contains_rect(&self.rects[k].rect) {
                rank = rank.min(self.rects[k].rank);
                self.area -= self.rects[k].rect.area();
                self.n -= 1;
                self.rects[k] = self.rects[self.n];
            } else {
                k += 1;
            }
        }
        if self.n == MAX_DAMAGE_RECTS {
            self.set_full();
            return true;
        }
        self.rects[self.n] = DamageRect { rect: r, rank };
        self.n += 1;
        self.area += r.area();
        if self.area * 10 > output.area() * 6 {
            self.set_full();
            return true;
        }
        false
    }

    /// Adds every rectangle of `other`.
    pub fn union_with(&mut self, other: &Region, output: IRect) {
        if other.full {
            self.set_full();
            return;
        }
        for d in other.rects() {
            if self.add(d.rect, d.rank, output) {
                return;
            }
        }
    }

    /// Fraction of the output covered, as estimated by the area sum.
    pub fn coverage(&self, output: IRect) -> f32 {
        if self.full {
            return 1.0;
        }
        let total = output.area().max(1);
        (self.area as f32 / total as f32).min(1.0)
    }

    /// Bounding box of the region, or the whole output when full.
    pub fn bounding_box(&self, output: IRect) -> IRect {
        if self.full {
            return output;
        }
        self.rects()
            .iter()
            .fold(IRect::default(), |acc, d| acc.union(&d.rect))
    }

    /// Scissor rectangles for recording: the damage itself when it is at most four rectangles,
    /// else its bounding box (02d §9.2 step 11). Full → the whole output.
    pub fn scissors(&self, output: IRect) -> ([IRect; MAX_SCISSORS], usize) {
        let mut out = [IRect::default(); MAX_SCISSORS];
        if self.full {
            out[0] = output;
            return (out, 1);
        }
        if self.n <= MAX_SCISSORS {
            for (o, d) in out.iter_mut().zip(self.rects()) {
                *o = d.rect;
            }
            return (out, self.n);
        }
        out[0] = self.bounding_box(output);
        (out, 1)
    }

    /// The region a frame actually redraws: itself when it is at most four rectangles, else
    /// its bounding box as one rectangle (or everything, past 60 % of the output). The damage
    /// filter and the scissors must both use this region: a command is replayed exactly where
    /// the background is redrawn.
    pub fn for_drawing(&self, output: IRect) -> Region {
        if self.full || self.n <= MAX_SCISSORS {
            return *self;
        }
        let rank = self.rects().iter().map(|d| d.rank).min().unwrap_or(0);
        let mut r = Region::default();
        r.add(self.bounding_box(output), rank, output);
        r
    }

    /// Whether `rect` touches the region.
    pub fn intersects(&self, rect: &IRect) -> bool {
        self.full || self.rects().iter().any(|d| d.rect.intersects(rect))
    }
}

/// Damage bookkeeping of one output: what changed since the last composed frame, and what
/// changed in the frames before, for targets that are older than one frame.
#[derive(Clone, Debug)]
pub struct OutputDamage {
    pub current: Region,
    /// Damage of the last frames, newest first.
    history: [Region; DAMAGE_HISTORY],
    bounds: IRect,
    /// How many frames have become history (`frame_composed`, `frame_scanned_out`): what gives an
    /// image the Stage keeps beside the target its age (the backdrop, render's DR-112).
    frames: u64,
}

impl OutputDamage {
    pub fn new(width: u32, height: u32) -> Self {
        let mut d = OutputDamage {
            current: Region::default(),
            history: [Region::default(); DAMAGE_HISTORY],
            bounds: IRect::from_size(width, height),
            frames: 0,
        };
        d.reset();
        d
    }

    /// How many frames of the output have become history. An image drawn by the frame recorded at
    /// count `n` is `frames() - n` frames old, as [`OutputDamage::for_age`] counts ages; 0: that
    /// frame never became history (it was abandoned), and the image holds nothing.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Predict the minimum redraw before acquiring the next target. Even on
    /// an up-to-date target the scissors can turn a few small edits into a
    /// full redraw. Keep the original rectangles for damage history.
    pub(crate) fn current_draw_is_full(&self) -> bool {
        self.current.is_full()
            || (self.current.n > MAX_SCISSORS && self.current.for_drawing(self.bounds).is_full())
    }

    pub fn bounds(&self) -> IRect {
        self.bounds
    }

    /// New size, or contents lost: everything is damaged and the history is void.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.bounds = IRect::from_size(width, height);
        self.reset();
    }

    /// Marks everything damaged and makes every older buffer unusable for partial redraw.
    pub fn reset(&mut self) {
        self.current.set_full();
        for h in &mut self.history {
            h.set_full();
        }
    }

    /// Adds a rectangle to the damage of the next frame. Returns `true` once it is full.
    #[inline]
    pub fn add(&mut self, rect: IRect, rank: u32) -> bool {
        self.current.add(rect, rank, self.bounds)
    }

    pub fn add_full(&mut self) {
        self.current.set_full();
    }

    /// The region a frame must redraw into a target of the given age: the current damage plus
    /// the damage of the `age - 1` frames the target missed. Age 0 (contents undefined) or an
    /// age beyond the history means everything.
    pub fn for_age(&self, age: u8) -> Region {
        let mut r = self.current;
        if age == 0 || age as usize > DAMAGE_HISTORY + 1 {
            r.set_full();
            return r;
        }
        for h in &self.history[..age as usize - 1] {
            r.union_with(h, self.bounds);
            if r.is_full() {
                break;
            }
        }
        r
    }

    /// A frame carrying the current damage was composed: it becomes history.
    pub fn frame_composed(&mut self) {
        for k in (1..DAMAGE_HISTORY).rev() {
            self.history[k] = self.history[k - 1];
        }
        self.history[0] = self.current;
        self.current.clear();
        self.frames += 1;
    }

    /// A frame was shown without composition (a program's buffer scanned out directly, P-11):
    /// every composed target missed a frame that changed everything, so the next composed frame
    /// redraws all of it; nothing is pending until something changes again.
    pub fn frame_scanned_out(&mut self) {
        for k in (1..DAMAGE_HISTORY).rev() {
            self.history[k] = self.history[k - 1];
        }
        self.history[0].set_full();
        self.current.clear();
        self.frames += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: IRect = IRect {
        x0: 0,
        y0: 0,
        x1: 1920,
        y1: 1080,
    };

    #[test]
    fn a_frame_scanned_out_leaves_nothing_pending_and_every_older_target_redrawn() {
        let mut d = OutputDamage::new(1920, 1080);
        d.frame_composed();
        d.add(IRect::new(10, 10, 20, 20), 0);
        d.frame_composed();
        d.add(IRect::new(30, 30, 40, 40), 0);
        d.frame_scanned_out();
        assert!(d.current.is_empty(), "nothing pending");
        assert!(d.for_age(2).is_full());
        d.add(IRect::new(50, 50, 60, 60), 0);
        assert!(
            !d.for_age(1).is_full(),
            "the target of the frame just before is still current"
        );
    }

    #[test]
    fn rects_accumulate_and_carry_the_lowest_rank() {
        let mut r = Region::default();
        assert!(r.is_empty());
        assert!(!r.add(IRect::new(10, 10, 60, 30), 7, OUT));
        assert!(!r.add(IRect::new(20, 15, 40, 25), 3, OUT));
        assert_eq!(r.rects().len(), 1);
        assert_eq!(r.rects()[0].rank, 3);
        assert!(!r.add(IRect::new(0, 0, 100, 100), 9, OUT));
        assert_eq!(r.rects().len(), 1);
        assert_eq!(
            r.rects()[0],
            DamageRect {
                rect: IRect::new(0, 0, 100, 100),
                rank: 3
            }
        );
    }

    #[test]
    fn clipped_to_the_output_and_empty_rects_ignored() {
        let mut r = Region::default();
        r.add(IRect::new(-50, -50, 10, 10), 0, OUT);
        assert_eq!(r.rects()[0].rect, IRect::new(0, 0, 10, 10));
        r.add(IRect::new(5000, 5000, 5010, 5010), 0, OUT);
        r.add(IRect::new(5, 5, 5, 9), 0, OUT);
        assert_eq!(r.rects().len(), 1);
    }

    #[test]
    fn seventeenth_rectangle_makes_it_full_and_later_adds_are_free() {
        let mut r = Region::default();
        for k in 0..16 {
            assert!(
                !r.add(IRect::new(k * 40, 0, k * 40 + 10, 10), k as u32, OUT),
                "rect {k}"
            );
        }
        assert_eq!(r.rects().len(), 16);
        assert!(
            r.add(IRect::new(900, 500, 910, 510), 0, OUT),
            "the 17th makes it full"
        );
        assert!(r.is_full());
        assert!(
            r.add(IRect::new(0, 0, 1, 1), 0, OUT),
            "early exit stays full"
        );
        assert_eq!(
            r.scissors(OUT),
            (
                {
                    let mut a = [IRect::default(); 4];
                    a[0] = OUT;
                    a
                },
                1
            )
        );
    }

    #[test]
    fn sixty_percent_of_the_output_makes_it_full() {
        let mut r = Region::default();
        assert!(!r.add(IRect::new(0, 0, 1920, 600), 0, OUT));
        assert!(r.add(IRect::new(0, 600, 1920, 700), 0, OUT));
        assert!(r.is_full());
    }

    #[test]
    fn scissors_are_the_rects_up_to_four_then_the_bounding_box() {
        let mut r = Region::default();
        for k in 0..4 {
            r.add(
                IRect::new(k * 100, k * 100, k * 100 + 20, k * 100 + 20),
                0,
                OUT,
            );
        }
        let (s, n) = r.scissors(OUT);
        assert_eq!(n, 4);
        assert_eq!(s[3], IRect::new(300, 300, 320, 320));
        r.add(IRect::new(800, 900, 820, 920), 0, OUT);
        let (s, n) = r.scissors(OUT);
        assert_eq!(n, 1);
        assert_eq!(s[0], IRect::new(0, 0, 820, 920));
    }

    #[test]
    fn the_drawn_region_is_what_the_scissors_cover() {
        let mut r = Region::default();
        for k in 0..3 {
            r.add(IRect::new(k * 100, 0, k * 100 + 10, 10), k as u32 + 5, OUT);
        }
        assert_eq!(r.for_drawing(OUT).rects(), r.rects());
        r.add(IRect::new(600, 300, 610, 310), 2, OUT);
        r.add(IRect::new(50, 500, 60, 510), 9, OUT);
        let d = r.for_drawing(OUT);
        assert_eq!(
            d.rects(),
            &[DamageRect {
                rect: IRect::new(0, 0, 610, 510),
                rank: 2
            }]
        );
        let between = IRect::new(300, 200, 320, 220);
        assert!(!r.intersects(&between) && d.intersects(&between));
        let (s, n) = d.scissors(OUT);
        assert_eq!((n, s[0]), (1, IRect::new(0, 0, 610, 510)));
        r.add(IRect::new(1900, 1000, 1910, 1010), 0, OUT);
        assert!(r.for_drawing(OUT).is_full());
    }

    #[test]
    fn predict_a_full_redraw_when_scattered_edits_exceed_the_scissor_limit() {
        let mut damage = OutputDamage::new(1000, 1000);
        damage.frame_composed();
        // Four tiny regions can be drawn directly, even this far apart.
        for (x, y) in [(0, 0), (999, 0), (0, 599), (999, 599)] {
            damage.add(IRect::new(x, y, x + 1, y + 1), 0);
        }
        assert!(!damage.current_draw_is_full());
        // Five require a bounding box. Exactly 60% is still a partial redraw.
        damage.add(IRect::new(450, 300, 451, 301), 1);
        assert!(!damage.current_draw_is_full());
        assert!(!damage.current.for_drawing(damage.bounds()).is_full());
        // One more row makes the box 60.1%, despite just six changed pixels.
        damage.add(IRect::new(500, 600, 501, 601), 2);
        assert!(damage.current_draw_is_full());
        assert!(damage.current.for_drawing(damage.bounds()).is_full());
        assert!(!damage.current.is_full(), "prediction must preserve the precise history");
        damage.frame_composed();
        assert!(!damage.current_draw_is_full(), "ignore the last frame's damage");
        assert!(damage.for_age(2).for_drawing(damage.bounds()).is_full());
        damage.add_full();
        assert!(damage.current_draw_is_full());
    }

    #[test]
    fn buffer_age_unions_the_missed_frames() {
        let mut d = OutputDamage::new(1920, 1080);
        assert!(d.for_age(1).is_full());
        d.frame_composed();
        let a = IRect::new(0, 0, 10, 10);
        let b = IRect::new(100, 100, 110, 110);
        d.add(a, 0);
        assert_eq!(d.for_age(1).rects().len(), 1);
        assert!(
            d.for_age(2).is_full(),
            "a buffer two frames old missed the full first frame"
        );
        d.frame_composed();
        d.add(b, 0);
        let r1 = d.for_age(1);
        assert_eq!(r1.rects().len(), 1);
        assert_eq!(r1.rects()[0].rect, b);
        let r2 = d.for_age(2);
        assert_eq!(r2.rects().len(), 2);
        assert!(r2.intersects(&a) && r2.intersects(&b));
        assert!(d.for_age(0).is_full());
        assert!(d.for_age(3).is_full());
    }

    #[test]
    fn a_target_as_old_as_the_history_reaches_is_partial_and_an_older_one_is_full() {
        let mut d = OutputDamage::new(1920, 1080);
        d.frame_composed();
        for _ in 0..DAMAGE_HISTORY + 1 {
            d.add(IRect::new(40, 40, 60, 50), 0);
            d.frame_composed();
        }
        d.add(IRect::new(40, 40, 60, 50), 0);
        let oldest = d.for_age(DAMAGE_HISTORY as u8 + 1);
        assert!(!oldest.is_full());
        assert_eq!(
            oldest.bounding_box(IRect::from_size(1920, 1080)),
            IRect::new(40, 40, 60, 50)
        );
        assert!(d.for_age(DAMAGE_HISTORY as u8 + 2).is_full());
    }

    #[test]
    fn no_damage_stays_empty_across_frames() {
        let mut d = OutputDamage::new(100, 100);
        d.frame_composed();
        d.frame_composed();
        assert!(d.current.is_empty());
        assert!(d.for_age(1).is_empty());
        assert!(d.for_age(2).is_empty() || d.for_age(2).is_full());
    }
}
