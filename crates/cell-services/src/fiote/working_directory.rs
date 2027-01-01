use super::*;
use fiote::{
    acp,
    config::{Project, ProjectPolicy, WorkingDirectory},
};
use std::collections::BTreeSet;

struct Grant {
    directory: PathBuf,
    scope: ProjectScope,
    source: String,
}

type GrantMap = HashMap<(String, Option<String>), Grant>;

#[derive(Default)]
pub(super) struct Grants(std::sync::Mutex<GrantMap>);

impl Grants {
    pub(super) fn scope(
        &self,
        record: &str,
        thread: Option<&str>,
        directory: &Path,
    ) -> ProjectScope {
        self.0
            .lock()
            .ok()
            .and_then(|grants| {
                grants
                    .get(&(record.to_string(), thread.map(str::to_owned)))
                    .filter(|grant| grant.directory == directory)
                    .map(|grant| grant.scope)
            })
            .unwrap_or_default()
    }

    pub(super) fn clear_record(&self, record: &str) {
        if let Ok(mut grants) = self.0.lock() {
            grants.retain(|(owner, _), grant| owner != record && grant.source != record);
        }
    }

    fn clear_thread(&self, record: &str, thread: &str) {
        if let Ok(mut grants) = self.0.lock() {
            grants.remove(&(record.into(), Some(thread.into())));
        }
    }
}

pub(super) fn validate_launch(config: &mut acp::Config) -> Result<(), String> {
    config.validate()?;
    if config.scope != Some(ProjectScope::Unrestricted)
        && config
            .additional_directories
            .iter()
            .any(|path| !path.starts_with(&config.directory))
    {
        return Err("Choose additional directories inside the working folder.".into());
    }
    Ok(())
}

impl Host {
    pub async fn local_branches(
        &self,
        thread: &str,
        fiote: String,
        directory: &Path,
        current: &str,
        switch: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let record = self.session_target(thread, Some(fiote)).await?;
        let project = self
            .turn_project(&record, thread)
            .await?
            .ok_or("Choose a project folder first.")?;
        if project.directory != directory
            || fiote::tools::branch(directory).as_deref() != Some(current)
        {
            return Err("The project or branch changed. Refresh the thread.".into());
        }
        if project.effective_access() != "commands"
            || self
                .thread_choice(thread, &record)?
                .is_some_and(|c| c.chat_only)
        {
            return Err("Switching branches requires project commands.".into());
        }
        let command = fiote::tools::RunCommand::new(directory)?;
        if switch.is_none() {
            return command.branches(None).await;
        }
        let running = self.running.lock().await;
        if running
            .keys()
            .any(|(id, owner)| id == thread || owner == &record)
        {
            return Err("Wait for the active reply before switching branches.".into());
        }
        let result = command.branches(switch).await?;
        self.revision.fetch_add(1, Ordering::Release);
        self.changes.bump();
        Ok(result)
    }

    pub(super) fn turn_scope(
        &self,
        record: &str,
        thread: &str,
        project: &Project,
    ) -> Result<ProjectScope, String> {
        if project.effective_access() != "commands" {
            return Ok(ProjectScope::Folder);
        }
        let own = self
            .project_path(record, thread)?
            .try_exists()
            .map_err(|e| e.to_string())?;
        Ok(self
            .folder_grants
            .scope(record, own.then_some(thread), &project.directory))
    }

    pub(super) async fn set_project_access(
        &self,
        record: &str,
        thread: Option<&str>,
        directory: &Path,
        scope: ProjectScope,
        confirmed: bool,
    ) -> Result<(), String> {
        if scope != ProjectScope::Folder && !confirmed {
            return Err("Confirm the folder permission change first.".into());
        }
        self.record(record).await?;
        if let Some(thread) = thread
            && !self.thread_participant(thread, record).await?
        {
            return Err("Choose a Fiote in this thread.".into());
        }
        let running = self.running.lock().await;
        if !runs::replies_of(&running, record).is_empty() {
            return Err("Stop the current reply before changing permissions.".into());
        }
        if self
            .agents
            .info(record)
            .await
            .is_some_and(|info| info["loginPending"] == true)
        {
            return Err("Finish or cancel sign-in before changing permissions.".into());
        }
        let (selected, source) = if let Some(thread) = thread {
            let project = validated_project(
                self.project(record, thread)?
                    .ok_or("Choose a project folder first.")?,
            )?;
            if project.effective_access() != "commands"
                || self.load(record)?.is_some_and(|c| c.agent.is_some())
            {
                return Err("Enable project commands before changing permissions.".into());
            }
            (project.directory, record.to_owned())
        } else {
            self.effective_working_directory(record)
                .await?
                .ok_or("Choose a working folder first.")?
        };
        if selected != directory {
            return Err("The working folder changed. Check the folder and try again.".into());
        }
        if scope == ProjectScope::Bypass {
            ProjectScope::validate_sibling_parent(directory)?;
        }
        if thread.is_none() {
            self.agents.close_record(record).await;
            self.agents.forget_program(record).await;
        }
        let mut grants = self
            .folder_grants
            .0
            .lock()
            .map_err(|_| "Cannot change folder permissions.")?;
        let key = (record.to_owned(), thread.map(str::to_owned));
        if scope == ProjectScope::Folder {
            grants.remove(&key);
        } else {
            grants.insert(
                key,
                Grant {
                    directory: selected,
                    scope,
                    source,
                },
            );
        }
        Ok(())
    }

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
        let running = self.running.lock().await;
        if running.contains_key(&(thread.to_owned(), record.to_owned())) {
            return Err("Stop the current reply before changing project permissions.".into());
        }
        if policy.is_some() && (access != "policy" || !directory.as_os_str().is_empty()) {
            return Err("Change project preferences separately from folder permissions.".into());
        }
        if access == "inherit" {
            self.folder_grants.clear_thread(record, thread);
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
        let project = validated_project(project)?;
        save(&path, &project)?;
        self.folder_grants.clear_thread(record, thread);
        Ok(())
    }

    pub(super) async fn turn_project(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<Option<Project>, String> {
        Ok(self
            .project_with_owner(record, thread)
            .await?
            .map(|(project, _)| project))
    }

    pub(super) async fn project_with_owner(
        &self,
        record: &str,
        thread: &str,
    ) -> Result<Option<(Project, String)>, String> {
        if let Some(project) = self.project(record, thread)? {
            return Ok(Some((validated_project(project)?, record.into())));
        }
        Ok(self
            .effective_working_directory(record)
            .await?
            .map(|(directory, owner)| {
                (
                    Project {
                        directory,
                        access: "commands".into(),
                        policy: ProjectPolicy::default(),
                    },
                    owner,
                )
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
                scope: self.folder_grants.scope(record, None, &effective),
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
        config.scope = Some(self.folder_grants.scope(record, None, &config.directory));
        validate_launch(&mut config)?;
        Ok(config)
    }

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
            self.agent_working_directory(record, config.clone()).await
        } else {
            config.validate()?;
            let mut launch = config.clone();
            launch.scope = Some(ProjectScope::Folder);
            validate_launch(&mut launch)?;
            Ok(launch)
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
        let running = self.running.lock().await;
        let mut config = self.load(record)?.unwrap_or_else(|| Configuration {
            author: record.to_owned(),
            settings: Settings::default(),
            agent: None,
        });
        let changed = config.settings.directory != settings.directory;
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
        if changed {
            self.folder_grants.clear_record(record);
            self.close_tools_for(record, None).await;
            self.agents
                .close_record_except(record, &runs::replies_of(&running, record))
                .await;
        }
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
