use super::*;
use lince_spaces::drawing::{Canvas, Drawing, Registry};
use std::{cell::RefCell, collections::HashMap};

struct Placing {
    uids: Arc<Mutex<Interner>>,
    targets: RefCell<HashMap<Pid, (u64, Option<String>)>>,
}
pub(super) fn install(w: &mut World, uids: Arc<Mutex<Interner>>) {
    w.set_ext(Rc::new(Placing {
        uids,
        targets: Default::default(),
    }));
    Registry::install(w, place);
}
fn place(w: &mut World, drawing: Drawing, target: Option<(u64, Option<String>)>) {
    let Some(host) = w.ext::<Placing>() else {
        return;
    };
    let p = new_placement(
        Content::Native {
            kind: DRAWING.into(),
        },
        [32., 32.],
        DRAWING_ENTRY.size,
        "Drawing",
    );
    let pid = p.pid;
    if let Some((record, original)) = target {
        let cell = crate::workspace::active(w).and_then(|pid| crate::practice::source(w, pid));
        let ids = host.uids.lock().unwrap_or_else(PoisonError::into_inner);
        if ids.source(record).map(AsRef::as_ref) != cell.as_deref() {
            return;
        }
        if original
            .as_deref()
            .and_then(nucleus::description_asset::parse_reference)
            .is_some_and(|(r, _)| ids.uid(record).is_none_or(|u| &**u != r))
        {
            return;
        }
        host.targets.borrow_mut().insert(pid, (record, original));
    }
    let Ok(text) = serde_json::to_string(&drawing) else {
        return;
    };
    if !store::add(
        w,
        vec![NewItem {
            placement: p,
            area: None,
            settings: vec![("drawing.strokes".into(), Value::Text(text.into()))],
        }],
    ) {
        host.targets.borrow_mut().remove(&pid);
    } else {
        let root = w.rt.root();
        w.within(root, |w| {
            w.after(60_000_000_000, move |_| {
                host.targets.borrow_mut().remove(&pid);
            })
        });
    }
}
pub(super) fn declare(w: &mut World, item: ItemId, title: &str, saved: &[(Text, Value)], pid: Pid) {
    let target = w
        .ext::<Placing>()
        .and_then(|p| p.targets.borrow_mut().remove(&pid));
    let drawing = saved
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(t) if &**k == "drawing.strokes" && t.len() <= 4 * 1024 * 1024 => {
                serde_json::from_str::<Drawing>(t)
                    .ok()
                    .filter(|d| d.validate().is_ok())
            }
            _ => None,
        })
        .unwrap_or_default();
    let kept = w.kept_scope(item);
    let state = w.within(kept, |w| Canvas::new(w, item, drawing, target, place));
    w.add_item(item, title, state.builder());
    let cache = RefCell::new(None::<(Arc<Drawing>, Text)>);
    crate::saving::watch(
        w,
        item,
        pid,
        saved,
        Rc::new(move |_, _| {
            let drawing = state.data();
            let mut cache = cache.borrow_mut();
            if cache
                .as_ref()
                .is_none_or(|(old, _)| !Arc::ptr_eq(old, &drawing))
            {
                let text = serde_json::to_string(&*drawing).unwrap_or_default();
                *cache = Some((drawing, text.into()));
            }
            cache.as_ref().map_or_else(Vec::new, |(_, s)| {
                vec![("drawing.strokes".into(), Value::Text(s.clone()))]
            })
        }),
    );
}
