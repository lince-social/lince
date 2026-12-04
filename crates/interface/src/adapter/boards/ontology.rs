//! The ontology's queries, inspections, list writes and deletions (B-29, B-47–B-50).
//!
//! - **Queries**: every active assertion (`store::assertions::list_active`, projected as a Record's
//!   assertions are), a concept's terms and definition versions, a Record's saved versions (the
//!   engine's `RecordHistory`), a Vocabulary's publications, a head search, and the knowledge
//!   sources, their search and an item (the engine's knowledge requests, read until complete:
//!   each request ends within the engine's 20 s).
//! - **Inspections** (`Inspect`, O72 changed: reads, never changes): a publication or a pasted
//!   package, a Vocabulary's translation package or a pasted one, a meaning's uses (the engine's
//!   `InspectMeaning`), the terminology choices, a feature's meanings and a reviewed change.
//! - **Writes** of the lists' fields: a Lingua's or a concept's `name`, a concept's `linguas` and
//!   `parents` (the whole list written: the inclusions and parent links it adds and removes), a
//!   term's `name`, `language` and `preferred` (`EditTerm` at the term's current revision).
//! - **Deletions** of what is not a Record: a notice (the log's dismissal), a Lingua, a concept, a
//!   term (`RetireTerm`).
//!
//! Identities by prefix (the backend's): a Lingua `g_`, a concept `c_`, a term `ct_`, a
//! publication `vp_`, a notice `notice:{id}` (the adapter's).

use std::collections::{HashMap, HashSet};

use lince_boards::queries::Inspect;
use serde_json::{Value as J, json};

use super::{failed, run, text};

/// Results a search or a head search lists (O67, O69).
const RESULTS: usize = 30;
/// The example knowledge collection's id (the engine's built-in source), chosen at start (O68).
const EXAMPLE_SOURCE: &str = "test";

/// Every active assertion (O47 changed), with a Record's assertion row fields.
pub async fn all_assertions(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let active = store::assertions::list_active(&engine.store.pool)
        .await
        .map_err(failed)?;
    let mut seen = HashSet::new();
    let subjects: Vec<String> = active
        .into_iter()
        .filter_map(|a| seen.insert(a.subject_uid.clone()).then_some(a.subject_uid))
        .collect();
    super::assertion_rows(engine, &subjects).await
}

/// A concept's terms (O55): `name`, `language`, `preferred`, `personal`.
pub async fn terms(engine: &engine::Engine, concept: &str) -> Result<Vec<J>, String> {
    let terms = store::vocabulary::terms(&engine.store.pool, None)
        .await
        .map_err(failed)?;
    Ok(terms.into_iter().filter(|t| t.concept_uid == concept).map(|t| json!({ "uid": t.uid, "name": t.name, "language": t.language, "preferred": t.preferred, "personal": t.owner_uid.is_some() })).collect())
}

/// A concept's definition versions, newest first (O54): `definition`, `revision`, `created_at`.
pub async fn definitions(engine: &engine::Engine, concept: &str) -> Result<Vec<J>, String> {
    let mut versions = store::vocabulary::definition_versions(&engine.store.pool)
        .await
        .map_err(failed)?;
    Ok(versions
        .remove(concept)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|v| json!({ "uid": format!("definition:{}:{}", v.concept_uid, v.revision), "definition": v.definition, "revision": v.revision, "created_at": v.created_at }))
        .collect())
}

/// An exact decimal from a stored mantissa and scale (the content versions' quantity).
fn decimal(mantissa: &J, scale: &J) -> Option<String> {
    let digits = match mantissa {
        J::Number(n) => n.to_string(),
        J::String(s) => s.clone(),
        _ => return None,
    };
    let scale = scale.as_u64().unwrap_or(0) as usize;
    if scale == 0 {
        return Some(digits);
    }
    let (sign, digits) = digits
        .strip_prefix('-')
        .map_or(("", digits.as_str()), |d| ("-", d));
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    let fraction = fraction.trim_end_matches('0');
    Some(if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    })
}

/// A Record's saved content versions, newest first, the newest 30 (O65): `head`, `body`, `amount`,
/// `revision`, `created_at`.
pub async fn history(engine: &engine::Engine, record: &str) -> Result<Vec<J>, String> {
    let request = nucleus::vocabulary::Command::RecordHistory {
        record: record.to_string(),
        offset: 0,
    };
    let outcome = engine
        .act(engine::actions::Action::Vocabulary { request }, None)
        .await
        .map_err(failed)?;
    let versions = outcome
        .data
        .as_ref()
        .and_then(|d| d["history"]["versions"].as_array().cloned())
        .unwrap_or_default();
    Ok(versions
        .iter()
        .map(|v| {
            let c = &v["content"];
            json!({
                "uid": format!("history:{record}:{}", v["revision"]), "head": c["head"], "body": c["body"],
                "amount": decimal(&c["quantity_mantissa"], &c["quantity_scale"]), "revision": v["revision"], "created_at": v["saved_at"],
            })
        })
        .collect())
}

/// A Vocabulary's publications, newest first, at most 30 (O28): `revision`, `visibility` "active"
/// or "withdrawn"; each row's uid is its publication's.
pub async fn publications(engine: &engine::Engine, lingua: &str) -> Result<Vec<J>, String> {
    let mut details = store::vocabulary::collection_details(&engine.store.pool)
        .await
        .map_err(failed)?;
    let published = details
        .remove(lingua)
        .and_then(|d| d["publications"].as_array().cloned())
        .unwrap_or_default();
    Ok(published
        .iter()
        .rev()
        .take(30)
        .map(|p| json!({ "uid": p["uid"], "revision": p["revision"], "visibility": if p["withdrawn"] == true { "withdrawn" } else { "active" } }))
        .collect())
}

/// At most 30 Records whose head contains `text`, case ignored (O67): `head`.
pub async fn head_search(engine: &engine::Engine, text: &str) -> Result<Vec<J>, String> {
    let needle = text.trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Vec::new());
    }
    let rows = run(engine, json!({ "source": "record", "fields": ["uid", "head"], "where": [{ "text_contains": needle }] })).await?;
    Ok(rows
        .into_iter()
        .filter(|r| super::text(r, "head").to_lowercase().contains(&needle))
        .take(RESULTS)
        .map(|r| json!({ "uid": r["uid"], "head": r["head"] }))
        .collect())
}

/// The knowledge sources (O68): `name`, `kind` "online" or "offline", `source` its id,
/// `preferred` for the example collection chosen at start; then the temporary storage — a
/// `storage` row (`amount` the bytes it holds) and a `cached` row per item it holds (`name` its
/// title, `source`, `concept_id` the item's id at its source, `revision`).
pub async fn knowledge_sources(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let sources = knowledge(engine, nucleus::knowledge::Command::Sources).await?;
    let mut rows: Vec<J> = sources["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| json!({ "uid": format!("knowledge-source:{}", text(s, "id")), "name": s["name"], "kind": if s["online"] == true { "online" } else { "offline" }, "source": s["id"], "preferred": text(s, "id") == EXAMPLE_SOURCE }))
        .collect();
    rows.push(json!({ "uid": "knowledge-storage", "kind": "storage", "amount": sources["cache_bytes"].as_u64().unwrap_or(0) }));
    rows.extend(sources["cached_items"].as_array().into_iter().flatten().map(|c| {
        let (source, id) = (text(c, "source"), text(c, "id"));
        json!({ "uid": format!("knowledge-cached:{source}:{id}"), "kind": "cached", "name": c["title"].as_str().unwrap_or(id), "source": source, "concept_id": id, "revision": c["revision"] })
    }));
    Ok(rows)
}

/// The rows of a knowledge item `i` as it is read (O70): an `item` row and a `claim` row per
/// claim, as [`knowledge_item`] gives them; `availability` says where the content is kept.
fn item_rows(source: &str, item: &str, i: &J, availability: &str) -> Vec<J> {
    let license = i["license"]["name"].as_str().unwrap_or("not stated");
    let mut rows = vec![
        json!({ "uid": format!("knowledge:{source}:{item}"), "kind": "item", "name": i["title"], "source": i["source"], "revision": i["revision"], "visibility": availability, "body": i["content"], "message": license }),
    ];
    rows.extend(i["claims"].as_array().into_iter().flatten().map(|c| json!({ "uid": format!("claim:{source}:{item}:{}", text(c, "id")), "kind": "claim", "head": format!("{}: {}", text(c, "property"), match &c["value"] { J::String(s) => s.clone(), v => v.to_string() }) })));
    rows
}

/// A question about temporary or saved knowledge (O68, O71; the boards' `KnowledgeRead`, which
/// documents each answer's rows). `target` is the uid of the Record it names: the saved knowledge
/// Record, or the Organ a save preview is made for (else this Cell's).
async fn knowledge_read(
    engine: &engine::Engine,
    read: &str,
    target: Option<&str>,
) -> Result<Vec<J>, String> {
    use lince_boards::ontology::KnowledgeRead as R;
    use nucleus::knowledge::Command as K;
    let named = || {
        target
            .map(str::to_string)
            .ok_or_else(|| "Choose the saved knowledge or reference Record".to_string())
    };
    match R::parse(read).ok_or_else(|| "This knowledge question could not be read".to_string())? {
        R::Cached { source, item } => {
            let data = knowledge(
                engine,
                K::ReadCached {
                    source: source.to_string(),
                    item: item.to_string(),
                },
            )
            .await?;
            Ok(item_rows(
                &source,
                &item,
                &data["item"],
                "temporary content available offline",
            ))
        }
        R::Saved { .. } => {
            let record = named()?;
            let data = knowledge(
                engine,
                K::InspectSaved {
                    record: record.clone(),
                },
            )
            .await?;
            Ok(item_rows(
                "saved",
                &record,
                &data["item"],
                "saved for offline use",
            ))
        }
        R::PreviewSave {
            source,
            item,
            optional,
            organ,
        } => {
            let organ = match (organ, target) {
                (Some(_), Some(uid)) => uid.to_string(),
                (Some(_), None) => return Err("Choose an Organ".to_string()),
                (None, _) => match store::cells::local(&engine.store.pool)
                    .await
                    .map_err(failed)?
                {
                    Some(cell) => cell.organ_uid,
                    None => return Err("this Cell has no Organ to keep the knowledge".to_string()),
                },
            };
            let ids: Vec<String> = optional.iter().map(|id| id.to_string()).collect();
            let selection = nucleus::knowledge::Selection {
                optional_dependencies: ids.clone(),
                optional_assets: ids,
            };
            let data = knowledge(
                engine,
                K::PreviewSave {
                    source: source.to_string(),
                    item: item.to_string(),
                    organ,
                    selection,
                },
            )
            .await?;
            let p = &data["preview"];
            Ok(vec![
                json!({ "uid": format!("knowledge-preview:{}", text(&data, "preview_uid")), "kind": "preview", "body": data["preview_uid"], "amount": p["estimated_bytes"], "concept_count": p["missing"].as_array().map_or(0, Vec::len), "permanent": p["can_save"] == true }),
            ])
        }
        R::Export { .. } => {
            let record = named()?;
            let data = knowledge(
                engine,
                K::Export {
                    record: record.clone(),
                },
            )
            .await?;
            Ok(vec![
                json!({ "uid": format!("knowledge-export:{record}"), "kind": "package", "body": data["package"].to_string() }),
            ])
        }
        R::Review { .. } => {
            let data = knowledge(engine, K::ReviewUpdate { record: named()? }).await?;
            let r = &data["review"];
            Ok(vec![
                json!({ "uid": format!("knowledge-review:{}", text(&data, "review_uid")), "kind": "review", "body": data["review_uid"], "head": format!("{} → {}", r["saved_revision"], r["source_revision"]), "message": format!("Source changes: {}\nLocal changes: {}", r["source_changed"], r["local_changed"]) }),
            ])
        }
    }
}

/// A search of the chosen sources (O69): a `source` row per source (`name`, `permanent` true when its
/// results are complete), then a `result` row per result (`name` its title, `source`, `concept_id`
/// the item's id at its source). Sources are named as the board lists them (their names) or by id.
pub async fn knowledge_search(
    engine: &engine::Engine,
    text_: &str,
    sources: &[std::sync::Arc<str>],
) -> Result<Vec<J>, String> {
    let listed = knowledge(engine, nucleus::knowledge::Command::Sources).await?;
    let listed: Vec<&J> = listed["sources"].as_array().into_iter().flatten().collect();
    let names: HashMap<&str, &str> = listed
        .iter()
        .map(|s| (text(s, "id"), text(s, "name")))
        .collect();
    let ids: Vec<String> = sources
        .iter()
        .map(|s| {
            listed
                .iter()
                .find(|l| text(l, "name") == &**s)
                .map_or_else(|| s.to_string(), |l| text(l, "id").to_string())
        })
        .collect();
    let request_id = nucleus::new_uid("kr");
    knowledge(
        engine,
        nucleus::knowledge::Command::Search {
            request_id: request_id.clone(),
            sources: ids,
            text: text_.to_string(),
            offset: 0,
        },
    )
    .await?;
    let result = finished(engine, request_id).await?;
    let mut rows = Vec::new();
    let mut found = Vec::new();
    for s in result["sources"].as_array().into_iter().flatten() {
        let id = text(s, "source");
        rows.push(json!({ "uid": format!("knowledge-source:{id}"), "kind": "source", "name": names.get(id).copied().unwrap_or(id), "permanent": s["complete"] == true }));
        found.extend(s["items"].as_array().into_iter().flatten().map(|i| json!({ "uid": format!("knowledge:{}:{}", text(i, "source"), text(i, "id")), "kind": "result", "name": i["title"], "source": i["source"], "concept_id": i["id"] })));
    }
    rows.extend(found.into_iter().take(RESULTS));
    Ok(rows)
}

/// A knowledge item read (O70): an `item` row (`name` its title, `source`, `revision`, `visibility`
/// its availability, `body` its content, `message` its license), then a `claim` row per claim
/// (`head`).
pub async fn knowledge_item(
    engine: &engine::Engine,
    source: &str,
    item: &str,
) -> Result<Vec<J>, String> {
    let request_id = nucleus::new_uid("kr");
    knowledge(
        engine,
        nucleus::knowledge::Command::Read {
            request_id: request_id.clone(),
            source: source.to_string(),
            item: item.to_string(),
        },
    )
    .await?;
    let read = finished(engine, request_id).await?;
    let i = &read["item"];
    let availability = if read["offline"] == true {
        "available offline"
    } else {
        "temporary copy"
    };
    let license = i["license"]["name"].as_str().unwrap_or("not stated");
    let mut rows = vec![
        json!({ "uid": format!("knowledge:{source}:{item}"), "kind": "item", "name": i["title"], "source": i["source"], "revision": i["revision"], "visibility": availability, "body": i["content"], "message": license }),
    ];
    rows.extend(i["claims"].as_array().into_iter().flatten().map(|c| json!({ "uid": format!("claim:{source}:{item}:{}", text(c, "id")), "kind": "claim", "head": format!("{}: {}", text(c, "property"), match &c["value"] { J::String(s) => s.clone(), v => v.to_string() }) })));
    Ok(rows)
}

async fn knowledge(
    engine: &engine::Engine,
    request: nucleus::knowledge::Command,
) -> Result<J, String> {
    let outcome = engine
        .act(engine::actions::Action::Knowledge { request }, None)
        .await
        .map_err(failed)?;
    Ok(outcome.data.unwrap_or(J::Null))
}

/// A knowledge request's result, read until it completes (the engine ends each within 20 s).
async fn finished(engine: &engine::Engine, request_id: String) -> Result<J, String> {
    loop {
        let poll = knowledge(
            engine,
            nucleus::knowledge::Command::Poll {
                request_id: request_id.clone(),
            },
        )
        .await?;
        match poll["status"].as_str() {
            Some("complete") => return Ok(poll["result"].clone()),
            Some("failed") => return Err(text(&poll, "message").to_string()),
            Some("cancelled") => return Err("Knowledge request cancelled".into()),
            _ => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
        }
    }
}

/// The rows of a publication or a pasted package (O30, O32, O33): a `publication` row (`name`,
/// `revision`, `concept_count`, `source` the owning Organ's name), then a `meaning` row per meaning
/// (`original_name`, `definition`).
async fn publication_rows(
    engine: &engine::Engine,
    p: &nucleus::vocabulary::Publication,
) -> Result<Vec<J>, String> {
    let owner = store::records::live_heads_for(&engine.store.pool, &[p.owner_organ.as_str()])
        .await
        .map_err(failed)?
        .remove(&p.owner_organ)
        .unwrap_or_else(|| p.owner_organ.clone());
    let mut rows = vec![
        json!({ "uid": format!("publication:{}", p.uid), "kind": "publication", "name": p.name, "revision": p.revision, "concept_count": p.dictionaries.len(), "source": owner }),
    ];
    rows.extend(p.dictionaries.iter().map(|d| {
        let definition = d.definitions.last().map_or(d.source.definition.as_str(), |v| v.definition.as_str());
        json!({ "uid": format!("meaning:{}", d.source.concept_uid), "kind": "meaning", "original_name": d.source.original_name, "definition": definition })
    }));
    Ok(rows)
}

/// An inspection's rows (O72 changed); `target` is the uid of the Record it names.
pub async fn inspect(
    engine: &engine::Engine,
    inspection: &Inspect,
    target: Option<&str>,
) -> Result<Vec<J>, String> {
    let target = || target.ok_or_else(|| "unknown Record".to_string());
    let pool = &engine.store.pool;
    match inspection {
        Inspect::Publication { .. } => {
            let mut c = pool.acquire().await.map_err(failed)?;
            let p = store::vocabulary::publication_on(&mut c, target()?, false)
                .await
                .map_err(failed)?;
            drop(c);
            publication_rows(engine, &p).await
        }
        Inspect::Package { package } => {
            publication_rows(
                engine,
                &store::vocabulary::read_package(package).map_err(failed)?,
            )
            .await
        }
        Inspect::Export { .. } => {
            let mut c = pool.acquire().await.map_err(failed)?;
            let package = store::vocabulary::export_translations_on(&mut c, target()?)
                .await
                .map_err(failed)?;
            Ok(vec![
                json!({ "uid": format!("export:{}", package.vocabulary_uid), "kind": "package", "body": serde_json::to_string(&package).map_err(failed)? }),
            ])
        }
        Inspect::Translations { package } => {
            let package = store::vocabulary::read_translations(package).map_err(failed)?;
            let mut c = pool.acquire().await.map_err(failed)?;
            let preview = store::vocabulary::preview_translations_on(&mut c, &package)
                .await
                .map_err(failed)?;
            let entries = preview["entries"].as_array().cloned().unwrap_or_default();
            let missing = preview["missing_meanings"].as_array().map_or(0, Vec::len);
            let mut rows = vec![
                json!({ "uid": format!("translations:{}", package.vocabulary_uid), "kind": "translations", "concept_count": entries.len(), "amount": missing }),
            ];
            rows.extend(entries.iter().map(|e| {
                let names: Vec<&str> = e["terms"].as_array().into_iter().flatten().filter_map(|t| t["name"].as_str()).collect();
                json!({ "uid": format!("meaning:{}", text(e, "concept_uid")), "kind": "meaning", "original_name": e["original_name"], "name": names.join(", "), "definition": e["definition"] })
            }));
            Ok(rows)
        }
        Inspect::Meaning { .. } => {
            let concept = target()?;
            let request = nucleus::vocabulary::Command::InspectMeaning {
                concept: concept.to_string(),
                offset: 0,
            };
            let outcome = engine
                .act(engine::actions::Action::Vocabulary { request }, None)
                .await
                .map_err(failed)?;
            let m = outcome
                .data
                .map(|mut d| d["meaning"].take())
                .unwrap_or(J::Null);
            let origin = match m["origin_organ"].as_str() {
                Some(organ) => store::records::live_heads_for(pool, &[organ])
                    .await
                    .map_err(failed)?
                    .remove(organ)
                    .unwrap_or_else(|| organ.to_string()),
                None => "Lince or this Organ".to_string(),
            };
            let mut rows = vec![
                json!({ "uid": format!("meaning:{concept}"), "kind": "origin", "origin": origin, "amount": m["visible_uses"], "permanent": m["limited"] == true }),
            ];
            rows.extend(m["uses"].as_array().into_iter().flatten().map(|u| json!({ "uid": u["uid"], "kind": "use", "head": u["head"], "source_record": u["uid"] })));
            Ok(rows)
        }
        Inspect::Terminology => {
            let state = store::vocabulary::terminology_state(pool, None)
                .await
                .map_err(failed)?;
            let names = store::vocabulary::display_names(pool, None)
                .await
                .map_err(failed)?;
            let terms: HashMap<String, String> = store::vocabulary::terms(pool, None)
                .await
                .map_err(failed)?
                .into_iter()
                .map(|t| (t.uid, t.name))
                .collect();
            let mut rows = vec![
                json!({ "uid": "terminology:context", "kind": "context", "name": state["context"] }),
            ];
            rows.extend(state["choices"].as_array().into_iter().flatten().map(|c| {
                let concept = text(c, "concept_uid");
                let wording = c["wording"].as_str().map(str::to_string).or_else(|| c["term_uid"].as_str().and_then(|t| terms.get(t).cloned())).unwrap_or_else(|| "Original wording".into());
                json!({ "uid": format!("choice:{concept}"), "kind": "choice", "name": names.get(concept).map_or(concept, String::as_str), "head": wording })
            }));
            Ok(rows)
        }
        Inspect::Feature { feature } => {
            let b = store::vocabulary::feature_binding(pool, feature)
                .await
                .map_err(failed)?;
            let names = store::vocabulary::display_names(pool, None)
                .await
                .map_err(failed)?;
            let writes = names
                .get(&b.write_concept_uid)
                .cloned()
                .unwrap_or_else(|| b.write_concept_uid.clone());
            Ok(vec![
                json!({ "uid": format!("feature:{feature}"), "kind": "feature", "name": b.feature, "revision": b.revision, "concept_count": b.concept_uids.len(), "concept_id": writes }),
            ])
        }
        Inspect::FeaturePreview {
            feature,
            enabled,
            write,
            ..
        } => {
            let mut c = pool.acquire().await.map_err(failed)?;
            let p =
                store::vocabulary::feature_preview_on(&mut c, feature, target()?, *enabled, *write)
                    .await
                    .map_err(failed)?;
            Ok(vec![
                json!({ "uid": format!("feature-preview:{feature}"), "kind": "preview", "amount": p["active_assertions"], "concept_count": p["incompatible_assertions"], "permanent": p["can_apply"] == true }),
            ])
        }
        Inspect::KnowledgeItem { source, item } => knowledge_item(engine, source, item).await,
        Inspect::Knowledge { read } => knowledge_read(engine, read, target().ok()).await,
    }
}

/// What a deletion of a uid that is not a Record means, if it is one of the ontology's or a
/// notice.
pub fn deletes(uid: &str) -> bool {
    uid.starts_with("notice:")
        || uid.starts_with("g_")
        || uid.starts_with("c_")
        || uid.starts_with("ct_")
}

/// The engine's action for a write of a list field (`name`, `linguas`, `parents`, a term's
/// `language` and `preferred`) on the ontology's row `uid`; `None` when the row is not the
/// ontology's. A whole-list write becomes the inclusions or parent links it adds and removes.
pub async fn write(
    engine: &engine::Engine,
    uid: &str,
    field: &str,
    value: &J,
) -> Option<Result<Vec<engine::actions::Action>, String>> {
    use engine::actions::Action as E;
    let pool = &engine.store.pool;
    let name = || {
        value
            .as_str()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "Give it a name".to_string())
    };
    let ids = || {
        value
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(J::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .ok_or_else(|| "this field takes a list".to_string())
    };
    Some(if uid.starts_with("g_") {
        match field {
            "name" => name().map(|name| {
                vec![E::RenameLingua {
                    lingua: uid.into(),
                    name,
                }]
            }),
            _ => Err("this field cannot be edited here yet".into()),
        }
    } else if uid.starts_with("c_") {
        match field {
            "name" => name().map(|name| {
                vec![E::RenameConcept {
                    concept: uid.into(),
                    name,
                }]
            }),
            "linguas" => match (
                ids(),
                store::linguas::lingua_uids_for_concept(pool, uid).await,
            ) {
                (Ok(new), Ok(old)) => Ok(list_changes(
                    &old,
                    &new,
                    |l| E::AdoptConcept {
                        lingua: l,
                        concept: uid.into(),
                    },
                    |l| E::RemoveConceptFromLingua {
                        lingua: l,
                        concept: uid.into(),
                    },
                )),
                (Err(e), _) => Err(e),
                (_, Err(e)) => Err(failed(e)),
            },
            "parents" => match (ids(), store::concepts::list_all(pool).await) {
                (Ok(new), Ok(all)) => {
                    let old = all
                        .into_iter()
                        .find(|c| c.uid == uid)
                        .map(|c| c.parents)
                        .unwrap_or_default();
                    Ok(list_changes(
                        &old,
                        &new,
                        |p| E::AddConceptParent {
                            concept: uid.into(),
                            parent: p,
                        },
                        |p| E::RemoveConceptParent {
                            concept: uid.into(),
                            parent: p,
                        },
                    ))
                }
                (Err(e), _) => Err(e),
                (_, Err(e)) => Err(failed(e)),
            },
            _ => Err("this field cannot be edited here yet".into()),
        }
    } else if uid.starts_with("ct_") {
        let term = match store::vocabulary::get_term(pool, uid).await {
            Ok(Some(t)) => t,
            Ok(None) => return Some(Err("Term unavailable".into())),
            Err(e) => return Some(Err(failed(e))),
        };
        let (mut name_, mut language, mut preferred) =
            (term.name.clone(), term.language.clone(), term.preferred);
        match (field, value) {
            ("name", _) => match name() {
                Ok(n) => name_ = n,
                Err(e) => return Some(Err(e)),
            },
            ("language", J::String(l)) => language = l.trim().to_string(),
            ("language", J::Null) => language = String::new(),
            ("preferred", J::Bool(p)) => preferred = *p,
            ("personal", _) => {
                return Some(Err(
                    "A term's owner stays as it was made: add a personal term instead".into(),
                ));
            }
            _ => return Some(Err("this field cannot be edited here yet".into())),
        }
        let request = nucleus::vocabulary::Command::EditTerm {
            term: uid.into(),
            expected_revision: term.revision,
            name: name_,
            language,
            preferred,
        };
        Ok(vec![E::Vocabulary { request }])
    } else {
        return None;
    })
}

/// The actions that turn list `old` into `new`: an addition per new member, a removal per member
/// gone, in the new list's order and then the old list's.
fn list_changes<A>(
    old: &[String],
    new: &[String],
    add: impl Fn(String) -> A,
    remove: impl Fn(String) -> A,
) -> Vec<A> {
    let mut out: Vec<A> = new
        .iter()
        .filter(|n| !old.contains(n))
        .cloned()
        .map(add)
        .collect();
    out.extend(old.iter().filter(|o| !new.contains(o)).cloned().map(remove));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_write_adds_and_removes_what_changed() {
        let old = ["a".to_string(), "b".to_string()];
        let new = ["b".to_string(), "c".to_string()];
        let changes = list_changes(&old, &new, |x| format!("+{x}"), |x| format!("-{x}"));
        assert_eq!(changes, ["+c", "-a"]);
        assert!(list_changes(&old, &old, |x| x, |x| x).is_empty());
    }

    #[test]
    fn stored_quantities_read_as_exact_decimals() {
        assert_eq!(decimal(&json!(125), &json!(2)).as_deref(), Some("1.25"));
        assert_eq!(decimal(&json!("-5"), &json!(3)).as_deref(), Some("-0.005"));
        assert_eq!(decimal(&json!(1200), &json!(2)).as_deref(), Some("12"));
        assert_eq!(decimal(&json!(7), &json!(0)).as_deref(), Some("7"));
        assert_eq!(decimal(&J::Null, &json!(0)), None);
    }

    #[test]
    fn deletions_of_the_ontology_and_notices_are_answered_here() {
        assert!(deletes("notice:4") && deletes("g_01") && deletes("c_01") && deletes("ct_01"));
        assert!(!deletes("r_01") && !deletes("vp_01"));
    }
}
