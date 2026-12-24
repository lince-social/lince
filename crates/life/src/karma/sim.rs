use super::{Kept as Castle, Rule, plain};
use crate::civil::{self, DAY};
use crate::runs::{
    LifeRun, Proposal, SimCycleKind, SimReport, SimRequest, SimStop, SimValue, SimWitness,
};
use lince_content::bus::{MutationId, Progress};
use lince_content::reactive::{EventName, Host, Memo, RtExt, ScopeId, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, TextStyle, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{FieldBinding, World};
use lince_controls::look::{self, INK, MUTED};
use serde_json::{Value as J, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

pub const OPEN_SIMULATION: &str = "open-simulation";
pub const SIMULATION_LIMITS_WANTED: &str = "simulation-limits-wanted";
pub const SIMULATION_LIMITS: &str = "simulation-limits";
pub const OP_SIMULATE: &str = "simulate unsaved rules";

pub const CAPTIONS: [&str; 6] = [
    "Simulated span (1d or 100y; a year is 365 days)",
    "Maximum Rule evaluations",
    "Real running span (for example 1m; empty = no limit)",
    "Final values: comma-separated Records (empty = Rule targets)",
    "Controlled inputs",
    "Saved check set ID (optional)",
];
pub const DEFAULTS: [&str; 6] = ["1d", "100000", "1m", "", "[]", ""];
pub const MAX_LINE_CHARS: usize = 2_048;
pub const MAX_INPUTS_CHARS: usize = 65_536;
const INPUTS: usize = 4;

const RUN: &str = "Run unsaved Rules";
const RUNNING: &str = "Simulating the captured unsaved Rules…";
const STOPPING: &str = "Stopping…";
const STOPPED: &str = "Stopped by request";
const CHANGED: &str = "Stopped: the unsaved Rules or the form changed. Run again.";
const NO_REPORT: &str = "Simulation returned no report";
const EARLIER: &str = "Earlier draft or data · ";
const SPAN_REFUSAL: &str = "Use a whole span such as 1d, 100y, 1m or 500ms";
const NUMBER_REFUSAL: &str = "Enter a whole number for each Simulation limit";
const BOUNDS_REFUSAL: &str = "Use 1–32 proposed Rules and a bounded set of inputs and readings";
const LIMITS_REFUSAL: &str = "Invalid Simulation limits or input time";
const NO_SIMULATION_CASTLE: &str =
    "Open one Simulation Castle in this workspace to choose its checks and limits";
const LIMITS_COPIED: &str = "Simulation checks and limits selected for this draft";
const NOTE: &str = "The run uses copied data. Saving a Rule does not fire it: add an occurrence input or a quantity change when needed. Saving live edits is separate.";
const BAR: f32 = 240.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SimForm {
    pub texts: [Arc<str>; 6],
    pub copied: Option<Arc<str>>,
}

impl Default for SimForm {
    fn default() -> Self {
        SimForm {
            texts: DEFAULTS.map(Arc::from),
            copied: None,
        }
    }
}

pub fn span_ms(text: &str) -> Option<u64> {
    let t = text.trim();
    for (suffix, by) in [
        ("ms", 1u64),
        ("s", 1_000),
        ("m", 60_000),
        ("h", 3_600_000),
        ("d", 86_400_000),
        ("w", 604_800_000),
        ("y", 31_536_000_000),
    ] {
        if let Some(n) = t.strip_suffix(suffix) {
            return n.parse::<u64>().ok()?.checked_mul(by);
        }
    }
    t.parse().ok()
}

impl SimForm {
    pub fn request(&self, proposals: Vec<Proposal>) -> Result<SimRequest, String> {
        let [span, evaluations, wall, records, inputs, saved] = &self.texts;
        let span = span_ms(span).ok_or(SPAN_REFUSAL)?;
        let evaluations: u64 = evaluations.trim().parse().map_err(|_| NUMBER_REFUSAL)?;
        let wall_ms = if wall.trim().is_empty() {
            None
        } else {
            Some(span_ms(wall).ok_or(SPAN_REFUSAL)?)
        };
        let list: J =
            serde_json::from_str(inputs).map_err(|e| format!("Invalid controlled inputs: {e}"))?;
        let Some(items) = list.as_array() else {
            return Err("Invalid controlled inputs: expected a list of inputs".into());
        };
        let records: Vec<Arc<str>> = records
            .split(',')
            .map(|r| r.trim().trim_start_matches('@'))
            .filter(|r| !r.is_empty())
            .map(Arc::from)
            .collect();
        if proposals.is_empty() || proposals.len() > 32 || items.len() > 1024 || records.len() > 128
        {
            return Err(BOUNDS_REFUSAL.into());
        }
        let late = items.iter().any(|i| {
            i.get("after_ms")
                .and_then(J::as_u64)
                .is_some_and(|at| at > span)
        });
        if span > i64::MAX as u64
            || !(1..=10_000_000).contains(&evaluations)
            || wall_ms.is_some_and(|w| w == 0 || w > 43_200_000)
            || late
        {
            return Err(LIMITS_REFUSAL.into());
        }
        let saved_checks = Some(saved.trim()).filter(|s| !s.is_empty()).map(Arc::from);
        Ok(SimRequest {
            proposals,
            span_ms: span,
            evaluations,
            wall_ms,
            records,
            inputs: list.to_string().into(),
            saved_checks,
            copied: self.copied.clone(),
        })
    }
}

fn utc(ms: i64) -> String {
    let (y, mo, d) = civil::civil_from_days(ms.div_euclid(DAY));
    format!("{y:04}-{mo:02}-{d:02} {} UTC", civil::hh_mm_ss(ms, 0))
}

pub fn headline(r: &SimReport) -> String {
    let reason = match r.stop {
        SimStop::End => "Reached the chosen end",
        SimStop::Evaluations => "Reached the Rule evaluation limit",
        SimStop::Time => "Reached the running time limit",
        SimStop::Restriction => "Stopped at a broken restriction",
        SimStop::Unsupported => "Stopped before an unsupported action",
        SimStop::Request => STOPPED,
        SimStop::Refused => "Stopped after a refused or failed action",
        SimStop::Limit => "Stopped at a Simulation limit",
    };
    format!(
        "{reason} at {} · {} evaluations{}",
        utc(r.stopped_at_ms),
        r.evaluations,
        if r.incomplete {
            " · incomplete coverage"
        } else {
            ""
        }
    )
}

pub fn details(r: &SimReport) -> Vec<String> {
    let mut lines = Vec::with_capacity(r.values.len() + r.cycles.len() + r.unsupported.len() + 1);
    for v in &r.values {
        lines.push(match v {
            SimValue::Quantity { name, value } => {
                format!("{name} = {}", value.as_deref().unwrap_or("Unavailable"))
            }
            SimValue::Transfer {
                name,
                revision,
                active,
                published,
                ready,
                levels,
            } => {
                let levels: Vec<String> = levels
                    .iter()
                    .map(|(person, level)| format!("{person} level {level}"))
                    .collect();
                format!(
                    "{name} · revision {revision} · {} · {} · {} · {}",
                    if *active { "active" } else { "inactive" },
                    if *published {
                        "published"
                    } else {
                        "unpublished"
                    },
                    if *ready { "ready" } else { "not ready" },
                    levels.join(", ")
                )
            }
        });
    }
    if let Some(f) = &r.failure {
        let detail = match &f.witness {
            SimWitness::Quantity {
                record,
                expected,
                found,
            } => format!("{record}: expected {expected}, found {found}"),
            SimWitness::RefusedRule { rule } => format!("{rule} was refused"),
            SimWitness::Other => "See the restriction and contributing Rules".to_string(),
        };
        lines.push(format!(
            "First broken restriction: {} at {} · {detail}",
            f.check, f.at_ms
        ));
    }
    for c in &r.cycles {
        let kind = match c.kind {
            SimCycleKind::Feedback => "Feedback cycle",
            SimCycleKind::Settled => "Feedback that settled",
            SimCycleKind::Recurring => "Recurring sequence",
        };
        let rules: Vec<&str> = c.rules.iter().map(|r| &**r).collect();
        lines.push(format!("{kind}: {}", rules.join(" → ")));
    }
    lines.extend(r.unsupported.iter().map(|u| u.to_string()));
    lines
}

pub fn progress_text(p: &Progress) -> String {
    let counts = match (p.done, p.total) {
        (_, total) if total > 0 => format!("{} of {total} evaluations", p.done.min(total)),
        (0, _) => String::new(),
        (done, _) => format!("{done} evaluations"),
    };
    match (&p.note, counts.is_empty()) {
        (Some(note), true) => note.to_string(),
        (Some(note), false) => format!("{counts} · {note}"),
        (None, _) => counts,
    }
}

struct Captured {
    proposals: Vec<Proposal>,
    form: SimForm,
    rules: Rc<Vec<Rule>>,
}

struct Asked {
    token: u64,
    answers: u32,
    before: SimForm,
}

pub(super) struct Kept {
    pub(super) open: Signal<bool>,
    texts: RefCell<[Arc<str>; 6]>,
    rev: Signal<u32>,
    copied: Signal<Option<Arc<str>>>,
    run: Signal<Option<MutationId>>,
    captured: RefCell<Option<Captured>>,
    note: Signal<Arc<str>>,
    asked: RefCell<Option<Asked>>,
    asks: std::cell::Cell<u32>,
}

impl Kept {
    pub(super) fn new(w: &mut World, form: &SimForm) -> Kept {
        Kept {
            open: w.signal(false),
            texts: RefCell::new(form.texts.clone()),
            rev: w.signal(0),
            copied: w.signal(form.copied.clone()),
            run: w.signal(None),
            captured: RefCell::new(None),
            note: w.signal(Arc::<str>::from("")),
            asked: RefCell::new(None),
            asks: std::cell::Cell::new(0),
        }
    }

    pub(super) fn form(&self, w: &World) -> SimForm {
        SimForm {
            texts: self.texts.borrow().clone(),
            copied: w.peek(self.copied).flatten(),
        }
    }

    fn state(&self, w: &mut World) -> Option<(MutationId, RunState)> {
        let id = w.peek(self.run).flatten()?;
        w.untrack(|w| w.run_state(id)).map(|s| (id, s))
    }
}

pub(super) struct Ctx {
    pub(super) item: ItemId,
    pub(super) scope: ScopeId,
    pub(super) k: Rc<Castle>,
    pub(super) all: Memo<Rc<Vec<Rule>>>,
    open_simulation: EventName,
    limits_wanted: EventName,
    limits: EventName,
}

impl Ctx {
    pub(super) fn new(
        w: &mut World,
        item: ItemId,
        k: Rc<Castle>,
        all: Memo<Rc<Vec<Rule>>>,
    ) -> Rc<Ctx> {
        let scope = w.current_scope();
        Rc::new(Ctx {
            item,
            scope,
            k,
            all,
            open_simulation: w.rt.event_name(OPEN_SIMULATION),
            limits_wanted: w.rt.event_name(SIMULATION_LIMITS_WANTED),
            limits: w.rt.event_name(SIMULATION_LIMITS),
        })
    }
}

fn differs(w: &mut World, k: &Castle) -> bool {
    let _ = w.get(k.sim.rev);
    let copied = w.get(k.sim.copied);
    let now = super::proposals(w, k);
    let cap = k.sim.captured.borrow();
    cap.as_ref().is_some_and(|c| {
        c.proposals != now || c.form.copied != copied || c.form.texts != *k.sim.texts.borrow()
    })
}

pub(super) fn follow(w: &mut World, cx: &Rc<Ctx>) -> Memo<bool> {
    let c = cx.clone();
    let changed = w.memo(move |w| w.get(c.k.sim.run).is_some() && differs(w, &c.k));
    let c = cx.clone();
    w.effect(move |w| {
        if !w.read(changed) {
            return;
        }
        w.untrack(|w| {
            let Some((id, state)) = c.k.sim.state(w) else {
                return;
            };
            if state.running() {
                w.forget_run(id);
                w.set(c.k.sim.run, None);
                w.set(c.k.sim.note, Arc::from(CHANGED));
            }
        });
    });
    let c = cx.clone();
    w.memo(move |w| {
        if w.get(c.k.sim.run).is_none() {
            return false;
        }
        if w.read(changed) {
            return true;
        }
        let rules = w.read(c.all);
        c.k.sim
            .captured
            .borrow()
            .as_ref()
            .is_some_and(|x| !Rc::ptr_eq(&x.rules, &rules) && *x.rules != *rules)
    })
}

#[derive(Clone, PartialEq)]
enum Phase {
    Idle,
    Running,
    Stopping,
    Ended(RunState),
}

pub(super) fn button(w: &mut World, row: NodeIdx, k: &Rc<Castle>) {
    let k1 = k.clone();
    let b = super::button(w, row, "Simulation", move |w| {
        let open = w.peek(k1.sim.open).unwrap_or(false);
        w.set(k1.sim.open, !open);
    });
    let k2 = k.clone();
    w.effect(move |w| {
        let open = w.get(k2.sim.open);
        w.semantics(
            b,
            Semantics {
                role: Role::Button,
                name: Some("Simulation".into()),
                expanded: Some(open),
                ..Default::default()
            },
        );
    });
}

pub(super) fn panel(w: &mut World, parent: NodeIdx, cx: &Rc<Ctx>, stale: Memo<bool>) {
    let k = cx.k.clone();
    let frame = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .pad(14.0)
            .gap(12.0),
        Visual {
            border: look::LINE,
            border_colour: super::GRID,
            ..Visual::NONE
        },
    );
    crate::form::title(w, frame, "Simulate unsaved Rules");
    let texts = k.sim.texts.borrow().clone();
    let mut fields = [0 as NodeIdx; 6];
    for (i, caption) in CAPTIONS.iter().enumerate() {
        let line = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.0)).gap(4.0),
            Visual::NONE,
        );
        w.label(
            line,
            LayoutStyle::default(),
            look::text(look::SMALL, MUTED),
            caption,
        );
        let style = TextStyle {
            line_height: 1.0,
            ..look::text(super::EDITOR, INK)
        };
        let l = LayoutStyle::default()
            .w(Sizing::Fill(1.0))
            .max_w(640.0)
            .clip();
        let multi = i == INPUTS;
        let f = w.field(
            line,
            l,
            look::field_visual(),
            style,
            FieldBinding::Local,
            multi,
        );
        if multi {
            crate::form::editor_height(w, f, l, 3.0 * super::EDITOR, true);
        }
        w.semantics(
            f,
            Semantics {
                role: Role::TextInput,
                name: Some((*caption).into()),
                ..Default::default()
            },
        );
        if let Some(fs) = w.fields.get_mut(&f) {
            fs.field.max_chars = if multi {
                MAX_INPUTS_CHARS
            } else {
                MAX_LINE_CHARS
            };
        }
        w.set_field_text(f, &texts[i]);
        fields[i] = f;
        let k2 = k.clone();
        w.effect(move |w| {
            let t: Arc<str> = w.field_value(f).map(|(t, _)| t).unwrap_or_default();
            if k2.sim.texts.borrow()[i] != t {
                k2.sim.texts.borrow_mut()[i] = t;
                let rev = w.untrack(|w| w.peek(k2.sim.rev)).unwrap_or(0);
                w.untrack(|w| w.set(k2.sim.rev, rev.wrapping_add(1)));
            }
        });
    }
    let k3 = k.clone();
    let phase = w.memo(
        move |w| match w.get(k3.sim.run).and_then(|id| w.run_state(id)) {
            None => Phase::Idle,
            Some(RunState::Running(_)) => Phase::Running,
            Some(RunState::Stopping(_)) => Phase::Stopping,
            Some(ended) => Phase::Ended(ended),
        },
    );
    let row = look::row(w, frame, 8.0);
    let c = cx.clone();
    look::toggle(
        w,
        row,
        move |w| match w.read(phase) {
            Phase::Running => "Stop".into(),
            Phase::Stopping => STOPPING.into(),
            _ => RUN.into(),
        },
        move |w| run_or_stop(w, &c),
    );
    let c = cx.clone();
    look::button(w, row, "Use Simulation checks and limits", move |w| {
        ask_limits(w, &c)
    });
    let c = cx.clone();
    look::button(w, row, "Open Simulation", move |w| {
        w.emit(c.scope, c.open_simulation, Rc::new(c.item))
    });
    look::paragraph(w, frame, look::SMALL, MUTED, NOTE);
    let k4 = k.clone();
    let status = w.bound_label(
        frame,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SMALL, INK),
        move |w| {
            let note = w.get(k4.sim.note);
            if !note.is_empty() {
                return note;
            }
            match w.read(phase) {
                Phase::Running => RUNNING.into(),
                Phase::Stopping => STOPPING.into(),
                Phase::Idle | Phase::Ended(_) => "".into(),
            }
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("Simulation status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let progress = look::row(w, frame, 8.0);
    let k5 = k.clone();
    w.effect(move |w| {
        if !matches!(w.read(phase), Phase::Running | Phase::Stopping) {
            return;
        }
        let k = k5.clone();
        w.untrack(|w| progress_row(w, progress, &k));
    });
    let out = look::column(w, frame, 2.0);
    w.effect(move |w| {
        let Phase::Ended(state) = w.read(phase) else {
            return;
        };
        let earlier = w.read(stale);
        w.untrack(|w| result_rows(w, out, &state, earlier));
    });
    let c = cx.clone();
    w.listen(cx.limits, move |w, msg| {
        if let Some(text) = msg.payload.downcast_ref::<Arc<str>>() {
            limits_answer(w, &c, &fields, text);
        }
    });
}

fn progress_row(w: &mut World, row: NodeIdx, k: &Rc<Castle>) {
    let track = w.node(
        row,
        NodeKind::Box,
        LayoutStyle::row().fixed(BAR, 6.0),
        Visual::NONE,
    );
    let fill = w.node(
        track,
        NodeKind::Box,
        LayoutStyle::default().fixed(0.0, 6.0),
        Visual {
            fill: look::ACCENT,
            radius: 3.0,
            ..Visual::NONE
        },
    );
    let k1 = k.clone();
    w.effect(move |w| {
        let share = w
            .get(k1.sim.run)
            .and_then(|id| w.run_state(id))
            .and_then(|s| s.progress().and_then(Progress::fraction));
        w.set_visual(
            track,
            if share.is_some() {
                Visual {
                    fill: look::TRACK,
                    radius: 3.0,
                    ..Visual::NONE
                }
            } else {
                Visual::NONE
            },
        );
        w.set_layout(
            fill,
            LayoutStyle::default().fixed(BAR * share.unwrap_or(0.0), 6.0),
        );
    });
    let k2 = k.clone();
    look::value_label(
        w,
        row,
        LayoutStyle::default(),
        look::SMALL,
        MUTED,
        "Simulation progress",
        move |w| {
            w.get(k2.sim.run)
                .and_then(|id| w.run_state(id))
                .and_then(|s| s.progress().map(progress_text))
                .unwrap_or_default()
                .into()
        },
    );
}

fn result_rows(w: &mut World, out: NodeIdx, state: &RunState, earlier: bool) {
    let report = state.reply().and_then(|r| r.get::<SimReport>());
    let prefix = |line: String, r: &SimReport| {
        if earlier || !r.current {
            format!("{EARLIER}{line}")
        } else {
            line
        }
    };
    let first = match (state, report) {
        (RunState::Done(_) | RunState::Stopped(_), Some(r)) => prefix(headline(r), r),
        (RunState::Done(_), None) => NO_REPORT.to_string(),
        (RunState::Failed(reason), _) => plain(reason).to_string(),
        _ => STOPPED.to_string(),
    };
    let head = w.label(
        out,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::SMALL, INK),
        &first,
    );
    w.semantics(
        head,
        Semantics {
            role: Role::Label,
            name: Some("Simulation result".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    for line in report.map(details).unwrap_or_default() {
        look::paragraph(w, out, look::SMALL, INK, &line);
    }
}

fn run_or_stop(w: &mut World, cx: &Rc<Ctx>) {
    let k = &cx.k;
    match k.sim.state(w) {
        Some((id, RunState::Running(_))) => return w.stop(id),
        Some((_, RunState::Stopping(_))) => return,
        _ => {}
    }
    let form = k.sim.form(w);
    let proposals = w.untrack(|w| super::proposals(w, k));
    let request = match form.request(proposals.clone()) {
        Ok(r) => r,
        Err(why) => return w.set(k.sim.note, Arc::from(why)),
    };
    if let Some(old) = w.peek(k.sim.run).flatten() {
        w.forget_run(old);
    }
    let id = w.run(Some(cx.item), None, &LifeRun::Simulate(request).spec());
    let rules = w.untrack(|w| w.read(cx.all));
    *k.sim.captured.borrow_mut() = Some(Captured {
        proposals,
        form,
        rules,
    });
    w.set(k.sim.run, Some(id));
    w.set(k.sim.note, Arc::from(""));
    let c = cx.clone();
    w.on_run_end(id, move |w, state| {
        if !w.rt_ref().signal_alive(c.k.sim.run.id) {
            return;
        }
        let RunState::Done(Some(reply)) = state else {
            return;
        };
        let Some(r) = reply.get::<SimReport>() else {
            return;
        };
        let rules = w.untrack(|w| w.read(c.all));
        let same_rules =
            c.k.sim
                .captured
                .borrow()
                .as_ref()
                .is_some_and(|x| Rc::ptr_eq(&x.rules, &rules) || *x.rules == *rules);
        let earlier = !same_rules || w.untrack(|w| differs(w, &c.k));
        if !earlier
            && r.current
            && r.stop == SimStop::End
            && r.failure.is_none()
            && !r.incomplete
            && r.unsupported.is_empty()
        {
            w.report_operation(c.item, OP_SIMULATE);
        }
    });
}

fn ask_limits(w: &mut World, cx: &Rc<Ctx>) {
    let k = &cx.k;
    let n = k.sim.asks.get().wrapping_add(1);
    k.sim.asks.set(n);
    let token = (u64::from(cx.item) << 32) | u64::from(n);
    *k.sim.asked.borrow_mut() = Some(Asked {
        token,
        answers: 0,
        before: k.sim.form(w),
    });
    w.set(k.sim.note, Arc::from(NO_SIMULATION_CASTLE));
    w.emit(cx.scope, cx.limits_wanted, Rc::new(token));
}

fn limits_answer(w: &mut World, cx: &Rc<Ctx>, fields: &[NodeIdx; 6], text: &str) {
    let k = &cx.k;
    let Ok(v) = serde_json::from_str::<J>(text) else {
        return;
    };
    let (form, note) = {
        let mut asked = k.sim.asked.borrow_mut();
        let Some(a) = asked
            .as_mut()
            .filter(|a| v.get("for").and_then(J::as_u64) == Some(a.token))
        else {
            return;
        };
        a.answers += 1;
        if a.answers > 1 {
            (a.before.clone(), Arc::<str>::from(NO_SIMULATION_CASTLE))
        } else if let Some(error) = v.get("error").and_then(J::as_str) {
            (a.before.clone(), Arc::from(error))
        } else {
            let number = |key: &str| v.get(key).and_then(J::as_u64).map(|n| n.to_string());
            let mut form = a.before.clone();
            form.texts[0] =
                number("span_ms").map_or_else(|| form.texts[0].clone(), |s| Arc::from(s.as_str()));
            form.texts[1] = number("evaluations")
                .map_or_else(|| form.texts[1].clone(), |s| Arc::from(s.as_str()));
            form.texts[2] = number("wall_ms").unwrap_or_default().into();
            let kept: serde_json::Map<String, J> = [
                "checks",
                "checks_start_ms",
                "checking",
                "steps",
                "evidence_bytes",
            ]
            .iter()
            .filter_map(|key| {
                v.get(*key)
                    .filter(|x| !x.is_null())
                    .map(|x| ((*key).to_string(), x.clone()))
            })
            .collect();
            form.copied = Some(json!(kept).to_string().into());
            (form, Arc::from(LIMITS_COPIED))
        }
    };
    for i in 0..3 {
        if w.field_text(fields[i]) != Some(&*form.texts[i]) {
            w.set_field_text(fields[i], &form.texts[i]);
        }
    }
    w.set(k.sim.copied, form.copied);
    w.set(k.sim.note, note);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::{SimCycle, SimFailure};

    fn rule() -> Vec<Proposal> {
        vec![Proposal {
            rule: None,
            revision: None,
            name: "Meet a practice Need".into(),
            slug: "practice-rule".into(),
            condition: "@instinct-note".into(),
            threshold: "<0".into(),
            consequence: "@instinct-note = 0".into(),
        }]
    }

    #[test]
    fn spans_are_whole_numbers_with_a_unit() {
        assert_eq!(span_ms("1d"), Some(86_400_000));
        assert_eq!(span_ms(" 100y "), Some(3_153_600_000_000));
        assert_eq!(span_ms("1m"), Some(60_000));
        assert_eq!(span_ms("500ms"), Some(500));
        assert_eq!(span_ms("2w"), Some(1_209_600_000));
        assert_eq!(span_ms("3h"), Some(10_800_000));
        assert_eq!(span_ms("7s"), Some(7_000));
        assert_eq!(span_ms("250"), Some(250));
        assert_eq!(span_ms("1.5d"), None);
        assert_eq!(span_ms("soon"), None);
        assert_eq!(span_ms("999999999999y"), None, "too large to hold");
    }

    #[test]
    fn the_form_makes_its_request_or_says_why_not() {
        let form = SimForm::default();
        let r = form.request(rule()).expect("the defaults run");
        assert_eq!(
            (r.span_ms, r.evaluations, r.wall_ms),
            (86_400_000, 100_000, Some(60_000))
        );
        assert_eq!(
            (r.records.len(), &*r.inputs, r.saved_checks, r.copied),
            (0, "[]", None, None)
        );
        let with = |i: usize, text: &str| {
            let mut f = SimForm::default();
            f.texts[i] = text.into();
            f.request(rule())
        };
        assert_eq!(
            form.request(Vec::new()),
            Err(BOUNDS_REFUSAL.into()),
            "K89: no rule open"
        );
        assert_eq!(with(0, "a while"), Err(SPAN_REFUSAL.into()));
        assert_eq!(with(1, "many"), Err(NUMBER_REFUSAL.into()));
        assert_eq!(with(2, "1.5h"), Err(SPAN_REFUSAL.into()));
        assert_eq!(
            with(2, "").map(|r| r.wall_ms),
            Ok(None),
            "an empty real span: no limit"
        );
        assert!(with(4, "[").is_err_and(|e| e.starts_with("Invalid controlled inputs: ")));
        assert_eq!(
            with(4, "{}"),
            Err("Invalid controlled inputs: expected a list of inputs".into())
        );
        assert_eq!(with(1, "0"), Err(LIMITS_REFUSAL.into()));
        assert_eq!(with(1, "10000001"), Err(LIMITS_REFUSAL.into()));
        assert_eq!(
            with(2, "13h"),
            Err(LIMITS_REFUSAL.into()),
            "at most 12 h of real time"
        );
        assert_eq!(
            with(
                4,
                r#"[{"kind":"occurrence","after_ms":86400001,"proposal":0}]"#
            ),
            Err(LIMITS_REFUSAL.into()),
            "an input after the span"
        );
        let r = with(3, " @savings, rent ,, ").expect("records");
        assert_eq!(
            r.records,
            vec![Arc::<str>::from("savings"), Arc::from("rent")],
            "K88: a leading @ dropped"
        );
        let r = with(4, "[ {\"kind\": \"quantity\", \"after_ms\": 0, \"record\": \"x\", \"value\": {\"scale\": 0, \"value\": \"-2\"}} ]").expect("inputs");
        assert_eq!(
            &*r.inputs,
            r#"[{"kind":"quantity","after_ms":0,"record":"x","value":{"scale":0,"value":"-2"}}]"#,
            "compact"
        );
        assert_eq!(
            with(5, " checks-1 ").map(|r| r.saved_checks),
            Ok(Some("checks-1".into()))
        );
    }

    #[test]
    fn a_report_reads_as_the_product_writes_it() {
        let mut r = SimReport {
            stop: SimStop::End,
            stopped_at_ms: 1_795_860_000_000,
            evaluations: 12,
            incomplete: false,
            current: true,
            values: vec![
                SimValue::Quantity {
                    name: "Savings".into(),
                    value: Some("40".into()),
                },
                SimValue::Quantity {
                    name: "r_9".into(),
                    value: None,
                },
                SimValue::Transfer {
                    name: "Rent share".into(),
                    revision: 3,
                    active: true,
                    published: false,
                    ready: true,
                    levels: vec![("Ana".into(), 2), ("Bo".into(), 0)],
                },
            ],
            failure: Some(SimFailure {
                check: "Never negative".into(),
                at_ms: 3_600_000,
                witness: SimWitness::Quantity {
                    record: "Savings".into(),
                    expected: "0".into(),
                    found: "-5".into(),
                },
            }),
            cycles: vec![
                SimCycle {
                    kind: SimCycleKind::Feedback,
                    rules: vec!["Pay".into(), "Rent".into()],
                },
                SimCycle {
                    kind: SimCycleKind::Recurring,
                    rules: vec!["Pay".into()],
                },
            ],
            unsupported: vec!["A resulting action failed".into()],
        };
        assert_eq!(
            headline(&r),
            "Reached the chosen end at 2026-11-28 10:00:00 UTC · 12 evaluations"
        );
        assert_eq!(
            details(&r),
            [
                "Savings = 40",
                "r_9 = Unavailable",
                "Rent share · revision 3 · active · unpublished · ready · Ana level 2, Bo level 0",
                "First broken restriction: Never negative at 3600000 · Savings: expected 0, found -5",
                "Feedback cycle: Pay → Rent",
                "Recurring sequence: Pay",
                "A resulting action failed",
            ]
        );
        r.stop = SimStop::Evaluations;
        r.incomplete = true;
        assert_eq!(
            headline(&r),
            "Reached the Rule evaluation limit at 2026-11-28 10:00:00 UTC · 12 evaluations · incomplete coverage"
        );
        r.failure = Some(SimFailure {
            check: "c1".into(),
            at_ms: 5,
            witness: SimWitness::RefusedRule { rule: "Pay".into() },
        });
        assert!(
            details(&r)
                .contains(&"First broken restriction: c1 at 5 · Pay was refused".to_string())
        );
    }

    #[test]
    fn progress_reads_as_counts_and_the_runs_note() {
        let p = |done, total, note: Option<&str>| Progress {
            done,
            total,
            note: note.map(Arc::from),
            partial: None,
        };
        assert_eq!(progress_text(&p(0, 0, None)), "");
        assert_eq!(progress_text(&p(30, 100, None)), "30 of 100 evaluations");
        assert_eq!(progress_text(&p(30, 0, None)), "30 evaluations");
        assert_eq!(
            progress_text(&p(30, 100, Some("day 12"))),
            "30 of 100 evaluations · day 12"
        );
        assert_eq!(
            progress_text(&p(0, 0, Some("copying the Cell's data"))),
            "copying the Cell's data"
        );
    }
}
