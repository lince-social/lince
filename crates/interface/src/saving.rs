//! What a component keeps of its own, saved as settings of its placement (P-69): a calendar's month and
//! period, an assertion view's chosen assertion, a Todo's settings, a Kanban's query, an editor's
//! picked file. Each watched item has a reader that gives its settings as the saved scene holds
//! them; at the end of each Content turn in which component code ran (`World::on_turn_end`, never at
//! rest) the readers run and what changed is saved as one batch of `SceneOp::Setting`s — a value
//! that changed or appeared is set, a key that went is cleared. View state is not a user action
//! of its own: the batch is no undo step (group 0, `Adder::record`), as a camera's is.
//!
//! The readers are peeks of the components' own signals (no tracking, no allocation beyond the few
//! values compared), so a turn pays a handful of comparisons per watched item.

use std::cell::RefCell;
use std::rc::Rc;

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Pid, SceneOp, Text, Value};

use crate::adding::Adder;

/// What an item saves: its settings, keys in a fixed order.
pub type Settings = Vec<(Text, Value)>;

/// Reads an item's settings as they are now.
pub type Reader = Rc<dyn Fn(&mut World, ItemId) -> Settings>;

struct Watched {
    item: ItemId,
    pid: Pid,
    read: Reader,
    /// What the saved scene holds of the keys the reader gives.
    saved: Settings,
    /// Its item has been seen in the World: once it is gone, it was removed.
    seen: bool,
}

/// What a watched item does at the end of a turn.
#[derive(Debug, PartialEq)]
enum Turn {
    /// These settings changed (none: nothing to save).
    Save(Vec<SceneOp>),
    /// Its item is not built yet.
    Wait,
    /// Its item was removed: the watch goes, saving nothing. Its signals went with it, so its
    /// reader would read nothing and clear every saved setting, and an undone removal would bring
    /// the placement back without them.
    Gone,
}

/// The turn of watched item `x`, whose item is in the World (`alive`) or not; `read` reads its
/// settings now.
fn turn(x: &mut Watched, alive: bool, read: impl FnOnce() -> Settings) -> Turn {
    if !alive {
        return if x.seen { Turn::Gone } else { Turn::Wait };
    }
    x.seen = true;
    let now = read();
    let changed = diff(x.pid, &x.saved, &now);
    if !changed.is_empty() {
        x.saved = now;
    }
    Turn::Save(changed)
}

/// The watched items, a World extension.
pub struct Saver {
    watched: RefCell<Vec<Watched>>,
    adder: Option<Adder>,
}

impl std::fmt::Debug for Saver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saver")
            .field("watched", &self.watched.borrow().len())
            .finish_non_exhaustive()
    }
}

/// The scene operations that take `before` to `now`: each key of `now` whose value differs (or is
/// new) set, each key of `before` missing from `now` cleared. Empty when nothing changed.
pub fn diff(pid: Pid, before: &[(Text, Value)], now: &[(Text, Value)]) -> Vec<SceneOp> {
    let mut ops = Vec::new();
    for (k, v) in now {
        if before
            .iter()
            .find(|(b, _)| b == k)
            .is_none_or(|(_, old)| old != v)
        {
            ops.push(SceneOp::Setting {
                pid,
                key: k.clone(),
                value: Some(v.clone()),
            });
        }
    }
    for (k, _) in before {
        if !now.iter().any(|(n, _)| n == k) {
            ops.push(SceneOp::Setting {
                pid,
                key: k.clone(),
                value: None,
            });
        }
    }
    ops
}

/// Installs the saver: what changed goes through `adder` (`None`: nothing is saved, as in a run
/// without a journal).
pub fn install(w: &mut World, adder: Option<Adder>) {
    let saver = Rc::new(Saver {
        watched: RefCell::new(Vec::new()),
        adder,
    });
    w.set_ext(saver.clone());
    w.on_turn_end(Rc::new(move |w: &mut World| {
        if saver.watched.borrow().is_empty() {
            return;
        }
        let readers: Vec<(usize, ItemId, Reader)> = saver
            .watched
            .borrow()
            .iter()
            .enumerate()
            .map(|(i, x)| (i, x.item, x.read.clone()))
            .collect();
        let mut ops = Vec::new();
        let mut gone = Vec::new();
        for (i, item, read) in readers {
            let alive = w.items.contains_key(&item);
            let now = alive.then(|| read(w, item)).unwrap_or_default();
            let mut watched = saver.watched.borrow_mut();
            let Some(x) = watched.get_mut(i).filter(|x| x.item == item) else {
                continue;
            };
            match turn(x, alive, || now) {
                Turn::Save(changed) => ops.extend(changed),
                Turn::Wait => {}
                Turn::Gone => gone.push(item),
            }
        }
        if !gone.is_empty() {
            saver
                .watched
                .borrow_mut()
                .retain(|x| !gone.contains(&x.item));
        }
        if let Some(a) = saver.adder.as_ref().filter(|_| !ops.is_empty()) {
            a.record(ops);
        }
    }));
}

/// Watches item `item`, the placement `pid`, whose saved settings are `saved` (all of them: the
/// reader's keys are picked out). Watching it again replaces the earlier reader.
pub fn watch(w: &mut World, item: ItemId, pid: Pid, saved: &[(Text, Value)], read: Reader) {
    let Some(saver) = w.ext::<Saver>() else {
        return;
    };
    if w.is_inert(item) {
        return;
    }
    let now = read(w, item);
    let saved: Settings = now
        .iter()
        .filter_map(|(k, _)| saved.iter().find(|(s, _)| s == k).cloned())
        .collect();
    let mut watched = saver.watched.borrow_mut();
    watched.retain(|x| x.item != item);
    watched.push(Watched {
        item,
        pid,
        read,
        saved,
        seen: false,
    });
}

/// Items removed: nothing more is saved of them.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(saver) = w.ext::<Saver>() {
        saver
            .watched
            .borrow_mut()
            .retain(|x| !items.contains(&x.item));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_sets_what_changed_and_clears_what_went() {
        let pid = Pid(7);
        let t = |s: &str| Text::from(s);
        let before = vec![
            (t("a"), Value::Int(1)),
            (t("b"), Value::Bool(true)),
            (t("c"), Value::Text(t("x"))),
        ];
        let now = vec![
            (t("a"), Value::Int(1)),
            (t("b"), Value::Bool(false)),
            (t("d"), Value::Int(4)),
        ];
        assert_eq!(
            diff(pid, &before, &now),
            [
                SceneOp::Setting {
                    pid,
                    key: t("b"),
                    value: Some(Value::Bool(false))
                },
                SceneOp::Setting {
                    pid,
                    key: t("d"),
                    value: Some(Value::Int(4))
                },
                SceneOp::Setting {
                    pid,
                    key: t("c"),
                    value: None
                },
            ]
        );
        assert!(
            diff(pid, &now, &now).is_empty(),
            "nothing changed, nothing saved"
        );
    }

    #[test]
    fn a_removed_item_clears_nothing_and_its_watch_goes() {
        let pid = Pid(9);
        let published = vec![(Text::from("hatch"), Value::Text(Text::from("650 mm")))];
        let mut x = Watched {
            item: 3,
            pid,
            read: Rc::new(|_, _| Vec::new()),
            saved: Vec::new(),
            seen: false,
        };
        assert_eq!(
            turn(&mut x, false, || unreachable!("not built yet")),
            Turn::Wait
        );
        assert_eq!(
            turn(&mut x, true, || published.clone()),
            Turn::Save(diff(pid, &[], &published))
        );
        assert_eq!(x.saved, published);
        // Removed (its own Remove button, no forget): its signals are gone and its reader would
        // read nothing; the saved settings are not cleared, so an undo brings them back.
        assert_eq!(turn(&mut x, false, Vec::new), Turn::Gone);
        assert_eq!(x.saved, published);
    }
}
