use super::Ctx;
use crate::actions::LifeAction;
use crate::civil::{self, SECOND};
use crate::clock::Clock;
use crate::queries::{self, LifeQuery};
use lince_content::bus::{RecordId, SubDemand, SubId, Value};
use lince_content::reactive::{Host, RtExt, Signal};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::icon::{self, Icon};
use lince_controls::look::{self, ACCENT, INK, MUTED};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

pub const MAX_LOGS: usize = 4096;
pub const OP_START: &str = "start the stopwatch";
pub const OP_STOP: &str = "stop the stopwatch";
pub const MAX_TIMESTAMP_BYTES: usize = 64;
pub const MAX_ID_BYTES: usize = 160;
pub const STANDALONE_REFUSAL: &str =
    "Use timestamps with a timezone, an end after the start, and at most one running entry.";
const TIP: &str =
    "Timestamp with timezone, e.g. 2026-09-19T09:00:00-03:00. Enter or leave the entry to save.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interval {
    pub id: Arc<str>,
    pub start: Arc<str>,
    pub end: Option<Arc<str>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimerDef {
    pub reference: Arc<str>,
    pub logs: Vec<Interval>,
}

pub fn parse_logs(json: &str) -> Vec<Interval> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(json)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|v| {
            let id = v.get("id")?.as_str()?;
            let s = |k: &str| v.get(k).and_then(serde_json::Value::as_str).map(Arc::from);
            Some(Interval {
                id: id.into(),
                start: s("start").unwrap_or_else(|| Arc::from("")),
                end: s("end"),
            })
        })
        .collect()
}

fn instant(s: &str) -> Option<i64> {
    lince_controls::schedule::parse_instant(s).map(|(ms, _)| ms)
}

pub fn duration(i: &Interval, now: i64) -> i64 {
    let Some(start) = instant(&i.start) else {
        return 0;
    };
    let end = i.end.as_deref().and_then(instant).unwrap_or(now);
    (end - start).max(0)
}

pub fn running(i: &Interval) -> bool {
    i.end.as_deref().is_none_or(|e| instant(e).is_none())
}

pub fn total(logs: &[Interval], now: i64) -> i64 {
    logs.iter().map(|i| duration(i, now)).sum()
}

pub fn hms(ms: i64) -> String {
    let s = ms.max(0) / SECOND;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

pub fn valid(logs: &[Interval]) -> bool {
    let mut ids: Vec<&str> = logs.iter().map(|i| &*i.id).collect();
    ids.sort_unstable();
    let unique = ids.windows(2).all(|w| w[0] != w[1]);
    let bytes: usize = logs
        .iter()
        .map(|i| i.id.len() + i.start.len() + i.end.as_deref().map_or(0, str::len))
        .sum();
    unique
        && logs.len() <= MAX_LOGS
        && bytes <= 1 << 20
        && logs.iter().filter(|i| i.end.is_none()).count() <= 1
        && logs.iter().all(|i| {
            i.id.starts_with("work.log:")
                && i.id.len() <= MAX_ID_BYTES
                && i.start.len() <= MAX_TIMESTAMP_BYTES
                && instant(&i.start).is_some()
                && i.end.as_deref().is_none_or(|e| {
                    e.len() <= MAX_TIMESTAMP_BYTES
                        && instant(e).is_some_and(|e| instant(&i.start).is_some_and(|s| e >= s))
                })
        })
}

pub fn timestamp(ms: i64, offset_ms: i64) -> String {
    let local = ms + offset_ms;
    let (y, mo, d) = civil::civil_from_days(local.div_euclid(civil::DAY));
    let (h, mi, s) = civil::hms(ms, offset_ms);
    let o = offset_ms / 60_000;
    let zone = if o == 0 {
        "Z".to_string()
    } else {
        format!(
            "{}{:02}:{:02}",
            if o < 0 { '-' } else { '+' },
            o.abs() / 60,
            o.abs() % 60
        )
    };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}{zone}")
}

pub(crate) struct Kept {
    pub sub: SubId,
    pub reference: Signal<Arc<str>>,
    pub local: Signal<Rc<Vec<Interval>>>,
    pub status: Signal<Arc<str>>,
    pub pending: Signal<Option<bool>>,
    pub ref_text: RefCell<Arc<str>>,
    seq: Cell<u64>,
}

impl Kept {
    pub fn new(w: &mut World, sub: SubId, def: &TimerDef) -> Rc<Kept> {
        Rc::new(Kept {
            sub,
            reference: w.signal(def.reference.clone()),
            local: w.signal(Rc::new(def.logs.clone())),
            status: w.signal(Arc::<str>::from("")),
            pending: w.signal(None),
            ref_text: RefCell::new(def.reference.clone()),
            seq: Cell::new(0),
        })
    }

    pub fn settings(&self, w: &World) -> TimerDef {
        TimerDef {
            reference: w.peek(self.reference).unwrap_or_default(),
            logs: w.peek(self.local).map(|l| (*l).clone()).unwrap_or_default(),
        }
    }

    fn next_id(&self, now: i64) -> Arc<str> {
        self.seq.set(self.seq.get() + 1);
        format!("work.log:{now}-{}", self.seq.get()).into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Standalone,
    Loading,
    Missing,
    Record(RecordId),
}

fn log_field(w: &World) -> Option<lince_content::bus::FieldId> {
    w.schema.id("work_logs")
}

fn record_logs(w: &mut World, record: RecordId) -> Vec<Interval> {
    match log_field(w).map(|f| w.cell(record, f)) {
        Some(Value::Text(t)) => parse_logs(&t),
        _ => Vec::new(),
    }
}

pub(crate) fn tab(w: &mut World, parent: NodeIdx, cx: &Rc<Ctx>) {
    let k = cx.k.timer.clone();
    let col = look::column(w, parent, 8.0);
    let initial = k.ref_text.borrow().clone();
    let field = look::field(w, col, "Stopwatch Record · optional", &initial, 1024);
    look::tip(
        w,
        field,
        "Optional Record slug or identity. Leave blank for a standalone stopwatch.",
        false,
    );
    let item = cx.item;
    let k1 = k.clone();
    w.effect(move |w| {
        let text: Arc<str> = w.field_value(field).map(|(t, _)| t).unwrap_or_default();
        let r = queries::reference(&text);
        w.untrack(|w| {
            w.set(k1.reference, Arc::from(r));
            if !r.is_empty() {
                let fields: Vec<_> = ["head", "work_logs", "spent_seconds", "running_since"]
                    .iter()
                    .filter_map(|f| w.schema.id(f))
                    .collect();
                let q = LifeQuery::WorkLog {
                    reference: r.into(),
                }
                .to_query();
                w.open_query(
                    item,
                    k1.sub,
                    q,
                    SubDemand {
                        live: true,
                        window: 0..u32::MAX,
                        fields: fields.into(),
                        keys_only: false,
                    },
                );
            }
        });
    });
    let k2 = k.clone();
    w.on_cleanup(move |w| {
        *k2.ref_text.borrow_mut() = w.field_text(field).map(Arc::from).unwrap_or_default();
    });
    let k3 = k.clone();
    let target = w.memo(move |w| {
        if w.get(k3.reference).is_empty() {
            return Target::Standalone;
        }
        let keys = w.sub_keys(k3.sub);
        let Some(s) = w.store.subs.get(&k3.sub) else {
            return Target::Loading;
        };
        if s.rev == 0 {
            return Target::Loading;
        }
        match keys.first() {
            Some(key) => Target::Record(s.records.get(key).copied().unwrap_or(*key)),
            None => Target::Missing,
        }
    });
    body(
        w,
        col,
        k,
        cx.clock.clone(),
        cx.offset,
        target,
        Parts {
            top: true,
            list: true,
        },
    );
}

#[derive(Clone, Copy)]
struct Parts {
    top: bool,
    list: bool,
}

fn body(
    w: &mut World,
    col: NodeIdx,
    k: Rc<Kept>,
    clock: Rc<Clock>,
    offset: lince_content::reactive::Memo<Option<i64>>,
    target: lince_content::reactive::Memo<Target>,
    parts: Parts,
) {
    let k0 = k.clone();
    let logs = w.memo(move |w| -> Rc<Vec<Interval>> {
        match w.read(target) {
            Target::Standalone => w.get(k0.local),
            Target::Record(r) => Rc::new(record_logs(w, r)),
            _ => Rc::new(Vec::new()),
        }
    });
    let is_running = w.memo(move |w| w.read(logs).iter().any(running));
    if parts.list && !parts.top {
        return intervals(w, col, k, clock, offset, target, logs);
    }
    let c1 = clock.clone();
    let total = w.bound_label(
        col,
        LayoutStyle::default(),
        look::text(24.0, INK),
        move |w| {
            let l = w.read(logs);
            let now = if l.iter().any(running) {
                c1.second(w) * SECOND
            } else {
                c1.now_ms()
            };
            format!("Total {}", hms(total(&l, now))).into()
        },
    );
    w.semantics(
        total,
        Semantics {
            role: Role::Label,
            name: Some("Total".into()),
            ..Default::default()
        },
    );
    let k1 = k.clone();
    let (k2, c2) = (k.clone(), clock.clone());
    let button = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::row()
            .fixed(112.0, 32.0)
            .align(Align::Centre, Align::Centre),
        Visual {
            radius: 0.0,
            ..look::button_visual()
        },
    );
    w.bound_label(
        button,
        LayoutStyle::default(),
        look::text(look::LEAD, INK),
        move |w| {
            let shown = w.get(k1.pending).unwrap_or_else(|| w.read(is_running));
            if shown {
                look::tr(look::Tr::Pause).into()
            } else {
                look::tr(look::Tr::Start).into()
            }
        },
    );
    look::make_button(w, button, Some("Start".into()), move |w| {
        let off = w.untrack(|w| w.read(offset)).unwrap_or(0);
        let (t, l) = w.untrack(|w| (w.read(target), w.read(logs)));
        let item = w.rows.item[col as usize];
        start_or_pause(w, &k2, &c2, off, t, l, item);
    });
    let k3 = k.clone();
    let status = w.bound_label(
        col,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        look::text(look::STATUS, MUTED),
        move |w| {
            let msg = w.get(k3.status);
            if !msg.is_empty() {
                return msg;
            }
            match w.read(target) {
                Target::Standalone => "Standalone stopwatch".into(),
                Target::Loading => "Loading Record".into(),
                Target::Missing => {
                    "Record not found; clear its reference for standalone timing".into()
                }
                Target::Record(_) => "Record work log".into(),
            }
        },
    );
    w.semantics(
        status,
        Semantics {
            role: Role::Label,
            name: Some("stopwatch status".into()),
            live: Some(Live::Polite),
            ..Default::default()
        },
    );
    let k4 = k.clone();
    w.effect(move |w| {
        let _ = w.read(target);
        w.untrack(|w| w.set(k4.status, Arc::from("")));
    });
    if !parts.list {
        return;
    }
    let k5 = k.clone();
    let c5 = clock.clone();
    w.effect(move |w| {
        let t = w.read(target);
        if matches!(t, Target::Loading | Target::Missing) {
            return;
        }
        let (k5, c5) = (k5.clone(), c5.clone());
        w.untrack(|w| intervals(w, col, k5, c5, offset, target, logs));
    });
}

fn ordered(l: &[Interval]) -> Vec<Interval> {
    let mut v = l.to_vec();
    v.sort_by(|a, b| {
        running(b)
            .cmp(&running(a))
            .then_with(|| instant(&b.start).cmp(&instant(&a.start)))
            .then_with(|| b.id.cmp(&a.id))
    });
    v
}

fn intervals(
    w: &mut World,
    col: NodeIdx,
    k: Rc<Kept>,
    clock: Rc<Clock>,
    offset: lince_content::reactive::Memo<Option<i64>>,
    target: lince_content::reactive::Memo<Target>,
    logs: lince_content::reactive::Memo<Rc<Vec<Interval>>>,
) {
    let rows = w.memo(move |w| Rc::new(ordered(&w.read(logs))));
    let (k1, c1) = (k.clone(), clock.clone());
    let build: lince_content::list::RowBuilder =
        Rc::new(move |w: &mut World, list: NodeIdx, index| {
            let row = w.owner_node(
                list,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .max_w(344.0)
                    .pad(6.0)
                    .gap(4.0),
                Visual {
                    border: 1.0,
                    border_colour: ACCENT,
                    radius: 4.0,
                    ..Visual::NONE
                },
            );
            let iv = w.memo(move |w| {
                let i = w.get(index) as usize;
                w.read(rows).get(i).cloned()
            });
            let head = look::wrap_row(w, row);
            let c = c1.clone();
            let d = w.bound_label(
                head,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::SMALL, INK),
                move |w| {
                    let Some(i) = w.read(iv) else {
                        return Arc::from("");
                    };
                    if instant(&i.start).is_none() {
                        return Arc::from("Current · 00:00:00");
                    }
                    let now = if running(&i) && i.end.is_none() {
                        c.second(w) * SECOND
                    } else {
                        c.now_ms()
                    };
                    if i.end.is_none() {
                        format!("Current · {}", hms(duration(&i, now))).into()
                    } else {
                        hms(duration(&i, now)).into()
                    }
                },
            );
            let _ = d;
            let k2 = k1.clone();
            look::button(w, head, "Delete this time entry", move |w| {
                if let Some(i) = w.untrack(|w| w.read(iv)) {
                    let t = w.untrack(|w| w.read(target));
                    delete(w, &k2, t, &i);
                }
            });
            for (name, is_end) in [("Start", false), ("End (blank while running)", true)] {
                let f = look::field(w, row, name, "", MAX_TIMESTAMP_BYTES);
                look::tip(w, f, TIP, false);
                let mut prior: Option<(Arc<str>, Arc<str>)> = None;
                w.effect(move |w| {
                    let Some(interval) = w.read(iv) else {
                        prior = None;
                        look::sync_field(w, f, "");
                        return;
                    };
                    let next = if is_end {
                        interval.end.unwrap_or_default()
                    } else {
                        interval.start
                    };
                    if !prior.as_ref().is_some_and(|(id, old)| {
                        *id == interval.id && w.field_text(f) != Some(old.as_ref())
                    }) {
                        look::sync_field(w, f, &next);
                    }
                    prior = Some((interval.id, next));
                });
                let k3 = k1.clone();
                let save = move |w: &mut World| {
                    let Some(i) = w.untrack(|w| w.read(iv)) else {
                        return;
                    };
                    let text = look::field_text(w, f);
                    let mut n = i.clone();
                    if is_end {
                        n.end = (!text.is_empty()).then(|| Arc::from(text.as_str()));
                    } else {
                        n.start = Arc::from(text.as_str());
                    }
                    if n != i {
                        let t = w.untrack(|w| w.read(target));
                        set(w, &k3, t, n, Some(i));
                    }
                };
                let save2 = save.clone();
                look::on_submit(w, f, save);
                let was = Rc::new(Cell::new(false));
                w.effect(move |w| {
                    let focused = w.focus_tracked() == Some(f);
                    if was.replace(focused) && !focused {
                        w.untrack(|w| save2(w));
                    }
                });
            }
            w.semantics(
                row,
                Semantics {
                    role: Role::ListItem,
                    ..Default::default()
                },
            );
            row
        });
    let list = w.list(
        col,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .h(Sizing::Fixed(240.0))
            .gap(6.0),
        Visual::NONE,
        lince_content::list::ListDef {
            count: 0,
            row_h: 2.0 * (look::SMALL * look::LINE_HEIGHT + look::BUTTON_MIN_H)
                + look::BUTTON_MIN_H
                + 6.0 * look::CASTLE_GAP,
            estimate: None,
        },
        build,
    );
    w.semantics(
        list,
        Semantics {
            role: Role::List,
            name: Some("time entries".into()),
            ..Default::default()
        },
    );
    w.effect(move |w| {
        let n = w.read(rows).len() as u32;
        w.set_list_count(list, n);
    });
    let boxed = w.node(
        col,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .max_w(344.0)
            .pad(6.0)
            .gap(4.0),
        Visual {
            border: 1.0,
            border_colour: look::BORDER,
            radius: 4.0,
            ..Visual::NONE
        },
    );
    look::label(w, boxed, look::SMALL, INK, "New entry");
    let start_f = look::field(w, boxed, "Start", "", MAX_TIMESTAMP_BYTES);
    let end_f = look::field(
        w,
        boxed,
        "End (blank while running)",
        "",
        MAX_TIMESTAMP_BYTES,
    );
    for f in [start_f, end_f] {
        look::tip(w, f, TIP, false);
        let (k6, c6) = (k.clone(), clock.clone());
        let add = move |w: &mut World| {
            let (s, e) = (look::field_text(w, start_f), look::field_text(w, end_f));
            if s.is_empty() {
                return;
            }
            let t = w.untrack(|w| w.read(target));
            let n = Interval {
                id: k6.next_id(c6.now_ms()),
                start: s.as_str().into(),
                end: (!e.is_empty()).then(|| Arc::from(e.as_str())),
            };
            if set(w, &k6, t, n, None) {
                w.set_field_text(start_f, "");
                w.set_field_text(end_f, "");
            }
        };
        let add2 = add.clone();
        look::on_submit(w, f, add);
        let was = Rc::new(Cell::new(false));
        w.effect(move |w| {
            let focused = w.focus_tracked() == Some(f);
            if was.replace(focused) && !focused {
                w.untrack(|w| add2(w));
            }
        });
    }
    let _ = offset;
}

fn set(w: &mut World, k: &Rc<Kept>, t: Target, n: Interval, old: Option<Interval>) -> bool {
    match t {
        Target::Standalone => {
            let mut l = w.peek(k.local).map(|l| (*l).clone()).unwrap_or_default();
            match old
                .as_ref()
                .and_then(|o| l.iter().position(|i| i.id == o.id))
            {
                Some(p) => l[p] = n,
                None => l.push(n),
            }
            if !valid(&l) {
                w.set(k.status, Arc::from(STANDALONE_REFUSAL));
                return false;
            }
            w.set(k.local, Rc::new(l));
            w.set(k.status, Arc::from("Saved locally"));
            true
        }
        Target::Record(r) => {
            let id = w.action(
                Some(r),
                &LifeAction::WorkLog {
                    id: n.id.clone(),
                    start: n.start.clone(),
                    end: n.end.clone(),
                }
                .json(),
            );
            w.set(k.status, Arc::from("Saving"));
            receipt(w, k, id);
            true
        }
        Target::Loading => {
            w.set(k.status, Arc::from("Wait for the selected Record to load"));
            false
        }
        Target::Missing => {
            w.set(
                k.status,
                Arc::from("Record not found; clear its reference to edit standalone time"),
            );
            false
        }
    }
}

fn delete(w: &mut World, k: &Rc<Kept>, t: Target, i: &Interval) {
    match t {
        Target::Standalone => {
            let mut l = w.peek(k.local).map(|l| (*l).clone()).unwrap_or_default();
            l.retain(|x| x.id != i.id);
            w.set(k.local, Rc::new(l));
            w.set(k.status, Arc::from("Saved locally"));
        }
        Target::Record(r) => {
            let id = w.action(
                Some(r),
                &LifeAction::DeleteWorkLog { id: i.id.clone() }.json(),
            );
            w.set(k.status, Arc::from("Saving"));
            receipt(w, k, id);
        }
        _ => {}
    }
}

fn receipt(w: &mut World, k: &Rc<Kept>, id: lince_content::bus::MutationId) {
    let k = k.clone();
    w.on_receipt(id, move |w, result| {
        if !w.rt_ref().signal_alive(k.status.id) {
            return;
        }
        match result {
            Ok(()) => w.set(k.status, Arc::from("Saved")),
            Err(reason) => w.set(k.status, reason),
        }
    });
}

fn start_or_pause(
    w: &mut World,
    k: &Rc<Kept>,
    clock: &Rc<Clock>,
    offset: i64,
    target: Target,
    logs: Rc<Vec<Interval>>,
    item: lince_content::vocab::ItemId,
) {
    let now = clock.now_ms();
    let on = logs.iter().any(running);
    let op = if on { OP_STOP } else { OP_START };
    match target {
        Target::Standalone => {
            let mut l = (*logs).clone();
            if on {
                for i in l.iter_mut().filter(|i| running(i)) {
                    let start = instant(&i.start).unwrap_or(now);
                    i.end = Some(timestamp(now.max(start), offset).into());
                }
            } else {
                l.push(Interval {
                    id: k.next_id(now),
                    start: timestamp(now, offset).into(),
                    end: None,
                });
            }
            if !valid(&l) {
                return w.set(k.status, Arc::from(STANDALONE_REFUSAL));
            }
            w.set(k.local, Rc::new(l));
            w.set(k.status, Arc::from("Saved locally"));
            w.report_operation(item, op);
        }
        Target::Loading => w.set(k.status, Arc::from("Wait for the selected Record to load")),
        Target::Missing => w.set(
            k.status,
            Arc::from("Record not found; clear its reference for standalone timing"),
        ),
        Target::Record(r) => {
            let id = w.action(Some(r), &LifeAction::Timer { running: !on }.json());
            w.set(k.pending, Some(!on));
            w.set(k.status, Arc::from("Saving"));
            let k = k.clone();
            w.on_receipt(id, move |w, result| {
                if !w.rt_ref().signal_alive(k.pending.id) {
                    return;
                }
                w.set(k.pending, None);
                match result {
                    Ok(()) => {
                        w.set(k.status, Arc::from("Saved"));
                        w.report_operation(item, op);
                    }
                    Err(reason) => w.set(k.status, reason),
                }
            });
        }
    }
}

pub fn field(clock: &Rc<Clock>, w: &mut World, parent: NodeIdx, record: RecordId) -> NodeIdx {
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.0))
            .max_w(280.0)
            .gap(4.0),
        Visual::NONE,
    );
    look::label(w, col, look::SMALL, INK, "Work timer");
    hosted(
        clock,
        w,
        col,
        record,
        Parts {
            top: true,
            list: false,
        },
    );
    col
}

pub fn logs(clock: &Rc<Clock>, w: &mut World, parent: NodeIdx, record: RecordId) -> NodeIdx {
    let col = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)).gap(6.0),
        Visual::NONE,
    );
    let k = Kept::new(w, 0, &TimerDef::default());
    let target = Target::Record(record);
    let logs = w.memo(move |w| Rc::new(record_logs(w, record)));
    let at = w.signal(0usize);
    let pager = look::row(w, col, 8.0);
    pager_button(w, pager, Icon::Previous, "Previous work log", at, logs, -1);
    w.bound_label(
        pager,
        LayoutStyle::default(),
        look::text(look::BODY, INK),
        move |w| {
            let n = w.read(logs).len();
            let i = w.get(at).min(n);
            if i == n {
                Arc::from("New work log")
            } else {
                Arc::from(format!("{} / {n}", i + 1))
            }
        },
    );
    pager_button(w, pager, Icon::Next, "Next work log", at, logs, 1);
    let mut fields = Vec::new();
    for (caption, tip) in [
        (
            "Start",
            "Timestamp with timezone, for example 2026-09-13T09:00:00-03:00",
        ),
        (
            "End",
            "Timestamp with timezone; blank keeps this log running",
        ),
    ] {
        let f = look::field(w, col, caption, "", MAX_TIMESTAMP_BYTES);
        look::tip(w, f, tip, false);
        fields.push(f);
    }
    let (start_f, end_f) = (fields[0], fields[1]);
    w.effect(move |w| {
        let l = w.read(logs);
        let i = w.get(at).min(l.len());
        let shown = l.get(i).cloned();
        w.untrack(|w| {
            look::sync_field(w, start_f, shown.as_ref().map_or("", |s| &*s.start));
            look::sync_field(
                w,
                end_f,
                shown.as_ref().and_then(|s| s.end.as_deref()).unwrap_or(""),
            );
        });
    });
    for f in [start_f, end_f] {
        let (k1, c1) = (k.clone(), clock.clone());
        let save = move |w: &mut World| {
            let (s, e) = (look::field_text(w, start_f), look::field_text(w, end_f));
            let l = w.untrack(|w| w.read(logs));
            let i = w.peek(at).unwrap_or(0).min(l.len());
            let end = (!e.is_empty()).then(|| Arc::from(e.as_str()));
            match l.get(i) {
                Some(old) => {
                    let n = Interval {
                        id: old.id.clone(),
                        start: s.as_str().into(),
                        end,
                    };
                    if n != *old {
                        set(w, &k1, target, n, Some(old.clone()));
                    }
                }
                None if !s.is_empty() => {
                    let n = Interval {
                        id: k1.next_id(c1.now_ms()),
                        start: s.as_str().into(),
                        end,
                    };
                    set(w, &k1, target, n, None);
                }
                None => {}
            }
        };
        let save2 = save.clone();
        look::on_submit(w, f, save);
        let was = Rc::new(Cell::new(false));
        w.effect(move |w| {
            let focused = w.focus_tracked() == Some(f);
            if was.replace(focused) && !focused {
                w.untrack(|w| save2(w));
            }
        });
    }
    let row = look::row(w, col, 8.0);
    let k2 = k.clone();
    icon::icon_button(
        w,
        row,
        Icon::Delete,
        "Remove the selected work log",
        move |w| {
            let l = w.untrack(|w| w.read(logs));
            if let Some(i) = l.get(w.peek(at).unwrap_or(0)) {
                delete(w, &k2, target, i);
            }
        },
    );
    let k3 = k.clone();
    w.effect(move |w| {
        let said = w.get(k3.status);
        if said.is_empty() {
            return;
        }
        w.untrack(|w| {
            let status = w.label(
                col,
                LayoutStyle::default().w(Sizing::Fill(1.0)),
                look::text(look::STATUS, MUTED),
                &said,
            );
            w.semantics(
                status,
                Semantics {
                    role: Role::Label,
                    name: Some("work log status".into()),
                    live: Some(Live::Polite),
                    ..Default::default()
                },
            );
        });
    });
    col
}

fn pager_button(
    w: &mut World,
    parent: NodeIdx,
    glyph: Icon,
    name: &str,
    at: Signal<usize>,
    logs: lince_content::reactive::Memo<Rc<Vec<Interval>>>,
    step: isize,
) {
    icon::icon_button(w, parent, glyph, name, move |w| {
        let n = w.untrack(|w| w.read(logs)).len();
        let i = w.peek(at).unwrap_or(0).min(n) as isize + step;
        w.set(at, i.clamp(0, n as isize) as usize);
    });
}

fn hosted(clock: &Rc<Clock>, w: &mut World, col: NodeIdx, record: RecordId, parts: Parts) {
    let k = Kept::new(w, 0, &TimerDef::default());
    let target = w.memo(move |_| Target::Record(record));
    let offset = w.memo(|_| Some(0));
    body(w, col, k, clock.clone(), offset, target, parts);
}
