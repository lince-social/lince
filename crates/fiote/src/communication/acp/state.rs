use super::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionState {
    pub options: Vec<SessionConfigOption>,
    pub commands: Vec<AvailableCommand>,
    pub plan: Option<Plan>,
    pub usage: Option<UsageUpdate>,
    #[serde(default)]
    pub usage_updated_ms: u64,
}

impl SessionState {
    pub(super) fn update(&mut self, update: &SessionUpdate) {
        match update {
            SessionUpdate::ConfigOptionUpdate(update) => {
                self.options = update.config_options.clone();
            }
            SessionUpdate::AvailableCommandsUpdate(update) => {
                self.commands = update.available_commands.clone();
            }
            SessionUpdate::Plan(plan) => self.plan = Some(plan.clone()),
            SessionUpdate::UsageUpdate(usage) if self.usage.as_ref() != Some(usage) => {
                self.usage = Some(usage.clone());
                self.usage_updated_ms = nucleus::operation::now_ms();
            }
            _ => {}
        }
    }
}

impl Connection {
    pub async fn state(&self, session: &str) -> SessionState {
        self.states
            .lock()
            .await
            .get(session)
            .cloned()
            .unwrap_or_default()
    }

    pub(super) async fn remember_options(&self, session: &SessionOptions) {
        let mut states = self.states.lock().await;
        if states.len() < 16 || states.contains_key(&session.session) {
            states.entry(session.session.clone()).or_default().options = session.options.clone();
        }
    }

    pub async fn change_option(
        &self,
        session: &str,
        id: &str,
        value: &Value,
    ) -> Result<(), String> {
        let mut options = SessionOptions {
            session: session.into(),
            options: self.state(session).await.options,
        };
        self.set_option(&mut options, id, value).await
    }
}

impl SessionState {
    pub fn should_compact(&self, limit_bytes: Option<usize>) -> bool {
        let Some(usage) = &self.usage else {
            return false;
        };
        if usage.size == 0
            || !self
                .commands
                .iter()
                .any(|command| command.name == "compact" && command.input.is_none())
        {
            return false;
        }
        let capacity = limit_bytes.map_or(usage.size, |limit| usage.size.min((limit / 3) as u64));
        crate::conversation::should_compact(usage.used, capacity)
    }

    pub fn usage_report(&self, id: &str, source: &str) -> Option<nucleus::operation::Usage> {
        let usage = self.usage.as_ref()?;
        Some(nucleus::operation::Usage {
            id: id.into(),
            source: source.into(),
            scope: "cumulative session".into(),
            updated_ms: self.usage_updated_ms,
            context_used: Some(usage.used),
            context_capacity: Some(usage.size),
            cost: usage
                .cost
                .as_ref()
                .filter(|cost| cost.amount.is_finite() && cost.amount >= 0.0)
                .map(|cost| nucleus::operation::Cost {
                    amount: cost.amount,
                    currency: cost.currency.clone(),
                    estimated: false,
                }),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_requires_an_offered_command_and_reported_budget_pressure() {
        let mut state = SessionState::default();
        let command = |name: &str| {
            serde_json::from_value(json!({"name":name,"description":"Agent command"})).unwrap()
        };
        state.commands.push(command("compact"));
        assert!(!state.should_compact(None));
        state.usage = Some(serde_json::from_value(json!({"used":7999,"size":10000})).unwrap());
        assert!(!state.should_compact(None));
        assert!(state.should_compact(Some(9_000)));
        state.usage.as_mut().unwrap().used = 8000;
        assert!(state.should_compact(None));
        state.commands = vec![command("clear")];
        assert!(!state.should_compact(None));
        state.commands = vec![command("compact")];
        state.usage.as_mut().unwrap().size = 0;
        assert!(!state.should_compact(Some(9_000)));
    }
}
