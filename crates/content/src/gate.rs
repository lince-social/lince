//! The tutorial's Assisted gating as Content keeps it (TU26–TU28; stage DS-52).
//!
//! While a lesson's step waits in Assisted mode, the workspace components gate the input
//! ([`World::gate`]): only the elements they list take presses — a listed element with a node
//! only on that node — and, on any element, a control that only navigates
//! ([`World::set_navigates`], published as `hit_flags::NAVIGATE`). The Stage swallows every other
//! press, keeps `Tab` between elements to the listed ones and clears the keyboard focus of an
//! unlisted element. Content keeps its own side of the rule, which the Stage cannot see: `Tab`
//! inside an element visits only the controls the gate allows, and Content's focus leaves a
//! control it does not; assistive technology cannot click, focus or type into such a control; and
//! the keys an element's root takes when nothing in it is focused reach it only when the whole
//! element is listed. A popup opened from a control the list allows (a dropdown's menu, when the
//! step points at the dropdown) is listed with it while it is open.

use crate::rows::{NIL, NodeIdx};
use crate::world::World;
use lince_wire::{ItemId, NodeRef, ShellRequest};

/// The gate a component asked for, the popups it may reach, and what the Stage was last told.
#[derive(Debug, Default)]
pub struct Gate {
    /// What the component listed; `Some` while the gate holds.
    allow: Option<Vec<(ItemId, Option<NodeIdx>)>>,
    /// Open popups, in the order they opened (`World::popup`): (popup, the control that opened
    /// it, that control's item).
    popups: Vec<(ItemId, NodeIdx, ItemId)>,
    /// The popups the list reaches, listed whole while the gate holds.
    reached: Vec<ItemId>,
    /// The list the Stage was last sent; `None`: no gate.
    sent: Option<Vec<(ItemId, Option<NodeRef>)>>,
}

impl World {
    /// The tutorial's Assisted gating (TU26–TU28; stage DS-52): while `Some`, only the listed
    /// elements take input — a listed element with a node only on that node and what lies inside
    /// it — and, on any element, the controls marked with [`World::set_navigates`]; `None` lifts
    /// it. A popup opened from an allowed control is listed with it while it is open. The Stage
    /// is told (`ShellRequest::Gate`) only when what it enforces changes, so a component may call this
    /// at the end of every turn. Content's keyboard focus leaves a control the gate does not
    /// allow.
    pub fn gate(&mut self, allow: Option<Vec<(ItemId, Option<NodeIdx>)>>) {
        if self.gate.allow == allow {
            return;
        }
        self.gate.allow = allow;
        self.send_gate();
        if let Some((_, f)) = self.focus
            && !self.gate_allows(f)
        {
            self.set_focus(None);
        }
    }

    /// Whether the tutorial's gate holds.
    pub fn gated(&self) -> bool {
        self.gate.allow.is_some()
    }

    /// Whether control `n` may act now: always while no gate holds; under the gate, when it only
    /// navigates or when the list allows it ([`World::gate_lists`]).
    pub fn gate_allows(&self, n: NodeIdx) -> bool {
        if self.gate.allow.is_none() {
            return true;
        }
        self.rows.is_live(n)
            && (self.rows.handlers.get(&n).is_some_and(|h| h.navigates) || self.gate_lists(n))
    }

    /// Whether the gate's list allows node `n` (always while no gate holds): its element is
    /// listed whole or is a popup the list reaches, or `n` is the listed node of its element or
    /// lies inside it. Navigation does not count here.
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

    /// Marks control `n` as one that only navigates — the camera, a zoom, opening edit mode or one
    /// of its tabs, following a link: it stays usable on any element while the tutorial's gate
    /// holds (`hit_flags::NAVIGATE`, TU26).
    pub fn set_navigates(&mut self, n: NodeIdx, on: bool) {
        let h = self.rows.handlers.entry(n).or_default();
        if h.navigates != on {
            h.navigates = on;
            self.hit_dirty.insert(self.rows.item[n as usize]);
        }
    }

    /// Runs `f` when the pointer enters (`true`) and leaves (`false`) `n` (a hover highlight):
    /// its region asks the Stage for exactly those two moments, nothing per motion.
    pub fn on_hover(&mut self, n: NodeIdx, f: impl Fn(&mut World, NodeIdx, bool) + 'static) {
        self.rows.handlers.entry(n).or_default().hover = Some(std::rc::Rc::new(f));
        self.hit_dirty.insert(self.rows.item[n as usize]);
    }

    /// Whether `n` is `a` or lies inside it.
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

    /// Popup `popup` opened from control `anchor` (`World::popup`).
    pub(crate) fn gate_popup_opened(&mut self, popup: ItemId, anchor: NodeIdx) {
        self.gate.popups.retain(|p| p.0 != popup);
        self.gate
            .popups
            .push((popup, anchor, self.rows.item[anchor as usize]));
        if self.gated() {
            self.send_gate();
        }
    }

    /// Popup `popup` closed, or the element went.
    pub(crate) fn gate_popup_closed(&mut self, popup: ItemId) {
        let before = self.gate.popups.len();
        self.gate.popups.retain(|p| p.0 != popup);
        if self.gate.popups.len() != before && self.gated() {
            self.send_gate();
        }
    }

    /// Works out the popups the list reaches and tells the Stage the list, if it changed.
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
