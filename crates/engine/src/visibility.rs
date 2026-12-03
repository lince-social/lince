// non-lean-yet
// Scope: fn denied, mod tests.
// BeautifulRust (baseline lines):
// - [review: §3 Ownership] Check clones for ownership transfer or a borrow. Sites 333, 559.
// - [review: §5 Panics] Prove runtime index bounds or use checked access on fallible input. Sites
//   425.
// - [Clippy probe: clippy::collapsible_if] this `if` statement can be collapsed. Sites 267.
// - [Clippy probe: clippy::indexing_slicing] Verify bounds or use checked access on fallible
//   inputs. Sites 425.
// - [Clippy probe: clippy::missing_errors_doc] State the observable failure cases for exported
//   functions. Sites 179, 400, 435, 445.
// - [Clippy probe: clippy::unnecessary_literal_unwrap] used `unwrap_or_default()` on `None` value.
//   Sites 270.
// - [rustc probe: missing_docs] Document the externally visible contracts where applicable. Sites
//   179, 400, 435, 445.

use crate::{Engine, EngineError, actions::ActionOutcome};
use nucleus::visibility::{Command, Context, Data, Policy};
use serde_json::{Value, json};

fn denied(message: &str) -> EngineError {
    EngineError::Forbidden(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use nucleus::visibility::Condition;

    #[tokio::test]
    async fn saved_places_and_policy_configuration_stay_out_of_foreign_sync() {
        let engine = Engine::open_memory().await.unwrap();
        let record = engine
            .act(
                Action::CreateRecord {
                    slug: None,
                    kind: nucleus::RecordKind::Plain,
                    head: "Meet".into(),
                    body: String::new(),
                    quantity: -1.0,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        engine
            .act(
                Action::SetPlace {
                    target: record.clone(),
                    lat: -23.5,
                    lon: -46.6,
                    address: None,
                },
                None,
            )
            .await
            .unwrap();
        let peer = nucleus::new_uid("r");
        store::organs::add_contact(&engine.store.pool, &peer, None, "Passenger", "", 1)
            .await
            .unwrap();
        store::organs::set_trust(&engine.store.pool, &peer, "known")
            .await
            .unwrap();
        engine
            .act(
                Action::SetSyncPolicy {
                    interval_secs: None,
                    target: peer.clone(),
                    sync_in: true,
                    sync_out: true,
                },
                None,
            )
            .await
            .unwrap();
        let local = store::organs::local(&engine.store.pool)
            .await
            .unwrap()
            .unwrap()
            .uid;
        let cell = store::cells::local(&engine.store.pool)
            .await
            .unwrap()
            .unwrap()
            .uid;
        engine
            .set_organ_signer(crate::trust::Signer::generate(
                &local,
                &crate::roster::cell_key_id(&cell),
            ))
            .await
            .unwrap();
        let vector = vec![store::sync_ops::VectorEntry {
            actor_cell: cell,
            max_hlc: 0,
        }];
        let page = engine.export_sync_page(&peer, &vector, 2000).await.unwrap();
        assert!(!page.batch.ops.iter().any(|op| op.tbl == "data_visibility"));
        assert!(!page.batch.ops.iter().any(|op| op.uid == record));
        assert!(
            !serde_json::to_string(&page.batch)
                .unwrap()
                .contains("-23.5")
        );
        let page = engine
            .export_sync_page(&local, &vector, 2000)
            .await
            .unwrap();
        assert!(
            page.batch
                .ops
                .iter()
                .any(|op| op.tbl == "data_visibility" && op.uid == record)
        );
        assert!(
            serde_json::to_string(&page.batch)
                .unwrap()
                .contains("-23.5")
        );
        engine
            .visibility_request(
                Command::Save {
                    record_uid: record.clone(),
                    data: Data::Place,
                    policy: Policy {
                        include: vec![Condition {
                            organs: vec![peer.clone()],
                            ..Default::default()
                        }],
                        exclude: vec![],
                    },
                    expected_revision: 1,
                },
                None,
            )
            .await
            .unwrap();
        let page = engine.export_sync_page(&peer, &vector, 2000).await.unwrap();
        assert!(!page.batch.ops.iter().any(|op| op.tbl == "data_visibility"));
        assert!(
            serde_json::to_string(&page.batch)
                .unwrap()
                .contains("-23.5")
        );
        let receiver = Engine::open_memory().await.unwrap();
        store::organs::add_contact(&receiver.store.pool, &local, None, "Sender", "", 1)
            .await
            .unwrap();
        store::organs::set_trust(&receiver.store.pool, &local, "known")
            .await
            .unwrap();
        receiver
            .act(
                Action::SetSyncPolicy {
                    interval_secs: None,
                    target: local.clone(),
                    sync_in: true,
                    sync_out: true,
                },
                None,
            )
            .await
            .unwrap();
        let private = engine
            .export_sync_page(&local, &vector, 2000)
            .await
            .unwrap()
            .batch
            .ops
            .into_iter()
            .filter(|op| op.tbl == "data_visibility")
            .collect();
        receiver
            .receive_sync_batch(
                &local,
                &crate::sync::OpBatch {
                    from_organ: local.clone(),
                    ops: private,
                },
            )
            .await
            .unwrap();
        assert!(
            store::data_visibility::policy(&receiver.store.pool, &record, Data::Place)
                .await
                .unwrap()
                .is_none()
        );
    }
}

impl Engine {
    pub async fn visibility_request(
        &self,
        request: Command,
        actor: Option<&str>,
    ) -> Result<ActionOutcome, EngineError> {
        self.require_permission(actor, "record:read").await?;
        let (token, data) = match &request {
            Command::Context { record_uid, data }
            | Command::Save {
                record_uid, data, ..
            } => (record_uid, *data),
        };
        let local = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| denied("Local Organ unavailable"))?;
        let record = if token.is_empty() {
            String::new()
        } else {
            self.resolve(token).await?
        };
        if !record.is_empty() {
            self.refuse_unreadable(actor, std::slice::from_ref(&record))
                .await?;
            let row = store::records::get(&self.store.pool, &record)
                .await?
                .ok_or_else(|| denied("Record unavailable"))?;
            let replicated: bool = store::sqlx::query_scalar(
                "SELECT replica_root IS NOT NULL FROM record WHERE uid=?",
            )
            .bind(&record)
            .fetch_one(&self.store.pool)
            .await?;
            if row
                .organ_uid
                .as_deref()
                .is_some_and(|organ| organ != local.uid)
                || replicated
            {
                return Err(denied("Manage visibility at the Record's owning Organ"));
            }
        }
        self.require_permission(actor, "permission:assign").await?;
        if data == Data::LiveLocation && !record.is_empty() {
            let authority = self.location_authority(&record).await?;
            if authority != self.location_node_id()? {
                let data = self
                    .location_network()?
                    .location_request(
                        &authority,
                        nucleus::location::PeerRequest::Visibility {
                            command: request,
                            person: actor.map(str::to_owned),
                        },
                    )
                    .await?;
                return Ok(ActionOutcome {
                    data: Some(data),
                    ..Default::default()
                });
            }
        }
        let location = if data == Data::LiveLocation {
            store::location::settings(&self.store.pool, &record).await?
        } else {
            None
        };
        if location
            .as_ref()
            .is_some_and(|settings| actor.is_some_and(|actor| actor != settings.controller_uid))
        {
            return Err(denied(
                "Only the location controller can manage its visibility",
            ));
        }
        if let Command::Save {
            policy,
            expected_revision,
            ..
        } = request
        {
            if record.is_empty() {
                return Err(denied("Choose a Record first"));
            }
            policy
                .validate_for(data)
                .map_err(|error| EngineError::Consequence(error.into()))?;
            self.require_permission(actor, "record:update").await?;
            let controller = None;
            if let Some(saved) =
                store::data_visibility::policy(&self.store.pool, &record, data).await?
            {
                if saved.controller_uid != controller.unwrap_or_default() {
                    return Err(denied("Visibility belongs to another controller"));
                }
            }
            let mut tx = store::write_tx(&self.store.pool).await?;
            self.require_permission_on(&mut tx, actor, "permission:assign")
                .await?;
            self.require_permission_on(&mut tx, actor, "record:update")
                .await?;
            self.require_permission_on(&mut tx, actor, "record:read")
                .await?;
            for person in policy
                .include
                .iter()
                .chain(&policy.exclude)
                .flat_map(|condition| &condition.persons)
            {
                if !store::people::is_active_on(&mut tx, person).await? {
                    return Err(denied("Choose an active Person identity for visibility"));
                }
            }
            let owned: bool = store::sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM record r JOIN record o ON o.slug='local-organ' AND o.kind='organ' AND o.deleted_at IS NULL WHERE r.uid=? AND r.deleted_at IS NULL AND r.replica_root IS NULL AND (r.organ_uid IS NULL OR r.organ_uid=o.uid))")
                .bind(&record).fetch_one(&mut *tx).await?;
            if !owned {
                return Err(denied("Record ownership changed; reload visibility"));
            }
            if actor.is_some() {
                let graph = crate::access::policy_graph_on(&mut tx, std::slice::from_ref(&record))
                    .await
                    .map_err(|error| denied(&error.to_string()))?;
                if !self
                    .readable_on(&mut tx, actor, &graph)
                    .await?
                    .contains(&record)
                {
                    return Err(denied("The Record is no longer readable"));
                }
                if data == Data::LiveLocation {
                    let owner: Option<String> = store::sqlx::query_scalar(
                        "SELECT controller_uid FROM location_settings WHERE record_uid=?",
                    )
                    .bind(&record)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if owner.as_deref().is_some_and(|owner| Some(owner) != actor) {
                        return Err(denied(
                            "Only the location controller can manage its visibility",
                        ));
                    }
                }
            }
            let revision = store::data_visibility::save_on(
                &mut tx,
                &record,
                data,
                controller,
                &policy,
                expected_revision,
            )
            .await?;
            let saved = nucleus::visibility::SavedPolicy {
                controller_uid: String::new(),
                revision,
                policy: policy.clone(),
            };
            store::sync_ops::log_local_tx(
                &mut tx,
                "data_visibility",
                &record,
                data.as_str(),
                store::sync_ops::OpKind::Set,
                Some(serde_json::to_string(&saved)?),
            )
            .await?;
            store::sqlx::query(
                "UPDATE organ_contact SET share_seen_seq=NULL WHERE share_protein IS NOT NULL",
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        let mut records = Vec::new();
        let choices: Vec<(String, String)> = store::sqlx::query_as("SELECT uid,head FROM record WHERE deleted_at IS NULL AND replica_root IS NULL AND (organ_uid IS NULL OR organ_uid=?) ORDER BY head,uid LIMIT 256")
            .bind(&local.uid).fetch_all(&self.store.pool).await?;
        for (uid, label) in choices {
            if self.may_read_record(actor, &uid).await? {
                records.push(nucleus::location::Choice {
                    uid,
                    label,
                    node_id: None,
                });
            }
        }
        let mut organs = Vec::new();
        for organ in store::data_visibility::organs(&self.store.pool).await? {
            if self.may_read_record(actor, &organ.uid).await? {
                organs.push(organ);
            }
        }
        let saved = store::data_visibility::policy(&self.store.pool, &record, data).await?;
        let mut persons = Vec::new();
        let choices: Vec<(String, String)> = store::sqlx::query_as(
            "SELECT uid,head FROM record WHERE kind='person' AND deleted_at IS NULL ORDER BY head,uid LIMIT 256",
        )
        .fetch_all(&self.store.pool)
        .await?;
        for (uid, label) in choices {
            if store::people::is_active(&self.store.pool, &uid).await?
                && self.may_read_record(actor, &uid).await?
            {
                persons.push(nucleus::location::Choice {
                    uid,
                    label,
                    node_id: None,
                });
            }
        }
        Ok(ActionOutcome {
            data: Some(serde_json::to_value(Context {
                record_uid: record,
                data,
                saved,
                organs,
                persons,
                records,
            })?),
            ..Default::default()
        })
    }

    pub async fn organ_visibility(
        &self,
        record: &str,
        data: Data,
        organ: &str,
    ) -> Result<nucleus::visibility::Decision, EngineError> {
        self.principal_visibility(record, data, organ, None).await
    }

    pub(crate) async fn principal_visibility(
        &self,
        record: &str,
        data: Data,
        organ: &str,
        person: Option<&str>,
    ) -> Result<nucleus::visibility::Decision, EngineError> {
        let proximity = store::data_visibility::proximity(&self.store.pool, organ).await?;
        let policy = store::data_visibility::policy(&self.store.pool, record, data)
            .await?
            .map_or_else(Policy::default, |saved| saved.policy);
        let mut decision = policy.decide_principal(organ, person, proximity);
        let named_person = person.is_some()
            && decision
                .included_by
                .iter()
                .any(|index| !policy.include[*index].persons.is_empty());
        let blocked = store::organs::contact(&self.store.pool, organ)
            .await?
            .is_some_and(|contact| contact.trust == "blocked");
        if blocked || (proximity.is_none() && !named_person) {
            decision.allowed = false;
        }
        Ok(decision)
    }

    pub async fn visibility_read(
        &self,
        organ: &str,
        record: &str,
        data: Data,
    ) -> Result<Value, EngineError> {
        self.visibility_read_principal(organ, None, record, data)
            .await
    }

    pub async fn visibility_read_authenticated(
        &self,
        admission: &store::session_access::DeviceAdmission,
        record: &str,
        data: Data,
    ) -> Result<Value, EngineError> {
        let mut connection = self.store.pool.acquire().await?;
        store::session_access::require_admission_on(&mut connection, admission).await?;
        drop(connection);
        let person = admission.authentication().person_uid();
        self.require_permission(Some(person), "record:read").await?;
        self.refuse_unreadable(Some(person), &[record.to_owned()])
            .await?;
        let organ = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| denied("Local Organ unavailable"))?;
        self.visibility_read_principal(&organ.uid, Some(person), record, data)
            .await
    }

    pub(crate) async fn visibility_read_principal(
        &self,
        organ: &str,
        person: Option<&str>,
        record: &str,
        data: Data,
    ) -> Result<Value, EngineError> {
        let decision = self
            .principal_visibility(record, data, organ, person)
            .await?;
        if !decision.allowed {
            return Err(denied("This Organ cannot view the selected Record data"));
        }
        if data == Data::Record {
            if let Some(person) = person {
                self.require_permission(Some(person), "record:read").await?;
                self.refuse_unreadable(Some(person), &[record.to_owned()])
                    .await?;
            }
            let rules = store::visibility::rules_for_target(&self.store.pool, record).await?;
            let whole_organ = |rule: &store::visibility::VisibilityRuleRow| {
                rule.subject_kind == "public"
                    || rule.subject_kind == "organ" && rule.subject_uid.as_deref() == Some(organ)
            };
            let restricted = rules.iter().any(|rule| {
                rule.field.is_some()
                    || rule.grant_level == "hidden" && whole_organ(rule)
                    || person.is_none() && matches!(rule.subject_kind.as_str(), "actor" | "role")
                    || !matches!(
                        rule.subject_kind.as_str(),
                        "public" | "organ" | "actor" | "role"
                    )
                    || !matches!(rule.grant_level.as_str(), "visible" | "hidden")
            }) || person.is_none()
                && rules.iter().any(|rule| rule.grant_level == "visible")
                && !rules
                    .iter()
                    .any(|rule| rule.grant_level == "visible" && whole_organ(rule));
            if restricted {
                return Err(denied("Record permissions restrict this view"));
            }
        }
        if data != Data::Record
            && store::data_visibility::policy(&self.store.pool, record, Data::Record)
                .await?
                .is_some()
            && !self
                .principal_visibility(record, Data::Record, organ, person)
                .await?
                .allowed
        {
            return Err(denied("The Record's visibility also restricts this data"));
        }
        if data == Data::LiveLocation {
            if let Some(person) = person {
                return Ok(serde_json::to_value(
                    self.location_person_view(person, record, organ).await?,
                )?);
            }
            return self.location_organ_view(organ, record).await;
        }
        let row = store::records::get(&self.store.pool, record)
            .await?
            .ok_or_else(|| denied("Record data unavailable"))?;
        let local = store::organs::local(&self.store.pool)
            .await?
            .ok_or_else(|| denied("Local Organ unavailable"))?;
        if row.organ_uid.as_deref().is_some_and(|uid| uid != local.uid) {
            return Err(denied("Read this data at the Record's owning Organ"));
        }
        let place_decision = if data == Data::Place {
            decision
        } else {
            self.principal_visibility(record, Data::Place, organ, person)
                .await?
        };
        let place = if place_decision.allowed {
            let targets: Vec<String> = store::sqlx::query_scalar("SELECT DISTINCT a.object_uid FROM record_assertion a JOIN vocabulary_role_concept b ON b.concept_uid=a.predicate_uid AND b.role_uid=? WHERE a.subject_uid=? AND a.retracted_at IS NULL AND a.role='ordinary' AND a.object_uid IS NOT NULL LIMIT 64")
                .bind(nucleus::vocabulary::SAVED_LOCATION_ROLE_UID).bind(record).fetch_all(&self.store.pool).await?;
            let mut visible = std::collections::HashSet::from([record.to_owned()]);
            let mut radii = std::collections::HashMap::new();
            for target in targets {
                let target_place = self
                    .principal_visibility(&target, Data::Place, organ, person)
                    .await?;
                if self
                    .principal_visibility(&target, Data::Record, organ, person)
                    .await?
                    .allowed
                    && target_place.allowed
                    && store::records::get(&self.store.pool, &target)
                        .await?
                        .is_some_and(|target| target.organ_uid.as_deref() == Some(&local.uid))
                {
                    radii.insert(target.clone(), target_place.radius_metres);
                    visible.insert(target);
                }
            }
            match store::places::saved_locations(&self.store.pool, Some(&visible))
                .await?
                .remove(record)
                .and_then(|location| location.selected)
            {
                Some(location) => {
                    let radius_metres = place_decision
                        .radius_metres
                        .max(radii.get(&location.record_uid).copied().flatten());
                    let point = nucleus::place::Place {
                        lat: location.latitude,
                        lon: location.longitude,
                    };
                    let point = if let Some(radius) = radius_metres {
                        nucleus::place::approximate(point, radius)
                            .ok_or_else(|| denied("Saved area unavailable"))?
                    } else {
                        point
                    };
                    let address = if radius_metres.is_some() {
                        None
                    } else if location.assertion_uid.is_some() {
                        Some(location.head)
                    } else {
                        store::sqlx::query_scalar::<_, Option<String>>("SELECT p.address FROM record r JOIN place p ON p.uid=r.place_uid WHERE r.uid=?")
                            .bind(record).fetch_optional(&self.store.pool).await?.flatten()
                    };
                    Some(
                        json!({"latitude":point.lat,"longitude":point.lon,"address":address,"radius_metres":radius_metres}),
                    )
                }
                None => None,
            }
        } else {
            None
        };
        if data == Data::Place {
            return Ok(json!({"record_uid":record,"place":place}));
        }
        Ok(
            json!({"record":{"uid":row.uid,"head":row.head,"body":row.body,"quantity":row.quantity.to_f64()},"place":place}),
        )
    }
}
