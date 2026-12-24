use std::rc::Rc;

use crate::rows::NodeIdx;
use crate::vocab::ItemId;
use crate::world::World;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Held {
    Begin { point: [f32; 2] },
    Move { travel: [f32; 2] },
    End { released: bool },
}

pub type HeldFn = Rc<dyn Fn(&mut World, NodeIdx, Held)>;

#[derive(Clone, Copy, Debug)]
pub(crate) struct HeldPress {
    item: ItemId,
    node: NodeIdx,
    from: Option<[f32; 2]>,
    travel: [f32; 2],
}

impl World {
    pub fn on_held(&mut self, node: NodeIdx, hear: HeldFn) {
        self.rows.handlers.entry(node).or_default().held = Some(hear);
        self.hit_dirty.insert(self.rows.item[node as usize]);
    }

    fn held_fn(&self, n: NodeIdx) -> Option<HeldFn> {
        if !self.rows.is_live(n) {
            return None;
        }
        self.rows.handlers.get(&n).and_then(|h| h.held.clone())
    }

    pub(crate) fn held_press(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        self.held_end(false);
        let Some(hear) = self.held_fn(n) else {
            return;
        };
        let from = self.region_of(n).filter(|r| r.1 == 0).map(|_| local);
        self.drags.held = Some(HeldPress {
            item,
            node: n,
            from,
            travel: [0.0, 0.0],
        });
        let point = self.node_local(n, local);
        hear(self, n, Held::Begin { point });
    }

    pub(crate) fn held_motion(&mut self, item: ItemId, n: NodeIdx, local: [f32; 2]) {
        let Some(mut p) = self.drags.held else {
            return;
        };
        if (p.item, p.node) != (item, n) {
            return;
        }
        let Some(from) = p.from else {
            p.from = Some(local);
            self.drags.held = Some(p);
            return;
        };
        let travel = [local[0] - from[0], local[1] - from[1]];
        if travel == p.travel {
            return;
        }
        p.travel = travel;
        self.drags.held = Some(p);
        if let Some(hear) = self.held_fn(n) {
            hear(self, n, Held::Move { travel });
        }
    }

    pub(crate) fn held_end(&mut self, released: bool) {
        let Some(p) = self.drags.held.take() else {
            return;
        };
        if let Some(hear) = self.held_fn(p.node) {
            hear(self, p.node, Held::End { released });
        }
    }
}
