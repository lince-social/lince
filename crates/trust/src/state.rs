//! What a Trust Castle keeps apart from its rows: the form as typed, the Cell's replies, the one
//! question under way and the remote job being followed. Rows are built from it and read it; it
//! lives while the item exists, built or not, and nothing in it is saved (drafts and results are
//! private).

use crate::form::{
    F, FLAGS, Form, Lists, MAX_RULES, Rule, Scope, T, TEXTS, patch_flags, patch_rules, patch_texts,
};
use crate::runs::{Answer, TrustRun, What};
use crate::snapshot::Snapshot;
use lince_content::bus::{MutationId, Reply};
use lince_content::reactive::{EventName, RtExt, ScopeId, Signal};
use lince_content::rows::{NIL, NodeIdx, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::{FieldBinding, World};
use lince_controls::look::{self, INK};
use serde_json::{Value as J, json};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

/// Runs when the user changes a text (never for a text the component sets).
type Typed = Rc<dyn Fn(&mut World, usize)>;

/// The form's texts, as typed: kept while their fields are not built.
pub struct Texts {
    cells: RefCell<Vec<Arc<str>>>,
    /// The field that shows each text, while one is built.
    nodes: RefCell<Vec<NodeIdx>>,
    typed: RefCell<Option<Typed>>,
}

impl Texts {
    fn new() -> Rc<Texts> {
        Rc::new(Texts {
            cells: RefCell::new(TEXTS.iter().map(|t| Arc::from(t.1)).collect()),
            nodes: RefCell::new(vec![NIL; TEXTS.len()]),
            typed: RefCell::new(None),
        })
    }

    pub fn get(&self, t: T) -> Arc<str> {
        self.cells
            .borrow()
            .get(t as usize)
            .cloned()
            .unwrap_or_default()
    }

    fn all(&self) -> Vec<Arc<str>> {
        self.cells.borrow().clone()
    }

    /// Sets a text: its field shows it at once when it is built. Not a change the user typed.
    pub fn set(&self, w: &mut World, i: usize, text: &str) {
        match self.cells.borrow_mut().get_mut(i) {
            Some(c) if &**c != text => *c = Arc::from(text),
            _ => return,
        }
        let node = self.nodes.borrow().get(i).copied().unwrap_or(NIL);
        if node != NIL && w.rows.is_live(node) {
            w.set_field_text(node, text);
        }
    }

    /// Makes field `f` the one that shows and edits text `i`.
    fn bind(self: &Rc<Self>, w: &mut World, f: NodeIdx, i: usize) {
        if let Some(n) = self.nodes.borrow_mut().get_mut(i) {
            *n = f;
        }
        let t = self.clone();
        w.effect(move |w| {
            let now: Arc<str> = w.field_value(f).map(|(t, _)| t).unwrap_or_default();
            let changed = match t.cells.borrow_mut().get_mut(i) {
                Some(c) if *c != now => {
                    *c = now;
                    true
                }
                _ => false,
            };
            let typed = t.typed.borrow().clone();
            if let Some(typed) = typed.filter(|_| changed) {
                w.untrack(|w| typed(w, i));
            }
        });
        let t = self.clone();
        w.on_cleanup(move |_w| {
            if let Some(n) = t.nodes.borrow_mut().get_mut(i)
                && *n == f
            {
                *n = NIL;
            }
        });
    }

    /// A caption above the field of text `t`; the caption is the field's name. A text that takes
    /// more than 4,096 characters gets a field of several lines.
    pub fn input(self: &Rc<Self>, w: &mut World, parent: NodeIdx, t: T, caption: &str) -> NodeIdx {
        let i = t as usize;
        let max = TEXTS[i].2;
        w.label(
            parent,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(crate::ui::CAPTION, INK),
            caption,
        );
        let text = self.get(t);
        let f = if max > 4096 {
            let l = LayoutStyle {
                min: [0.0, 58.0],
                max: [f32::INFINITY, 160.0],
                ..LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0).clip()
            };
            let f = w.field(
                parent,
                l,
                look::field_visual(),
                look::input_text(),
                FieldBinding::Local,
                true,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some(caption.into()),
                    ..Default::default()
                },
            );
            if let Some(fs) = w.fields.get_mut(&f) {
                fs.field.max_chars = max;
            }
            if !text.is_empty() {
                w.set_field_text(f, &text);
            }
            f
        } else {
            let f = w.field(
                parent,
                LayoutStyle::default().w(Sizing::Fill(1.0)).pad(4.0),
                look::field_visual(),
                look::input_text(),
                FieldBinding::Local,
                false,
            );
            w.semantics(
                f,
                Semantics {
                    role: Role::TextInput,
                    name: Some(caption.into()),
                    ..Default::default()
                },
            );
            if let Some(fs) = w.fields.get_mut(&f) {
                fs.field.max_chars = max;
            }
            if !text.is_empty() {
                w.set_field_text(f, &text);
            }
            f
        };
        self.bind(w, f, i);
        f
    }
}

/// The form's conditions, each under an id of its own so its rows stay while others come and go.
pub struct Rules {
    list: RefCell<Vec<(u32, Rule)>>,
    next: Cell<u32>,
    /// Counts what changes outside a condition's own text fields.
    pub rev: Signal<u32>,
}

impl Rules {
    fn bump(&self, w: &mut World) {
        let rev = w.peek(self.rev).unwrap_or(0);
        w.set(self.rev, rev.wrapping_add(1));
    }

    /// The conditions of `scopes`, in order; tracked.
    pub fn ids(&self, w: &mut World, scopes: &[Scope]) -> Vec<u32> {
        let _ = w.get(self.rev);
        self.list
            .borrow()
            .iter()
            .filter(|(_, r)| scopes.contains(&r.scope))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Condition `id` and its number among all (from 1).
    pub fn get(&self, id: u32) -> Option<(usize, Rule)> {
        self.list
            .borrow()
            .iter()
            .enumerate()
            .find(|(_, (i, _))| *i == id)
            .map(|(n, (_, r))| (n + 1, r.clone()))
    }

    pub fn edit(&self, id: u32, f: impl FnOnce(&mut Rule)) {
        if let Some((_, r)) = self.list.borrow_mut().iter_mut().find(|(i, _)| *i == id) {
            f(r);
        }
    }

    pub fn all(&self) -> Vec<Rule> {
        self.list.borrow().iter().map(|(_, r)| r.clone()).collect()
    }

    fn replace(&self, w: &mut World, rules: Vec<Rule>) {
        let mut list = self.list.borrow_mut();
        list.clear();
        for r in rules {
            list.push((self.next.get(), r));
            self.next.set(self.next.get().wrapping_add(1));
        }
        drop(list);
        self.bump(w);
    }
}

/// What asking around keeps: the questions reviewed, the local analysis beside them, the job, its
/// progress, the original opened and the merged check.
pub struct Remote {
    pub review: Signal<Snapshot>,
    pub local: Signal<Snapshot>,
    pub job: Signal<Option<Arc<str>>>,
    pub progress: Signal<Snapshot>,
    pub document: Signal<Snapshot>,
    pub verified: Signal<Snapshot>,
    /// The run that follows the job, while it is under way.
    pub run: Signal<Option<MutationId>>,
}

/// The pages of the long texts and lists shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Page {
    Analysis,
    Serving,
    Custody,
    Remote,
    Verified,
}

/// The sections of the panel; one is shown at a time.
pub const SECTIONS: [&str; 9] = [
    "Contacts",
    "Paths",
    "Analysis",
    "Ask around",
    "Organ roots",
    "Sharing",
    "Custody",
    "Claims",
    "Recipes",
];

/// A section by its place in [`SECTIONS`].
pub mod section {
    pub const CONTACTS: usize = 0;
    pub const ANALYSIS: usize = 2;
    pub const ROOTS: usize = 4;
    pub const SHARING: usize = 5;
    pub const CLAIMS: usize = 7;
}

/// What a castle opened for something does once the identity choices are known.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Analyze,
    OpenSnapshot(J),
}

/// What a Trust Castle is opened for, by another component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opening {
    /// A Person's or an Organ's permitted Transfer experience: analysed at once.
    Subject { organ: bool, uid: Arc<str> },
    /// A profile's signed claim (the document's JSON text), to inspect and check independently.
    Claim(Arc<str>),
    /// An Organ's owner identity, to compare or recover.
    OrganRoot(Arc<str>),
    /// Sharing one piece of evidence: the Record, its kind (0 receipt, 1 contact, 2 claim) and
    /// whether a recipe's changing outputs are meant.
    Serving {
        record: Arc<str>,
        kind: u8,
        recipe: bool,
    },
}

impl Opening {
    /// As one line of text (a saved setting, an event's payload).
    pub fn to_text(&self) -> String {
        match self {
            Opening::Subject { organ, uid } => {
                format!("subject:{}:{uid}", if *organ { "organ" } else { "person" })
            }
            Opening::Claim(document) => format!("claim:{document}"),
            Opening::OrganRoot(uid) => format!("organ-root:{uid}"),
            Opening::Serving {
                record,
                kind,
                recipe,
            } => format!("serving:{kind}:{}:{record}", u8::from(*recipe)),
        }
    }

    pub fn parse(text: &str) -> Option<Opening> {
        let (what, rest) = text.split_once(':')?;
        match what {
            "subject" => {
                let (kind, uid) = rest.split_once(':')?;
                (matches!(kind, "person" | "organ") && !uid.is_empty()).then(|| Opening::Subject {
                    organ: kind == "organ",
                    uid: uid.into(),
                })
            }
            "claim" => Some(Opening::Claim(rest.into())),
            "organ-root" => (!rest.is_empty()).then(|| Opening::OrganRoot(rest.into())),
            "serving" => {
                let mut parts = rest.splitn(3, ':');
                let kind = parts.next()?.parse::<u8>().ok().filter(|k| *k < 3)?;
                let recipe = parts.next()? == "1";
                Some(Opening::Serving {
                    record: parts.next()?.into(),
                    kind,
                    recipe,
                })
            }
            _ => None,
        }
    }
}

/// One castle's kept state.
pub struct State {
    pub item: ItemId,
    scope: ScopeId,
    pub texts: Rc<Texts>,
    flags: Vec<Signal<usize>>,
    pub rules: Rc<Rules>,
    pub lists: Signal<Rc<Lists>>,
    /// The identity choices.
    pub context: Signal<Snapshot>,
    /// The Cell's newest reply that is a result to read.
    pub result: Signal<Snapshot>,
    /// The disclosure, the claim and the recipe reviewed before signing: at most one at a time.
    pub reviews: [Signal<Snapshot>; 3],
    pub remote: Remote,
    pub notice: Signal<Arc<str>>,
    /// The question under way and whether it is long work.
    pub pending: Signal<Option<(MutationId, bool)>>,
    /// Counts the draft's changes: an answer to an older draft is dropped.
    generation: Cell<u64>,
    pub section: Signal<usize>,
    /// The one section shown alone, as the old castle opened for an Organ's owner identity or a
    /// Record's evidence sharing; `None`: the full trust analysis, every section.
    pub focus: Signal<Option<usize>>,
    pages: [Signal<usize>; 5],
    /// The claim checks made, each with the form it was made under.
    checks: RefCell<Vec<(String, Snapshot)>>,
    steps: RefCell<Vec<Step>>,
    asked_context: Cell<bool>,
    wired: Cell<bool>,
    open_record: EventName,
}

pub const REVIEW_CONTACT: usize = 0;
pub const REVIEW_CLAIM: usize = 1;
pub const REVIEW_RECIPE: usize = 2;

/// A refusal's plain reason, without the backend's category in front.
pub fn plain(reason: &str) -> &str {
    let mut r = reason;
    loop {
        match [
            "conflict: ",
            "forbidden: ",
            "store: ",
            "invalid-input: ",
            "encountered unexpected or invalid data: ",
        ]
        .iter()
        .find_map(|p| r.strip_prefix(p))
        {
            Some(rest) => r = rest,
            None => return r,
        }
    }
}

fn answer(r: Option<&Reply>) -> Option<&J> {
    r.and_then(|r| r.get::<Answer>()).map(|a| &a.0)
}

impl State {
    pub fn new(w: &mut World, item: ItemId) -> State {
        let snap = |w: &mut World| w.signal(Snapshot::default());
        State {
            item,
            scope: w.current_scope(),
            texts: Texts::new(),
            flags: FLAGS.iter().map(|f| w.signal(f.1)).collect(),
            rules: Rc::new(Rules {
                list: RefCell::default(),
                next: Cell::new(0),
                rev: w.signal(0),
            }),
            lists: w.signal(Rc::new(Lists::default())),
            context: snap(w),
            result: snap(w),
            reviews: [snap(w), snap(w), snap(w)],
            remote: Remote {
                review: snap(w),
                local: snap(w),
                job: w.signal(None),
                progress: snap(w),
                document: snap(w),
                verified: snap(w),
                run: w.signal(None),
            },
            notice: w.signal(Arc::from(
                "Choose the Person whose evidence you want to manage.",
            )),
            pending: w.signal(None),
            generation: Cell::new(0),
            section: w.signal(section::CONTACTS),
            focus: w.signal(None),
            pages: std::array::from_fn(|_| w.signal(0)),
            checks: RefCell::default(),
            steps: RefCell::default(),
            asked_context: Cell::new(false),
            wired: Cell::new(false),
            open_record: w.rt.event_name(crate::OPEN_RECORD),
        }
    }

    /// Once, in the state's own scope: typing counts as a change of the draft, and the remote
    /// job's run is followed whether or not the panel has rows.
    pub fn wire(self: &Rc<Self>, w: &mut World) {
        if self.wired.replace(true) {
            return;
        }
        let me: Weak<State> = Rc::downgrade(self);
        *self.texts.typed.borrow_mut() = Some(Rc::new(move |w: &mut World, i: usize| {
            if let Some(s) = me.upgrade() {
                s.typed(w, i);
            }
        }));
        let me: Weak<State> = Rc::downgrade(self);
        w.effect(move |w| {
            let Some(s) = me.upgrade() else { return };
            let Some(id) = w.get(s.remote.run) else {
                return;
            };
            let Some(state) = w.run_state(id) else { return };
            w.untrack(|w| s.followed(w, &state));
        });
    }

    /// Choice `f`'s state, tracked.
    pub fn flag(&self, w: &mut World, f: F) -> usize {
        w.get(self.flags[f as usize])
    }

    pub fn flag_signal(&self, f: F) -> Signal<usize> {
        self.flags[f as usize]
    }

    pub fn set_flag(&self, w: &mut World, f: F, state: usize) {
        w.set(self.flags[f as usize], state);
    }

    pub fn page_signal(&self, p: Page) -> Signal<usize> {
        self.pages[p as usize]
    }

    pub fn set_page(&self, w: &mut World, p: Page, page: usize) {
        w.set(self.pages[p as usize], page);
    }

    pub fn say(&self, w: &mut World, msg: &str) {
        w.set(self.notice, Arc::from(msg));
    }

    /// The acting Person, as typed or as the Cell named it.
    pub fn person(&self) -> Arc<str> {
        self.texts.get(T::Person)
    }

    /// The form as it stands, untracked.
    pub fn form(&self, w: &World) -> Form {
        Form {
            texts: self.texts.all(),
            flags: self.flags.iter().map(|f| w.peek(*f).unwrap_or(0)).collect(),
            rules: self.rules.all(),
            lists: w.peek(self.lists).map(|l| (*l).clone()).unwrap_or_default(),
        }
    }

    /// Takes a patch of the form (a reply that fills fields). Not a change of the draft.
    pub fn apply_patch(&self, w: &mut World, patch: &J) {
        for (i, text) in patch_texts(patch) {
            self.texts.set(w, i, text);
        }
        for (i, state) in patch_flags(patch) {
            w.set(self.flags[i], state);
        }
        if let Some(rules) = patch_rules(patch) {
            self.rules.replace(w, rules);
        }
        let mut lists = w.peek(self.lists).map(|l| (*l).clone()).unwrap_or_default();
        if lists.apply(patch) {
            w.set(self.lists, Rc::new(lists));
        }
    }

    pub fn edit_lists(&self, w: &mut World, f: impl FnOnce(&mut Lists)) {
        let mut lists = w.peek(self.lists).map(|l| (*l).clone()).unwrap_or_default();
        f(&mut lists);
        w.set(self.lists, Rc::new(lists));
    }

    fn clear_reviews(&self, w: &mut World) {
        for r in self.reviews {
            w.set(r, Snapshot::default());
        }
        w.set(self.remote.review, Snapshot::default());
    }

    /// The draft changed: the reviews no longer describe it, an answer still to come is for an
    /// older draft, and a remote job is forgotten (closing or changing the view cancels it).
    /// With `clear_result` the result shown goes too.
    pub fn touch(self: &Rc<Self>, w: &mut World, clear_result: bool) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.clear_reviews(w);
        self.drop_remote(w);
        if clear_result {
            w.set(self.result, Snapshot::default());
            self.set_page(w, Page::Analysis, 0);
        }
    }

    /// The user changed text `i`.
    fn typed(self: &Rc<Self>, w: &mut World, i: usize) {
        if i == T::Person as usize {
            let person = self.person();
            self.clear_scope(w);
            self.texts.set(w, T::Person as usize, &person);
            return;
        }
        let keeps = i < T::Anchor as usize;
        let identity =
            i == T::Import as usize && w.peek(self.result).is_some_and(|r| r["kind"] == "identity");
        self.touch(w, !keeps || identity);
    }

    /// Everything but the acting Person back to a new castle's.
    pub fn clear_scope(self: &Rc<Self>, w: &mut World) {
        for (i, t) in TEXTS.iter().enumerate() {
            if i != T::Person as usize {
                self.texts.set(w, i, t.1);
            }
        }
        for (i, f) in FLAGS.iter().enumerate() {
            w.set(self.flags[i], f.1);
        }
        self.rules.replace(w, Vec::new());
        let organ = w
            .peek(self.lists)
            .map(|l| l.organ.clone())
            .unwrap_or_default();
        w.set(
            self.lists,
            Rc::new(Lists {
                organ,
                ..Lists::default()
            }),
        );
        self.checks.borrow_mut().clear();
        self.steps.borrow_mut().clear();
        for p in self.pages {
            w.set(p, 0);
        }
        if let Some((id, _)) = w.peek(self.pending).flatten() {
            w.forget_run(id);
            w.set(self.pending, None);
        }
        self.touch(w, true);
    }

    /// The acting Person chosen from the profiles.
    pub fn choose_person(self: &Rc<Self>, w: &mut World, person: &str) {
        let now = self.person();
        if !now.is_empty() && &*now != person {
            self.clear_scope(w);
        }
        self.adopt_person(w, person);
        self.texts.set(w, T::Import as usize, "");
        self.texts.set(w, T::Readers as usize, "");
        self.touch(w, true);
    }

    fn adopt_person(&self, w: &mut World, person: &str) {
        self.texts.set(w, T::Person as usize, person);
        if self.texts.get(T::Subject).is_empty() {
            self.texts.set(w, T::Subject as usize, person);
            w.set(self.flags[F::SubjectOrgan as usize], 0);
        }
        if self.texts.get(T::Anchor).is_empty() {
            self.texts.set(w, T::Anchor as usize, person);
            w.set(self.flags[F::AnchorOrgan as usize], 0);
        }
    }

    /// Adds a condition (at most 64 per scope).
    pub fn add_rule(self: &Rc<Self>, w: &mut World, scope: Scope, exclusion: bool) {
        let count = self
            .rules
            .list
            .borrow()
            .iter()
            .filter(|(_, r)| r.scope == scope)
            .count();
        if count < MAX_RULES {
            let id = self.rules.next.get();
            self.rules.next.set(id.wrapping_add(1));
            self.rules
                .list
                .borrow_mut()
                .push((id, Rule::new(scope, exclusion)));
            self.rules.bump(w);
        }
        self.touch(w, true);
    }

    pub fn remove_rule(self: &Rc<Self>, w: &mut World, id: u32) {
        self.rules.list.borrow_mut().retain(|(i, _)| *i != id);
        self.rules.bump(w);
        self.touch(w, true);
    }

    /// A condition's choice changed (its texts change through [`Rules::edit`] and `touch`).
    pub fn change_rule(self: &Rc<Self>, w: &mut World, id: u32, f: impl FnOnce(&mut Rule)) {
        self.rules.edit(id, f);
        self.rules.bump(w);
        self.touch(w, true);
    }

    /// The identity choices are asked for once, when the panel is first built.
    pub fn bootstrap(self: &Rc<Self>, w: &mut World) {
        if !self.asked_context.replace(true) {
            self.ask(w, What::Context, J::Null);
        }
    }

    /// What the castle was opened for (by another component).
    pub fn open(self: &Rc<Self>, w: &mut World, opening: &Opening) {
        let subject = |s: &Rc<State>, w: &mut World, organ: bool, uid: &str| {
            s.texts.set(w, T::Contact as usize, uid);
            s.set_flag(w, F::ContactOrgan, usize::from(organ));
            s.texts.set(w, T::Subject as usize, uid);
            s.set_flag(w, F::SubjectOrgan, usize::from(organ));
            s.steps.borrow_mut().push(Step::Analyze);
        };
        match opening {
            Opening::Subject { organ, uid } => {
                subject(self, w, *organ, uid);
                w.set(self.section, section::ANALYSIS);
            }
            Opening::Claim(document) => {
                let Ok(document) = serde_json::from_str::<J>(document) else {
                    self.say(w, "This profile claim could not be read");
                    return;
                };
                self.steps
                    .borrow_mut()
                    .extend([Step::OpenSnapshot(document), Step::Analyze]);
                w.set(self.section, section::CLAIMS);
            }
            Opening::OrganRoot(uid) => {
                subject(self, w, true, uid);
                self.texts.set(w, T::RootSubject as usize, uid);
                w.set(self.section, section::ROOTS);
                w.set(self.focus, Some(section::ROOTS));
            }
            Opening::Serving {
                record,
                kind,
                recipe,
            } => {
                self.texts.set(w, T::ServingSource as usize, record);
                self.set_flag(w, F::ServingKind, usize::from(*kind));
                self.set_flag(w, F::ServingRecipe, usize::from(*recipe));
                w.set(self.section, section::SHARING);
                w.set(self.focus, Some(section::SHARING));
            }
        }
        self.touch(w, true);
        if w.peek(self.context).is_some_and(|c| c.is_object()) {
            self.next_step(w);
        }
    }

    /// Asks the Cell. One question at a time: the next waits for the answer (or for Stop).
    pub fn ask(self: &Rc<Self>, w: &mut World, what: What, arg: J) {
        if w.peek(self.pending).flatten().is_some() {
            self.say(w, "Wait for the current request");
            return;
        }
        if what == What::RemotePreview {
            self.drop_remote(w);
        }
        if matches!(what, What::CustodyInspect) {
            self.set_page(w, Page::Custody, 0);
        }
        let spec = TrustRun {
            what,
            arg,
            form: self.form(w),
        }
        .spec();
        let id = w.run(Some(self.item), None, &spec);
        w.set(self.pending, Some((id, what.long())));
        let (generation, me) = (self.generation.get(), self.clone());
        w.on_run_end(id, move |w, state| me.ended(w, what, generation, state));
    }

    /// Stop: the question under way ends at the Cell's next check.
    pub fn stop(&self, w: &mut World) {
        if let Some((id, _)) = w.peek(self.pending).flatten() {
            w.stop(id);
        }
    }

    fn ended(self: &Rc<Self>, w: &mut World, what: What, generation: u64, state: &RunState) {
        w.set(self.pending, None);
        if generation != self.generation.get() {
            self.say(
                w,
                "Draft changed. Refresh retained disclosures to see completed requests.",
            );
            return;
        }
        match state {
            RunState::Done(reply) => match answer(reply.as_ref()) {
                Some(result) => self.receive(w, result.clone()),
                None => self.say(w, "Updated from the Cell"),
            },
            RunState::Failed(why) => {
                if what.name().starts_with("Remote") {
                    self.reset_remote(w);
                }
                w.set(self.result, Snapshot::default());
                self.clear_reviews(w);
                self.say(w, plain(why));
            }
            _ => self.say(w, "Stopped"),
        }
    }

    /// A reply of the Cell.
    fn receive(self: &Rc<Self>, w: &mut World, result: J) {
        if let Some(patch) = result.get("form") {
            self.apply_patch(w, patch);
        }
        let kind = result["kind"].as_str().unwrap_or("").to_string();
        if kind.starts_with("remote_") {
            self.remote_reply(w, Snapshot::from(result));
            self.say(w, "Reader-owned remote evidence updated");
            return;
        }
        match kind.as_str() {
            "contact_context" => {
                if let Some(person) = result["person"].as_str() {
                    let now = self.person();
                    if !now.is_empty() && &*now != person {
                        self.clear_scope(w);
                    }
                    self.adopt_person(w, person);
                }
                let organ: Arc<str> = result["organ"].as_str().unwrap_or("").into();
                self.edit_lists(w, |l| l.organ = organ);
                w.set(self.context, Snapshot::from(result));
                if !self.person().is_empty() {
                    self.next_step(w);
                }
            }
            "contact_review" | "claim_review" | "recipe_review" => {
                let (slot, notice) = match kind.as_str() {
                    "contact_review" => (
                        REVIEW_CONTACT,
                        "Review these exact fields, audience and expiry before signing.",
                    ),
                    "claim_review" => (
                        REVIEW_CLAIM,
                        "Review the exact issuer, subject, amount, basis, audience and term before signing this claim.",
                    ),
                    _ => (
                        REVIEW_RECIPE,
                        "Review the exact output scope, signing Cell, audience and expiry before enabling automatic publication.",
                    ),
                };
                self.clear_reviews(w);
                w.set(self.reviews[slot], Snapshot::from(result));
                self.say(w, notice);
            }
            "form" => {
                let notice = result["notice"]
                    .as_str()
                    .unwrap_or("Updated from the Cell")
                    .to_string();
                self.say(w, &notice);
                if result["then"] == "remote_preview" {
                    self.ask(w, What::RemotePreview, J::Null);
                } else {
                    self.next_step(w);
                }
            }
            "text" => {
                w.copy_text(result["text"].as_str().unwrap_or(""));
                let notice = result["notice"].as_str().unwrap_or("Copied").to_string();
                self.say(w, &notice);
            }
            _ => {
                if matches!(
                    kind.as_str(),
                    "measurement" | "query_analysis" | "claim_check"
                ) {
                    self.set_page(w, Page::Analysis, 0);
                }
                let result = Snapshot::from(result);
                if kind == "claim_check" {
                    let mut checks = self.checks.borrow_mut();
                    if checks.len() >= 8 {
                        checks.remove(0);
                    }
                    checks.push((self.form(w).to_json().to_string(), result.clone()));
                }
                self.clear_reviews(w);
                w.set(self.result, result);
                self.say(w, "Updated from the Cell");
            }
        }
    }

    fn next_step(self: &Rc<Self>, w: &mut World) {
        let step = {
            let mut steps = self.steps.borrow_mut();
            if steps.is_empty() {
                None
            } else {
                Some(steps.remove(0))
            }
        };
        match step {
            Some(Step::Analyze) => self.ask(w, What::Analyze, J::Null),
            Some(Step::OpenSnapshot(document)) => {
                self.ask(w, What::OpenSnapshot, json!({ "document": document }))
            }
            None => {}
        }
    }

    /// The newest claim check made of `document` under the form as it stands, if any.
    pub fn cached_check(&self, w: &World, document: &J) -> Option<Snapshot> {
        let form = self.form(w).to_json().to_string();
        self.checks
            .borrow()
            .iter()
            .rev()
            .find(|(f, c)| *f == form && c["document"] == *document)
            .map(|(_, c)| c.clone())
    }

    /// A reply about the remote questions or their job.
    fn remote_reply(&self, w: &mut World, result: Snapshot) {
        let r = &self.remote;
        match result["kind"].as_str().unwrap_or("") {
            "remote_review" => {
                w.set(r.verified, Snapshot::default());
                w.set(r.review, result.clone());
                w.set(r.local, result.clone());
                self.set_page(w, Page::Remote, 0);
            }
            "remote_unavailable" => {
                w.set(r.review, Snapshot::default());
                w.set(r.local, result.clone());
            }
            "remote_started" => {
                w.set(r.verified, Snapshot::default());
                w.set(r.job, result["job"].as_str().map(Arc::from));
                w.set(r.review, Snapshot::default());
            }
            "remote_cancelled" => {
                w.set(r.verified, Snapshot::default());
                if result["forgotten"] == true {
                    w.set(r.job, None);
                }
                w.set(r.review, Snapshot::default());
                w.set(r.document, Snapshot::default());
            }
            "remote_verified" => {
                w.set(r.verified, result);
                self.set_page(w, Page::Verified, 0);
                return;
            }
            "remote_artifact" => {
                w.set(r.document, result);
                self.set_page(w, Page::Remote, 0);
                return;
            }
            "remote_progress" => {
                let shown = w.peek(r.document).unwrap_or_default();
                if shown.is_object()
                    && !result["artifacts"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(|row| row["hash"] == shown["hash"]))
                {
                    w.set(r.document, Snapshot::default());
                }
            }
            _ => {}
        }
        w.set(r.progress, result);
    }

    /// Starts the reviewed remote questions: a run that follows the job until it rests.
    pub fn start_remote(self: &Rc<Self>, w: &mut World) {
        let review = w.peek(self.remote.review).unwrap_or_default();
        if !review.is_object() {
            self.say(w, "Review the actual questions and recipients first");
            return;
        }
        if w.peek(self.remote.run).flatten().is_some() {
            self.say(w, "Wait for the current request");
            return;
        }
        let spec = TrustRun {
            what: What::RemoteStart,
            arg: (*review).clone(),
            form: self.form(w),
        }
        .spec();
        let id = w.run(Some(self.item), None, &spec);
        w.set(
            self.remote.job,
            review["review"]["nonce"].as_str().map(Arc::from),
        );
        w.set(self.remote.run, Some(id));
    }

    /// The remote job's run reported or ended.
    fn followed(self: &Rc<Self>, w: &mut World, state: &RunState) {
        match state {
            RunState::Running(p) | RunState::Stopping(p) => {
                if let Some(v) = answer(p.partial.as_ref()) {
                    self.remote_reply(w, Snapshot::from(v.clone()));
                }
            }
            RunState::Done(reply) => {
                if let Some(v) = answer(reply.as_ref()) {
                    self.remote_reply(w, Snapshot::from(v.clone()));
                }
                w.set(self.remote.run, None);
            }
            RunState::Failed(why) => {
                self.reset_remote(w);
                self.say(w, plain(why));
            }
            RunState::Stopped(_) => {
                self.reset_remote(w);
                self.say(w, "Remote query stopped and its evidence discarded");
            }
        }
    }

    fn reset_remote(&self, w: &mut World) {
        let r = &self.remote;
        for s in [r.review, r.local, r.progress, r.document, r.verified] {
            w.set(s, Snapshot::default());
        }
        w.set(r.job, None);
        w.set(r.run, None);
    }

    /// Forgets the remote job, if there is one: its run is stopped (the Cell forgets the job with
    /// it), or, when the run has ended, the Cell is told to forget it. What it collected goes.
    pub fn drop_remote(&self, w: &mut World) {
        let job = w.peek(self.remote.job).flatten();
        match w.peek(self.remote.run).flatten() {
            Some(id) => w.forget_run(id),
            None => {
                if let Some(job) = &job {
                    let spec = TrustRun {
                        what: What::RemoteForget,
                        arg: json!(&**job),
                        form: self.form(w),
                    }
                    .spec();
                    let _ = w.run(None, None, &spec);
                }
            }
        }
        if job.is_some() || w.peek(self.remote.run).flatten().is_some() {
            self.reset_remote(w);
        }
    }

    /// Opens a Record by its uid (the Program places its full view).
    pub fn open_record(&self, w: &mut World, uid: &str) {
        w.emit(self.scope, self.open_record, Rc::new(Arc::<str>::from(uid)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opening_round_trips_as_text() {
        let all = [
            Opening::Subject {
                organ: true,
                uid: "r_organ".into(),
            },
            Opening::Subject {
                organ: false,
                uid: "r_person".into(),
            },
            Opening::Claim(r#"{"statement":{"title":"a:b"}}"#.into()),
            Opening::OrganRoot("r_o".into()),
            Opening::Serving {
                record: "r_1".into(),
                kind: 2,
                recipe: true,
            },
        ];
        for o in all {
            assert_eq!(
                Opening::parse(&o.to_text()),
                Some(o.clone()),
                "{}",
                o.to_text()
            );
        }
        assert_eq!(Opening::parse("subject:cell:r_x"), None);
        assert_eq!(Opening::parse("serving:7:0:r_x"), None);
        assert_eq!(
            plain("forbidden: invalid-input: Choose 1–366 days"),
            "Choose 1–366 days"
        );
    }
}
