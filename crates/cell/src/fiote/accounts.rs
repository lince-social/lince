//! This computer's provider accounts, joined across every Fiote that saved one.
//!
//! Connections are stored per Fiote and credentials per provider, sign-in method, endpoint and
//! account. The Providers page lists each account once, and another Fiote can use one without
//! signing in again. Starred models and each account's default stay in `accounts.json`, on this
//! computer only, beside the credentials and never in a Record.

use super::*;
use fiote::{
    communication::{
        check::Stage,
        discovery::{Availability, Discovery},
    },
    config::{Account, AccountState, Failure, ModelChoice, Repair, ThreadChoice},
    connection::{Check, Connection, Profile, Profiles},
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::SystemTime};

/// Where starred models and defaults are kept, beside the Fiotes' settings.
const PREFERENCES: &str = "accounts.json";
/// The most models one account keeps starred.
const MAX_FAVORITES: usize = 256;
/// The most connections one Fiote keeps, as [`Profiles::validate`] allows.
const MAX_PROFILES: usize = 16;

/// Starred models and the default of each account, by [`Account::id`].
#[derive(Default, Serialize, Deserialize)]
struct Preferences {
    #[serde(default)]
    accounts: BTreeMap<String, Choices>,
}

#[derive(Default, Serialize, Deserialize)]
struct Choices {
    #[serde(default)]
    nickname: String,
    #[serde(default)]
    manual_models: Vec<String>,
    #[serde(default)]
    favorites: Vec<String>,
    #[serde(default)]
    default_model: Option<String>,
    /// Only an ID entered by hand can be offered without a provider catalog.
    #[serde(default)]
    typed_default: bool,
}

/// One account while the list is gathered.
struct Gathered {
    account: Account,
    /// A connection another Fiote can copy to use the account.
    connection: Connection,
    /// The identifier and name of the saved connection it came from.
    profile: Option<(String, String)>,
    /// The newest check of it, with when it was made.
    checked: Option<(SystemTime, Check)>,
    /// A browser sign-in for it waits to finish.
    pending: bool,
    /// Found on this computer and used by no Fiote yet.
    found: bool,
}

/// The account a connection uses: its credential slot for a model, its executable for an agent
/// program. Neither holds a secret: a slot is the provider, sign-in method, endpoint and account
/// identifier, and a valid endpoint carries no credentials.
pub(super) fn account_id(connection: &Connection) -> String {
    match connection {
        Connection::Model { settings } => credentials::slot(settings),
        Connection::Harness { config } => format!("harness:{}", config.command.display()),
        Connection::External => "external".into(),
    }
}

/// The connection a Fiote's own configuration uses, when it has one.
fn configured(config: &Configuration) -> Option<Connection> {
    match &config.agent {
        Some(agent) => Some(Connection::Harness {
            config: agent.clone(),
        }),
        None if !config.settings.provider.0.is_empty() => Some(Connection::Model {
            settings: config.settings.clone(),
        }),
        None => None,
    }
}

/// A catalog model as the Providers page and the model picker show it. No catalog says yet
/// whether a model can use the workspace, so that stays unknown.
pub(super) fn model_choice(model: fiote::provider::Model) -> ModelChoice {
    ModelChoice {
        id: model.id,
        name: model.name,
        reasoning: model.reasoning,
        fast: model.fast,
        context_bytes: model.context_budget_bytes,
        ..Default::default()
    }
}

/// The models a check listed, when it listed any.
fn listed(check: &Check) -> Vec<ModelChoice> {
    serde_json::from_value::<Vec<fiote::provider::Model>>(check.settings["models"].clone())
        .map(|models| models.into_iter().map(model_choice).collect())
        .unwrap_or_default()
}

/// Fits `settings`' thinking, speed and context to `model`, keeping each where the model takes
/// it. Thinking it does not list becomes Automatic; a model that lists none says nothing about
/// thinking. Fast mode becomes Normal only when a `native` catalog says the model lacks it, as
/// other catalogs do not report it. A context limit beyond the model's becomes the model's, and
/// an unset one takes the model's. Returns what changed, in words.
pub(super) fn fit_model(settings: &mut Settings, model: &ModelChoice, native: bool) -> Vec<String> {
    let mut notes = Vec::new();
    let name = if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    };
    if let Some(level) = &settings.reasoning
        && !model.reasoning.is_empty()
        && !model.reasoning.contains(level)
    {
        notes.push(format!(
            "Thinking is now Automatic: {name} does not offer {level}."
        ));
        settings.reasoning = None;
    }
    if settings.fast && native && !model.fast {
        settings.fast = false;
        notes.push(format!("Speed is now Normal: {name} has no fast mode."));
    }
    let limit = model
        .context_bytes
        .filter(|limit| (8 * 1024..=fiote::runtime::MAX_CONTEXT_BYTES).contains(limit));
    match (settings.context_budget_bytes, limit) {
        (None, Some(limit)) => settings.context_budget_bytes = Some(limit),
        (Some(budget), Some(limit)) if budget > limit => {
            settings.context_budget_bytes = Some(limit);
            notes.push(format!(
                "The context limit is now {} KiB, the most {name} takes.",
                limit / 1024
            ));
        }
        _ => {}
    }
    notes
}

/// A hint of an account that is safe to show: an email keeps its first letter and its domain,
/// anything else only its last four characters.
fn masked(value: &str) -> String {
    match value.rsplit_once('@') {
        Some((name, domain)) if !name.is_empty() && !domain.is_empty() => {
            let first: String = name.chars().take(1).collect();
            format!("{first}…@{domain}")
        }
        _ => {
            let characters: Vec<char> = value.chars().collect();
            if characters.len() <= 4 {
                "…".into()
            } else {
                let last: String = characters[characters.len() - 4..].iter().collect();
                format!("…{last}")
            }
        }
    }
}

/// The host of an endpoint, with its port when it names one, which tells two services of one
/// provider apart. Anything before an `@` is left out: a saved endpoint carries no credentials,
/// and none is ever shown.
fn host(endpoint: &str) -> String {
    endpoint
        .split_once("://")
        .map_or(endpoint, |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Keep the service people picked when they enter their own Ollama address.
fn custom_label(provider: &str, endpoint: &str) -> String {
    let service = if provider == "ollama" {
        "Ollama"
    } else {
        "Custom endpoint"
    };
    format!("{service} · {}", host(endpoint))
}

/// The name of an agent program's executable.
fn file_name(command: &Path) -> String {
    command
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| command.display().to_string())
}

/// A connection name of 1–80 characters.
fn profile_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|character| !character.is_control())
        .take(80)
        .collect();
    if name.trim().is_empty() {
        "Account".into()
    } else {
        name
    }
}

/// An identifier no connection of `profiles` has: `preferred` when it is free, else one derived
/// from the account.
pub(super) fn free_id(profiles: &Profiles, preferred: Option<&str>, account: &str) -> String {
    let hash: String = Sha256::digest(account.as_bytes())
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let base = format!("account-{hash}");
    let taken = |id: &str| profiles.entries.iter().any(|profile| profile.id == id);
    preferred
        .map(str::to_owned)
        .into_iter()
        .chain([base.clone()])
        .chain((2..).map(|n| format!("{base}-{n}")))
        .find(|id| !taken(id))
        .unwrap_or_else(|| base.clone())
}

impl Host {
    /// Fiote `fiote`'s own account, model, thinking and speed now, as a thread keeps them from
    /// its start. `None` when it has no connection yet: the thread then follows what it gets.
    pub(super) fn own_choice(&self, fiote: &str) -> Result<Option<ThreadChoice>, String> {
        let Some(config) = self.load(fiote)? else {
            return Ok(None);
        };
        let Some(connection) = configured(&config) else {
            return Ok(None);
        };
        let model = match &config.agent {
            Some(agent) => agent
                .options
                .get("model")
                .and_then(|model| model.as_str())
                .unwrap_or_default()
                .to_string(),
            None => config.settings.model.clone(),
        };
        Ok(Some(ThreadChoice {
            fiote: fiote.into(),
            account: account_id(&connection),
            model,
            reasoning: config.settings.reasoning.clone(),
            fast: config.settings.fast,
            chat_only: false,
        }))
    }

    /// Starred models and defaults. A missing or unreadable file has none.
    fn preferences(&self) -> Preferences {
        std::fs::read(self.directory.join(PREFERENCES))
            .ok()
            .filter(|bytes| bytes.len() <= 1_048_576)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// The model the person made the default of account `id`, if any.
    pub(super) fn default_model(&self, id: &str) -> Option<String> {
        self.preferences()
            .accounts
            .remove(id)
            .and_then(|choices| choices.default_model)
    }

    /// An account for `connection`, named `name` when it is an agent program or outside app.
    fn gathered(&self, connection: Connection, name: &str) -> Gathered {
        let mut account = Account {
            id: account_id(&connection),
            ..Default::default()
        };
        match &connection {
            Connection::Model { settings } => {
                account.route = "model".into();
                account.provider = settings.provider.0.clone();
                account.auth_method = settings.auth_method.clone();
                account.endpoint = settings.endpoint.clone();
                match self.catalog.descriptor(&settings.provider) {
                    Ok(descriptor) => {
                        account.provider_label = if self.catalog.custom_endpoint(settings) {
                            custom_label(&account.provider, &settings.endpoint)
                        } else {
                            descriptor.label.clone()
                        };
                        account.auth_label = descriptor
                            .auth_methods
                            .iter()
                            .find(|method| method.id == settings.auth_method)
                            .map(|method| method.label.clone())
                            .unwrap_or_default();
                    }
                    Err(_) => account.provider_label = settings.provider.0.clone(),
                }
            }
            Connection::Harness { config } => {
                account.route = "harness".into();
                account.provider_label = if name.is_empty() {
                    file_name(&config.command)
                } else {
                    name.into()
                };
            }
            Connection::External => {
                account.route = "external".into();
                account.provider_label = if name.is_empty() {
                    "Outside app".into()
                } else {
                    name.into()
                };
            }
        }
        Gathered {
            account,
            connection,
            profile: None,
            checked: None,
            pending: false,
            found: false,
        }
    }

    /// The accounts every Fiote saved or uses, with who uses each and its newest check.
    async fn saved_accounts(&self) -> Result<BTreeMap<String, Gathered>, String> {
        let mut found: BTreeMap<String, Gathered> = BTreeMap::new();
        for choice in self.fiote_choices().await? {
            let record = choice.record;
            // A Fiote whose saved connections cannot be read still shows what it uses.
            let profiles = self.profiles(&record).unwrap_or_default();
            let mut using = None;
            for profile in profiles.entries {
                let id = account_id(&profile.connection);
                let selected = profiles.selected.as_ref() == Some(&profile.id);
                if selected {
                    using = Some(id.clone());
                }
                let entry = found.entry(id).or_insert_with(|| {
                    let mut gathered = self.gathered(profile.connection.clone(), &profile.name);
                    gathered.profile = Some((profile.id.clone(), profile.name.clone()));
                    gathered
                });
                if entry.account.connection_record.is_none()
                    || (selected && entry.account.used_by.is_empty())
                {
                    entry.account.connection_record = Some(record.clone());
                }
                if let Some((at, check)) = self.profile_check(&record, &profile).await
                    && entry
                        .checked
                        .as_ref()
                        .is_none_or(|(newest, _)| *newest < at)
                {
                    entry.checked = Some((at, check));
                }
            }
            // What the Fiote uses now, also when it saved no connection for it.
            if let Some(connection) = self
                .load(&record)
                .ok()
                .flatten()
                .as_ref()
                .and_then(configured)
            {
                let id = account_id(&connection);
                found
                    .entry(id.clone())
                    .or_insert_with(|| self.gathered(connection, ""));
                if using.is_none() {
                    using = Some(id);
                }
            }
            if let Some(id) = using
                && let Some(entry) = found.get_mut(&id)
                && !entry.account.used_by.contains(&record)
            {
                entry.account.used_by.push(record);
            }
        }
        Ok(found)
    }

    /// Every account: those the Fiotes saved or use, one whose browser sign-in waits, and agent
    /// programs found on this computer.
    async fn gather(&self) -> Result<BTreeMap<String, Gathered>, String> {
        let mut found = self.saved_accounts().await?;
        let pending = self
            .login
            .lock()
            .await
            .as_ref()
            .map(|login| (login.record.clone(), login.settings.clone()));
        if let Some((record, settings)) = pending {
            let connection = Connection::Model { settings };
            let entry = found
                .entry(account_id(&connection))
                .or_insert_with(|| self.gathered(connection, ""));
            entry.account.connection_record = Some(record);
            entry.pending = true;
        }
        let discovery: Option<Discovery> = std::fs::read(self.directory.join("discovery.json"))
            .ok()
            .filter(|bytes| bytes.len() <= 2_097_152)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        for candidate in discovery
            .map(|discovery| discovery.candidates)
            .unwrap_or_default()
        {
            if candidate.availability != Availability::Installed {
                continue;
            }
            let Some(config) = candidate.config else {
                continue;
            };
            let connection = Connection::Harness { config };
            found.entry(account_id(&connection)).or_insert_with(|| {
                let mut gathered = self.gathered(connection, &candidate.name);
                gathered.found = true;
                gathered
            });
        }
        Ok(found)
    }

    /// The account as the Providers page shows it: its state from its credential, a browser
    /// sign-in still waiting and its newest check; a safe hint; its models and the person's
    /// choices among them.
    async fn describe(&self, gathered: &Gathered, preferences: &Preferences) -> Account {
        let mut account = gathered.account.clone();
        // A failed check made before the credential was saved was about an earlier one.
        let mut saved_at = None;
        match &gathered.connection {
            Connection::Model { settings } => {
                let native = fiote::communication::native::has_native_login(settings);
                account.auth_kind = self.catalog.method(settings).ok().map(|method| method.kind);
                let needs_key = account.auth_kind != Some(fiote::adapters::AuthKind::None);
                let slot = credentials::slot(settings);
                account.state = if needs_key {
                    saved_at = self.credentials.saved_at(&slot).await.ok().flatten();
                    match self.credentials.key(&slot).await {
                        Ok(Some(key)) if native => {
                            match fiote::communication::auth::Account::decode(&key) {
                                Ok(signed) => {
                                    if let Some(email) = &signed.email {
                                        account.hint = masked(email);
                                    }
                                    if signed.enabled()
                                        && signed.refresh_token.0.is_empty()
                                        && signed.expires_at
                                            <= nucleus::operation::now_ms() / 1000 + 60
                                    {
                                        AccountState::SignInAgain
                                    } else if signed.enabled() {
                                        AccountState::Ready
                                    } else if signed.access_token.0.is_empty() {
                                        AccountState::SignInAgain
                                    } else {
                                        AccountState::PlanUnavailable
                                    }
                                }
                                Err(error) => {
                                    account.detail = error;
                                    AccountState::SignInAgain
                                }
                            }
                        }
                        Ok(Some(_)) => AccountState::Ready,
                        Ok(None) => AccountState::SignInAgain,
                        Err(error) => {
                            account.detail = error;
                            AccountState::SignInAgain
                        }
                    }
                } else {
                    AccountState::Ready
                };
                // A custom endpoint's name already says where it is.
                if account.hint.is_empty() {
                    account.hint = if native || !settings.account.is_empty() {
                        masked(&settings.account)
                    } else if self.catalog.custom_endpoint(settings) {
                        String::new()
                    } else {
                        host(&settings.endpoint)
                    };
                }
            }
            Connection::Harness { config } => {
                account.hint = file_name(&config.command);
                account.state = if gathered.found {
                    AccountState::Found
                } else {
                    AccountState::Ready
                };
            }
            Connection::External => account.state = AccountState::Ready,
        }
        if gathered.pending {
            account.state = AccountState::Pending;
        }
        if let Some((at, check)) = &gathered.checked {
            account.models = listed(check);
            account.catalog_at = check.settings["catalog_at"].as_str().map(str::to_owned);
            account.catalog_stale = check.settings["catalog_stale"] == true;
            let current = saved_at.is_none_or(|saved| saved <= *at);
            // Retain the model list after rotating an API key. Only a
            // response using the new key can confirm that it works.
            let replaced_key =
                !current && account.auth_kind == Some(fiote::adapters::AuthKind::ApiKey);
            if !replaced_key {
                account.checked_at = Some(chrono::DateTime::<chrono::Utc>::from(*at).to_rfc3339());
                if account.detail.is_empty() {
                    account.detail = check.detail.clone();
                }
            }
            if !replaced_key && account.state == AccountState::Ready {
                // Only a real answer earns "Answered"; a listed catalog proves no entitlement.
                if check.ready && check.stage == Stage::Inference {
                    account.state = AccountState::Answered;
                } else if !check.ready && current {
                    account.state = match check.stage {
                        Stage::Configuration => AccountState::Ready,
                        Stage::Authentication => AccountState::SignInAgain,
                        Stage::ModelDiscovery | Stage::Inference if account.route == "model" => {
                            match Failure::of_reply(&check.detail).repair {
                                Repair::ChooseModel => AccountState::Ready,
                                Repair::SignIn => AccountState::SignInAgain,
                                Repair::Retry => AccountState::Unreachable,
                            }
                        }
                        _ => AccountState::Unreachable,
                    };
                }
            }
        }
        if let Some(choices) = preferences.accounts.get(&account.id) {
            account.nickname = choices.nickname.clone();
            account.manual_models = choices
                .manual_models
                .iter()
                .filter(|id| !account.models.iter().any(|m| m.id == id.as_str()))
                .cloned()
                .collect();
            account.favorites = choices.favorites.clone();
            account.default_model = choices
                .default_model
                .as_ref()
                .filter(|id| {
                    (choices.typed_default && account.models.is_empty())
                        || choices.manual_models.contains(*id)
                        || account.models.iter().any(|model| model.id == id.as_str())
                })
                .cloned();
        }
        account
    }

    /// The models account `id` listed at its newest check, when one did.
    pub(super) async fn account_models(&self, id: &str) -> Vec<ModelChoice> {
        match self.saved_accounts().await {
            Ok(mut found) => found
                .remove(id)
                .and_then(|gathered| gathered.checked)
                .map(|(_, check)| listed(&check))
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    }

    /// A failed refresh and a test message are observations about connectivity.
    /// Neither may delete a successful catalog or make an old list look fresh.
    pub(super) async fn retain_catalog(
        &self,
        account: &str,
        check: &mut Check,
    ) -> Result<(), String> {
        if check.stage != Stage::Inference && (check.ready || check.stage == Stage::Authentication)
        {
            return Ok(());
        }
        if let Some((_, old)) = self
            .saved_accounts()
            .await?
            .remove(account)
            .and_then(|g| g.checked)
            && old.settings["models"].is_array()
        {
            check.settings = old.settings;
            if check.stage != Stage::Inference {
                check.settings["catalog_stale"] = true.into();
            }
        }
        Ok(())
    }

    pub(super) async fn account_preference(
        &self,
        account: String,
        name: Option<String>,
        model: Option<String>,
    ) -> Result<(), String> {
        let _lock = self.profile_lock.lock().await;
        let saved = self
            .saved_accounts()
            .await?
            .remove(&account)
            .ok_or("The account is no longer saved here.")?;
        if !matches!(saved.connection, Connection::Model { .. }) {
            return Err("Choose a model account.".into());
        }
        let mut preferences = self.preferences();
        let choices = preferences.accounts.entry(account).or_default();
        if let Some(name) = name {
            let name = name.trim();
            if name.chars().count() > 48 || name.chars().any(char::is_control) {
                return Err("Use a single line of up to 48 characters.".into());
            }
            choices.nickname = name.into();
        }
        if let Some(model) = model {
            let model = model.trim();
            if model.is_empty() || model.len() > 256 || model.chars().any(char::is_control) {
                return Err("Enter a model ID up to 256 bytes long.".into());
            }
            if !choices.manual_models.iter().any(|id| id == model) {
                if choices.manual_models.len() >= 64 {
                    return Err("This account already has 64 manual model IDs.".into());
                }
                choices.manual_models.push(model.into());
            }
        }
        save(&self.directory.join(PREFERENCES), &preferences)
    }

    /// Resolve the clicked row on the host. A different Fiote's current selection
    /// and the Castle's cached editor state have no bearing on reauthentication.
    pub(super) async fn saved_model_account(&self, id: &str) -> Result<(String, Settings), String> {
        let entry = self
            .saved_accounts()
            .await?
            .remove(id)
            .ok_or("This account is no longer on this computer.")?;
        let Connection::Model { settings } = entry.connection else {
            return Err("Choose a model account.".into());
        };
        let record = entry
            .account
            .connection_record
            .or_else(|| entry.account.used_by.first().cloned())
            .ok_or("This account is no longer attached to a Fiote.")?;
        // Read the matching launch on this record, including its own directory.
        if let Some(current) = self.load(&record)?
            && current.agent.is_none()
            && credentials::slot(&current.settings) == id
        {
            return Ok((record, current.settings));
        }
        Ok((
            record,
            self.profiles(&record)?
                .entries
                .into_iter()
                .find_map(|p| {
                    if let Connection::Model { settings } = p.connection
                        && credentials::slot(&settings) == id
                    {
                        Some(settings)
                    } else {
                        None
                    }
                })
                .unwrap_or(settings),
        ))
    }

    /// Probe only a saved model provider. Never launch a program or send a message.
    pub(super) async fn refresh_models(&self, id: &str) -> Result<Check, String> {
        let (record, settings) = self.saved_model_account(id).await?;
        let (mut profile, previous) = {
            let _lock = self.profile_lock.lock().await;
            let profiles = self.profiles(&record)?;
            let profile = if let Some(p) = profiles
                .entries
                .into_iter()
                .find(|p| account_id(&p.connection) == id)
            {
                p
            } else {
                let current = self
                    .load(&record)?
                    .filter(|c| c.agent.is_none() && credentials::slot(&c.settings) == id)
                    .ok_or("The selected account changed.")?;
                self.store_model_profile(&record, &current.settings, false)?
            };
            let previous = self
                .profile_check(&record, &profile)
                .await
                .map(|(at, _)| at);
            (profile, previous)
        };
        // A deleted checkout does not prevent account discovery.
        if let Connection::Model { settings } = &mut profile.connection {
            settings.directory.clear();
        }
        let credential = self.credentials.key(id).await?;
        let session = if fiote::communication::native::has_native_login(&settings) {
            let lock = self
                .refresh_locks
                .lock()
                .await
                .entry(id.into())
                .or_default()
                .clone();
            Some(fiote::communication::native::session(
                Arc::new(credentials::Credential {
                    store: self.credentials.clone(),
                    slot: id.into(),
                }),
                lock,
            )?)
        } else {
            None
        };
        let (mut check, _) = fiote::communication::check::probe_account(
            &profile,
            &self.catalog,
            credential.as_ref(),
            session,
        )
        .await;
        let _lock = self.profile_lock.lock().await;
        let current = self
            .profiles(&record)?
            .entries
            .into_iter()
            .find(|p| p.id == profile.id && account_id(&p.connection) == id)
            .ok_or("The selected account changed.")?;
        if self
            .profile_check(&record, &current)
            .await
            .map(|(at, _)| at)
            != previous
        {
            return Err("A newer check is already available.".into());
        }
        self.retain_catalog(id, &mut check).await?;
        self.save_profile_check(&record, &current, &check)?;
        Ok(check)
    }

    /// Compare only verified provider subjects, never masked addresses.
    pub(super) async fn reject_duplicate_login(
        &self,
        slot: &str,
        key: &Secret,
    ) -> Result<(), String> {
        let signed = fiote::communication::auth::Account::decode(key)?;
        for (id, entry) in self.saved_accounts().await? {
            if id != slot
                && entry.account.provider == fiote::communication::auth::PROVIDER
                && let Some(other) = self.credentials.key(&id).await?
                && let Ok(other) = fiote::communication::auth::Account::decode(&other)
                && other.subject == signed.subject
            {
                let hint = other
                    .email
                    .as_deref()
                    .map(masked)
                    .unwrap_or_else(|| masked(&id));
                return Err(format!(
                    "ChatGPT · {hint} is already saved. Use that account's models or choose Sign in again on its row."
                ));
            }
        }
        Ok(())
    }

    /// Every account on this computer, those in use first and those only found last.
    pub(super) async fn accounts(&self) -> Result<Vec<Account>, String> {
        let preferences = self.preferences();
        let mut accounts = Vec::new();
        for gathered in self.gather().await?.values() {
            accounts.push(self.describe(gathered, &preferences).await);
        }
        accounts.sort_by(|a, b| {
            (a.state == AccountState::Found)
                .cmp(&(b.state == AccountState::Found))
                .then_with(|| a.provider_label.cmp(&b.provider_label))
                .then_with(|| a.hint.cmp(&b.hint))
                .then_with(|| a.id.cmp(&b.id))
        });
        // Two addresses can share the same masked form. A short, local slot
        // fingerprint distinguishes the rows without exposing either address.
        for group in accounts.chunk_by_mut(|a, b| a.provider == b.provider && a.hint == b.hint) {
            if group.len() > 1 && group[0].provider == fiote::communication::auth::PROVIDER {
                for a in group {
                    let tag = Sha256::digest(a.id.as_bytes());
                    a.hint.push_str(&format!(" · {:02x}{:02x}", tag[0], tag[1]));
                }
            }
        }
        // A gateway may serve several catalogs at different paths on one
        // host. Show the path only when the host alone would be ambiguous.
        for group in accounts.chunk_by_mut(|a, b| a.provider_label == b.provider_label) {
            if group.len() > 1
                && group[0].provider_label == custom_label(&group[0].provider, &group[0].endpoint)
            {
                for account in group {
                    if let Some((_, address)) = account.endpoint.split_once("://")
                        && let Some((_, path)) = address.split_once('/')
                    {
                        account.provider_label.push('/');
                        account.provider_label.push_str(path.trim_end_matches('/'));
                    }
                }
            }
        }
        Ok(accounts)
    }

    /// Gives `record` an account another Fiote already uses, without signing in again: the
    /// credential belongs to the account, not to a Fiote. The connection is copied into this
    /// Fiote's connections when missing and selected. An empty `model` keeps this Fiote's model
    /// when the account offers it, else takes the account's default or its first listed model.
    /// An unchecked connection can still supply its configured model. This Fiote keeps its
    /// folder and enabled setting. A Fiote with no previous connection starts on.
    pub(super) async fn use_account(
        &self,
        record: &str,
        account: &str,
        model: &str,
    ) -> Result<String, String> {
        self.record(record).await?;
        let _profile_lock = self.profile_lock.lock().await;
        let preferences = self.preferences();
        let gathered = self
            .gather()
            .await?
            .remove(account)
            .ok_or("This account is no longer on this computer.")?;
        let described = self.describe(&gathered, &preferences).await;
        let previous = self.load(record)?;
        let enabled = previous
            .as_ref()
            .filter(|config| config.agent.is_some() || !config.settings.provider.0.is_empty())
            .is_none_or(|config| config.settings.enabled);
        let connection = match gathered.connection {
            Connection::Model { settings: source } => {
                let current = previous
                    .as_ref()
                    .filter(|config| config.agent.is_none())
                    .map(|config| &config.settings);
                let offered = |id: &str| described.models.iter().any(|model| model.id == id);
                let model = if !model.trim().is_empty() {
                    model.trim().to_owned()
                } else if let Some(current) = current.filter(|current| offered(&current.model)) {
                    current.model.clone()
                } else if let Some(default) = described.default_model.as_ref() {
                    default.clone()
                } else if let Some(first) = described.models.first() {
                    first.id.clone()
                } else if gathered.checked.is_none() && !source.model.is_empty() {
                    source.model.clone()
                } else {
                    return Err("Check this account to list its models or enter a model identifier in Providers.".into());
                };
                // Thinking, speed and context stay this Fiote's; configuring fits them to the
                // model and says what changed.
                Connection::Model {
                    settings: Settings {
                        enabled,
                        provider: source.provider.clone(),
                        auth_method: source.auth_method.clone(),
                        endpoint: source.endpoint.clone(),
                        account: source.account.clone(),
                        model,
                        directory: previous
                            .as_ref()
                            .map(|config| config.settings.directory.clone())
                            .unwrap_or_default(),
                        reasoning: current.and_then(|current| current.reasoning.clone()),
                        fast: current.is_some_and(|current| current.fast),
                        context_budget_bytes: current
                            .and_then(|current| current.context_budget_bytes),
                    },
                }
            }
            other => other,
        };
        let mut profiles = self.profiles(record)?;
        let existing = profiles
            .entries
            .iter()
            .position(|profile| account_id(&profile.connection) == account);
        if existing.is_none() && profiles.entries.len() >= MAX_PROFILES {
            return Err(
                "This Fiote keeps at most 16 connections. Remove one before adding this account."
                    .into(),
            );
        }
        let stored = self
            .apply_connection(record, &connection, None, enabled)
            .await?;
        // The connection keeps what the Fiote stored, so both read back the same.
        let connection = match (connection, &stored) {
            (Connection::Model { .. }, Some(stored)) => Connection::Model {
                settings: Settings {
                    enabled: true,
                    ..stored.settings.clone()
                },
            },
            (Connection::Harness { config }, _) => Connection::Harness {
                config: self
                    .load(record)?
                    .and_then(|saved| saved.agent)
                    .unwrap_or(config),
            },
            (connection, _) => connection,
        };
        let id = match existing {
            Some(index) => {
                profiles.entries[index].connection = connection;
                profiles.entries[index].id.clone()
            }
            None => {
                let (preferred, name) = gathered.profile.clone().map_or_else(
                    || (None, described.provider_label.clone()),
                    |(id, name)| (Some(id), name),
                );
                let id = free_id(&profiles, preferred.as_deref(), account);
                profiles.entries.push(Profile {
                    id: id.clone(),
                    name: profile_name(&name),
                    connection,
                });
                id
            }
        };
        profiles.selected = Some(id);
        profiles.validate()?;
        save(&self.profile_path(record)?, &profiles)?;
        let label = if described.hint.is_empty() {
            described.provider_label.clone()
        } else {
            format!("{} · {}", described.provider_label, described.hint)
        };
        let Some(stored) = stored else {
            return Ok(format!("Saved: {label}."));
        };
        self.stored_matches(record, &stored.settings)
            .map_err(|reason| format!("Not saved: {reason}"))?;
        let name = described
            .models
            .iter()
            .find(|model| model.id == stored.settings.model)
            .map_or_else(|| stored.settings.model.clone(), |model| model.name.clone());
        let mut words = format!("Saved: {name} with {label}.");
        for note in &stored.notes {
            words.push(' ');
            words.push_str(note);
        }
        Ok(words)
    }

    /// Connects an account to Fiote `record`, as Settings → Providers → Add does. No model is
    /// needed: the key, when one is given, is saved for the account; the account becomes one of
    /// the Fiote's saved connections, so it can be checked and used; its models are listed at
    /// once; and the Fiote takes one it offers, as [`Self::use_account`] chooses, keeping its On
    /// or Off. Returns what was saved, in words starting with "Saved". When the account lists no
    /// model, it stays saved, the Fiote keeps what it had, and the words say why.
    pub(super) async fn connect_account(
        &self,
        record: &str,
        provider: &str,
        auth_method: &str,
        endpoint: &str,
        key: Option<Secret>,
    ) -> Result<String, String> {
        self.record(record).await?;
        let mut settings = Settings {
            provider: fiote::config::ProviderKind(provider.trim().into()),
            auth_method: auth_method.trim().into(),
            endpoint: endpoint.trim().into(),
            ..Settings::default()
        };
        self.catalog.validate_account(&mut settings)?;
        if fiote::communication::native::has_native_login(&settings) {
            return Err("Continue with ChatGPT to connect this account.".into());
        }
        let keyless = self.catalog.method(&settings)?.kind == fiote::adapters::AuthKind::None;
        if let Some(key) = key.filter(|key| !key.0.trim().is_empty()) {
            if keyless {
                return Err("This way of connecting takes no key.".into());
            }
            if key.0.len() > 65_536 {
                return Err("Enter a credential of at most 64 KiB.".into());
            }
            self.credentials
                .put(credentials::slot(&settings), key)
                .await?;
            self.assignment_wake.notify_one();
        }
        let connection = Connection::Model {
            settings: settings.clone(),
        };
        let account = account_id(&connection);
        let label = self.gathered(connection.clone(), "").account.provider_label;
        let profile = {
            let _profile_lock = self.profile_lock.lock().await;
            let mut profiles = self.profiles(record)?;
            let index = match profiles
                .entries
                .iter()
                .position(|profile| account_id(&profile.connection) == account)
            {
                Some(index) => index,
                None if profiles.entries.len() >= MAX_PROFILES => {
                    return Err("This Fiote keeps at most 16 connections. Remove one before adding this account.".into());
                }
                None => {
                    profiles.entries.push(Profile {
                        id: free_id(&profiles, None, &account),
                        name: profile_name(&label),
                        connection,
                    });
                    profiles.entries.len() - 1
                }
            };
            profiles.validate()?;
            save(&self.profile_path(record)?, &profiles)?;
            profiles.entries.swap_remove(index)
        };
        let credential = if keyless {
            None
        } else {
            self.credentials.key(&credentials::slot(&settings)).await?
        };
        let check =
            fiote::communication::check::probe(&profile, &self.catalog, credential.as_ref()).await;
        {
            // A slow probe must not reattach a catalog after the account was
            // removed or the connection was repurposed.
            let _lock = self.profile_lock.lock().await;
            if !self
                .profiles(record)?
                .entries
                .iter()
                .any(|saved| saved.id == profile.id && account_id(&saved.connection) == account)
            {
                return Err("This account is no longer on this computer.".into());
            }
            let mut persisted = check.clone();
            self.retain_catalog(&account, &mut persisted).await?;
            self.save_profile_check(record, &profile, &persisted)?;
        }
        // Connecting does not opt into an old model when discovery failed
        // or the refreshed catalog was empty. A typed ID is a separate choice.
        if !check.ready {
            return Ok(format!(
                "{label} is kept, but its models could not be listed: {}",
                check.detail
            ));
        }
        if listed(&check).is_empty() {
            if settings.provider.0 == "ollama" {
                return Ok("Ollama is running but has no models. Install a model on this server, then click Connect again.".into());
            }
            return Ok(format!(
                "{label} is kept, but it listed no models. Enter a model identifier on its page."
            ));
        }
        self.use_account(record, &account, "").await
    }

    /// Stars or unstars a model of an account, or makes it the account's default for new
    /// Fiotes. `default` false leaves the default as it is.
    pub(super) async fn account_model(
        &self,
        account: &str,
        model: &str,
        favorite: Option<bool>,
        default: bool,
    ) -> Result<(), String> {
        let model = model.trim();
        if model.is_empty() || model.len() > 256 || model.chars().any(char::is_control) {
            return Err("Choose a model identifier of at most 256 bytes.".into());
        }
        let _profile_lock = self.profile_lock.lock().await;
        let gathered = self
            .gather()
            .await?
            .remove(account)
            .ok_or("This account is no longer on this computer.")?;
        let models = gathered
            .checked
            .as_ref()
            .map(|(_, check)| listed(check))
            .unwrap_or_default();
        let mut preferences = self.preferences();
        let choices = preferences.accounts.entry(account.to_owned()).or_default();
        if default
            && !models.is_empty()
            && !models.iter().any(|m| m.id == model)
            && !choices.manual_models.iter().any(|m| m == model)
        {
            return Err(
                "This model is no longer listed. Choose another model in Providers.".into(),
            );
        }
        match favorite {
            Some(true) if !choices.favorites.iter().any(|starred| starred == model) => {
                if choices.favorites.len() >= MAX_FAVORITES {
                    return Err("Unstar a model before starring another.".into());
                }
                choices.favorites.push(model.to_owned());
            }
            Some(false) => choices.favorites.retain(|starred| starred != model),
            _ => {}
        }
        if default {
            choices.default_model = Some(model.to_owned());
            choices.typed_default = models.is_empty();
        }
        save(&self.directory.join(PREFERENCES), &preferences)
    }
}
