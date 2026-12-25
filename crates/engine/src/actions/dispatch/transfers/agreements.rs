use super::super::{
    Action, ActionOutcome, ControlFlow, DateTime, DispatchOutcome, Engine, EngineError, Utc,
    VerifiedActionAuthorship, invalid_dispatch, transfer_request_id_conflict,
};

impl Engine {
    pub(in super::super) async fn dispatch_transfers_agreements(
        &self,
        action: Action,
        actor: Option<String>,
        now: DateTime<Utc>,
        verified_authorship: Option<VerifiedActionAuthorship>,
    ) -> DispatchOutcome {
        let mut outcome = ActionOutcome::default();
        match action {
            Action::CreateTransfer { .. } => {
                return Err(EngineError::Conflict {
                    code: "transfer_draft_action_required",
                    message:
                        "use create-transfer-draft so the initial terms are atomic and revisioned"
                            .into(),
                });
            }
            Action::AddParty { .. } => {
                return Err(EngineError::Conflict {
                    code: "transfer_invitation_required",
                    message: "a Person becomes a transfer party only by accepting an invitation"
                        .into(),
                });
            }
            Action::AddPromiseToTransfer { .. } => {
                return Err(EngineError::Conflict {
                    code: "transfer_phase_1_not_available",
                    message: "adding a promise requires the revision-safe draft edit workflow"
                        .into(),
                });
            }
            Action::AgreeTransfer { .. } => {
                return Err(EngineError::Conflict {
                    code: "signed_transfer_agreement_action_required",
                    message: "use set-transfer-agreement-level with expected_revision, request_id, and the acting Person"
                        .into(),
                });
            }
            Action::SetTransferAgreementLevel {
                transfer,
                expected_revision,
                request_id,
                person,
                level,
            } => {
                if level > 2 {
                    return Err(EngineError::Consequence(
                        "agreement level must be 0, 1, or 2".into(),
                    ));
                }
                let transfer = self.resolve(&transfer).await?;
                self.require_permission(actor.as_deref(), "transfer:update")
                    .await?;
                let acting = self
                    .transfer_action_person(actor.as_deref(), person.as_deref(), None)
                    .await?;
                if let Some(event) =
                    store::transfers::agreement_event_for_request(&self.store.pool, &request_id)
                        .await?
                {
                    if event.transfer_uid != transfer
                        || event.revision != expected_revision
                        || event.person_uid != acting
                        || event.to_level != level
                    {
                        return Err(transfer_request_id_conflict());
                    }
                    outcome.created = Some(event.uid);
                    return Ok(ControlFlow::Break(outcome));
                }
                if store::transfers::party_for_actor(&self.store.pool, &transfer, &acting)
                    .await?
                    .is_none()
                {
                    return Err(EngineError::Forbidden(
                        "agreement may be authored only by an accepted Transfer participant".into(),
                    ));
                }
                if store::transfers::revision_for_request(&self.store.pool, &request_id)
                    .await?
                    .is_some()
                    || store::transfers::invitation_event_for_request(&self.store.pool, &request_id)
                        .await?
                        .is_some()
                {
                    return Err(transfer_request_id_conflict());
                }
                self.require_verified_transfer_revision(&transfer, expected_revision)
                    .await?;
                let signer = self
                    .transfer_person_signer(&acting, verified_authorship.as_ref())
                    .await?;
                let commit = store::transfers::transition_agreement(
                    &self.store.pool,
                    store::transfers::AgreementTransitionInput {
                        transfer_uid: transfer.clone(),
                        expected_revision,
                        idempotency_key: request_id,
                        person_uid: acting,
                        to_level: level,
                        authorization_intent_uid: verified_authorship
                            .as_ref()
                            .map(|value| value.intent_uid.clone()),
                    },
                    now,
                    |hash| signer.as_ref().map(|value| value.sign_hash(hash)),
                )
                .await?;
                match commit {
                    store::transfers::AgreementTransitionCommit::Committed(committed) => {
                        outcome.facts = self.publish_committed_fact(committed.fact);
                        outcome.created = Some(committed.event.uid);
                    }
                    store::transfers::AgreementTransitionCommit::Replayed(replayed) => {
                        outcome.created = Some(replayed.event.uid);
                    }
                    store::transfers::AgreementTransitionCommit::Stale {
                        current_revision, ..
                    } => {
                        return Err(EngineError::Conflict {
                            code: "transfer_revision_stale",
                            message: format!(
                                "expected transfer revision {expected_revision}, current revision is {current_revision}"
                            ),
                        });
                    }
                }
            }
            Action::AssignTransferAgreementLevel {
                transfer,
                expected_revision,
                request_id,
                person,
                level,
                expected,
                expected_state,
            } => {
                let transfer = self.resolve(&transfer).await?;
                self.require_permission(actor.as_deref(), "transfer:update")
                    .await?;
                let acting = self
                    .transfer_action_person(actor.as_deref(), person.as_deref(), None)
                    .await?;
                self.require_verified_transfer_revision(&transfer, expected_revision)
                    .await?;
                let signer = self
                    .transfer_person_signer(&acting, verified_authorship.as_ref())
                    .await?;
                let result = store::transfers::assign_agreement(
                    &self.store.pool,
                    store::transfers::AgreementTargetInput {
                        transition: store::transfers::AgreementTransitionInput {
                            transfer_uid: transfer.clone(),
                            expected_revision,
                            idempotency_key: request_id,
                            person_uid: acting.clone(),
                            to_level: level,
                            authorization_intent_uid: verified_authorship
                                .as_ref()
                                .map(|value| value.intent_uid.clone()),
                        },
                        expected,
                        expected_state,
                    },
                    now,
                    |hash| signer.as_ref().map(|value| value.sign_hash(hash)),
                )
                .await
                .map_err(|error| match error {
                    store::StoreError::Protocol(ref message)
                        if matches!(
                            message.as_str(),
                            "transfer_agreement_source_changed" | "transfer_state_source_changed"
                        ) =>
                    {
                        crate::karma_transfer_actions::guard_error(error)
                    }
                    store::StoreError::Protocol(ref message)
                        if matches!(
                            message.as_str(),
                            "transfer_revision_stale"
                                | "transfer_agreement_target_request_conflict"
                        ) =>
                    {
                        EngineError::Conflict {
                            code: match message.as_str() {
                                "transfer_agreement_source_changed" => {
                                    "transfer_agreement_source_changed"
                                }
                                "transfer_revision_stale" => "transfer_revision_stale",
                                _ => "transfer_request_id_conflict",
                            },
                            message: message.clone(),
                        }
                    }
                    other => EngineError::Store(other),
                })?;
                outcome.created = result.changes.last().map(|change| change.uid.clone());
                outcome.data = Some(
                    serde_json::json!({"transfer":transfer,"person":acting,"before":result.before,"level":result.level,"changes":result.changes}),
                );
                if !result.replayed {
                    for fact in result.facts {
                        outcome.facts.extend(self.publish_committed_fact(fact));
                    }
                }
            }
            Action::PublishTransfer {
                transfer,
                expected_revision,
                request_id,
                person,
                expected,
                expected_state,
            } => {
                outcome = self
                    .publish_transfer_action(
                        transfer,
                        expected_revision,
                        request_id,
                        person,
                        expected,
                        expected_state,
                        actor.as_deref(),
                        now,
                        verified_authorship.as_ref(),
                    )
                    .await?;
            }
            Action::ConfirmTransfer { .. } => {
                return Err(EngineError::Conflict {
                    code: "transfer_phase_4_not_available",
                    message: "occurrence-specific confirmation is not available yet".into(),
                });
            }
            Action::SetRecordStockLimit {
                record,
                person,
                minimum,
                expected_version,
                request_id,
            } => {
                let acting = self
                    .transfer_action_person(actor.as_deref(), Some(&person), Some(&person))
                    .await?;
                let record = self.resolve(&record).await?;
                let signer = self
                    .transfer_person_signer(&acting, verified_authorship.as_ref())
                    .await?
                    .ok_or_else(|| {
                        EngineError::Forbidden(
                            "stock limits require the owner's signing key".into(),
                        )
                    })?;
                outcome.created = Some(
                    store::transfer_stock::set(
                        &self.store.pool,
                        store::transfer_stock::Input {
                            record,
                            person: acting,
                            minimum,
                            expected_version,
                            request_id,
                        },
                        now,
                        &signer.key_id,
                        &signer.public_key_b64(),
                        |hash| Some(signer.sign_hash(hash)),
                    )
                    .await?,
                );
            }
            _ => return Err(invalid_dispatch()),
        }
        Ok(ControlFlow::Continue(outcome))
    }
}
