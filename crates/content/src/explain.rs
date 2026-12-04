//! The influence report of one element (`05z` §3, R44): for each Area of Influence of its
//! workspace, whether the Area acts on the element and, if not, the first reason.
//!
//! Dynamics evaluates; Content only asks and keeps the newest answer per element. An element is
//! named by its item: the Stage knows its placement ([`ShellRequest::Explain`]) and Dynamics
//! answers Content itself (`DynContentEvent::Influence`), with no lines for an element that is no
//! body. Nothing is asked until a component calls [`World::explain`], and nothing repeats by itself: a
//! component asks again when what it shows may have changed (the report of the Insight components does, for
//! its one subject, while it shows).

use crate::reactive::{RtExt, SignalId};
use crate::world::World;
use lince_wire::{ItemId, ShellRequest};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

pub use lince_wire::dynamics::{AreaId, Influence, InfluenceLine};

/// One element's report: the query that asks for the newest, and the last answer.
struct Asked {
    query: u32,
    lines: Option<Rc<[InfluenceLine]>>,
}

#[derive(Default)]
struct Inner {
    /// Marked at every answer; made the first time a report is read.
    sig: Option<SignalId>,
    next: u32,
    asked: FxHashMap<ItemId, Asked>,
}

/// The reports asked for (`World::ext`): one entry per element a component asked about, gone with the
/// element.
#[derive(Default)]
pub struct Reports {
    inner: RefCell<Inner>,
}

impl std::fmt::Debug for Reports {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reports")
            .field("asked", &self.inner.borrow().asked.len())
            .finish()
    }
}

impl World {
    fn reports(&mut self) -> Rc<Reports> {
        match self.ext::<Reports>() {
            Some(r) => r,
            None => {
                let r = Rc::new(Reports::default());
                self.set_ext(r.clone());
                r
            }
        }
    }

    /// Asks Dynamics for the influence report of element `item`, again if it was asked before. The
    /// answer is read with [`World::influence`]; until it comes the last answer stays. Reports of
    /// elements that no longer exist are let go here.
    pub fn explain(&mut self, item: ItemId) {
        let reports = self.reports();
        let query = {
            let mut inner = reports.inner.borrow_mut();
            let items = &self.items;
            inner
                .asked
                .retain(|i, _| *i == item || items.contains_key(i));
            inner.next = inner.next.wrapping_add(1);
            let query = inner.next;
            inner
                .asked
                .entry(item)
                .or_insert(Asked { query, lines: None })
                .query = query;
            query
        };
        self.shell.push(ShellRequest::Explain { item, query });
    }

    /// The newest influence report of element `item`, tracked: one line per Area of its
    /// workspace's world, in the order Dynamics checks them; no lines for an element that is no
    /// body. `None` before the first answer, and for an element never asked about
    /// ([`World::explain`]).
    pub fn influence(&mut self, item: ItemId) -> Option<Rc<[InfluenceLine]>> {
        let reports = self.reports();
        let sig = reports.inner.borrow().sig;
        let sig = match sig {
            Some(s) => s,
            None => {
                let root = self.rt.root();
                let s = self.within(root, |w| w.signal(())).id;
                reports.inner.borrow_mut().sig = Some(s);
                s
            }
        };
        self.track_signal(sig);
        reports
            .inner
            .borrow()
            .asked
            .get(&item)
            .and_then(|a| a.lines.clone())
    }

    /// Dynamics answered query `query` (`DynContentEvent::Influence`). An answer to a query that
    /// was asked again since is dropped: the newer one follows.
    pub fn influence_answer(&mut self, query: u32, lines: Box<[InfluenceLine]>) {
        let Some(reports) = self.ext::<Reports>() else {
            return;
        };
        let sig = {
            let mut inner = reports.inner.borrow_mut();
            let Some(asked) = inner.asked.values_mut().find(|a| a.query == query) else {
                return;
            };
            if asked.lines.as_deref() == Some(&*lines) {
                return;
            }
            asked.lines = Some(Rc::from(lines));
            inner.sig
        };
        if let Some(s) = sig {
            self.notify(s);
        }
    }

    /// The owner item and the owner's key of Area `area`, once the Stage has named it
    /// (`UiEvent::AreaOf`): what a report shows instead of the number.
    pub fn area_owner(&self, area: AreaId) -> Option<(ItemId, u32)> {
        self.placed.iter().find_map(|(owner, o)| {
            o.areas
                .iter()
                .find(|(_, named)| named.1 == area)
                .map(|(key, _)| (*owner, *key))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(area: AreaId, influence: Influence) -> InfluenceLine {
        InfluenceLine {
            area,
            influence,
            inside: true,
        }
    }

    #[test]
    fn a_report_is_asked_through_the_stage_and_the_newest_answer_is_kept() {
        let mut w = crate::world::tests::world();
        assert_eq!(w.influence(7), None, "never asked");
        w.explain(7);
        let asked = |w: &World| {
            w.shell
                .iter()
                .filter_map(|r| {
                    if let ShellRequest::Explain { item, query } = r {
                        Some((*item, *query))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(asked(&w), vec![(7, 1)]);
        assert_eq!(w.influence(7), None, "no answer yet");
        w.influence_answer(1, vec![line(3, Influence::Active)].into());
        assert_eq!(
            w.influence(7).as_deref(),
            Some(&[line(3, Influence::Active)][..])
        );
        w.explain(7);
        assert_eq!(asked(&w), vec![(7, 1), (7, 2)]);
        w.influence_answer(1, Box::default());
        assert_eq!(w.influence(7).map(|l| l.len()), Some(1));
        w.influence_answer(2, vec![line(3, Influence::OutOfReach)].into());
        assert_eq!(
            w.influence(7).as_deref(),
            Some(&[line(3, Influence::OutOfReach)][..])
        );
        w.explain(9);
        w.influence_answer(3, Box::default());
        assert_eq!(w.influence(9).map(|l| l.len()), Some(0));
    }

    #[test]
    fn an_area_is_named_by_its_owner_once_the_stage_names_it() {
        let mut w = crate::world::tests::world();
        assert_eq!(w.area_owner(40), None);
        w.area_of(5, 2, 1, 40);
        assert_eq!(w.area_owner(40), Some((5, 2)));
    }
}
