//! Resolve one explicit, private group on the mounted document. Only
//! stable occurrence identities and generations survive between samples.
//! Protein contributes permitted identities, never a grant to move a part.
use super::{Bench, Pid, Value, control, json, preview};
use lince_dynamics::{areas::membership::{
    Candidate, Permission, Revisions, Selection, Status, Subject, Tracker, Transition, Volume,
}, geom::Frame};
use lince_journal::model::ModelStore;
use lince_laboratory::geist::control::scene::motion::{Cue, Operation, Scope, Settings};
use lince_scene::doc::Field;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Mode { #[default] Live, Snapshot }

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Key { #[default] Occurrence, Record }

#[derive(Clone, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Selector {
    #[default]
    All,
    None,
    Named(String),
    Occurrence(String),
    Record(String),
    Query,
    Group(String),
    Any(Vec<Selector>),
    Every(Vec<Selector>),
    Except(Box<[Selector; 2]>),
}

struct Item<'a> {
    name: &'a str,
    occurrence: &'a str,
    record: Option<&'a str>,
    query: Option<&'a BTreeSet<String>>,
}

impl Selector {
    fn matches(&self, defs: &BTreeMap<String, Selector>, item: &Item<'_>,
        depth: usize, budget: &mut u32,
    ) -> Result<bool, String> {
        *budget = budget.checked_sub(1).ok_or("Group expression exceeds its work limit")?;
        if depth > 16 {
            return Err("Group cycle or more than 16 nested selectors".into());
        }
        let mut test = |s: &Selector| s.matches(defs, item, depth + 1, budget);
        Ok(match self {
            Self::All => true,
            Self::None => false,
            Self::Named(name) => item.name.eq_ignore_ascii_case(name),
            Self::Occurrence(uid) => item.occurrence == uid,
            Self::Record(uid) => item.record == Some(uid.as_str()),
            Self::Query => {
                let ids = item.query.ok_or("A query selector requires a Protein subscription")?;
                item.record.is_some_and(|id| ids.contains(id))
            }
            Self::Group(name) => test(defs.get(name).ok_or("Missing nested group")?)?,
            Self::Any(terms) | Self::Every(terms) => {
                if terms.is_empty() { return Err("Choose at least one selector".into()); }
                let all = matches!(self, Self::Every(_));
                let mut result = all;
                // Resolve every operand. A true first term must never hide
                // a cycle or a missing nested subscription on a later term.
                for term in terms {
                    let v = test(term)?;
                    result = if all { result && v } else { result || v };
                }
                result
            }
            Self::Except(pair) => {
                let positive = test(&pair[0])?;
                let negative = test(&pair[1])?;
                positive && !negative
            }
        })
    }
}

fn capacity() -> usize { 128 }
fn selection() -> String { "*".into() }
fn period() -> u64 { 20_000_000 }
fn periods() -> u32 { 100 }
fn none() -> Selector { Selector::None }

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Group {
    id: String,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    by: Key,
    #[serde(default = "capacity")]
    capacity: usize,
    #[serde(default)]
    listed: Selector,
    #[serde(default = "none")]
    excluded: Selector,
    #[serde(default)]
    definitions: BTreeMap<String, Selector>,
    #[serde(default)]
    remember_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    group: Group,
    #[serde(default = "selection")]
    selection: String,
    #[serde(default)]
    settings: Settings,
    #[serde(default = "period")]
    period_ns: u64,
    #[serde(default = "periods")]
    periods: u32,
    subscription: Option<Value>,
    #[serde(rename = "_records")]
    records: Option<BTreeSet<String>>,
    effect: Option<Operation>,
}

#[derive(Default)]
pub(in crate::driver::bench_castle) struct Registry {
    groups: BTreeMap<String, Live>,
}
#[derive(Default)]
struct Live {
    tracker: Tracker,
    frozen: Option<BTreeSet<Subject>>,
    /// Include the generation to distinguish leaving and coming back.
    active: BTreeMap<Subject, u64>,
    visits: BTreeMap<Subject, (u64, u32)>,
    set: String,
    revision: u64,
    source: String,
    changes: Vec<Value>,
}
impl Registry {
    pub(in crate::driver::bench_castle) fn clear(&mut self) {
        self.groups.clear();
    }
}

fn identity<T: Serialize>(value: &T) -> Result<String, String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

pub(super) struct ResultSet {
    pub report: Value,
    pub guard: Value,
    pub input: Option<preview::Input>,
}

pub(super) fn resolve<B: Bench>(
    host: &mut control::Host, store: &ModelStore, args: &Value, write: bool,
) -> Result<ResultSet, String> {
    let q: Query = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
    let g = &q.group;
    if g.id.trim().is_empty() || g.id.len() > 128 || g.definitions.len() > 64
        || !(1..=128).contains(&g.capacity) || q.selection.len() > 8192
        || g.remember_ms > 86_400_000
        || q.subscription.is_some() != q.records.is_some()
        || q.records.as_ref().is_some_and(|ids| ids.len() > 4095)
    {
        return Err("Invalid group identity, capacity, memory or subscription".into());
    }
    if write && (g.by != Key::Occurrence || q.effect.is_none()
        || matches!(q.effect, Some(Operation::Target { .. }))
        || !q.settings.overrides.is_empty() || !q.settings.program.drives.is_empty()
        || !q.settings.program.cues.is_empty() || !q.settings.redesigns.is_empty()
        || q.settings.mechanism.is_some() || !q.settings.solid_density_kg_m3.is_empty()
        || !q.settings.fields.is_empty())
    {
        return Err("Choose one bounded free-body effect per occurrence. Record groups are read only".into());
    }
    let doc = store.document();
    let key = identity(&(doc.id.pid().ulid(), g, &q.selection, &q.subscription, &q.settings.area))?;
    if !host.groups.groups.contains_key(&key) && host.groups.groups.len() >= 32 {
        return Err("Release unused group subscriptions before creating more".into());
    }
    let now_ms = nucleus::execution::now().timestamp_millis().max(0) as u64;
    let old = host.groups.groups.get(&key);
    let source = identity(&(store.seen(), store.revision().to_string(), &q.records))?;
    let same_source = old.is_some_and(|state| state.source == source);
    let catalog = control::catalog(doc)?;
    let explicit = if q.selection.trim() == "*" {
        None
    } else {
        Some(control::resolve(&catalog, std::slice::from_ref(&q.selection))?)
    };
    let mut candidates = Vec::new();
    let mut metadata = BTreeMap::new();
    let mut budget = 262_144;
    let validate = Item { name: "", occurrence: "", record: None, query: q.records.as_ref() };
    for expr in g.definitions.values().chain([&g.listed, &g.excluded]) {
        expr.matches(&g.definitions, &validate, 0, &mut budget)?;
    }
    for (index, (at, name)) in catalog.iter().enumerate() {
        let allowed = match &explicit {
            Some(items) => match items.iter().find(|s| s.occurrence == *at) {
                Some(s) => s.writable,
                None => continue,
            },
            None if !at.path.is_empty() => continue,
            None => true,
        };
        if doc.hidden(at) { continue; }
        let placement = &doc.placements[&at.placement];
        let record = placement.record.map(|id| format!("r_{}", id.pid().ulid()));
        // A subscription is an upper bound on eligibility even for a
        // spatial union or a captured snapshot.
        if q.records.as_ref().is_some_and(|ids| record.as_ref().is_none_or(|r| !ids.contains(r))) {
            continue;
        }
        let id = control::path(at);
        let hash = blake3::hash(id.as_bytes());
        let subject = Subject {
            id: u128::from_le_bytes(hash.as_bytes()[..16].try_into().map_err(|_| "Invalid occurrence key")?),
            incarnation: store.version(&Field::Placed(at.placement))
                .max(store.version(&Field::Record(at.placement)))
                .max(store.version(&Field::Definition(placement.definition)))
                .saturating_add(1),
        };
        if old.and_then(|state| state.frozen.as_ref()).is_some_and(|set| !set.contains(&subject))
            && (!same_source || old.is_some_and(|s| s.tracker.status(subject).is_none()))
        {
            continue;
        }
        let item = Item { name, occurrence: &id, record: record.as_deref(), query: q.records.as_ref() };
        let listed = g.listed.matches(&g.definitions, &item, 0, &mut budget)?;
        let excluded = g.excluded.matches(&g.definitions, &item, 0, &mut budget)?;
        let free = allowed && (!at.path.is_empty() || placement.relations.is_empty() && placement.mount.is_none());
        let point_m = doc.resolve(at).map_err(|e| e.to_string())?.pose.metres();
        if candidates.len() >= 2048 {
            return Err("Narrow the candidate scope to 2048 occurrences".into());
        }
        candidates.push(Candidate { subject, listed, excluded, point_m, permission: Permission::Granted });
        metadata.insert(subject, (index + 1, id, record, free));
    }
    let (volume, mode) = if let Some(area) = &q.settings.area {
        let [x, y, z_m] = area.centre_m;
        let mode = match area.scope {
            Scope::Listed => Selection::Listed, Scope::Inside => Selection::Inside,
            Scope::Both => Selection::Both, Scope::Either => Selection::Either,
        };
        (Volume { frame: Frame::new([x,y], area.angle_rad), z_m,
            half_m: area.half_m, margin_m: area.margin_m }, mode)
    } else {
        (Volume { frame: Frame::new([0.,0.], 0.), z_m: 0., half_m: [1.;3], margin_m: 0. }, Selection::Listed)
    };
    let mut tracker = old.map_or_else(Tracker::default, |s| s.tracker.clone());
    let revision = old.map_or(1, |s| s.revision.saturating_add(u64::from(!same_source)));
    let changes = tracker.update(revision, Revisions { geometry: revision, filter: revision, role: 1, permission: 1 },
        volume, mode, &candidates)?;
    let mut selected = BTreeMap::new();
    let mut records = BTreeSet::new();
    let mut statuses = BTreeMap::<String, usize>::new();
    for &id in metadata.keys() {
        let status = tracker.status(id).ok_or("Missing group disposition")?;
        *statuses.entry(format!("{status:?}")).or_default() += 1;
        if status != Status::Included { continue; }
        if g.by == Key::Record {
            let Some(record) = &metadata[&id].2 else { continue };
            if !records.insert(record.clone()) { continue; }
        }
        selected.insert(id, tracker.generation(id).ok_or("Retired membership")?);
    }
    if selected.len() > g.capacity {
        return Err("The group exceeds capacity. No partial membership was authorized".into());
    }
    let mut indices = Vec::with_capacity(selected.len());
    for subject in selected.keys() {
        let (index, _, _, free) = &metadata[subject];
        if write && !*free {
            return Err("A selected occurrence has no free-body motion grant".into());
        }
        indices.push(format!("#{index}"));
    }
    let mut input = None;
    if write {
        if indices.is_empty() { return Err("No eligible occurrences".into()); }
        let operation = q.effect.ok_or("Choose a group action")?;
        let mut settings = q.settings;
        if let Some(area) = &mut settings.area {
            // Membership was resolved per occurrence above. Continue to
            // enforce the spatial part in the solver for each selected role.
            area.scope = match area.scope {
                Scope::Listed => Scope::Listed,
                Scope::Both | Scope::Inside => Scope::Inside,
                Scope::Either => Scope::Either,
            };
        }
        for (selection, who) in selected.keys().enumerate() {
            let listed = candidates.iter().find(|c| c.subject == *who).is_some_and(|c| c.listed);
            let mut body = settings.body.clone();
            body.listed = listed;
            settings.overrides.insert(selection, body);
            settings.program.cues.push(Cue { id: 1, selection, at_ns: 0, operation });
        }
        let request = preview::Input {
            selection: indices.join(","), settings, simulate: true,
            period_ns: q.period_ns, periods: q.periods, ..preview::Input::default()
        };
        request.check_motion()?;
        preview::select::<B>(store, &request)?.physical(request.settings.clone())?;
        input = Some(request);
    }
    let state = host.groups.groups.entry(key.clone()).or_default();
    if state.set.is_empty() || selected != state.active {
        state.set = Pid::generate().ulid();
    }
    if matches!(g.mode, Mode::Snapshot) && state.frozen.is_none() {
        state.frozen = Some(selected.keys().copied().collect());
    }
    state.visits.retain(|id, (until, _)| *until > now_ms && metadata.contains_key(id));
    for c in &changes {
        if c.transient { continue; }
        match c.transition {
            Transition::Exit => {
                if let Some((until, _)) = state.visits.get_mut(&c.subject) {
                    *until = now_ms.saturating_add(g.remember_ms);
                }
            }
            Transition::Enter => {
                let visits = state.visits.entry(c.subject).or_default();
                visits.1 = if visits.0 > now_ms { visits.1.saturating_add(1) } else { 1 };
                visits.0 = u64::MAX;
            }
            Transition::Stay => {}
        }
    }
    if !same_source {
        state.changes = changes.iter().filter(|c| c.transition != Transition::Stay)
            .map(|c| json!({"member":Pid(c.subject.id).ulid(),"generation":c.generation,
                "transition":format!("{:?}",c.transition),"cause":format!("{:?}",c.cause),
                "transient":c.transient,"boundary":revision})).collect();
    }
    state.source = source;
    state.tracker = tracker;
    state.revision = revision;
    state.active = selected;
    let mut members = Vec::new();
    for (&subject, &generation) in &state.active {
        let (index, path, record, free) = &metadata[&subject];
        let point = candidates.iter().find(|c| c.subject == subject).ok_or("Missing member")?.point_m;
        members.push(json!({"member":Pid(subject.id).ulid(),"occurrence":path,"target":format!("@{path}"),"record":record,
            "name":catalog[*index-1].1,"incarnation":subject.incarnation,"generation":generation,
            "position_m":point,"visits":state.visits.get(&subject).map(|x| x.1),"free_body":free}));
    }
    if host.proposal.as_ref().is_some_and(|p| p.retired_by(&key, &state.set)) {
        if let Some(proposal) = host.proposal.take() {
            proposal.cancel();
        }
    }
    let guard = json!({"subscription":key,"set":state.set,"revision":revision});
    Ok(ResultSet { input, guard, report:json!({"id":g.id,"mode":g.mode,"by":g.by,"set_revision":state.set,
        "boundary":revision,"members":members,"changes":state.changes,"statuses":statuses,
        "complete":true,"clock":"committed owner sample","count":state.active.len()}) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::joint::Joint;

    #[test]
    fn nested_live_group_deduplicates_rejects_cycles_and_fails_as_a_unit() {
        let temp = tempfile::tempdir().unwrap();
        let mut bench = Joint::open(temp.path()).unwrap();
        let store = bench.model().unwrap();
        let mut host = control::Host::default();
        let mut args = json!({"selection":"*","group":{"id":"parts","capacity":3,
            "listed":{"group":"body"},"definitions":{"body":{"any":[{"named":"Base"},{"named":"Base"}]}}},
            "effect":{"add_momentum":{"impulse_ns":[0.1,0,0]}}});
        let first = resolve::<Joint>(&mut host, store, &args, false).unwrap();
        let resolved = resolve::<Joint>(&mut host, store, &args, true).unwrap();
        assert_eq!(first.guard, resolved.guard);
        assert_eq!(first.report["count"], 1);
        assert_eq!(resolved.input.unwrap().settings.program.cues.len(), 1);
        args["group"]["definitions"]["body"] = json!({"any":["all",{"group":"body"}]});
        assert!(resolve::<Joint>(&mut host, store, &args, false).is_err());
        args["group"]["definitions"]["body"] = json!("all");
        assert_eq!(resolve::<Joint>(&mut host, store, &args, false).unwrap().report["count"], 3);
        assert!(resolve::<Joint>(&mut host, store, &args, true).is_err());
        args["group"]["capacity"] = json!(2);
        assert!(resolve::<Joint>(&mut host, store, &args, false).is_err());
    }
}
