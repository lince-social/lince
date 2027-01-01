use crate::actions::{DraftAssertion, RecordAction};
use crate::host::{self, AssertionDraftHandle};
use crate::kit;
use crate::queries::{FIND, Narrow, RecordQuery};
use crate::view::{self, ViewDef, ViewStore};
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId};
use lince_content::list::ListDef;
use lince_content::reactive::{Memo, RtExt, Signal};
use lince_content::rows::{Live, NIL, NodeIdx, NodeKind, Role, Semantics};
use lince_content::store::ReceiptState;
use lince_content::style::{Align, LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::text::keys::keysym;
use lince_content::view_state::PerItem;
use lince_content::vocab::{ItemId, Mods, PopupSide, layer};
use lince_content::world::{Builder, FieldBinding, World};
use lince_controls::look;
use lince_controls::popup::{self, PopupDef};
use rustc_hash::FxHashMap;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const SIZE: [f32; 2] = [560.0, 680.0];
pub const MIN_HEIGHT: f32 = 120.0;
pub const MAX_HEIGHT: f32 = 1_000.0;
const FIELDS_MAX: f32 = 860.0;
pub const LINE_MAX: usize = 4_096;
pub const TEXT_MAX: usize = 65_536;
pub const ROWS_MAX: usize = 40;
pub const LIST_SIZE: [f32; 2] = [360.0, 280.0];
const ROW_H: f32 = 32.0;
const KP_ENTER: u32 = 0xff8d;

pub const HEADING: &str = "Find or create a Record";
pub const READY: &str = "Enter opens the selected match. Create saves a new Record.";
pub const CREATING: &str = "Creating…";
pub const COMPOSING: &str = "Finish editing before creating the Record";
pub const BAD_ESTIMATE: &str = "Enter an estimate in minutes";
pub const NO_RECORD: &str = "The Organ did not return the new Record";
pub const NO_MATCHES: &str = "No matches. Create a Record with these values.";
pub const LOADING: &str = "Loading Records…";
pub const COMMAND_HEADING: &str = "Find or create a Command";
pub const COMMAND_READY: &str = "Type a title or slug to find a saved Command. Enter opens the selected match. Create saves a new Command.";
pub const COMMAND_COMPOSING: &str = "Finish editing before creating the Command";
pub const NO_COMMANDS: &str = "No matches. Create a Command with these values.";
pub const OPENING_COMMAND: &str = "Opening the Command…";
pub const TO_COMMAND: &str = "Find or create a Command instead";
pub const TO_RECORD: &str = "Find or create a Record instead";
pub const NEW_RECORD: &str = "New Record";
pub const SCRIPT_MIN: f32 = 140.0;

pub const COMMAND_CHOSEN: &str = "command-chosen";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandChosen {
    pub castle: ItemId,
    pub record: RecordId,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Record,
    Command,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CastleDef {
    pub record: Option<RecordId>,
    pub sub: SubId,
    pub find: SubId,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Input {
    Title,
    Slug,
    Quantity,
    Description,
    Start,
    Due,
    Estimate,
}

impl Input {
    pub const ALL: [Input; 7] = [
        Input::Title,
        Input::Slug,
        Input::Quantity,
        Input::Description,
        Input::Start,
        Input::Due,
        Input::Estimate,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Input::Title => "Title",
            Input::Slug => "Slug",
            Input::Quantity => "Quantity",
            Input::Description => "Description",
            Input::Start => "Start",
            Input::Due => "Due",
            Input::Estimate => "Estimate (minutes)",
        }
    }

    pub fn label_in(self, mode: Mode) -> &'static str {
        match (self, mode) {
            (Input::Description, Mode::Command) => "Shell script",
            _ => self.label(),
        }
    }

    pub fn field(self) -> &'static str {
        match self {
            Input::Title => "head",
            Input::Slug => "slug",
            Input::Quantity => "quantity",
            Input::Description => "body",
            Input::Start => "start_date",
            Input::Due => "due_date",
            Input::Estimate => "estimate_min",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowKey {
    id: u32,
    log: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
    Field(Input),
    Row(u32, u8),
}

pub struct CastleState {
    pub record: Signal<Option<RecordId>>,
    pub mode: Signal<Mode>,
    original: Cell<Option<RecordId>>,
    texts: RefCell<FxHashMap<Slot, String>>,
    rows: Signal<Vec<RowKey>>,
    next_row: Cell<u32>,
    identity: RefCell<Arc<str>>,
    pending: Signal<bool>,
    message: Signal<Option<Arc<str>>>,
    hidden: Signal<bool>,
    highlight: Signal<u32>,
    opened: Cell<bool>,
    slug_caret: Cell<Option<usize>>,
}

impl CastleState {
    fn can_change(&self, w: &mut World) -> bool {
        if w.peek(self.pending).unwrap_or(true) {
            return false;
        }
        if let Some(record) = w.peek(self.record).flatten()
            && ["head", "body"]
                .iter()
                .filter_map(|key| w.schema.id(key))
                .any(|field| {
                    w.save_status(record, field) != lince_content::text::session::SaveStatus::Clean
                })
        {
            w.notices
                .push("Save the current Record before opening another.".into());
            return false;
        }
        true
    }

    pub fn select(&self, w: &mut World, record: RecordId) -> bool {
        if w.peek(self.record) == Some(Some(record)) {
            return true;
        }
        self.change_selection(w, Some(record))
    }

    pub fn clear_deleted(&self, w: &mut World, record: RecordId) -> bool {
        if w.peek(self.record) != Some(Some(record)) || !self.change_selection(w, None) {
            return false;
        }
        self.opened.set(false);
        *self.identity.borrow_mut() = identity();
        true
    }

    fn change_selection(&self, w: &mut World, record: Option<RecordId>) -> bool {
        if !self.can_change(w) {
            return false;
        }
        self.original.set(None);
        self.texts.borrow_mut().clear();
        w.set(self.rows, Vec::new());
        w.set(self.message, None);
        w.set(self.mode, Mode::Record);
        w.set(self.record, record);
        true
    }

    fn new_record(&self, w: &mut World, record: RecordId, slug: Option<(&str, usize)>) {
        self.original.set(Some(record));
        self.opened.set(false);
        *self.identity.borrow_mut() = identity();
        if let Some((text, caret)) = slug {
            self.texts
                .borrow_mut()
                .insert(Slot::Field(Input::Slug), text.to_owned());
            self.slug_caret.set(Some(caret));
        }
        w.set(self.mode, Mode::Record);
        w.set(self.record, None);
    }
}

#[derive(Default)]
pub struct CastleStore {
    items: PerItem<CastleState>,
    defs: RefCell<FxHashMap<ItemId, CastleDef>>,
}

impl CastleStore {
    pub(crate) fn state(&self, w: &mut World, item: ItemId, def: &CastleDef) -> Rc<CastleState> {
        self.defs.borrow_mut().insert(item, def.clone());
        let (record, mode) = (def.record, def.mode);
        self.items.get_or_make(w, item, |w| CastleState {
            record: w.signal(record),
            mode: w.signal(mode),
            original: Cell::new(None),
            texts: RefCell::default(),
            rows: w.signal(Vec::new()),
            next_row: Cell::new(1),
            identity: RefCell::new(identity()),
            pending: w.signal(false),
            message: w.signal(None),
            hidden: w.signal(false),
            highlight: w.signal(0),
            opened: Cell::new(false),
            slug_caret: Cell::new(None),
        })
    }

    pub fn settings(&self, w: &World, item: ItemId) -> Option<CastleDef> {
        let def = self.defs.borrow().get(&item).cloned()?;
        let state = self.items.get(w, item);
        let record = state
            .as_ref()
            .and_then(|s| w.peek(s.record))
            .unwrap_or(def.record);
        let mode = state
            .as_ref()
            .and_then(|s| w.peek(s.mode))
            .unwrap_or(def.mode);
        Some(CastleDef {
            record,
            mode,
            ..def
        })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.items.forget(w, item);
        self.defs.borrow_mut().remove(&item);
    }
}

pub fn identity() -> Arc<str> {
    kit::new_id("r")
}

pub fn castle(def: CastleDef, store: Rc<CastleStore>, views: Rc<ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let st = store.state(w, item, &def);
        let (sub, find) = (def.sub, def.find);
        let views = views.clone();
        w.effect(move |w| {
            let record = w.get(st.record);
            let mode = w.get(st.mode);
            w.untrack(|w| {
                if views.def(item).is_some_and(|d| Some(d.record) != record) {
                    w.unsubscribe(sub);
                    views.forget(w, item);
                }
                w.item_record(item, record);
                if let Some(r) = record {
                    w.unsubscribe(find);
                    let bar = kit::row(w, root, 8.0);
                    let s = st.clone();
                    kit::form_button(w, bar, NEW_RECORD, move |w| {
                        if s.can_change(w) {
                            s.new_record(w, r, None);
                        }
                    });
                    view::view(ViewDef::new(r, sub), views.clone())(w, item, root);
                } else {
                    form(w, item, root, &st, find, mode);
                }
            });
        });
    })
}

pub(crate) fn search_slug(w: &mut World, input: NodeIdx, record: RecordId, text: &str) -> bool {
    let item = w.rows.item[input as usize];
    let Some(st) = w.ext::<CastleStore>().and_then(|s| s.items.get(w, item)) else {
        return false;
    };
    if let Some(field) = w.fields.get(&input)
        && !field.field.is_composing()
    {
        let caret = field.field.selection_bytes().0;
        if st.can_change(w) {
            st.new_record(w, record, Some((text, caret)));
        } else if let Some(slug) = w.schema.id("slug") {
            w.set_field_text(input, &w.store.peek(record, slug).display());
        }
    }
    true
}

struct Form {
    item: ItemId,
    find: SubId,
    inputs: RefCell<FxHashMap<Slot, NodeIdx>>,
    draft: RefCell<Option<Rc<dyn AssertionDraftHandle>>>,
    popup: Cell<Option<ItemId>>,
    anchor: Cell<Option<NodeIdx>>,
    list: Cell<Option<NodeIdx>>,
    rows_at: RefCell<FxHashMap<u32, NodeIdx>>,
    live: Cell<bool>,
    closing: Cell<bool>,
    mode: Mode,
    built: Signal<u32>,
}

impl Form {
    fn node(&self, s: Slot) -> Option<NodeIdx> {
        self.inputs.borrow().get(&s).copied()
    }

    fn text(&self, w: &World, s: Slot) -> String {
        self.node(s)
            .and_then(|n| w.field_text(n))
            .unwrap_or("")
            .to_string()
    }

    fn composing(&self, w: &World) -> bool {
        self.inputs
            .borrow()
            .values()
            .any(|n| w.fields.get(n).is_some_and(|f| f.field.is_composing()))
    }

    fn close_popup(&self, w: &mut World) {
        if let Some(p) = self.popup.take() {
            self.closing.set(true);
            popup::close(w, p);
            self.closing.set(false);
        }
        self.anchor.set(None);
        self.list.set(None);
    }
}

fn row_visual(on: bool) -> Visual {
    kit::button_visual(if on { look::PRIMARY_FILL } else { 0 })
}

fn set_highlight(w: &mut World, st: &CastleState, fm: &Form, to: u32) {
    let from = w.peek(st.highlight).unwrap_or(0);
    if from == to {
        return;
    }
    w.set(st.highlight, to);
    let (a, b) = {
        let rows = fm.rows_at.borrow();
        (rows.get(&from).copied(), rows.get(&to).copied())
    };
    if let Some(n) = a {
        w.set_visual(n, row_visual(false));
    }
    if let Some(n) = b {
        w.set_visual(n, row_visual(true));
    }
}

fn modified(mods: Mods) -> bool {
    [Mods::SHIFT, Mods::CTRL, Mods::ALT, Mods::SUPER]
        .iter()
        .any(|m| mods.has(*m))
}

fn caption(w: &mut World, parent: NodeIdx, s: &str) {
    w.label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::BODY, kit::INK),
        s,
    );
}

fn input(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<CastleState>,
    name: &str,
    multiline: bool,
    script: bool,
    text: &str,
) -> NodeIdx {
    let mut l = LayoutStyle::default().w(Sizing::Fill(1.0)).pad(6.0);
    l.min[1] = if script {
        SCRIPT_MIN
    } else if multiline {
        100.0
    } else {
        32.0
    };
    let size = if name == Input::Title.label() {
        22.0
    } else {
        16.0
    };
    let style = if script {
        TextStyle {
            face: w.mono_face,
            size: 14.0,
            line_height: 1.35,
            colour: kit::INK,
        }
    } else {
        kit::text(size, kit::INK)
    };
    let f = w.field(
        parent,
        l,
        kit::editor_visual(),
        style,
        FieldBinding::Local,
        multiline,
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = if multiline { TEXT_MAX } else { LINE_MAX };
    }
    if !text.is_empty() {
        w.set_field_text(f, text);
    }
    let (pending, name): (Signal<bool>, Arc<str>) = (st.pending, Arc::from(name));
    w.effect(move |w| {
        let off = w.get(pending);
        w.untrack(|w| {
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some(name.clone()),
                    disabled: off,
                    ..Default::default()
                },
            )
        });
    });
    w.rows.handlers.entry(f).or_default().key_mods =
        Some(Rc::new(move |w: &mut World, _n, ks, _mods, _repeat| {
            w.peek(pending).unwrap_or(false) && ks != keysym::TAB
        }));
    f
}

fn form(w: &mut World, item: ItemId, root: NodeIdx, st: &Rc<CastleState>, find: SubId, mode: Mode) {
    let command = mode == Mode::Command;
    let heading = if command { COMMAND_HEADING } else { HEADING };
    let embedded = w.rows.parent[root as usize] != NIL;
    if !embedded {
        let free = w.items.get(&item).is_none_or(|it| it.owner.is_none());
        w.effect(move |w| {
            let mut l = LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fit);
            l.min[1] = MIN_HEIGHT;
            l.max[1] = if free {
                MAX_HEIGHT.min(w.item_size(item)[1]).max(MIN_HEIGHT)
            } else {
                MAX_HEIGHT
            };
            w.untrack(|w| w.set_layout(root, l));
        });
    }
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(12.0)
            .gap(8.0),
        Visual {
            fill: kit::PANEL,
            ..Visual::NONE
        },
    );
    w.semantics(
        frame,
        Semantics {
            role: Role::Group,
            name: Some(heading.into()),
            ..Default::default()
        },
    );
    let top = look::wrap_row(w, frame);
    let h = w.label(
        top,
        LayoutStyle::default().w(Sizing::Fill(1.0)).min_w(210.),
        kit::text(kit::TITLE, kit::INK),
        heading,
    );
    w.semantics(
        h,
        Semantics {
            role: Role::Label,
            name: Some(heading.into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    look::named_button(
        w,
        top,
        if command { "Records" } else { "Commands" },
        if command { TO_RECORD } else { TO_COMMAND },
        move |w| {
            if !w.peek(s.pending).unwrap_or(false) {
                w.set(s.message, None);
                w.set(s.mode, if command { Mode::Record } else { Mode::Command });
            }
        },
    );
    let built = w.signal(0u32);
    let fm = Rc::new(Form {
        item,
        find,
        inputs: RefCell::default(),
        draft: RefCell::new(None),
        popup: Cell::new(None),
        anchor: Cell::new(None),
        list: Cell::new(None),
        rows_at: RefCell::default(),
        live: Cell::new(true),
        closing: Cell::new(false),
        mode,
        built,
    });

    let mut sl = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0))
        .gap(8.0)
        .scroll_y();
    sl.max[1] = FIELDS_MAX;
    let fields = w.node(frame, NodeKind::Scroll, sl, Visual::NONE);
    let saved = |s: Slot| st.texts.borrow().get(&s).cloned().unwrap_or_default();
    let add = |w: &mut World, parent: NodeIdx, i: Input| {
        let col = kit::column(w, parent, look::INPUT_PAD);
        let caption_row = look::row(w, col, look::INPUT_PAD);
        if matches!(i, Input::Start | Input::Due | Input::Estimate) {
            w.set_layout(
                caption_row,
                w.layout_of(caption_row).min_h(look::BUTTON_MIN_H),
            );
        }
        caption(w, caption_row, i.label_in(mode));
        let f = input(
            w,
            col,
            st,
            i.label_in(mode),
            i == Input::Description,
            command && i == Input::Description,
            &saved(Slot::Field(i)),
        );
        fm.inputs.borrow_mut().insert(Slot::Field(i), f);
        if matches!(i, Input::Start | Input::Due)
            && let Some(choice) = host::date_choice(w)
        {
            let pending = st.pending;
            let under = caption_row;
            (choice.0)(
                w,
                under,
                if i == Input::Start {
                    "Start date"
                } else {
                    "Due date"
                },
                Rc::new(move |w: &mut World| {
                    w.field_text(f)
                        .and_then(|t| crate::date::parse_iso(t.trim()))
                }),
                Rc::new(move |w: &mut World, day| {
                    if !w.peek(pending).unwrap_or(false) {
                        w.set_field_text(f, &crate::date::iso(day));
                    }
                }),
            );
        }
    };
    add(w, fields, Input::Title);
    if command {
        add(w, fields, Input::Slug);
        add(w, fields, Input::Description);
    } else {
        let pair = w.node(
            fields,
            NodeKind::Box,
            LayoutStyle::wrap().w(Sizing::Fill(1.0)).gaps(8.0, 6.0),
            Visual::NONE,
        );
        for i in [Input::Slug, Input::Quantity] {
            let cell = w.node(
                pair,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.0)).min_w(100.0),
                Visual::NONE,
            );
            add(w, cell, i);
        }
        if let Some(d) = host::assertion_draft(w) {
            let col = kit::column(w, fields, 6.0);
            let handle = (d.0)(w, col);
            *fm.draft.borrow_mut() = Some(handle);
        }
        add(w, fields, Input::Description);
        look::section_heading(w, fields, "Planning");
        let properties = look::wrap_row(w, fields);
        w.set_layout(
            properties,
            w.layout_of(properties).align(Align::Start, Align::End),
        );
        for i in [Input::Start, Input::Due, Input::Estimate] {
            let cell = w.node(
                properties,
                NodeKind::Box,
                look::column_layout().min_w(148.),
                Visual::NONE,
            );
            add(w, cell, i);
        }
        rows(w, fields, st, &fm);
    }

    let message = st.message;
    let status = w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::SMALL, kit::INK),
        move |w| {
            w.get(message)
                .unwrap_or_else(|| Arc::from(if command { COMMAND_READY } else { READY }))
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let buttons = kit::row(w, frame, 8.0);
    let (s, f) = (st.clone(), fm.clone());
    look::action_button(
        w,
        buttons,
        "Create",
        st.pending,
        look::ActionStyle::Primary,
        move |w| create(w, &s, &f),
    );
    if !embedded || st.original.get().is_some() {
        let (s, f) = (st.clone(), fm.clone());
        kit::form_button(w, buttons, kit::tr(kit::Tr::Cancel), move |w| {
            if w.peek(s.pending).unwrap_or(false) {
                return;
            }
            match s.original.get() {
                Some(record) => show(w, &s, &f, record),
                None => w.remove(&[item]),
            }
        });
    }
    let (pending, f2) = (st.pending, fm.clone());
    w.effect(move |w| {
        let on = w.get(pending);
        let handle = f2.draft.borrow().clone();
        if let Some(h) = handle {
            w.untrack(|w| h.set_disabled(w, on));
        }
    });

    matches(w, st, &fm);
    keep_texts(w, st, &fm);
    if !st.opened.replace(true) && (!embedded || st.original.get().is_some()) {
        let caret = st.slug_caret.take();
        let input = if caret.is_some() {
            Input::Slug
        } else {
            Input::Title
        };
        if let Some(n) = fm.node(Slot::Field(input)) {
            w.focus_field(n);
            if let Some(at) = caret
                && let Some(field) = w.fields.get_mut(&n)
            {
                field.field.area_mut().caret_to_byte(at);
            }
        }
    }
}

fn keep_texts(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>) {
    let (s, f) = (st.clone(), fm.clone());
    w.on_cleanup(move |w| {
        f.live.set(false);
        f.close_popup(w);
        if w.peek(s.record).flatten().is_some() {
            return;
        }
        let slots: Vec<(Slot, NodeIdx)> = f.inputs.borrow().iter().map(|(k, n)| (*k, *n)).collect();
        let mut texts = s.texts.borrow_mut();
        for (slot, n) in slots {
            if let Some(t) = w.field_text(n) {
                texts.insert(slot, t.to_string());
            }
        }
    });
}

fn rows(w: &mut World, parent: NodeIdx, st: &Rc<CastleState>, fm: &Rc<Form>) {
    let col = kit::column(w, parent, 6.0);
    let (s, f) = (st.clone(), fm.clone());
    let keys = st.rows;
    kit::keyed(
        w,
        col,
        move |w| w.get(keys),
        move |w, parent, key| row(w, parent, &s, &f, key),
    );
    let add = kit::column(w, parent, 8.0);
    for (label, log) in [("Add assignee", false), ("Add work log", true)] {
        let s = st.clone();
        let b = kit::form_button(w, add, label, move |w| {
            if w.peek(s.pending).unwrap_or(false) {
                return;
            }
            let mut all = w.peek(s.rows).unwrap_or_default();
            if all.iter().filter(|r| r.log == log).count() >= ROWS_MAX {
                return;
            }
            let id = s.next_row.get();
            s.next_row.set(id + 1);
            all.push(RowKey { id, log });
            w.set(s.rows, all);
        });
        w.set_layout(
            b,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .pad(6.0)
                .min_h(32.0)
                .align(
                    lince_content::style::Align::Start,
                    lince_content::style::Align::Centre,
                ),
        );
    }
}

fn row(
    w: &mut World,
    parent: NodeIdx,
    st: &Rc<CastleState>,
    fm: &Rc<Form>,
    key: RowKey,
) -> NodeIdx {
    let r = kit::column(w, parent, 6.0);
    w.semantics(
        r,
        Semantics {
            role: Role::Group,
            name: Some((if key.log { "Work log" } else { "Assignee" }).into()),
            ..Default::default()
        },
    );
    let parts: &[&str] = if key.log {
        &[
            "Work started (date, time and timezone)",
            "Work ended (optional)",
        ]
    } else {
        &["Assignee (slug or identity)"]
    };
    for (i, name) in parts.iter().enumerate() {
        let slot = Slot::Row(key.id, i as u8);
        let text = st.texts.borrow().get(&slot).cloned().unwrap_or_default();
        caption(w, r, name);
        let f = input(w, r, st, name, false, false, &text);
        fm.inputs.borrow_mut().insert(slot, f);
    }
    let rows_built = w.peek(fm.built).unwrap_or(0);
    w.set(fm.built, rows_built.wrapping_add(1));
    let s = st.clone();
    kit::form_button(w, r, kit::tr(kit::Tr::Remove), move |w| {
        if w.peek(s.pending).unwrap_or(false) {
            return;
        }
        let all: Vec<RowKey> = w
            .peek(s.rows)
            .unwrap_or_default()
            .into_iter()
            .filter(|k| *k != key)
            .collect();
        w.set(s.rows, all);
        s.texts
            .borrow_mut()
            .retain(|slot, _| !matches!(slot, Slot::Row(id, _) if *id == key.id));
    });
    let f = fm.clone();
    w.on_cleanup(move |_| {
        f.inputs
            .borrow_mut()
            .retain(|slot, _| !matches!(slot, Slot::Row(id, _) if *id == key.id))
    });
    r
}

fn matches(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>) {
    let (item, find) = (fm.item, fm.find);
    let f = fm.clone();
    let rows = st.rows;
    let conditions: Memo<(Vec<(Arc<str>, Arc<str>)>, Narrow)> = w.memo(move |w| {
        let mut c = Vec::new();
        for i in Input::ALL {
            let t = typed(w, &f, Slot::Field(i));
            if !t.is_empty() {
                c.push((Arc::from(i.field()), Arc::from(t)));
            }
        }
        let mut narrow = Narrow {
            commands: f.mode == Mode::Command,
            ..Narrow::default()
        };
        let draft = f.draft.borrow().clone();
        if let Some(h) = draft {
            for entry in h.entries(w) {
                if let Some(a) = DraftAssertion::from_entry(&entry) {
                    let part = |p: &Option<Arc<str>>| {
                        Arc::<str>::from(p.as_deref().unwrap_or("").trim().to_lowercase())
                    };
                    narrow.assertions.push([
                        Arc::from(a.predicate.trim().to_lowercase()),
                        part(&a.object),
                        Arc::from(a.quantity.as_deref().unwrap_or("").trim()),
                        part(&a.unit),
                    ]);
                }
            }
        }
        let _ = w.get(f.built);
        for key in w.get(rows) {
            let first = typed(w, &f, Slot::Row(key.id, 0));
            if key.log {
                let second = typed(w, &f, Slot::Row(key.id, 1));
                if !first.is_empty() || !second.is_empty() {
                    narrow.logs.push((Arc::from(first), Arc::from(second)));
                }
            } else if !first.is_empty() {
                narrow.assignees.push(Arc::from(first));
            }
        }
        (c, narrow)
    });
    let fields: Arc<[FieldId]> = ["head", "slug"]
        .iter()
        .filter_map(|n| w.schema.id(n))
        .collect();
    let demand = SubDemand {
        live: true,
        window: 0..FIND,
        fields,
        keys_only: false,
    };
    w.keep_rows_on_reissue(find);
    let hidden = st.hidden;
    let (s, f) = (st.clone(), fm.clone());
    w.effect(move |w| {
        let (c, narrow) = w.read(conditions);
        w.untrack(|w| {
            w.open_query(
                item,
                find,
                RecordQuery::Find {
                    conditions: c,
                    narrow,
                }
                .to_query(),
                demand.clone(),
            );
            set_highlight(w, &s, &f, 0);
            if let Some(list) = f.list.get() {
                w.list_scroll_to(list, 0);
            }
            w.set(hidden, false);
        });
    });
    let f = fm.clone();
    let which: Memo<Option<NodeIdx>> = w.memo(move |w| {
        let focus = w.focus_tracked();
        let at = w.focus.map(|(i, _)| i);
        if at.is_some() && at == f.popup.get() {
            return f.anchor.get();
        }
        [Input::Title, Input::Slug]
            .into_iter()
            .filter_map(|i| f.node(Slot::Field(i)))
            .find(|n| at == Some(item) && focus == Some(*n))
    });
    let f = fm.clone();
    w.effect(move |w| {
        let _ = w.focus_tracked();
        let at = w.focus.map(|(i, _)| i);
        if at.is_some()
            && at == f.popup.get()
            && let Some(a) = f.anchor.get()
        {
            w.untrack(|w| w.set_focus(Some(a)));
        }
    });
    let (s, f) = (st.clone(), fm.clone());
    w.effect(move |w| {
        if w.read(which).is_some() {
            w.untrack(|w| {
                set_highlight(w, &s, &f, 0);
                w.set(hidden, false);
            });
        }
    });
    let (s, f) = (st.clone(), fm.clone());
    w.effect(move |w| {
        let _ = w.sub_keys(find);
        w.untrack(|w| set_highlight(w, &s, &f, 0));
    });
    let pending = st.pending;
    let anchor = w.memo(move |w| {
        if w.get(pending) || w.get(hidden) {
            return None;
        }
        let node = w.read(which)?;
        let count = w.sub_keys(find).len().clamp(1, 6);
        Some((node, count))
    });
    let (s, f) = (st.clone(), fm.clone());
    w.effect(move |w| {
        let a = w.read(anchor);
        w.untrack(|w| {
            f.close_popup(w);
            if let Some((a, count)) = a {
                open_matches(w, &s, &f, a, count);
            }
        });
    });
    for i in [Input::Title, Input::Slug] {
        let Some(n) = fm.node(Slot::Field(i)) else {
            continue;
        };
        let (s, f) = (st.clone(), fm.clone());
        w.rows.handlers.entry(n).or_default().key_mods =
            Some(Rc::new(move |w: &mut World, n, ks, mods, repeat| {
                list_key(w, &s, &f, n, ks, mods, repeat)
            }));
    }
}

fn typed(w: &mut World, fm: &Form, slot: Slot) -> String {
    let Some(n) = fm.node(slot) else {
        return String::new();
    };
    w.field_value(n)
        .map(|(t, _)| t.trim().to_lowercase())
        .unwrap_or_default()
}

fn list_key(
    w: &mut World,
    st: &Rc<CastleState>,
    fm: &Rc<Form>,
    n: NodeIdx,
    ks: u32,
    mods: Mods,
    repeat: bool,
) -> bool {
    if w.peek(st.pending).unwrap_or(false) {
        return ks != keysym::TAB;
    }
    if modified(mods) || w.fields.get(&n).is_some_and(|f| f.field.is_composing()) {
        return false;
    }
    let hidden = w.peek(st.hidden).unwrap_or(false);
    let count = (w.sub_keys(fm.find).len() as u32).min(FIND);
    match ks {
        keysym::UP | keysym::DOWN => {
            if hidden {
                w.set(st.hidden, false);
            } else if !repeat && count > 0 {
                let h = w.peek(st.highlight).unwrap_or(0).min(count - 1);
                let next = if ks == keysym::UP {
                    h.saturating_sub(1)
                } else {
                    (h + 1).min(count - 1)
                };
                set_highlight(w, st, fm, next);
                if let Some(list) = fm.list.get() {
                    w.list_scroll_to(list, next);
                }
            }
            true
        }
        keysym::RETURN | KP_ENTER => {
            if hidden {
                w.set(st.hidden, false);
                return true;
            }
            let h = w.peek(st.highlight).unwrap_or(0);
            let record = w
                .sub_keys(fm.find)
                .get(h as usize)
                .map(|k| w.sub_record(fm.find, *k).unwrap_or(*k));
            if let Some(r) = record {
                choose_match(w, st, fm, r);
            }
            true
        }
        keysym::ESCAPE => {
            w.set(st.hidden, true);
            true
        }
        _ => false,
    }
}

fn open_matches(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>, anchor: NodeIdx, count: usize) {
    let (s, f) = (st.clone(), fm.clone());
    let build: Builder = Rc::new(move |w: &mut World, _item, root| matches_rows(w, root, &s, &f));
    let (s, f) = (st.clone(), fm.clone());
    let on_close: popup::OnClose = Rc::new(move |w: &mut World| {
        if !f.closing.get() && f.live.get() {
            f.popup.set(None);
            f.anchor.set(None);
            f.list.set(None);
            w.set(s.hidden, true);
        }
    });
    let p = popup::open(
        w,
        anchor,
        PopupDef {
            title: "Matches".into(),
            size: [LIST_SIZE[0], (ROW_H * (count + 1) as f32).min(LIST_SIZE[1])],
            side: PopupSide::Below,
            layer: layer::MENU,
        },
        build,
        Some(on_close),
    );
    fm.popup.set(p);
    fm.anchor.set(p.map(|_| anchor));
}

fn matches_rows(w: &mut World, root: NodeIdx, st: &Rc<CastleState>, fm: &Rc<Form>) {
    let find = fm.find;
    let col = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(4.0)
            .gap(2.0)
            .clip(),
        Visual {
            fill: kit::PANEL,
            ..kit::field_visual()
        },
    );
    let (head, slug) = (w.schema.id("head"), w.schema.id("slug"));
    let (s, f) = (st.clone(), fm.clone());
    let row: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let record = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.sub_keys(find)
                    .get(i)
                    .map(|k| w.sub_record(find, *k).unwrap_or(*k))
            });
            let r = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fixed(ROW_H)),
                Visual::NONE,
            );
            let label = move |w: &mut World| -> Arc<str> {
                let Some(rec) = w.read(record) else {
                    return Arc::from("");
                };
                let title = head
                    .map(|h| w.cell(rec, h).display())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| Arc::from("Untitled"));
                match slug
                    .map(|sf| w.cell(rec, sf).display())
                    .filter(|t| !t.trim().is_empty())
                {
                    Some(sl) => Arc::from(format!("{title}  @{sl}")),
                    None => title,
                }
            };
            let (s2, f2) = (s.clone(), f.clone());
            let button = kit::text_button(
                w,
                r,
                LayoutStyle::default()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .pad_xy(8.0, 6.0),
                kit::text(kit::BODY, kit::INK),
                label,
                move |w| {
                    if let Some(rec) = w.untrack(|w| w.read(record)) {
                        choose_match(w, &s2, &f2, rec);
                    }
                },
            );
            let handler = w.rows.handlers.entry(button).or_default();
            handler.focusable = false;
            handler.keep_focus = true;
            let (highlight, f3) = (s.highlight, f.clone());
            w.effect(move |w| {
                let i = w.get(index);
                w.untrack(|w| {
                    let mut rows = f3.rows_at.borrow_mut();
                    rows.retain(|_, n| *n != r);
                    rows.insert(i, r);
                    drop(rows);
                    w.set_visual(r, row_visual(w.peek(highlight) == Some(i)));
                });
            });
            let f4 = f.clone();
            w.on_cleanup(move |_| f4.rows_at.borrow_mut().retain(|_, n| *n != r));
            r
        });
    let mut ll = LayoutStyle::column()
        .w(Sizing::Fill(1.0))
        .h(Sizing::Fill(1.0));
    ll.max[1] = LIST_SIZE[1];
    let list = w.list(
        col,
        ll,
        Visual::NONE,
        ListDef {
            count: 0,
            row_h: ROW_H,
            estimate: None,
        },
        row,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Matches".into()),
            ..Default::default()
        },
    );
    fm.list.set(Some(list));
    let f5 = fm.clone();
    w.on_cleanup(move |_| f5.rows_at.borrow_mut().clear());
    w.effect(move |w| {
        let n = (w.sub_keys(find).len() as u32).min(FIND);
        w.untrack(|w| w.set_list_count(list, n));
    });
    let none = if fm.mode == Mode::Command {
        NO_COMMANDS
    } else {
        NO_MATCHES
    };
    let state = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(kit::SMALL, kit::INK),
        move |w| {
            let n = w.sub_keys(find).len();
            match w.store.subs.get(&find) {
                Some(s) if s.closed.is_some() => s.closed.clone().unwrap_or_else(|| Arc::from("")),
                Some(s) if s.rev == 0 || s.reissued => Arc::from(LOADING),
                Some(_) if n == 0 => Arc::from(none),
                Some(_) if n > FIND as usize => Arc::from(format!(
                    "{FIND} of {n} matches shown. Keep typing to narrow the list."
                )),
                None => Arc::from(LOADING),
                _ => Arc::from(format!(
                    "{n} {} · Enter to open",
                    if n == 1 { "match" } else { "matches" }
                )),
            }
        },
    );
    w.semantics(
        state,
        Semantics {
            role: Role::Label,
            name: Some("Matches status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
}

fn show(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>, record: RecordId) {
    if st.select(w, record) {
        fm.close_popup(w);
        if w.focus.is_some_and(|(item, _)| item == fm.item) {
            w.set_focus(None);
        }
    }
}

fn choose_match(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>, record: RecordId) {
    if w.store
        .subs
        .get(&fm.find)
        .is_some_and(|s| !s.reissued && s.closed.is_none())
    {
        chosen(w, st, fm, record);
    }
}

fn chosen(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>, record: RecordId) {
    if fm.mode != Mode::Command {
        show(w, st, fm, record);
        return;
    }
    fm.close_popup(w);
    w.set(st.message, Some(Arc::from(OPENING_COMMAND)));
    let (name, root) = (w.rt.event_name(COMMAND_CHOSEN), w.rt.root());
    w.emit(
        root,
        name,
        Rc::new(CommandChosen {
            castle: fm.item,
            record,
        }),
    );
}

fn create_command(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>) {
    if fm.composing(w) {
        w.set(st.message, Some(Arc::from(COMMAND_COMPOSING)));
        return;
    }
    let head = fm.text(w, Slot::Field(Input::Title)).trim().to_string();
    let slug = fm
        .text(w, Slot::Field(Input::Slug))
        .trim()
        .trim_start_matches('@')
        .to_string();
    let action = RecordAction::CreateCommand {
        head: Arc::from(if head.is_empty() {
            "Command"
        } else {
            head.as_str()
        }),
        slug: (!slug.is_empty()).then(|| Arc::from(slug.as_str())),
        script: Arc::from(fm.text(w, Slot::Field(Input::Description))),
    };
    send(w, st, fm, &action);
}

fn create(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>) {
    if w.peek(st.pending).unwrap_or(false) {
        return;
    }
    if fm.mode == Mode::Command {
        create_command(w, st, fm);
        return;
    }
    if fm.composing(w) {
        w.set(st.message, Some(Arc::from(COMPOSING)));
        return;
    }
    let typed: FxHashMap<Input, String> = Input::ALL
        .iter()
        .map(|i| (*i, fm.text(w, Slot::Field(*i))))
        .collect();
    let text = |i: Input| typed.get(&i).cloned().unwrap_or_default();
    let given = |t: String| -> Option<Arc<str>> {
        let t = t.trim();
        (!t.is_empty()).then(|| Arc::from(t))
    };
    let estimate = given(text(Input::Estimate));
    if estimate
        .as_deref()
        .is_some_and(|e| e.parse::<f64>().is_err())
    {
        w.set(st.message, Some(Arc::from(BAD_ESTIMATE)));
        return;
    }
    let draft = fm.draft.borrow().clone();
    let mut assertions: Vec<DraftAssertion> = match &draft {
        Some(h) => match h.take_json(w) {
            Ok(entries) => entries
                .iter()
                .filter_map(|e| DraftAssertion::from_entry(e))
                .collect(),
            Err(reason) => {
                w.set(st.message, Some(reason));
                return;
            }
        },
        None => Vec::new(),
    };
    let identity = st.identity.borrow().clone();
    if let Some(defaults) = w.ext::<lince_component_hosts::CreationDefaults>() {
        match (defaults.0)(w, fm.item, &identity) {
            Ok(entries) => {
                for a in entries.iter().filter_map(|e| DraftAssertion::from_entry(e)) {
                    if !assertions.contains(&a) {
                        assertions.push(a);
                    }
                }
            }
            Err(reason) => {
                w.set(st.message, Some(reason));
                return;
            }
        }
    }
    let keys = w.peek(st.rows).unwrap_or_default();
    let assignees: Vec<Arc<str>> = keys
        .iter()
        .filter(|k| !k.log)
        .filter_map(|k| given(fm.text(w, Slot::Row(k.id, 0))))
        .collect();
    let logs: Vec<(Arc<str>, Option<Arc<str>>)> = keys
        .iter()
        .filter(|k| k.log)
        .filter_map(|k| {
            let (start, end) = (
                given(fm.text(w, Slot::Row(k.id, 0))),
                given(fm.text(w, Slot::Row(k.id, 1))),
            );
            (start.is_some() || end.is_some())
                .then(|| (start.unwrap_or_else(|| Arc::from("")), end))
        })
        .collect();
    let action = RecordAction::Create {
        identity,
        head: Arc::from(text(Input::Title)),
        body: Arc::from(text(Input::Description)),
        slug: given(text(Input::Slug)),
        quantity: given(text(Input::Quantity)),
        start: given(text(Input::Start)),
        due: given(text(Input::Due)),
        estimate,
        assertions,
        assignees,
        logs,
    };
    send(w, st, fm, &action);
}

fn send(w: &mut World, st: &Rc<CastleState>, fm: &Rc<Form>, action: &RecordAction) {
    let id = w.action(None, &action.json());
    w.set(st.pending, true);
    w.set(st.message, Some(Arc::from(CREATING)));
    let (s, f) = (st.clone(), fm.clone());
    w.on_receipt(id, move |w, result| {
        w.set(s.pending, false);
        match result {
            Ok(()) => match w.untrack(|w| w.receipt(id)) {
                Some(ReceiptState::Accepted {
                    created: Some(record),
                    ..
                }) => {
                    if f.live.get()
                        && let Some(h) = f.draft.borrow().clone()
                    {
                        h.clear(w);
                    }
                    chosen(w, &s, &f, record);
                }
                _ => w.set(s.message, Some(Arc::from(NO_RECORD))),
            },
            Err(reason) => w.set(s.message, Some(reason)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_is_a_record_uid_and_new_each_time() {
        let a = identity();
        assert!(a.starts_with("r_") && a.len() == 28, "{a}");
        assert!(
            a[2..]
                .bytes()
                .all(|b| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&b))
        );
        assert_ne!(identity(), a);
    }
}
