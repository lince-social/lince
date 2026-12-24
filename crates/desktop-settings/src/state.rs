use crate::model::{
    Command, Device, DisplayChoice, DisplayRow, Draft, ExternalRow, Focus, Gestures, Keyboard,
    Overview, Pointer, ProgramRow, Section, Setting, Tablet, Trial,
};
use lince_content::reactive::{RtExt, Signal};
use lince_content::world::World;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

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

    pub fn read(&self, w: &mut World) -> Draft {
        Draft {
            texts: self.texts.iter().map(|s| w.get(*s)).collect(),
            flags: self.flags.iter().map(|s| w.get(*s)).collect(),
        }
    }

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

pub struct Kept<T: Setting> {
    pub saved: Signal<T>,
    pub form: Form,
}

impl<T: Setting> Kept<T> {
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

    pub fn load(&self, w: &mut World, v: T) {
        let untouched = w
            .peek(self.saved)
            .is_none_or(|old| old.draft() == self.form.peek(w));
        if untouched {
            self.form.load(w, &v.draft());
        }
        w.set(self.saved, v);
    }

    pub fn changed(&self, w: &mut World) -> bool {
        let saved = w.with(self.saved, T::draft);
        self.form.read(w) != saved
    }

    pub fn cancel(&self, w: &mut World) {
        if let Some(v) = w.peek(self.saved) {
            self.form.load(w, &v.draft());
        }
    }

    pub fn parse(&self, w: &World) -> Result<T, String> {
        T::of(&self.form.peek(w))
    }

    pub fn replace(&self, w: &mut World, v: T) {
        self.form.load(w, &v.draft());
        w.set(self.saved, v);
    }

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

pub struct Table<T: Setting> {
    rows: RefCell<Vec<(Arc<str>, Rc<Kept<T>>)>>,
    pub keys: Signal<Vec<Arc<str>>>,
}

impl<T: Setting> Table<T> {
    fn new(w: &mut World) -> Table<T> {
        Table {
            rows: RefCell::default(),
            keys: w.signal(Vec::new()),
        }
    }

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub physical: bool,
}

pub type Sink = Rc<dyn Fn(&mut World, crate::model::Change)>;

pub struct Shared {
    pub focus: Rc<Kept<Focus>>,
    pub keyboard: Rc<Kept<Keyboard>>,
    pub pointer: Rc<Kept<Pointer>>,
    pub overview: Rc<Kept<Overview>>,
    pub gestures: Rc<Kept<Gestures>>,
    pub tablets: Table<Tablet>,
    pub new_tablet: Rc<Kept<Tablet>>,
    pub external: Table<Command>,
    pub external_rows: Signal<Vec<ExternalRow>>,
    pub programs: Table<Command>,
    pub program_rows: Signal<Vec<ProgramRow>>,
    pub displays: Table<DisplayChoice>,
    pub display_rows: Signal<Vec<DisplayRow>>,
    pub trials: Table<Trial>,
    pub identify: Rc<crate::identify::State>,
    pub editing_external: Signal<Arc<str>>,
    pub editing_program: Signal<Arc<str>>,
    pub status: [Signal<Arc<str>>; 10],
    pub open: [Signal<bool>; 10],
    pub expanded: [Signal<bool>; 8],
    pub opening: crate::opening::State,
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

    pub fn say(&self, w: &mut World, s: Section, text: &str) {
        w.set(self.status[s.index()], Arc::from(text));
    }

    pub fn send(&self, w: &mut World, change: crate::model::Change) {
        (self.sink)(w, change);
    }
}
