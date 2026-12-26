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
use lince_content::style::{Align, LayoutStyle, Overflow, Sizing, Visual};
use lince_content::view_state::PerItem;
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, FieldBinding, World};
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT, INK};
use lince_controls::theme::Token;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const SIZE: [f32; 2] = [980.0, 620.0];
pub const MAX_NAME_BYTES: usize = 256;
pub const MAX_FIELD_BYTES: usize = 16_384;
pub const MAX_FILTER_CHARS: usize = 256;
const SLUG_REFUSAL: &str = "Use an optional lowercase slug with letters, numbers, hyphens or dots";
const COLUMNS: [&str; 5] = ["Name", "Slug", "Condition", "Threshold", "Consequence"];
const SELECTION: f32 = look::MIN_TARGET + 2.0 * look::CASTLE_GAP;
const CHECK: f32 = 16.0;
const MARGIN: f32 = look::MIN_TARGET + look::CASTLE_GAP;
const ACTION: f32 = 16.0;
const INFO: f32 = 14.0;
const PANEL_FRAME: Visual = Visual::NONE;
const EDITOR: f32 = look::INPUT;
const GRID: u32 = look::token(Token::TableGrid);
pub const OPEN_RULE_DRAFT: &str = "open-rule-draft";
pub const OPEN_KARMA: &str = "open-karma";
pub const OP_SAVE_RULE: &str = "save a rule";
pub const OP_PAUSE_RULE: &str = "pause a rule";
pub const MAX_SAVED_EDITS: usize = 1_000;
pub const EXECUTION: &str = "karma.execution";
const ABOUT: [&str; 3] = [
    "The condition reads current Record quantities. With 5 on hand and 2 reserved, @stock reads 5. Transfer shows 3 as Surplus. Settling a deduction of 2 changes @stock to 3. Use @balance * freq(@weekly) for a weekly check. startup(@local-cell) is 1 when this Cell starts after boot and 0 otherwise. Behaviors can insert a saved Signal or a fresh calculation.",
    "The threshold decides whether the calculated quantity should trigger the consequence. Use >0 for positive values, >=10 for at least ten, !=0 for any nonzero value, or always.",
    "The consequence chooses the record to change. @target sets its quantity to the calculated value; @target: command(\"…\") runs a command on that record.",
];

#[derive(Clone, Debug, PartialEq)]
pub struct SavedEdit {
    pub rule: RecordId,
    pub revision: Option<i64>,
    pub texts: [Arc<str>; 5],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedDrafts {
    pub new: Option<[Arc<str>; 5]>,
    pub edits: Vec<SavedEdit>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct KarmaDef {
    pub sub: SubId,
    pub filter: Arc<str>,
    pub sim: sim::SimForm,
    pub drafts: SavedDrafts,
    pub schedule: Option<Arc<str>>,
    pub focus_rule: Option<RecordId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub id: RecordId,
    pub name: Arc<str>,
    pub slug: Arc<str>,
    pub revision: i64,
    pub paused: bool,
    pub fields: [Arc<str>; 3],
    pub links: Links,
}

impl Rule {
    pub fn label(&self) -> Arc<str> {
        if !self.name.is_empty() {
            self.name.clone()
        } else if !self.slug.is_empty() {
            self.slug.clone()
        } else {
            format!("#{}", self.id).into()
        }
    }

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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub texts: [Arc<str>; 5],
    pub revision: Option<i64>,
    pub sent: bool,
    pub links: [Option<LinkOf>; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct LinkOf {
    pub link: Link,
    pub source: Arc<str>,
}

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

#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    Pause(Vec<RecordId>),
    Resume(RecordId),
    Delete(Vec<RecordId>),
}

pub struct BehaviorEditor(pub fn(&mut World,NodeIdx,BehaviorDraft));
pub struct BehaviorDraft {
    pub command: Signal<Option<Arc<str>>>,
    pub insert: Rc<dyn Fn(&mut World,usize,&str)>,
}

struct Kept {
    behaviors:Signal<bool>,
    command:Signal<Option<Arc<str>>>,
    fields:RefCell<Vec<(NodeIdx,suggest::Target)>>,
    item: std::cell::Cell<ItemId>,
    sub: SubId,
    exec_sub: SubId,
    clock: Rc<Clock>,
    filter: Signal<Arc<str>>,
    selected: Signal<Rc<Vec<RecordId>>>,
    creating: Signal<bool>,
    new_texts: RefCell<[Arc<str>; 5]>,
    new_links: RefCell<[Option<LinkOf>; 3]>,
    new_rev: Signal<u32>,
    drafts: Signal<Rc<Vec<(RecordId, Draft)>>>,
    editing: Signal<Option<(RecordId, usize)>>,
    question: Signal<Option<Question>>,
    status: Signal<Arc<str>>,
    hidden: Signal<Rc<Vec<RecordId>>>,
    filter_text: RefCell<Arc<str>>,
    sim: sim::Kept,
    hint: hint::Kept,
    suggest: suggest::Kept,
    history: history::Kept,
    schedules: schedules::Kept,
    commands: commands::Kept,
    ailuros: ailuros::Kept,
    firmware: firmware::Kept,
    focus_rule: std::cell::Cell<Option<RecordId>>,
    last_paused: std::cell::Cell<Option<RecordId>>,
    lines: RefCell<Vec<(LineKey, [f32; 5])>>,
    widths: Signal<[f32; 5]>,
    hover: Signal<Option<RecordId>>,
    line_nodes: RefCell<Vec<(NodeIdx, RecordId)>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum LineKey {
    Head,
    New,
    Rule(RecordId),
}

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

pub fn plain(reason: &str) -> &str {
    form::plain(reason)
}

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
        let help = w.signal(None::<usize>);
        form::part(
            w,
            scroll,
            look::CASTLE_GAP,
            move |w| w.get(help),
            move |w, slot, c| {
                let hint = look::live_output(
                    w,
                    slot,
                    "Rule column help",
                    look::text(look::BODY, INK),
                    move |_| ABOUT[c - 2].into(),
                );
                w.set_layout(
                    hint,
                    LayoutStyle::default()
                        .w(Sizing::Fill(1.0))
                        .max_w(640.0)
                        .pad_xy(0.0, look::CASTLE_GAP),
                );
            },
        );
        let sheet = w.node(
            scroll,
            NodeKind::Scroll,
            LayoutStyle {
                overflow: [Overflow::Scroll, Overflow::Clip],
                ..LayoutStyle::column().w(Sizing::Fill(1.0))
            },
            Visual::NONE,
        );
        headings(w, sheet, &k, shown, help);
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

struct Panels {
    item: ItemId,
    k: Rc<Kept>,
    all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
}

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
            .fixed(look::MIN_TARGET, look::MIN_TARGET)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    icon::glyph(w, b, which, size, INK);
    look::make_button(w, b, Some(name.into()), f);
    look::tip(w, b, name, false);
    b
}

fn checkbox(
    w: &mut World,
    parent: NodeIdx,
    mut which: impl FnMut(&mut World) -> Icon + 'static,
) -> NodeIdx {
    let b = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(look::MIN_TARGET, look::MIN_TARGET)
            .align(Align::Centre, Align::Centre),
        Visual::NONE,
    );
    w.effect(move |w| {
        let i = which(w);
        w.untrack(|w| icon::glyph(w, b, i, CHECK, INK));
    });
    b
}

pub(crate) fn panel_button(w: &mut World, row: NodeIdx, name: &'static str, open: Signal<bool>) {
    let b = look::button(w, row, name, move |w| {
        let now = w.peek(open).unwrap_or(false);
        w.set(open, !now);
    });
    bind_panel_button(w, b, name, open);
}

fn bind_panel_button(w: &mut World, b: NodeIdx, name: &'static str, open: Signal<bool>) {
    w.set_layout(b, look::button_layout());
    look::bind_button_selection(w, b, move |w| w.get(open));
    w.effect(move |w| {
        let on = w.get(open);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some(name.into()),
                expanded: Some(on),
                selected: Some(on),
                ..Default::default()
            },
        );
    });
}

fn header(
    w: &mut World,
    col: NodeIdx,
    k: &Rc<Kept>,
    shown: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
    shown_all: lince_content::reactive::Memo<Rc<Vec<Rule>>>,
) {
    let row = look::wrap_row(w, col);
    look::heading(w, row, "Karma rules");
    let controls = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::wrap()
            .gap(look::COLUMN_GAP)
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
                let pause = look::button(w, controls, "Pause selected", move |w| {
                    if can_pause {
                        w.set(k3.question, Some(Question::Pause(v3.clone())));
                    }
                });
                look::bind_action_style(w, pause, look::ActionStyle::Normal, move |_| !can_pause);
                let (k4, v4) = (k.clone(), ids);
                let delete = look::button(w, controls, "Delete selected", move |w| {
                    w.set(k4.question, Some(Question::Delete(v4.clone())))
                });
                look::bind_action_style(w, delete, look::ActionStyle::Destructive, |_| false);
            }
            if creating || editing {
                let k2 = k.clone();
                if creating {
                    look::primary_button(w, controls, "Create", move |w| create(w, &k2));
                } else {
                    look::primary_button(w, controls, look::tr(look::Tr::Save), move |w| {
                        save_all(w, &k2, shown_all)
                    });
                }
                let k3 = k.clone();
                look::button(w, controls, look::tr(look::Tr::Cancel), move |w| {
                    cancel(w, &k3)
                });
            } else {
                let k2 = k.clone();
                look::primary_button(w, controls, "Create a rule", move |w| {
                    *k2.new_texts.borrow_mut() = Default::default();
                    *k2.new_links.borrow_mut() = Default::default();
                    w.set(k2.creating, true);
                    w.set(k2.question, None);
                });
            }
        });
    });
    let panels = look::wrap_row(w, col);
    panel_button(w, panels, "Scheduled changes", k.schedules.open);
    panel_button(w, panels, "Commands", k.commands.open);
    if w.ext::<BehaviorEditor>().is_some() {
        panel_button(w, panels, "Behaviors", k.behaviors);
    }
    panel_button(w, panels, "Ailuros", k.ailuros.open);
    sim::button(w, panels, k);
    let results = look::wrap_row(w, col);
    let search = w.node(
        results,
        NodeKind::Box,
        LayoutStyle::row()
            .gap(look::COLUMN_GAP)
            .align(Align::Start, Align::Centre),
        Visual::NONE,
    );
    look::label(w, search, look::SMALL, look::MUTED, "Filter rules");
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
    let query = k.filter;
    let filtered = w.memo(move |w| !w.get(query).is_empty());
    w.effect(move |w| {
        if w.read(filtered) {
            w.untrack(|w| {
                icon::icon_button_sized(
                    w,
                    search,
                    Icon::Close,
                    "Clear rule filter",
                    16.0,
                    7.0,
                    move |w| {
                        w.set_field_text(filter, "");
                        w.set_focus(Some(filter));
                    },
                );
            });
        }
    });
    let selected = k.selected;
    let summary = w.bound_label(
        results,
        LayoutStyle::default().w(Sizing::Fill(1.)).min_w(220.),
        look::text(look::SMALL, look::MUTED),
        move |w| {
            let total = w.read(shown_all).len();
            let visible = w.read(shown);
            if total == 0 {
                return "No rules yet. Create a rule to define a condition and an action.".into();
            }
            let selection = w.get(selected);
            let count = visible.iter().filter(|r| selection.contains(&r.id)).count();
            let hidden = match selection.len().saturating_sub(count) {
                0 => String::new(),
                n => format!(" · {n} selected outside this filter"),
            };
            if visible.is_empty() {
                return format!("No rules match this filter. Clear the search to see all rules.{hidden}").into();
            }
            let paused = visible.iter().filter(|r| r.paused).count();
            format!(
                "{} of {total} {} · {} enabled · {paused} paused · {count} selected{hidden}",
                visible.len(),
                if total == 1 { "rule" } else { "rules" },
                visible.len() - paused
            )
            .into()
        },
    );
    w.semantics(
        summary,
        Semantics {
            role: Role::Label,
            name: Some("Rule summary".into()),
            ..Default::default()
        },
    );
}

#[derive(Clone, Copy)]
struct Line {
    line: NodeIdx,
    cells: [NodeIdx; 5],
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
            padding: [look::FOCUS_PAD, 0., 2., 0.],
            ..LayoutStyle::row()
                .gap(look::FOCUS_PAD)
                .align(Align::Start, Align::Centre)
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

fn measure(w: &mut World, inner: &[NodeIdx; 5]) -> [f32; 5] {
    std::array::from_fn(|c| {
        let kids: Vec<NodeIdx> = w.rows.children(inner[c]).collect();
        kids.into_iter()
            .map(|n| lince_content::layout::nat_w(w, n))
            .fold(0.0, f32::max)
    })
}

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
    help: Signal<Option<usize>>,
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
        if ids.is_empty() {
            return;
        }
        let sel = w.peek(k2.selected).unwrap_or_default();
        let every = ids.iter().all(|i| sel.contains(i));
        let mut next = sel.as_ref().clone();
        next.retain(|id| !ids.contains(id));
        if !every {
            next.extend(ids);
        }
        w.set(k2.selected, Rc::new(next));
    });
    w.effect(move |w| {
        let empty = w.read(shown).is_empty();
        if let Some(control) = w.rows.semantics.get_mut(&all) {
            control.disabled = empty;
            w.sem_dirty.insert(all);
        }
    });
    look::tip(w, all, "Select all rules", false);
    look::label(w, l.right, look::SMALL, look::MUTED, "Rule state");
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
                LayoutStyle::row()
                    .fixed(look::MIN_TARGET, look::MIN_TARGET)
                    .align(Align::Centre, Align::Centre),
                Visual::NONE,
            );
            icon::glyph(w, mark, Icon::Info, INFO, INK);
            look::make_button(w, mark, Some(format!("About {name}").into()), move |w| {
                let show = w.peek(help).flatten() != Some(c);
                w.set(help, show.then_some(c));
            });
            look::bind_button_selection(w, mark, move |w| w.get(help) == Some(c));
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

fn cancel(w: &mut World, k: &Kept) {
    *k.new_links.borrow_mut() = Default::default();
    w.set(k.creating, false);
    w.set(k.drafts, Rc::new(Vec::new()));
    w.set(k.editing, None);
    say(w, k, "");
}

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
    let row = look::wrap_row(w, parent);
    look::label(w, row, look::BODY, INK, &text);
    let (k1, q1, rules1) = (k.clone(), q.clone(), rules.clone());
    let selected = w.peek(k.selected);
    let filter = w.peek(k.filter);
    let action = look::button(w, row, verb, move |w| {
        if w.peek(k1.question).flatten().as_ref() != Some(&q1) {
            return;
        }
        let current = w.untrack(|w| w.read(all));
        let unchanged = |id: &RecordId| {
            let original = rules1.iter().find(|r| r.id == *id);
            original.is_some() && original == current.iter().find(|r| r.id == *id)
        };
        let valid = match &q1 {
            Question::Pause(ids) | Question::Delete(ids) => ids.iter().all(unchanged),
            Question::Resume(id) => unchanged(id),
        };
        if !valid || selected != w.peek(k1.selected) || filter != w.peek(k1.filter) {
            w.set(k1.question, None);
            say(w, &k1, "Rules or selection changed. Review the affected rules and try again.");
            return;
        }
        confirm(w, &k1, &q1, &rules1);
    });
    if matches!(q, Question::Delete(_)) {
        look::bind_action_style(w, action, look::ActionStyle::Destructive, |_| false);
    }
    let k2 = k.clone();
    button(w, row, look::tr(look::Tr::Cancel), move |w| {
        w.set(k2.question, None)
    });
}

fn confirm(w: &mut World, k: &Rc<Kept>, q: &Question, rules: &[Rule]) {
    w.set(k.question, None);
    say(w, k, "");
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
    look::value_label(
        w,
        l.right,
        LayoutStyle::default().min_w(64.),
        look::SMALL,
        if paused { look::WARNING } else { look::MUTED },
        &format!("Rule state of {label}"),
        move |_| if paused { "Paused".into() } else { "Enabled".into() },
    );
    let history_owner = k.clone();
    let history = look::named_button(
        w,
        l.right,
        "History",
        &format!("History of {label}"),
        move |w| history::open(w, &history_owner, id),
    );
    let showing = k.history.rule;
    look::bind_button_selection(w, history, move |w| w.get(showing) == Some(id));
    track(w, k, history, id);
    let remove = w.node(
        l.right,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fixed(MARGIN)),
        Visual::NONE,
    );
    let k5 = k.clone();
    form::part(
        w,
        remove,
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
