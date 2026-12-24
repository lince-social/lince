// non-lean-yet

use super::*;
use fiote::{
    acp,
    config::{Project, ProjectPolicy, WorkingDirectory},
};
use std::collections::BTreeSet;

impl Host {
    fn project_path(&self, record: &str, thread: &str) -> Result<PathBuf, String> {
        if !nucleus::valid_uid(thread, "r") || !nucleus::valid_uid(record, "r") {
            return Err("Choose a valid thread and Fiote.".into());
        }
        Ok(self.run_path("project", thread, record))
    }

    pub(super) fn project(&self, record: &str, thread: &str) -> Result<Option<Project>, String> {
        match std::fs::read(self.project_path(record, thread)?) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|_| "Cannot read this thread's project settings.".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    pub(super) async fn set_project(
        &self,
        record: &str,
        thread: &str,
        directory: PathBuf,
        access: String,
        policy: Option<ProjectPolicy>,
    ) -> Result<(), String> {
        let path = self.project_path(record, thread)?;
        if !self.thread_participant(thread, record).await? {
            return Err("Choose a Fiote in this thread.".into());
        }
        self.prepare(record).await?;
        let _running = self.running.lock().await;
        if policy.is_some() && (access != "policy" || !directory.as_os_str().is_empty()) {
            return Err("Change project preferences separately from folder permissions.".into());
        }
        if access == "inherit" {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        if self.load(record)?.is_some_and(|c| c.agent.is_some()) {
            return Err("Set the external agent's folders in its session.".into());
        }
        let project = if directory.as_os_str().is_empty() {
            let mut current = self
                .project(record, thread)?
                .ok_or("Choose a project folder first.")?;
            if let Some(policy) = policy {
                current.policy = policy;
            } else {
                current.access = access;
            }
            current
        } else {
            Project {
                directory,
                access,
                policy: ProjectPolicy::default(),
            }
        };
        save(&path, &validated_project(project)?)
    }

    /// Resolve once so both the prompt and the tools use the same folder and access.
    pub(super) async fn turn_project(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<Option<Project>, String> {
        if let Some(project) = self.project(record, thread)? {
            return validated_project(project).map(Some);
        }
        Ok(self
            .effective_working_directory(record)
            .await?
            .map(|(directory, _)| Project {
                directory,
                access: "commands".into(),
                policy: ProjectPolicy::default(),
            }))
    }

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

fn validated_project(project: Project) -> Result<Project, String> {
    if !matches!(project.access.as_str(), "read" | "edit" | "commands") {
        return Err("Choose read, edit or command access.".into());
    }
    if project.directory.as_os_str().is_empty() {
        return Err("Choose a project folder.".into());
    }
    let mut settings = Settings {
        directory: project.directory,
        ..Default::default()
    };
    settings.validate()?;
    Ok(Project {
        directory: settings.directory,
        access: project.access,
        policy: project.policy,
    })
}
