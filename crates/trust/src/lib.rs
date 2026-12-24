pub mod form;
pub mod remote;
pub mod results;
pub mod runs;
pub mod sections;
pub mod snapshot;
pub mod state;
pub mod ui;

pub use state::Opening;

use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

pub const OPEN_RECORD: &str = "trust-open-record";
pub const OPEN: &str = "trust-open";

pub const SIZE: [f32; 2] = [520.0, 540.0];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Castle,
}

struct Shared {
    kept: PerItem<state::State>,
    openings: RefCell<FxHashMap<ItemId, Opening>>,
}

#[derive(Clone)]
pub struct Trust {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Trust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Trust").finish_non_exhaustive()
    }
}

impl Trust {
    pub fn install(_w: &mut World) -> Trust {
        Trust {
            shared: Rc::new(Shared {
                kept: PerItem::default(),
                openings: RefCell::default(),
            }),
        }
    }

    fn state(&self, w: &mut World, item: ItemId) -> Rc<state::State> {
        let st = self
            .shared
            .kept
            .get_or_make(w, item, |w| state::State::new(w, item));
        let wired = st.clone();
        self.shared.kept.within(w, item, move |w| wired.wire(w));
        st
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        let Kind::Castle = kind;
        let me = self.clone();
        Rc::new(move |w: &mut World, item, root| {
            let st = me.state(w, item);
            let opening = me.shared.openings.borrow_mut().remove(&item);
            if let Some(opening) = opening {
                st.open(w, &opening);
            }
            ui::build(w, root, &st);
        })
    }

    pub fn open(&self, w: &mut World, item: ItemId, opening: Opening) {
        match self.shared.kept.get(w, item) {
            Some(st) => st.open(w, &opening),
            None => {
                self.shared.openings.borrow_mut().insert(item, opening);
            }
        }
    }

    pub fn open_when_built(&self, w: &World, item: ItemId, opening: Opening) {
        if self.shared.kept.get(w, item).is_none() {
            self.shared.openings.borrow_mut().insert(item, opening);
        }
    }

    pub fn waiting_opening(&self, item: ItemId) -> Option<Opening> {
        self.shared.openings.borrow().get(&item).cloned()
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        if let Some(st) = self.shared.kept.get(w, item) {
            st.drop_remote(w);
        }
        self.shared.openings.borrow_mut().remove(&item);
        self.shared.kept.forget(w, item);
    }
}
