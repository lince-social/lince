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
use lince_content::world::{Builder, World};
use lince_controls::look::{self, ACCENT, INK, MUTED};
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
/// Column widths (K15 changed: fixed, so a row never waits for the widest cell).
const COLUMNS: [(&str, f32); 5] = [("Name", 150.0), ("Slug", 120.0), ("Condition", 200.0), ("Threshold", 90.0), ("Consequence", 160.0)];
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
    "The condition calculates a quantity from numbers, record quantities and frequencies. For example, @balance * freq(@weekly) uses the balance when the weekly frequency fires. startup(@local-cell) is 1 when this Cell starts after boot and 0 otherwise.",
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
        f.is_empty() || format!("{} {}", self.name, self.slug).to_lowercase().contains(&f) || self.fields.iter().any(|x| x.to_lowercase().contains(&f))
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
pub fn links_to_save(texts: &[Arc<str>; 5], linked: &[Option<LinkOf>; 3], rule: Option<&Rule>) -> Links {
    std::array::from_fn(|i| {
        let text = &texts[i + 2];
        match &linked[i] {
            Some(l) if l.source == *text => Some(l.link.clone()),
            _ => rule.filter(|r| r.fields[i] == *text).and_then(|r| r.links[i].clone()),
        }
    })
}

/// Whether a slug is valid (K51): empty, or dot-separated parts of lowercase letters, digits and
/// hyphens, each starting with a letter or digit.
pub fn valid_slug(s: &str) -> bool {
    s.is_empty() || s.split('.').all(|p| p.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
}

/// What the threshold accepts (K57); the refusal otherwise.
pub fn check_threshold(t: &str) -> Result<(), String> {
    let t = t.trim();
    if t == "always" || t == "!=0" {
        return Ok(());
    }
    let rest = [">=", "<=", "==", ">", "<"].iter().find_map(|op| t.strip_prefix(op));
    match rest {
        None => Err(format!("cannot read that condition: `{t}` is not a gate")),
        Some(n) if n.trim().parse::<f64>().is_ok_and(f64::is_finite) => Ok(()),
        Some(_) => Err(format!("cannot read that condition: `{t}` has no number")),
    }
}

/// The checks before saving (K51, K57): the slug, the limits, a condition, a threshold.
pub fn check(d: &Draft) -> Result<(), String> {
    let [name, slug, condition, threshold, consequence] = &d.texts;
    if name.trim().len() > MAX_NAME_BYTES || slug.trim().len() > MAX_NAME_BYTES || !valid_slug(slug.trim()) {
        return Err(SLUG_REFUSAL.into());
    }
    if [condition, threshold, consequence].iter().any(|f| f.trim().is_empty() || f.len() > MAX_FIELD_BYTES) {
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

struct Kept {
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
}

/// The castles' kept state, by item.
#[derive(Default)]
pub struct Store {
    kept: PerItem<Kept>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("karma::Store").field("items", &self.kept.items()).finish()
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
            drafts: w.signal(Rc::new(def.drafts.edits.iter().take(MAX_SAVED_EDITS).map(|e| (e.rule, Draft { texts: e.texts.clone(), revision: e.revision, sent: false, links: Default::default() })).collect())),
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
            ailuros: ailuros::Kept::new(w),
            firmware: firmware::Kept::new(w),
            focus_rule: std::cell::Cell::new(def.focus_rule),
        })
    }

    /// The settings to save (K26, K135): the filter, the Simulation form, the new rule, every
    /// open edit and the open schedule editor.
    pub fn settings(&self, w: &World, item: ItemId) -> Option<KarmaDef> {
        let k = self.kept.get(w, item)?;
        let new = w.peek(k.creating).unwrap_or(false).then(|| k.new_texts.borrow().clone());
        let edits = w.peek(k.drafts).map(|d| d.iter().take(MAX_SAVED_EDITS).map(|(rule, d)| SavedEdit { rule: *rule, revision: d.revision, texts: d.texts.clone() }).collect()).unwrap_or_default();
        Some(KarmaDef { sub: k.sub, filter: w.peek(k.filter)?, sim: k.sim.form(w), drafts: SavedDrafts { new, edits }, schedule: k.schedules.saved(w), focus_rule: None })
    }

    pub fn forget(&self, w: &mut World, item: ItemId) {
        self.kept.forget(w, item);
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
        Some(Link { uid: l.get(0)?.as_str()?.into(), revision: l.get(1)?.as_i64()? })
    })
}

fn rules(w: &mut World, sub: SubId, f: Fields, hidden: &[RecordId]) -> Vec<Rule> {
    let keys = w.sub_keys(sub);
    let recs = w.store.subs.get(&sub).map(|s| s.records.clone()).unwrap_or_default();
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
                fields: [text(w, r, f.fields[0]), text(w, r, f.fields[1]), text(w, r, f.fields[2])],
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
    let Some(d) = data else { return "Checking Karma execution…".into() };
    if d.get("error").is_some() {
        return match d.get("error").and_then(|e| e.as_str()) {
            Some(m) => format!("Could not check Karma execution: {}", plain(m)),
            None => "Could not check Karma execution.".into(),
        };
    }
    if let Some(m) = d.get("failure").and_then(|f| f.as_str()) {
        return format!("Karma {}: {m}", if form::jbool(d, "retrying") { "is retrying" } else { "stopped" });
    }
    if form::jbool(d, "executing") {
        return "Karma is running on this Cell.".into();
    }
    format!("Karma is not running: {}. Check My devices and Karma authority.", d.get("reason").and_then(|r| r.as_str()).unwrap_or("Execution is unavailable"))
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
    let make = |rule: Option<RecordId>, revision: Option<i64>, t: &[Arc<str>; 5]| Proposal { rule, revision, name: t[0].trim().into(), slug: t[1].trim().into(), condition: t[2].clone(), threshold: t[3].trim().into(), consequence: t[4].clone() };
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
        let f = Fields { name: w.schema.id("name"), slug: w.schema.id("slug"), revision: w.schema.id("revision"), state: w.schema.id("rule_state"), fields: [w.schema.id("karma_condition"), w.schema.id("karma_threshold"), w.schema.id("karma_consequence")], links: w.schema.id("karma_links") };
        let fields: Vec<FieldId> = [f.name, f.slug, f.revision, f.state, f.fields[0], f.fields[1], f.fields[2], f.links].into_iter().flatten().collect();
        w.open_query(item, sub, LifeQuery::KarmaRules.to_query(), SubDemand { live: true, window: 0..u32::MAX, fields: fields.into(), keys_only: false });
        // The execution line's row (K8 changed): pushed when it changes, nothing asked at rest.
        form::open_rows(w, item, k.exec_sub, EXECUTION, "");
        let k1 = k.clone();
        let all = w.memo(move |w| {
            let hidden = w.get(k1.hidden);
            Rc::new(rules(w, sub, f, &hidden))
        });
        let k2 = k.clone();
        let shown = w.memo(move |w| {
            let filter = w.get(k2.filter);
            Rc::new(w.read(all).iter().filter(|r| r.matches(&filter)).cloned().collect::<Vec<_>>())
        });
        // Selected rules that disappear are unselected (K23).
        let k3 = k.clone();
        w.effect(move |w| {
            let ids: Vec<RecordId> = w.read(all).iter().map(|r| r.id).collect();
            let sel = w.untrack(|w| w.peek(k3.selected)).unwrap_or_default();
            if sel.iter().any(|s| !ids.contains(s)) {
                let kept: Vec<RecordId> = sel.iter().copied().filter(|s| ids.contains(s)).collect();
                w.untrack(|w| w.set(k3.selected, Rc::new(kept)));
            }
        });
        // The Simulation follows the unsaved rules whether or not its panel is open.
        let sim = sim::Ctx::new(w, item, k.clone(), all);
        let earlier = sim::follow(w, &sim);
        let col = w.node(root, NodeKind::Box, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)).pad(10.0).gap(6.0), Visual { fill: look::PANEL, radius: 8.0, ..Visual::NONE });
        look::block_input(w, col);
        header(w, col, &k, shown, all);
        // The execution line (K3, K8).
        let k8 = k.clone();
        let exec = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, MUTED), move |w| {
            let row = form::rows(w, k8.exec_sub).into_iter().next();
            execution_line(row.as_ref().map(|r| &*r.data)).into()
        });
        w.semantics(exec, Semantics { role: Role::Label, name: Some("Karma execution".into()), live: Some(Live::Polite), ..Default::default() });
        // A rule another tool asked for opens its condition once it arrives (K132).
        let k9 = k.clone();
        w.effect(move |w| {
            let Some(want) = k9.focus_rule.get() else { return };
            let Some(r) = w.read(all).iter().find(|r| r.id == want).cloned() else { return };
            k9.focus_rule.set(None);
            let k = k9.clone();
            w.untrack(|w| open_edit(w, &k, &r, 2));
        });
        // The question (K60–K63).
        let q = look::column(w, col, 4.0);
        let k4 = k.clone();
        w.effect(move |w| {
            let Some(question) = w.get(k4.question) else { return };
            let k = k4.clone();
            w.untrack(|w| question_row(w, q, &k, all, question));
        });
        let k5 = k.clone();
        let st = w.bound_label(col, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, INK), move |w| {
            let msg = w.get(k5.status);
            if let Some(reason) = w.store.subs.get(&sub).and_then(|s| s.closed.clone()) {
                return format!("Could not read rules: {reason}").into();
            }
            msg
        });
        w.semantics(st, Semantics { role: Role::Label, name: Some("status".into()), live: Some(Live::Polite), ..Default::default() });
        headings(w, col, &k, shown);
        // The new-rule row (K27–K28).
        let new_row = look::column(w, col, 4.0);
        let k6 = k.clone();
        w.effect(move |w| {
            if !w.get(k6.creating) {
                return;
            }
            let k = k6.clone();
            w.untrack(|w| creating_row(w, new_row, &k));
        });
        table(w, col, &k, shown);
        // The panels, below the rules in one area that scrolls (K4): scheduled changes, the
        // Simulation, a rule's history, commands, Ailuros. Each is built only while it is open
        // (K144 changed), in its own place, so the order holds whichever opens first.
        let panels = w.node(col, NodeKind::Scroll, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fixed(0.0)).gap(8.0).scroll_y(), Visual::NONE);
        let k10 = k.clone();
        let any = w.memo(move |w| w.get(k10.sim.open) || w.get(k10.schedules.open) || w.get(k10.commands.open) || w.get(k10.ailuros.open) || w.get(k10.history.rule).is_some());
        w.effect(move |w| {
            let h = if w.read(any) { Sizing::Fill(1.4) } else { Sizing::Fixed(0.0) };
            w.set_layout(panels, LayoutStyle::column().w(Sizing::Fill(1.0)).h(h).gap(8.0).scroll_y());
        });
        let cx = Rc::new(Panels { item, k: k.clone(), all });
        let c = cx.clone();
        form::part(w, panels, 0.0, { let k = k.clone(); move |w| w.get(k.schedules.open).then_some(()) }, move |w, slot, ()| schedules::panel(w, slot, &c));
        let k7 = k.clone();
        form::part(w, panels, 0.0, move |w| w.get(k7.sim.open).then_some(()), move |w, slot, ()| sim::panel(w, slot, &sim, earlier));
        let c = cx.clone();
        form::part(w, panels, 0.0, { let k = k.clone(); move |w| w.get(k.history.rule) }, move |w, slot, rule| history::panel(w, slot, &c, rule));
        let c = cx.clone();
        form::part(w, panels, 0.0, { let k = k.clone(); move |w| w.get(k.commands.open).then_some(()) }, move |w, slot, ()| commands::panel(w, slot, &c));
        let c = cx.clone();
        form::part(w, panels, 0.0, { let k = k.clone(); move |w| w.get(k.ailuros.open).then_some(()) }, move |w, slot, ()| {
            ailuros::panel(w, slot, &c);
            firmware::panel(w, slot, &c);
        });
    })
}

/// What the panels below the rules share with the castle.
struct Panels {
    item: ItemId,
    k: Rc<Kept>,
    /// The saved rules.
    all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
}

/// A header button that opens and closes a panel (K2): it says whether its panel is open.
fn panel_button(w: &mut World, row: NodeIdx, name: &'static str, open: Signal<bool>) {
    let b = look::button(w, row, name, move |w| {
        let now = w.peek(open).unwrap_or(false);
        w.set(open, !now);
    });
    w.effect(move |w| {
        let on = w.get(open);
        w.semantics(b, Semantics { role: Role::Button, name: Some(name.into()), expanded: Some(on), ..Default::default() });
    });
}

fn header(w: &mut World, col: NodeIdx, k: &Rc<Kept>, shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>, shown_all: lince_content::reactive::Memo<Rc<Vec<Rule>>>) {
    let row = look::row(w, col, 8.0);
    let title = w.label(row, LayoutStyle::default(), look::text(18.0, INK), "Karma");
    w.semantics(title, Semantics { role: Role::Label, name: Some("Karma".into()), ..Default::default() });
    let controls = look::row(w, row, 6.0);
    let k1 = k.clone();
    w.effect(move |w| {
        let creating = w.get(k1.creating);
        let editing = !w.get(k1.drafts).is_empty();
        let sel = w.get(k1.selected);
        let visible: Vec<RecordId> = w.read(shown).iter().map(|r| r.id).filter(|id| sel.contains(id)).collect();
        let k = k1.clone();
        w.untrack(|w| {
            if creating {
                let k2 = k.clone();
                look::button(w, controls, "Create", move |w| create(w, &k2));
                let k3 = k.clone();
                look::button(w, controls, look::tr(look::Tr::Cancel), move |w| cancel(w, &k3));
            } else if editing {
                let k2 = k.clone();
                look::button(w, controls, look::tr(look::Tr::Save), move |w| save_all(w, &k2, shown_all));
                let k3 = k.clone();
                look::button(w, controls, look::tr(look::Tr::Cancel), move |w| cancel(w, &k3));
            } else {
                let k2 = k.clone();
                let plus = look::button(w, controls, "+", move |w| {
                    *k2.new_texts.borrow_mut() = Default::default();
                    *k2.new_links.borrow_mut() = Default::default();
                    w.set(k2.creating, true);
                    w.set(k2.question, None);
                });
                w.semantics(plus, Semantics { role: Role::Button, name: Some("Create a rule".into()), ..Default::default() });
                if !visible.is_empty() {
                    // K24: on the selected rules the filter shows.
                    let (k3, v3) = (k.clone(), visible.clone());
                    look::button(w, controls, "Pause selected", move |w| w.set(k3.question, Some(Question::Pause(v3.clone()))));
                    let (k4, v4) = (k.clone(), visible.clone());
                    look::button(w, controls, "Delete selected", move |w| w.set(k4.question, Some(Question::Delete(v4.clone()))));
                }
            }
        });
    });
    // The tool buttons (K2), then the filter (K25), saved with the castle (K26).
    let spacer = w.node(row, NodeKind::Box, LayoutStyle::default().w(Sizing::Fill(1.0)), Visual::NONE);
    let _ = spacer;
    panel_button(w, row, "Scheduled changes", k.schedules.open);
    panel_button(w, row, "Commands", k.commands.open);
    panel_button(w, row, "Ailuros", k.ailuros.open);
    sim::button(w, row, k);
    let initial = k.filter_text.borrow().clone();
    let filter = look::input(w, row, LayoutStyle::default().w(Sizing::Fixed(200.0)).pad(4.0), "Filter rules", &initial, MAX_FILTER_CHARS);
    let k2 = k.clone();
    w.effect(move |w| {
        let t: Arc<str> = w.field_value(filter).map(|(t, _)| t).unwrap_or_default();
        w.untrack(|w| w.set(k2.filter, t.clone()));
        *k2.filter_text.borrow_mut() = t;
    });
}

fn headings(w: &mut World, col: NodeIdx, k: &Rc<Kept>, shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>) {
    let row = look::row(w, col, 6.0);
    // "Select all rules" (K14, K22): every rule the filter shows, or none when all are selected.
    let k1 = k.clone();
    let all = look::bound_button(w, row, "Select all rules", move |w| {
        let sel = w.get(k1.selected);
        let ids: Vec<RecordId> = w.read(shown).iter().map(|r| r.id).collect();
        let n = ids.iter().filter(|i| sel.contains(i)).count();
        if n == 0 { "☐".into() } else if n == ids.len() { "☑".into() } else { "−".into() }
    }, {
        let k = k.clone();
        move |w| {
            let ids: Vec<RecordId> = w.untrack(|w| w.read(shown)).iter().map(|r| r.id).collect();
            let sel = w.peek(k.selected).unwrap_or_default();
            let every = !ids.is_empty() && ids.iter().all(|i| sel.contains(i));
            w.set(k.selected, Rc::new(if every { Vec::new() } else { ids }));
        }
    });
    w.set_layout(all, LayoutStyle::default().fixed(29.0, 24.0));
    for (c, (name, width)) in COLUMNS.into_iter().enumerate() {
        let cell = w.node(row, NodeKind::Box, LayoutStyle::row().w(Sizing::Fixed(width)).gap(4.0).align(Align::Start, Align::Centre), Visual::NONE);
        let l = w.label(cell, LayoutStyle::default(), look::text(look::SMALL, MUTED), name);
        w.semantics(l, Semantics { role: Role::Label, name: Some(name.into()), ..Default::default() });
        // K12–K13: the three field columns say what they are for.
        if c >= 2 {
            let mark = w.label(cell, LayoutStyle::default().pad(1.0), look::text(10.0, MUTED), "ⓘ");
            look::make_button(w, mark, Some(format!("About {name}").into()), |_w| {});
            look::tip(w, mark, ABOUT[c - 2], false);
        }
    }
}

fn creating_row(w: &mut World, parent: NodeIdx, k: &Rc<Kept>) {
    let row = look::row(w, parent, 6.0);
    let pad = w.node(row, NodeKind::Box, LayoutStyle::default().fixed(29.0, 1.0), Visual::NONE);
    let _ = pad;
    let names = ["Name", "Slug", "Condition", "Threshold", "Consequence"];
    let texts = k.new_texts.borrow().clone();
    for (i, (name, width)) in names.iter().zip(COLUMNS.iter().map(|c| c.1)).enumerate() {
        let max = if i < 2 { MAX_NAME_BYTES } else { MAX_FIELD_BYTES };
        let label = if i < 2 { format!("{name} (optional)") } else { name.to_string() };
        let f = look::input(w, row, LayoutStyle::default().w(Sizing::Fixed(width)).pad(3.0), name, &texts[i], max);
        look::tip(w, f, &label, false);
        if i >= 2 {
            suggest::attach(w, k, f, i - 2, suggest::Target::New(i - 2));
        }
        let k2 = k.clone();
        // Each field keeps its own text (five effects writing one signal in a turn would each
        // start from the same stale draft).
        w.effect(move |w| {
            let t: Arc<str> = w.field_value(f).map(|(t, _)| t).unwrap_or_default();
            if k2.new_texts.borrow()[i] != t {
                k2.new_texts.borrow_mut()[i] = t;
                let rev = w.untrack(|w| w.peek(k2.new_rev)).unwrap_or(0);
                w.untrack(|w| w.set(k2.new_rev, rev.wrapping_add(1)));
            }
        });
    }
}

/// "Create" (K51–K56 changed: shown at once, its receipt closes the row or brings the reason).
fn create(w: &mut World, k: &Rc<Kept>) {
    if !w.peek(k.creating).unwrap_or(false) {
        return;
    }
    let d = Draft { texts: k.new_texts.borrow().clone(), revision: None, sent: false, links: k.new_links.borrow().clone() };
    if let Err(e) = check(&d) {
        return say(w, k, e);
    }
    let t = |i: usize| Arc::from(d.texts[i].trim());
    let links = links_to_save(&d.texts, &d.links, None);
    let id = w.action(None, &LifeAction::SaveRule { revision: None, name: t(0), slug: t(1), condition: d.texts[2].clone(), threshold: t(3), consequence: d.texts[4].clone(), links }.json());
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
        let id = w.action(Some(*rule), &LifeAction::SaveRule { revision: d.revision, name: t(0), slug: t(1), condition: d.texts[2].clone(), threshold: t(3), consequence: d.texts[4].clone(), links }.json());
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

fn question_row(w: &mut World, parent: NodeIdx, k: &Rc<Kept>, all: lince_content::reactive::Memo<Rc<Vec<Rule>>>, q: Question) {
    let rules = w.untrack(|w| w.read(all));
    let label = |id: RecordId| rules.iter().find(|r| r.id == id).map_or_else(|| Arc::from("rule"), Rule::label);
    let (text, verb) = match &q {
        Question::Pause(ids) => {
            let ids: Vec<&RecordId> = ids.iter().filter(|i| rules.iter().any(|r| r.id == **i && !r.paused)).collect();
            (if ids.len() == 1 { format!("Pause {}?", label(*ids[0])) } else { format!("Pause {} selected rules?", ids.len()) }, "Pause")
        }
        Question::Resume(id) => (format!("Resume {}?", label(*id)), "Resume"),
        Question::Delete(ids) => (if ids.len() == 1 { format!("Delete {}?", label(ids[0])) } else { format!("Delete {} selected rules?", ids.len()) }, "Delete"),
    };
    let row = look::row(w, parent, 8.0);
    look::label(w, row, look::BODY, INK, &text);
    let (k1, q1, rules1) = (k.clone(), q.clone(), rules.clone());
    look::button(w, row, verb, move |w| confirm(w, &k1, &q1, &rules1));
    let k2 = k.clone();
    look::button(w, row, look::tr(look::Tr::Cancel), move |w| w.set(k2.question, None));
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
                Ok(()) if pausing => w.report_operation(k2.item.get(), OP_PAUSE_RULE),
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
                send(w, r, LifeAction::PauseRule { revision: r.revision, paused: true }, false);
            }
        }
        Question::Resume(id) => {
            if let Some(r) = rules.iter().find(|r| r.id == *id) {
                send(w, r, LifeAction::PauseRule { revision: r.revision, paused: false }, false);
            }
        }
        Question::Delete(ids) => {
            for r in rules.iter().filter(|r| ids.contains(&r.id)) {
                send(w, r, LifeAction::DeleteRule, true);
            }
            // Their open edits close (K65).
            let mut v = (*w.peek(k.drafts).unwrap_or_default()).clone();
            v.retain(|(r, _)| !ids.contains(r));
            w.set(k.drafts, Rc::new(v));
        }
    }
}

fn table(w: &mut World, col: NodeIdx, k: &Rc<Kept>, shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>) {
    let k0 = k.clone();
    let build: lince_content::list::RowBuilder = Rc::new(move |w: &mut World, list: NodeIdx, index| {
        let k = k0.clone();
        let row = w.owner_node(list, NodeKind::Box, LayoutStyle::row().w(Sizing::Fill(1.0)).gap(6.0).pad(2.0).align(Align::Start, Align::Centre), Visual::NONE);
        let rule = w.memo(move |w| {
            let i = w.get(index) as usize;
            w.read(shown).get(i).cloned()
        });
        let k1 = k.clone();
        w.effect(move |w| {
            let Some(r) = w.read(rule) else { return };
            let k = k1.clone();
            w.untrack(|w| rule_row(w, row, &k, r));
        });
        w.semantics(row, Semantics { role: Role::ListItem, ..Default::default() });
        row
    });
    let list = w.list(col, LayoutStyle::column().w(Sizing::Fill(1.0)).h(Sizing::Fill(1.0)), Visual { fill: look::SURFACE, radius: 4.0, ..Visual::NONE }, lince_content::list::ListDef { count: 0, row_h: 32.0, estimate: None }, build);
    w.semantics(list, Semantics { role: Role::List, name: Some("rules".into()), ..Default::default() });
    w.effect(move |w| {
        let n = w.read(shown).len() as u32;
        w.set_list_count(list, n);
    });
    let _ = k;
}

/// One rule's row (K16, K19, K31–K33).
fn rule_row(w: &mut World, row: NodeIdx, k: &Rc<Kept>, r: Rule) {
    let label = r.label();
    let k1 = k.clone();
    let id = r.id;
    let boxed = look::bound_button(w, row, &format!("Select {label}"), move |w| if w.get(k1.selected).contains(&id) { "☑".into() } else { "☐".into() }, {
        let k = k.clone();
        move |w| {
            let mut sel = (*w.peek(k.selected).unwrap_or_default()).clone();
            if let Some(p) = sel.iter().position(|s| *s == id) {
                sel.remove(p);
            } else {
                sel.push(id);
            }
            w.set(k.selected, Rc::new(sel));
        }
    });
    w.set_layout(boxed, LayoutStyle::default().fixed(29.0, 24.0));
    let what = ["name", "slug", "condition", "threshold", "consequence"];
    // The rule's open edit, if it has one: its texts as typed. Typing in another rule's editor
    // changes nothing here.
    let k2 = k.clone();
    let draft = w.memo(move |w| w.with(k2.drafts, |d| d.iter().find(|(x, _)| *x == id).map(|(_, d)| d.texts.clone())));
    let mut cells = [0 as NodeIdx; 5];
    for (c, (_, width)) in COLUMNS.iter().enumerate() {
        let cell = w.node(row, NodeKind::Box, LayoutStyle::row().w(Sizing::Fixed(*width)).h(Sizing::Fixed(26.0)).align(Align::Start, Align::Centre), Visual::NONE);
        cells[c] = cell;
        // A cell is re-made only when its editor opens or closes: while it is open the field
        // holds the text, so typing never rebuilds it (the caret and the keyboard stay).
        let k3 = k.clone();
        let editing = w.memo(move |w| w.get(k3.editing) == Some((id, c)));
        let (k4, r4) = (k.clone(), r.clone());
        w.effect(move |w| {
            let on = w.read(editing);
            let (k, r) = (k4.clone(), r4.clone());
            w.untrack(|w| if on { cell_editor(w, cell, &k, &r, c) } else { cell_text(w, cell, &k, &r, c, draft) });
        });
        let k5 = k.clone();
        let r5 = r.clone();
        look::make_button(w, cell, Some(format!("Edit {} for {label}", what[c]).into()), move |w| {
            hint::hide(w, &k5, None, None);
            open_edit(w, &k5, &r5, c);
        });
    }
    // An edited rule's cells are tinted (K32).
    w.effect(move |w| {
        let edited = w.read(draft).is_some();
        for cell in cells {
            w.set_visual(cell, if edited { Visual { fill: look::SELECTED, radius: 3.0, ..Visual::NONE } } else { Visual::NONE });
        }
    });
    let k4 = k.clone();
    let (pause_name, q) = if r.paused { ("Resume rule", Question::Resume(id)) } else { ("Pause rule", Question::Pause(vec![id])) };
    look::button(w, row, pause_name, move |w| w.set(k4.question, Some(q.clone())));
    // K68 changed: each rule's row opens its history.
    let k6 = k.clone();
    let hist = look::button(w, row, "History", move |w| history::open(w, &k6, id));
    w.semantics(hist, Semantics { role: Role::Button, name: Some(format!("History of {label}").into()), ..Default::default() });
    let k5 = k.clone();
    let del = look::button(w, row, "×", move |w| w.set(k5.question, Some(Question::Delete(vec![id]))));
    w.semantics(del, Semantics { role: Role::Button, name: Some(format!("Delete {label}").into()), ..Default::default() });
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
        let end = text[at + 1..].char_indices().find(|(_, c)| !c.is_alphanumeric() && !matches!(c, '-' | '_' | '.')).map_or(text.len(), |(o, _)| at + 1 + o);
        if end > at + 1 {
            out.push(at..end);
            from = end;
        }
    }
    out
}

/// A cell's text (K16, K18): the rule's open edit as typed, else what is saved; the slug as
/// "@slug"; in the three fields each "@name" token outside quotes in the accent colour.
fn cell_text(w: &mut World, cell: NodeIdx, k: &Rc<Kept>, r: &Rule, c: usize, draft: lince_content::reactive::Memo<Option<[Arc<str>; 5]>>) {
    let rule = r.clone();
    let label = w.bound_rich_label(cell, LayoutStyle::default().w(Sizing::Fill(1.0)), look::text(look::SMALL, INK), move |w| {
        let text = w.read(draft).map(|t| t[c].clone()).unwrap_or_else(|| rule.text(c));
        if c == 1 {
            return (if text.is_empty() { text } else { format!("@{text}").into() }, None);
        }
        let spans: Vec<(std::ops::Range<usize>, u32)> = if c >= 2 { tokens(&text).into_iter().map(|t| (t, ACCENT)).collect() } else { Vec::new() };
        (text, (!spans.is_empty()).then(|| spans.into()))
    });
    if c >= 2 {
        // Pointing at a field shows its readings (K45, K48); they stop with the cell's text.
        hint::attach(w, cell, label, k, r.id, c - 2);
        let k2 = k.clone();
        w.on_cleanup(move |w| hint::hide(w, &k2, Some(cell), None));
    }
}

/// A cell's editor (K31–K33): it starts from the rule's open edit and writes what is typed there.
fn cell_editor(w: &mut World, cell: NodeIdx, k: &Rc<Kept>, r: &Rule, c: usize) {
    let id = r.id;
    let text = w.peek(k.drafts).and_then(|d| d.iter().find(|(x, _)| *x == id).map(|(_, d)| d.texts[c].clone())).unwrap_or_else(|| r.text(c));
    let max = if c < 2 { MAX_NAME_BYTES } else { MAX_FIELD_BYTES };
    let f = look::input(w, cell, LayoutStyle::default().w(Sizing::Fill(1.0)).pad(2.0), "Edit", &text, max);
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
        v.push((r.id, Draft { texts: [r.name.clone(), r.slug.clone(), r.fields[0].clone(), r.fields[1].clone(), r.fields[2].clone()], revision: Some(r.revision), sent: false, links: Default::default() }));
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
        assert!(!valid_slug("Pay") && !valid_slug("-x") && !valid_slug("a..b") && !valid_slug("a b"));
        assert_eq!(check_threshold(">=10"), Ok(()));
        assert_eq!(check_threshold("always"), Ok(()));
        assert_eq!(check_threshold("maybe"), Err("cannot read that condition: `maybe` is not a gate".into()));
        assert_eq!(check_threshold(">x"), Err("cannot read that condition: `>x` has no number".into()));
        let mut d = Draft { texts: [Arc::from("Pay"), Arc::from("Pay"), Arc::from("1"), Arc::from(">0"), Arc::from("@x")], revision: None, sent: false, links: Default::default() };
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
        assert_eq!(found, ["@balance", "@weekly", "@x.y-1"], "K18: not inside quotes, not a lone @");
        assert!(tokens(r#"@target: command("echo \"@no\" @no")"#).len() == 1);
        assert!(tokens("always").is_empty());
    }

    #[test]
    fn the_filter_matches_names_slugs_and_fields() {
        let r = Rule { id: 1, name: "Weekly pay".into(), slug: "pay".into(), revision: 1, paused: false, fields: ["@balance * freq(@weekly)".into(), ">0".into(), "@savings".into()], links: Default::default() };
        assert!(r.matches("  WEEKLY ") && r.matches("savings") && r.matches("y p") && !r.matches("rent"));
        assert_eq!(&*r.label(), "Weekly pay");
    }

    #[test]
    fn an_unchanged_field_keeps_its_link_and_a_changed_one_is_a_copy() {
        let link = |uid: &str| Link { uid: uid.into(), revision: 2 };
        let r = Rule { id: 1, name: "Pay".into(), slug: "pay".into(), revision: 1, paused: false, fields: ["@balance".into(), ">0".into(), "@savings".into()], links: links_of(r#"[["kf_c", 2], null, ["kf_q", 2]]"#) };
        assert_eq!(r.links, [Some(link("kf_c")), None, Some(link("kf_q"))]);
        let texts = |c: &str| [Arc::from("Pay"), Arc::from("pay"), Arc::from(c), Arc::from(">0"), Arc::from("@savings")];
        // K33: an edit that leaves a field alone saves it as the reference it was.
        assert_eq!(links_to_save(&texts("@balance"), &Default::default(), Some(&r)), [Some(link("kf_c")), None, Some(link("kf_q"))]);
        assert_eq!(links_to_save(&texts("@balance * 2"), &Default::default(), Some(&r)), [None, None, Some(link("kf_q"))], "a changed field is text");
        // K44: a field linked from the suggestions is that field's reference while it shows its text.
        let chosen = [Some(LinkOf { link: link("kf_x"), source: "@stock".into() }), None, None];
        assert_eq!(links_to_save(&texts("@stock"), &chosen, Some(&r))[0], Some(link("kf_x")));
        assert_eq!(links_to_save(&texts("@stock + 1"), &chosen, Some(&r))[0], None, "typing in a linked field makes it a copy");
        assert_eq!(links_to_save(&texts("@balance"), &Default::default(), None), [None, None, None], "a new rule's fields are text");
    }

    #[test]
    fn the_execution_line_says_whether_karma_runs() {
        use serde_json::json;
        assert_eq!(execution_line(None), "Checking Karma execution…");
        assert_eq!(execution_line(Some(&json!({"executing": true}))), "Karma is running on this Cell.");
        assert_eq!(execution_line(Some(&json!({"executing": false, "reason": "Karma is stopped on this Cell"}))), "Karma is not running: Karma is stopped on this Cell. Check My devices and Karma authority.");
        assert_eq!(execution_line(Some(&json!({"executing": false}))), "Karma is not running: Execution is unavailable. Check My devices and Karma authority.");
        assert_eq!(execution_line(Some(&json!({"executing": true, "failure": "disk full", "retrying": true}))), "Karma is retrying: disk full");
        assert_eq!(execution_line(Some(&json!({"failure": "disk full", "retrying": false}))), "Karma stopped: disk full");
        assert_eq!(execution_line(Some(&json!({"error": "forbidden: organ:read"}))), "Could not check Karma execution: organ:read");
        assert_eq!(execution_line(Some(&json!({"error": null}))), "Could not check Karma execution.");
    }
}
