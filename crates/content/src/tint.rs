use crate::bus::RecordId;
use crate::reactive::{RtExt, Signal};
use crate::template::InstanceTint;
use crate::vocab::ItemId;
use crate::world::World;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaTints {
    pub cards: FxHashMap<RecordId, InstanceTint>,
    pub links: FxHashMap<(RecordId, RecordId), u32>,
    pub names: FxHashMap<(RecordId, RecordId), std::sync::Arc<str>>,
}

#[derive(Default)]
pub struct Tints {
    areas: RefCell<FxHashMap<ItemId, Signal<Rc<AreaTints>>>>,
}

impl Tints {
    fn store(w: &mut World) -> Rc<Tints> {
        if let Some(t) = w.ext::<Tints>() {
            return t;
        }
        let t = Rc::new(Tints::default());
        w.set_ext(t.clone());
        t
    }

    pub fn of(w: &mut World, area: ItemId) -> Signal<Rc<AreaTints>> {
        let store = Tints::store(w);
        if let Some(s) = store.areas.borrow().get(&area) {
            return *s;
        }
        let root = w.rt.root();
        let s = w.within(root, |w| w.signal(Rc::new(AreaTints::default())));
        store.areas.borrow_mut().insert(area, s);
        s
    }

    pub fn set(w: &mut World, area: ItemId, tints: AreaTints) {
        let s = Tints::of(w, area);
        if w.peek(s).is_none_or(|current| *current != tints) {
            w.set(s, Rc::new(tints));
        }
    }
}
