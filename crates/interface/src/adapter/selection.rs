use super::{Adapter, Body, MutationId, Receipt, lock};
use crate::bus::Reply;
use engine::{
    Engine,
    actions::Action,
    record_change::{Expect, Mutation, Request as Change},
};
use nucleus::DecimalValue;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    sync::Arc,
};
use store::{
    assertions::ProjectedAssertion,
    records::{RecordSelection, read},
};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Preset {
    pub concept: String,
    pub pinned: Option<String>,
    pub target: Option<String>,
    pub address: Option<String>,
    pub amount: Option<String>,
    pub unit: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) enum Request {
    Quantity(Vec<u64>, String),
    Apply {
        records: Vec<u64>,
        preset: Preset,
        target: Option<u64>,
        remove: bool,
    },
    Cross {
        pairs: Vec<(u64, u64)>,
        cut_single: bool,
    },
    Cut(Vec<Link>),
    Delete(Vec<u64>),
    Replay(String),
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    record_selection: Request,
}

impl Request {
    pub(crate) fn encode(self) -> String {
        serde_json::to_string(&Envelope {
            record_selection: self,
        })
        .unwrap()
    }

    pub(crate) fn parse(input: &str) -> Option<Self> {
        if !input.starts_with("{\"record_selection\":") {
            return None;
        }
        serde_json::from_str::<Envelope>(input)
            .ok()
            .map(|e| e.record_selection)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Link {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: String,
    pub predicate: String,
    quantity: Option<String>,
    unit: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Changed {
    pub ticket: Option<String>,
    pub count: usize,
    pub failed: usize,
    pub error: Option<String>,
    pub links: Option<Vec<Link>>,
    pub deleted: Vec<Deleted>,
}

#[derive(Clone, Debug)]
pub(crate) struct Deleted {
    pub uid: String,
    pub slug: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Assertion {
    predicate: String,
    object: Option<String>,
    quantity: Option<String>,
    unit: Option<String>,
}

impl From<&ProjectedAssertion> for Assertion {
    fn from(a: &ProjectedAssertion) -> Self {
        Self {
            predicate: a.predicate_uid.clone(),
            object: a.object_uid.clone().or_else(|| a.object_uri.clone()),
            quantity: a.quantity.as_ref().map(|q| q.canonical()),
            unit: a.unit_uid.clone(),
        }
    }
}

impl Link {
    fn removal(self) -> Edit {
        Edit::Remove {
            id: self.id,
            record: self.from,
            assertion: Assertion {
                predicate: self.predicate,
                object: Some(self.to),
                quantity: self.quantity,
                unit: self.unit,
            },
        }
    }
}

#[derive(Clone, Debug)]
enum Edit {
    Set {
        record: String,
        next: DecimalValue,
        previous: DecimalValue,
    },
    Add {
        record: String,
        assertion: Assertion,
    },
    Remove {
        record: String,
        id: String,
        assertion: Assertion,
    },
    Delete(String),
    Restore {
        record: String,
        deletion: String,
    },
}

#[derive(Default)]
pub(super) struct History(VecDeque<(String, Vec<Edit>)>);

impl History {
    fn keep(&mut self, edits: Vec<Edit>) -> Option<String> {
        if edits.is_empty() {
            return None;
        }
        let ticket = nucleus::new_uid("op");
        self.0.push_back((ticket.clone(), edits));
        if self.0.len() > 100 {
            self.0.pop_front();
        }
        Some(ticket)
    }
}

fn decimal(s: &str) -> Result<DecimalValue> {
    DecimalValue::parse_inferred(s).map_err(|_| "Enter an exact decimal quantity".into())
}

async fn quantities(engine: &Engine, records: &[String]) -> Result<HashMap<String, DecimalValue>> {
    let uids = records.iter().map(String::as_str).collect::<Vec<_>>();
    let rows = read::<Option<String>>(&engine.store.pool, RecordSelection::Uids(&uids), false)
        .await
        .map_err(|e| e.to_string())?;
    if rows.len() != uids.len() {
        return Err("The selection changed. Select the Records again.".into());
    }
    Ok(rows.into_iter().map(|r| (r.uid, r.quantity)).collect())
}

async fn resolve(engine: &Engine, token: &str) -> Result<String> {
    store::vocabulary::resolve(&engine.store.pool, token, None)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Choose a saved Concept for {token}"))
}

async fn prepare_assertions(
    engine: &Engine,
    records: Vec<String>,
    preset: Preset,
    target: Option<String>,
    remove: bool,
) -> Result<Vec<Edit>> {
    let pool = &engine.store.pool;
    let object = if let Some(target) = target {
        Some(target)
    } else if let Some(target) = preset.target {
        Some(
            store::records::resolve_uid(pool, &target)
                .await
                .map_err(|e| e.to_string())?
                .ok_or("Choose an existing target Record")?,
        )
    } else {
        preset.address
    };
    let assertion = Assertion {
        predicate: resolve(engine, preset.pinned.as_deref().unwrap_or(&preset.concept)).await?,
        object,
        quantity: preset
            .amount
            .as_deref()
            .map(decimal)
            .transpose()?
            .map(DecimalValue::canonical),
        unit: match preset.unit {
            Some(unit) => Some(resolve(engine, &unit).await?),
            None => None,
        },
    };
    let mut edits = Vec::new();
    for chunk in records.chunks(400) {
        let existing = store::assertions::for_subjects(pool, chunk)
            .await
            .map_err(|e| e.to_string())?;
        let mut matched = HashSet::new();
        for row in existing {
            if row.role == "ordinary" && Assertion::from(&row) == assertion {
                matched.insert(row.subject_uid.clone());
                if remove {
                    edits.push(Edit::Remove {
                        record: row.subject_uid,
                        id: row.uid,
                        assertion: assertion.clone(),
                    });
                }
            }
        }
        if !remove {
            for record in chunk {
                if !matched.contains(record) && assertion.object.as_ref() != Some(record) {
                    edits.push(Edit::Add {
                        record: record.clone(),
                        assertion: assertion.clone(),
                    });
                }
            }
        }
    }
    Ok(edits)
}

async fn write(
    engine: &Engine,
    record: &str,
    mutation: Mutation,
    expected: Expect<'_>,
) -> Result<Option<String>> {
    let out = engine
        .change_record_if(
            Change {
                id: nucleus::new_uid("op"),
                record_uid: record.to_owned(),
                mutation,
            },
            None,
            expected,
        )
        .await
        .map_err(|err| err.to_string())?;
    if out
        .data
        .as_ref()
        .is_some_and(|data| data["assertion"].is_string() && data["changed"] == false)
    {
        return Err("The requested assertion did not change".into());
    }
    Ok(out.created)
}

async fn apply(engine: &Engine, edit: &Edit, deleted: &mut Vec<Deleted>) -> Result<Edit> {
    match edit {
        Edit::Set {
            record,
            next,
            previous,
        } => {
            write(
                engine,
                record,
                Mutation::Quantity {
                    value: next.canonical(),
                },
                Expect::Quantity(&previous.canonical()),
            )
            .await?;
            Ok(Edit::Set {
                record: record.clone(),
                next: *previous,
                previous: *next,
            })
        }
        Edit::Add { record, assertion } => {
            let id = write(
                engine,
                record,
                Mutation::Assertion {
                    predicate: assertion.predicate.clone(),
                    object: assertion.object.clone(),
                    quantity: assertion.quantity.clone(),
                    unit: assertion.unit.clone(),
                },
                Expect::NewAssertion,
            )
            .await?
            .ok_or("Missing assertion identity")?;
            Ok(Edit::Remove {
                record: record.clone(),
                id,
                assertion: assertion.clone(),
            })
        }
        Edit::Remove {
            record,
            id,
            assertion,
        } => {
            write(
                engine,
                record,
                Mutation::RetractAssertion {
                    assertion: id.clone(),
                },
                Expect::Assertion {
                    predicate: &assertion.predicate,
                    object: assertion.object.as_deref(),
                    quantity: assertion.quantity.as_deref(),
                    unit: assertion.unit.as_deref(),
                },
            )
            .await?;
            Ok(Edit::Add {
                record: record.clone(),
                assertion: assertion.clone(),
            })
        }
        Edit::Delete(record) => {
            if store::karma::frequencies::get_handle(&engine.store.pool, record)
                .await
                .map_err(|e| e.to_string())?
                .is_some()
            {
                return Err("Remove frequencies in their editor".into());
            }
            let out = engine
                .act(
                    Action::DeleteRecord {
                        target: record.clone(),
                    },
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            let (deletion, slug) = out
                .facts
                .into_iter()
                .filter(|f| f.record_uid == *record)
                .find_map(|f| {
                    let payload =
                        serde_json::from_str::<serde_json::Value>(f.payload.as_ref()?).ok()?;
                    (payload["deleted"] == true)
                        .then(|| (f.uid, payload["slug"].as_str().map(str::to_owned)))
                })
                .ok_or("Missing deletion receipt")?;
            deleted.push(Deleted {
                uid: record.clone(),
                slug,
            });
            Ok(Edit::Restore {
                record: record.clone(),
                deletion,
            })
        }
        Edit::Restore { record, deletion } => {
            engine
                .undo_local_record_deletion(record, deletion)
                .await
                .map_err(|e| e.to_string())?;
            Ok(Edit::Delete(record.clone()))
        }
    }
}

impl Adapter {
    fn selected_uids(&self, records: Vec<u64>) -> Result<Vec<String>> {
        let ids = lock(&self.interner);
        let mut uids = BTreeSet::new();
        for record in records {
            if ids.source(record).is_some() {
                return Err("Select Records on this Organ".into());
            }
            let uid = ids
                .uid(record)
                .filter(|uid| nucleus::valid_uid(uid, "r"))
                .ok_or("Select saved Records")?;
            uids.insert(uid.to_string());
        }
        Ok(uids.into_iter().collect())
    }

    async fn selection_edit(&mut self, request: Request) -> Result<Changed> {
        let engine = &self.runtime.engine;
        let pool = &engine.store.pool;
        let edits = match request {
            Request::Replay(ticket) => {
                let at = self
                    .selection_history
                    .0
                    .iter()
                    .position(|(key, _)| *key == ticket)
                    .ok_or("This edit is no longer available to undo")?;
                let batch = &mut self.selection_history.0[at].1;
                let records = batch
                    .iter()
                    .filter_map(|e| match e {
                        Edit::Set { record, .. } => Some(record.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                if !records.is_empty() {
                    let current = quantities(engine, &records).await?;
                    for edit in batch {
                        if let Edit::Set {
                            record, previous, ..
                        } = edit
                        {
                            let actual = current[record.as_str()];
                            if !actual.exact_numeric_cmp(*previous).is_eq() {
                                return Err("A selected quantity changed since this edit".into());
                            }
                            *previous = actual;
                        }
                    }
                }
                self.selection_history.0.remove(at).unwrap().1
            }
            Request::Quantity(ids, value) => {
                let next = decimal(&value)?;
                let records = self.selected_uids(ids)?;
                quantities(engine, &records)
                    .await?
                    .into_iter()
                    .filter(|(_, q)| !q.exact_numeric_cmp(next).is_eq())
                    .map(|(record, previous)| Edit::Set {
                        record,
                        next,
                        previous,
                    })
                    .collect()
            }
            Request::Apply {
                records,
                preset,
                target,
                remove,
            } => {
                let target = target
                    .map(|id| self.selected_uids(vec![id]).map(|mut uids| uids.remove(0)))
                    .transpose()?;
                prepare_assertions(engine, self.selected_uids(records)?, preset, target, remove)
                    .await?
            }
            Request::Cross { pairs, cut_single } => {
                let mut wanted = HashSet::new();
                let mut subjects = BTreeSet::new();
                for (a, b) in pairs {
                    let pair = self.selected_uids(vec![a, b])?;
                    if let [a, b] = pair.as_slice() {
                        subjects.insert(a.clone());
                        subjects.insert(b.clone());
                        wanted.insert((a.clone(), b.clone()));
                        wanted.insert((b.clone(), a.clone()));
                    }
                }
                let mut links = Vec::new();
                for chunk in subjects.into_iter().collect::<Vec<_>>().chunks(400) {
                    for row in store::assertions::for_subjects(pool, chunk)
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        if let Some(to) = row.object_uid
                            && row.role == "ordinary"
                            && wanted.contains(&(row.subject_uid.clone(), to.clone()))
                        {
                            links.push(Link {
                                id: row.uid,
                                from: row.subject_uid,
                                to,
                                kind: row.predicate,
                                predicate: row.predicate_uid,
                                quantity: row.quantity.as_ref().map(|q| q.canonical()),
                                unit: row.unit_uid,
                            });
                        }
                    }
                }
                if !cut_single || links.len() != 1 {
                    return Ok(Changed {
                        links: Some(links),
                        ..Default::default()
                    });
                }
                links.into_iter().map(Link::removal).collect()
            }
            Request::Cut(links) => {
                let mut seen = HashSet::new();
                links
                    .into_iter()
                    .filter(|link| seen.insert(link.id.clone()))
                    .map(Link::removal)
                    .collect()
            }
            Request::Delete(ids) => self
                .selected_uids(ids)?
                .into_iter()
                .map(Edit::Delete)
                .collect(),
        };
        let mut changed = Changed::default();
        let mut inverse = Vec::with_capacity(edits.len());
        for edit in edits {
            match apply(engine, &edit, &mut changed.deleted).await {
                Ok(undo) => inverse.push(undo),
                Err(reason) => {
                    changed.failed += 1;
                    changed.error.get_or_insert(reason);
                }
            }
        }
        inverse.reverse();
        changed.count = inverse.len();
        changed.ticket = self.selection_history.keep(inverse);
        Ok(changed)
    }

    pub(super) async fn selection_action(&mut self, id: MutationId, request: Request) {
        let result = self
            .selection_edit(request)
            .await
            .map(|changed| Some(Reply::new(changed)))
            .map_err(Arc::from);
        self.emit(Body::Receipt(Receipt::Done { id, result }));
    }
}
