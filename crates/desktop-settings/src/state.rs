//! What the editors keep apart from their rows: for each value its saved form (the Program's)
//! and its draft (what the user typed and switched), in signals of Content's root scope, so a
//! page built again starts from the draft it had.

use crate::model::{
    Command, Device, DisplayChoice, DisplayRow, Draft, ExternalRow, Focus, Gestures, Keyboard,
    Overview, Pointer, ProgramRow, Section, Setting, Tablet, Trial,
};
use lince_content::reactive::{RtExt, Signal};
use lince_content::world::World;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A draft's text fields and switches, each its own signal, and a count that moves when the
/// draft is put back from outside (Cancel, the saved value read again): fields then show it.
pub struct Form {
    pub texts: Vec<Signal<String>>,
    pub flags: Vec<Signal<u8>>,
    pub reset: Signal<u32>,
}

impl Form {
    pub(crate) fn new(w: &mut World, d: &Draft) -> Form {
        let texts = d.texts.iter().map(|t| w.signal(t.clone())).collect();
        let flags = d.flags.iter().map(|f| w.signal(*f)).collect();
        Form {
            texts,
            flags,
            reset: w.signal(0u32),
        }
    }

    /// Puts `d` in the draft and tells the fields.
    pub fn load(&self, w: &mut World, d: &Draft) {
        for (s, t) in self.texts.iter().zip(&d.texts) {
            w.set(*s, t.clone());
        }
        for (s, f) in self.flags.iter().zip(&d.flags) {
            w.set(*s, *f);
        }
        let n = w.peek(self.reset).unwrap_or(0);
        w.set(self.reset, n.wrapping_add(1));
    }

    /// The draft, tracked.
    pub fn read(&self, w: &mut World) -> Draft {
        Draft {
            texts: self.texts.iter().map(|s| w.get(*s)).collect(),
            flags: self.flags.iter().map(|s| w.get(*s)).collect(),
        }
    }

    /// The draft now, for a handler.
    pub fn peek(&self, w: &World) -> Draft {
        Draft {
            texts: self
                .texts
                .iter()
                .map(|s| w.peek(*s).unwrap_or_default())
                .collect(),
            flags: self
                .flags
                .iter()
                .map(|s| w.peek(*s).unwrap_or_default())
                .collect(),
        }
    }
}

/// A value as it is saved, and its draft.
pub struct Kept<T: Setting> {
    pub saved: Signal<T>,
    pub form: Form,
}

impl<T: Setting> Kept<T> {
    /// Made in Content's root scope: it outlives every page.
    pub fn new(w: &mut World, v: T) -> Rc<Kept<T>> {
        let root = w.rt.root();
        w.within(root, |w| {
            let form = Form::new(w, &v.draft());
            Rc::new(Kept {
                saved: w.signal(v),
                form,
            })
        })
    }

    /// The Program's newest saved value. The draft follows it unless the user changed it.
    pub fn load(&self, w: &mut World, v: T) {
        let untouched = w
            .peek(self.saved)
            .is_none_or(|old| old.draft() == self.form.peek(w));
        if untouched {
            self.form.load(w, &v.draft());
        }
        w.set(self.saved, v);
    }

    /// Whether the draft differs from what is saved, tracked.
    pub fn changed(&self, w: &mut World) -> bool {
        let saved = w.with(self.saved, T::draft);
        self.form.read(w) != saved
    }

    /// The draft back to what is saved.
    pub fn cancel(&self, w: &mut World) {
        if let Some(v) = w.peek(self.saved) {
            self.form.load(w, &v.draft());
        }
    }

    /// The value the draft stands for now, or the rule it breaks.
    pub fn parse(&self, w: &World) -> Result<T, String> {
        T::of(&self.form.peek(w))
    }

    /// Another value takes the place of the saved one and of the draft, whatever the draft held
    /// (an editor opened on another thing).
    pub fn replace(&self, w: &mut World, v: T) {
        self.form.load(w, &v.draft());
        w.set(self.saved, v);
    }

    /// The draft was saved as it stands: it is the saved value now. False when it does not read.
    pub fn accept(&self, w: &mut World) -> bool {
        match self.parse(w) {
            Ok(v) => {
                w.set(self.saved, v);
                true
            }
            Err(_) => false,
        }
    }
}

/// The values of a list, each with its draft, by key (a device, an action, a display).
pub struct Table<T: Setting> {
    rows: RefCell<Vec<(Arc<str>, Rc<Kept<T>>)>>,
    /// The keys in the order shown.
    pub keys: Signal<Vec<Arc<str>>>,
}

impl<T: Setting> Table<T> {
    fn new(w: &mut World) -> Table<T> {
        Table {
            rows: RefCell::default(),
            keys: w.signal(Vec::new()),
        }
    }

    /// The list now: a new key gets a draft, a key that stays keeps its own, one that is gone
    /// loses it.
    pub fn load(&self, w: &mut World, values: Vec<(Arc<str>, T)>) {
        let mut next: Vec<(Arc<str>, Rc<Kept<T>>)> = Vec::with_capacity(values.len());
        let mut old = self.rows.take();
        for (key, v) in &values {
            if next.iter().any(|(k, _)| k == key) {
                continue;
            }
            match old.iter().position(|(k, _)| k == key) {
                Some(at) => {
                    let row = old.swap_remove(at);
                    row.1.load(w, v.clone());
                    next.push(row);
                }
                None => next.push((key.clone(), Kept::new(w, v.clone()))),
            }
        }
        let keys: Vec<Arc<str>> = next.iter().map(|(k, _)| k.clone()).collect();
        *self.rows.borrow_mut() = next;
        w.set(self.keys, keys);
    }

    pub fn get(&self, key: &str) -> Option<Rc<Kept<T>>> {
        self.rows
            .borrow()
            .iter()
            .find(|(k, _)| &**k == key)
            .map(|(_, kept)| kept.clone())
    }

    /// Every row's draft back to what is saved.
    pub fn cancel(&self, w: &mut World) {
        let rows: Vec<Rc<Kept<T>>> = self
            .rows
            .borrow()
            .iter()
            .map(|(_, kept)| kept.clone())
            .collect();
        for kept in rows {
            kept.cancel(w);
        }
    }
}

/// What the Program says of the session the settings apply to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    /// Lince is the desktop on the displays themselves: the pointer can be warped, touch
    /// screens and tablets are read, the displays' arrangement is Lince's.
    pub physical: bool,
}

/// What an editor hands the Program: a change to save and apply.
pub type Sink = Rc<dyn Fn(&mut World, crate::model::Change)>;

/// Everything the installed component keeps.
pub struct Shared {
    pub focus: Rc<Kept<Focus>>,
    pub keyboard: Rc<Kept<Keyboard>>,
    pub pointer: Rc<Kept<Pointer>>,
    pub overview: Rc<Kept<Overview>>,
    pub gestures: Rc<Kept<Gestures>>,
    pub tablets: Table<Tablet>,
    /// The preference being written for a device that has none yet.
    pub new_tablet: Rc<Kept<Tablet>>,
    pub external: Table<Command>,
    pub external_rows: Signal<Vec<ExternalRow>>,
    pub programs: Table<Command>,
    pub program_rows: Signal<Vec<ProgramRow>>,
    pub displays: Table<DisplayChoice>,
    pub display_rows: Signal<Vec<DisplayRow>>,
    /// What is only tried for each display (a mode, off, a half turn), by its name: never saved.
    pub trials: Table<Trial>,
    /// The labels "Identify displays" shows.
    pub identify: Rc<crate::identify::State>,
    /// The external command and the session program whose editor shows, by key; empty: none.
    pub editing_external: Signal<Arc<str>>,
    pub editing_program: Signal<Arc<str>>,
    /// Each section's status line, by [`Section::index`].
    pub status: [Signal<Arc<str>>; 10],
    /// Whether each section's editor shows.
    pub open: [Signal<bool>; 10],
    /// Whether each accordion of the page is expanded: "Park desktop", then its groups in the
    /// order of [`crate::GROUPS`]; all closed at first, as before.
    pub expanded: [Signal<bool>; 8],
    /// The opening rules' list and editor.
    pub opening: crate::opening::State,
    /// The touch screens and tablets connected now; none while the host names no devices.
    pub devices: Signal<Option<Vec<Device>>>,
    pub notes: Signal<Notes>,
    pub sink: Sink,
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("desktop::Shared").finish_non_exhaustive()
    }
}

impl Shared {
    pub fn new(w: &mut World, sink: Sink) -> Rc<Shared> {
        let root = w.rt.root();
        let focus = Kept::new(w, Focus::default());
        let keyboard = Kept::new(w, Keyboard::default());
        let pointer = Kept::new(w, Pointer::default());
        let overview = Kept::new(w, Overview::default());
        let gestures = Kept::new(w, Gestures::default());
        let new_tablet = Kept::new(w, Tablet::default());
        let opening = crate::opening::State::new(w);
        w.within(root, |w| {
            let empty: Arc<str> = Arc::from("");
            Rc::new(Shared {
                focus,
                keyboard,
                pointer,
                overview,
                gestures,
                tablets: Table::new(w),
                new_tablet,
                external: Table::new(w),
                external_rows: w.signal(Vec::new()),
                programs: Table::new(w),
                program_rows: w.signal(Vec::new()),
                displays: Table::new(w),
                display_rows: w.signal(Vec::new()),
                trials: Table::new(w),
                identify: Rc::default(),
                editing_external: w.signal(empty.clone()),
                editing_program: w.signal(empty.clone()),
                status: std::array::from_fn(|_| w.signal(empty.clone())),
                open: std::array::from_fn(|_| w.signal(false)),
                expanded: std::array::from_fn(|_| w.signal(false)),
                opening,
                devices: w.signal(None),
                notes: w.signal(Notes::default()),
                sink,
            })
        })
    }

    /// Says `text` in section `s`'s status line.
    pub fn say(&self, w: &mut World, s: Section, text: &str) {
        w.set(self.status[s.index()], Arc::from(text));
    }

    /// Hands `change` to the Program.
    pub fn send(&self, w: &mut World, change: crate::model::Change) {
        (self.sink)(w, change);
    }
}
