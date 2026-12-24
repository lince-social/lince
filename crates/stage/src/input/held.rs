use crate::shell::placements::{Pose, Row};
use crate::shell::view::FlatCamera;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeldKey {
    Row(Row),
    Scroll(u32),
    Camera(u32),
    ViewWorkspace(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HeldOld {
    Row { pose: Pose, half: [f32; 3] },
    Scroll([f32; 2]),
    Camera(FlatCamera),
    Workspace(u8),
}

const MAX_EPOCHS: usize = 8;

#[derive(Debug, Default)]
pub struct HeldBack {
    epochs: VecDeque<(u64, HashMap<HeldKey, HeldOld>)>,
    spare: Vec<HashMap<HeldKey, HeldOld>>,
}

impl HeldBack {
    pub fn record(&mut self, serial: u64, key: HeldKey, old: HeldOld) {
        let fresh = self.epochs.back().is_none_or(|(s, _)| *s < serial);
        if fresh && self.epochs.len() < MAX_EPOCHS {
            let map = self.spare.pop().unwrap_or_default();
            self.epochs.push_back((serial, map));
        } else if fresh && let Some(last) = self.epochs.back_mut() {
            last.0 = serial;
        }
        if let Some((_, map)) = self.epochs.back_mut() {
            map.entry(key).or_insert(old);
        }
    }

    pub fn flipped(&mut self, serial: u64) {
        while self.epochs.front().is_some_and(|(s, _)| *s < serial) {
            if let Some((_, mut map)) = self.epochs.pop_front() {
                map.clear();
                self.spare.push(map);
            }
        }
    }

    pub fn get(&self, key: HeldKey) -> Option<HeldOld> {
        self.epochs.iter().find_map(|(_, m)| m.get(&key).copied())
    }

    pub fn is_empty(&self) -> bool {
        self.epochs.iter().all(|(_, m)| m.is_empty())
    }

    pub fn has_scrolls(&self) -> bool {
        self.epochs
            .iter()
            .any(|(_, m)| m.keys().any(|k| matches!(k, HeldKey::Scroll(_))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64) -> HeldOld {
        HeldOld::Row {
            pose: Pose::flat(x, 0.0),
            half: [1.0, 1.0, 0.0],
        }
    }

    #[test]
    fn a_change_is_held_back_until_a_frame_composed_after_it_flips() {
        let mut h = HeldBack::default();
        h.record(10, HeldKey::Row(1), at(0.0));
        h.record(10, HeldKey::Row(1), at(5.0));
        assert_eq!(
            h.get(HeldKey::Row(1)),
            Some(at(0.0)),
            "the first old value of the epoch"
        );
        h.flipped(10);
        assert_eq!(h.get(HeldKey::Row(1)), Some(at(0.0)));
        h.record(11, HeldKey::Row(1), at(9.0));
        assert_eq!(
            h.get(HeldKey::Row(1)),
            Some(at(0.0)),
            "still what frame 10 shows"
        );
        h.flipped(11);
        assert_eq!(
            h.get(HeldKey::Row(1)),
            Some(at(9.0)),
            "frame 11 shows 9, the value before the last move"
        );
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
        assert_eq!(
            h.get(HeldKey::Scroll(7)),
            Some(HeldOld::Scroll([0.0, 0.0])),
            "the oldest value survives"
        );
        assert!(h.has_scrolls());
        h.flipped(1000);
        assert!(h.is_empty() && !h.has_scrolls());
    }
}
