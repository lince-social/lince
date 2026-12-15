//! Template names are inert. The local installer explicitly chooses an
//! active Program generation, a checked Act route, target and binding.

use std::collections::BTreeSet;

use nucleus::karma::{
    CandidateRoute, CanonicalHash, GeistBinding, InputSource, KarmaOccurrenceSource, NodeOperation,
    ProgramAst, TriggerSource,
};
use store::karma::{execution, occurrences, programs};

use super::{Engine, EngineError, Invocation, invalid};

impl Engine {
    async fn active_karma_program(
        &self,
        actor: Option<&str>,
        program: &str,
    ) -> Result<(programs::ProgramHandleRow, programs::ProgramRevisionRow), EngineError> {
        self.require_permission(actor, "karma:update").await?;
        self.require_permission(actor, "record:read").await?;
        self.require_karma_execution(Some(program)).await?;
        self.refuse_unreadable(actor, &[program.to_owned()]).await?;
        let handle = programs::get_handle(&self.store.pool, program)
            .await?
            .ok_or_else(|| invalid("Missing Karma Program"))?;
        if actor != handle.owner_person_uid.as_deref()
            || !execution::executes(&self.store.pool, program).await?
        {
            return Err(EngineError::Forbidden(
                "Only an executing Program's owner can install or run it".into(),
            ));
        }
        let hash = handle
            .active_revision_hash
            .as_ref()
            .ok_or_else(|| invalid("Activate the Program first"))?;
        let revision = programs::get_revision(&self.store.pool, hash)
            .await?
            .ok_or_else(|| invalid("Missing Program revision"))?;
        self.validate_program_reads(actor, &revision.program)
            .await?;
        Ok((handle, revision))
    }

    async fn validate_program_reads(
        &self,
        actor: Option<&str>,
        program: &ProgramAst,
    ) -> Result<(), EngineError> {
        let mut inputs = BTreeSet::new();
        for node in program.nodes.values() {
            let reference = match &node.operation {
                NodeOperation::Trigger {
                    source:
                        TriggerSource::Fact {
                            record: Some(record),
                            ..
                        },
                    ..
                }
                | NodeOperation::Input {
                    source: InputSource::RecordQuantity { record },
                    ..
                } => record,
                NodeOperation::Trigger {
                    source: TriggerSource::Signal { signal },
                    ..
                }
                | NodeOperation::Input {
                    source: InputSource::Signal { signal },
                    ..
                } => signal,
                NodeOperation::Trigger {
                    source: TriggerSource::Decision { decision },
                    ..
                } => decision,
                NodeOperation::Trigger {
                    source: TriggerSource::Receipt { receipt },
                    ..
                } => receipt,
                NodeOperation::Trigger {
                    source: TriggerSource::Frequency { frequency },
                    ..
                } => frequency,
                NodeOperation::Input {
                    source: InputSource::SavedProtein { view },
                    ..
                } => view,
                NodeOperation::Input {
                    source: InputSource::CapturedFact { fact },
                    ..
                } => {
                    let fact = store::facts::get(&self.store.pool, fact.target.as_str())
                        .await?
                        .ok_or_else(|| invalid("Captured Fact unavailable"))?;
                    inputs.insert(fact.record_uid);
                    continue;
                }
                _ => continue,
            };
            inputs.insert(reference.target.as_str().to_owned());
        }
        self.refuse_unreadable_karma_inputs(actor, &inputs.into_iter().collect::<Vec<_>>())
            .await
    }

    pub async fn trigger_karma_program(
        &self,
        actor: Option<&str>,
        program: &str,
        request: &str,
    ) -> Result<String, EngineError> {
        super::require_operator()?;
        let (handle, revision) = self.active_karma_program(actor, program).await?;
        if !revision.program.nodes.values().any(|node| {
            matches!(
                node.operation,
                NodeOperation::Trigger {
                    source: TriggerSource::Manual,
                    ..
                }
            )
        }) {
            return Err(invalid("Program has no Manual trigger"));
        }
        let hash = store::karma::events::manual(
            &self.store.pool,
            program,
            handle.handle_revision,
            request,
            nucleus::execution::now(),
        )
        .await?;
        self.notify_karma_deadline_change();
        Ok(hash)
    }

    pub async fn bind_karma_geist(
        &self,
        actor: Option<&str>,
        program: &str,
        template: &str,
        target: &str,
        binding: Option<GeistBinding>,
    ) -> Result<(), EngineError> {
        super::require_operator()?;
        self.require_permission(actor, "karma:update").await?;
        let Some(binding) = binding else {
            // Revocation remains available on stopped devices and paused Programs.
            store::sqlx::query("DELETE FROM karma_geist_route WHERE program_uid = ? AND template = ? AND actor IS ? AND target = ?")
                .bind(program).bind(template).bind(actor).bind(target)
                .execute(&self.store.pool).await?;
            return Ok(());
        };
        if !binding.inputs.is_empty() {
            return Err(invalid("Map Program inputs on the typed candidate ports"));
        }
        let (handle, revision) = self.active_karma_program(actor, program).await?;
        if !revision.program.nodes.values().any(|node| {
            matches!(&node.operation,
            NodeOperation::RouteCandidate { template: slug, route: CandidateRoute::Act, .. }
                if slug.as_str() == template)
        }) {
            return Err(invalid("Choose an Act template in this Program revision"));
        }
        self.refuse_unreadable_karma_inputs(actor, &[target.to_string()])
            .await?;
        self.require_karma_execution(Some(target)).await?;
        self.authorize_rule_target(target, actor).await?;
        self.authorize_geist_signal(actor, &binding).await?;
        let installed = store::sqlx::query(
            "INSERT INTO karma_geist_route(program_uid,revision,generation,template,target,actor,binding,route_id,first_sequence,after_inbox)
             SELECT record_uid,active_revision_hash,handle_revision,?,?,?,?,?,
                    (SELECT next_sequence FROM karma_occurrence_sequence WHERE singleton = 1),
                    (SELECT coalesce(max(seq), 0) FROM karma_event_inbox)
             FROM karma_program
              WHERE record_uid = ? AND active_revision_hash = ? AND handle_revision = ?
             ON CONFLICT(program_uid,template) DO UPDATE SET
              revision = excluded.revision, generation = excluded.generation, target = excluded.target,
              actor = excluded.actor, binding = excluded.binding, route_id = excluded.route_id,
              first_sequence = excluded.first_sequence, after_inbox = excluded.after_inbox
             WHERE revision <> excluded.revision OR generation <> excluded.generation
                OR target <> excluded.target OR actor IS NOT excluded.actor OR binding <> excluded.binding"
        )
            .bind(template).bind(target).bind(actor).bind(serde_json::to_string(&binding)?)
            .bind(nucleus::new_uid("e")).bind(program).bind(revision.revision_hash.as_str())
            .bind(i64::try_from(handle.handle_revision).map_err(|_| invalid("Program generation overflow"))?)
            .execute(&self.store.pool).await?;
        if installed.rows_affected() != 1 {
            let current: bool = store::sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM karma_geist_route k JOIN karma_program p
                    ON p.record_uid = k.program_uid AND p.active_revision_hash = k.revision
                      AND p.handle_revision = k.generation
                    WHERE k.program_uid = ? AND k.template = ? AND k.actor IS ?
                      AND k.target = ? AND k.binding = ? AND k.revision = ?)",
            )
            .bind(program)
            .bind(template)
            .bind(actor)
            .bind(target)
            .bind(serde_json::to_string(&binding)?)
            .bind(revision.revision_hash.as_str())
            .fetch_one(&self.store.pool)
            .await?;
            if !current {
                return Err(invalid("Program changed while installing the binding"));
            }
        }
        self.notify_query_changed();
        Ok(())
    }

    pub(super) async fn revalidate_program_route(
        &self,
        request: &Invocation,
        route: &str,
        revision: &str,
        compare_values: bool,
    ) -> Result<(), EngineError> {
        let actor = request.actor.as_deref();
        let (handle, current) = self.active_karma_program(actor, &request.rule).await?;
        let binding: Option<String> = store::sqlx::query_scalar(
            "SELECT binding FROM karma_geist_route WHERE route_id = ? AND program_uid = ?
             AND revision = ? AND target = ? AND actor IS ?",
        )
        .bind(route)
        .bind(&request.rule)
        .bind(revision)
        .bind(&request.target)
        .bind(actor)
        .fetch_optional(&self.store.pool)
        .await?;
        if current.revision_hash.as_str() != revision
            || handle.handle_revision != request.generation
            || binding
                .as_deref()
                .map(serde_json::from_str::<GeistBinding>)
                .transpose()?
                .as_ref()
                != Some(&request.binding)
        {
            return Err(invalid(
                "Program or installed binding changed before delivery",
            ));
        }
        let hash = CanonicalHash::parse(&request.occurrence)
            .map_err(|error| invalid(error.to_string()))?;
        let source = occurrences::get(&self.store.pool, &hash)
            .await?
            .ok_or_else(|| invalid("Missing Program occurrence"))?;
        if compare_values {
            let member = nucleus::karma::ProgramEpochMember::new(
                &request.rule,
                current.revision_hash,
                request.generation,
            )
            .map_err(|error| invalid(error.to_string()))?;
            if !store::karma::runs::current_inputs(
                &self.store.pool,
                &source,
                &member,
                self,
                nucleus::execution::now(),
            )
            .await?
            {
                return Err(invalid("Program input changed or expired during delivery"));
            }
        }
        if let KarmaOccurrenceSource::Event { event } = source.envelope.source {
            self.refuse_unreadable_karma_inputs(actor, &[event.subject])
                .await?;
        }
        Ok(())
    }
}
