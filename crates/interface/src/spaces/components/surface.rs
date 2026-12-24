//! Scene-backed presentation settings. A generated Record card's override belongs
//! to its Castle placement and Record UID, never to the generated item number.
use super::*;
use lince_content::reactive::Signal;
use lince_spaces::shader::surface::{self as ui, Appearance};
use std::{cell::RefCell, collections::HashMap};
pub(crate) const KEY: &str = "shader.appearance";
const RECORD: &str = "shader.appearance.record.";
pub(super) const KIND: &str = "spaces.surface-editor";

struct Placed {
    pid: Pid,
    workspace: Pid,
    values: HashMap<String, Rc<Appearance>>,
}
pub(crate) struct Bank {
    uids: Arc<Mutex<Interner>>,
    placed: RefCell<HashMap<ItemId, Placed>>,
    changed: Signal<()>,
}

pub(super) fn install(w: &mut World, uids: Arc<Mutex<Interner>>) {
    let changed = w.signal(());
    w.set_ext(Rc::new(Bank {
        uids,
        placed: Default::default(),
        changed,
    }));
}
pub(crate) fn restore(w: &mut World, item: ItemId, n: &NewItem, ws: Option<u8>) {
    let workspace = if n.placement.workspace.is_nil() {
        ws.and_then(|stage| crate::workspace::pid_of_stage(w, stage))
            .or_else(|| crate::workspace::active(w))
            .unwrap_or(Pid::NIL)
    } else {
        n.placement.workspace
    };
    register(w, item, n.placement.pid, workspace, &n.settings);
}

fn record_key(key: &str) -> Option<&str> {
    if key == KEY {
        Some("")
    } else {
        key.strip_prefix(RECORD)
            .filter(|u| nucleus::valid_uid(u, "r"))
    }
}
fn appearance(value: &Value) -> Option<Rc<Appearance>> {
    let Value::Text(text) = value else {
        return None;
    };
    if text.len() > 131_072 {
        return None;
    }
    let a: Appearance = serde_json::from_str(text).ok()?;
    a.valid().then(|| Rc::new(a))
}
pub(crate) fn register(
    w: &mut World,
    item: ItemId,
    pid: Pid,
    workspace: Pid,
    saved: &[(Text, Value)],
) {
    let Some(bank) = w.ext::<Bank>() else { return };
    let values = saved
        .iter()
        .filter_map(|(key, v)| Some((record_key(key)?.to_owned(), appearance(v)?)))
        .collect();
    bank.placed.borrow_mut().insert(
        item,
        Placed {
            pid,
            workspace,
            values,
        },
    );
    w.notify(bank.changed.id);
}
/// Undo, redo and canvas edits may change a saved setting beneath an open editor.
pub(crate) fn replay(poster: Option<&lince_content::jobs::Poster>, ops: &[SceneOp]) {
    let Some(poster) = poster else { return };
    let changes: Vec<_> = ops
        .iter()
        .filter_map(|op| {
            let SceneOp::Setting { pid, key, value } = op else {
                return None;
            };
            Some((*pid, record_key(key)?.to_owned(), value.clone()))
        })
        .collect();
    if changes.is_empty() {
        return;
    }
    poster.post(move |w| {
        let Some(bank) = w.ext::<Bank>() else { return };
        let mut placed = bank.placed.borrow_mut();
        for (pid, uid, value) in changes {
            if let Some(p) = placed.values_mut().find(|p| p.pid == pid) {
                if let Some(a) = value.as_ref().and_then(appearance) {
                    p.values.insert(uid, a);
                } else {
                    p.values.remove(&uid);
                }
            }
        }
        drop(placed);
        w.notify(bank.changed.id);
    });
}

pub(super) fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(b) = w.ext::<Bank>() {
        let mut placed = b.placed.borrow_mut();
        for item in items {
            placed.remove(item);
        }
        drop(placed);
        w.notify(b.changed.id);
    }
}

impl Bank {
    fn key(&self, w: &World, item: ItemId) -> Option<(ItemId, String)> {
        let row = w.items.get(&item)?;
        if let (Some(parent), Some(record)) = (row.owner, row.record) {
            let ids = self.uids.lock().unwrap_or_else(PoisonError::into_inner);
            Some((parent, ids.uid(record)?.to_string()))
        } else {
            Some((item, String::new()))
        }
    }
    pub(crate) fn uid(&self, id: u64) -> Option<Arc<str>> {
        self.uids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .uid(id)
            .cloned()
    }
    pub(crate) fn applied(&self, w: &World, item: ItemId) -> Option<Rc<Appearance>> {
        let owner = w.items.get(&item)?.owner.unwrap_or(item);
        if self.placed.borrow().get(&owner)?.values.is_empty() {
            return None;
        }
        let (owner, key) = self.key(w, item)?;
        let placed = self.placed.borrow();
        let settings = &placed.get(&owner)?.values;
        settings.get(&key).or_else(|| settings.get("")).cloned()
    }
    pub(crate) fn watch(&self, w: &mut World) {
        w.get(self.changed);
    }
}

pub(crate) fn open(w: &mut World, item: ItemId) {
    let Some(bank) = w.ext::<Bank>() else { return };
    let Some((owner, uid)) = bank.key(w, item) else {
        return;
    };
    let placed = bank.placed.borrow();
    let Some(p) = placed.get(&owner) else {
        w.notices
            .push("This placement has no saved appearance target".into());
        return;
    };
    let target = p.pid;
    drop(placed);
    let placement = new_placement(
        Content::Native { kind: KIND.into() },
        [32., 32.],
        [780., 700.],
        "Appearance in this Castle",
    );
    store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings: vec![
                (
                    "shader.editor.target".into(),
                    Value::Text(format!("{:032x}", target.0).into()),
                ),
                ("shader.editor.record".into(), Value::Text(uid.into())),
            ],
        }],
    );
}

pub(super) fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    saved: &[(Text, Value)],
    workspace: Pid,
) {
    use lince_content::world::Builder;
    let get = |key| {
        saved.iter().find_map(|(k, v)| match v {
            Value::Text(t) if &**k == key => Some(&**t),
            _ => None,
        })
    };
    let target = get("shader.editor.target")
        .and_then(|s| u128::from_str_radix(s, 16).ok())
        .map(Pid);
    let record = get("shader.editor.record").unwrap_or("").to_owned();
    let name = title.to_owned();
    let Some(bank) = w.ext::<Bank>() else { return };
    let draft = Rc::new(RefCell::new(None::<Builder>));
    let kept = w.kept_scope(item);
    let reload = w.within(kept, |w| w.signal(()));
    let cache = Rc::downgrade(&draft);
    let editor = Rc::new(move |bank: Rc<Bank>| -> Option<Builder> {
        let placed = bank.placed.borrow();
        let p = placed
            .values()
            .find(|p| Some(p.pid) == target && p.workspace == workspace)?;
        let expected = RefCell::new(p.values.get(&record).cloned());
        let start = p
            .values
            .get(&record)
            .or_else(|| p.values.get(""))
            .map(|v| (**v).clone())
            .unwrap_or_default();
        let pid = p.pid;
        drop(placed);
        let uid = record.clone();
        let display = if uid.is_empty() {
            name.clone()
        } else {
            format!("Appearance in this Castle · {uid}")
        };
        let override_record = !uid.is_empty();
        let cache = cache.clone();
        let submit = Rc::new(move |w: &mut World, value: Option<Appearance>| {
            if let Some(a) = &value {
                if !a.valid()
                    || !a.organ.is_empty()
                        && (!nucleus::valid_uid(&a.organ, "r") || a.record.is_empty())
                    || !a.record.is_empty() && !nucleus::valid_uid(&a.record, "r")
                {
                    return Err("Choose a valid Record UID and appearance".to_string());
                }
                if !a.quantity.is_empty()
                    && nucleus::shader_effect::quantity_text(&a.quantity).is_none()
                {
                    return Err("Use a decimal quantity".into());
                }
                if !a.source.is_empty() {
                    let text =
                        crate::effects::program(&a.source, crate::effects::Inputs::default());
                    lince_world::effect::check(&text, lince_world::effect::EffectMode::Flat)
                        .map_err(|v| {
                            v.into_iter()
                                .map(|d| d.message)
                                .collect::<Vec<_>>()
                                .join("\n")
                        })?;
                }
            }
            let mut placed = bank.placed.borrow_mut();
            let p = placed
                .values_mut()
                .find(|p| p.pid == pid && p.workspace == workspace)
                .ok_or("Placement removed")?;
            if p.values.get(&uid) != expected.borrow().as_ref() {
                return Err(
                    "The saved appearance has changed. Reopen the editor before applying.".into(),
                );
            }
            let key = if uid.is_empty() {
                KEY.to_owned()
            } else {
                format!("{RECORD}{uid}")
            };
            let data = value
                .as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())?
                .map(|s| Value::Text(s.into()));
            let adder = w
                .ext::<store::Placing>()
                .and_then(|p| p.adder.clone())
                .ok_or("Saving is unavailable")?;
            if !adder.save(vec![SceneOp::Setting {
                pid,
                key: key.into(),
                value: data,
            }]) {
                return Err("Saving is unavailable".into());
            }
            if let Some(a) = value {
                p.values.insert(uid.clone(), Rc::new(a));
            } else {
                p.values.remove(&uid);
                if let Some(cache) = cache.upgrade() {
                    cache.borrow_mut().take();
                }
                w.notify(reload.id);
            }
            expected.replace(p.values.get(&uid).cloned());
            drop(placed);
            w.notify(bank.changed.id);
            Ok(())
        });
        Some(ui::editor(display, start, override_record, submit))
    });
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, root| {
            let bank = bank.clone();
            let observer = bank.clone();
            let present = w.memo(move |w| {
                observer.watch(w);
                observer
                    .placed
                    .borrow()
                    .values()
                    .any(|p| Some(p.pid) == target && p.workspace == workspace)
            });
            let (draft, editor) = (draft.clone(), editor.clone());
            w.effect(move |w| {
                w.get(reload);
                if !w.read(present) {
                    draft.borrow_mut().take();
                    lince_controls::look::label(
                        w,
                        root,
                        lince_controls::look::BODY,
                        lince_controls::look::MUTED,
                        "The selected placement is unavailable",
                    );
                    return;
                }
                let view = draft.borrow().clone().or_else(|| editor(bank.clone()));
                if let Some(view) = view {
                    draft.replace(Some(view.clone()));
                    w.untrack(|w| view(w, item, root));
                }
            });
        }),
    );
}
