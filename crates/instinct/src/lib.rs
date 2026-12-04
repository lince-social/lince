//! Instinct on the content core: the handbook reader with its two helpers, the handbook import
//! and the daily habit helper "Daily Cleaning Room". It depends on `lince-content` and the shared
//! controls of `lince-controls` only (`05x`).
//!
//! How the component works follows the design (`05ah` step 2): rows,
//! bindings, handlers and requests. The reader never reads a file: the Program gives it the book
//! ([`Instinct::set_book`]) and the learning progress ([`Instinct::set_progress`]). What it asks
//! of the Cell goes through typed runs ([`runs`]). What it asks of the Program — start a lesson,
//! open a Record, open Karma — goes out as named events ([`START_LESSON`], [`OPEN_RECORD`],
//! [`OPEN_REFERENCE`], [`OPEN_KARMA`]).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`book`] | the book's entries, the filter, links |
//! | [`reader`] | the reader: the chapter list, a page, moving around |
//! | [`import`] | the handbook import (I31–I43) |
//! | [`habit`] | the daily habit helper (I44–I62) |
//! | [`runs`] | the typed contract with the Program's adapter |

pub mod book;
pub mod habit;
pub mod import;
pub mod reader;
pub mod runs;

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use rustc_hash::FxHashMap;
use std::rc::Rc;
use std::sync::Arc;

/// The event that starts a page's lesson (I15, TU1): its payload is a [`StartLesson`].
pub const START_LESSON: &str = "instinct-start-lesson";
/// The event that opens a Record's full view (I18, I37): its payload is the Record's uid or slug,
/// an `Arc<str>`.
pub const OPEN_RECORD: &str = "instinct-open-record";
/// The event that opens the source view on an address or a reference (I18): an `Arc<str>`.
pub const OPEN_REFERENCE: &str = "instinct-open-reference";
/// The event that opens a Karma Castle (I61): its payload is the search text, an `Arc<str>`.
pub const OPEN_KARMA: &str = "instinct-open-karma";

/// The named operations the component reports for the tutorial (`World::report_operation`; I87, I97):
/// a handbook import previewed with conflicts or without, its preview cancelled, the import done;
/// the daily habit previewed without conflicts, imported, completed.
pub const OP_PREVIEW_CONFLICT: &str = "preview a handbook import with conflicts";
pub const OP_PREVIEW_CLEAN: &str = "preview a clean handbook import";
pub const OP_CANCEL_PREVIEW: &str = "cancel a handbook import preview";
pub const OP_IMPORT: &str = "import the handbook";
pub const OP_HABIT_PREVIEW: &str = "preview the daily habit";
pub const OP_HABIT_IMPORT: &str = "import the daily habit";
pub const OP_HABIT_COMPLETE: &str = "complete the daily habit";

/// The reader's size in the store (I1).
pub const SIZE: [f32; 2] = [720.0, 520.0];

/// What [`START_LESSON`] carries: the page and whether the lesson is Assisted (else Free).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartLesson {
    pub page: Arc<str>,
    pub assisted: bool,
}

/// A reader's saved settings (I25): the open entry, by name; none: the first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReaderDef {
    pub page: Option<Arc<str>>,
}

/// What a native item of Instinct is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The handbook reader (I1–I30), with the handbook import and the daily habit helper.
    Reader(ReaderDef),
}

/// Each page's learning progress by its name, as the reader writes it ("Visited", "Practiced",
/// "Skipped", "Unavailable").
pub type Progress = FxHashMap<Arc<str>, Arc<str>>;

/// What the readers share apart from any item's rows.
pub(crate) struct Shared {
    /// Owns the state that outlives items.
    #[expect(dead_code, reason = "kept for what the component adds under it")]
    scope: ScopeId,
    pub(crate) book: Signal<Rc<book::Book>>,
    pub(crate) progress: Signal<Rc<Progress>>,
    pub(crate) readers: reader::Store,
}

/// The installed component and the state it keeps apart from its rows.
#[derive(Clone)]
pub struct Instinct {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Instinct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Instinct").finish_non_exhaustive()
    }
}

impl Instinct {
    /// Installs the component into Content's state. Until the Program gives the book, a reader says
    /// that the handbook is being read.
    pub fn install(w: &mut World) -> Instinct {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let (book, progress) = w.within(scope, |w| {
            (
                w.signal(Rc::new(book::Book::default())),
                w.signal(Rc::new(Progress::default())),
            )
        });
        Instinct {
            shared: Rc::new(Shared {
                scope,
                book,
                progress,
                readers: reader::Store::default(),
            }),
        }
    }

    /// The book, once the Program has read the handbook (or failed to): every reader shows it.
    pub fn set_book(&self, w: &mut World, book: book::Book) {
        w.set(self.shared.book, Rc::new(book));
    }

    /// The learning progress (I15 changed): shown from the first frame, and again whenever a
    /// lesson records progress.
    pub fn set_progress(&self, w: &mut World, progress: Progress) {
        w.set(self.shared.progress, Rc::new(progress));
    }

    /// The builder of an item of `kind`.
    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Reader(def) => reader::reader(self.shared.clone(), def),
        }
    }

    /// A reader's settings to save with the workspace (I25).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<ReaderDef> {
        self.shared.readers.settings(w, item)
    }

    /// Opens the entry `reference` names in reader `item` (a link followed from elsewhere, I18);
    /// false when the book has no such entry or the item is not a reader.
    pub fn open(&self, w: &mut World, item: ItemId, reference: &str) -> bool {
        let book = w.peek(self.shared.book).unwrap_or_default();
        let Some(i) = book.find(reference) else {
            return false;
        };
        self.shared.readers.open(w, item, book.pages[i].id.clone())
    }

    /// The item was closed: what the component kept for it goes, and its runs with it.
    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.readers.forget(w, item);
    }
}
