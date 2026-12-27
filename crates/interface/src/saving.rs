use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_scene::{Pid, SceneOp, Text, Value};

use crate::adding::Adder;

pub type Settings = Vec<(Text, Value)>;

pub type Reader = Rc<dyn Fn(&mut World, ItemId) -> Settings>;

struct Watched {
    item: ItemId,
    pid: Pid,
    read: Reader,
    saved: Settings,
    raw: BTreeMap<Text, Value>,
    mounted: Arc<AtomicBool>,
    seen: bool,
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.mounted.store(false, Ordering::Release);
    }
}

impl Watched {
    fn submit(&mut self, now: Settings, queue: &crate::canvas_host::native::Queue) -> bool {
        self.seen = true;
        if now == self.saved {
            return true;
        }
        let changed = diff(self.pid, &self.saved, &now);
        if changed.is_empty() {
            self.saved = now;
            return true;
        }
        let fields = changed
            .iter()
            .filter_map(|op| match op {
                SceneOp::Setting { key, value, .. } => {
                    Some((key.clone(), (self.raw.get(key).cloned(), value.clone())))
                }
                _ => None,
            })
            .collect();
        if !queue.settings(crate::canvas_host::native::SettingEdit {
            pid: self.pid,
            mounted: self.mounted.clone(),
            fields,
        }) {
            return false;
        }
        for op in changed {
            if let SceneOp::Setting { key, value, .. } = op {
                match value {
                    Some(v) => {
                        self.raw.insert(key, v);
                    }
                    None => {
                        self.raw.remove(&key);
                    }
                }
            }
        }
        self.saved = now;
        true
    }
}

#[derive(Debug, PartialEq)]
enum Turn {
    Save(Vec<SceneOp>),
    Wait,
    Gone,
}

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

pub struct Saver {
    watched: RefCell<Vec<Watched>>,
    adder: Option<Adder>,
    busy: std::cell::Cell<bool>,
}

impl std::fmt::Debug for Saver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saver")
            .field("watched", &self.watched.borrow().len())
            .finish_non_exhaustive()
    }
}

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

pub fn install(w: &mut World, adder: Option<Adder>) {
    let saver = Rc::new(Saver {
        watched: RefCell::new(Vec::new()),
        adder,
        busy: Default::default(),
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
        let mut busy = false;
        for (i, item, read) in readers {
            let alive = w.items.contains_key(&item);
            let now = alive.then(|| read(w, item)).unwrap_or_default();
            let mut watched = saver.watched.borrow_mut();
            let Some(x) = watched.get_mut(i).filter(|x| x.item == item) else {
                continue;
            };
            if alive && let Some(adder) = saver.adder.as_ref().filter(|a| a.native.enabled()) {
                busy |= !x.submit(now, &adder.native);
                continue;
            }
            match turn(x, alive, || now) {
                Turn::Save(changed) => ops.extend(changed),
                Turn::Wait => {}
                Turn::Gone => gone.push(item),
            }
        }
        if busy && !saver.busy.replace(busy) {
            w.notices
                .push("Canvas busy. Waiting to save component changes.".into());
        } else if !busy {
            saver.busy.set(false);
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

fn initial_settings(
    mut now: Settings,
    raw: &BTreeMap<Text, Value>,
    native: bool,
    initial: &[&str],
) -> Settings {
    if !native || !initial.is_empty() {
        now.retain_mut(|(key, value)| {
            if native && !initial.contains(&key.as_ref()) {
                return true;
            }
            let Some(original) = raw.get(key) else {
                return false;
            };
            *value = original.clone();
            true
        });
    }
    now
}

pub fn watch(w: &mut World, item: ItemId, pid: Pid, saved: &[(Text, Value)], read: Reader) {
    watch_with_initial(w, item, pid, saved, &[], read);
}

pub(crate) fn watch_with_initial(
    w: &mut World,
    item: ItemId,
    pid: Pid,
    saved: &[(Text, Value)],
    initial: &[&str],
    read: Reader,
) {
    let Some(saver) = w.ext::<Saver>() else {
        return;
    };
    if w.is_inert(item) {
        return;
    }
    let now = read(w, item);
    let raw: BTreeMap<_, _> = saved.iter().cloned().collect();
    let native = saver.adder.as_ref().is_some_and(|a| a.native.enabled());
    let saved = initial_settings(now, &raw, native, initial);
    let mut watched = saver.watched.borrow_mut();
    watched.retain(|x| x.item != item);
    watched.push(Watched {
        item,
        pid,
        read,
        saved,
        raw,
        mounted: Arc::new(AtomicBool::new(true)),
        seen: false,
    });
}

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
    fn native_mount_consumes_the_open_request_without_writing_unrelated_defaults() {
        let raw = BTreeMap::from([(Text::from("fiote.open"), Value::Text("new".into()))]);
        let now = vec![
            (Text::from("fiote.open"), Value::Text("".into())),
            (Text::from("fiote.view"), Value::Text("view".into())),
            (Text::from("fiote.compact"), Value::Bool(false)),
        ];
        let first = initial_settings(now.clone(), &raw, true, &["fiote.open", "fiote.view"]);
        assert_eq!(
            diff(Pid(9), &first, &now),
            [
                SceneOp::Setting {
                    pid: Pid(9),
                    key: "fiote.open".into(),
                    value: Some(Value::Text("".into()))
                },
                SceneOp::Setting {
                    pid: Pid(9),
                    key: "fiote.view".into(),
                    value: Some(Value::Text("view".into()))
                },
            ]
        );
        assert_eq!(initial_settings(now.clone(), &raw, true, &[]), now);
    }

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
            raw: BTreeMap::new(),
            mounted: Arc::new(AtomicBool::new(true)),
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
        assert_eq!(turn(&mut x, false, Vec::new), Turn::Gone);
        assert_eq!(x.saved, published);
    }
}
