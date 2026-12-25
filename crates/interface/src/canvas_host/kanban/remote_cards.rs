use lince_components::card;
use lince_content::{
    bus::{
        Body, CellRoute, Envelope, FieldId, MutationId, MutationOk, Patch, Receipt, RecordId,
        RemoteOp, Request, Row, Snapshot, SubId, Value,
    },
    jobs::Poster,
    place::{SpawnMode, SpawnRow},
    reactive::{RtExt, ScopeId},
    runs::RunState,
    style::{LayoutStyle, Sizing},
    vocab::ItemId,
    world::{Builder, TimerId, World},
};
use lince_controls::look;
use lince_sync::{self as ui, workspace::Command};
use serde_json::Value as Json;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::{Rc, Weak},
    sync::Arc,
};

const EDITABLE: [&str; 7] = [
    "head",
    "body",
    "slug",
    "quantity",
    "start_date",
    "due_date",
    "estimate_min",
];
const LINKS: [&str; 8] = [
    "uid",
    "source_record",
    "parents",
    "linguas",
    "transcript",
    "mentions",
    "links",
    "assignees",
];
const PAUSE_NS: u64 = 500_000_000;
const REPUBLISH_NS: u64 = 3_000_000_000;
const NOT_HERE: &str = "Not available for a Record of another Organ";

struct Remote {
    owner: ItemId,
    host: String,
    lease: String,
    uid: String,
    row: Json,
    shown: bool,
}
#[derive(Default)]
struct Edit {
    timer: Option<TimerId>,
    through: u64,
    done: u64,
    flight: bool,
    awaiting: bool,
}

#[derive(Default)]
struct Mirror {
    records: RefCell<HashMap<RecordId, Remote>>,
    edits: RefCell<HashMap<(RecordId, FieldId), Edit>>,
    queue: RefCell<Vec<Request>>,
    rev: Cell<u64>,
    route: RefCell<Option<Rc<CellRoute>>>,
    effects: RefCell<HashMap<RecordId, lince_content::reactive::Signal<crate::effects::Held>>>,
    askers: RefCell<HashMap<RecordId, ItemId>>,
    follows: RefCell<HashMap<(RecordId, ItemId), MutationId>>,
    views: RefCell<HashMap<SubId, (RecordId, Arc<[FieldId]>, Option<bool>)>>,
    details: RefCell<HashMap<SubId, (ScopeId, Option<Json>)>>,
    extensions: RefCell<HashMap<SubId, Option<ScopeId>>>,
    ids: RefCell<Option<Rc<crate::canvas_host::balloon::LocalIds>>>,
}

fn saves_effect(action: &str) -> bool {
    serde_json::from_str::<Json>(action).is_ok_and(|a| a["action"] == "save-effect")
}

pub(crate) fn effect(
    w: &mut World,
    record: RecordId,
    asker: Option<ItemId>,
) -> Option<crate::effects::Held> {
    let published = w
        .ext::<Mirror>()
        .is_some_and(|m| m.records.borrow().contains_key(&record));
    let m = if published {
        w.ext::<Mirror>()?
    } else {
        organ_record(w, record)?;
        let m = mirror(w);
        if let Some(a) = asker {
            m.askers.borrow_mut().entry(record).or_insert(a);
        }
        if !m.askers.borrow().contains_key(&record) {
            return None;
        }
        m
    };
    let known = m.effects.borrow().get(&record).copied();
    let held = match known {
        Some(s) => s,
        None => {
            let root = w.rt.root();
            let scope = w.new_scope_in(root);
            let s = w.within(scope, |w| w.signal(crate::effects::Held::Waiting));
            m.effects.borrow_mut().insert(record, s);
            s
        }
    };
    let reader = asker.or_else(|| {
        let read = m.follows.borrow().keys().any(|(r, _)| *r == record);
        if read {
            None
        } else {
            m.records.borrow().get(&record).map(|r| r.owner)
        }
    });
    if let Some(reader) = reader {
        w.untrack(|w| follow_effect(w, &m, record, reader));
    }
    Some(w.get(held))
}

pub(crate) fn effect_saved(w: &mut World, record: RecordId) {
    let Some(m) = w.ext::<Mirror>() else { return };
    let readers: Vec<ItemId> = m
        .follows
        .borrow()
        .keys()
        .filter(|(r, _)| *r == record)
        .map(|(_, i)| *i)
        .collect();
    for reader in readers {
        if w.items.contains_key(&reader) {
            follow_effect(w, &m, record, reader);
        }
    }
}

fn organ_record(w: &World, record: RecordId) -> Option<(String, String)> {
    let ids = w.ext::<crate::canvas_host::balloon::LocalIds>()?;
    let ids = ids
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = ids.source(record)?.strip_prefix("organ/")?.to_owned();
    Some((host, ids.uid(record)?.to_string()))
}

fn organ_of(w: &World, m: &Mirror, record: RecordId) -> Option<(String, String)> {
    let published = m
        .records
        .borrow()
        .get(&record)
        .map(|r| (r.host.clone(), r.uid.clone()));
    published.or_else(|| organ_record(w, record))
}

fn held_of(rows: &Json) -> crate::effects::Held {
    let row = rows
        .as_array()
        .and_then(|rows| rows.first())
        .cloned()
        .unwrap_or_default();
    let quantity = match &row["quantity"] {
        Json::Null => None,
        Json::String(s) => Some(Arc::from(s.as_str())),
        q => Some(Arc::from(q.to_string())),
    };
    match &row["extension"] {
        Json::Null => crate::effects::Held::Absent,
        Json::String(text) => crate::effects::Held::Effect {
            extension: Arc::from(text.as_str()),
            quantity,
        },
        ext => crate::effects::Held::Effect {
            extension: Arc::from(ext.to_string()),
            quantity,
        },
    }
}

fn follow_effect(w: &mut World, m: &Rc<Mirror>, record: RecordId, reader: ItemId) {
    let following = m.follows.borrow().get(&(record, reader)).copied();
    if following.is_some_and(|id| w.run_state(id).is_some_and(|s| s.running())) {
        return;
    }
    let (Some((host, uid)), Some(signal)) = (
        organ_of(w, m, record),
        m.effects.borrow().get(&record).copied(),
    ) else {
        return;
    };
    let query = serde_json::json!({"source":"record","where":[{"uid_eq":uid}],"fields":["uid","quantity","extension"],"include":{"extension":{"namespace":nucleus::shader_effect::NAMESPACE}},"limit":1});
    let unreadable = move |w: &mut World| {
        if w.rt.signal_alive(signal.id) && w.peek(signal) == Some(crate::effects::Held::Waiting) {
            w.set(
                signal,
                crate::effects::Held::Effect {
                    extension: Arc::from(""),
                    quantity: None,
                },
            );
        }
    };
    let Some(host_ext) = w.ext::<ui::Host>() else {
        return unreadable(w);
    };
    let scope = w.kept_scope(reader);
    let id = match w.within(scope, |w| {
        (host_ext.0)(
            w,
            reader,
            ui::Request::Workspace(Command::FollowProtein { host, query }),
        )
    }) {
        Ok(id) => id,
        Err(_) => return unreadable(w),
    };
    m.follows.borrow_mut().insert((record, reader), id);
    w.within(scope, |w| {
        w.on_cleanup(move |w| w.forget_run(id));
        w.effect(move |w| {
            let Some(state) = w.run_state(id) else { return };
            let held = match &state {
                RunState::Running(p) => {
                    match p.partial.as_ref().and_then(|r| r.get::<ui::Data>()) {
                        Some(d) => held_of(&d.0),
                        None => return,
                    }
                }
                _ => return w.untrack(|w| unreadable(w)),
            };
            w.untrack(|w| {
                if w.rt.signal_alive(signal.id) && w.peek(signal).as_ref() != Some(&held) {
                    w.set(signal, held);
                }
            });
        });
    });
}

fn mirror(w: &mut World) -> Rc<Mirror> {
    let m = w.ext::<Mirror>().unwrap_or_else(|| {
        let m = Rc::new(Mirror::default());
        w.set_ext(m.clone());
        m
    });
    if m.ids.borrow().is_none() {
        *m.ids.borrow_mut() = w.ext::<crate::canvas_host::balloon::LocalIds>();
    }
    let current = w.ext::<CellRoute>();
    let ours = m
        .route
        .borrow()
        .as_ref()
        .is_some_and(|r| current.as_ref().is_some_and(|c| Rc::ptr_eq(r, c)));
    if !ours {
        let next = current.map(|c| c.0.clone());
        let (claim, poster) = (Rc::downgrade(&m), w.poster());
        let route = Rc::new(CellRoute(Rc::new(move |source, r| {
            let r = match Weak::upgrade(&claim) {
                Some(m) => m.claim(r, &poster)?,
                None => r,
            };
            match &next {
                Some(next) => next(source, r),
                None => Some(r),
            }
        })));
        *m.route.borrow_mut() = Some(route.clone());
        w.set_ext(route);
    }
    m
}

pub(crate) fn watch(w: &mut World) {
    let _ = mirror(w);
}

fn apply(w: &mut World, body: Body) {
    w.apply_envelope(&Envelope { stamp: 0, body });
}

fn value(v: &Json) -> Value {
    match v {
        Json::Null => Value::None,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap_or(0.)), Value::Int),
        Json::String(s) => Value::Text(s.as_str().into()),
        other => Value::Text(other.to_string().into()),
    }
}

pub(super) fn publish(
    w: &mut World,
    owner: ItemId,
    host: &str,
    lease: &str,
    rows: &[Json],
) -> Vec<RecordId> {
    let m = mirror(w);
    let Some(ids) = w.ext::<crate::canvas_host::balloon::LocalIds>() else {
        return vec![0; rows.len()];
    };
    let source: Arc<str> = format!("organ/{host}").into();
    let rev = m.rev.get() + 1;
    m.rev.set(rev);
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(uid) = row["uid"]
            .as_str()
            .filter(|uid| nucleus::valid_uid(uid, "r"))
        else {
            out.push(0);
            continue;
        };
        let record = ids
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .scoped_id(&source, uid);
        out.push(record);
        m.records.borrow_mut().insert(
            record,
            Remote {
                owner,
                host: host.into(),
                lease: lease.into(),
                uid: uid.into(),
                row: row.clone(),
                shown: true,
            },
        );
        for (name, v) in row.as_object().into_iter().flatten() {
            if LINKS.contains(&name.as_str()) {
                continue;
            }
            let Some(field) = w.schema.id(name) else {
                continue;
            };
            let value = value(v);
            let shown = value.display();
            w.store_patch(&Patch {
                record,
                rev,
                field,
                value,
            });
            let sending = m
                .edits
                .borrow()
                .get(&(record, field))
                .is_some_and(|e| e.flight || e.timer.is_some());
            let Some(s) = w
                .store
                .sessions
                .get(&(record, field))
                .filter(|s| s.outbox.is_empty() && !sending && *s.text != *shown)
            else {
                continue;
            };
            let (at, delete, insert) = lince_content::text::session::diff(&s.text, &shown);
            let op = RemoteOp {
                at: at as u32,
                delete: delete as u32,
                insert: insert.into(),
            };
            apply(
                w,
                Body::TextOps {
                    snapshot: Some((s.sent, shown.clone())),
                    record,
                    field,
                    ops: Arc::from([op]),
                },
            );
        }
        let waiting: Vec<FieldId> = m
            .edits
            .borrow_mut()
            .iter_mut()
            .filter(|((r, _), e)| *r == record && e.awaiting)
            .map(|((_, f), e)| {
                e.awaiting = false;
                *f
            })
            .collect();
        for field in waiting {
            m.commit(w, record, field);
        }
    }
    let present: std::collections::HashSet<RecordId> = out.iter().copied().collect();
    for (record, r) in m.records.borrow_mut().iter_mut() {
        if r.owner == owner && !present.contains(record) {
            r.shown = false;
        }
    }
    let views: Vec<SubId> = m.views.borrow().keys().copied().collect();
    for sub in views {
        m.answer_view(w, sub, false);
    }
    out
}

impl Mirror {
    fn claim(&self, r: Request, poster: &Poster) -> Option<Request> {
        let r = match self.subscriptions(r, poster) {
            Some(r) => r,
            None => return None,
        };
        let r = {
            let ours = |id: &RecordId| self.remote(*id);
            let r = match r {
                Request::Summaries {
                    records: ids,
                    watch,
                } if ids.iter().any(ours) => {
                    let (mine, rest): (Vec<RecordId>, Vec<RecordId>) =
                        ids.iter().partition(|id| ours(id));
                    self.take(
                        Request::Summaries {
                            records: mine.into(),
                            watch,
                        },
                        poster,
                    );
                    if rest.is_empty() {
                        return None;
                    }
                    Request::Summaries {
                        records: rest.into(),
                        watch,
                    }
                }
                r => r,
            };
            let target = match &r {
                Request::TextOps { record, .. }
                | Request::Mutate { record, .. }
                | Request::Change { record, .. }
                | Request::Delete { record, .. } => Some(*record),
                Request::Action { record, .. } | Request::Run { record, .. } => *record,
                _ => None,
            };
            if !target.is_some_and(|id| ours(&id)) {
                return Some(r);
            }
            if let Request::Run { spec, .. } = &r
                && matches!(
                    lince_insight::runs::InsightRun::parse(spec),
                    Some(lince_insight::runs::InsightRun::RecordState)
                )
            {
                return Some(r);
            }
            if let Request::Action { action, .. } = &r
                && saves_effect(action)
            {
                return Some(r);
            }
            r
        };
        self.take(r, poster);
        None
    }

    fn remote(&self, record: RecordId) -> bool {
        self.records.borrow().contains_key(&record)
            || self.ids.borrow().as_ref().is_some_and(|ids| {
                ids.0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .source(record)
                    .is_some_and(|s| s.starts_with("organ/"))
            })
    }

    fn subscriptions(&self, r: Request, poster: &Poster) -> Option<Request> {
        use lince_records::queries::{RecordQuery, parse};
        match &r {
            Request::Subscribe { sub, query, demand }
                if query.starts_with("record ") || query.starts_with("extensions of record ") =>
            {
                match parse(query) {
                    Some(RecordQuery::Record { record }) if self.remote(record) => {
                        self.views
                            .borrow_mut()
                            .insert(*sub, (record, demand.fields.clone(), None));
                        self.take(Request::Resync { sub: *sub }, poster);
                        None
                    }
                    Some(RecordQuery::Extensions {
                        record: Some(record),
                    }) if self.remote(record) => {
                        self.extensions.borrow_mut().entry(*sub).or_default();
                        self.take(r.clone(), poster);
                        Some(r)
                    }
                    _ => Some(r),
                }
            }
            Request::SetDemand { sub, .. }
            | Request::Resync { sub }
            | Request::Unsubscribe { sub }
                if self.views.borrow().contains_key(sub) =>
            {
                self.take(r, poster);
                None
            }
            Request::Unsubscribe { sub } if self.extensions.borrow().contains_key(sub) => {
                self.take(r.clone(), poster);
                Some(r)
            }
            _ => Some(r),
        }
    }

    fn answer_view(&self, w: &mut World, sub: SubId, always: bool) {
        let Some((record, fields, last)) = self.views.borrow().get(&sub).cloned() else {
            return;
        };
        let detail = self
            .details
            .borrow()
            .get(&sub)
            .and_then(|(_, row)| row.clone());
        let row = match self.records.borrow().get(&record) {
            Some(r) if !r.shown => None,
            Some(r) => detail.or_else(|| Some(r.row.clone())),
            None => detail,
        }
        .filter(Json::is_object);
        let mut scoped = organ_of(w, self, record).and_then(|(host, _)| {
            Some(crate::adapter::rows::Interner::in_cell(
                format!("organ/{host}").into(),
                self.ids.borrow().as_ref()?.0.clone(),
            ))
        });
        let shown = row.is_some();
        if !always && last == Some(shown) {
            return;
        }
        if let Some(v) = self.views.borrow_mut().get_mut(&sub) {
            v.2 = Some(shown);
        }
        let rev = self.rev.get().max(1);
        let rows: Vec<Row> = row
            .iter()
            .map(|row| Row {
                key: record,
                record,
                rev,
                values: fields
                    .iter()
                    .filter_map(|&f| {
                        let name = w.schema.name(f)?;
                        if name == "uid" {
                            return None;
                        }
                        let v = row.get(name).unwrap_or(&Json::Null);
                        Some((f, crate::adapter::rows::value(f, v, scoped.as_mut()?)))
                    })
                    .collect(),
            })
            .collect();
        let keys: Vec<u64> = rows.iter().map(|r| r.key).collect();
        let total = keys.len() as u32;
        apply(
            w,
            Body::Snapshot(Box::new(Snapshot {
                sub,
                rev,
                total,
                keys: keys.into(),
                window: 0..total,
                rows: rows.into(),
            })),
        );
    }

    fn follow_record(self: &Rc<Self>, w: &mut World, sub: SubId) {
        let Some((record, fields, _)) = self.views.borrow().get(&sub).cloned() else {
            return;
        };
        let (Some(owner), Some((host, uid)), Some(transport)) = (
            w.store.subs.get(&sub).and_then(|s| s.owner),
            organ_of(w, self, record),
            w.ext::<ui::Host>(),
        ) else {
            return;
        };
        if let Some((old, _)) = self.details.borrow_mut().remove(&sub) {
            w.dispose(old);
        }
        let mut query = serde_json::json!({"source":"record","where":[{"uid_eq":uid}],"limit":1});
        if !fields.is_empty() {
            let mut names = vec!["uid", "kind"];
            names.extend(
                fields
                    .iter()
                    .filter_map(|f| w.schema.name(*f))
                    .filter(|n| !matches!(*n, "uid" | "kind")),
            );
            query["fields"] = serde_json::json!(names);
        }
        let parent = w.kept_scope(owner);
        let scope = w.new_scope_in(parent);
        let Ok(id) = w.within(scope, |w| {
            (transport.0)(
                w,
                owner,
                ui::Request::Workspace(Command::FollowProtein { host, query }),
            )
        }) else {
            w.dispose(scope);
            return;
        };
        self.details.borrow_mut().insert(sub, (scope, None));
        let mirror = Rc::downgrade(self);
        w.within(scope, |w| {
            w.on_cleanup(move |w| w.forget_run(id));
            w.effect(move |w| {
                let Some(m) = mirror.upgrade() else { return };
                let Some(state) = w.run_state(id) else { return };
                let row = match state {
                    RunState::Running(p) => {
                        let Some(data) = p.partial.as_ref().and_then(|r| r.get::<ui::Data>())
                        else {
                            return;
                        };
                        data.0
                            .as_array()
                            .and_then(|r| r.first())
                            .filter(|r| r["uid"] == uid)
                            .cloned()
                            .unwrap_or_default()
                    }
                    _ => Json::Null,
                };
                {
                    let mut details = m.details.borrow_mut();
                    let Some((current, last)) = details.get_mut(&sub) else {
                        return;
                    };
                    if *current != scope || last.as_ref() == Some(&row) {
                        return;
                    }
                    *last = Some(row);
                }
                m.rev.set(m.rev.get() + 1);
                w.untrack(|w| m.answer_view(w, sub, true));
            });
        });
    }

    fn follow_values(self: &Rc<Self>, w: &mut World, sub: SubId, record: RecordId) {
        if !self.extensions.borrow().contains_key(&sub) {
            return;
        }
        let (Some(owner), Some((host, uid)), Some(host_ext)) = (
            w.store.subs.get(&sub).and_then(|s| s.owner),
            organ_of(w, self, record),
            w.ext::<ui::Host>(),
        ) else {
            return;
        };
        let query = serde_json::json!({"source":"record","where":[{"uid_eq":uid}],"fields":["uid","extension"],"include":{"extension":{"namespace":nucleus::record_extension::VALUES_NAMESPACE}},"limit":1});
        let parent = w.kept_scope(owner);
        let scope = w.new_scope_in(parent);
        let Ok(id) = w.within(scope, |w| {
            (host_ext.0)(
                w,
                owner,
                ui::Request::Workspace(Command::FollowProtein { host, query }),
            )
        }) else {
            w.dispose(scope);
            return;
        };
        if let Some(Some(old)) = self.extensions.borrow_mut().insert(sub, Some(scope)) {
            w.dispose(old);
        }
        let last: RefCell<Option<Arc<Json>>> = RefCell::new(None);
        w.within(scope, |w| {
            w.on_cleanup(move |w| w.forget_run(id));
            w.effect(move |w| {
                let Some(RunState::Running(p)) = w.run_state(id) else {
                    return;
                };
                let Some(d) = p.partial.as_ref().and_then(|r| r.get::<ui::Data>()) else {
                    return;
                };
                let mut last = last.borrow_mut();
                let changed = last.as_ref().is_some_and(|l| **l != *d.0);
                *last = Some(d.0.clone());
                if changed {
                    w.store.out.push(Request::Resync { sub });
                }
            });
        });
    }

    fn take(&self, r: Request, poster: &Poster) {
        let first = self.queue.borrow().is_empty();
        self.queue.borrow_mut().push(r);
        if first {
            poster.post(|w| {
                if let Some(m) = w.ext::<Mirror>() {
                    m.drain(w)
                }
            });
        }
    }

    fn drain(self: &Rc<Self>, w: &mut World) {
        let queue = std::mem::take(&mut *self.queue.borrow_mut());
        for r in queue {
            match r {
                Request::TextOps {
                    record, field, ops, ..
                } => {
                    let through = ops.last().map_or(0, |o| o.seq);
                    let mut edits = self.edits.borrow_mut();
                    let e = edits.entry((record, field)).or_default();
                    if through <= e.done {
                        continue;
                    }
                    e.through = e.through.max(through);
                    if let Some(t) = e.timer.take() {
                        w.cancel_timer(t);
                    }
                    let m = self.clone();
                    e.timer = Some(w.after(PAUSE_NS, move |w| {
                        if let Some(e) = m.edits.borrow_mut().get_mut(&(record, field)) {
                            e.timer = None;
                        }
                        m.commit(w, record, field);
                    }));
                }
                Request::Mutate {
                    id,
                    record,
                    field,
                    value,
                    ..
                } => {
                    self.send(
                        w,
                        record,
                        field,
                        value.display().to_string(),
                        move |w, result| receipt(w, id, result),
                    );
                }
                Request::Summaries { records, .. } => {
                    for &record in records.iter() {
                        let title =
                            self.records.borrow().get(&record).map(|r| {
                                Arc::<str>::from(r.row["head"].as_str().unwrap_or(&r.uid))
                            });
                        if let Some(title) = title {
                            apply(
                                w,
                                Body::Summary {
                                    record,
                                    title,
                                    rev: self.rev.get(),
                                },
                            );
                        }
                    }
                }
                Request::Change { id, .. }
                | Request::Delete { id, .. }
                | Request::Action { id, .. }
                | Request::Run { id, .. } => receipt(w, id, Err(NOT_HERE.into())),
                Request::Resync { sub } => {
                    self.follow_record(w, sub);
                    self.answer_view(w, sub, true);
                }
                Request::SetDemand { sub, demand } => {
                    if let Some(v) = self.views.borrow_mut().get_mut(&sub) {
                        if v.1 == demand.fields {
                            continue;
                        }
                        v.1 = demand.fields.clone();
                    }
                    self.follow_record(w, sub);
                    self.answer_view(w, sub, true);
                }
                Request::Subscribe { sub, query, .. } => {
                    if let Some(lince_records::queries::RecordQuery::Extensions {
                        record: Some(record),
                    }) = lince_records::queries::parse(&query)
                    {
                        self.follow_values(w, sub, record);
                    }
                }
                Request::Unsubscribe { sub } => {
                    self.views.borrow_mut().remove(&sub);
                    if let Some((scope, _)) = self.details.borrow_mut().remove(&sub) {
                        w.dispose(scope);
                    }
                    if let Some(Some(scope)) = self.extensions.borrow_mut().remove(&sub) {
                        w.dispose(scope);
                    }
                }
                _ => {}
            }
        }
    }

    fn commit(self: &Rc<Self>, w: &mut World, record: RecordId, field: FieldId) {
        let Some(s) = w.store.sessions.get(&(record, field)) else {
            return;
        };
        let (text, newest) = (s.text.clone(), s.next_seq.saturating_sub(1));
        let through = {
            let mut edits = self.edits.borrow_mut();
            let Some(e) = edits.get_mut(&(record, field)) else {
                return;
            };
            if e.flight || e.awaiting || e.timer.is_some() || e.through <= e.done {
                return;
            }
            e.through = e.through.max(newest);
            e.flight = true;
            e.done = e.through;
            e.through
        };
        let m = self.clone();
        self.send(w, record, field, text, move |w, result| {
            let ok = result.is_ok();
            if let Some(e) = m.edits.borrow_mut().get_mut(&(record, field)) {
                e.flight = false;
                e.awaiting = ok;
            }
            match result {
                Ok(_) => {
                    apply(
                        w,
                        Body::Receipt(Receipt::Journaled {
                            record,
                            field,
                            through,
                        }),
                    );
                    apply(
                        w,
                        Body::Receipt(Receipt::Synced {
                            record,
                            field,
                            through,
                        }),
                    );
                    let m = m.clone();
                    w.after(REPUBLISH_NS, move |w| {
                        let late = m
                            .edits
                            .borrow_mut()
                            .get_mut(&(record, field))
                            .is_some_and(|e| std::mem::take(&mut e.awaiting));
                        if late {
                            m.commit(w, record, field);
                        }
                    });
                }
                Err(reason) => apply(
                    w,
                    Body::Receipt(Receipt::TextFailed {
                        record,
                        field,
                        through,
                        reason,
                    }),
                ),
            }
        });
    }

    fn send(
        &self,
        w: &mut World,
        record: RecordId,
        field: FieldId,
        value: String,
        done: impl FnOnce(&mut World, Result<MutationOk, Arc<str>>) + 'static,
    ) {
        let asked: Result<(ItemId, Command), Arc<str>> = (|| {
            let records = self.records.borrow();
            let remote = records.get(&record).ok_or(NOT_HERE)?;
            let name = w.schema.name(field).unwrap_or_default();
            if !EDITABLE.contains(&name) {
                return Err("This remote Record field is read-only".into());
            }
            if remote.row.get(name).is_none() {
                return Err("The source Organ does not publish this field".into());
            }
            let value = if matches!(name, "quantity" | "estimate_min") {
                value.replace('\u{2212}', "-")
            } else {
                value
            };
            let baseline = lince_presentation_models::records::baseline(&remote.row, name);
            Ok((
                remote.owner,
                Command::EditBoardField {
                    host: remote.host.clone(),
                    lease: remote.lease.clone(),
                    uid: remote.uid.clone(),
                    field: name.to_owned(),
                    baseline,
                    value,
                },
            ))
        })();
        let (owner, command) = match asked {
            Ok(a) => a,
            Err(e) => return done(w, Err(e)),
        };
        let Some(host) = w.ext::<ui::Host>() else {
            return done(w, Err("Cell unavailable".into()));
        };
        let id = match (host.0)(w, owner, ui::Request::Workspace(command)) {
            Ok(id) => id,
            Err(e) => return done(w, Err(e.into())),
        };
        w.on_run_end(id, move |w, state| {
            let result = match state {
                RunState::Failed(e) => Err(e.clone()),
                s if s.reply().and_then(|r| r.get::<ui::ResultData>()).is_some() => {
                    Ok(MutationOk {
                        record_rev: 0,
                        warnings: Vec::new(),
                        created: None,
                    })
                }
                _ => Err("Request stopped".into()),
            };
            w.forget_run(id);
            done(w, result);
        });
    }
}

fn receipt(w: &mut World, id: MutationId, result: Result<MutationOk, Arc<str>>) {
    apply(w, Body::Receipt(Receipt::Mutation { id, result }));
}

fn builder(views: Rc<card::ViewStore>) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        w.set_layout(
            root,
            LayoutStyle::column().w(Sizing::Fill(1.)).h(Sizing::Fit),
        );
        let Some(record) = w.items.get(&item).and_then(|i| i.record) else {
            return;
        };
        let frame = card::record_card_body(w, root, record, &views);
        lince_components::protein::remote_card_actions(w, frame, record);
    })
}

pub(super) fn place(
    w: &mut World,
    owner: ItemId,
    width: f32,
    mode: impl Fn(&mut World) -> SpawnMode + 'static,
    rows: impl Fn(&mut World) -> Vec<(RecordId, Arc<str>)> + 'static,
) {
    let builder = builder(Rc::new(card::ViewStore::new(w)));
    let mut prior: BTreeMap<u64, u32> = BTreeMap::new();
    w.effect(move |w| {
        let (rows, mode) = (rows(w), mode(w));
        let (mut now, mut spawned, mut moved) = (BTreeMap::new(), Vec::new(), Vec::new());
        for (record, title) in rows {
            if record == 0 || now.contains_key(&record) {
                continue;
            }
            let order = now.len() as u32;
            now.insert(record, order);
            match prior.get(&record) {
                Some(old) if *old != order => moved.push((record, order, [u32::MAX; 2])),
                Some(_) => {}
                None => spawned.push(SpawnRow {
                    key: record,
                    record,
                    order,
                    group: [u32::MAX; 2],
                    size: [width, 220.],
                    title,
                    colour: w.theme().colour(look::PANEL),
                }),
            }
        }
        w.despawn(
            owner,
            prior
                .keys()
                .filter(|k| !now.contains_key(*k))
                .copied()
                .collect(),
        );
        w.reorder(owner, moved);
        w.spawn(owner, spawned, mode, builder.clone());
        prior = now;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        bus::{FieldCatalogue, Reply, SubDemand},
        harness::{StageDouble, headless_content},
        rows::Role,
        vocab::Lod,
    };
    use serde_json::json;

    const UID: &str = "r_01JQ7Z8X9Y0ABCDEFGHJKMNPQR";

    type Asked = Rc<RefCell<Vec<(MutationId, String, String, String, String, Json, String)>>>;

    type Read = Rc<RefCell<Vec<(MutationId, String, Json)>>>;

    fn double() -> (StageDouble, Asked, Read) {
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().expect("fonts"))
            .expect("content");
        let mut d = StageDouble::new(c, block, [1200., 900.]);
        let catalogue: Vec<(&str, u32)> = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect();
        d.w().schema = FieldCatalogue::new(&catalogue);
        d.w()
            .set_ext(Rc::new(crate::canvas_host::balloon::LocalIds(Arc::new(
                std::sync::Mutex::new(crate::adapter::rows::Interner::default()),
            ))));
        let (asked, read): (Asked, Read) = (Rc::default(), Rc::default());
        let (log, reads) = (asked.clone(), read.clone());
        d.w()
            .set_ext(Rc::new(ui::Host(Rc::new(move |w, item, request| {
                let id = w.run(Some(item), None, "organ");
                match request {
                    ui::Request::Workspace(Command::EditBoardField {
                        host,
                        lease,
                        uid,
                        field,
                        baseline,
                        value,
                    }) => log
                        .borrow_mut()
                        .push((id, host, lease, uid, field, baseline, value)),
                    ui::Request::Workspace(
                        Command::Protein { host, query } | Command::FollowProtein { host, query },
                    ) => reads.borrow_mut().push((id, host, query)),
                    _ => {}
                }
                Ok(id)
            }))));
        (d, asked, read)
    }

    fn publish_on(d: &mut StageDouble, id: MutationId, value: Json) {
        let progress = lince_content::bus::Progress {
            partial: Some(Reply::new(ui::Data(Arc::new(value)))),
            ..Default::default()
        };
        d.c.bus.push_back(Envelope {
            stamp: 1,
            body: Body::Progress { id, progress },
        });
        d.pump();
    }

    #[test]
    fn a_remote_card_offers_its_organs_effect_and_extensions() {
        let (mut d, _, read) = double();
        d.attach();
        let column = 1;
        d.w()
            .add_item(column, "WIP", Rc::new(|_: &mut World, _, _| {}));
        d.place(column, [0., 0.], [680., 640.], Lod::Live);
        let shown = d.w().signal(Vec::<(RecordId, Arc<str>)>::new());
        place(
            d.w(),
            column,
            320.,
            |_| SpawnMode::AtSource,
            move |w| w.get(shown),
        );
        let rows = [json!({"uid":UID,"head":"Water the plants","quantity":2,"kind":"task"})];
        let record = publish(d.w(), column, "organ-b", "lease-1", &rows)[0];
        d.w().set(shown, vec![(record, "Water the plants".into())]);
        d.pump();
        assert!(
            d.find(Role::Button, "WGSL effect…").is_some(),
            "the effect, as the old remote card"
        );
        assert!(
            d.find(Role::Button, "Extensions…").is_some(),
            "the extensions, as the old remote card"
        );
        assert!(
            d.find(Role::Button, "Simulate").is_none(),
            "a local Record's only"
        );

        assert_eq!(
            effect(d.w(), record, None),
            Some(crate::effects::Held::Waiting)
        );
        let (run, host, query) = read
            .borrow()
            .first()
            .cloned()
            .expect("the effect read in the Organ");
        assert_eq!(
            (
                host.as_str(),
                query["where"][0]["uid_eq"].as_str(),
                query["include"]["extension"]["namespace"].as_str()
            ),
            (
                "organ-b",
                Some(UID),
                Some(nucleus::shader_effect::NAMESPACE)
            )
        );
        assert!(
            query["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "extension")
        );
        publish_on(
            &mut d,
            run,
            json!([{"uid":UID,"quantity":2,"extension":{"revision":1}}]),
        );
        assert_eq!(
            effect(d.w(), record, None),
            Some(crate::effects::Held::Effect {
                extension: Arc::from(r#"{"revision":1}"#),
                quantity: Some(Arc::from("2"))
            })
        );
        assert_eq!(read.borrow().len(), 1, "one live read");
        publish_on(
            &mut d,
            run,
            json!([{"uid":UID,"quantity":2,"extension":null}]),
        );
        assert_eq!(
            effect(d.w(), record, None),
            Some(crate::effects::Held::Absent)
        );
        effect_saved(d.w(), record);
        assert_eq!(read.borrow().len(), 1, "followed: never read again");
        assert_eq!(effect(d.w(), 0, None), None, "not another Organ's Record");

        let _ = send_out(&mut d);
        d.w().action(Some(record),r#"{"action":"save-effect","program":"main","text":"fn shade() {}","base":null,"effect":null,"replace":false}"#);
        let other = d.w().action(Some(record), r#"{"action":"other"}"#);
        let passed = send_out(&mut d);
        assert!(passed.iter().any(|r|matches!(r,Request::Action{record:Some(r),action,..} if *r==record&&action.contains("save-effect"))),"the save reaches the Program");
        assert!(
            !passed
                .iter()
                .any(|r| matches!(r,Request::Action{action,..} if action.contains("other")))
        );
        d.pump();
        assert!(matches!(
            d.w().receipt(other),
            Some(lince_content::store::ReceiptState::Refused(_))
        ));
    }

    #[test]
    fn a_restored_effect_editor_reads_its_organs_record_before_any_board_publishes_it() {
        let (mut d, _, read) = double();
        d.attach();
        let ids = d
            .w()
            .ext::<crate::canvas_host::balloon::LocalIds>()
            .expect("the map");
        let record = ids
            .0
            .lock()
            .unwrap()
            .scoped_id(&Arc::from("organ/organ-b"), UID);
        let local = ids.0.lock().unwrap().id("r_01JQ7Z8X9Y0ABCDEFGHJKMNPQS");
        let editor = 5;
        d.w()
            .add_item(editor, "Effect", Rc::new(|_: &mut World, _, _| {}));
        assert_eq!(
            effect(d.w(), record, Some(editor)),
            Some(crate::effects::Held::Waiting)
        );
        let (run, host, query) = read
            .borrow()
            .first()
            .cloned()
            .expect("the effect read in the Organ");
        assert_eq!(
            (host.as_str(), query["where"][0]["uid_eq"].as_str()),
            ("organ-b", Some(UID))
        );
        publish_on(
            &mut d,
            run,
            json!([{"uid":UID,"quantity":3,"extension":{"revision":2}}]),
        );
        assert_eq!(
            effect(d.w(), record, None),
            Some(crate::effects::Held::Effect {
                extension: Arc::from(r#"{"revision":2}"#),
                quantity: Some(Arc::from("3"))
            })
        );
        effect_saved(d.w(), record);
        assert_eq!(
            read.borrow().len(),
            1,
            "followed: not read again after a save"
        );
        assert_eq!(
            effect(d.w(), local, Some(editor)),
            None,
            "a Record of this Cell is not another Organ's"
        );
        let _ = send_out(&mut d);
        d.w().remove_item(editor);
        d.pump();
        assert!(
            send_out(&mut d)
                .iter()
                .any(|r| matches!(r,Request::Stop{id} if *id==run)),
            "the read stopped with its editor"
        );
        let next = 6;
        d.w()
            .add_item(next, "Effect", Rc::new(|_: &mut World, _, _| {}));
        let _ = effect(d.w(), record, Some(next));
        assert_eq!(read.borrow().len(), 2, "the next editor follows it again");
    }

    #[test]
    fn a_remote_records_view_and_extension_editor_follow_its_organ() {
        let (mut d, _, read) = double();
        d.attach();
        let column = 1;
        d.w()
            .add_item(column, "WIP", Rc::new(|_: &mut World, _, _| {}));
        let rows = [json!({"uid":UID,"head":"Water the plants","quantity":2,"kind":"task"})];
        let record = publish(d.w(), column, "organ-b", "lease-1", &rows)[0];
        let head = d.w().schema.id("head").expect("head");

        let view = 7;
        let body = d.w().schema.id("body").unwrap();
        d.w()
            .add_item(view, "Record", Rc::new(|_: &mut World, _, _| {}));
        let sub = d.w().own_sub();
        d.w().hold_query(
            view,
            sub,
            format!("record {record}").into(),
            SubDemand {
                live: true,
                window: 0..1,
                fields: Arc::from([head, body]),
                keys_only: false,
            },
        );
        assert!(
            !send_out(&mut d)
                .iter()
                .any(|r| matches!(r,Request::Subscribe{sub:s,..} if *s==sub)),
            "never this Cell's"
        );
        d.pump();
        assert_eq!(d.w().sub_keys(sub), vec![record]);
        assert!(
            d.w().store.subs.get(&sub).is_some_and(|s| s.rev > 0),
            "answered"
        );
        let (detail, host, query) = read.borrow().first().cloned().unwrap();
        assert_eq!(host, "organ-b");
        assert!(
            query["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "body")
        );
        let ids = d
            .w()
            .ext::<crate::canvas_host::balloon::LocalIds>()
            .unwrap();
        let local = ids.0.lock().unwrap().id(UID);
        assert_ne!(local, record);
        publish_on(
            &mut d,
            detail,
            json!([{"uid":UID,"head":"Water the plants","body":"From the Organ"}]),
        );
        assert_eq!(
            d.w().store.peek(record, body),
            Value::Text("From the Organ".into())
        );
        assert_eq!(d.w().store.peek(local, body), Value::None);
        let rows = [json!({"uid":UID,"head":"Water the plants today","quantity":2,"kind":"task"})];
        publish(d.w(), column, "organ-b", "lease-1", &rows);
        d.pump();
        assert_eq!(
            d.w().store.peek(record, head),
            Value::Text("Water the plants today".into())
        );
        publish(d.w(), column, "organ-b", "lease-1", &[]);
        d.pump();
        assert!(d.w().sub_keys(sub).is_empty(), "withdrawn");
        publish(d.w(), column, "organ-b", "lease-1", &rows);
        d.pump();
        assert_eq!(d.w().sub_keys(sub), vec![record]);
        d.w().remove_item(view);
        d.pump();
        assert!(
            !send_out(&mut d)
                .iter()
                .any(|r| matches!(r,Request::Unsubscribe{sub:s} if *s==sub)),
            "its end stays here too"
        );

        let editor = 8;
        d.w().add_item(
            editor,
            "Extension Editor",
            Rc::new(|_: &mut World, _, _| {}),
        );
        let ext = d.w().own_sub();
        d.w().hold_query(
            editor,
            ext,
            format!("extensions of record {record}").into(),
            SubDemand {
                live: true,
                window: 0..30,
                fields: Arc::from([]),
                keys_only: false,
            },
        );
        assert!(
            send_out(&mut d)
                .iter()
                .any(|r| matches!(r,Request::Subscribe{sub:s,..} if *s==ext)),
            "the Program reads the schemas in the Organ"
        );
        d.pump();
        let (run, host, query) = read
            .borrow()
            .last()
            .cloned()
            .expect("the values followed in the Organ");
        assert_eq!(
            (
                host.as_str(),
                query["where"][0]["uid_eq"].as_str(),
                query["include"]["extension"]["namespace"].as_str()
            ),
            (
                "organ-b",
                Some(UID),
                Some(nucleus::record_extension::VALUES_NAMESPACE)
            )
        );
        assert!(
            query["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "extension")
        );
        let resynced = |d: &mut StageDouble| {
            send_out(d)
                .iter()
                .any(|r| matches!(r,Request::Resync{sub:s} if *s==ext))
        };
        publish_on(
            &mut d,
            run,
            json!([{"uid":UID,"extension":{"schema-a":{"size":"M"}}}]),
        );
        assert!(
            !resynced(&mut d),
            "the first answer is what the Program read"
        );
        publish_on(
            &mut d,
            run,
            json!([{"uid":UID,"extension":{"schema-a":{"size":"L"}}}]),
        );
        assert!(
            resynced(&mut d),
            "changed in the Organ: the schemas read again"
        );
        d.w().remove_item(editor);
        d.pump();
        assert!(
            send_out(&mut d)
                .iter()
                .any(|r| matches!(r,Request::Stop{id} if *id==run)),
            "the read stopped with its editor"
        );
    }

    fn send_out(d: &mut StageDouble) -> Vec<Request> {
        let out = std::mem::take(&mut d.w().store.out);
        let route = d
            .w()
            .ext::<CellRoute>()
            .expect("the route in front of the Program's");
        out.into_iter().filter_map(|r| (route.0)(None, r)).collect()
    }

    #[test]
    fn a_remote_organs_rows_are_record_cards_and_their_edits_go_back_to_it() {
        let (mut d, asked, _) = double();
        d.attach();
        let column = 1;
        d.w()
            .add_item(column, "WIP", Rc::new(|_: &mut World, _, _| {}));
        d.place(column, [0., 0.], [680., 640.], Lod::Live);
        let shown = d.w().signal(Vec::<(RecordId, Arc<str>)>::new());
        place(
            d.w(),
            column,
            320.,
            |_| SpawnMode::AtSource,
            move |w| w.get(shown),
        );
        let rows = [json!({"uid":UID,"head":"Water the plants","quantity":1,"kind":"task"})];
        let ids = publish(d.w(), column, "organ-b", "lease-1", &rows);
        let record = ids[0];
        assert_ne!(record, 0);
        d.w().set(shown, vec![(record, "Water the plants".into())]);
        d.pump();
        let card = d
            .owned
            .get(&column)
            .and_then(|o| o.get(&record))
            .map(|row| row.0)
            .expect("a card for the published Record");
        assert_eq!(d.w().items.get(&card).and_then(|i| i.record), Some(record));
        let title = d
            .find(Role::TextInput, "title")
            .expect("the Record card's title editor");
        assert_eq!(d.w().field_text(title), Some("Water the plants"));
        assert!(
            d.find(Role::TextInput, "quantity").is_some(),
            "the card's identity row"
        );

        let head = d.w().schema.id("head").expect("head");
        assert!(
            d.w()
                .edit_text(record, head, "Water the plants".len(), 0, " today")
        );
        d.pump();
        assert!(
            d.w()
                .store
                .out
                .iter()
                .any(|r| matches!(r,Request::TextOps{record:r,..} if *r==record)),
            "the session sends its operations"
        );
        let passed = send_out(&mut d);
        assert!(
            !passed
                .iter()
                .any(|r| matches!(r, Request::TextOps { .. } | Request::Mutate { .. })),
            "nothing of the published Record reaches this Cell"
        );
        d.pump();
        assert!(asked.borrow().is_empty(), "sent once the typing pauses");
        d.w().run_timers(u64::MAX);
        d.pump();
        let (run, host, lease, uid, field, baseline, value) = asked
            .borrow()
            .first()
            .cloned()
            .expect("the edit sent to the Organ");
        assert_eq!(
            (
                host.as_str(),
                lease.as_str(),
                uid.as_str(),
                field.as_str(),
                value.as_str()
            ),
            ("organ-b", "lease-1", UID, "head", "Water the plants today")
        );
        assert_eq!(baseline, json!({"head":"Water the plants"}));
        assert!(
            matches!(
                d.w().save_status(record, head),
                lince_content::text::session::SaveStatus::Dirty { .. }
            ),
            "unsaved until the Organ answers"
        );

        d.c.bus.push_back(Envelope {
            stamp: 1,
            body: Body::Receipt(Receipt::Done {
                id: run,
                result: Ok(Some(Reply::new(ui::ResultData {
                    value: json!({}),
                    message: "Saved".into(),
                }))),
            }),
        });
        d.pump();
        assert_eq!(
            d.w().save_status(record, head),
            lince_content::text::session::SaveStatus::Clean
        );
        let rows = [json!({"uid":UID,"head":"Water the plants today","quantity":2,"kind":"task"})];
        assert_eq!(
            publish(d.w(), column, "organ-b", "lease-1", &rows),
            vec![record],
            "the same Record keeps its id"
        );
        d.pump();
        assert_eq!(d.w().field_text(title), Some("Water the plants today"));
        let quantity = d.w().schema.id("quantity").expect("quantity");
        assert_eq!(d.w().store.peek(record, quantity), Value::Int(2));

        let id = d.w().delete_record(record);
        assert!(
            !send_out(&mut d)
                .iter()
                .any(|r| matches!(r, Request::Delete { .. }))
        );
        d.pump();
        assert!(
            matches!(
                d.w().receipt(id),
                Some(lince_content::store::ReceiptState::Refused(_))
            ),
            "refused"
        );

        let kind = d.w().schema.id("kind").expect("kind");
        assert!(d.w().edit_text(record, kind, 0, 0, "a "));
        d.pump();
        let _ = send_out(&mut d);
        d.pump();
        d.w().run_timers(u64::MAX);
        d.pump();
        assert_eq!(asked.borrow().len(), 1, "never sent");
        assert!(matches!(
            d.w().save_status(record, kind),
            lince_content::text::session::SaveStatus::Failed(_)
        ));
    }
}
