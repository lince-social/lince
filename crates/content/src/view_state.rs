use crate::reactive::{RtExt, ScopeId};
use crate::world::World;
use lince_wire::ItemId;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

pub struct PerItem<T> {
    items: RefCell<FxHashMap<ItemId, (ScopeId, Rc<T>)>>,
}

impl<T> Default for PerItem<T> {
    fn default() -> Self {
        PerItem {
            items: RefCell::new(FxHashMap::default()),
        }
    }
}

impl<T> std::fmt::Debug for PerItem<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PerItem")
            .field("items", &self.items.borrow().len())
            .finish()
    }
}

impl<T: 'static> PerItem<T> {
    pub fn get_or_make(
        &self,
        w: &mut World,
        item: ItemId,
        make: impl FnOnce(&mut World) -> T,
    ) -> Rc<T> {
        if let Some((s, t)) = self.items.borrow().get(&item)
            && w.rt.scope_alive(*s)
        {
            return t.clone();
        }
        let parent = w.kept_scope(item);
        let scope = w.new_scope_in(parent);
        let t = Rc::new(w.within(scope, make));
        self.items.borrow_mut().insert(item, (scope, t.clone()));
        t
    }

    pub fn within<R>(
        &self,
        w: &mut World,
        item: ItemId,
        f: impl FnOnce(&mut World) -> R,
    ) -> Option<R> {
        let scope = self
            .items
            .borrow()
            .get(&item)
            .map(|(s, _)| *s)
            .filter(|s| w.rt.scope_alive(*s))?;
        Some(w.within(scope, f))
    }

    pub fn get(&self, w: &World, item: ItemId) -> Option<Rc<T>> {
        self.items
            .borrow()
            .get(&item)
            .filter(|(s, _)| w.rt.scope_alive(*s))
            .map(|(_, t)| t.clone())
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        let gone = self.items.borrow_mut().remove(&item);
        if let Some((scope, _)) = gone {
            w.dispose(scope);
        }
    }

    pub fn items(&self) -> Vec<ItemId> {
        let mut v: Vec<ItemId> = self.items.borrow().keys().copied().collect();
        v.sort_unstable();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_outlives_the_items_rows_and_goes_when_it_is_forgotten() {
        let mut w = crate::world::tests::world();
        let store: PerItem<crate::reactive::Signal<u32>> = PerItem::default();
        let s = *store.get_or_make(&mut w, 7, |w| w.signal(1u32));
        w.set(s, 5);
        let again = *store.get_or_make(&mut w, 7, |w| w.signal(99u32));
        assert_eq!(w.peek(again), Some(5));
        assert_eq!(store.items(), vec![7]);
        store.forget(&mut w, 7);
        assert_eq!(w.peek(s), None, "its signal went with it");
        assert!(store.get(&w, 7).is_none());
        let s = *store.get_or_make(&mut w, 8, |w| w.signal(1u32));
        w.remove_item(8);
        assert_eq!(w.peek(s), None);
        assert!(store.get(&w, 8).is_none());
    }
}
