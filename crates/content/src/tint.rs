//! Colours another component gives an Area's cards and arrows (the relation colour rules, records
//! RL49–RL53): a store outside every item, one signal per Area. The component that works the colours
//! out sets them ([`Tints::set`]); the Area's own binding reads them, tracked, where it builds a
//! card and where it lists its arrows ([`Tints::of`]), so a change repaints only what reads it.
//! Neither side knows the other: both find the store in the World ([`World::ext`]).

use crate::bus::RecordId;
use crate::reactive::{RtExt, Signal};
use crate::template::InstanceTint;
use crate::vocab::ItemId;
use crate::world::World;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

/// The colours of one Area: per member Record its card's, per link (source, destination) its
/// arrow's. A Record or a link not named keeps its own look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaTints {
    pub cards: FxHashMap<RecordId, InstanceTint>,
    pub links: FxHashMap<(RecordId, RecordId), u32>,
    /// The relation's name of each link (source, destination), in its own direction only: the
    /// Area's binding writes it on the arrow (`World::set_overlay`). Several links between the
    /// same two Records are named together, separated by commas.
    pub names: FxHashMap<(RecordId, RecordId), std::sync::Arc<str>>,
}

/// The store: one signal per Area that was ever read or set, made in the root scope.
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

    /// The colours of Area `area`: read it with `w.get` inside a computation to follow them.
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

    /// Sets the colours of Area `area`; equal colours change nothing.
    pub fn set(w: &mut World, area: ItemId, tints: AreaTints) {
        let s = Tints::of(w, area);
        if w.peek(s).is_none_or(|current| *current != tints) {
            w.set(s, Rc::new(tints));
        }
    }
}
