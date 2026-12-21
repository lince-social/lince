// non-lean-yet

use super::*;
use fiote::{acp, config::WorkingDirectory};
use std::collections::BTreeSet;

impl Host {
    pub(super) async fn effective_working_directory(
        &self,
        record: &str,
    ) -> Result<Option<(PathBuf, String)>, String> {
        let mut visited = BTreeSet::new();
        let mut next = Some(record.to_owned());
        let mut selected = None;
        while let Some(uid) = next {
            if !visited.insert(uid.clone()) || visited.len() > 32 {
                return Err(
                    "Working directory ancestry contains a cycle or exceeds 32 Fiotes.".into(),
                );
            }
            self.record(&uid).await?;
            if selected.is_none()
                && let Some(config) = self.load(&uid)?
                && !config.settings.directory.as_os_str().is_empty()
            {
                selected = Some((config.settings.directory, uid.clone()));
            }
            next = self
                .engine
                .fiote_parent(&uid)
                .await
                .map_err(|e| e.to_string())?;
        }
        if let Some((directory, source)) = selected {
            let mut settings = Settings {
                directory,
                ..Default::default()
            };
            settings
                .validate()
                .map_err(|error| format!("Working directory from Fiote {source}: {error}"))?;
            Ok(Some((settings.directory, source)))
        } else {
            Ok(None)
        }
    }

    pub(super) async fn working_directory_status(&self, record: &str) -> WorkingDirectory {
        let configured = match self.load(record) {
            Ok(config) => config
                .map(|config| config.settings.directory)
                .unwrap_or_default(),
            Err(error) => {
                return WorkingDirectory {
                    error: Some(error),
                    ..Default::default()
                };
            }
        };
        match self.effective_working_directory(record).await {
            Ok(Some((effective, source))) => WorkingDirectory {
                configured,
                effective: Some(effective),
                source: Some(source),
                error: None,
            },
            Ok(None) => WorkingDirectory {
                configured,
                ..Default::default()
            },
            Err(error) => WorkingDirectory {
                configured,
                error: Some(error),
                ..Default::default()
            },
        }
    }

    pub(super) async fn agent_working_directory(
        &self,
        record: &str,
        mut config: acp::Config,
    ) -> Result<acp::Config, String> {
        config.directory = self
            .effective_working_directory(record)
            .await?
            .ok_or("Choose a working directory on this Fiote or one of its ancestors before starting the external agent.")?
            .0;
        Ok(config)
    }

    /// Check, model discovery and login for a saved program must use the
    /// folder a message would use. An unsaved setup form can be trying a
    /// different program or folder, so leave its explicit choice intact.
    pub(super) async fn agent_launch(
        &self,
        record: &str,
        config: &mut acp::Config,
    ) -> Result<acp::Config, String> {
        if self
            .load(record)?
            .and_then(|c| c.agent)
            .is_some_and(|saved| saved.same_program(config))
        {
            // The old setup directory can have disappeared. Validate the
            // effective path without saving it as an explicit override.
            let mut launch = self.agent_working_directory(record, config.clone()).await?;
            launch.validate()?;
            Ok(launch)
        } else {
            config.validate()?;
            Ok(config.clone())
        }
    }

    pub(super) async fn set_working_directory(
        &self,
        record: &str,
        directory: PathBuf,
    ) -> Result<(), String> {
        self.prepare(record).await?;
        let mut settings = Settings {
            directory,
            ..Default::default()
        };
        settings.validate()?;
        // A reply being written keeps the folder it started in; the next one takes this one.
        let running = self.running.lock().await;
        let mut config = self.load(record)?.unwrap_or_else(|| Configuration {
            author: record.to_owned(),
            settings: Settings::default(),
            agent: None,
        });
        // Thread details and Settings edit the same folder. A program's
        // saved launch profile is also used by Check and terminal login.
        // Clearing the override still lets sessions inherit a parent folder.
        let mut previous = None;
        if let Some(agent) = &mut config.agent
            && config.settings.directory != settings.directory
        {
            if self
                .agents
                .info(record)
                .await
                .is_some_and(|info| info["loginPending"] == true)
            {
                return Err("Finish or cancel sign-in before changing the working folder.".into());
            }
            previous = Some(agent.clone());
            if !settings.directory.as_os_str().is_empty() {
                agent.directory = settings.directory.clone();
                agent.validate()?;
            }
        }
        config.settings.directory = settings.directory;
        save(&self.path(record)?, &config)?;
        if previous.is_some() {
            self.agents.forget_program(record).await;
        }
        drop(running);
        if let Some(old) = previous {
            self.forget_agent_check(record, &old).await?;
            self.remember_connection_configuration(record).await?;
        } else if config.agent.is_none() && config.settings.enabled {
            self.remember_connection_configuration(record).await?;
        }
        Ok(())
    }
}
