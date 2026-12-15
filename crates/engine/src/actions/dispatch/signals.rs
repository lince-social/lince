// non-lean-yet

use super::{
    Action, ActionOutcome, ControlFlow, DateTime, DispatchOutcome, Engine, EngineError, Utc,
    invalid_dispatch,
};

impl Engine {
    pub(super) async fn dispatch_signals(
        &self,
        action: Action,
        actor: Option<String>,
        now: DateTime<Utc>,
    ) -> DispatchOutcome {
        let mut outcome = ActionOutcome::default();
        match action {
            Action::SignalEndpoints { request } => {
                outcome.data = Some(
                    self.signal_endpoint_request(request, actor.as_deref(), now)
                        .await?,
                );
            }
            Action::CreateSignal {
                slug,
                head,
                source_kind,
                source,
                schedule,
            } => {
                self.require_permission(actor.as_deref(), "organ:update")
                    .await?;
                let unit = match source_kind.as_str() {
                    "geist" => {
                        crate::karma_geist::require_operator()?;
                        let producer=crate::karma_geist::Producer::parse(&source)?;
                        if !schedule.is_empty() && !producer.arguments.is_empty() {
                            return Err(EngineError::Consequence("A fresh Rule calculation has no independent schedule".into()));
                        }
                        producer.unit
                    }
                    "command" => None,
                    _ => return Err(EngineError::Consequence("Unknown Signal producer".into())),
                };
                if !(source_kind == "geist" && schedule.is_empty())
                    && nucleus::parse_duration(&schedule)
                        .is_none_or(|seconds| seconds <= 0 || u32::try_from(seconds).is_err())
                {
                    return Err(EngineError::Consequence(
                        "Use a positive Signal sampling period or an event-driven Geist Signal"
                            .into(),
                    ));
                }
                outcome.created = Some(
                    store::misc::create_signal_for(
                        &self.store.pool,
                        store::misc::NewSignal {
                            slug: &slug,
                            head: &head,
                            source_kind: &source_kind,
                            source: &source,
                            schedule: &schedule,
                        },
                        actor.as_deref(),
                        unit.as_deref(),
                    )
                    .await?,
                );
            }
            _ => return Err(invalid_dispatch()),
        }
        Ok(ControlFlow::Continue(outcome))
    }
}
