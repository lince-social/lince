//! The Karma Castle's rule table (parity K, round 1's live part): automation rules — a condition,
//! a threshold and a consequence — listed from one live query, selected, filtered, created, edited
//! several at once, paused, resumed and deleted after a question.
//!
//! Changed from the earlier castle (K52–K54, K64–K66): a save, a pause or a deletion shows at once and
//! several may be under way together; each answers by its own receipt, and a refusal keeps its draft
//! open (or brings the rule back) with the reason. The table is one continuous list of fixed
//! columns (K15, K17 changed). The Simulation panel ([`sim`], K86–K97) runs the unsaved rules as a
//! run the user can Stop; pointing at a field, or coming to it with the keyboard, shows what its
//! tokens name and its readings ([`hint`], K45–K50), following the Cell's data; an editor offers
//! suggestions and shared fields ([`suggest`], K36–K44). Below the rules, each built only while it
//! is open: scheduled changes ([`schedules`]), the Simulation, a rule's history ([`history`]),
//! commands ([`commands`]) and Ailuros device access with the firmware setup ([`ailuros`],
//! [`firmware`]). The execution line (K3, K8) is a live row.

pub mod ailuros;
pub mod commands;
pub mod firmware;
pub mod hint;
pub mod history;
pub mod schedules;
pub mod sim;
pub mod suggest;

use crate::actions::{LifeAction, Link, Links};
use crate::clock::Clock;
use crate::form;
use crate::queries::LifeQuery;
use crate::runs::Proposal;
use lince_content::bus::{FieldId, RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT, INK};
use lince_controls::theme::Token;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A new castle's size (K2).
pub const SIZE: [f32; 2] = [980.0, 620.0];
/// The longest name or slug, and the longest field, in bytes (K51).
pub const MAX_NAME_BYTES: usize = 256;
pub const MAX_FIELD_BYTES: usize = 16_384;
/// The longest filter (K25).
pub const MAX_FILTER_CHARS: usize = 256;
const SLUG_REFUSAL: &str = "Use an optional lowercase slug with letters, numbers, hyphens or dots";
/// The table's columns (K15): each as wide as its widest cell, in every line.
const COLUMNS: [&str; 5] = ["Name", "Slug", "Condition", "Threshold", "Consequence"];
/// The selection cell's width, its grid line excluded, and the selection box's size.
const SELECTION: f32 = 28.0;
const CHECK: f32 = 16.0;
/// The margin at each end of a line, where a rule's actions show, and the actions' size.
const MARGIN: f32 = 22.0;
const ACTION: f32 = 16.0;
/// The info marks' size.
const INFO: f32 = 14.0;
/// The panels below the rules (the old castle's: plain columns in the scrolling area, no frame of
/// their own, nothing between their parts).
const PANEL_FRAME: Visual = Visual::NONE;
/// The filter's text size: the one-line editor's 16 px (the old castle's was the multi-line
/// editor's 22 px, a known old bug: the owner's choice of 2 December 2026).
const EDITOR: f32 = look::INPUT;
/// The table's grid lines ("Table grid").
const GRID: u32 = look::token(Token::TableGrid);
/// A named event that opens a Karma Castle with a prepared new rule (K133 changed): JSON text
/// (`Arc<str>`) `{"name", "slug", "condition", "threshold", "consequence"}`. The Program opens it.
pub const OPEN_RULE_DRAFT: &str = "open-rule-draft";
/// A named event that opens a Karma Castle filtered on a text (`Arc<str>`): a habit's rule slug
/// (K26, instinct's "Open Karma"). The Program opens it.
pub const OPEN_KARMA: &str = "open-karma";
/// The operations reported when a rule was saved, and when one was paused (K138).
pub const OP_SAVE_RULE: &str = "save a rule";
pub const OP_PAUSE_RULE: &str = "pause a rule";
/// The most open edits saved with a castle (K135).
pub const MAX_SAVED_EDITS: usize = 1_000;
/// Whether Karma runs on this Cell (K3, K8): the live list [`LifeQuery::Rows`] of one row, whose
/// `life_data` is `{"executing": bool, "reason": text or null, "failure": text or null,
/// "retrying": bool}`, or `{"error": text or null}` when the Cell could not be asked.
pub const EXECUTION: &str = "karma.execution";
/// What the three field columns' info marks say (K12–K13).
const ABOUT: [&str; 3] = [
    "The condition calculates a quantity from numbers, record quantities and frequencies. For example, @balance * freq(@weekly) uses the balance when the weekly frequency fires. startup(@local-cell) is 1 when this Cell starts after boot and 0 otherwise. Behaviors can insert a saved Signal or a fresh calculation into this equation.",
    "The threshold decides whether the calculated quantity should trigger the consequence. Use >0 for positive values, >=10 for at least ten, !=0 for any nonzero value, or always.",
    "The consequence chooses the record to change. @target sets its quantity to the calculated value; @target: command(\"…\") runs a command on that record.",
];

/// An open edit as it is saved with the castle (K135).
#[derive(Clone, Debug, PartialEq)]
pub struct SavedEdit {
    pub rule: RecordId,
    pub revision: Option<i64>,
    pub texts: [Arc<str>; 5],
}

/// The unsaved rules saved with the castle (K135): the new rule and every open edit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedDrafts {
    pub new: Option<[Arc<str>; 5]>,
    pub edits: Vec<SavedEdit>,
}

/// The castle's settings, saved with the workspace (K26).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KarmaDef {
    pub sub: SubId,
    /// The filter's text.
    pub filter: Arc<str>,
    /// The Simulation form (K135).
    pub sim: sim::SimForm,
    /// The new rule and the open edits (K135); a castle opened with a prepared rule starts with
    /// it here (K133).
    pub drafts: SavedDrafts,
    /// The open schedule editor (K135), as its draft's JSON.
    pub schedule: Option<Arc<str>>,
    /// The rule whose condition opens for editing once it arrives (K132); not saved.
    pub focus_rule: Option<RecordId>,
}

/// A rule as its row says.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub id: RecordId,
    pub name: Arc<str>,
    pub slug: Arc<str>,
    pub revision: i64,
    pub paused: bool,
    /// Condition, threshold, consequence.
    pub fields: [Arc<str>; 3],
    /// The shared field behind each of the three (K33, K44).
    pub links: Links,
}

impl Rule {
    /// The rule's label (K16): its name, else its slug, else its id.
    pub fn label(&self) -> Arc<str> {
        if !self.name.is_empty() {
            self.name.clone()
        } else if !self.slug.is_empty() {
            self.slug.clone()
        } else {
            format!("#{}", self.id).into()
        }
    }

    /// Whether the filter keeps it (K25): "{name} {slug}" or a field contains the text, ignoring
    /// case and surrounding spaces.
    pub fn matches(&self, filter: &str) -> bool {
        let f = filter.trim().to_lowercase();
        f.is_empty()
            || format!("{} {}", self.name, self.slug)
                .to_lowercase()
                .contains(&f)
            || self.fields.iter().any(|x| x.to_lowercase().contains(&f))
    }

    fn text(&self, col: usize) -> Arc<str> {
        match col {
            0 => self.name.clone(),
            1 => self.slug.clone(),
            c => self.fields[c - 2].clone(),
        }
    }
}

/// A draft: the five texts of a rule being created or edited, and the revision its edit started from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub texts: [Arc<str>; 5],
    pub revision: Option<i64>,
    /// Sent and not yet answered.
    pub sent: bool,
    /// The shared field each of the three fields was linked to from the suggestions (K44).
    pub links: [Option<LinkOf>; 3],
}

/// A link to a shared field and the text it stands for: the field is saved as a reference while
/// it still shows that text, and as a copy once it was changed (K44).
#[derive(Clone, Debug, PartialEq)]
pub struct LinkOf {
    pub link: Link,
    pub source: Arc<str>,
}

/// How the three fields of a draft are saved (K33, K44): a reference to the shared field a field
/// was linked to while it shows that field's text, a reference to the rule's own field while it
/// is unchanged, text otherwise.
pub fn links_to_save(
    texts: &[Arc<str>; 5],
    linked: &[Option<LinkOf>; 3],
    rule: Option<&Rule>,
) -> Links {
    std::array::from_fn(|i| {
        let text = &texts[i + 2];
        match &linked[i] {
            Some(l) if l.source == *text => Some(l.link.clone()),
            _ => rule
                .filter(|r| r.fields[i] == *text)
                .and_then(|r| r.links[i].clone()),
        }
    })
}

/// Whether a slug is valid (K51): empty, or dot-separated parts of lowercase letters, digits and
/// hyphens, each starting with a letter or digit.
pub fn valid_slug(s: &str) -> bool {
    s.is_empty()
        || s.split('.').all(|p| {
            p.chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// What the threshold accepts (K57); the refusal otherwise.
pub fn check_threshold(t: &str) -> Result<(), String> {
    let t = t.trim();
    if t == "always" || t == "!=0" {
        return Ok(());
    }
    let rest = [">=", "<=", "==", ">", "<"]
        .iter()
        .find_map(|op| t.strip_prefix(op));
    match rest {
        None => Err(format!("cannot read that condition: `{t}` is not a gate")),
        Some(n) if n.trim().parse::<f64>().is_ok_and(f64::is_finite) => Ok(()),
        Some(_) => Err(format!("cannot read that condition: `{t}` has no number")),
    }
}

/// The checks before saving (K51, K57): the slug, the limits, a condition, a threshold.
pub fn check(d: &Draft) -> Result<(), String> {
    let [name, slug, condition, threshold, consequence] = &d.texts;
    if name.trim().len() > MAX_NAME_BYTES
        || slug.trim().len() > MAX_NAME_BYTES
        || !valid_slug(slug.trim())
    {
        return Err(SLUG_REFUSAL.into());
    }
    if [condition, threshold, consequence]
        .iter()
        .any(|f| f.trim().is_empty() || f.len() > MAX_FIELD_BYTES)
    {
        return Err("Fields must contain 1–16384 bytes".into());
    }
    check_threshold(threshold)
}

/// A question above the rules (K60–K63).
#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    Pause(Vec<RecordId>),
    Resume(RecordId),
    Delete(Vec<RecordId>),
}

/// The application supplies the normal behavior composer. The Castle owns
/// its editable text, caret and shared-field links throughout.
pub struct BehaviorEditor(pub fn(&mut World,NodeIdx,BehaviorDraft));
pub struct BehaviorDraft {
    pub command: Signal<Option<Arc<str>>>,
    pub insert: Rc<dyn Fn(&mut World,usize,&str)>,
}

struct Kept {
    behaviors:Signal<bool>,
    command:Signal<Option<Arc<str>>>,
    fields:RefCell<Vec<(NodeIdx,suggest::Target)>>,
    /// The castle's item: what its questions and runs belong to.
    item: std::cell::Cell<ItemId>,
    sub: SubId,
    /// The execution line's live row (K8).
    exec_sub: SubId,
    clock: Rc<Clock>,
    filter: Signal<Arc<str>>,
    selected: Signal<Rc<Vec<RecordId>>>,
    /// A new rule is being created (K27); its five texts, as typed.
    creating: Signal<bool>,
    new_texts: RefCell<[Arc<str>; 5]>,
    new_links: RefCell<[Option<LinkOf>; 3]>,
    /// Counts the changes of the new rule's texts, for what follows them (the Simulation).
    new_rev: Signal<u32>,
    /// Open edits, by rule (K32).
    drafts: Signal<Rc<Vec<(RecordId, Draft)>>>,
    /// The cell that shows its editor: (rule, column).
    editing: Signal<Option<(RecordId, usize)>>,
    question: Signal<Option<Question>>,
    status: Signal<Arc<str>>,
    /// Rules deleted or paused here and not yet confirmed (shown at once).
    hidden: Signal<Rc<Vec<RecordId>>>,
    filter_text: RefCell<Arc<str>>,
    /// The Simulation panel's state.
    sim: sim::Kept,
    /// The readings' hint, when one is waited for or shown.
    hint: hint::Kept,
    /// The suggestions of the editor that has the keyboard.
    suggest: suggest::Kept,
    history: history::Kept,
    schedules: schedules::Kept,
    commands: commands::Kept,
    ailuros: ailuros::Kept,
    firmware: firmware::Kept,
    /// The rule to open for editing once it arrives (K132).
    focus_rule: std::cell::Cell<Option<RecordId>>,
    /// The rule last paused here, once the Cell confirmed it: a lesson's "pause a rule" step opens
    /// its history ([`Store::open_paused_history`]).
    last_paused: std::cell::Cell<Option<RecordId>>,
    /// What each line of the table needs, by column, and the columns' widths: the widest need.
    lines: RefCell<Vec<(LineKey, [f32; 5])>>,
    widths: Signal<[f32; 5]>,
    /// The rule whose line the pointer is over; the rules' lines, by node.
    hover: Signal<Option<RecordId>>,
    line_nodes: RefCell<Vec<(NodeIdx, RecordId)>>,
}

/// A line of the table.
#[derive(Clone, Copy, Debug, PartialEq)]
enum LineKey {
    Head,
    New,
    Rule(RecordId),
}

/// The castles' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("karma::Store")
            .field("items", &self.kept.items())
            .finish()
    }
}

impl Store {
    fn kept(&self, w: &mut World, item: ItemId, def: &KarmaDef, clock: &Rc<Clock>) -> Rc<Kept> {
        self.kept.get_or_make(w, item, |w| Kept {
            item: std::cell::Cell::new(item),
            sub: def.sub,
            exec_sub: w.own_sub(),
            clock: clock.clone(),
            filter: w.signal(def.filter.clone()),
            selected: w.signal(Rc::new(Vec::new())),
            creating: w.signal(def.drafts.new.is_some()),
            new_texts: RefCell::new(def.drafts.new.clone().unwrap_or_default()),
            new_links: RefCell::new(Default::default()),
            new_rev: w.signal(0),
            drafts: w.signal(Rc::new(
                def.drafts
                    .edits
                    .iter()
                    .take(MAX_SAVED_EDITS)
                    .map(|e| {
                        (
                            e.rule,
                            Draft {
                                texts: e.texts.clone(),
                                revision: e.revision,
                                sent: false,
                                links: Default::default(),
                            },
                        )
                    })
                    .collect(),
            )),
            editing: w.signal(None),
            question: w.signal(None),
            status: w.signal(Arc::<str>::from("")),
            hidden: w.signal(Rc::new(Vec::new())),
            filter_text: RefCell::new(def.filter.clone()),
            sim: sim::Kept::new(w, &def.sim),
            hint: hint::Kept::new(w),
            suggest: suggest::Kept::new(w),
            history: history::Kept::new(w),
            schedules: schedules::Kept::new(w, def.schedule.as_deref()),
            commands: commands::Kept::new(w),
            behaviors:w.signal(false),
            command:w.signal(None),
            fields:RefCell::new(Vec::new()),
            ailuros: ailuros::Kept::new(w),
            firmware: firmware::Kept::new(w),
            focus_rule: std::cell::Cell::new(def.focus_rule),
            last_paused: std::cell::Cell::new(None),
            lines: RefCell::new(Vec::new()),
            widths: w.signal([0.0; 5]),
            hover: w.signal(None),
            line_nodes: RefCell::new(Vec::new()),
        })
    }

    /// The settings to save (K26, K135): the filter, the Simulation form, the new rule, every
    /// open edit and the open schedule editor.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<KarmaDef> {
        let k = self.kept.get(w, item)?;
        let new = w
            .peek(k.creating)
            .unwrap_or(false)
            .then(|| k.new_texts.borrow().clone());
        let edits = w
            .peek(k.drafts)
            .map(|d| {
                d.iter()
                    .take(MAX_SAVED_EDITS)
                    .map(|(rule, d)| SavedEdit {
                        rule: *rule,
                        revision: d.revision,
                        texts: d.texts.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(KarmaDef {
            sub: k.sub,
            filter: w.peek(k.filter)?,
            sim: k.sim.form(w),
            drafts: SavedDrafts { new, edits },
            schedule: k.schedules.saved(w),
            focus_rule: None,
        })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
    }

    /// Opens, below the rules of castle `item`, the history of the rule last paused there (the old
    /// lesson's "pause a rule" step paused the sample rule, then opened its history); false when
    /// none was paused there.
    pub fn open_paused_history(&self, w: &mut World, item: ItemId) -> bool {
        let Some(k) = self.kept.get(w, item) else {
            return false;
        };
        let Some(rule) = k.last_paused.get() else {
            return false;
        };
        history::show(w, &k, rule);
        true
    }
}

#[derive(Clone, Copy)]
struct Fields {
    name: Option<FieldId>,
    slug: Option<FieldId>,
    revision: Option<FieldId>,
    state: Option<FieldId>,
    fields: [Option<FieldId>; 3],
    links: Option<FieldId>,
}

/// A rule's shared fields from its row's `karma_links` (`[[uid, revision], …]`, by field).
fn links_of(text: &str) -> Links {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or(serde_json::Value::Null);
    std::array::from_fn(|i| {
        let l = v.get(i)?;
        Some(Link {
            uid: l.get(0)?.as_str()?.into(),
            revision: l.get(1)?.as_i64()?,
        })
    })
}

fn rules(w: &mut World, sub: SubId, f: Fields, hidden: &[RecordId]) -> Vec<Rule> {
    let keys = w.sub_keys(sub);
    let recs = w
        .store
        .subs
        .get(&sub)
        .map(|s| s.records.clone())
        .unwrap_or_default();
    let text = |w: &mut World, r: RecordId, f: Option<FieldId>| match f.map(|f| w.cell(r, f)) {
        Some(Value::None) | None => Arc::from(""),
        Some(v) => v.display(),
    };
    keys.into_iter()
        .filter_map(|key| {
            let r = recs.get(&key).copied().unwrap_or(key);
            if hidden.contains(&r) {
                return None;
            }
            let revision = match f.revision.map(|f| w.cell(r, f)) {
                Some(Value::Int(i)) => i,
                _ => 0,
            };
            Some(Rule {
                id: r,
                name: text(w, r, f.name),
                slug: text(w, r, f.slug),
                revision,
                paused: &*text(w, r, f.state) == "paused",
                fields: [
                    text(w, r, f.fields[0]),
                    text(w, r, f.fields[1]),
                    text(w, r, f.fields[2]),
                ],
                links: links_of(&text(w, r, f.links)),
            })
        })
        .collect()
}

fn say(w: &mut World, k: &Kept, msg: impl Into<Arc<str>>) {
    w.set(k.status, msg.into());
}

/// A refusal's plain reason (K142 changed): without the backend's "conflict: ", "forbidden: " or
/// "store: " in front.
pub fn plain(reason: &str) -> &str {
    form::plain(reason)
}

/// The execution line's text (K8) from its row's data; before the first answer: "Checking Karma
/// execution…".
pub fn execution_line(data: Option<&serde_json::Value>) -> String {
    let Some(d) = data else {
        return "Checking Karma execution…".into();
    };
    if d.get("error").is_some() {
        return match d.get("error").and_then(|e| e.as_str()) {
            Some(m) => format!("Could not check Karma execution: {}", plain(m)),
            None => "Could not check Karma execution.".into(),
        };
    }
    if let Some(m) = d.get("failure").and_then(|f| f.as_str()) {
        return format!(
            "Karma {}: {m}",
            if form::jbool(d, "retrying") {
                "is retrying"
            } else {
                "stopped"
            }
        );
    }
    if form::jbool(d, "executing") {
        return "Karma is running on this Cell.".into();
    }
    format!(
        "Karma is not running: {}. Check My devices and Karma authority.",
        d.get("reason")
            .and_then(|r| r.as_str())
            .unwrap_or("Execution is unavailable")
    )
}

/// Records which shared field a draft's field was linked to (K44); `None`: an element was put in,
/// so the field is a copy.
fn set_link(w: &mut World, k: &Kept, target: suggest::Target, link: Option<LinkOf>) {
    match target {
        suggest::Target::New(i) => k.new_links.borrow_mut()[i] = link,
        suggest::Target::Edit(rule, i) => {
            let mut v = (*w.peek(k.drafts).unwrap_or_default()).clone();
            if let Some((_, d)) = v.iter_mut().find(|(r, _)| *r == rule) {
                d.links[i] = link;
                w.set(k.drafts, Rc::new(v));
            }
        }
    }
}

/// The unsaved rules (K88): the new rule, then every open edit, each as it would be saved.
fn proposals(w: &mut World, k: &Kept) -> Vec<Proposal> {
    let make = |rule: Option<RecordId>, revision: Option<i64>, t: &[Arc<str>; 5]| Proposal {
        rule,
        revision,
        name: t[0].trim().into(),
        slug: t[1].trim().into(),
        condition: t[2].clone(),
        threshold: t[3].trim().into(),
        consequence: t[4].clone(),
    };
    let mut out = Vec::new();
    if w.get(k.creating) {
        let _ = w.get(k.new_rev);
        out.push(make(None, None, &k.new_texts.borrow()));
    }
    for (rule, d) in w.get(k.drafts).iter() {
        out.push(make(Some(*rule), d.revision, &d.texts));
    }
    out
}

/// The builder of a Karma Castle item.
pub fn karma(store: Rc<Store>, clock: Rc<Clock>, def: KarmaDef) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let k = store.kept(w, item, &def, &clock);
        let sub = k.sub;
        let f = Fields {
            name: w.schema.id("name"),
            slug: w.schema.id("slug"),
            revision: w.schema.id("revision"),
            state: w.schema.id("rule_state"),
            fields: [
                w.schema.id("karma_condition"),
                w.schema.id("karma_threshold"),
                w.schema.id("karma_consequence"),
            ],
            links: w.schema.id("karma_links"),
        };
        let fields: Vec<FieldId> = [
            f.name,
            f.slug,
            f.revision,
            f.state,
            f.fields[0],
            f.fields[1],
            f.fields[2],
            f.links,
        ]
        .into_iter()
        .flatten()
        .collect();
        w.open_query(
            item,
            sub,
            LifeQuery::KarmaRules.to_query(),
            SubDemand {
                live: true,
                window: 0..u32::MAX,
                fields: fields.into(),
                keys_only: false,
            },
        );
        form::open_rows(w, item, k.exec_sub, EXECUTION, "");
        let k1 = k.clone();
        let all = w.memo(move |w| {
            let hidden = w.get(k1.hidden);
            Rc::new(rules(w, sub, f, &hidden))
        });
        let k2 = k.clone();
        let shown = w.memo(move |w| {
            let filter = w.get(k2.filter);
            Rc::new(
                w.read(all)
                    .iter()
                    .filter(|r| r.matches(&filter))
                    .cloned()
                    .collect::<Vec<_>>(),
            )
        });
        let k3 = k.clone();
        w.effect(move |w| {
            let ids: Vec<RecordId> = w.read(all).iter().map(|r| r.id).collect();
            let sel = w.untrack(|w| w.peek(k3.selected)).unwrap_or_default();
            if sel.iter().any(|s| !ids.contains(s)) {
                let kept: Vec<RecordId> = sel.iter().copied().filter(|s| ids.contains(s)).collect();
                w.untrack(|w| w.set(k3.selected, Rc::new(kept)));
            }
        });
        let sim = sim::Ctx::new(w, item, k.clone(), all);
        let earlier = sim::follow(w, &sim);
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .clip(),
            Visual {
                fill: look::PANEL,
                ..Visual::NONE
            },
        );
        look::block_input(w, frame);
        let col = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .gap(8.0),
            Visual::NONE,
        );
        header(w, col, &k, shown, all);
        let k8 = k.clone();
        let exec = w.bound_label(
            col,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(look::SMALL, INK),
            move |w| {
                let row = form::rows(w, k8.exec_sub).into_iter().next();
                execution_line(row.as_ref().map(|r| &*r.data)).into()
            },
        );
        w.semantics(
            exec,
            Semantics {
                role: Role::Label,
                name: Some("Karma execution".into()),
                live: Some(Live::Polite),
                ..Default::default()
            },
        );
        let k9 = k.clone();
        w.effect(move |w| {
            let Some(want) = k9.focus_rule.get() else {
                return;
            };
            let Some(r) = w.read(all).iter().find(|r| r.id == want).cloned() else {
                return;
            };
            k9.focus_rule.set(None);
            let k = k9.clone();
            w.untrack(|w| open_edit(w, &k, &r, 2));
        });
        let scroll = w.node(
            col,
            NodeKind::Scroll,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .scroll_y(),
            Visual::NONE,
        );
        let sheet = w.node(
            scroll,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).clip(),
            Visual::NONE,
        );
        headings(w, sheet, &k, shown);
        let k6 = k.clone();
        form::part(w, sheet, 0.0, move |w| w.get(k6.creating).then_some(()), {
            let k = k.clone();
            move |w, slot, ()| creating_row(w, slot, &k)
        });
        let k4 = k.clone();
        form::part(w, sheet, 0.0, move |w| w.get(k4.question), {
            let k = k.clone();
            move |w, slot, q| question_row(w, slot, &k, all, q)
        });
        table(w, sheet, &k, shown, all);
        let cx = Rc::new(Panels {
            item,
            k: k.clone(),
            all,
        });
        let c = cx.clone();
        form::part(
            w,
            scroll,
            0.0,
            {
                let k = k.clone();
                move |w| w.get(k.schedules.open).then_some(())
            },
            move |w, slot, ()| schedules::panel(w, slot, &c),
        );
        let k7 = k.clone();
        form::part(
            w,
            scroll,
            0.0,
            move |w| w.get(k7.sim.open).then_some(()),
            move |w, slot, ()| sim::panel(w, slot, &sim, earlier),
        );
        let c = cx.clone();
        form::part(
            w,
            scroll,
            0.0,
            {
                let k = k.clone();
                move |w| w.get(k.history.rule)
            },
            move |w, slot, rule| history::panel(w, slot, &c, rule),
        );
        let c = cx.clone();
        form::part(
            w,
            scroll,
            0.0,
            {
                let k = k.clone();
                move |w| w.get(k.commands.open).then_some(())
            },
            move |w, slot, ()| commands::panel(w, slot, &c),
        );
        if let Some(composer)=w.ext::<BehaviorEditor>() {
            let open=k.behaviors;
            let editor=k.clone();
            form::part(w,scroll,0.,move|w|w.get(open).then_some(()), move|w,slot,()|{
                let current=editor.clone();
                (composer.0)(w,slot,BehaviorDraft{
                    command:editor.command,
                    insert:Rc::new(move|w,kind,text|insert_behavior(w,&current,kind,text)),
                });
            });
        }
        let c = cx.clone();
        form::part(
            w,
            scroll,
            0.0,
            {
                let k = k.clone();
                move |w| w.get(k.ailuros.open).then_some(())
            },
            move |w, slot, ()| {
                ailuros::panel(w, slot, &c);
                firmware::panel(w, slot, &c);
            },
        );
        let k5 = k.clone();
        let message = w.memo(move |w| {
            let msg = w.get(k5.status);
            match w.store.subs.get(&sub).and_then(|s| s.closed.clone()) {
                Some(reason) => Arc::<str>::from(format!("Could not read rules: {reason}")),
                None => msg,
            }
        });
        form::part(
            w,
            frame,
            0.0,
            move |w| Some(w.read(message)).filter(|m| !m.is_empty()),
            |w, slot, msg| {
                let line = w.node(
                    slot,
                    NodeKind::Box,
                    LayoutStyle {
                        padding: [0.0, 8.0, 0.0, 0.0],
                        ..LayoutStyle::column().w(Sizing::Fill(1.0))
                    },
                    Visual::NONE,
                );
                let st = w.label(
                    line,
                    LayoutStyle::default().w(Sizing::Fill(1.0)),
                    look::text(look::STATUS, INK),
                    &msg,
                );
                w.semantics(
                    st,
                    Semantics {
                        role: Role::Label,
                        name: Some("status".into()),
                        live: Some(Live::Polite),
                        ..Default::default()
                    },
                );
            },
        );
    })
}

/// What the panels below the rules share with the castle.
struct Panels {
    item: ItemId,
    k: Rc<Kept>,
    /// The saved rules.
    all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
}

/// A button of the castle (the old castle's: its title in the large body size, no frame).
pub(crate) fn button(
    w: &mut World,
    parent: NodeIdx,
    title: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.label(parent, LayoutStyle::default(), look::text(look::LEAD, INK), title);
    look::make_button(w, b, Some(title.into()), f);
    b
}

/// An icon button of the castle (the old castle's: `size` px square, no frame, the icon in Ink),
/// named `name`, which is also its tooltip.
fn icon(
    w: &mut World,
    parent: NodeIdx,
    which: Icon,
    size: f32,
    name: &str,
    f: impl Fn(&mut World) + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(size, size)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    icon::glyph(w, b, which, size, INK);
    look::make_button(w, b, Some(name.into()), f);
    look::tip(w, b, name, false);
    b
}

/// A selection box (the old castle's: the square, check or minus icon, 16 px), its icon kept
/// current by `which`.
fn checkbox(
    w: &mut World,
    parent: NodeIdx,
    mut which: impl FnMut(&mut World) -> Icon + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row().fixed(CHECK, CHECK),
        Visual::NONE,
    );
    w.effect(move |w| {
        let i = which(w);
        w.untrack(|w| icon::glyph(w, b, i, CHECK, INK));
    });
    b
}

/// A header button that opens and closes a panel (K2): it says whether its panel is open.
pub(crate) fn panel_button(w: &mut World, row: NodeIdx, name: &'static str, open: Signal<bool>) {
    let b = button(w, row, name, move |w| {
        let now = w.peek(open).unwrap_or(false);
        w.set(open, !now);
    });
    w.effect(move |w| {
        let on = w.get(open);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(name.into()),
                expanded: Some(on),
                ..Default::default()
            },
        );
    });
}

/// The header (K2): the title, the creation and selection controls, the panels' buttons at the
/// right, then the filter.
fn header(
    w: &mut World,
    col: NodeIdx,
    k: &Rc<Kept>,
    shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
    shown_all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
) {
    let row = look::row(w, col, 8.0);
    let title = w.label(row, LayoutStyle::default(), look::text(22.0, INK), "Karma");
    w.semantics(
        title,
        Semantics {
            role: Role::Label,
            name: Some("Karma".into()),
            ..Default::default()
        },
    );
    let controls = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    let k1 = k.clone();
    w.effect(move |w| {
        let creating = w.get(k1.creating);
        let editing = !w.get(k1.drafts).is_empty();
        let sel = w.get(k1.selected);
        let visible: Vec<Rule> = w
            .read(shown)
            .iter()
            .filter(|r| sel.contains(&r.id))
            .cloned()
            .collect();
        let k = k1.clone();
        w.untrack(|w| {
            if !visible.is_empty() && !creating && !editing {
                let ids: Vec<RecordId> = visible.iter().map(|r| r.id).collect();
                let can_pause = visible.iter().any(|r| !r.paused);
                let (k3, v3) = (k.clone(), ids.clone());
                let pause = button(w, controls, "Pause selected", move |w| {
                    if can_pause {
                        w.set(k3.question, Some(Question::Pause(v3.clone())));
                    }
                });
                if !can_pause {
                    w.semantics(
                        pause,
                        Semantics {
                            role: Role::Button,
                            name: Some("Pause selected".into()),
                            disabled: true,
                            ..Default::default()
                        },
                    );
                }
                let (k4, v4) = (k.clone(), ids);
                button(w, controls, "Delete selected", move |w| {
                    w.set(k4.question, Some(Question::Delete(v4.clone())))
                });
            }
            if creating || editing {
                let k2 = k.clone();
                if creating {
                    button(w, controls, "Create", move |w| create(w, &k2));
                } else {
                    button(w, controls, look::tr(look::Tr::Save), move |w| {
                        save_all(w, &k2, shown_all)
                    });
                }
                let k3 = k.clone();
                button(w, controls, look::tr(look::Tr::Cancel), move |w| {
                    cancel(w, &k3)
                });
            } else {
                let k2 = k.clone();
                icon(w, controls, Icon::Plus, 22.0, "Create a rule", move |w| {
                    *k2.new_texts.borrow_mut() = Default::default();
                    *k2.new_links.borrow_mut() = Default::default();
                    w.set(k2.creating, true);
                    w.set(k2.question, None);
                });
            }
        });
    });
    w.node(
        row,
        NodeKind::Box,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let panels = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    panel_button(w, panels, "Scheduled changes", k.schedules.open);
    panel_button(w, panels, "Commands", k.commands.open);
    if w.ext::<BehaviorEditor>().is_some() { panel_button(w,panels,"Behaviors",k.behaviors); }
    panel_button(w, panels, "Ailuros", k.ailuros.open);
    sim::button(w, panels, k);
    let search = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(8.0)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    icon::glyph(w, search, Icon::Search, 17.0, INK);
    let initial = k.filter_text.borrow().clone();
    let filter_layout = LayoutStyle::default().w(Sizing::Fixed(200.0));
    let filter = w.field(
        search,
        filter_layout,
        look::field_visual(),
        look::text(EDITOR, INK),
        FieldBinding::Local,
        false,
    );
    form::editor_height(w, filter, filter_layout, 30.0, false);
    w.semantics(
        filter,
        Semantics {
            role: Role::TextInput,
            name: Some("Filter rules".into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&filter) {
        fs.field.max_chars = MAX_FILTER_CHARS;
    }
    if !initial.is_empty() {
        w.set_field_text(filter, &initial);
    }
    let k2 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(filter).map(|(t, _)| t).unwrap_or_default();
        w.untrack(|w| w.set(k2.filter, t.clone()));
        *k2.filter_text.borrow_mut() = t;
    });
}

/// A line of the table (K15 changed back: the old table's): the selection cell, the five columns,
/// each as wide as its widest cell in every line, a grid line after each cell and under the line,
/// and a free margin at both ends where a rule's actions show. Returns the line, the five cells'
/// contents (what is measured and widened), the selection cell's content and the two margins.
#[derive(Clone, Copy)]
struct Line {
    line: NodeIdx,
    cells: [NodeIdx; 5],
    /// The node inside each cell that is widened to its column.
    inner: [NodeIdx; 5],
    selection: NodeIdx,
    left: NodeIdx,
    right: NodeIdx,
}

fn line(w: &mut World, parent: NodeIdx, owner: bool) -> Line {
    let l = LayoutStyle::column();
    let line = if owner {
        w.owner_node(parent, NodeKind::Box, l, Visual::NONE)
    } else {
        w.node(parent, NodeKind::Box, l, Visual::NONE)
    };
    let row = w.node(
        line,
        NodeKind::Box,
        LayoutStyle::row().align(Align::Start, Align::Stretch),
        Visual::NONE,
    );
    let margin = LayoutStyle {
        padding: [2.0, 8.0, 0.0, 0.0],
        ..LayoutStyle::column().w(Sizing::Fixed(MARGIN))
    };
    let left = w.node(row, NodeKind::Box, margin, Visual::NONE);
    let cell = |w: &mut World, width: Sizing| {
        let c = w.node(
            row,
            NodeKind::Box,
            LayoutStyle::row().align(Align::Start, Align::Stretch),
            Visual::NONE,
        );
        let content = w.node(
            c,
            NodeKind::Box,
            LayoutStyle::column().w(width).pad(6.0),
            Visual::NONE,
        );
        w.node(
            c,
            NodeKind::Box,
            LayoutStyle::default().w(Sizing::Fixed(1.0)),
            Visual {
                fill: GRID,
                ..Visual::NONE
            },
        );
        (c, content)
    };
    let (_, selection) = cell(w, Sizing::Fixed(SELECTION));
    let mut cells = [0; 5];
    let mut inner = [0; 5];
    for c in 0..5 {
        let (n, content) = cell(w, Sizing::Fit);
        cells[c] = n;
        inner[c] = w.node(content, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
    }
    let right = w.node(
        row,
        NodeKind::Box,
        LayoutStyle {
            padding: [0.0, 8.0, 2.0, 0.0],
            ..LayoutStyle::column()
                .w(Sizing::Fixed(MARGIN))
                .align(Align::End, Align::Start)
        },
        Visual::NONE,
    );
    w.node(
        line,
        NodeKind::Box,
        LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(1.0)),
        Visual {
            fill: GRID,
            ..Visual::NONE
        },
    );
    Line {
        line,
        cells,
        inner,
        selection,
        left,
        right,
    }
}

/// The natural width of each of a line's five columns: what its cell's content needs.
fn measure(w: &mut World, inner: &[NodeIdx; 5]) -> [f32; 5] {
    std::array::from_fn(|c| {
        let kids: Vec<NodeIdx> = w.rows.children(inner[c]).collect();
        kids.into_iter()
            .map(|n| lince_content::layout::nat_w(w, n))
            .fold(0.0, f32::max)
    })
}

/// Tells the table what line `key` needs; the columns widen or narrow to the widest line.
fn report(w: &mut World, k: &Kept, key: LineKey, need: Option<[f32; 5]>) {
    let widths = {
        let mut lines = k.lines.borrow_mut();
        lines.retain(|(x, _)| *x != key);
        if let Some(need) = need {
            lines.push((key, need));
        }
        lines.iter().fold([0.0f32; 5], |mut acc, (_, n)| {
            for c in 0..5 {
                acc[c] = acc[c].max(n[c]);
            }
            acc
        })
    };
    if w.untrack(|w| w.peek(k.widths)) != Some(widths) {
        w.untrack(|w| w.set(k.widths, widths));
    }
}

/// Keeps a line's columns as wide as the table's, and tells the table what it needs once it is
/// built and whenever `track` says its texts changed; it stops telling when the line goes.
fn fit(w: &mut World, k: &Rc<Kept>, key: LineKey, inner: [NodeIdx; 5]) {
    let k1 = k.clone();
    w.effect(move |w| {
        let widths = w.get(k1.widths);
        for c in 0..5 {
            w.set_layout(
                inner[c],
                LayoutStyle {
                    min: [widths[c], 0.0],
                    ..LayoutStyle::column()
                },
            );
        }
    });
    let k2 = k.clone();
    w.on_cleanup(move |w| report(w, &k2, key, None));
}

fn headings(
    w: &mut World,
    parent: NodeIdx,
    k: &Rc<Kept>,
    shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
) {
    let l = line(w, parent, false);
    let k1 = k.clone();
    let all = checkbox(w, l.selection, move |w| {
        let sel = w.get(k1.selected);
        let ids: Vec<RecordId> = w.read(shown).iter().map(|r| r.id).collect();
        let n = ids.iter().filter(|i| sel.contains(i)).count();
        if n == 0 {
            Icon::Square
        } else if n == ids.len() {
            Icon::Check
        } else {
            Icon::Minus
        }
    });
    let k2 = k.clone();
    look::make_button(w, all, Some("Select all rules".into()), move |w| {
        let ids: Vec<RecordId> = w.untrack(|w| w.read(shown)).iter().map(|r| r.id).collect();
        let sel = w.peek(k2.selected).unwrap_or_default();
        let every = !ids.is_empty() && ids.iter().all(|i| sel.contains(i));
        w.set(k2.selected, Rc::new(if every { Vec::new() } else { ids }));
    });
    look::tip(w, all, "Select all rules", false);
    for (c, name) in COLUMNS.into_iter().enumerate() {
        let cell = w.node(
            l.inner[c],
            NodeKind::Box,
            LayoutStyle::row()
                .gap(8.0)
                .align(Align::Start, Align::Centre),
            Visual::NONE,
        );
        let label = w.label(
            cell,
            LayoutStyle::default(),
            look::text(look::BODY, INK),
            name,
        );
        w.semantics(
            label,
            Semantics {
                role: Role::Label,
                name: Some(name.into()),
                ..Default::default()
            },
        );
        if c >= 2 {
            let mark = w.node(
                cell,
                NodeKind::Box,
                LayoutStyle::row().fixed(INFO, INFO),
                Visual::NONE,
            );
            icon::glyph(w, mark, Icon::Info, INFO, INK);
            look::make_button(w, mark, Some(format!("About {name}").into()), |_w| {});
            look::tip(w, mark, ABOUT[c - 2], false);
        }
    }
    let need = measure(w, &l.inner);
    report(w, k, LineKey::Head, Some(need));
    fit(w, k, LineKey::Head, l.inner);
}

fn insert_behavior(w:&mut World,k:&Kept,kind:usize,element:&str) {
    let target=match (w.peek(k.creating),w.peek(k.editing).flatten()) {
        (Some(true),_)=>suggest::Target::New(kind),
        (_,Some((id,column))) if column==kind+2=>suggest::Target::Edit(id,kind),
        _=>return say(w,k,"Open the matching Condition or Consequence for editing first."),
    };
    let Some((field,_))=k.fields.borrow().iter().rev().copied().find(|(f,t)|*t==target && w.rows.is_live(*f))
        else { return say(w,k,"Open the rule field and choose its insertion point."); };
    let text=w.field_text(field).unwrap_or_default();
    let (a,b)=w.fields.get(&field).map(|f|f.field.selection_bytes()).unwrap_or((text.len(),text.len()));
    let (next,_)=suggest::insert_at(text,a.min(b)..a.max(b),element,kind);
    if next.len()>MAX_FIELD_BYTES { return say(w,k,"The resulting rule field is too long."); }
    set_link(w,k,target,None);
    w.set_field_text(field,&next);
    w.set_focus(Some(field));
}

/// The new rule's line (K27–K28): an editor in each column, the name and the slug captioned.
fn creating_row(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    let holder = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let l = line(w, holder, false);
    let names = ["Name", "Slug", "Condition", "Threshold", "Consequence"];
    let texts = k.new_texts.borrow().clone();
    for (i, name) in names.iter().enumerate() {
        let max = if i < 2 {
            MAX_NAME_BYTES
        } else {
            MAX_FIELD_BYTES
        };
        if i < 2 {
            w.label(
                l.inner[i],
                LayoutStyle::default(),
                look::text(look::STATUS, INK),
                &format!("{name} (optional)"),
            );
        }
        let f = editor(w, l.inner[i], i, name, &texts[i], max);
        if i >= 2 {
            suggest::attach(w, k, f, i - 2, suggest::Target::New(i - 2));
        }
        let (k2, inner) = (k.clone(), l.inner);
        w.effect(move |w| {
            let t: Arc<str> = w.field_value(f).map(|(t, _)| t).unwrap_or_default();
            if k2.new_texts.borrow()[i] != t {
                k2.new_texts.borrow_mut()[i] = t;
                let rev = w.untrack(|w| w.peek(k2.new_rev)).unwrap_or(0);
                w.untrack(|w| w.set(k2.new_rev, rev.wrapping_add(1)));
                let need = measure(w, &inner);
                report(w, &k2, LineKey::New, Some(need));
            }
        });
    }
    let need = measure(w, &l.inner);
    report(w, k, LineKey::New, Some(need));
    fit(w, k, LineKey::New, l.inner);
}

/// An editor in a table cell (the old castle's: no frame, the cell's own text size), named `name`.
fn editor(
    w: &mut World,
    parent: NodeIdx,
    col: usize,
    name: &str,
    text: &str,
    max: usize,
) -> NodeIdx {
    let size = if col < 2 { 16.0 } else { look::BODY };
    let f = w.field(
        parent,
        LayoutStyle {
            min: [0.0, 20.0],
            ..LayoutStyle::default().w(Sizing::Fill(1.0)).clip()
        },
        Visual::NONE,
        look::text(size, INK),
        FieldBinding::Local,
        false,
    );
    w.semantics(
        f,
        Semantics {
            role: Role::TextInput,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    if let Some(fs) = w.fields.get_mut(&f) {
        fs.field.max_chars = max;
    }
    if !text.is_empty() {
        w.set_field_text(f, text);
    }
    f
}

/// "Create" (K51–K56 changed: shown at once, its receipt closes the row or brings the reason).
fn create(w: &mut World, k: &Rc<Kept>) {
    if !w.peek(k.creating).unwrap_or(false) {
        return;
    }
    let d = Draft {
        texts: k.new_texts.borrow().clone(),
        revision: None,
        sent: false,
        links: k.new_links.borrow().clone(),
    };
    if let Err(e) = check(&d) {
        return say(w, k, e);
    }
    let t = |i: usize| Arc::from(d.texts[i].trim());
    let links = links_to_save(&d.texts, &d.links, None);
    let id = w.action(
        None,
        &LifeAction::SaveRule {
            revision: None,
            name: t(0),
            slug: t(1),
            condition: d.texts[2].clone(),
            threshold: t(3),
            consequence: d.texts[4].clone(),
            links,
        }
        .json(),
    );
    say(w, k, look::tr(look::Tr::Saving));
    let k = k.clone();
    w.on_receipt(id, move |w, result| {
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => {
                w.set(k.creating, false);
                say(w, &k, "");
                w.report_operation(k.item.get(), OP_SAVE_RULE);
            }
            Err(reason) => say(w, &k, plain(&reason)),
        }
    });
}

/// "Save": every open edit at once, each closing when it is saved (K52–K54 changed).
fn save_all(w: &mut World, k: &Rc<Kept>, all: lince_content::reactive::Memo<Rc<Vec<Rule>>>) {
    let drafts = w.peek(k.drafts).unwrap_or_default();
    let saved = w.untrack(|w| w.read(all));
    for (rule, d) in drafts.iter().filter(|(_, d)| !d.sent) {
        if let Err(e) = check(d) {
            return say(w, k, e);
        }
        let t = |i: usize| Arc::from(d.texts[i].trim());
        let links = links_to_save(&d.texts, &d.links, saved.iter().find(|r| r.id == *rule));
        let id = w.action(
            Some(*rule),
            &LifeAction::SaveRule {
                revision: d.revision,
                name: t(0),
                slug: t(1),
                condition: d.texts[2].clone(),
                threshold: t(3),
                consequence: d.texts[4].clone(),
                links,
            }
            .json(),
        );
        mark_sent(w, k, *rule, true);
        let (k2, rule) = (k.clone(), *rule);
        w.on_receipt(id, move |w, result| {
            if !w.rt_ref().signal_alive(k2.status.id) {
                return;
            }
            match result {
                Ok(()) => {
                    let mut v = (*w.peek(k2.drafts).unwrap_or_default()).clone();
                    v.retain(|(r, _)| *r != rule);
                    w.set(k2.drafts, Rc::new(v));
                    if w.peek(k2.editing).flatten().is_some_and(|(r, _)| r == rule) {
                        w.set(k2.editing, None);
                    }
                    w.report_operation(k2.item.get(), OP_SAVE_RULE);
                }
                Err(reason) => {
                    mark_sent(w, &k2, rule, false);
                    say(w, &k2, plain(&reason));
                }
            }
        });
    }
    say(w, k, look::tr(look::Tr::Saving));
}

fn mark_sent(w: &mut World, k: &Kept, rule: RecordId, sent: bool) {
    let mut v = (*w.peek(k.drafts).unwrap_or_default()).clone();
    if let Some((_, d)) = v.iter_mut().find(|(r, _)| *r == rule) {
        d.sent = sent;
    }
    w.set(k.drafts, Rc::new(v));
}

/// "Cancel" (K30): the new rule and every open edit go, and the status clears.
fn cancel(w: &mut World, k: &Kept) {
    *k.new_links.borrow_mut() = Default::default();
    w.set(k.creating, false);
    w.set(k.drafts, Rc::new(Vec::new()));
    w.set(k.editing, None);
    say(w, k, "");
}

/// The question under the new rule's line (K60–K63): "Delete Pay?", "Pause 3 selected rules?".
fn question_row(
    w: &mut World,
    parent: NodeIdx,
    k: &Rc<Kept>,
    all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
    q: Question,
) {
    let rules = w.untrack(|w| w.read(all));
    let label = |id: RecordId| {
        rules
            .iter()
            .find(|r| r.id == id)
            .map_or_else(|| Arc::from("rule"), Rule::label)
    };
    let (text, verb) = match &q {
        Question::Pause(ids) => {
            let ids: Vec<&RecordId> = ids
                .iter()
                .filter(|i| rules.iter().any(|r| r.id == **i && !r.paused))
                .collect();
            (
                if ids.len() == 1 {
                    format!("Pause {}?", label(*ids[0]))
                } else {
                    format!("Pause {} selected rules?", ids.len())
                },
                "Pause",
            )
        }
        Question::Resume(id) => (format!("Resume {}?", label(*id)), "Resume"),
        Question::Delete(ids) => (
            if ids.len() == 1 {
                format!("Delete {}?", label(ids[0]))
            } else {
                format!("Delete {} selected rules?", ids.len())
            },
            "Delete",
        ),
    };
    let row = look::row(w, parent, 8.0);
    look::label(w, row, look::BODY, INK, &text);
    let (k1, q1, rules1) = (k.clone(), q.clone(), rules.clone());
    button(w, row, verb, move |w| confirm(w, &k1, &q1, &rules1));
    let k2 = k.clone();
    button(w, row, look::tr(look::Tr::Cancel), move |w| {
        w.set(k2.question, None)
    });
}

/// Confirming (K64–K66 changed): every rule at once, each by its own receipt; a deleted or paused
/// rule shows so at once and comes back with the reason on a refusal.
fn confirm(w: &mut World, k: &Rc<Kept>, q: &Question, rules: &[Rule]) {
    w.set(k.question, None);
    let send = |w: &mut World, rule: &Rule, action: LifeAction, hide: bool| {
        let pausing = matches!(action, LifeAction::PauseRule { paused: true, .. });
        let id = w.action(Some(rule.id), &action.json());
        if hide {
            let mut h = (*w.peek(k.hidden).unwrap_or_default()).clone();
            h.push(rule.id);
            w.set(k.hidden, Rc::new(h));
        }
        let (k2, rid) = (k.clone(), rule.id);
        w.on_receipt(id, move |w, result| {
            if !w.rt_ref().signal_alive(k2.status.id) {
                return;
            }
            match result {
                Ok(()) if pausing => {
                    k2.last_paused.set(Some(rid));
                    w.report_operation(k2.item.get(), OP_PAUSE_RULE);
                }
                Ok(()) => {}
                Err(reason) => {
                    let mut h = (*w.peek(k2.hidden).unwrap_or_default()).clone();
                    h.retain(|r| *r != rid);
                    w.set(k2.hidden, Rc::new(h));
                    say(w, &k2, plain(&reason));
                }
            }
        });
    };
    match q {
        Question::Pause(ids) => {
            for r in rules.iter().filter(|r| ids.contains(&r.id) && !r.paused) {
                send(
                    w,
                    r,
                    LifeAction::PauseRule {
                        revision: r.revision,
                        paused: true,
                    },
                    false,
                );
            }
        }
        Question::Resume(id) => {
            if let Some(r) = rules.iter().find(|r| r.id == *id) {
                send(
                    w,
                    r,
                    LifeAction::PauseRule {
                        revision: r.revision,
                        paused: false,
                    },
                    false,
                );
            }
        }
        Question::Delete(ids) => {
            for r in rules.iter().filter(|r| ids.contains(&r.id)) {
                send(w, r, LifeAction::DeleteRule, true);
            }
            let mut v = (*w.peek(k.drafts).unwrap_or_default()).clone();
            v.retain(|(r, _)| !ids.contains(r));
            w.set(k.drafts, Rc::new(v));
        }
    }
}

/// The rules (K15–K19): a line each, kept by rule, so a change of one rule rebuilds its line only.
fn table(
    w: &mut World,
    scroll: NodeIdx,
    k: &Rc<Kept>,
    shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
    all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
) {
    let list = w.node(
        scroll,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("rules".into()),
            ..Default::default()
        },
    );
    let k0 = k.clone();
    let focused = w.memo(move |w| {
        let mut n = w.focus_tracked()?;
        let lines = k0.line_nodes.borrow();
        loop {
            if let Some((_, id)) = lines.iter().find(|(l, _)| *l == n) {
                return Some(*id);
            }
            n = *w.rows.parent.get(n as usize)?;
            if n == lince_content::rows::NIL {
                return None;
            }
        }
    });
    let k1 = k.clone();
    look::keyed(
        w,
        list,
        move |w| w.read(shown).iter().map(|r| r.id).collect(),
        move |w, parent, id| rule_line(w, parent, &k1, *id, all, focused),
    );
}

/// Makes region `n` count as rule `id`'s line for the pointer: its actions show while the
/// pointer is over any part of the line.
fn hovered(w: &mut World, k: &Kept, id: RecordId, on: bool) {
    if on {
        w.set(k.hover, Some(id));
    } else if w.peek(k.hover).flatten() == Some(id) {
        w.set(k.hover, None);
    }
}

fn track(w: &mut World, k: &Rc<Kept>, n: NodeIdx, id: RecordId) {
    let k = k.clone();
    w.on_hover(n, move |w, _, on| hovered(w, &k, id, on));
}

/// One rule's line (K16, K19, K31–K33): its selection, its five cells — each a button that opens
/// the cell's editor — and, while the pointer or the keyboard is on the line, "Pause rule" (or
/// "Resume rule") in the left margin and "Delete" in the right one. A double press on the line
/// outside its controls (its margins) opens the rule's history, or closes it (K68): the line
/// draws nothing more for it.
fn rule_line(
    w: &mut World,
    parent: NodeIdx,
    k: &Rc<Kept>,
    id: RecordId,
    all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
    focused: lince_content::reactive::Memo<Option<RecordId>>,
) -> NodeIdx {
    let l = line(w, parent, true);
    w.semantics(
        l.line,
        Semantics {
            role: Role::ListItem,
            ..Default::default()
        },
    );
    k.line_nodes.borrow_mut().push((l.line, id));
    let (k0, node) = (k.clone(), l.line);
    w.on_cleanup(move |_| k0.line_nodes.borrow_mut().retain(|(n, _)| *n != node));
    for n in [l.line, l.left, l.right] {
        track(w, k, n, id);
        let k9 = k.clone();
        w.rows.handlers.entry(n).or_default().press = Some(Rc::new(
            move |w: &mut World,
                  _: NodeIdx,
                  _: [f32; 2],
                  clicks: u8,
                  _: lince_content::vocab::Mods| {
                if clicks == 2 {
                    history::open(w, &k9, id);
                }
            },
        ));
    }
    let key = LineKey::Rule(id);
    fit(w, k, key, l.inner);
    let need = Rc::new(std::cell::Cell::new([0.0f32; 5]));
    let rule = w.memo(move |w| w.read(all).iter().find(|r| r.id == id).cloned());
    let k1 = k.clone();
    let k8 = k.clone();
    let actions = w.memo(move |w| w.get(k8.hover) == Some(id) || w.read(focused) == Some(id));
    w.effect(move |w| {
        let Some(r) = w.read(rule) else { return };
        let (k, need) = (k1.clone(), need.clone());
        w.untrack(|w| rule_cells(w, &l, &k, r, actions, &need));
    });
    node
}

fn rule_cells(
    w: &mut World,
    l: &Line,
    k: &Rc<Kept>,
    r: Rule,
    actions: lince_content::reactive::Memo<bool>,
    need: &Rc<std::cell::Cell<[f32; 5]>>,
) {
    let label = r.label();
    let id = r.id;
    let k1 = k.clone();
    let boxed = checkbox(w, l.selection, move |w| {
        if w.get(k1.selected).contains(&id) {
            Icon::Check
        } else {
            Icon::Square
        }
    });
    let k2 = k.clone();
    look::make_button(w, boxed, Some(format!("Select {label}").into()), move |w| {
        let mut sel = (*w.peek(k2.selected).unwrap_or_default()).clone();
        if let Some(p) = sel.iter().position(|s| *s == id) {
            sel.remove(p);
        } else {
            sel.push(id);
        }
        w.set(k2.selected, Rc::new(sel));
    });
    let (k3, name) = (k.clone(), Arc::<str>::from(format!("Select {label}")));
    w.effect(move |w| {
        let on = w.get(k3.selected).contains(&id);
        w.semantics(
            boxed,
            Semantics {
                role: Role::Button,
                name: Some(name.clone()),
                checked: Some(on),
                ..Default::default()
            },
        );
    });
    track(w, k, boxed, id);
    let what = ["name", "slug", "condition", "threshold", "consequence"];
    let k2 = k.clone();
    let draft = w.memo(move |w| {
        w.with(k2.drafts, |d| {
            d.iter()
                .find(|(x, _)| *x == id)
                .map(|(_, d)| d.texts.clone())
        })
    });
    for c in 0..5 {
        let (cell, inner) = (l.cells[c], l.inner[c]);
        let k3 = k.clone();
        let editing = w.memo(move |w| w.get(k3.editing) == Some((id, c)));
        let (k4, r4, need) = (k.clone(), r.clone(), need.clone());
        w.effect(move |w| {
            let on = w.read(editing);
            let (k, r, need) = (k4.clone(), r4.clone(), need.clone());
            w.untrack(|w| {
                if on {
                    cell_editor(w, inner, &k, &r, c)
                } else {
                    cell_text(w, cell, inner, &k, &r, c, draft, &need)
                }
            });
        });
        let k5 = k.clone();
        let r5 = r.clone();
        look::make_button(
            w,
            cell,
            Some(format!("Edit {} for {label}", what[c]).into()),
            move |w| {
                hint::hide(w, &k5, None, None);
                open_edit(w, &k5, &r5, c);
            },
        );
        if c < 2 {
            track(w, k, cell, id);
        }
    }
    let (k4, paused) = (k.clone(), r.paused);
    form::part(
        w,
        l.left,
        0.0,
        move |w| w.read(actions).then_some(()),
        move |w, slot, ()| {
            let (name, glyph, q) = if paused {
                ("Resume rule", Icon::Play, Question::Resume(id))
            } else {
                ("Pause rule", Icon::Stop, Question::Pause(vec![id]))
            };
            let k = k4.clone();
            let b = icon(w, slot, glyph, ACTION, name, move |w| {
                w.set(k.question, Some(q.clone()))
            });
            track(w, &k4, b, id);
        },
    );
    let k5 = k.clone();
    form::part(
        w,
        l.right,
        0.0,
        move |w| w.read(actions).then_some(()),
        move |w, slot, ()| {
            let k = k5.clone();
            let end = w.node(
                slot,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .align(Align::End, Align::Start),
                Visual::NONE,
            );
            let b = icon(
                w,
                end,
                Icon::Close,
                ACTION,
                &format!("Delete {label}"),
                move |w| w.set(k.question, Some(Question::Delete(vec![id]))),
            );
            track(w, &k5, b, id);
        },
    );
}

/// The "@name" tokens of a field outside quotes (K18), as byte ranges: "@" and the letters, digits,
/// "-", "_" and "." after it.
pub fn tokens(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let (mut quoted, mut escaped, mut from) = (false, false, 0);
    for (at, ch) in text.char_indices() {
        if quoted {
            if ch == '"' && !escaped {
                quoted = false;
            }
            escaped = ch == '\\' && !escaped;
            continue;
        }
        if ch == '"' {
            quoted = true;
            continue;
        }
        if ch != '@' || at < from {
            continue;
        }
        let end = text[at + 1..]
            .char_indices()
            .find(|(_, c)| !c.is_alphanumeric() && !matches!(c, '-' | '_' | '.'))
            .map_or(text.len(), |(o, _)| at + 1 + o);
        if end > at + 1 {
            out.push(at..end);
            from = end;
        }
    }
    out
}

/// A cell's text (K16, K18): the rule's open edit as typed, else what is saved; the name and the
/// slug ("@slug") in the large body size, the three fields in the body size with each "@name"
/// token outside quotes in the accent colour. The column follows the text.
#[expect(clippy::too_many_arguments, reason = "the parts of one cell")]
fn cell_text(
    w: &mut World,
    cell: NodeIdx,
    inner: NodeIdx,
    k: &Rc<Kept>,
    r: &Rule,
    c: usize,
    draft: lince_content::reactive::Memo<Option<[Arc<str>; 5]>>,
    need: &Rc<std::cell::Cell<[f32; 5]>>,
) {
    let rule = r.clone();
    let size = if c < 2 { 16.0 } else { look::BODY };
    let label = w.rich_label(
        inner,
        LayoutStyle::default(),
        look::text(size, INK),
        Arc::from(""),
        None,
    );
    let (k1, need, key) = (k.clone(), need.clone(), LineKey::Rule(r.id));
    w.effect(move |w| {
        let text = w
            .read(draft)
            .map(|t| t[c].clone())
            .unwrap_or_else(|| rule.text(c));
        let (text, spans) = if c == 1 {
            (
                if text.is_empty() {
                    text
                } else {
                    format!("@{text}").into()
                },
                None,
            )
        } else {
            let spans: Vec<(std::ops::Range<usize>, u32)> = if c >= 2 {
                tokens(&text).into_iter().map(|t| (t, ACCENT)).collect()
            } else {
                Vec::new()
            };
            (text, (!spans.is_empty()).then(|| spans.into()))
        };
        w.untrack(|w| {
            w.set_rich_text(label, text, spans);
            let mut n = need.get();
            n[c] = lince_content::layout::nat_w(w, label);
            need.set(n);
            report(w, &k1, key, Some(n));
        });
    });
    if c >= 2 {
        hint::attach(w, cell, label, k, r.id, c - 2);
        let k2 = k.clone();
        w.on_cleanup(move |w| hint::hide(w, &k2, Some(cell), None));
    }
}

/// A cell's editor (K31–K33): over the cell, as wide as its column, it starts from the rule's open
/// edit and writes what is typed there.
fn cell_editor(w: &mut World, inner: NodeIdx, k: &Rc<Kept>, r: &Rule, c: usize) {
    let id = r.id;
    let text = w
        .peek(k.drafts)
        .and_then(|d| {
            d.iter()
                .find(|(x, _)| *x == id)
                .map(|(_, d)| d.texts[c].clone())
        })
        .unwrap_or_else(|| r.text(c));
    let max = if c < 2 {
        MAX_NAME_BYTES
    } else {
        MAX_FIELD_BYTES
    };
    let f = editor(w, inner, c, "Edit", &text, max);
    w.set_focus(Some(f));
    if c >= 2 {
        suggest::attach(w, k, f, c - 2, suggest::Target::Edit(id, c - 2));
    }
    let k2 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(f).map(|(t, _)| t).unwrap_or_default();
        w.untrack(|w| {
            let mut v = (*w.peek(k2.drafts).unwrap_or_default()).clone();
            if let Some((_, d)) = v.iter_mut().find(|(x, _)| *x == id)
                && d.texts[c] != t
            {
                d.texts[c] = t;
                w.set(k2.drafts, Rc::new(v));
            }
        });
    });
}

/// Opens an editor over a cell (K31–K33); while a rule is being created, none opens (K29).
fn open_edit(w: &mut World, k: &Rc<Kept>, r: &Rule, c: usize) {
    if w.peek(k.creating).unwrap_or(false) {
        return;
    }
    let mut v = (*w.peek(k.drafts).unwrap_or_default()).clone();
    if !v.iter().any(|(x, _)| *x == r.id) {
        v.push((
            r.id,
            Draft {
                texts: [
                    r.name.clone(),
                    r.slug.clone(),
                    r.fields[0].clone(),
                    r.fields[1].clone(),
                    r.fields[2].clone(),
                ],
                revision: Some(r.revision),
                sent: false,
                links: Default::default(),
            },
        ));
        w.set(k.drafts, Rc::new(v));
    }
    w.set(k.editing, Some((r.id, c)));
    w.set(k.question, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_thresholds_and_limits() {
        assert!(valid_slug("") && valid_slug("pay.weekly-1") && valid_slug("9lives"));
        assert!(
            !valid_slug("Pay") && !valid_slug("-x") && !valid_slug("a..b") && !valid_slug("a b")
        );
        assert_eq!(check_threshold(">=10"), Ok(()));
        assert_eq!(check_threshold("always"), Ok(()));
        assert_eq!(
            check_threshold("maybe"),
            Err("cannot read that condition: `maybe` is not a gate".into())
        );
        assert_eq!(
            check_threshold(">x"),
            Err("cannot read that condition: `>x` has no number".into())
        );
        let mut d = Draft {
            texts: [
                Arc::from("Pay"),
                Arc::from("Pay"),
                Arc::from("1"),
                Arc::from(">0"),
                Arc::from("@x"),
            ],
            revision: None,
            sent: false,
            links: Default::default(),
        };
        assert_eq!(check(&d), Err(SLUG_REFUSAL.into()));
        d.texts[1] = Arc::from("pay");
        assert_eq!(check(&d), Ok(()));
        d.texts[2] = Arc::from(" ");
        assert_eq!(check(&d), Err("Fields must contain 1–16384 bytes".into()));
    }

    #[test]
    fn tokens_are_names_outside_quotes() {
        let text = r#"@balance * freq(@weekly) + extension(@x.y-1, "ns@q", "p") - @"#;
        let found: Vec<&str> = tokens(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(
            found,
            ["@balance", "@weekly", "@x.y-1"],
            "K18: not inside quotes, not a lone @"
        );
        assert!(tokens(r#"@target: command("echo \"@no\" @no")"#).len() == 1);
        assert!(tokens("always").is_empty());
    }

    #[test]
    fn the_filter_matches_names_slugs_and_fields() {
        let r = Rule {
            id: 1,
            name: "Weekly pay".into(),
            slug: "pay".into(),
            revision: 1,
            paused: false,
            fields: [
                "@balance * freq(@weekly)".into(),
                ">0".into(),
                "@savings".into(),
            ],
            links: Default::default(),
        };
        assert!(
            r.matches("  WEEKLY ")
                && r.matches("savings")
                && r.matches("y p")
                && !r.matches("rent")
        );
        assert_eq!(&*r.label(), "Weekly pay");
    }

    #[test]
    fn an_unchanged_field_keeps_its_link_and_a_changed_one_is_a_copy() {
        let link = |uid: &str| Link {
            uid: uid.into(),
            revision: 2,
        };
        let r = Rule {
            id: 1,
            name: "Pay".into(),
            slug: "pay".into(),
            revision: 1,
            paused: false,
            fields: ["@balance".into(), ">0".into(), "@savings".into()],
            links: links_of(r#"[["kf_c", 2], null, ["kf_q", 2]]"#),
        };
        assert_eq!(r.links, [Some(link("kf_c")), None, Some(link("kf_q"))]);
        let texts = |c: &str| {
            [
                Arc::from("Pay"),
                Arc::from("pay"),
                Arc::from(c),
                Arc::from(">0"),
                Arc::from("@savings"),
            ]
        };
        assert_eq!(
            links_to_save(&texts("@balance"), &Default::default(), Some(&r)),
            [Some(link("kf_c")), None, Some(link("kf_q"))]
        );
        assert_eq!(
            links_to_save(&texts("@balance * 2"), &Default::default(), Some(&r)),
            [None, None, Some(link("kf_q"))],
            "a changed field is text"
        );
        let chosen = [
            Some(LinkOf {
                link: link("kf_x"),
                source: "@stock".into(),
            }),
            None,
            None,
        ];
        assert_eq!(
            links_to_save(&texts("@stock"), &chosen, Some(&r))[0],
            Some(link("kf_x"))
        );
        assert_eq!(
            links_to_save(&texts("@stock + 1"), &chosen, Some(&r))[0],
            None,
            "typing in a linked field makes it a copy"
        );
        assert_eq!(
            links_to_save(&texts("@balance"), &Default::default(), None),
            [None, None, None],
            "a new rule's fields are text"
        );
    }

    #[test]
    fn the_execution_line_says_whether_karma_runs() {
        use serde_json::json;
        assert_eq!(execution_line(None), "Checking Karma execution…");
        assert_eq!(
            execution_line(Some(&json!({"executing": true}))),
            "Karma is running on this Cell."
        );
        assert_eq!(
            execution_line(Some(
                &json!({"executing": false, "reason": "Karma is stopped on this Cell"})
            )),
            "Karma is not running: Karma is stopped on this Cell. Check My devices and Karma authority."
        );
        assert_eq!(
            execution_line(Some(&json!({"executing": false}))),
            "Karma is not running: Execution is unavailable. Check My devices and Karma authority."
        );
        assert_eq!(
            execution_line(Some(
                &json!({"executing": true, "failure": "disk full", "retrying": true})
            )),
            "Karma is retrying: disk full"
        );
        assert_eq!(
            execution_line(Some(&json!({"failure": "disk full", "retrying": false}))),
            "Karma stopped: disk full"
        );
        assert_eq!(
            execution_line(Some(&json!({"error": "forbidden: organ:read"}))),
            "Could not check Karma execution: organ:read"
        );
        assert_eq!(
            execution_line(Some(&json!({"error": null}))),
            "Could not check Karma execution."
        );
    }
}
