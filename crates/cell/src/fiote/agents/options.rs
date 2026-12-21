// non-lean-yet

use super::*;

pub(super) struct Preview {
    pub(super) config: acp::Config,
    pub connection: Arc<acp::Connection>,
    pub(super) session: acp::SessionOptions,
}

impl Agents {
    pub(super) async fn clear_options(&self, record: &str) {
        // A checked session can share the discovery connection. Dropping
        // this preview must leave its sign-in methods usable.
        self.options.lock().await.remove(record);
        if let Some(info) = self
            .info
            .lock()
            .await
            .get_mut(record)
            .and_then(Value::as_object_mut)
        {
            info.remove("configOptions");
        }
    }

    pub(super) async fn save_options(&self, record: &str, preview: Preview) -> Result<(), String> {
        let options =
            serde_json::to_value(&preview.session.options).map_err(|error| error.to_string())?;
        self.options.lock().await.insert(record.into(), preview);
        self.info
            .lock()
            .await
            .entry(record.into())
            .or_insert_with(|| json!({}))["configOptions"] = options;
        Ok(())
    }
}

impl Host {
    /// Whether `record`'s agent choices can change now. A reply being written does not stop
    /// them: it finishes as it started, and the change applies from the next one.
    pub(super) async fn options_available(&self, record: &str) -> Result<(), String> {
        self.record(record).await?;
        if self
            .agents
            .info
            .lock()
            .await
            .get(record)
            .is_some_and(|info| info["loginPending"] == true)
        {
            return Err("Finish the current agent login first.".into());
        }
        Ok(())
    }

    pub(in crate::fiote) async fn agent_options(
        &self,
        record: &str,
        mut config: acp::Config,
    ) -> Result<(), String> {
        self.can_check_agent(record).await?;
        let launch = self.agent_launch(record, &mut config).await?;
        let connection = acp::Connection::open(&launch).await?;
        let session = connection.options(&launch).await?;
        if self.load(record)?.and_then(|c| c.agent).as_ref() != Some(&config) {
            self.configure_agent(record, config.clone()).await?;
        }
        self.keep_checked_program(
            record,
            &config,
            CheckedAgent {
                connection,
                session: Some(session),
            },
        )
        .await
    }

    pub(in crate::fiote) async fn set_agent_option(
        &self,
        record: &str,
        option: &str,
        value: &Value,
    ) -> Result<(), String> {
        self.options_available(record).await?;
        let mut preview = self
            .agents
            .options
            .lock()
            .await
            .remove(record)
            .ok_or("Load this Fiote's choices before changing a setting.")?;
        if let Err(error) = self
            .change_agent_choice(record, &mut preview, option, value)
            .await
        {
            // A newer check may already have replaced the old preview.
            let mut discovery = self.agents.discovery.lock().await;
            if discovery
                .get(record)
                .is_some_and(|(_, connection)| Arc::ptr_eq(connection, &preview.connection))
            {
                discovery.remove(record);
                self.agents.info.lock().await.remove(record);
            }
            preview.connection.close();
            return Err(error);
        }
        self.agents.save_options(record, preview).await
    }

    async fn checked_configuration(
        &self,
        record: &str,
        preview: &Preview,
    ) -> Result<Configuration, String> {
        let saved = self.load(record)?.ok_or("Configure this agent first.")?;
        if saved.agent.as_ref() != Some(&preview.config)
            || self
                .agent_working_directory(record, preview.config.clone())
                .await?
                .directory
                != preview.connection.directory
        {
            return Err("Fiote settings or working folder changed. Load its choices again.".into());
        }
        Ok(saved)
    }

    /// Choosing a model must preserve an inherited folder and the enabled
    /// setting. Recheck both the program and folder after it replies.
    async fn change_agent_choice(
        &self,
        record: &str,
        preview: &mut Preview,
        option: &str,
        value: &Value,
    ) -> Result<(), String> {
        self.checked_configuration(record, preview).await?;
        preview
            .connection
            .set_option(&mut preview.session, option, value)
            .await?;
        let running = self.running.lock().await;
        self.options_available(record).await?;
        self.prepare(record).await?;
        let mut saved = self.checked_configuration(record, preview).await?;
        let current = preview.session.values();
        preview.config.options.insert(option.into(), value.clone());
        preview.config.options.retain(|id, value| {
            if let Some(actual) = current.get(id) {
                *value = actual.clone();
                true
            } else {
                false
            }
        });
        let mut launch = preview.config.clone();
        launch.directory.clone_from(&preview.connection.directory);
        launch.validate()?;
        saved.agent = Some(preview.config.clone());
        save(&self.path(record)?, &saved)?;
        self.agents.invalidate_check(record).await;
        self.agents
            .close_record_except(record, &runs::replies_of(&running, record))
            .await;
        Ok(())
    }
}
