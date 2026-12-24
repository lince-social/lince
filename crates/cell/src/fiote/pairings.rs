//! Local operator settings. Pairing secrets never enter Records, provider
//! profiles, thread snapshots or the Fiote request catalogue.
use super::{Engine, Host, Secret, credentials};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use transport::{
    mcp::{
        new_token,
        paired::{Activity, Listener},
    },
    native::paired::{Client, Permissions},
};

const SLOT: &str = "local-mcp-clients";
const MAX_CLIENTS: usize = 16;

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    client: Client,
    token: Secret,
    revision: u64,
    enabled: bool,
}

#[derive(Default)]
struct Live {
    listener: Option<Listener>,
    activity: Arc<Activity>,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List,
    Add {
        name: String,
        permissions: Permissions,
    },
    Update {
        id: String,
        revision: u64,
        name: String,
        permissions: Permissions,
    },
    Enable {
        id: String,
        revision: u64,
        enabled: bool,
    },
    Revoke {
        id: String,
        revision: u64,
    },
    Copy {
        id: String,
        revision: u64,
        toml: bool,
    },
}

type Clients = BTreeMap<String, Saved>;

pub(super) struct Pairings {
    store: credentials::Store,
    clients: Clients,
    live: BTreeMap<String, Live>,
    unavailable: Option<String>,
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err("Enter an agent name of 1–64 characters.".into());
    }
    Ok(())
}

impl Pairings {
    pub(super) fn new(directory: &Path) -> Self {
        let store = credentials::Store::new(directory.join("mcp"));
        Self {
            store,
            clients: Clients::new(),
            live: BTreeMap::new(),
            unavailable: None,
        }
    }

    pub(super) async fn restore(&mut self, engine: &Arc<Engine>) {
        match self.load().await {
            Ok(clients) => {
                for (id, saved) in &clients {
                    self.start(engine, id, saved);
                }
                self.clients = clients;
            }
            // A damaged credential file must neither prevent the Cell starting
            // nor be silently overwritten with a new list.
            Err(error) => self.unavailable = Some(error),
        }
    }

    async fn load(&self) -> Result<Clients, String> {
        let Some(secret) = self.store.key(SLOT).await? else {
            return Ok(Clients::new());
        };
        let invalid = "Cannot read the local MCP pairings.";
        let clients: Clients = serde_json::from_str(&secret.0).map_err(|_| invalid)?;
        if clients.len() > MAX_CLIENTS {
            return Err(invalid.into());
        }
        for (id, saved) in &clients {
            if !nucleus::valid_uid(id, "mcp")
                || saved.client.id != *id
                || !transport::mcp::paired::valid_token(&saved.token.0)
                || saved.revision == u64::MAX
            {
                return Err(invalid.into());
            }
            validate_name(&saved.client.name)?;
            saved.client.permissions.validate()?;
        }
        Ok(clients)
    }

    fn start(&mut self, engine: &Arc<Engine>, id: &str, saved: &Saved) {
        let live = self.live.entry(id.to_owned()).or_default();
        live.error = None;
        if saved.enabled {
            match Listener::open(
                engine.clone(),
                saved.client.clone(),
                saved.token.clone(),
                live.activity.clone(),
            ) {
                Ok(listener) => live.listener = Some(listener),
                Err(error) => live.error = Some(error),
            }
        }
    }

    async fn persist(&self, clients: &Clients) -> Result<(), String> {
        let json = serde_json::to_string(clients).map_err(|_| "Cannot encode the MCP pairings.")?;
        self.store.put(SLOT.into(), Secret(json)).await
    }

    pub(super) async fn stop(&mut self, shutdown: bool) -> Result<(), String> {
        for live in self.live.values_mut() {
            if let Some(listener) = live.listener.take() {
                listener.close().await;
            }
        }
        if shutdown {
            self.unavailable = Some("The Cell is closing.".into());
        } else if self.clients.values().any(|saved| saved.enabled) {
            for saved in self.clients.values_mut().filter(|s| s.enabled) {
                saved.enabled = false;
                saved.revision += 1;
            }
            self.persist(&self.clients).await?;
        }
        Ok(())
    }

    fn list(&self) -> Value {
        Value::Array(
            self.clients
                .iter()
                .map(|(id, saved)| {
                    let live = &self.live[id];
                    json!({
                        "id":id, "name":saved.client.name, "permissions":saved.client.permissions,
                        "revision":saved.revision, "enabled":saved.enabled,
                        "listening":live.listener.as_ref().is_some_and(Listener::listening),
                        "error":live.error, "activity":live.activity.snapshot()
                    })
                })
                .collect(),
        )
    }

    async fn apply(
        &mut self,
        engine: &Arc<Engine>,
        request: Request,
    ) -> Result<Option<Secret>, String> {
        if let Some(error) = &self.unavailable {
            return Err(error.clone());
        }
        let editing = matches!(&request, Request::Add { .. } | Request::Update { .. });
        let mut clients = self.clients.clone();
        let (id, event) = match request {
            Request::List => return Ok(None),
            Request::Add { name, permissions } => {
                if clients.len() >= MAX_CLIENTS {
                    return Err(
                        "Remove a pairing before adding another. This Cell supports 16.".into(),
                    );
                }
                let id = nucleus::new_uid("mcp");
                let client = Client {
                    id: id.clone(),
                    name: name.trim().into(),
                    permissions,
                };
                clients.insert(
                    id.clone(),
                    Saved {
                        client,
                        token: new_token()?,
                        revision: 1,
                        enabled: true,
                    },
                );
                (id, "Paired")
            }
            Request::Update {
                id,
                revision,
                name,
                permissions,
            } => {
                let saved = current(&mut clients, &id, revision)?;
                saved.client.name = name.trim().into();
                saved.client.permissions = permissions;
                saved.revision += 1;
                (id, "Permissions saved")
            }
            Request::Enable {
                id,
                revision,
                enabled,
            } => {
                let saved = current(&mut clients, &id, revision)?;
                saved.enabled = enabled;
                saved.revision += 1;
                (id, if enabled { "Enabled" } else { "Disabled" })
            }
            Request::Revoke { id, revision } => {
                current(&mut clients, &id, revision)?;
                clients.remove(&id);
                (id, "Revoked")
            }
            Request::Copy { id, revision, toml } => {
                let saved = current(&mut clients, &id, revision)?;
                let live = &self.live[&id];
                if !saved.enabled || !live.listener.as_ref().is_some_and(Listener::listening) {
                    return Err("Reconnect the agent before copying its configuration.".into());
                }
                let config = configuration(saved, toml)?;
                live.activity.record("Configuration copied", true);
                return Ok(Some(config));
            }
        };
        if let Some(saved) = clients.get_mut(&id) {
            let client = &mut saved.client;
            validate_name(&client.name)?;
            if editing && let Some(records) = &mut client.permissions.records {
                if records.len() > 64 {
                    return Err("Choose up to 64 Records.".into());
                }
                for record in records.iter_mut() {
                    // Never reinterpret a pinned ID as another Record's slug.
                    if nucleus::valid_uid(record, "r") {
                        if !store::records::exists(&engine.store.pool, record)
                            .await
                            .map_err(|e| e.to_string())?
                        {
                            return Err(format!("Record {record} no longer exists."));
                        }
                        continue;
                    }
                    *record = store::records::resolve_uid(
                        &engine.store.pool,
                        record.trim_start_matches('@'),
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("Unknown Record {record}. Use a slug or Record ID."))?;
                }
                records.sort();
                records.dedup();
            }
            client.permissions.validate()?;
            let name = client.name.to_lowercase();
            if clients
                .iter()
                .any(|(uid, s)| *uid != id && s.client.name.to_lowercase() == name)
            {
                return Err("This agent name is in use.".into());
            }
        }
        self.persist(&clients).await?;
        if let Some(listener) = self.live.get_mut(&id).and_then(|l| l.listener.take()) {
            listener.close().await;
        }
        if let Some(saved) = clients.get(&id) {
            self.start(engine, &id, saved);
            self.live[&id].activity.record(event, true);
        } else {
            self.live.remove(&id);
        }
        self.clients = clients;
        Ok(None)
    }
}

fn current<'a>(clients: &'a mut Clients, id: &str, revision: u64) -> Result<&'a mut Saved, String> {
    clients
        .get_mut(id)
        .filter(|saved| saved.revision == revision)
        .ok_or_else(|| "This pairing changed. Refresh the agent list.".into())
}

// A copied configuration is the only response containing a private credential.
// The TOML form uses the local client's standard mcp_servers table.
fn configuration(saved: &Saved, toml: bool) -> Result<Secret, String> {
    let id = &saved.client.id;
    let token = &saved.token.0;
    // Match utils::instance::control_directory even when the client filters
    // the process environment or starts in another login session.
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let runtime = directory
        .to_str()
        .filter(|_| directory.is_absolute())
        .ok_or("Use an absolute UTF-8 runtime directory for MCP.")?;
    if toml {
        // JSON string escapes are valid TOML basic-string escapes. DEL must
        // also be escaped in TOML. IDs and tokens are generated locally.
        let quoted = json!(runtime).to_string().replace('\u{7f}', "\\u007f");
        Ok(Secret(format!(
            "[mcp_servers.lince]\ncommand = \"lince\"\nargs = [\"--mcp-stdio\"]\n[mcp_servers.lince.env]\nXDG_RUNTIME_DIR = {quoted}\nLINCE_MCP_PAIRING = \"{id}\"\nLINCE_MCP_TOKEN = \"{token}\"\n"
        )))
    } else {
        let env = json!({"LINCE_MCP_PAIRING":id,"LINCE_MCP_TOKEN":token,"XDG_RUNTIME_DIR":runtime});
        Ok(Secret(
            json!({"mcpServers":{"lince":{"command":"lince","args":["--mcp-stdio"],"env":env}}})
                .to_string(),
        ))
    }
}

impl Host {
    /// Only the local Fiote settings adapter handles this operation. It is
    /// deliberately absent from the model, remote and speech request APIs.
    pub async fn external_agents(&self, input: Value) -> Result<(Value, Option<Secret>), String> {
        let request = serde_json::from_value(input).map_err(|_| "Invalid MCP settings request.")?;
        let mut pairings = self.pairings.lock().await;
        let copy = pairings.apply(&self.engine, request).await?;
        Ok((pairings.list(), copy))
    }
}
