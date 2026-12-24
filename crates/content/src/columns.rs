use crate::reactive::{RtExt, Signal};
use crate::vocab::ItemId;
use crate::world::World;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub type AreaColumns = Rc<[Arc<str>]>;

#[derive(Default)]
pub struct Columns {
    areas: RefCell<FxHashMap<ItemId, Signal<AreaColumns>>>,
}

impl Columns {
    fn store(w: &mut World) -> Rc<Columns> {
        if let Some(c) = w.ext::<Columns>() {
            return c;
        }
        let c = Rc::new(Columns::default());
        w.set_ext(c.clone());
        c
    }

    pub fn of(w: &mut World, area: ItemId) -> Signal<AreaColumns> {
        let store = Columns::store(w);
        if let Some(s) = store.areas.borrow().get(&area) {
            return *s;
        }
        let root = w.rt.root();
        let s = w.within(root, |w| w.signal(AreaColumns::from(Vec::new())));
        store.areas.borrow_mut().insert(area, s);
        s
    }

    pub fn set(w: &mut World, area: ItemId, columns: Vec<Arc<str>>) {
        let s = Columns::of(w, area);
        if w.peek(s).is_none_or(|current| *current != *columns) {
            w.set(s, AreaColumns::from(columns));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_areas_columns_are_kept_per_area_and_equal_ones_change_nothing() {
        let mut w = crate::world::tests::world();
        let a = Columns::of(&mut w, 7);
        assert!(w.peek(a).is_some_and(|c| c.is_empty()));
        Columns::set(&mut w, 7, vec!["schema:r_S:f_a".into()]);
        let first = w.peek(a).expect("the Area's columns");
        assert_eq!(&*first, &[Arc::<str>::from("schema:r_S:f_a")]);
        Columns::set(&mut w, 7, vec!["schema:r_S:f_a".into()]);
        assert!(
            Rc::ptr_eq(&first, &w.peek(a).expect("the Area's columns")),
            "equal bindings: the same value"
        );
        let b = Columns::of(&mut w, 8);
        assert!(
            w.peek(b).is_some_and(|c| c.is_empty()),
            "another Area has its own"
        );
    }
}
