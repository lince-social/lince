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

pub const START_LESSON: &str = "instinct-start-lesson";
pub const OPEN_RECORD: &str = "instinct-open-record";
pub const OPEN_REFERENCE: &str = "instinct-open-reference";
pub const OPEN_KARMA: &str = "instinct-open-karma";

pub const OP_PREVIEW_CONFLICT: &str = "preview a handbook import with conflicts";
pub const OP_PREVIEW_CLEAN: &str = "preview a clean handbook import";
pub const OP_CANCEL_PREVIEW: &str = "cancel a handbook import preview";
pub const OP_IMPORT: &str = "import the handbook";
pub const OP_HABIT_PREVIEW: &str = "preview the daily habit";
pub const OP_HABIT_IMPORT: &str = "import the daily habit";
pub const OP_HABIT_COMPLETE: &str = "complete the daily habit";

pub const SIZE: [f32; 2] = [720.0, 520.0];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartLesson {
    pub page: Arc<str>,
    pub assisted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReaderDef {
    pub page: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Reader(ReaderDef),
}

pub type Progress = FxHashMap<Arc<str>, Arc<str>>;

pub(crate) struct Shared {
    #[expect(dead_code, reason = "kept for what the component adds under it")]
    scope: ScopeId,
    pub(crate) book: Signal<Rc<book::Book>>,
    pub(crate) progress: Signal<Rc<Progress>>,
    pub(crate) readers: reader::Store,
}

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

    pub fn set_book(&self, w: &mut World, book: book::Book) {
        w.set(self.shared.book, Rc::new(book));
    }

    pub fn set_progress(&self, w: &mut World, progress: Progress) {
        w.set(self.shared.progress, Rc::new(progress));
    }

    pub fn builder(&self, kind: Kind) -> Builder {
        match kind {
            Kind::Reader(def) => reader::reader(self.shared.clone(), def),
        }
    }

    pub fn settings(&self, w: &World, item: ItemId) -> Option<ReaderDef> {
        self.shared.readers.settings(w, item)
    }

    pub fn open(&self, w: &mut World, item: ItemId, reference: &str) -> bool {
        let book = w.peek(self.shared.book).unwrap_or_default();
        let Some(i) = book.find(reference) else {
            return false;
        };
        self.shared.readers.open(w, item, book.pages[i].id.clone())
    }

    pub fn close(&self, w: &mut World, item: ItemId) {
        self.shared.readers.forget(w, item);
    }
}
