use lince_life::actions::LifeAction;
use lince_life::queries::LifeQuery;
use serde_json::{Value as J, json};

mod asks;
mod firmware;
mod frequency;
mod karma;
pub mod karma_runs;
#[cfg(test)]
mod live_tests;

pub struct Computed(pub LifeQuery);

impl super::computed::Query for Computed {
    fn periodic(&self) -> bool {
        matches!(&self.0, LifeQuery::Rows { what, .. } if karma::periodic(what))
    }

    fn concerns(&self, event: &super::computed::Event<'_>, _rows: Option<&[J]>) -> bool {
        match &self.0 {
            LifeQuery::Schedule { organ, .. } if !organ.is_empty() => false,
            LifeQuery::Schedule { .. } => event.data() || event.projection(),
            LifeQuery::WorkLog { .. } | LifeQuery::KarmaRules => event.data(),
            LifeQuery::Rows { what, .. } => karma::concerns(what, event)
                .or_else(|| frequency::concerns(what, event))
                .unwrap_or_else(|| event.data()),
        }
    }

    fn rows<'a>(&'a self, engine: &'a engine::Engine) -> super::computed::Rows<'a> {
        Box::pin(rows(engine, &self.0))
    }
}

impl super::Adapter {
    pub(super) fn life_subscribe(
        &mut self,
        sub: crate::bus::SubId,
        q: LifeQuery,
        demand: &crate::bus::SubDemand,
    ) {
        let LifeQuery::Schedule {
            from_ms,
            until_ms,
            zone,
            order,
            source,
            organ,
        } = &q
        else {
            return self.computed_subscribe(sub, std::sync::Arc::new(Computed(q)), demand);
        };
        if organ.is_empty() {
            return self.computed_subscribe(sub, std::sync::Arc::new(Computed(q)), demand);
        }
        let host = organ.clone();
        let query = schedule_query(*from_ms, *until_ms, zone, order, source);
        self.register_computed(sub, std::sync::Arc::new(Computed(q)), demand);
        self.computed_epoch += 1;
        let epoch = self.computed_epoch;
        let Some(state) = self.computed.get_mut(&sub) else {
            return;
        };
        state.epoch = epoch;
        state.namespace = Some(std::sync::Arc::new(std::sync::Mutex::new(
            super::rows::Interner::in_cell(format!("organ/{host}").into(), self.interner.clone()),
        )));
        let sessions = self.sharing.clone();
        let answers = self.computed_tx.clone();
        state.watch = Some(
            tokio::spawn(async move {
                let result: Result<(), String> = async {
                    let mut feed = sessions.subscribe(&host, query?).await?;
                    loop {
                        let rows = feed.next().await?;
                        let entries = rows.iter().filter_map(entry).collect();
                        if answers.send((sub, epoch, Ok(entries))).is_err() {
                            return Ok(());
                        }
                    }
                }
                .await;
                if let Err(reason) = result {
                    let _ = answers.send((sub, epoch, Err(reason)));
                }
            })
            .abort_handle(),
        );
    }
}

pub async fn rows(engine: &engine::Engine, query: &LifeQuery) -> Result<Vec<J>, String> {
    match query {
        LifeQuery::Schedule {
            from_ms,
            until_ms,
            zone,
            order,
            source,
            organ,
        } => {
            if !organ.is_empty() {
                return Err("Remote schedules require an Organ connection".into());
            }
            let query = schedule_query(*from_ms, *until_ms, zone, order, source)?;
            if let Ok(context) = protein::calendar::context(&query, None) {
                engine.request_projection(context).await.map_err(failed)?;
            }
            let rows = protein::execute(&engine.store, &query)
                .await
                .map_err(|e| format!("Schedule unavailable: {e}"))?;
            Ok(rows.iter().filter_map(entry).collect())
        }
        LifeQuery::WorkLog { reference } => work_log(engine, reference).await,
        LifeQuery::KarmaRules => karma_rules(engine).await,
        LifeQuery::Rows { what, .. } => {
            if let Some(rows) = karma::rows(engine, what).await {
                return rows;
            }
            match frequency::rows(engine, what).await {
                Some(rows) => rows,
                None => Err("this list is not one the Program knows".into()),
            }
        }
    }
}

pub fn mutation(action: &LifeAction) -> Option<engine::record_change::Mutation> {
    use engine::record_change::Mutation;
    Some(match action {
        LifeAction::Timer { running } => Mutation::Timer { running: *running },
        LifeAction::WorkLog { id, start, end } => Mutation::WorkLog {
            log_id: id.to_string(),
            value: Some(json!({ "start": &**start, "end": end.as_deref() })),
        },
        LifeAction::DeleteWorkLog { id } => Mutation::WorkLog {
            log_id: id.to_string(),
            value: None,
        },
        _ => return None,
    })
}

pub fn engine_action(
    action: &LifeAction,
    rule: Option<String>,
) -> Option<Result<engine::actions::Action, String>> {
    use engine::actions::Action;
    use nucleus::karma::rule_field::{RuleFieldInput, RuleIdentity};
    let request_id = || nucleus::new_uid("op");
    Some(match action {
        LifeAction::SaveRule {
            revision,
            name,
            slug,
            condition,
            threshold,
            consequence,
            links,
        } => {
            let field = |i: usize, source: &str| match &links[i] {
                Some(l) => RuleFieldInput::Reference {
                    uid: l.uid.to_string(),
                    revision: l.revision,
                },
                None => RuleFieldInput::Text {
                    source: source.to_string(),
                },
            };
            Ok(Action::SaveKarmaRule {
                identity: Some(RuleIdentity {
                    name: name.to_string(),
                    slug: slug.to_string(),
                }),
                rule,
                expected_revision: *revision,
                fields: [
                    field(0, condition),
                    field(1, threshold),
                    field(2, consequence),
                ],
                request_id: request_id(),
            })
        }
        LifeAction::PauseRule { revision, paused } => match rule {
            Some(recurrence) => Ok(Action::SetRecurrencePaused {
                recurrence,
                expected_revision: *revision,
                request_id: request_id(),
                paused: *paused,
            }),
            None => Err("Rule not found".into()),
        },
        LifeAction::DeleteRule => match rule {
            Some(recurrence) => Ok(Action::DeleteRecurrence { recurrence }),
            None => Err("Rule not found".into()),
        },
        LifeAction::Do { what, form } => match karma::change(what, form, rule.clone())
            .or_else(|| frequency::change(what, form, rule))
        {
            Some(action) => action,
            None => Err("this change is not one the Program knows".into()),
        },
        _ => return None,
    })
}

async fn karma_rules(engine: &engine::Engine) -> Result<Vec<J>, String> {
    let protein: protein::Protein =
        serde_json::from_value(json!({ "source": "karma_rule" })).map_err(failed)?;
    let rows = protein::execute(&engine.store, &protein)
        .await
        .map_err(|e| format!("Could not read rules: {e}"))?;
    Ok(rows.iter().map(karma_rule).collect())
}

fn karma_rule(r: &J) -> J {
    let of = |kind: &str| {
        r.get("fields").and_then(J::as_array).and_then(|fs| {
            fs.iter()
                .find(|f| f.get("kind").and_then(J::as_str) == Some(kind))
        })
    };
    let field = |kind: &str| {
        of(kind)
            .and_then(|f| f.get("source"))
            .cloned()
            .unwrap_or(J::Null)
    };
    let link = |kind: &str| {
        of(kind)
            .and_then(|f| {
                Some(json!([
                    f.get("uid")?.as_str()?,
                    f.get("revision")?.as_i64()?
                ]))
            })
            .unwrap_or(J::Null)
    };
    json!({
        "uid": r.get("uid"), "name": r.get("name"), "slug": r.get("slug"), "revision": r.get("revision"), "rule_state": r.get("state"),
        "karma_condition": field("condition"), "karma_threshold": field("threshold"), "karma_consequence": field("consequence"),
        "karma_links": [link("condition"), link("threshold"), link("consequence")],
    })
}

fn failed(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn order(text: &str) -> Vec<protein::Order> {
    use protein::Order;
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let mut words = part.split_whitespace();
        let key = words.next().unwrap_or_default().to_string();
        out.push(if words.next() == Some("asc") {
            Order::Asc(key)
        } else {
            Order::Desc(key)
        });
    }
    if out.is_empty() {
        out.push(Order::Desc("#task".into()));
    }
    out
}

fn find<'a>(v: &'a J, key: &str) -> Option<&'a J> {
    match v {
        J::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find(x, key))),
        J::Array(a) => a.iter().find_map(|x| find(x, key)),
        _ => None,
    }
}

fn schedule_query(
    from_ms: i64,
    until_ms: i64,
    zone: &str,
    order_text: &str,
    source: &str,
) -> Result<protein::Protein, String> {
    let filter: Vec<protein::Predicate> = if source.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(source).map_err(|e| format!("Invalid clock schedule source: {e}"))?
    };
    let window = nucleus::projection::Window {
        from_ms,
        until_ms,
        timezone: zone.to_string(),
    };
    let mut query = protein::schedule::query(window, filter);
    query.order = order(order_text);
    Ok(query)
}

fn entry(r: &J) -> Option<J> {
    let text = |k: &str| r.get(k).and_then(J::as_str);
    if text("kind") == Some("projection-status") {
        let s = r.get("status")?;
        let kind = s.get("kind").and_then(J::as_str).unwrap_or("");
        let code = match kind {
            "incomplete" => format!(
                "incomplete:{}",
                s.get("reason")
                    .and_then(|x| x.get("kind"))
                    .and_then(J::as_str)
                    .unwrap_or("")
            ),
            other => other.to_string(),
        };
        return Some(
            json!({ "uid": "projection-status", "origin": "status", "schedule_status": code }),
        );
    }
    if text("kind") != Some("schedule-entry") {
        return None;
    }
    let origin = r.get("origin").cloned().unwrap_or(J::Null);
    let kind = origin.get("kind").and_then(J::as_str).unwrap_or("manual");
    let occurrence = origin.get("occurrence").filter(|o| !o.is_null());
    let shown = match kind {
        "manual" if occurrence.is_some() => "recurring",
        k => k,
    };
    let rule = find(&origin, "rule_uid").cloned().unwrap_or(J::Null);
    let intended = find(&origin, "intended_at_ms").cloned().unwrap_or(J::Null);
    let alloc = origin.get("allocation").filter(|a| !a.is_null());
    let time = r.get("time").cloned().unwrap_or(J::Null);
    Some(json!({
        "uid": r.get("uid"),
        "head": r.get("head"),
        "quantity": r.get("quantity"),
        "source_record": r.get("record_uid"),
        "origin": shown,
        "schedule_category": r.get("category"),
        "from_ms": time.get("from_ms"),
        "until_ms": time.get("until_ms"),
        "schedule_preview": r.get("preview"),
        "queue_offset_ms": alloc.and_then(|a| a.get("cursor_offset_ms")),
        "queue_duration_ms": alloc.and_then(|a| a.get("duration_ms")),
        "estimate_min": r.get("estimate_min"),
        "start_date": r.get("start_date"),
        "due_date": r.get("due_date"),
        "intended_at_ms": intended,
        "origin_rule": rule,
    }))
}

async fn work_log(engine: &engine::Engine, reference: &str) -> Result<Vec<J>, String> {
    let r = lince_life::queries::reference(reference);
    if r.is_empty() {
        return Ok(Vec::new());
    }
    let by = if r.starts_with("r_") {
        json!({ "uid_eq": r })
    } else {
        json!({ "slug_eq": r })
    };
    let query = json!({ "source": "record", "where": [by], "fields": ["uid", "head", "work_logs", "spent_seconds", "running_since"], "limit": 1 });
    let protein: protein::Protein = serde_json::from_value(query).map_err(failed)?;
    let rows = protein::execute(&engine.store, &protein)
        .await
        .map_err(failed)?;
    Ok(rows
        .iter()
        .take(1)
        .map(|r| json!({ "uid": r.get("uid"), "head": r.get("head"), "work_logs": r.get("work_logs"), "spent_seconds": r.get("spent_seconds"), "running_since": r.get("running_since") }))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_rows_get_lifes_names() {
        let manual = json!({"uid": "manual:r_a", "kind": "schedule-entry", "record_uid": "r_a", "head": "Review", "quantity": "-1", "category": "timed",
            "time": {"from_ms": 10, "until_ms": 20}, "preview": false, "origin": {"kind": "need", "allocation": {"cursor_offset_ms": 5, "duration_ms": 10}}, "estimate_min": 30});
        let e = entry(&manual).expect("an entry");
        assert_eq!(e["origin"], "need");
        assert_eq!(e["source_record"], "r_a");
        assert_eq!(
            (e["from_ms"].clone(), e["until_ms"].clone()),
            (json!(10), json!(20))
        );
        assert_eq!(
            (e["queue_offset_ms"].clone(), e["queue_duration_ms"].clone()),
            (json!(5), json!(10))
        );
        let admitted = json!({"uid": "occurrence:k:1:e:r_b", "kind": "schedule-entry", "record_uid": "r_b", "category": "timed", "time": {"from_ms": 1},
            "origin": {"kind": "manual", "occurrence": {"record": "r_b", "occurrence": {"rule_uid": "k_1", "revision": 1, "event_id": "e", "frequency": null, "intended_at_ms": 7}, "consequence": 0}}});
        let e = entry(&admitted).expect("an entry");
        assert_eq!(
            (
                e["origin"].clone(),
                e["origin_rule"].clone(),
                e["intended_at_ms"].clone()
            ),
            (json!("recurring"), json!("k_1"), json!(7))
        );
        let status = json!({"uid": "projection-status", "kind": "projection-status", "status": {"kind": "incomplete", "base_ms": 0, "reason": {"kind": "rule-failure"}}});
        assert_eq!(
            entry(&status).expect("the status")["schedule_status"],
            "incomplete:rule-failure"
        );
        assert!(entry(&json!({"kind": "record"})).is_none());
        for k in [
            "source_record",
            "origin",
            "schedule_category",
            "from_ms",
            "until_ms",
            "schedule_preview",
            "queue_offset_ms",
            "queue_duration_ms",
            "estimate_min",
            "intended_at_ms",
            "origin_rule",
            "schedule_status",
            "work_logs",
            "spent_seconds",
            "running_since",
        ] {
            assert!(crate::fields::id(k).is_some(), "{k} is in the catalogue");
        }
    }

    #[test]
    fn the_work_order_defaults_to_task_descending() {
        use protein::Order;
        assert_eq!(order(""), vec![Order::Desc("#task".into())]);
        assert_eq!(
            order("#priority asc, #task desc"),
            vec![Order::Asc("#priority".into()), Order::Desc("#task".into())]
        );
    }

    #[test]
    fn actions_become_the_backends_mutations() {
        use engine::record_change::Mutation;
        assert!(matches!(
            mutation(&LifeAction::Timer { running: true }),
            Some(Mutation::Timer { running: true })
        ));
        match mutation(&LifeAction::WorkLog {
            id: "work.log:1".into(),
            start: "2026-11-27T10:00:00Z".into(),
            end: None,
        }) {
            Some(Mutation::WorkLog { log_id, value }) => {
                assert_eq!(log_id, "work.log:1");
                assert_eq!(
                    value,
                    Some(json!({"start": "2026-11-27T10:00:00Z", "end": null}))
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            mutation(&LifeAction::DeleteWorkLog {
                id: "work.log:1".into()
            }),
            Some(Mutation::WorkLog { value: None, .. })
        ));
        assert!(
            mutation(&LifeAction::DeleteRule).is_none(),
            "a Karma action is an engine action"
        );
        assert!(matches!(
            engine_action(
                &LifeAction::PauseRule {
                    revision: 3,
                    paused: true
                },
                Some("k_1".into())
            ),
            Some(Ok(engine::actions::Action::SetRecurrencePaused {
                expected_revision: 3,
                paused: true,
                ..
            }))
        ));
        assert!(matches!(
            engine_action(&LifeAction::DeleteRule, None),
            Some(Err(_))
        ));
        assert!(engine_action(&LifeAction::Timer { running: true }, None).is_none());
        let r = karma_rule(
            &json!({"uid": "k_1", "name": "Pay", "slug": "pay", "revision": 4, "state": "paused", "fields": [{"uid": "f1", "kind": "threshold", "source": ">0", "revision": 2}, {"uid": "f2", "kind": "condition", "source": "@balance", "revision": 5}]}),
        );
        assert_eq!(
            (
                r["rule_state"].clone(),
                r["karma_condition"].clone(),
                r["karma_threshold"].clone(),
                r["karma_consequence"].clone()
            ),
            (json!("paused"), json!("@balance"), json!(">0"), J::Null)
        );
        assert_eq!(
            r["karma_links"],
            json!([["f2", 5], ["f1", 2], null]),
            "K33: each field's shared field, by kind"
        );
    }
}
