//! Held-back geometry (design: `04c` C12.3 "which geometry"; `05d` §8): a press acts on what
//! the user saw. Changes the Stage itself applies to hit geometry between flips — a placement it
//! moves or resizes, a scroll offset, a camera — are recorded per output with their old values,
//! and press resolution on that output reads the old value until the frame that shows the change
//! flips there. The two hit maps per item (C12.3 "which map", [`super::hits`]) cover what Content
//! changes; this covers what the Stage changes.
//!
//! A change is tagged with the Stage's frame serial when it is applied (the newest composed
//! frame): a frame composed later carries it, so it is on screen once a frame with a greater
//! serial flips. Each output keeps a few epochs, one per serial with changes, each holding the
//! first old value of every key changed in it; a flip drops the epochs it shows; a lookup takes
//! the oldest epoch that has the key, whose value is what the flipped frame showed.

use crate::shell::placements::{Pose, Row};
use crate::shell::view::FlatCamera;
use std::collections::{HashMap, VecDeque};

/// What changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeldKey {
    /// A placement's pose and box.
    Row(Row),
    /// The offset of a Stage-owned scroller, by its inner slot.
    Scroll(u32),
    /// A view's camera.
    Camera(u32),
    /// The workspace a view shows (DS-54): until the frame that shows a switch flips, a press on
    /// that view acts on nothing the old workspace held.
    ViewWorkspace(u32),
}

/// Its value before the change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeldOld {
    Row { pose: Pose, half: [f32; 3] },
    Scroll([f32; 2]),
    Camera(FlatCamera),
    Workspace(u8),
}

/// Epochs an output keeps before the newest absorbs later changes (an output that stopped
/// flipping, which nobody presses on, must not grow without bound).
const MAX_EPOCHS: usize = 8;

/// One output's held-back values.
#[derive(Debug, Default)]
pub struct HeldBack {
    /// `(serial when applied, first old value per key)`, oldest first.
    epochs: VecDeque<(u64, HashMap<HeldKey, HeldOld>)>,
    spare: Vec<HashMap<HeldKey, HeldOld>>,
}

impl HeldBack {
    /// A change applied while `serial` was the newest composed frame: keeps `old` unless the key
    /// already changed in this epoch.
    pub fn record(&mut self, serial: u64, key: HeldKey, old: HeldOld) {
        let fresh = self.epochs.back().is_none_or(|(s, _)| *s < serial);
        if fresh && self.epochs.len() < MAX_EPOCHS {
            let map = self.spare.pop().unwrap_or_default();
            self.epochs.push_back((serial, map));
        } else if fresh && let Some(last) = self.epochs.back_mut() {
            // Over the cap: the newest epoch takes it and the later serial.
            last.0 = serial;
        }
        if let Some((_, map)) = self.epochs.back_mut() {
            map.entry(key).or_insert(old);
        }
    }

    /// Frame `serial` flipped on this output: what was applied before it was composed is on
    /// screen.
    pub fn flipped(&mut self, serial: u64) {
        while self.epochs.front().is_some_and(|(s, _)| *s < serial) {
            if let Some((_, mut map)) = self.epochs.pop_front() {
                map.clear();
                self.spare.push(map);
            }
        }
    }

    /// The value the screen shows for `key`, when it differs from the current one.
    pub fn get(&self, key: HeldKey) -> Option<HeldOld> {
        self.epochs.iter().find_map(|(_, m)| m.get(&key).copied())
    }

    /// Whether anything is held back.
    pub fn is_empty(&self) -> bool {
        self.epochs.iter().all(|(_, m)| m.is_empty())
    }

    /// Whether any scroll offset is held back (the press path skips the walk up the nodes
    /// otherwise).
    pub fn has_scrolls(&self) -> bool {
        self.epochs.iter().any(|(_, m)| m.keys().any(|k| matches!(k, HeldKey::Scroll(_))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64) -> HeldOld {
        HeldOld::Row { pose: Pose::flat(x, 0.0), half: [1.0, 1.0, 0.0] }
    }

    #[test]
    fn a_change_is_held_back_until_a_frame_composed_after_it_flips() {
        let mut h = HeldBack::default();
        // Frame 10 is the newest composed; the row moves from 0 (shown) to 5, then to 9.
        h.record(10, HeldKey::Row(1), at(0.0));
        h.record(10, HeldKey::Row(1), at(5.0));
        assert_eq!(h.get(HeldKey::Row(1)), Some(at(0.0)), "the first old value of the epoch");
        // Frame 10 flips: it was composed before the move.
        h.flipped(10);
        assert_eq!(h.get(HeldKey::Row(1)), Some(at(0.0)));
        // Frame 11 (composed after the move) is built; the row moves again before it flips.
        h.record(11, HeldKey::Row(1), at(9.0));
        assert_eq!(h.get(HeldKey::Row(1)), Some(at(0.0)), "still what frame 10 shows");
        h.flipped(11);
        assert_eq!(h.get(HeldKey::Row(1)), Some(at(9.0)), "frame 11 shows 9, the value before the last move");
        h.flipped(12);
        assert_eq!(h.get(HeldKey::Row(1)), None);
        assert!(h.is_empty());
    }

    #[test]
    fn epochs_are_bounded_when_frames_stop_flipping() {
        let mut h = HeldBack::default();
        for s in 0..100 {
            h.record(s, HeldKey::Scroll(7), HeldOld::Scroll([s as f32, 0.0]));
        }
        assert!(h.epochs.len() <= MAX_EPOCHS);
        assert_eq!(h.get(HeldKey::Scroll(7)), Some(HeldOld::Scroll([0.0, 0.0])), "the oldest value survives");
        assert!(h.has_scrolls());
        h.flipped(1000);
        assert!(h.is_empty() && !h.has_scrolls());
    }
}
