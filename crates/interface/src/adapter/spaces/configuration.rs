//! The Configuration Sand works against the Cell that owns the request. Reads,
//! including storage accounting, run outside the adapter's request loop.
use super::super::{Adapter, runs::Outcome};
use crate::bus::{MutationId, Reply};
use cell::{CellRuntime, configuration::Configuration};
use engine::actions::Action;
use lince_tools_spaces::configuration::model::{self as ui, Request};
use std::sync::Arc;

fn snapshot(config: Configuration) -> ui::Snapshot {
    let discovery = &config.discovery;
    let minutes = discovery["local_until"]
        .as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map_or(0, |date| {
            (date.with_timezone(&chrono::Utc) - chrono::Utc::now())
                .num_minutes()
                .max(0)
        });
    ui::Snapshot {
        name: config.name,
        address: config.address,
        language: config.language,
        discovery: std::array::from_fn(|i| discovery[ui::DISCOVERY[i]].as_bool().unwrap_or(i == 1)),
        minutes,
        relays: discovery["relays"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        port: config.peer_port,
        network: lince_presentation_models::organ::peer_network_label(&config.peer_network),
        contacts: config
            .contacts
            .into_iter()
            .map(|c| ui::Contact {
                uid: c.uid,
                name: c.name,
                trust: c.trust,
                proximity: c.proximity,
            })
            .collect(),
        storage: ui::Storage {
            budget: config.storage.budget_bytes,
            database: config.storage.database_bytes,
            quarantine: config.storage.quarantine_bytes,
            total: config.storage.on_disk_bytes,
        },
    }
}

fn discovery(request: Request, previous: serde_json::Value) -> Result<Action, String> {
    let serde_json::Value::Object(mut fields) = previous else {
        return Err("Invalid discovery settings; refresh before changing them".into());
    };
    let minutes = match request {
        Request::FindLan => {
            for (key, value) in [("local", true), ("internet", false), ("direct", false)] {
                fields.insert(key.into(), value.into());
            }
            15
        }
        Request::Discovery {
            enabled,
            minutes,
            relays,
        } => {
            if minutes > 525_600 {
                return Err("Choose a LAN duration of at most one year".into());
            }
            let urls: Vec<_> = relays
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            let checked =
                engine::wire::configured_relays(Some(&serde_json::json!({ "relays": urls })))
                    .map_err(|e| e.to_string())?;
            fields.insert(
                "relays".into(),
                serde_json::json!(checked.iter().map(ToString::to_string).collect::<Vec<_>>()),
            );
            for (key, value) in ui::DISCOVERY.into_iter().zip(enabled) {
                fields.insert(key.into(), value.into());
            }
            if enabled[0] { minutes } else { 0 }
        }
        _ => return Err("Unknown discovery operation".into()),
    };
    fields.remove("local_until");
    if minutes > 0 {
        let expiry = chrono::Utc::now() + chrono::Duration::minutes(i64::from(minutes));
        fields.insert("local_until".into(), expiry.to_rfc3339().into());
    }
    Ok(Action::SetCellConfig {
        namespace: "lince.discovery".into(),
        fds: fields.into(),
    })
}

async fn apply(cell: &CellRuntime, action: Action) -> Result<(), Arc<str>> {
    cell.engine
        .act(action, None)
        .await
        .map(|_| ())
        .map_err(|e| Arc::from(e.to_string()))
}

async fn execute(cell: CellRuntime, request: Request) -> Outcome {
    match request {
        Request::Refresh => {}
        Request::Budget { mib } => {
            cell.set_storage_budget(ui::budget_bytes(mib)?)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
        }
        Request::Port { port } => {
            apply(
                &cell,
                Action::SetCellConfig {
                    namespace: "lince.network".into(),
                    fds: serde_json::json!({"peer_port": port}),
                },
            )
            .await?;
        }
        Request::Language { tag } => {
            let language =
                lince_i18n::Language::from_tag(&tag).ok_or("Unknown interface language")?;
            apply(
                &cell,
                Action::Vocabulary {
                    request: nucleus::vocabulary::Command::SetLanguage {
                        language: language.tag().into(),
                    },
                },
            )
            .await?;
        }
        Request::Identity { name, address } => {
            let (name, address) = (name.trim(), address.trim());
            if name.is_empty() || name.chars().count() > 160 || address.chars().count() > 2048 {
                return Err(
                    "Use a name of 1–160 characters and an address of at most 2048 characters"
                        .into(),
                );
            }
            let organ = store::organs::local(&cell.store.pool)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?
                .ok_or("Local Organ unavailable")?;
            apply(
                &cell,
                Action::EditRecordText {
                    target: organ.uid,
                    head: Some(name.into()),
                    body: Some(address.into()),
                },
            )
            .await?;
        }
        Request::Contact {
            uid,
            trust,
            proximity,
        } => {
            if !["unknown", "known", "blocked"].contains(&trust.as_str()) {
                return Err("Choose a valid trust value".into());
            }
            let known = store::organs::contacts(&cell.store.pool)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?;
            if !known.iter().any(|c| c.record_uid == uid) {
                return Err("Choose a contact first".into());
            }
            apply(
                &cell,
                Action::SetContactTrust {
                    target: uid.clone(),
                    trust,
                },
            )
            .await?;
            apply(
                &cell,
                Action::SetContactProximity {
                    target: uid,
                    proximity,
                },
            )
            .await
            .map_err(|e| {
                Arc::<str>::from(format!(
                    "Contact trust was saved. Proximity could not be saved: {e}"
                ))
            })?;
        }
        request @ (Request::FindLan | Request::Discovery { .. }) => {
            let organ = store::organs::local(&cell.store.pool)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?
                .ok_or("Local Organ unavailable")?;
            let previous = cell::discovery::config(&cell.store, &organ.uid)
                .await
                .map_err(|e| Arc::<str>::from(e.to_string()))?
                .unwrap_or_else(|| serde_json::json!({}));
            apply(&cell, discovery(request, previous)?).await?;
        }
    }
    let config = cell
        .configuration()
        .await
        .map_err(|e| Arc::<str>::from(e.to_string()))?;
    Ok(Some(Reply::new(Arc::new(snapshot(config)))))
}

impl Adapter {
    pub(in crate::adapter) fn configuration_run(&mut self, id: MutationId, spec: &str) -> bool {
        let Some(body) = spec.strip_prefix(ui::PREFIX) else {
            return false;
        };
        let request = if body.len() > 32 * 1024 {
            Err("Configuration request is too large".to_owned())
        } else {
            serde_json::from_str::<Request>(body).map_err(|e| e.to_string())
        };
        let cell = self.runtime.clone();
        self.runs.start(id, false, move |_| {
            Box::pin(async move { execute(cell, request?).await })
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_lan_discovery_preserves_saved_relay_and_contact_settings() {
        let previous = serde_json::json!({"accept_unknown":true, "relays":["https://example.org"], "direct":true});
        let Action::SetCellConfig { fds, .. } = discovery(Request::FindLan, previous).unwrap()
        else {
            panic!("discovery action")
        };
        assert_eq!(fds["accept_unknown"], true);
        assert_eq!(fds["local"], true);
        assert_eq!(fds["direct"], false);
        assert_eq!(fds["internet"], false);
        assert_eq!(fds["relays"][0], "https://example.org");
        assert!(fds["local_until"].as_str().is_some());
    }
}
