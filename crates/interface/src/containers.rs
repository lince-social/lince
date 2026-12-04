//! Containers of placed items on the Program's side (the product's `layout/engine.rs`; the
//! Stage's `shell::containers`, stage DS-123; the page: `lince_workspace::layout_container`).
//!
//! The Stage solves a container's layout and places what is inside it; what it needs to know is
//! each item's rules and which item it is inside. Both are kept here, with the item's saved
//! placement, as two settings of it:
//!
//! - [`RULES_KEY`]: the rules as one line (`LayoutRules::to_text`);
//! - [`PARENT_KEY`]: the placement it is inside, by its persistent id.
//!
//! **Restored** when a store item is declared ([`declared`], beside the theme's): its rules go to
//! the Stage at once, and its membership as soon as the item it names is declared too — in
//! either order, so members flow in the order the scene lists them. **Changed** by the Layout
//! panel's container rows through [`Host`]: rules are saved as one action and given to the Stage;
//! "Put inside the item under it" asks the Stage thread which item that is, and what it answers
//! is saved and said in the panel.
//!
//! Only items the store declares take rules (they have a saved placement). Nothing here runs
//! unless an item is declared or the panel acts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use lince_content::world::World;
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_wire::ItemId;
use lince_wire::container::LayoutRules;
use lince_workspace::layout_container::{self as page, Containers};

use crate::adding::Adder;
use crate::desktop_settings::{StageJob, StageSide};

/// A placement's setting that holds its item's layout rules, as text.
pub const RULES_KEY: &str = "layout.rules";
/// A placement's setting that names the placement its item is inside.
pub const PARENT_KEY: &str = "layout.parent";

pub const PUT_INSIDE: &str = "It is inside the item under it now.";
pub const TAKEN_OUT: &str = "It is inside no item now.";
pub const NOTHING_UNDER: &str = "No item lies under its centre.";
pub const NOT_SAVED: &str = "The item under it is not a saved element.";

/// What is kept of one item.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    pid: Pid,
    rules: Option<LayoutRules>,
    /// The placement it is inside.
    parent: Option<Pid>,
}

/// The Program's part of the containers, a World extension.
pub struct Kept {
    /// The way to the Stage thread; `None` until [`install`], and where nothing is shown (tests).
    adder: RefCell<Option<Adder>>,
    items: RefCell<BTreeMap<ItemId, Entry>>,
    by_pid: RefCell<BTreeMap<Pid, ItemId>>,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("containers::Kept")
            .field("items", &self.items.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Kept {
    fn stage(&self, job: StageJob) -> bool {
        self.adder.borrow().as_ref().is_some_and(|a| a.desktop(job))
    }

    /// Gives the Stage `member`'s place inside `container`.
    fn put_inside(&self, member: ItemId, container: ItemId) {
        self.stage(Box::new(move |stage: &mut dyn StageSide| {
            if let Err(why) = stage.layout_parent(member, Some(container)) {
                eprintln!("lince-interface: layout: item {member} was not put inside item {container}: {why}");
            }
        }));
    }
}

/// The Program's one, made at the first call (an item may be declared before [`install`]).
fn kept_of(w: &mut World) -> Rc<Kept> {
    if let Some(k) = w.ext::<Kept>() {
        return k;
    }
    let kept = Rc::new(Kept {
        adder: RefCell::new(None),
        items: RefCell::new(BTreeMap::new()),
        by_pid: RefCell::new(BTreeMap::new()),
    });
    w.set_ext(kept.clone());
    kept
}

/// The rules a placement's settings hold, and the placement they say it is inside.
pub fn saved(settings: &[(Text, Value)]) -> (Option<LayoutRules>, Option<Pid>) {
    let rules = settings
        .iter()
        .find(|(k, _)| &**k == RULES_KEY)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                LayoutRules::from_text(t)
            } else {
                None
            }
        });
    let parent = settings
        .iter()
        .find(|(k, _)| &**k == PARENT_KEY)
        .and_then(|(_, v)| {
            if let Value::Pid(p) = v {
                Some(*p).filter(|p| !p.is_nil())
            } else {
                None
            }
        });
    (rules, parent)
}

/// Installs the containers' side: the Layout panel's container rows act through it.
pub fn install(w: &mut World, adder: Option<Adder>) -> Rc<Kept> {
    let kept = kept_of(w);
    if kept.adder.borrow().is_some() || adder.is_none() {
        return kept;
    }
    *kept.adder.borrow_mut() = adder;
    Containers::of(w).set_host(Rc::new(Host { kept: kept.clone() }));
    let all: Vec<(ItemId, Entry)> = kept.items.borrow().iter().map(|(i, e)| (*i, *e)).collect();
    for (item, e) in &all {
        if let Some(rules) = e.rules {
            let item = *item;
            kept.stage(Box::new(move |stage: &mut dyn StageSide| {
                stage.layout_rules(item, Some(rules))
            }));
        }
    }
    for (item, e) in &all {
        if let Some(container) = e.parent.and_then(|p| kept.by_pid.borrow().get(&p).copied()) {
            kept.put_inside(*item, container);
        }
    }
    kept
}

/// A store item was declared: its rules go to the Stage, and its place inside another item once
/// both are declared. Declared again (its workspace shown again), it keeps what it has.
pub fn declared(w: &mut World, item: ItemId, pid: Pid, settings: &[(Text, Value)]) {
    let kept = kept_of(w);
    if kept.items.borrow().contains_key(&item) {
        return;
    }
    let (rules, parent) = saved(settings);
    kept.items
        .borrow_mut()
        .insert(item, Entry { pid, rules, parent });
    kept.by_pid.borrow_mut().insert(pid, item);
    if let Some(rules) = rules {
        kept.stage(Box::new(move |stage: &mut dyn StageSide| {
            stage.layout_rules(item, Some(rules))
        }));
    }
    let mut pairs: Vec<(ItemId, ItemId)> = Vec::new();
    if let Some(container) = parent.and_then(|p| kept.by_pid.borrow().get(&p).copied()) {
        pairs.push((item, container));
    }
    pairs.extend(
        kept.items
            .borrow()
            .iter()
            .filter(|(member, e)| e.parent == Some(pid) && **member != item)
            .map(|(member, _)| (*member, item)),
    );
    for (member, container) in pairs {
        kept.put_inside(member, container);
    }
}

/// Items removed: nothing is kept of them, and what was inside them is inside nothing.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(kept) = w.ext::<Kept>() else { return };
    let mut all = kept.items.borrow_mut();
    for item in items {
        if let Some(e) = all.remove(item) {
            kept.by_pid.borrow_mut().remove(&e.pid);
            for other in all.values_mut().filter(|o| o.parent == Some(e.pid)) {
                other.parent = None;
            }
        }
    }
}

/// The Layout panel's container rows, carried out.
struct Host {
    kept: Rc<Kept>,
}

impl page::Host for Host {
    fn rules(&self, _w: &mut World, item: ItemId) -> Option<(LayoutRules, bool)> {
        self.kept
            .items
            .borrow()
            .get(&item)
            .map(|e| (e.rules.unwrap_or_default(), e.parent.is_some()))
    }

    fn set_rules(&self, _w: &mut World, item: ItemId, rules: LayoutRules) -> bool {
        let Some(adder) = self.kept.adder.borrow().clone() else {
            return false;
        };
        let pid = {
            let mut all = self.kept.items.borrow_mut();
            let Some(e) = all.get_mut(&item) else {
                return false;
            };
            if e.rules == Some(rules) {
                return true;
            }
            e.rules = Some(rules);
            e.pid
        };
        adder.save(vec![SceneOp::Setting {
            pid,
            key: Text::from(RULES_KEY),
            value: Some(Value::Text(Text::from(rules.to_text().as_str()))),
        }]);
        self.kept.stage(Box::new(move |stage: &mut dyn StageSide| {
            stage.layout_rules(item, Some(rules))
        }))
    }

    fn enclose(&self, w: &mut World, item: ItemId, inside: bool) -> bool {
        if !self.kept.items.borrow().contains_key(&item) {
            return false;
        }
        let poster = w.poster();
        self.kept.stage(Box::new(move |stage: &mut dyn StageSide| {
            let outcome: Result<Option<(ItemId, Option<Pid>)>, &'static str> = if inside {
                match stage.item_under(item) {
                    None => Err(NOTHING_UNDER),
                    Some(container) => match stage.saved_id(container) {
                        None => Err(NOT_SAVED),
                        Some(pid) => stage
                            .layout_parent(item, Some(container))
                            .map(|()| Some((container, Some(pid)))),
                    },
                }
            } else {
                stage.layout_parent(item, None).map(|()| None)
            };
            poster.post(move |w: &mut World| enclosed(w, item, outcome));
        }))
    }
}

/// On the Content thread: what the Stage did is kept, saved and said.
fn enclosed(
    w: &mut World,
    item: ItemId,
    outcome: Result<Option<(ItemId, Option<Pid>)>, &'static str>,
) {
    let (Some(kept), said) = (w.ext::<Kept>(), Containers::of(w)) else {
        return;
    };
    let parent = match outcome {
        Err(why) => return said.say(w, why),
        Ok(found) => found.and_then(|(_, pid)| pid),
    };
    let pid = {
        let mut all = kept.items.borrow_mut();
        let Some(e) = all.get_mut(&item) else { return };
        if e.parent == parent {
            None
        } else {
            e.parent = parent;
            Some(e.pid)
        }
    };
    if let (Some(pid), Some(adder)) = (pid, kept.adder.borrow().clone()) {
        adder.save(vec![SceneOp::Setting {
            pid,
            key: Text::from(PARENT_KEY),
            value: parent.map(Value::Pid),
        }]);
    }
    said.say(
        w,
        if parent.is_some() {
            PUT_INSIDE
        } else {
            TAKEN_OUT
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_wire::container::Flow;

    #[test]
    fn a_placements_settings_give_its_rules_and_what_it_is_inside() {
        let rules = LayoutRules {
            flow: Flow::Row,
            padding: 8.0,
            ..LayoutRules::default()
        };
        let inside = Pid::from_parts(1, 2, 3);
        let settings = vec![
            (
                Text::from(RULES_KEY),
                Value::Text(Text::from(rules.to_text().as_str())),
            ),
            (Text::from(PARENT_KEY), Value::Pid(inside)),
            (Text::from("theme.tokens"), Value::Text(Text::from("{}"))),
        ];
        assert_eq!(saved(&settings), (Some(rules), Some(inside)));
        let settings = vec![
            (
                Text::from(RULES_KEY),
                Value::Text(Text::from("v1 columns=0")),
            ),
            (Text::from(PARENT_KEY), Value::Pid(Pid::NIL)),
        ];
        assert_eq!(saved(&settings), (None, None));
        assert_eq!(saved(&[]), (None, None));
    }
}
