// non-lean-yet

use super::*;

impl Host {
    pub(in crate::fiote) async fn can_check_agent(&self, record: &str) -> Result<(), String> {
        self.options_available(record).await?;
        let full = {
            let discovery = self.agents.discovery.lock().await;
            discovery.len() >= 16 && !discovery.contains_key(record)
        };
        if full {
            return Err("Close other agent connections with /lock before checking another.".into());
        }
        let options = self.agents.options.lock().await;
        if options.len() >= 16 && !options.contains_key(record) {
            return Err("Close unused agent connections before loading more settings.".into());
        }
        Ok(())
    }

    // Keep the original handshake even if this agent needs sign-in before
    // creating a session. The login button must talk to that same program.
    pub(in crate::fiote) async fn keep_checked_program(
        &self,
        record: &str,
        config: &acp::Config,
        program: CheckedAgent,
    ) -> Result<(), String> {
        let info = serde_json::to_value(&program.connection.info).map_err(|e| e.to_string())?;
        self.agents.clear_options(record).await;
        if let Some((_, previous)) = self
            .agents
            .discovery
            .lock()
            .await
            .insert(record.into(), (config.clone(), program.connection.clone()))
        {
            previous.close();
        }
        self.agents.info.lock().await.insert(record.into(), info);
        if let Some(session) = program.session {
            self.agents
                .save_options(
                    record,
                    options::Preview {
                        config: config.clone(),
                        connection: program.connection,
                        session,
                    },
                )
                .await?;
        }
        Ok(())
    }

    pub(in crate::fiote) async fn check_agent(
        &self,
        record: &str,
        mut config: acp::Config,
    ) -> Result<(), String> {
        self.can_check_agent(record).await?;
        let mut check = acp::ConnectionCheck::default();
        let result = match config.validate() {
            Ok(()) => self.check_agent_inner(record, config, &mut check).await,
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            check.ready = false;
            check.detail = error;
            if check.agent == "Not checked" {
                check.agent = "Could not start".into();
            }
            if check.session == "Opening" {
                check.session = "Could not open".into();
            }
        }
        self.agents
            .info
            .lock()
            .await
            .entry(record.into())
            .or_insert_with(|| json!({}))["connectionCheck"] =
            serde_json::to_value(check).map_err(|error| error.to_string())?;
        Ok(())
    }

    async fn check_agent_inner(
        &self,
        record: &str,
        config: acp::Config,
        check: &mut acp::ConnectionCheck,
    ) -> Result<(), String> {
        let connection = acp::Connection::open(&config).await?;
        check.agent = "Connected".into();
        let (session, result) = match connection.check(&config, check).await {
            Ok(session) => {
                if self.load(record)?.and_then(|saved| saved.agent).as_ref() != Some(&config) {
                    self.configure_agent(record, config.clone()).await?;
                    self.remember_connection_configuration(record).await?;
                }
                (Some(session), Ok(()))
            }
            Err(error) => (None, Err(error)),
        };
        self.keep_checked_program(
            record,
            &config,
            CheckedAgent {
                connection,
                session,
            },
        )
        .await?;
        result
    }
}
