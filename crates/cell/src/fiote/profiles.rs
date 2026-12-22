// non-lean-yet

use super::*;
use fiote::connection::{self, Connection, Profile, Profiles};

/// A Fiote can list several accounts, including ones that offer the same
/// model IDs. A profile ID can also be reused for a different connection.
#[derive(Serialize, Deserialize)]
struct SavedCheck {
    account: String,
    check: connection::Check,
}

// A model catalog belongs to the account. A successful program check
// belongs to the precise launch, including the effective working folder.
fn check_identity(connection: &Connection) -> Result<String, String> {
    match connection {
        Connection::Harness { config } => {
            nucleus::json::sha256_hex(config).map_err(|e| e.to_string())
        }
        _ => Ok(accounts::account_id(connection)),
    }
}

impl Host {
    pub(super) async fn save_native_profile(
        &self,
        record: &str,
        settings: &Settings,
    ) -> Result<(), String> {
        let _lock = self.profile_lock.lock().await;
        self.store_model_profile(record, settings, true).map(|_| ())
    }

    /// A repair may be for an idle account. It must never make it active.
    pub(super) fn store_model_profile(
        &self,
        record: &str,
        settings: &Settings,
        select: bool,
    ) -> Result<Profile, String> {
        let mut profiles = self.profiles(record)?;
        let slot = credentials::slot(settings);
        let preferred = if settings.account.is_empty() {
            "native".to_string()
        } else {
            format!(
                "native-{}",
                settings.account.rsplit(':').next().unwrap_or("account")
            )
        };
        let id = profiles
            .entries
            .iter()
            .find(|p| accounts::account_id(&p.connection) == slot)
            .map(|p| p.id.clone())
            .unwrap_or_else(|| accounts::free_id(&profiles, Some(&preferred), &slot));
        let name = self
            .catalog
            .descriptor(&settings.provider)
            .map(|d| d.label.clone())
            .unwrap_or_else(|_| "Native Fiote".into());
        let profile = connection::Profile {
            id: id.clone(),
            name: name.chars().take(80).collect(),
            connection: Connection::Model {
                settings: settings.clone(),
            },
        };
        if let Some(existing) = profiles.entries.iter_mut().find(|p| p.id == id) {
            *existing = profile.clone();
        } else {
            profiles.entries.push(profile.clone());
        }
        if select {
            profiles.selected = Some(id);
        }
        profiles.validate()?;
        save(&self.profile_path(record)?, &profiles)?;
        Ok(profile)
    }

    pub(super) fn profile_path(&self, record: &str) -> Result<PathBuf, String> {
        Ok(self.path(record)?.with_extension("connections.json"))
    }

    pub(super) fn profiles(&self, record: &str) -> Result<Profiles, String> {
        match std::fs::read(self.profile_path(record)?) {
            Ok(bytes) => {
                if bytes.len() > 524_288 {
                    return Err("Saved connections exceed their size limit.".into());
                }
                let mut profiles: Profiles =
                    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                profiles.validate()?;
                Ok(profiles)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Profiles::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    // Only use IDs from validated profiles, never a request's raw ID.
    fn check_path(&self, record: &str, profile: &Profile) -> Result<PathBuf, String> {
        Ok(self
            .path(record)?
            .with_extension(format!("check-{}.json", profile.id)))
    }

    pub(super) async fn profile_check(
        &self,
        record: &str,
        profile: &Profile,
    ) -> Option<(std::time::SystemTime, connection::Check)> {
        let file = std::fs::File::open(self.check_path(record, profile).ok()?).ok()?;
        let meta = file.metadata().ok()?;
        if meta.len() > 1024 * 1024 {
            return None;
        }
        let saved: SavedCheck = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
        let mut connection = profile.connection.clone();
        if let Connection::Harness { config } = &mut connection
            && self.load(record).ok()?.and_then(|c| c.agent).as_ref() == Some(config)
        {
            *config = self
                .agent_working_directory(record, config.clone())
                .await
                .ok()?;
        }
        if saved.check.profile != profile.id || saved.account != check_identity(&connection).ok()? {
            return None;
        }
        Some((meta.modified().ok()?, saved.check))
    }

    pub(super) fn save_profile_check(
        &self,
        record: &str,
        profile: &Profile,
        check: &connection::Check,
    ) -> Result<(), String> {
        let mut check = check.clone();
        if check.ready
            && check.stage == fiote::communication::check::Stage::ModelDiscovery
            && check.settings["models"].is_array()
        {
            check.settings["catalog_at"] = chrono::Utc::now().to_rfc3339().into();
        }
        save(
            &self.check_path(record, profile)?,
            &SavedCheck {
                account: check_identity(&profile.connection)?,
                check,
            },
        )
    }

    // Starting sign-in or signing out invalidates the previous access check.
    // Another program in the setup form must not erase the selected account's check.
    pub(super) async fn forget_agent_check(
        &self,
        record: &str,
        config: &fiote::acp::Config,
    ) -> Result<(), String> {
        let _lock = self.profile_lock.lock().await;
        let profiles = self.profiles(record)?;
        if let Some(profile) = profiles.entries.iter().find(|profile| {
            profiles.selected.as_ref() == Some(&profile.id)
                && matches!(&profile.connection, Connection::Harness { config: saved } if saved.same_program(config))
        }) {
            if let Err(e) = std::fs::remove_file(self.check_path(record, profile)?)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.to_string());
            }
        }
        Ok(())
    }

    pub(super) async fn profile_status(&self, record: &str) -> Result<connection::Status, String> {
        let profiles = self.profiles(record)?;
        let selected = profiles
            .entries
            .iter()
            .find(|entry| profiles.selected.as_ref() == Some(&entry.id));
        let check = match selected {
            Some(entry) => self
                .profile_check(record, entry)
                .await
                .map(|(_, check)| check),
            None => None,
        };
        Ok(connection::Status {
            profiles,
            check,
            discovery: std::fs::read(self.directory.join("discovery.json"))
                .ok()
                .filter(|bytes| bytes.len() <= 2_097_152)
                .and_then(|bytes| serde_json::from_slice(&bytes).ok()),
        })
    }

    pub(super) async fn remember_connection_configuration(
        &self,
        record: &str,
    ) -> Result<(), String> {
        let _profile_lock = self.profile_lock.lock().await;
        let mut profiles = self.profiles(record)?;
        let Some(selected) = profiles.selected.clone() else {
            return Ok(());
        };
        let saved = self
            .load(record)?
            .ok_or("Fiote configuration is unavailable.")?;
        let profile = profiles
            .entries
            .iter_mut()
            .find(|profile| profile.id == selected)
            .ok_or("The selected connection no longer exists.")?;
        // Off only stops answering: the connection stays selected and takes every edit. A Fiote
        // whose settings name no provider has no connection left to keep.
        match (&mut profile.connection, saved.agent) {
            (Connection::Harness { config }, Some(current)) => *config = current,
            (Connection::Model { settings }, None) if !saved.settings.provider.0.is_empty() => {
                *settings = Settings {
                    enabled: true,
                    ..saved.settings
                }
            }
            (Connection::External, None) if saved.settings.provider.0.is_empty() => {}
            _ => profiles.selected = None,
        }
        profiles.validate()?;
        save(&self.profile_path(record)?, &profiles)
    }

    /// Gives `record` the connection `connection`, as choosing it does. A model connection takes
    /// `enabled` as the Fiote's On or Off and returns what was stored; an agent program keeps
    /// `enabled` too.
    pub(super) async fn apply_connection(
        &self,
        record: &str,
        connection: &Connection,
        api_key: Option<Secret>,
        enabled: bool,
    ) -> Result<Option<Stored>, String> {
        match connection {
            Connection::Model { settings } => {
                let mut settings = settings.clone();
                settings.enabled = enabled;
                self.configure(record, settings, api_key).await.map(Some)
            }
            Connection::Harness { config } => {
                if api_key.is_some() {
                    return Err("The harness manages its own authentication.".into());
                }
                self.configure_agent(record, config.clone()).await?;
                if !enabled && let Some(mut configured) = self.load(record)? {
                    configured.settings.enabled = false;
                    save(&self.path(record)?, &configured)?;
                }
                Ok(None)
            }
            Connection::External => {
                if api_key.is_some() {
                    return Err(
                        "External tool connections use their scoped connection credentials.".into(),
                    );
                }
                // A reply being written finishes as it started; the next one uses no connection
                // of this Cell.
                let running = self.running.lock().await;
                self.agents
                    .close_record_except(record, &runs::replies_of(&running, record))
                    .await;
                drop(running);
                save(
                    &self.path(record)?,
                    &Configuration {
                        settings: Settings::default(),
                        agent: None,
                        author: record.into(),
                    },
                )?;
                Ok(None)
            }
        }
    }

    pub(super) async fn connection_request(
        &self,
        record: &str,
        request: connection::Request,
    ) -> Result<Status, String> {
        let _profile_lock = self.profile_lock.lock().await;
        self.record(record).await?;
        let mut profiles = self.profiles(record)?;
        // Only a new check, test or sign-out writes a receipt. Selecting or
        // editing a connection must not refresh the previous check's date.
        let mut new_check = None;
        let mut checked_launch = None;
        // A saved connection's outcome, read back from storage.
        let mut saved = None;
        match request {
            connection::Request::Inspect => return self.status(record).await,
            connection::Request::Discover { refresh_registry } => {
                let path = self.directory.join("agent-registry.json");
                let cached = std::fs::read(&path).ok().and_then(|bytes| {
                    fiote::communication::discovery::Registry::parse(&bytes).ok()
                });
                let mut registry =
                    cached.unwrap_or_else(fiote::communication::discovery::Registry::bundled);
                let mut error = None;
                if refresh_registry {
                    match fiote::communication::discovery::Registry::refresh().await {
                        Ok(current) => {
                            save(&path, &current)?;
                            registry = current;
                        }
                        Err(detail) => error = Some(detail),
                    }
                }
                let directory = std::env::current_dir().map_err(|e| e.to_string())?;
                let mut discovered =
                    fiote::communication::discovery::Search::current(directory).scan(&registry);
                if let Some(error) = error {
                    discovered.detail = error;
                }
                save(&self.directory.join("discovery.json"), &discovered)?;
            }
            connection::Request::Deselect => {
                // A reply being written finishes as it started; the next one has no connection.
                let running = self.running.lock().await;
                self.agents
                    .close_record_except(record, &runs::replies_of(&running, record))
                    .await;
                drop(running);
                let removed = {
                    let mut connections = self.connections.lock().await;
                    let keys: Vec<_> = connections
                        .keys()
                        .filter(|(_, fiote)| fiote == record)
                        .cloned()
                        .collect();
                    keys.into_iter()
                        .filter_map(|key| connections.remove(&key))
                        .collect::<Vec<_>>()
                };
                for open in removed {
                    open.connection.close().await;
                }
                save(
                    &self.path(record)?,
                    &Configuration {
                        settings: Settings::default(),
                        agent: None,
                        author: record.into(),
                    },
                )?;
                profiles.selected = None;
                save(&self.profile_path(record)?, &profiles)?;
                saved = Some("Saved".into());
            }
            connection::Request::Save { mut profile } => {
                profile.validate()?;
                if let Connection::Model { settings } = &mut profile.connection {
                    self.catalog.validate(settings)?;
                }
                // The connection in use takes the edit at once, On or Off as the Fiote was. A
                // reply being written finishes with what it started with.
                let mut applied = None;
                if profiles.selected.as_deref() == Some(&profile.id) {
                    let enabled = self
                        .load(record)?
                        .is_none_or(|config| config.settings.enabled);
                    applied = self
                        .apply_connection(record, &profile.connection, None, enabled)
                        .await?;
                    if let (Connection::Model { settings }, Some(stored)) =
                        (&mut profile.connection, &applied)
                    {
                        *settings = Settings {
                            enabled: true,
                            ..stored.settings.clone()
                        };
                    }
                }
                if let Some(previous) = profiles
                    .entries
                    .iter_mut()
                    .find(|entry| entry.id == profile.id)
                {
                    *previous = profile;
                } else {
                    profiles.entries.push(profile);
                }
                profiles.validate()?;
                save(&self.profile_path(record)?, &profiles)?;
                saved = applied.map(|stored| self.read_back(record, &stored));
            }
            connection::Request::Remove { id } => {
                if profiles.selected.as_deref() == Some(&id) {
                    return Err(
                        "Disconnect this connection before removing the active profile.".into(),
                    );
                }
                let removed = profiles
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .ok_or("This connection no longer exists.")?;
                let check = self.check_path(record, removed)?;
                profiles.entries.retain(|entry| entry.id != id);
                save(&self.profile_path(record)?, &profiles)?;
                if let Err(e) = std::fs::remove_file(check)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.to_string());
                }
            }
            connection::Request::Select { id, api_key } => {
                let chosen = profiles
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .ok_or("This connection no longer exists.")?
                    .connection
                    .clone();
                let applied = self
                    .apply_connection(record, &chosen, api_key, true)
                    .await?;
                // The profile keeps what the Fiote stored, so both read back the same.
                if let Some(stored) = &applied
                    && let Some(entry) = profiles.entries.iter_mut().find(|entry| entry.id == id)
                    && let Connection::Model { settings } = &mut entry.connection
                {
                    *settings = Settings {
                        enabled: true,
                        ..stored.settings.clone()
                    };
                }
                profiles.selected = Some(id);
                save(&self.profile_path(record)?, &profiles)?;
                // An agent program or an outside connection keeps no settings to read back.
                saved = Some(
                    applied
                        .map_or_else(|| "Saved".into(), |stored| self.read_back(record, &stored)),
                );
            }
            connection::Request::ReplaceKey {
                id,
                account,
                api_key,
            } => {
                // A connection can be saved without being selected. Recheck
                // the slot under the profile lock before writing the key.
                let profile = profiles
                    .entries
                    .iter()
                    .find(|p| p.id == id && accounts::account_id(&p.connection) == account)
                    .ok_or("The account changed. Open it again before replacing its key.")?;
                let Connection::Model { settings } = &profile.connection else {
                    return Err("This connection manages authentication externally.".into());
                };
                if self.catalog.method(settings)?.kind != fiote::adapters::AuthKind::ApiKey {
                    return Err("This account does not use an API key.".into());
                }
                if api_key.0.trim().is_empty() || api_key.0.len() > 65_536 {
                    return Err("Enter a nonempty API key of at most 64 KiB.".into());
                }
                self.credentials.put(account, api_key).await?;
                self.assignment_wake.notify_one();
                saved = Some("Key replaced.".into());
            }
            connection::Request::Logout { id } => {
                // A reply being written finishes as it started; the next one is signed out.
                let profile = profiles
                    .entries
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or("This connection no longer exists.")?;
                let Connection::Model { settings } = &profile.connection else {
                    return Err("This connection manages authentication externally.".into());
                };
                if !fiote::communication::native::has_native_login(settings) {
                    return Err("Use the connection's credential editor for API keys.".into());
                }
                let slot = credentials::slot(settings);
                let lock = self
                    .refresh_locks
                    .lock()
                    .await
                    .entry(slot.clone())
                    .or_default()
                    .clone();
                let _guard = lock.lock().await;
                let credential = credentials::Credential {
                    store: self.credentials.clone(),
                    slot: slot.clone(),
                };
                let _process_guard =
                    fiote::communication::auth::CredentialStore::refresh_guard(&credential).await?;
                let key = fiote::communication::auth::CredentialStore::read(&credential).await?;
                let (key, detail) = fiote::communication::native::logout(settings, &key).await?;
                self.credentials.put(slot, key).await?;
                saved = Some("Signed out".into());
                new_check = Some(connection::Check {
                    profile: id,
                    ready: false,
                    detail,
                    capabilities: Default::default(),
                    settings: serde_json::Value::Null,
                    stage: fiote::communication::check::Stage::Authentication,
                });
            }
            connection::Request::Test { id } => {
                let profile = profiles
                    .entries
                    .iter()
                    .find(|p| p.id == id)
                    .ok_or("This connection no longer exists.")?;
                let Connection::Model { settings } = &profile.connection else {
                    return Err(
                        "Send a conversation message to test this external connection.".into(),
                    );
                };
                let credential =
                    if self.catalog.method(settings)?.kind == fiote::adapters::AuthKind::None {
                        Secret::default()
                    } else {
                        self.credentials
                            .key(&credentials::slot(settings))
                            .await?
                            .ok_or("Sign in to this connection.")?
                    };
                let lock = self
                    .refresh_locks
                    .lock()
                    .await
                    .entry(credentials::slot(settings))
                    .or_default()
                    .clone();
                let provider: Arc<dyn Provider> =
                    if let Some(driver) = self.catalog.driver(&settings.provider).cloned() {
                        Arc::new(fiote::driver::DriverProvider::new(
                            driver,
                            settings.clone(),
                            credential,
                        ))
                    } else {
                        fiote::communication::native::provider(
                            settings,
                            &credential,
                            Some(Arc::new(credentials::Credential {
                                store: self.credentials.clone(),
                                slot: credentials::slot(settings),
                            })),
                            Some(lock),
                        )?
                    };
                let result = tokio::time::timeout(
                    std::time::Duration::from_secs(120),
                    provider.complete(
                        "This is a connection acceptance test. Do not call tools.",
                        &[Message::User("Say hello in one short sentence.".into())],
                        &[],
                    ),
                )
                .await
                .map_err(|_| {
                    "No reply in two minutes. Check the provider and try again.".to_string()
                })
                .and_then(|r| r);
                let (ready, detail) = match result {
                    Ok(reply) if reply.calls.is_empty() && !reply.text.trim().is_empty() => {
                        if let Some(report) = reply.usage {
                            usage::record(
                                &self
                                    .directory
                                    .join(format!("connection-usage-{record}.json")),
                                report,
                            )?;
                        }
                        (
                            true,
                            format!(
                                "Test reply · {}",
                                reply.text.trim().chars().take(256).collect::<String>()
                            ),
                        )
                    }
                    Ok(reply) if !reply.calls.is_empty() => (
                        false,
                        "The model asked to use tools. Test messages cannot run tools.".into(),
                    ),
                    Ok(_) => (false, "The model sent an empty reply.".into()),
                    Err(error) => (false, error),
                };
                new_check = Some(connection::Check {
                    profile: id.clone(),
                    ready,
                    detail,
                    capabilities: connection::Capabilities::model(),
                    settings: self
                        .profile_check(record, profile)
                        .await
                        .map(|(_, c)| c.settings)
                        .unwrap_or_default(),
                    stage: fiote::communication::check::Stage::Inference,
                });
            }
            connection::Request::Check { id } => {
                let profile = profiles
                    .entries
                    .iter()
                    .find(|entry| entry.id == id)
                    .ok_or("This connection no longer exists.")?;
                let credential = if let Connection::Model { settings } = &profile.connection {
                    if self.catalog.method(settings)?.kind != fiote::adapters::AuthKind::None {
                        self.credentials.key(&credentials::slot(settings)).await?
                    } else {
                        None
                    }
                } else {
                    None
                };
                let session = if let Connection::Model { settings } = &profile.connection {
                    let slot = credentials::slot(settings);
                    let lock = self
                        .refresh_locks
                        .lock()
                        .await
                        .entry(slot.clone())
                        .or_default()
                        .clone();
                    Some(fiote::communication::native::session(
                        Arc::new(credentials::Credential {
                            store: self.credentials.clone(),
                            slot,
                        }),
                        lock,
                    )?)
                } else {
                    None
                };
                // An account can also be checked without selecting it. Its
                // program must never supply controls for the selected one.
                let active_program = match &profile.connection {
                    Connection::Harness { config }
                        if profiles.selected.as_ref() == Some(&profile.id)
                            && self.load(record)?.and_then(|c| c.agent).as_ref()
                                == Some(config) =>
                    {
                        self.can_check_agent(record).await?;
                        Some(config)
                    }
                    _ => None,
                };
                // Keep the saved profile as the account identity. Only the
                // launch uses the effective (possibly inherited) folder.
                let mut launch = profile.clone();
                if let Some(config) = active_program {
                    launch.connection = Connection::Harness {
                        config: self.agent_working_directory(record, config.clone()).await?,
                    };
                }
                let (checked, program) = fiote::communication::check::probe_account(
                    &launch,
                    &self.catalog,
                    credential.as_ref(),
                    session,
                )
                .await;
                checked_launch = Some(launch);
                match (active_program, program) {
                    (Some(config), Some(program)) => {
                        self.keep_checked_program(record, config, program).await?;
                    }
                    (Some(_), None) => self.agents.forget_program(record).await,
                    (None, Some(program)) => program.connection.close(),
                    (None, None) => (),
                }
                new_check = Some(checked);
            }
        }
        if let Some(check) = &mut new_check
            && let Some(profile) = profiles.entries.iter().find(|p| p.id == check.profile)
        {
            if matches!(profile.connection, Connection::Model { .. }) {
                self.retain_catalog(&accounts::account_id(&profile.connection), check)
                    .await?;
            }
            self.save_profile_check(record, checked_launch.as_ref().unwrap_or(profile), check)?;
        }
        let mut response = self.status(record).await?;
        // A probe can target another account. In all other responses keep
        // the selected account's last check, as on the next Inspect.
        if let Some(check) = new_check {
            response.connections.check = Some(check);
        }
        if let Some(saved) = saved {
            response.saved = Some(self.applies(record, saved).await);
            response.accounts = self.accounts().await?;
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fiote::acp;
    use fiote::connection::{Profile, Request};
    use std::collections::BTreeMap;
    use transport::fiote::Service;

    #[tokio::test]
    async fn local_model_profile_keeps_normal_configuration_changes_without_credentials() {
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let root = tempfile::tempdir().unwrap();
        let host = Host::open(engine.clone(), root.path().join("fiote"))
            .await
            .unwrap();
        let record = engine
            .act(
                Action::CreateAgent {
                    head: "Local assistant".into(),
                    operated_by: None,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        let descriptor = host
            .catalog
            .descriptors
            .iter()
            .find(|descriptor| {
                descriptor
                    .auth_methods
                    .iter()
                    .any(|method| method.kind == fiote::adapters::AuthKind::None)
            })
            .unwrap();
        let method = descriptor
            .auth_methods
            .iter()
            .find(|method| method.kind == fiote::adapters::AuthKind::None)
            .unwrap();
        let mut settings = Settings {
            enabled: true,
            provider: descriptor.id.clone(),
            auth_method: method.id.clone(),
            model: "local-model".into(),
            endpoint: "http://127.0.0.1:11434/".into(),
            directory: root.path().into(),
            ..Default::default()
        };
        for request in [
            Request::Save {
                profile: Profile {
                    id: "local".into(),
                    name: "Local model".into(),
                    connection: Connection::Model {
                        settings: settings.clone(),
                    },
                },
            },
            Request::Select {
                id: "local".into(),
                api_key: None,
            },
        ] {
            host.handle(fiote::config::Request::Connections {
                record: record.clone(),
                request,
            })
            .await
            .unwrap();
        }
        settings.model = "different-local-model".into();
        host.handle(fiote::config::Request::Configure {
            record: record.clone(),
            settings,
            api_key: None,
        })
        .await
        .unwrap();
        for request in [
            Request::Deselect,
            Request::Select {
                id: "local".into(),
                api_key: None,
            },
        ] {
            host.handle(fiote::config::Request::Connections {
                record: record.clone(),
                request,
            })
            .await
            .unwrap();
        }
        let saved = host.load(&record).unwrap().unwrap();
        assert!(saved.agent.is_none());
        assert_eq!(saved.settings.model, "different-local-model");
        assert!(!host.status(&record).await.unwrap().requires_credential);
    }

    #[tokio::test]
    async fn configured_harness_choices_survive_disconnect_and_reselect() {
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let root = tempfile::tempdir().unwrap();
        let host = Host::open(engine.clone(), root.path().join("fiote"))
            .await
            .unwrap();
        let record = engine
            .act(
                Action::CreateAgent {
                    head: "Assistant".into(),
                    operated_by: None,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        let config = acp::Config {
            command: "own-compatible-harness".into(),
            args: Vec::new(),
            directory: root.path().into(),
            additional_directories: Vec::new(),
            environment: BTreeMap::new(),
            session_meta: serde_json::Map::new(),
            options: BTreeMap::new(),
        };
        for request in [
            Request::Save {
                profile: Profile {
                    id: "harness".into(),
                    name: "Own harness".into(),
                    connection: Connection::Harness {
                        config: config.clone(),
                    },
                },
            },
            Request::Select {
                id: "harness".into(),
                api_key: None,
            },
        ] {
            host.handle(fiote::config::Request::Connections {
                record: record.clone(),
                request,
            })
            .await
            .unwrap();
        }
        let mut configured = config;
        configured
            .options
            .insert("effort".into(), serde_json::json!("low"));
        configured
            .options
            .insert("fast".into(), serde_json::json!(true));
        host.handle(fiote::config::Request::AgentConfigure {
            record: record.clone(),
            config: configured.clone(),
        })
        .await
        .unwrap();
        for request in [
            Request::Deselect,
            Request::Select {
                id: "harness".into(),
                api_key: None,
            },
        ] {
            host.handle(fiote::config::Request::Connections {
                record: record.clone(),
                request,
            })
            .await
            .unwrap();
        }
        assert_eq!(
            host.load(&record).unwrap().unwrap().agent.unwrap().options,
            configured.options
        );
        let restarted = Host::open(engine, root.path().join("fiote")).await.unwrap();
        let profiles = restarted.profiles(&record).unwrap();
        assert_eq!(profiles.selected.as_deref(), Some("harness"));
        let Connection::Harness { config } = &profiles.entries[0].connection else {
            panic!("harness")
        };
        assert_eq!(config.options, configured.options);
    }

    #[tokio::test]
    async fn saved_profiles_select_external_and_survive_restart_without_model_calls() {
        let engine = Arc::new(Engine::open_memory().await.unwrap());
        let root = tempfile::tempdir().unwrap();
        let host = Host::open(engine.clone(), root.path().join("fiote"))
            .await
            .unwrap();
        let record = engine
            .act(
                Action::CreateRecord {
                    slug: None,
                    kind: RecordKind::Person,
                    head: "Assistant".into(),
                    body: String::new(),
                    quantity: 1.0,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        let request = fiote::config::Request::Connections {
            record: record.clone(),
            request: Request::Save {
                profile: Profile {
                    id: "own-ai".into(),
                    name: "My external AI".into(),
                    connection: Connection::External,
                },
            },
        };
        let status = host.handle(request).await.unwrap();
        assert_eq!(status.connections.profiles.entries.len(), 1);
        let status = host
            .handle(fiote::config::Request::Connections {
                record: record.clone(),
                request: Request::Select {
                    id: "own-ai".into(),
                    api_key: None,
                },
            })
            .await
            .unwrap();
        assert!(!status.settings.enabled);
        assert_eq!(
            status.connections.profiles.selected.as_deref(),
            Some("own-ai")
        );
        let host = Host::open(engine, root.path().join("fiote")).await.unwrap();
        let status = host
            .handle(fiote::config::Request::Connections {
                record: record.clone(),
                request: Request::Check {
                    id: "own-ai".into(),
                },
            })
            .await
            .unwrap();
        assert_eq!(
            status
                .connections
                .check
                .unwrap()
                .capabilities
                .automatic_activation,
            connection::Support::Unsupported
        );
        let status = host
            .handle(fiote::config::Request::Connections {
                record: record.clone(),
                request: Request::Deselect,
            })
            .await
            .unwrap();
        assert!(status.connections.profiles.selected.is_none());
        assert_eq!(status.connections.profiles.entries.len(), 1);
        host.handle(fiote::config::Request::Connections {
            record,
            request: Request::Remove {
                id: "own-ai".into(),
            },
        })
        .await
        .unwrap();
    }
}
