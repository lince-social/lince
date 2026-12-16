//! Shared by the instrumented driver and its deterministic CI regression.
//! The input clock never waits for Content or Stage. Playback may drop a
//! scheduled sample while the real Next step owns the visible position.

pub struct Schedule {
    pub warm: usize,
    pub frames: usize,
    samples: usize,
    phase: usize,
}

impl Schedule {
    pub fn new(samples: usize, short: bool) -> Self {
        let (warm, frames) = if short { (30, 120) } else { (600, 3600) };
        // Include the end of long timelines in the short rehearsal too.
        let phase = if short { samples.saturating_sub(warm + 8) } else { 0 };
        Self { warm, frames, samples, phase }
    }

    /// One complete pass returns to the exact starting sample. Preserve the
    /// original phase, frame count and every measured input offset.
    pub fn warm_scene_cycle(&mut self) {
        self.warm += self.samples;
    }

    pub fn slot(&mut self, index: usize) -> (bool, usize) {
        let press = |i: usize| i >= self.warm && (i - self.warm) % 30 == 15;
        // Leave a real next sample for the button, including at wraparound.
        if press(index + 1) && (index + self.phase) % self.samples == self.samples - 1 {
            self.phase += 1;
        }
        (press(index), (index + self.phase) % self.samples)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Update {
    Hold,
    ShowLivePose,
    Advance,
}

#[derive(Default)]
pub struct Playback {
    /// First live pose after a native activation. The 50 Hz controller runs
    /// independently. A previously displayed pose cannot earn a new receipt.
    live_pose: usize,
    pub held: usize,
}

impl Playback {
    pub fn can_paint(&self, count: usize, live: bool) -> bool {
        !live || self.live_pose == count
    }

    pub fn update(
        &mut self,
        issued: usize,
        activations: &[[u64; 5]],
        presented_turn: u64,
        fresh_pose: bool,
    ) -> Update {
        // A post can reach Content before its pointer events, or an old
        // post can arrive after a newer activation. Neither may move the
        // slider. Never synthesize a click, retry it, or change its deadline.
        if activations.len() == issued {
            let Some(&[_, requested, drawn, turn, paint]) = activations.last() else {
                return Update::Advance;
            };
            if fresh_pose && self.live_pose < issued {
                self.live_pose = issued;
                return Update::ShowLivePose;
            }
            if requested == drawn && turn != 0 && paint != 0 && presented_turn >= turn {
                return Update::Advance;
            }
        }
        self.held += 1;
        Update::Hold
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_fourth_swing_press_survives_the_end_stop_and_wrap() {
        let mut clock = Schedule::new(100, true);
        let mut playback = Playback::default();
        let mut issued = Vec::new();
        let mut actual = Vec::new();
        let mut position = 0;
        let mut visible = 0;
        let mut reached_last = false;
        for tick in 0..clock.warm + clock.frames {
            let (press, sample) = clock.slot(tick);
            if press {
                issued.push(tick);
            } else if playback.update(issued.len(), &actual, visible, false) == Update::Advance {
                position = sample;
            }
            if tick == 137 {
                // The observed Stage delay was 37 ms. Scheduled playback
                // has reached 99, where Next step would have no effect.
                assert_eq!((sample, position), (99, 96));
            }
            if (press && tick < 135) || tick == 137 {
                assert!(position < 99);
                position += 1;
                let turn = tick as u64 + 1;
                actual.push([turn, position as u64, position as u64, turn, turn]);
                if tick < 135 {
                    visible = turn;
                }
            }
            if tick == 139 {
                assert_eq!(position, 97);
                visible = 138;
            }
            if tick == 140 {
                assert_eq!(position, 2);
            }
            reached_last |= position == 99;
        }
        assert!(reached_last);
        assert_eq!(issued, [45, 75, 105, 135]);
        assert_eq!(actual.iter().map(|a| a[2]).collect::<Vec<_>>(), [7, 37, 67, 97]);
        assert_eq!(playback.held, 4);
    }

    #[test]
    fn live_activation_requires_a_fresh_pose_and_a_presented_scene() {
        let mut playback = Playback::default();
        let mut presses = [[1, 7, 0, 0, 0]];
        assert_eq!(playback.update(1, &[], 25, true), Update::Hold);
        assert_eq!(playback.update(0, &presses, 25, true), Update::Hold);
        assert!(!playback.can_paint(1, true));
        assert_eq!(playback.update(1, &presses, 25, true), Update::ShowLivePose);
        assert!(playback.can_paint(1, true));
        assert_eq!(playback.update(1, &presses, 25, true), Update::Hold);
        presses[0] = [1, 7, 7, 26, 2];
        assert_eq!(playback.update(1, &presses, 25, true), Update::Hold);
        assert_eq!(playback.update(1, &presses, 26, true), Update::Advance);
        presses[0][2] = 8;
        assert_eq!(playback.update(1, &presses, 27, true), Update::Hold);
    }

    #[test]
    fn software_visit_warms_both_scenes_without_changing_the_test() {
        let mut original = Schedule::new(270, true);
        let mut warm = Schedule::new(270, true);
        warm.warm_scene_cycle();
        assert_eq!((warm.warm, warm.frames), (300, 120));
        let mut seen = [false; 270];
        for i in 0..270 {
            let (press, sample) = warm.slot(i);
            assert!(!press);
            seen[sample] = true;
        }
        assert!(seen.into_iter().all(|s| s));
        let mut clicks = Vec::new();
        for i in 0..original.warm + original.frames {
            let pair = warm.slot(i + 270);
            assert_eq!(pair, original.slot(i));
            if pair.0 {
                clicks.push(i + 270 - warm.warm);
            }
        }
        assert_eq!(clicks, [15, 45, 75, 105]);
    }

    #[test]
    fn all_120_presses_stay_at_the_original_slots() {
        for samples in 3..=241 {
            let mut clock = Schedule::new(samples, false);
            assert_eq!((clock.warm, clock.frames), (600, 3600));
            let mut count = 0;
            let mut previous = 0;
            for tick in 0..clock.warm + clock.frames {
                let (press, sample) = clock.slot(tick);
                if press {
                    assert_eq!(tick, 615 + count * 30);
                    assert!(previous < samples - 1);
                    count += 1;
                }
                previous = sample;
            }
            assert_eq!(count, 120);
        }
    }
}
