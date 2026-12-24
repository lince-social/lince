use lince_wire::HitMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct ItemHits {
    maps: [Option<(Arc<HitMap>, u64)>; 2],
}

impl ItemHits {
    pub fn push(&mut self, map: Arc<HitMap>, turn: u64) -> Option<Arc<HitMap>> {
        let dropped = self.maps[1].take().map(|(m, _)| m);
        self.maps[1] = self.maps[0].take();
        self.maps[0] = Some((map, turn));
        dropped
    }

    pub fn for_flipped(&self, flipped_turn: u64) -> Option<&Arc<HitMap>> {
        for (m, turn) in self.maps.iter().flatten() {
            if *turn <= flipped_turn {
                return Some(m);
            }
        }
        self.maps.iter().flatten().last().map(|(m, _)| m)
    }

    pub fn drop_older_than(&mut self, min_flipped_turn: u64) -> Option<Arc<HitMap>> {
        match (&self.maps[0], &self.maps[1]) {
            (Some((_, newest)), Some(_)) if *newest <= min_flipped_turn => {
                self.maps[1].take().map(|(m, _)| m)
            }
            _ => None,
        }
    }

    pub fn versions(&self) -> Vec<(u64, Arc<HitMap>)> {
        self.maps
            .iter()
            .flatten()
            .map(|(m, t)| (*t, m.clone()))
            .collect()
    }

    pub fn newest(&self) -> Option<&Arc<HitMap>> {
        self.maps[0].as_ref().map(|(m, _)| m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::{CursorShape, HitRegion, NodeRef, hit_flags};

    fn map(gen_: u32) -> Arc<HitMap> {
        Arc::new(HitMap::new(vec![HitRegion::rect(
            [0.0, 0.0, 100.0, 20.0],
            NodeRef(5),
            gen_,
            hit_flags::CLICK,
            CursorShape::Default,
        )]))
    }

    fn gen_at(m: &HitMap) -> u32 {
        m.lookup([10.0, 10.0], |_, p| Some(p), |_, _| true)
            .map(|(i, _)| m.regions()[i].bind_gen)
            .unwrap_or(0)
    }

    #[test]
    fn a_press_is_tested_against_the_map_that_reached_the_screen() {
        let mut h = ItemHits::default();
        assert!(h.push(map(1), 1).is_none());
        assert!(h.push(map(2), 2).is_none());
        assert_eq!(
            gen_at(h.for_flipped(1).expect("map")),
            1,
            "turn 2 has not flipped: the user sees turn 1"
        );
        assert_eq!(gen_at(h.for_flipped(2).expect("map")), 2);
        assert_eq!(
            gen_at(h.for_flipped(0).expect("map")),
            1,
            "nothing flipped yet: the oldest kept"
        );
        assert!(
            h.drop_older_than(1).is_none(),
            "an output still shows turn 1"
        );
        assert_eq!(h.drop_older_than(2).map(|m| gen_at(&m)), Some(1));
        assert_eq!(
            h.push(map(3), 3).map(|m| gen_at(&m)),
            None,
            "the older map already went back"
        );
    }

    #[test]
    fn f3_holds_over_every_interleaving_of_a_rebinding_a_flip_and_a_press() {
        let steps = ['T', 'F', 'P', 'C'];
        fn go(o: &mut Vec<char>, rest: &mut Vec<char>, all: &mut Vec<Vec<char>>) {
            if rest.is_empty() {
                all.push(o.clone());
                return;
            }
            for i in 0..rest.len() {
                let c = rest.remove(i);
                o.push(c);
                go(o, rest, all);
                o.pop();
                rest.insert(i, c);
            }
        }
        let mut orders = Vec::new();
        go(&mut Vec::new(), &mut steps.to_vec(), &mut orders);
        let pos = |o: &[char], c: char| o.iter().position(|&x| x == c).expect("step");
        let mut checked = 0;
        for o in orders
            .iter()
            .filter(|o| pos(o, 'F') > pos(o, 'T') && pos(o, 'C') > pos(o, 'P'))
        {
            let mut h = ItemHits::default();
            h.push(map(1), 1);
            let mut flipped = 1;
            let mut content_gen = 1;
            let mut press_gen = None;
            let mut seen_gen = None;
            let mut acted_on = None;
            for &s in o {
                match s {
                    'T' => {
                        content_gen = 2;
                        h.push(map(2), 2);
                    }
                    'F' => flipped = 2,
                    'P' => {
                        seen_gen = Some(if flipped >= 2 { 2 } else { 1 });
                        press_gen = Some(gen_at(h.for_flipped(flipped).expect("map")));
                    }
                    'C' => {
                        let g = press_gen.expect("pressed");
                        if g == content_gen {
                            acted_on = Some(g);
                        }
                    }
                    _ => unreachable!(),
                }
            }
            match acted_on {
                Some(g) => assert_eq!(
                    Some(g),
                    seen_gen,
                    "{o:?}: acted on a control the user did not see"
                ),
                None => assert_eq!(
                    seen_gen,
                    Some(1),
                    "{o:?}: only a press on a control since rebound is dropped"
                ),
            }
            checked += 1;
        }
        assert_eq!(checked, 6);
    }
}
