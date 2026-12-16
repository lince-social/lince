//! Operation endpoints live exactly as long as their controls. Routes ask the
//! mounted owner about the current selection both at review and at dispatch.
use lince_content::{reactive::RtExt, vocab::ItemId, world::World};
use serde_json::Value;
use std::{cell::{Cell, RefCell}, collections::BTreeMap, rc::Rc};

type Route<T> = dyn Fn(&mut World, &T, bool) -> Result<Value, String>;
type Key = (ItemId, &'static str);

struct Entry<T> {
    version: Cell<u64>,
    invoke: Rc<Route<T>>,
}

struct Routes<T> {
    next: Cell<u64>,
    live: RefCell<BTreeMap<Key, Rc<Entry<T>>>>,
}

impl<T> Routes<T> {
    fn revision(&self) -> u64 {
        let id = self.next.get();
        self.next.set(id.checked_add(1).expect("Exhausted media registrations"));
        id
    }
}

pub fn register<T: 'static>(
    w: &mut World, item: ItemId, kind: &'static str,
    invoke: impl Fn(&mut World, &T, bool) -> Result<Value, String> + 'static,
) {
    let routes = w.ext::<Routes<T>>().unwrap_or_else(|| {
        let routes = Rc::new(Routes::<T> { next: Cell::new(1), live: RefCell::default() });
        w.set_ext(routes.clone());
        routes
    });
    let entry = Rc::new(Entry {version: Cell::new(routes.revision()), invoke: Rc::new(invoke)});
    routes.live.borrow_mut().insert((item,kind),entry.clone());
    w.on_cleanup(move |_| {
        let mut map = routes.live.borrow_mut();
        if map.get(&(item,kind)).is_some_and(|value| Rc::ptr_eq(value,&entry)) {
            map.remove(&(item,kind));
        }
    });
}

pub fn route<T: 'static>(
    w: &mut World, item: ItemId, kind: &'static str, operation: &T, apply: bool,
) -> Result<(u64,Value), String> {
    let routes = w.ext::<Routes<T>>().ok_or("No mounted media controls")?;
    let target = routes.live.borrow().get(&(item,kind)).cloned().ok_or("Open the matching media control")?;
    let witness = (target.invoke)(w, operation, apply)?;
    if apply {
        target.version.set(routes.revision());
    }
    Ok((target.version.get(),witness))
}
