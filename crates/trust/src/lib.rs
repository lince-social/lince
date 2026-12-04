//! The Trust Castle on the content core: signed contact disclosures, permitted contact paths,
//! analysis of Transfer evidence, asking around for originals, Organ owner identities, evidence
//! sharing, custody, profile claims and publication recipes. It depends on `lince-content` and
//! the shared controls of `lince-controls` only (`05x`).
//!
//! How it works follows the design: rows,
//! bindings, handlers and requests (`05ah` step 2). Every question it asks of the Cell is a run
//! (`World::run`, Content's C-122): long work shows that it is under way and stops on Stop, and
//! the answer is data ([`runs`]). It never runs at rest and keeps no Record data: what it shows is
//! the Cell's newest reply, as it came.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`form`] | what the user typed and chose, as every question carries it |
//! | [`runs`] | the typed contract with the Program's adapter |
//! | [`snapshot`] | a reply kept as it came, its long texts in pages |
//! | [`state`] | what a castle keeps apart from its rows |
//! | [`ui`], [`sections`], [`remote`], [`results`] | the panel |
//!
//! The Program installs the component once ([`Trust::install`]).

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

/// Named events (`05e` §10).
///
/// "trust-open-record": a Record to open in full; payload its uid (`Arc<str>`). The Program
/// places the Record's view.
pub const OPEN_RECORD: &str = "trust-open-record";
/// "trust-open": another component asks for a Trust Castle opened for something; payload an
/// [`Opening`] as text (`Arc<str>`, [`Opening::to_text`]): a Person's or an Organ's permitted
/// Transfer experience ("subject:person:r_…"), a profile's signed claim ("claim:{json}"), an
/// Organ's owner identity ("organ-root:r_…"), or sharing one piece of evidence
/// ("serving:{kind}:{0|1}:r_…"). The Program adds the castle and gives it the opening.
pub const OPEN: &str = "trust-open";

/// The size a new Trust Castle is placed at, in logical px.
pub const SIZE: [f32; 2] = [520.0, 540.0];

/// What a native item of the Trust Castle is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// The Trust Castle.
    #[default]
    Castle,
}

struct Shared {
    kept: PerItem<state::State>,
    /// What a castle not built yet was opened for.
    openings: RefCell<FxHashMap<ItemId, Opening>>,
}

/// The installed component and the state it keeps apart from its rows.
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
    /// Installs the component into Content's state.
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

    /// The builder of an item of `kind`.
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

    /// Opens castle `item` for something: at once when it is built, else when it first is.
    pub fn open(&self, w: &mut World, item: ItemId, opening: Opening) {
        match self.shared.kept.get(w, item) {
            Some(st) => st.open(w, &opening),
            None => {
                self.shared.openings.borrow_mut().insert(item, opening);
            }
        }
    }

    /// What castle `item`, not built yet, was opened for (from its saved settings): taken up when
    /// it is first built. Nothing for a castle that has state already.
    pub fn open_when_built(&self, w: &World, item: ItemId, opening: Opening) {
        if self.shared.kept.get(w, item).is_none() {
            self.shared.openings.borrow_mut().insert(item, opening);
        }
    }

    /// What castle `item` was opened for and has not taken up yet: the Program saves it with the
    /// item until it is taken (nothing else of a castle is saved: drafts and results are private).
    pub fn waiting_opening(&self, item: ItemId) -> Option<Opening> {
        self.shared.openings.borrow().get(&item).cloned()
    }

    /// An item was closed: its kept state goes, and a remote job it held is forgotten by the
    /// Cell. The Program then removes the item.
    pub fn close(&self, w: &mut World, item: ItemId) {
        if let Some(st) = self.shared.kept.get(w, item) {
            st.drop_remote(w);
        }
        self.shared.openings.borrow_mut().remove(&item);
        self.shared.kept.forget(w, item);
    }
}
