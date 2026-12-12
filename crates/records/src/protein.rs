//! The Protein Castle (PC1–PC90, `05k` "Protein Castle (a saved query)" and "Results as a table"):
//! one Protein — a name, a slug and a query — as a form on the left, with that query's live
//! results on the right. It runs, stops and saves the query as a named Protein, loads saved ones,
//! hands its results to a Protein Area as cards, and is the query editor other components open for
//! their own query ("edit-query").
//!
//! - **Its data**: the results come from a run ([`RecordsRun::Protein`], Content's C-122: a
//!   preview the user can stop), which first reports the query with its meanings resolved, then
//!   each result whole, shared by reference; the saved Proteins are one live query of the Cell's
//!   Records of kind protein, open only while their list shows.
//! - **Its view state**, apart from its rows ([`ProteinState`]): the draft ([`crate::query`]), the
//!   status, the run and its newest result, the saved list, a save on its way. The Program saves
//!   the name, the slug and the query as typed (PC79); nothing else.
//! - **Its rows**: the header, the form in four parts that are built again one by one when the
//!   draft's structure changes (PC12 changed) — a typed value changes the draft and nothing
//!   else —, the results as one continuous list in which only the rows in view exist (PC52
//!   changed).
//! - **Its bindings to the outside**: the owner whose query it edits has its subscription issued
//!   again with the query run ([`QUERY_RUN`]); "Change presentation…" asks the Program for a
//!   Protein Area ([`PRESENT`]).

use crate::actions::RecordAction;
use crate::kit;
use crate::query;
use crate::runs::{ProteinRows, ProteinSaved, RecordsRun};
use lince_content::bus::{FieldId, MutationId, Reply, Request, SubDemand, SubId};
use lince_content::list::{ListDef, RowBuilder};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::store::ReceiptState;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, World};
use lince_controls::dropdown::{DropdownDef, dropdown};
use rustc_hash::FxHashMap;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The castle's size when the store places it (PC1, PC83).
pub const SIZE: [f32; 2] = [720.0, 680.0];
/// "Name" and "Slug" take at most this many characters; every other field more (PC7, PC8).
pub const NAME_MAX: usize = 256;
pub const VALUE_MAX: usize = 4_096;
/// A saved or placed Protein's name and slug may hold this many bytes (PC7, PC81).
pub const STORED_MAX: usize = 1_024;
/// A new Protein's name (PC6).
pub const NAME: &str = "Protein";

/// The header's buttons (PC2).
pub const RUN: &str = "Run this query and keep results live";
pub const STOP: &str = "Stop receiving results";
pub const SAVED: &str = "Open saved Proteins";
pub const SAVE: &str = "Save this query as a named Protein. An existing slug updates that Protein.";
pub const REMOVE: &str = "Remove this Castle from the workspace";

/// The statuses the castle sets itself (PC90).
pub const DRAFT: &str = "Draft";
pub const DRAFT_CHANGED: &str = "Draft · run to update results";
pub const RESOLVING: &str = "Resolving selected meanings…";
pub const LOADING: &str = "Loading…";
pub const LIVE: &str = "Live";
pub const PREVIOUS: &str = "Draft changed · showing previous query";
pub const RUN_AGAIN: &str = "Draft changed; run the query again";
pub const UNRESOLVED: &str = "Selected meanings could not be resolved";
pub const STOPPED: &str = "Stopped · last results";
pub const LOADING_SAVED: &str = "Loading saved Proteins…";
pub const SAVED_PROTEINS: &str = "Saved Proteins";
pub const NO_SAVED: &str = "No saved Proteins";
pub const SAVING: &str = "Saving…";
pub const SAVED_OK: &str = "Saved";
pub const NEED_NAME: &str = "Name and slug are required to save a Protein";
pub const NEED_RECORDS: &str = "Area filters need a Record query";
pub const PRESENT_NEEDS: &str = "Presentations need a Record query without aggregation";

/// Emitted by a component that wants its query edited (Boards' "Protein", an Area's "Configure
/// Protein"; PC72 changed): the Program opens a castle as that item's editor. Payload: the
/// owner's `ItemId`.
pub const EDIT_QUERY: &str = "edit-query";
/// Emitted when an editor runs its query (PC74 changed): the owner's subscription was issued
/// again with it; the Program saves it as the owner's. Payload: [`QueryRun`].
pub const QUERY_RUN: &str = "query-run";
/// Emitted by "Change presentation…" (PC59–PC60 changed): the Program places a Protein Area
/// showing the query as cards and answers with [`ProteinStore::presented`]. Payload: [`Present`].
pub const PRESENT: &str = "present-protein";

/// The payload of [`QUERY_RUN`]: the owner and the query its subscription now runs.
#[derive(Clone, Debug, PartialEq)]
pub struct QueryRun {
    pub owner: ItemId,
    pub query: Arc<str>,
}

/// The payload of [`PRESENT`]: the castle, the Area's name (PC60: the Protein's, or "Protein
/// presentation") and the query its cards show.
#[derive(Clone, Debug, PartialEq)]
pub struct Present {
    pub castle: ItemId,
    pub name: Arc<str>,
    pub query: Arc<str>,
}

/// What a castle may edit (PC76).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scope {
    /// Every source and every part of the query.
    #[default]
    Full,
    /// An Area filter: Records only; no Aggregate, Fields, Include or Limit.
    Filter,
    /// A clock's schedule source: as a filter, and no property or relation sort.
    Clock,
}

/// A castle's settings: plain data the Program saves (PC79: the name, the slug and the query as
/// typed, unfinished or invalid too).
#[derive(Clone, Debug, PartialEq)]
pub struct ProteinDef {
    pub name: Arc<str>,
    pub slug: Arc<str>,
    /// The query as JSON text; one that cannot be kept (PC81) starts as a new Protein's.
    pub query: Arc<str>,
    /// The subscription of its saved Proteins (PC63).
    pub saved: SubId,
    /// The item whose query it edits (PC72); none: its own.
    pub owner: Option<ItemId>,
    pub scope: Scope,
}

impl ProteinDef {
    /// A new Protein (PC6).
    pub fn new(saved: SubId) -> ProteinDef {
        ProteinDef {
            name: NAME.into(),
            slug: "".into(),
            query: query::default_query().to_string().into(),
            saved,
            owner: None,
            scope: Scope::Full,
        }
    }
}

/// The form's parts, each built again on its own.
const TOP: usize = 0;
const FILTERS: usize = 1;
const SORTING: usize = 2;
const REST: usize = 3;
static ALL: [usize; 4] = [TOP, FILTERS, SORTING, REST];

/// A control of the form, by the query path it edits and its name: where the keyboard returns
/// after its part is built again.
type Control = (String, String);

/// What a castle keeps apart from its rows.
pub struct ProteinState {
    pub name: Signal<Arc<str>>,
    pub slug: Signal<Arc<str>>,
    draft: RefCell<Value>,
    /// The draft as JSON text, made when it is asked for and dropped at the next change.
    text: RefCell<Option<Arc<str>>>,
    shape: [Signal<u32>; 4],
    status: Signal<Arc<str>>,
    run: Signal<Option<MutationId>>,
    /// The compiled query the run was started with; whether the run reported its resolved query.
    asked: RefCell<Option<Value>>,
    bound: Cell<bool>,
    /// The run's newest report handled.
    seen: RefCell<Option<Reply>>,
    /// The newest result, and the compiled query it answers.
    result: Signal<Option<Reply>>,
    answered: RefCell<Option<Value>>,
    /// The results belong to the draft as it is (PC10, PC44).
    current: Signal<bool>,
    /// The saved Proteins show in the form's place (PC63).
    library: Signal<bool>,
    saving: Cell<Option<MutationId>>,
    /// Results are wanted live: a castle released while live runs again when it is built (PC42
    /// changed).
    live: Cell<bool>,
    owner: Cell<Option<ItemId>>,
    /// The Area "Change presentation…" made (PC60).
    presented: Cell<Option<ItemId>>,
    scope: Scope,
    refocus: RefCell<Option<Control>>,
    followed: Cell<bool>,
}

impl ProteinState {
    fn new(w: &mut World, def: &ProteinDef) -> ProteinState {
        let draft = serde_json::from_str::<Value>(&def.query)
            .ok()
            .filter(query::storable)
            .map_or_else(query::default_query, query::shaped);
        let bounded = |s: &Arc<str>| {
            if s.len() <= STORED_MAX {
                s.clone()
            } else {
                Arc::from("")
            }
        };
        ProteinState {
            name: w.signal(bounded(&def.name)),
            slug: w.signal(bounded(&def.slug)),
            draft: RefCell::new(draft),
            text: RefCell::new(None),
            shape: [w.signal(0), w.signal(0), w.signal(0), w.signal(0)],
            status: w.signal(Arc::from(DRAFT)),
            run: w.signal(None),
            asked: RefCell::new(None),
            bound: Cell::new(false),
            seen: RefCell::new(None),
            result: w.signal(None),
            answered: RefCell::new(None),
            current: w.signal(false),
            library: w.signal(false),
            saving: Cell::new(None),
            live: Cell::new(false),
            owner: Cell::new(def.owner),
            presented: Cell::new(None),
            scope: def.scope,
            refocus: RefCell::new(None),
            followed: Cell::new(false),
        }
    }

    /// The draft as JSON text, as typed.
    pub fn query_text(&self) -> Arc<str> {
        if let Some(t) = self.text.borrow().as_ref() {
            return t.clone();
        }
        let t: Arc<str> = Arc::from(self.draft.borrow().to_string());
        *self.text.borrow_mut() = Some(t.clone());
        t
    }

    /// The draft (for tests and the Program: "the editor's draft is checked directly", `05am` §3).
    pub fn draft(&self) -> Value {
        self.draft.borrow().clone()
    }

    /// The status line's text.
    pub fn status(&self, w: &World) -> Arc<str> {
        w.peek(self.status).unwrap_or_else(|| Arc::from(DRAFT))
    }
}

/// A control the Program puts under a castle it opened on another component's draft (the old Access
/// Control's "Use this selector in the policy"): its label, and what it does with the castle's
/// draft compiled as a Record query.
#[derive(Clone)]
pub struct Accept {
    pub label: Arc<str>,
    pub apply: Rc<dyn Fn(&mut World, &Value)>,
}

/// The castles' state and settings, kept apart from their rows.
#[derive(Default)]
pub struct ProteinStore {
    items: PerItem<ProteinState>,
    defs: RefCell<FxHashMap<ItemId, ProteinDef>>,
    accepts: RefCell<FxHashMap<ItemId, Accept>>,
}

impl ProteinStore {
    fn state(&self, w: &mut World, item: ItemId, def: &ProteinDef) -> Rc<ProteinState> {
        self.declared(item, def);
        let st = self
            .items
            .get_or_make(w, item, |w| ProteinState::new(w, def));
        if !st.followed.replace(true) {
            let s = st.clone();
            self.items.within(w, item, |w| follow(w, s));
        }
        st
    }

    /// A castle's state, once it was built.
    pub fn get(&self, w: &World, item: ItemId) -> Option<Rc<ProteinState>> {
        self.items.get(w, item)
    }

    /// Keep the declared query available for an action before its rows are demanded.
    pub fn declared(&self, item: ItemId, def: &ProteinDef) {
        self.defs.borrow_mut().insert(item, def.clone());
    }

    /// Start the placed Castle's own Run immediately, including when the new
    /// placement is outside the current view. Its builder shares this state.
    pub fn run_on_open(&self, w: &mut World, item: ItemId) {
        let Some(def) = self.defs.borrow().get(&item).cloned() else {
            return;
        };
        let state = self.state(w, item, &def);
        run(w, &state, item, false);
    }

    /// What a castle saves: its settings with the name, the slug and the query as typed (PC79).
    pub fn settings(&self, w: &World, item: ItemId) -> Option<ProteinDef> {
        let def = self.defs.borrow().get(&item).cloned()?;
        let Some(st) = self.items.get(w, item) else {
            return Some(def);
        };
        Some(ProteinDef {
            name: w.peek(st.name).unwrap_or_else(|| def.name.clone()),
            slug: w.peek(st.slug).unwrap_or_else(|| def.slug.clone()),
            query: st.query_text(),
            owner: st.owner.get(),
            ..def
        })
    }

    /// The Program placed the Area `area` for castle `castle`'s "Change presentation…" (PC60): the
    /// Area owns the subscription. Its editor keeps its existing preview run live so that
    /// changing a Record updates both the row and the card without another subscription.
    pub fn presented(&self, w: &mut World, castle: ItemId, area: ItemId) {
        let Some(st) = self.items.get(w, castle) else {
            return;
        };
        st.presented.set(Some(area));
        st.owner.set(Some(area));
        w.report_operation(castle, "create a Protein Area");
    }

    /// Castle `item` shows `accept` under its form and results, from its next build.
    pub fn accept(&self, item: ItemId, accept: Accept) {
        self.accepts.borrow_mut().insert(item, accept);
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.items.forget(w, item);
        self.defs.borrow_mut().remove(&item);
        self.accepts.borrow_mut().remove(&item);
    }
}

/// The subscription `owner` owns whose query is a Protein, with that Protein and its
/// arrangement (`"arrange"`, the Program's), for an editor opened on it (PC72).
pub fn owner_query(w: &World, owner: ItemId) -> Option<(SubId, Value, Option<Value>)> {
    let mut found: Vec<(SubId, Value)> = w
        .store
        .subs
        .iter()
        .filter(|(_, s)| s.owner == Some(owner))
        .filter_map(|(sub, s)| {
            Some((
                *sub,
                serde_json::from_str::<Value>(&s.query)
                    .ok()
                    .filter(Value::is_object)?,
            ))
        })
        .collect();
    found.sort_by_key(|(sub, _)| *sub);
    let (sub, mut q) = found.into_iter().next()?;
    let arrange = q.as_object_mut().and_then(|o| o.remove("arrange"));
    Some((sub, q, arrange))
}

fn say(w: &mut World, st: &ProteinState, text: &str) {
    if w.peek(st.status).as_deref() != Some(text) {
        w.set(st.status, Arc::from(text));
    }
}

fn bump(w: &mut World, s: Signal<u32>) {
    let v = w.peek(s).unwrap_or(0);
    w.set(s, v.wrapping_add(1));
}

/// The draft changed (PC10): the results stay but are no longer current, and the status shows
/// the draft's first problem or "Draft · run to update results".
fn changed(w: &mut World, st: &ProteinState) {
    *st.text.borrow_mut() = None;
    w.set(st.current, false);
    let problem = query::compile(&st.draft.borrow()).err();
    say(w, st, problem.as_deref().unwrap_or(DRAFT_CHANGED));
}

/// Replaces the draft whole (a saved Protein, the resolved query): every part of the form is
/// built again.
fn load(w: &mut World, st: &ProteinState, q: Value) {
    *st.draft.borrow_mut() = q;
    *st.text.borrow_mut() = None;
    for s in ALL {
        bump(w, st.shape[s]);
    }
}

/// An edit a button or a choice makes (PC12 changed): refused with its reason, or when it would
/// make the Protein too large (PC11); else the parts of the form it touches are built again and
/// the keyboard returns to `focus`.
fn act(
    w: &mut World,
    st: &ProteinState,
    sections: &[usize],
    focus: Option<Control>,
    f: impl FnOnce(&mut Value) -> Result<(), &'static str>,
) {
    let mut draft = st.draft.borrow().clone();
    if let Err(why) = f(&mut draft) {
        return say(w, st, why);
    }
    if !query::storable(&draft) {
        return say(w, st, query::TOO_LARGE);
    }
    *st.draft.borrow_mut() = draft;
    *st.refocus.borrow_mut() = focus;
    for s in sections {
        bump(w, st.shape[*s]);
    }
    changed(w, st);
}

fn end_run(w: &mut World, st: &ProteinState) {
    if let Some(id) = w.peek(st.run).flatten() {
        w.forget_run(id);
        w.set(st.run, None);
    }
}

/// "Run" (PC39–PC43): an invalid draft gives its problem; else the previous run ends and the
/// query goes to the backend, which resolves its meanings first.
fn run(w: &mut World, st: &ProteinState, item: ItemId, quiet: bool) {
    let compiled = match query::compile(&st.draft.borrow()) {
        Ok(q) => q,
        Err(problem) => {
            st.live.set(false);
            return say(w, st, &problem);
        }
    };
    end_run(w, st);
    let id = w.run(
        Some(item),
        None,
        &RecordsRun::Protein {
            query: compiled.to_string().into(),
        }
        .spec(),
    );
    *st.asked.borrow_mut() = Some(compiled);
    st.bound.set(false);
    *st.seen.borrow_mut() = None;
    st.live.set(true);
    w.set(st.run, Some(id));
    if !quiet {
        say(w, st, RESOLVING);
    }
}

/// "Stop" (PC46, PC75): the live results end and the last ones stay; an owner's subscription is
/// paused.
fn stop(w: &mut World, st: &ProteinState) {
    end_run(w, st);
    st.live.set(false);
    w.set(st.current, false);
    if let Some((sub, _, _)) = st.owner.get().and_then(|o| owner_query(w, o))
        && let Some(s) = w.store.subs.get_mut(&sub)
        && !s.paused
    {
        s.paused = true;
        let demand = SubDemand {
            live: false,
            ..s.demand.clone()
        };
        w.store.out.push(Request::SetDemand { sub, demand });
    }
    say(w, st, STOPPED);
}

/// Two queries that differ only in what means nothing: values that are none, false or empty.
fn same_meaning(a: &Value, b: &Value) -> bool {
    fn bare(v: &Value) -> Value {
        match v {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), bare(v)))
                    .filter(|(_, v)| {
                        !matches!(v, Value::Null | Value::Bool(false))
                            && v.as_array().is_none_or(|a| !a.is_empty())
                            && v.as_object().is_none_or(|o| !o.is_empty())
                    })
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(bare).collect()),
            other => other.clone(),
        }
    }
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(o) => {
                let mut pairs: Vec<(&String, Value)> =
                    o.iter().map(|(k, v)| (k, sorted(v))).collect();
                pairs.sort_by(|a, b| a.0.cmp(b.0));
                Value::Array(pairs.into_iter().map(|(k, v)| json!([k, v])).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(&bare(a)) == sorted(&bare(b))
}

/// Follows the castle's run for as long as the castle exists: only this run's progress wakes it.
fn follow(w: &mut World, st: Rc<ProteinState>) {
    w.effect(move |w| {
        let Some(id) = w.get(st.run) else { return };
        let Some(state) = w.run_state(id) else { return };
        w.untrack(|w| match &state {
            RunState::Running(p) | RunState::Stopping(p) => {
                if let Some(reply) = &p.partial {
                    reported(w, &st, reply);
                }
            }
            RunState::Failed(why) => {
                w.set(st.run, None);
                st.live.set(false);
                w.set(st.current, false);
                say(w, &st, why);
            }
            RunState::Done(_) | RunState::Stopped(_) => w.set(st.run, None),
        });
    });
}

/// A report of the castle's run: the query with its meanings resolved, then each result.
fn reported(w: &mut World, st: &ProteinState, reply: &Reply) {
    if st.seen.borrow().as_ref() == Some(reply) {
        return;
    }
    *st.seen.borrow_mut() = Some(reply.clone());
    let Some(rows) = reply.get::<ProteinRows>() else {
        return;
    };
    if !st.bound.replace(true) {
        let now = query::compile(&st.draft.borrow()).ok();
        if now != *st.asked.borrow() {
            end_run(w, st);
            st.live.set(false);
            return say(w, st, RUN_AGAIN);
        }
        let Ok(bound) = serde_json::from_str::<Value>(&rows.query) else {
            end_run(w, st);
            st.live.set(false);
            return say(w, st, UNRESOLVED);
        };
        if !now
            .as_ref()
            .is_some_and(|asked| same_meaning(asked, &bound))
        {
            load(w, st, query::shaped(bound));
        }
        *st.answered.borrow_mut() = query::compile(&st.draft.borrow()).ok();
        if let Some(owner) = st.owner.get() {
            reissue(w, owner, &rows.query);
        }
        if !rows.loaded && st.status(w).as_ref() == RESOLVING {
            say(w, st, LOADING);
        }
    }
    if !rows.loaded {
        return;
    }
    w.set(st.result, Some(reply.clone()));
    let current = query::compile(&st.draft.borrow()).ok() == *st.answered.borrow();
    w.set(st.current, current);
    let status = st.status(w);
    let saved =
        st.saving.get().is_some() || status.as_ref() == SAVED_OK || status.starts_with("Saved · ");
    if !(current && saved) {
        say(w, st, if current { LIVE } else { PREVIOUS });
    }
}

/// Issues `owner`'s Protein subscription again with `query`, its arrangement and demand kept,
/// and says so ([`QUERY_RUN`]): an owner whose query is not a Protein of its own subscription
/// (Boards' assertion view) takes it from the event.
fn reissue(w: &mut World, owner: ItemId, query: &str) {
    let mut text: Arc<str> = Arc::from(query);
    if let Some((sub, _, arrange)) = owner_query(w, owner) {
        if let (Some(arrange), Ok(mut q)) = (arrange, serde_json::from_str::<Value>(query)) {
            q["arrange"] = arrange;
            text = Arc::from(q.to_string());
        }
        if let Some(demand) = w.store.subs.get(&sub).map(|s| s.demand.clone()) {
            w.subscribe(sub, text.clone(), demand);
        }
    }
    let (name, root) = (w.rt.event_name(QUERY_RUN), w.rt.root());
    w.emit(root, name, Rc::new(QueryRun { owner, query: text }));
}

/// The builder of a Protein Castle.
pub fn castle(def: ProteinDef, store: Rc<ProteinStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let st = store.state(w, item, &def);
        let accept = store.accepts.borrow().get(&item).cloned();
        build(w, item, root, &st, def.saved, accept);
    })
}

/// A label of the castle, in the castle's text colour (the old castle's labels were all of it).
fn caption(w: &mut World, parent: NodeIdx, s: &str, size: f32) -> NodeIdx {
    kit::label(w, parent, size, kit::SAND_INK, s)
}

/// A line of the castle's controls: wrapping, 6 px apart on a line, lines 4 px apart, centred on
/// the line (the old castle's `row`).
fn line_row(w: &mut World, parent: NodeIdx) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::wrap()
            .w(Sizing::Fill(1.0))
            .gaps(6.0, 4.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    )
}

/// A group, a condition, a sort rule, a result row: a column 8 px in from a 1 px accent line on
/// its left (the old castle's `column`).
fn boxed(w: &mut World, parent: NodeIdx) -> NodeIdx {
    let line = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .gap(8.0)
            .align(Align::Start, Align::Stretch),
        Visual::NONE,
    );
    w.node(
        line,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fixed(1.0)),
        Visual {
            fill: kit::ACCENT,
            ..Visual::NONE
        },
    );
    w.node(
        line,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .gap(4.0)
            .align(Align::Stretch, Align::Start),
        Visual::NONE,
    )
}

fn build(
    w: &mut World,
    item: ItemId,
    root: NodeIdx,
    st: &Rc<ProteinState>,
    saved: SubId,
    accept: Option<Accept>,
) {
    let frame = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .pad(12.0)
            .gap(8.0)
            .clip(),
        kit::castle_visual(),
    );
    w.semantics(
        frame,
        Semantics {
            role: Role::Group,
            name: Some("Protein Castle".into()),
            ..Default::default()
        },
    );
    let header = line_row(w, frame);
    let title = w.label(
        header,
        LayoutStyle::default(),
        kit::text(22.0, kit::SAND_INK),
        "Protein",
    );
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Protein".into()),
            ..Default::default()
        },
    );
    use lince_controls::icon::{Icon, icon_button};
    let s = st.clone();
    let b = icon_button(w, header, Icon::Play, RUN, move |w| run(w, &s, item, false));
    kit::tip(w, b, RUN);
    let s = st.clone();
    let b = icon_button(w, header, Icon::Stop, STOP, move |w| stop(w, &s));
    kit::tip(w, b, STOP);
    let s = st.clone();
    let b = icon_button(w, header, Icon::Store, SAVED, move |w| {
        library(w, &s, saved)
    });
    kit::tip(w, b, SAVED);
    let s = st.clone();
    let b = icon_button(w, header, Icon::Save, SAVE, move |w| save(w, &s));
    kit::tip(w, b, SAVE);
    let b = icon_button(w, header, Icon::Close, REMOVE, move |w| w.remove(&[item]));
    kit::tip(w, b, REMOVE);

    let body = w.node(
        frame,
        NodeKind::Box,
        LayoutStyle::row()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(16.0),
        Visual::NONE,
    );
    let left = w.node(
        body,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(0.55))
            .h(Sizing::Fill(1.0))
            .gap(8.0)
            .scroll_y(),
        Visual::NONE,
    );
    w.semantics(
        left,
        Semantics {
            role: Role::Group,
            name: Some("Query".into()),
            ..Default::default()
        },
    );
    let right = w.node(
        body,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(0.45))
            .h(Sizing::Fill(1.0))
            .gap(6.0),
        Visual::NONE,
    );
    w.semantics(
        right,
        Semantics {
            role: Role::Group,
            name: Some("Results".into()),
            ..Default::default()
        },
    );

    let s = st.clone();
    w.effect(move |w| {
        let open = w.get(s.library);
        w.untrack(|w| {
            if open {
                saved_list(w, left, &s, item, saved)
            } else {
                form(w, left, &s)
            }
        });
    });
    results(w, right, st, item);
    if let Some(a) = accept {
        let (s, label) = (st.clone(), a.label.clone());
        kit::plain_button(w, frame, &label, 16.0, &label, move |w| {
            if let Some(q) = query::compile(&s.draft())
                .ok()
                .filter(|q| q["source"] == "record")
            {
                (a.apply)(w, &q);
            }
        });
    }

    if st.live.get() && w.peek(st.run).flatten().is_none() {
        run(w, st, item, true);
    }
    let s = st.clone();
    w.on_cleanup(move |w| {
        if s.live.get() {
            end_run(w, &s);
        }
    });
}

/// What the builders of one part of the form share.
struct Cx {
    st: Rc<ProteinState>,
    /// The parts an edit made here builds again.
    sections: &'static [usize],
    controls: RefCell<FxHashMap<Control, NodeIdx>>,
}

impl Cx {
    fn note(&self, path: &str, name: &str, n: NodeIdx) {
        self.controls
            .borrow_mut()
            .insert((path.to_string(), name.to_string()), n);
    }
}

/// The form (PC6–PC35): four parts, each built again when the draft's structure changes there.
fn form(w: &mut World, parent: NodeIdx, st: &Rc<ProteinState>) {
    for section in ALL {
        let holder = kit::column(w, parent, 6.0);
        let s = st.clone();
        w.effect(move |w| {
            let _ = w.get(s.shape[section]);
            w.untrack(|w| {
                let cx = Cx {
                    st: s.clone(),
                    sections: if section == TOP {
                        &ALL[..]
                    } else {
                        &ALL[section..=section]
                    },
                    controls: RefCell::default(),
                };
                let draft = s.draft.borrow().clone();
                match section {
                    TOP => top(w, holder, &cx, &draft),
                    FILTERS => filters(w, holder, &cx, &draft),
                    SORTING => sorting(w, holder, &cx, &draft),
                    _ => rest(w, holder, &cx, &draft),
                }
                let wanted = s.refocus.borrow().clone();
                if let Some(n) = wanted.and_then(|key| cx.controls.borrow().get(&key).copied()) {
                    *s.refocus.borrow_mut() = None;
                    w.set_focus(Some(n));
                }
            });
        });
    }
}

/// How a button of the form reads: its label, its accessible name, a tooltip other than its
/// name, and the control the keyboard goes to after its press (none: itself).
struct Press<'a> {
    label: &'a str,
    name: &'a str,
    tip: Option<&'a str>,
    focus: Option<Control>,
}

impl<'a> Press<'a> {
    /// A button whose label is its name.
    fn named(name: &'a str) -> Press<'a> {
        Press {
            label: name,
            name,
            tip: None,
            focus: None,
        }
    }
}

/// The icon the old castle drew for a button of the form, by the button's name (`protein_castle/ui.rs`:
/// the ordering's arrows and close, the "Add" pluses and groups, include's check, a field's
/// close); the other buttons were labelled.
fn icon_of(name: &str) -> Option<lince_controls::icon::Icon> {
    use lince_controls::icon::Icon;
    Some(match name {
        "Move earlier" => Icon::Forward,
        "Move later" => Icon::Backward,
        "Remove" | "Remove this property from the results" => Icon::Close,
        "Add a condition"
        | "Add a property sort. Earlier rules have higher priority."
        | "Add a numeric assertion priority"
        | "Include this data" => Icon::Plus,
        "Add a nested group" | "Add a relation sort" => Icon::Group,
        "Exclude this data" => Icon::Check,
        _ => return None,
    })
}

/// An edit of the draft a choice makes, and the choices of a dropdown with theirs.
type Edit = Box<dyn Fn(&mut Value)>;
type Options = Vec<(String, Edit)>;

/// A button whose press edits the draft.
fn button(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    path: &str,
    press: Press<'_>,
    edit: impl Fn(&mut Value) -> Result<(), &'static str> + 'static,
) -> NodeIdx {
    let (st, sections) = (cx.st.clone(), cx.sections);
    let focus = press
        .focus
        .or_else(|| Some((path.to_string(), press.name.to_string())));
    let n = match icon_of(press.name) {
        Some(icon) => {
            let n = lince_controls::icon::icon_button(w, parent, icon, press.name, move |w| {
                act(w, &st, sections, focus.clone(), &edit)
            });
            kit::tip(w, n, press.name);
            n
        }
        None => kit::surface_button(w, parent, press.label, press.name, move |w| {
            act(w, &st, sections, focus.clone(), &edit)
        }),
    };
    if let Some(tip) = press.tip {
        kit::tip(w, n, tip);
    }
    cx.note(path, press.name, n);
    n
}

/// A dropdown named `name` showing `selected`; choosing an entry edits the draft.
fn select(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    path: &str,
    name: &str,
    selected: &str,
    options: Options,
) -> NodeIdx {
    let labels: Vec<Arc<str>> = options.iter().map(|(l, _)| Arc::from(l.as_str())).collect();
    let chosen = labels.iter().position(|l| &**l == selected);
    let edits: Rc<Vec<Edit>> = Rc::new(options.into_iter().map(|(_, f)| f).collect());
    let (st, sections, focus) = (
        cx.st.clone(),
        cx.sections,
        (path.to_string(), name.to_string()),
    );
    let toggle = dropdown(
        w,
        parent,
        DropdownDef {
            name,
            placeholder: selected,
        },
        move |_| labels.clone(),
        move |_| chosen,
        move |w, i| {
            let edits = edits.clone();
            act(w, &st, sections, Some(focus.clone()), move |q| {
                if let Some(f) = edits.get(i) {
                    f(q);
                }
                Ok(())
            });
        },
    );
    kit::tip(w, toggle, name);
    cx.note(path, name, toggle);
    toggle
}

fn set(path: &str, value: Value) -> Edit {
    let path = path.to_string();
    Box::new(move |q: &mut Value| {
        if let Some(slot) = q.pointer_mut(&path) {
            *slot = value.clone();
        }
    })
}

/// A dropdown of fixed values at `path`, named after the path's last key (PC23).
fn choices(w: &mut World, parent: NodeIdx, cx: &Cx, path: &str, selected: &str, values: &[&str]) {
    let name = query::title(path.rsplit('/').next().unwrap_or_default());
    let options = values
        .iter()
        .map(|v| (query::title(v), set(path, json!(v))))
        .collect();
    select(w, parent, cx, path, &name, &query::title(selected), options);
}

/// A one-line field of the form, named by its help text (PC7–PC9): typing changes the Protein at
/// once (the committed text: never while an input method composes).
fn input(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    path: &str,
    value: &str,
    list: bool,
    help: &str,
) -> NodeIdx {
    let f = w.field(
        parent,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .pad(4.0)
            .min_w(80.0),
        kit::editor_visual(),
        kit::text(16.0, kit::SAND_INK),
        FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(help.into()),
            ..Default::default()
        },
    );
    kit::tip(w, f, help);
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = if path.starts_with('$') {
            NAME_MAX
        } else {
            VALUE_MAX
        };
    }
    if !value.is_empty() {
        w.set_field_text(f, value);
    }
    cx.note(path, help, f);
    let previous = RefCell::new(value.to_string());
    let (st, path) = (cx.st.clone(), path.to_string());
    w.effect(move |w| {
        let Some((text, _)) = w.field_value(f) else {
            return;
        };
        w.untrack(|w| typed(w, &st, f, &path, list, &text, &previous));
    });
    f
}

/// A field's text changed: the draft takes it, unless that makes the Protein too large (PC11).
fn typed(
    w: &mut World,
    st: &ProteinState,
    f: NodeIdx,
    path: &str,
    list: bool,
    text: &str,
    previous: &RefCell<String>,
) {
    if text == previous.borrow().as_str() {
        return;
    }
    match path {
        "$name" => w.set(st.name, Arc::from(text)),
        "$slug" => w.set(st.slug, Arc::from(text)),
        _ => {
            let new = if list { query::list(text) } else { json!(text) };
            let old = {
                let mut draft = st.draft.borrow_mut();
                let Some(slot) = draft.pointer_mut(path) else {
                    return;
                };
                std::mem::replace(slot, new)
            };
            if !query::storable(&st.draft.borrow()) {
                if let Some(slot) = st.draft.borrow_mut().pointer_mut(path) {
                    *slot = old;
                }
                let back = previous.borrow().clone();
                w.set_field_text(f, &back);
                return say(w, st, query::TOO_LARGE_EDIT);
            }
        }
    }
    *previous.borrow_mut() = text.to_string();
    changed(w, st);
}

/// The first key of a one-key object: a condition, a group, a sort rule.
fn first(v: &Value) -> Option<(&String, &Value)> {
    v.as_object().and_then(|o| o.iter().next())
}

/// Name, slug and source (PC7, PC13–PC14).
fn top(w: &mut World, parent: NodeIdx, cx: &Cx, draft: &Value) {
    let (name, slug) = (
        w.peek(cx.st.name).unwrap_or_default(),
        w.peek(cx.st.slug).unwrap_or_default(),
    );
    for (title, path, value) in [("Name", "$name", name), ("Slug", "$slug", slug)] {
        caption(w, parent, title, 14.0);
        input(w, parent, cx, path, &value, false, title);
    }
    caption(w, parent, "Source", 18.0);
    let source = draft["source"].as_str().unwrap_or("record");
    if cx.st.scope != Scope::Full {
        caption(w, parent, "Record", 14.0);
        return;
    }
    if let Some(remote) = w.ext::<lince_component_hosts::RemoteProtein>() {
        (remote.0)(w, parent, draft);
    }
    let options = query::SOURCES
        .iter()
        .copied()
        .map(|s| {
            let f: Edit = Box::new(move |q: &mut Value| *q = query::start(s));
            (query::title(s), f)
        })
        .collect();
    select(
        w,
        parent,
        cx,
        "/source",
        "Changing source resets query options",
        &query::title(source),
        options,
    );
}

/// "Move earlier", "Move later" and "Remove" of item `index` of the list at `path` (PC18).
fn ordering(w: &mut World, parent: NodeIdx, cx: &Cx, path: &str, index: usize) {
    let item = format!("{path}/{index}");
    for (label, name, forward) in [
        ("Earlier", "Move earlier", false),
        ("Later", "Move later", true),
    ] {
        let p = path.to_string();
        let to = if forward {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        let focus = Some((format!("{path}/{to}"), name.to_string()));
        button(
            w,
            parent,
            cx,
            &item,
            Press {
                label,
                name,
                tip: None,
                focus,
            },
            move |q| {
                query::shift(q, &p, index, forward);
                Ok(())
            },
        );
    }
    let p = path.to_string();
    button(
        w,
        parent,
        cx,
        &item,
        Press {
            focus: Some((path.to_string(), "Add a condition".to_string())),
            ..Press::named("Remove")
        },
        move |q| {
            query::remove(q, &p, index);
            Ok(())
        },
    );
}

/// "Filters" and the query's groups (PC15–PC25).
fn filters(w: &mut World, parent: NodeIdx, cx: &Cx, draft: &Value) {
    caption(w, parent, "Filters", 18.0);
    let source = draft["source"].as_str().unwrap_or("record");
    for (index, predicate) in draft["where"].as_array().into_iter().flatten().enumerate() {
        filter(
            w,
            parent,
            cx,
            &format!("/where/{index}"),
            predicate,
            source,
            0,
        );
    }
}

fn filter(
    w: &mut World,
    parent: NodeIdx,
    cx: &Cx,
    path: &str,
    predicate: &Value,
    source: &str,
    depth: usize,
) {
    if depth > query::NEST_SHOWN {
        caption(w, parent, "Maximum group depth", 14.0);
        return;
    }
    let group = boxed(w, parent);
    let line = line_row(w, group);
    let Some((key, value)) = first(predicate) else {
        return;
    };
    match key.as_str() {
        "rolling_window" => {
            caption(w, line, "Rolling schedule window", 16.0);
            for (field, name) in [
                ("past_days", "History in days"),
                ("future_days", "Future in days"),
                ("timezone", "Timezone, for example America/Sao_Paulo"),
            ] {
                caption(w, group, name, 14.0);
                input(
                    w,
                    group,
                    cx,
                    &format!("{path}/{key}/{field}"),
                    &query::text(&value[field]),
                    false,
                    name,
                );
            }
        }
        "projection_window" => {
            caption(w, line, "Fixed schedule window", 16.0);
            caption(w, group, &value.to_string(), 14.0);
            let (p, zone) = (path.to_string(), value["timezone"].clone());
            button(
                w,
                group,
                cx,
                path,
                Press {
                    tip: Some("Follow the current date"),
                    ..Press::named("Use a rolling window")
                },
                move |q| {
                    if let Some(slot) = q.pointer_mut(&p) {
                        *slot = json!({"rolling_window": {"past_days": 0, "future_days": 30, "timezone": zone}});
                    }
                    Ok(())
                },
            );
        }
        "all" | "any" => {
            if query::nested(source) {
                let all: Edit = {
                    let p = path.to_string();
                    Box::new(move |q: &mut Value| query::regroup(q, &p, false))
                };
                let any: Edit = {
                    let p = path.to_string();
                    Box::new(move |q: &mut Value| query::regroup(q, &p, true))
                };
                let slot = w.node(
                    line,
                    NodeKind::Box,
                    LayoutStyle::column().w(Sizing::Fill(1.0)),
                    Visual::NONE,
                );
                select(
                    w,
                    slot,
                    cx,
                    path,
                    "Match conditions",
                    &query::title(key),
                    vec![("All".into(), all), ("Any".into(), any)],
                );
            } else {
                caption(w, line, "All", 14.0);
            }
            let children = format!("{path}/{key}");
            let adds = line_row(w, group);
            if let Some(start) = query::filters(source).first() {
                let c = children.clone();
                button(
                    w,
                    adds,
                    cx,
                    &children,
                    Press::named("Add a condition"),
                    move |q| query::append(q, &c, query::condition(start)),
                );
            }
            if depth < query::NEST_OFFERED && query::nested(source) {
                let c = children.clone();
                button(
                    w,
                    adds,
                    cx,
                    &children,
                    Press::named("Add a nested group"),
                    move |q| query::append(q, &c, json!({"all": []})),
                );
            }
            for (index, child) in value.as_array().into_iter().flatten().enumerate() {
                let item = boxed(w, group);
                let controls = line_row(w, item);
                ordering(w, controls, cx, &children, index);
                filter(
                    w,
                    item,
                    cx,
                    &format!("{children}/{index}"),
                    child,
                    source,
                    depth + 1,
                );
            }
        }
        _ => {
            let negative = key == "not";
            if query::nested(source) || negative {
                let p = path.to_string();
                let label = if negative { "Not" } else { "Is" };
                let focus = Some((
                    path.to_string(),
                    (if negative { "Is" } else { "Not" }).to_string(),
                ));
                button(
                    w,
                    line,
                    cx,
                    path,
                    Press {
                        label,
                        name: label,
                        tip: Some("Negate this condition"),
                        focus,
                    },
                    move |q| {
                        query::negate(q, &p);
                        Ok(())
                    },
                );
            }
            let leaf_path = if negative {
                format!("{path}/not")
            } else {
                path.to_string()
            };
            let leaf = if negative { value } else { predicate };
            let Some((key, value)) = first(leaf) else {
                return;
            };
            let options = query::filters(source)
                .iter()
                .map(|k| (query::title(k), set(&leaf_path, query::condition(k))))
                .collect();
            select(w, group, cx, path, "Condition", &query::title(key), options);
            properties(w, group, cx, &format!("{leaf_path}/{key}"), value);
        }
    }
}

/// The controls of a value (PC23–PC24): each part captioned with its name; choices for fixed
/// values, "On"/"Off" for yes or no, a comma-separated field for a list, else a text field.
fn properties(w: &mut World, parent: NodeIdx, cx: &Cx, path: &str, value: &Value) {
    if let Some(object) = value.as_object() {
        for (key, value) in object {
            caption(w, parent, &query::title(key), 14.0);
            properties(w, parent, cx, &format!("{path}/{key}"), value);
        }
        return;
    }
    let key = path.rsplit('/').next().unwrap_or_default();
    let dated = path.contains("/work_date/");
    let enums: &[&str] = match key {
        "direction" => &["out", "in", "both"],
        "higher" => &["from", "to"],
        "field" if dated => &["start", "due"],
        "op" if dated => &["eq", "lt", "lte", "gt", "gte", "exists"],
        _ => &[],
    };
    if !enums.is_empty() {
        return choices(
            w,
            parent,
            cx,
            path,
            value.as_str().unwrap_or_default(),
            enums,
        );
    }
    if key == "other" {
        let any = value.is_null();
        let label = if any { "Any target" } else { "Specific target" };
        let focus = Some((
            path.to_string(),
            (if any { "Specific target" } else { "Any target" }).to_string(),
        ));
        let f = set(path, if any { json!("") } else { Value::Null });
        button(
            w,
            parent,
            cx,
            path,
            Press {
                label,
                name: label,
                tip: Some("Choose any target or one specific Record"),
                focus,
            },
            move |q| {
                f(q);
                Ok(())
            },
        );
        if !any {
            input(
                w,
                parent,
                cx,
                path,
                &query::text(value),
                false,
                "Target Record slug or UID",
            );
        }
        return;
    }
    if let Some(on) = value.as_bool() {
        let label = if on { "On" } else { "Off" };
        let focus = Some((
            path.to_string(),
            (if on { "Off" } else { "On" }).to_string(),
        ));
        let f = set(path, json!(!on));
        button(
            w,
            parent,
            cx,
            path,
            Press {
                label,
                name: label,
                tip: Some(&query::title(key)),
                focus,
            },
            move |q| {
                f(q);
                Ok(())
            },
        );
    } else if let Some(values) = value.as_array() {
        input(
            w,
            parent,
            cx,
            path,
            &values
                .iter()
                .map(query::text)
                .collect::<Vec<_>>()
                .join(", "),
            true,
            "Values separated by commas",
        );
    } else {
        let help = match key {
            "concept_in" => {
                "Concept name or UID; descendants and counts-as membership are included"
            }
            "value" if dated => "Date: YYYY-MM-DD; ignored for Exists",
            "kind" if path.contains("/relation/") => "Relation name, such as assigned-to",
            "kind_eq" => "Record kind",
            _ => "Property value",
        };
        input(w, parent, cx, path, &query::text(value), false, help);
    }
}

/// "Sorting", on the sources that sort (PC26–PC29).
fn sorting(w: &mut World, parent: NodeIdx, cx: &Cx, draft: &Value) {
    let source = draft["source"].as_str().unwrap_or("record");
    let offered = query::sorts(source);
    if offered.is_empty() {
        return;
    }
    caption(w, parent, "Sorting", 18.0);
    let head = line_row(w, parent);
    let clock = cx.st.scope == Scope::Clock;
    if !clock {
        let start = offered[0];
        button(
            w,
            head,
            cx,
            "/order",
            Press {
                label: "Add a property sort",
                ..Press::named("Add a property sort. Earlier rules have higher priority.")
            },
            move |q| query::append(q, "/order", json!({ "asc": start })),
        );
    }
    if source == "record" {
        button(
            w,
            head,
            cx,
            "/order",
            Press::named("Add a numeric assertion priority"),
            |q| query::append(q, "/order", json!({"desc": "#task"})),
        );
    }
    if source == "record" && !clock {
        button(
            w,
            head,
            cx,
            "/order",
            Press::named("Add a relation sort"),
            |q| query::append(q, "/order", json!({"link": {"kind": "", "higher": "from"}})),
        );
    }
    for (index, order) in draft["order"].as_array().into_iter().flatten().enumerate() {
        let group = boxed(w, parent);
        let controls = line_row(w, group);
        caption(w, controls, &(index + 1).to_string(), 14.0);
        ordering(w, controls, cx, "/order", index);
        let Some((key, value)) = first(order) else {
            continue;
        };
        let rule = format!("/order/{index}");
        if key == "link" {
            properties(w, group, cx, &format!("{rule}/link"), value);
            continue;
        }
        let direction = |k: &'static str| -> Edit { set(&rule, json!({ k: value.clone() })) };
        select(
            w,
            group,
            cx,
            &rule,
            "Sort direction",
            if key == "asc" {
                "Ascending"
            } else {
                "Descending"
            },
            vec![
                ("Ascending".into(), direction("asc")),
                ("Descending".into(), direction("desc")),
            ],
        );
        let path = format!("{rule}/{key}");
        let field = value.as_str().unwrap_or_default();
        if field.starts_with('#') {
            caption(w, group, "Assertion (#name)", 14.0);
            input(
                w,
                group,
                cx,
                &path,
                field,
                false,
                "Numeric assertion, for example #task. Missing values follow numbered tasks.",
            );
        } else {
            choices(w, group, cx, &path, field, offered);
        }
    }
}

/// Aggregate, fields, included data and the limit (PC30–PC35): never in an Area filter's or a
/// clock's editor (PC76).
fn rest(w: &mut World, parent: NodeIdx, cx: &Cx, draft: &Value) {
    if cx.st.scope != Scope::Full {
        return;
    }
    let source = draft["source"].as_str().unwrap_or("record");
    let groups = query::groups(source);
    if !groups.is_empty() {
        caption(w, parent, "Aggregate", 18.0);
        let aggregate = &draft["aggregate"];
        let start = groups[0];
        let mut options = vec![
            ("None".to_string(), set("/aggregate", Value::Null)),
            (
                "Count".to_string(),
                set("/aggregate", json!({"op": "count", "by": start})),
            ),
            (
                "Sum".to_string(),
                set("/aggregate", json!({"op": "sum", "by": start})),
            ),
        ];
        options.retain(|(name, _)| source != "timeline" || name != "Count");
        select(
            w,
            parent,
            cx,
            "/aggregate",
            "Aggregation",
            aggregate["op"].as_str().unwrap_or("None"),
            options,
        );
        if !aggregate.is_null() {
            caption(w, parent, "Group by", 14.0);
            choices(
                w,
                parent,
                cx,
                "/aggregate/by",
                aggregate["by"].as_str().unwrap_or("total"),
                groups,
            );
        }
    }
    if source == "record" {
        caption(w, parent, "Fields", 18.0);
        fields(w, parent, cx, &draft["fields"]);
        caption(w, parent, "Include", 18.0);
        for (key, template) in query::includes() {
            let value = &draft["include"][key];
            let on = query::included(draft, key);
            let line = line_row(w, parent);
            caption(w, line, &query::title(key), 14.0);
            let path = format!("/include/{key}");
            let (label, name, after) = if on {
                ("Exclude", "Exclude this data", "Include this data")
            } else {
                ("Include", "Include this data", "Exclude this data")
            };
            button(
                w,
                line,
                cx,
                &path,
                Press {
                    label,
                    name,
                    tip: None,
                    focus: Some((path.clone(), after.to_string())),
                },
                move |q| {
                    query::include(q, key, &template);
                    Ok(())
                },
            );
            if on && !value.is_boolean() {
                properties(w, parent, cx, &path, value);
            }
        }
    }
    if query::has_limit(source) {
        caption(w, parent, "Limit", 18.0);
        input(
            w,
            parent,
            cx,
            "/limit",
            &query::text(&draft["limit"]),
            false,
            "Maximum rows; blank means unlimited. Aggregate behavior is defined by the source.",
        );
    }
}

/// "All properties" or the selected ones (PC31–PC32).
fn fields(w: &mut World, parent: NodeIdx, cx: &Cx, value: &Value) {
    let line = line_row(w, parent);
    let all = value.is_null();
    let label = if all {
        "All properties"
    } else {
        "Selected properties"
    };
    let focus = Some((
        "/fields".to_string(),
        (if all {
            "Selected properties"
        } else {
            "All properties"
        })
        .to_string(),
    ));
    let f = set(
        "/fields",
        if all {
            json!(["head", "quantity"])
        } else {
            Value::Null
        },
    );
    button(
        w,
        line,
        cx,
        "/fields",
        Press {
            label,
            name: label,
            tip: Some("Choose returned properties. Identity and Kind are always included."),
            focus,
        },
        move |q| {
            f(q);
            Ok(())
        },
    );
    let Some(values) = value.as_array() else {
        return;
    };
    for (index, value) in values.iter().enumerate() {
        let line = line_row(w, parent);
        caption(
            w,
            line,
            &query::title(value.as_str().unwrap_or_default()),
            14.0,
        );
        button(
            w,
            line,
            cx,
            &format!("/fields/{index}"),
            Press {
                label: "Remove",
                focus: Some(("/fields".to_string(), "Add an output property".to_string())),
                ..Press::named("Remove this property from the results")
            },
            move |q| {
                query::remove(q, "/fields", index);
                Ok(())
            },
        );
    }
    let options = query::FIELDS
        .iter()
        .copied()
        .filter(|f| !values.iter().any(|v| v.as_str() == Some(*f)))
        .map(|f| {
            let add: Edit = Box::new(move |q: &mut Value| {
                let _ = query::append(q, "/fields", json!(f));
            });
            (query::title(f), add)
        })
        .collect();
    select(
        w,
        parent,
        cx,
        "/fields",
        "Add an output property",
        "+",
        options,
    );
}

/// The saved Proteins' query (PC64): the Cell's Records of kind protein with a quantity above 0,
/// by title.
pub fn saved_query() -> Arc<str> {
    Arc::from(json!({"source": "record", "where": [{"kind_eq": "protein"}, {"quantity_gt": "0"}], "fields": ["uid", "kind", "head", "slug", "body"], "order": [{"asc": "head"}]}).to_string())
}

const SAVED_ROW: f32 = 30.0;

/// "Open saved Proteins" (PC63, PC66): shows the list, or closes it without loading.
fn library(w: &mut World, st: &ProteinState, saved: SubId) {
    if w.peek(st.library).unwrap_or(false) {
        w.set(st.library, false);
        w.unsubscribe(saved);
        return;
    }
    w.set(st.library, true);
    say(w, st, LOADING_SAVED);
}

/// The saved Proteins in the form's place (PC63–PC65): one button per Protein, its title or
/// "Protein", its slug as tooltip; the list is live.
fn saved_list(w: &mut World, parent: NodeIdx, st: &Rc<ProteinState>, item: ItemId, saved: SubId) {
    caption(w, parent, SAVED_PROTEINS, 18.0);
    let (head, slug, body) = (
        w.schema.id("head"),
        w.schema.id("slug"),
        w.schema.id("body"),
    );
    let fields: Arc<[FieldId]> = [head, slug, body].into_iter().flatten().collect();
    w.open_query(
        item,
        saved,
        saved_query(),
        SubDemand {
            live: true,
            window: 0..u32::MAX,
            fields,
            keys_only: false,
        },
    );
    let s = st.clone();
    let rows: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let record = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.sub_keys(saved)
                .get(i)
                .map(|k| w.sub_record(saved, *k).unwrap_or(*k))
        });
        let row = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fixed(SAVED_ROW))
                .pad(4.0),
            Visual::NONE,
        );
        let title = move |w: &mut World| -> Arc<str> {
            let text = w
                .read(record)
                .zip(head)
                .map(|(r, f)| w.cell(r, f).display())
                .filter(|t| !t.trim().is_empty());
            text.unwrap_or_else(|| Arc::from(NAME))
        };
        let s2 = s.clone();
        let b = kit::text_button(
            w,
            row,
            LayoutStyle::default().pad_xy(8.0, 5.0),
            kit::text(14.0, kit::SAND_INK),
            title,
            move |w| {
                let Some(r) = w.untrack(|w| w.read(record)) else {
                    return;
                };
                let text = |w: &World, f: Option<FieldId>| {
                    f.map(|f| w.store.peek(r, f).display())
                        .unwrap_or_else(|| Arc::from(""))
                };
                let (name, slug, stored) = (text(w, head), text(w, slug), text(w, body));
                choose(w, &s2, saved, &name, &slug, &stored);
            },
        );
        w.set_visual(b, kit::button_visual(kit::PANEL));
        w.effect(move |w| {
            let tip = w
                .read(record)
                .zip(slug)
                .map(|(r, f)| w.cell(r, f).display())
                .unwrap_or_else(|| Arc::from(""));
            w.untrack(|w| kit::tip(w, b, &tip));
        });
        row
    });
    let list = w.list(
        parent,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(420.0)),
        Visual::NONE,
        ListDef {
            count: 0,
            row_h: SAVED_ROW,
            estimate: None,
        },
        rows,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some(SAVED_PROTEINS.into()),
            ..Default::default()
        },
    );
    let s = st.clone();
    w.effect(move |w| {
        let n = w.sub_keys(saved).len() as u32;
        let state = w
            .store
            .subs
            .get(&saved)
            .map(|s| (s.rev > 0, s.closed.clone()));
        w.untrack(|w| {
            w.set_list_count(list, n);
            match state {
                Some((_, Some(reason))) => say(w, &s, &reason),
                Some((true, None)) if s.status(w).as_ref() == LOADING_SAVED => {
                    say(w, &s, SAVED_PROTEINS)
                }
                _ => {}
            }
        });
    });
    let empty = w.bound_label(
        parent,
        LayoutStyle::default(),
        kit::text(14.0, kit::SAND_INK),
        move |w| {
            let n = w.sub_keys(saved).len();
            let loaded = w.store.subs.get(&saved).is_some_and(|s| s.rev > 0);
            Arc::from(if loaded && n == 0 { NO_SAVED } else { "" })
        },
    );
    w.semantics(
        empty,
        Semantics {
            role: Role::Label,
            name: Some("Saved Proteins status".into()),
            ..Default::default()
        },
    );
}

/// Choosing a saved Protein replaces name, slug and query and closes the list (PC65).
fn choose(w: &mut World, st: &ProteinState, saved: SubId, name: &str, slug: &str, stored: &str) {
    let q = match serde_json::from_str::<Value>(stored) {
        Ok(q) if query::storable(&q) => q,
        Ok(_) => return say(w, st, &format!("Cannot load Protein: {}", query::MALFORMED)),
        Err(e) => return say(w, st, &format!("Cannot load Protein: {e}")),
    };
    if st.scope != Scope::Full && q["source"] != "record" {
        return say(w, st, NEED_RECORDS);
    }
    w.set(
        st.name,
        Arc::from(if name.trim().is_empty() { NAME } else { name }),
    );
    w.set(st.slug, Arc::from(slug));
    w.set(st.library, false);
    w.unsubscribe(saved);
    load(w, st, query::shaped(q));
    changed(w, st);
}

/// "Save" (PC67–PC70): a valid draft with a name and a slug goes to the backend; "Saved", with
/// the backend's warnings, or its refusal. The form takes the stored query.
fn save(w: &mut World, st: &Rc<ProteinState>) {
    let compiled = match query::compile(&st.draft.borrow()) {
        Ok(q) => q,
        Err(problem) => return say(w, st, &problem),
    };
    let (name, slug) = (
        w.peek(st.name).unwrap_or_default(),
        w.peek(st.slug).unwrap_or_default(),
    );
    if name.trim().is_empty() || slug.trim().is_empty() {
        return say(w, st, NEED_NAME);
    }
    let asked = compiled.clone();
    let id = w.action(
        None,
        &RecordAction::SaveProtein {
            slug: slug.trim().into(),
            name: name.trim().into(),
            query: compiled.to_string().into(),
        }
        .json(),
    );
    st.saving.set(Some(id));
    say(w, st, SAVING);
    let s = st.clone();
    w.on_receipt(id, move |w, result| {
        if s.saving.get() != Some(id) {
            return;
        }
        s.saving.set(None);
        if let Err(why) = result {
            return say(w, &s, &why);
        }
        let reply = match w.untrack(|w| w.receipt(id)) {
            Some(ReceiptState::Accepted { reply, .. }) => reply,
            _ => None,
        };
        let saved = reply.as_ref().and_then(|r| r.get::<ProteinSaved>());
        let unchanged = query::compile(&s.draft.borrow()).ok().as_ref() == Some(&asked);
        if let Some(stored) = saved.and_then(|p| serde_json::from_str::<Value>(&p.query).ok())
            && unchanged
            && !same_meaning(&asked, &stored)
        {
            let was_current = w.peek(s.current).unwrap_or(false);
            load(w, &s, query::shaped(stored));
            if was_current {
                *s.answered.borrow_mut() = query::compile(&s.draft.borrow()).ok();
            }
        }
        let warnings = saved
            .map(|p| {
                p.warnings
                    .iter()
                    .map(|x| &**x)
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        say(
            w,
            &s,
            &if warnings.is_empty() {
                SAVED_OK.to_string()
            } else {
                format!("Saved · {warnings}")
            },
        );
    });
}

/// What a result row shows: its position and, for each column it has, the column's title and the
/// value, with the whole value when it was cut (PC53–PC56).
#[derive(PartialEq)]
struct Shown {
    position: u32,
    lines: Vec<Line>,
}

/// A property of a result row: its title, its value as shown, and the whole value when cut.
type Line = (Arc<str>, Arc<str>, Option<Arc<str>>);

fn shown(reply: Option<&Reply>, i: usize) -> Option<Rc<Shown>> {
    let result = reply?.get::<ProteinRows>()?;
    let row = result.rows.get(i)?;
    let lines = result
        .columns
        .iter()
        .filter_map(|c| {
            let v = row.get(&**c)?;
            let (text, cut) = query::shown(v);
            Some((
                Arc::from(query::title(c)),
                Arc::from(text),
                cut.then(|| Arc::from(query::text(v))),
            ))
        })
        .collect();
    Some(Rc::new(Shown {
        position: i as u32 + 1,
        lines,
    }))
}

const LINE: f32 = 20.0;

/// A result row's height before it is measured: its position, then each property's title and
/// value one under the other, 4 px apart.
fn row_height(reply: Option<&Reply>, i: u32) -> f32 {
    let properties = reply
        .and_then(|r| r.get::<ProteinRows>())
        .and_then(|r| r.rows.get(i as usize))
        .and_then(Value::as_object)
        .map_or(1, |o| o.len().min(query::COLUMNS));
    let lines = 2.0 * properties as f32 + 1.0;
    LINE * lines + 4.0 * (lines - 1.0)
}

/// The results (PC51–PC58): the status, "N rows", the presentation buttons and one continuous
/// list of the rows, of which only those in view exist.
fn results(w: &mut World, parent: NodeIdx, st: &Rc<ProteinState>, item: ItemId) {
    let status = st.status;
    let line = w.bound_label(
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        kit::text(14.0, kit::SAND_INK),
        move |w| w.get(status),
    );
    w.semantics(
        line,
        Semantics {
            role: Role::Label,
            name: Some("status".into()),
            live: Some(lince_content::rows::Live::Polite),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let text = w.get(status);
        w.untrack(|w| kit::tip(w, line, &text));
    });
    let result = st.result;
    let count = w.bound_label(
        parent,
        LayoutStyle::default(),
        kit::text(18.0, kit::SAND_INK),
        move |w| {
            let n = w
                .get(result)
                .as_ref()
                .and_then(|r| r.get::<ProteinRows>())
                .map_or(0, |r| r.rows.len());
            Arc::from(format!("{n} rows"))
        },
    );
    w.semantics(
        count,
        Semantics {
            role: Role::Label,
            name: Some("Rows".into()),
            ..Default::default()
        },
    );
    let buttons = kit::column(w, parent, 8.0);
    let s = st.clone();
    let b = kit::boxed_button(w, buttons, "Change presentation…", move |w| {
        present(w, &s, item)
    });
    let full = LayoutStyle::row()
        .w(Sizing::Fill(1.0))
        .pad_xy(8.0, 5.0)
        .min_h(30.0)
        .align(Align::Start, Align::Centre);
    w.set_layout(b, full);
    let s = st.clone();
    let b = kit::boxed_button(w, buttons, "Undo presentation", move |w| {
        undo_presentation(w, &s, item)
    });
    w.set_layout(b, full);

    let rows: RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let line = w.owner_node(
            list,
            NodeKind::Box,
            LayoutStyle::row()
                .w(Sizing::Fill(1.0))
                .gap(8.0)
                .align(Align::Start, Align::Stretch),
            Visual::NONE,
        );
        w.node(
            line,
            NodeKind::Box,
            LayoutStyle::default().w(Sizing::Fixed(1.0)),
            Visual {
                fill: kit::ACCENT,
                ..Visual::NONE
            },
        );
        let row = w.node(
            line,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
            Visual::NONE,
        );
        let content = w.memo(move |w| {
            let i = w.get(index) as usize;
            let reply = w.get(result);
            shown(reply.as_ref(), i)
        });
        w.effect(move |w| {
            let content = w.read(content);
            w.untrack(|w| {
                let Some(content) = content else { return };
                let position = content.position.to_string();
                let p = w.label(
                    row,
                    LayoutStyle::default(),
                    kit::text(16.0, kit::SAND_INK),
                    &position,
                );
                w.semantics(
                    p,
                    Semantics {
                        role: Role::Label,
                        name: Some(format!("Row {position}").into()),
                        ..Default::default()
                    },
                );
                for (title, text, full) in &content.lines {
                    w.label(
                        row,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        kit::text(14.0, kit::SAND_INK),
                        title,
                    );
                    let v = w.label(
                        row,
                        LayoutStyle::default().w(Sizing::Fill(1.0)),
                        kit::text(14.0, kit::SAND_INK),
                        text,
                    );
                    w.semantics(
                        v,
                        Semantics {
                            role: Role::Label,
                            name: Some(title.clone()),
                            value: Some(full.clone().unwrap_or_else(|| text.clone())),
                            ..Default::default()
                        },
                    );
                    if let Some(full) = full {
                        kit::tip(w, v, full);
                    }
                }
            });
        });
        line
    });
    let first = w.peek(result).flatten();
    let n = first
        .as_ref()
        .and_then(|r| r.get::<ProteinRows>())
        .map_or(0, |r| r.rows.len() as u32);
    let estimate = move |i: u32| row_height(first.as_ref(), i);
    let list = w.list(
        parent,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fill(1.0))
            .gap(6.0),
        Visual::NONE,
        ListDef {
            count: n,
            row_h: LINE * 8.0,
            estimate: Some(&estimate),
        },
        rows,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("Results".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let reply = w.get(result);
        w.untrack(|w| {
            let n = reply
                .as_ref()
                .and_then(|r| r.get::<ProteinRows>())
                .map_or(0, |r| r.rows.len() as u32);
            if n > 0 {
                w.report_operation(item, "preview a Protein");
            }
            w.set_list_estimate(list, Rc::new(move |i| row_height(reply.as_ref(), i)));
            w.set_list_count(list, n);
        });
    });
}

/// "Change presentation…" (PC59–PC60 changed): the Program is asked for a Protein Area showing
/// the query's Records as cards.
fn present(w: &mut World, st: &ProteinState, item: ItemId) {
    let compiled = match query::compile(&st.draft.borrow()) {
        Ok(q) => q,
        Err(problem) => return say(w, st, &problem),
    };
    if !query::plain_records(&compiled) {
        return say(w, st, PRESENT_NEEDS);
    }
    let name = w.peek(st.name).unwrap_or_default();
    let name: Arc<str> = if name.trim().is_empty() {
        Arc::from("Protein presentation")
    } else {
        Arc::from(name.trim())
    };
    let (event, root) = (w.rt.event_name(PRESENT), w.rt.root());
    w.emit(
        root,
        event,
        Rc::new(Present {
            castle: item,
            name,
            query: compiled.to_string().into(),
        }),
    );
}

/// "Undo presentation" (PC61): the Area the presentation made goes, and the castle runs its
/// query again.
fn undo_presentation(w: &mut World, st: &ProteinState, item: ItemId) {
    let Some(area) = st.presented.take() else {
        return;
    };
    if st.owner.get() == Some(area) {
        st.owner.set(None);
    }
    w.remove(&[area]);
    run(w, st, item, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_that_differ_only_in_nothing_mean_the_same() {
        let typed = json!({"source": "record", "where": [{"all": [{"kind_eq": "plain"}]}], "order": [], "include": {}, "fields": null, "aggregate": null, "limit": 100});
        let stored = json!({"limit": 100, "source": "record", "where": [{"all": [{"kind_eq": "plain"}]}], "include": {"facts": null, "availability": false, "contact": false}, "order": []});
        assert!(same_meaning(&typed, &stored));
        let resolved =
            json!({"source": "record", "where": [{"all": [{"kind_eq": "task"}]}], "limit": 100});
        assert!(!same_meaning(&typed, &resolved));
        assert!(!same_meaning(&json!({"limit": 100}), &json!({"limit": 10})));
    }

    #[test]
    fn a_row_shows_its_position_and_the_columns_it_has() {
        let rows = ProteinRows {
            query: "{}".into(),
            loaded: true,
            columns: vec!["body".into(), "head".into(), "uid".into(), "value".into()],
            rows: Arc::new(vec![
                json!({"uid": "r_a", "head": "Visible filter fixture", "body": null}),
                json!({"value": 8, "count": 2}),
            ]),
        };
        let reply = Reply::new(rows);
        let first = shown(Some(&reply), 0).expect("a row");
        assert_eq!(first.position, 1);
        let titles: Vec<&str> = first.lines.iter().map(|(t, _, _)| &**t).collect();
        assert_eq!(titles, ["Description", "Title", "Identity"]);
        assert_eq!(&*first.lines[0].1, "", "nothing for none");
        assert_eq!(&*first.lines[1].1, "Visible filter fixture");
        let second = shown(Some(&reply), 1).expect("a group");
        assert_eq!((second.position, second.lines.len()), (2, 1));
        assert_eq!((&*second.lines[0].0, &*second.lines[0].1), ("Value", "8"));
        assert!(shown(Some(&reply), 2).is_none() && shown(None, 0).is_none());
        assert_eq!(row_height(Some(&reply), 0), LINE * 7.0 + 4.0 * 6.0);
    }

    #[test]
    fn earlier_points_up_and_later_points_down() {
        use lince_controls::icon::Icon;
        assert_eq!(icon_of("Move earlier"), Some(Icon::Forward));
        assert_eq!(icon_of("Move later"), Some(Icon::Backward));
    }

    #[test]
    fn a_new_castle_holds_a_new_protein() {
        let def = ProteinDef::new(7);
        assert_eq!(
            (&*def.name, &*def.slug, def.owner, def.scope),
            ("Protein", "", None, Scope::Full)
        );
        assert_eq!(
            serde_json::from_str::<Value>(&def.query).ok(),
            Some(query::default_query())
        );
        let saved: Value = serde_json::from_str(&saved_query()).expect("json");
        assert_eq!(
            saved["where"],
            json!([{"kind_eq": "protein"}, {"quantity_gt": "0"}])
        );
    }
}
