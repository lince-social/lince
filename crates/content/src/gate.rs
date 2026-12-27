use crate::rows::{NIL, NodeIdx};
use crate::world::World;
use lince_wire::{ItemId, NodeRef, ShellRequest};

#[derive(Debug, Default)]
pub struct Gate {
    allow: Option<Vec<(ItemId, Option<NodeIdx>)>>,
    popups: Vec<(ItemId, NodeIdx, ItemId)>,
    reached: Vec<ItemId>,
    sent: Option<Vec<(ItemId, Option<NodeRef>)>>,
}

impl World {
    pub fn gate(&mut self, allow: Option<Vec<(ItemId, Option<NodeIdx>)>>) {
        if self.gate.allow == allow {
            return;
        }
        self.invalidate_crossings();
        self.gate.allow = allow;
        self.send_gate();
        if let Some((_, f)) = self.focus
            && !self.gate_allows(f)
        {
            self.set_focus(None);
        }
    }

    pub fn gated(&self) -> bool {
        self.gate.allow.is_some()
    }

    pub fn gate_allows(&self, n: NodeIdx) -> bool {
        if self.gate.allow.is_none() {
            return true;
        }
        self.rows.is_live(n)
            && (self.rows.handlers.get(&n).is_some_and(|h| h.navigates) || self.gate_lists(n))
    }

    pub fn gate_lists(&self, n: NodeIdx) -> bool {
        let Some(allow) = &self.gate.allow else {
            return true;
        };
        if !self.rows.is_live(n) {
            return false;
        }
        let item = self.rows.item[n as usize];
        self.gate.reached.contains(&item)
            || allow
                .iter()
                .any(|&(i, node)| i == item && node.is_none_or(|a| self.inside(n, a)))
    }

    pub fn set_navigates(&mut self, n: NodeIdx, on: bool) {
        let h = self.rows.handlers.entry(n).or_default();
        if h.navigates != on {
            h.navigates = on;
            self.hit_dirty.insert(self.rows.item[n as usize]);
        }
    }

    pub fn on_hover(&mut self, n: NodeIdx, f: impl Fn(&mut World, NodeIdx, bool) + 'static) {
        self.rows.handlers.entry(n).or_default().hover = Some(std::rc::Rc::new(f));
        self.hit_dirty.insert(self.rows.item[n as usize]);
    }

    fn inside(&self, mut n: NodeIdx, a: NodeIdx) -> bool {
        loop {
            if n == a {
                return true;
            }
            let p = self.rows.parent[n as usize];
            if p == NIL {
                return false;
            }
            n = p;
        }
    }

    pub(crate) fn gate_popup_opened(&mut self, popup: ItemId, anchor: NodeIdx) {
        self.gate.popups.retain(|p| p.0 != popup);
        self.gate
            .popups
            .push((popup, anchor, self.rows.item[anchor as usize]));
        if self.gated() {
            self.send_gate();
        }
    }

    pub(crate) fn gate_popup_closed(&mut self, popup: ItemId) {
        let before = self.gate.popups.len();
        self.gate.popups.retain(|p| p.0 != popup);
        if self.gate.popups.len() != before && self.gated() {
            self.send_gate();
        }
    }

    fn send_gate(&mut self) {
        self.gate.reached.clear();
        let list = match &self.gate.allow {
            None => None,
            Some(allow) => {
                let mut list: Vec<(ItemId, Option<NodeRef>)> =
                    allow.iter().map(|&(i, n)| (i, n.map(NodeRef))).collect();
                for i in 0..self.gate.popups.len() {
                    let (popup, anchor, anchor_item) = self.gate.popups[i];
                    if self.rows.is_live(anchor)
                        && self.rows.item[anchor as usize] == anchor_item
                        && self.gate_lists(anchor)
                    {
                        self.gate.reached.push(popup);
                        list.push((popup, None));
                    }
                }
                Some(list)
            }
        };
        if self.gate.sent != list {
            self.gate.sent = list.clone();
            self.shell.push(ShellRequest::Gate { allow: list });
        }
    }
}
