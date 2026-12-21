// non-lean-yet

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    acp,
    adapters::{AuthKind, Catalog},
    connection::{Capabilities, Check, Connection, Profile, Support},
    provider::{GenaiProvider, Model, Provider},
};
use crate::config::Secret;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    #[default]
    Configuration,
    Executable,
    Handshake,
    Authentication,
    Session,
    ModelDiscovery,
    Inference,
}

pub async fn probe(profile: &Profile, catalog: &Catalog, credential: Option<&Secret>) -> Check {
    let (check, agent) = probe_account(profile, catalog, credential, None).await;
    if let Some(agent) = agent {
        agent.connection.close();
    }
    check
}

/// An account page can use the program's advertised sign-in methods even
/// when it would not open a session. A successful session owns its options.
pub struct CheckedAgent {
    pub connection: std::sync::Arc<acp::Connection>,
    pub session: Option<acp::SessionOptions>,
}

/// A new account has no chosen model until we have the list. A missing
/// selection is different from an existing model absent from the list.
fn record_models(check: &mut Check, selected: &str, models: &[Model]) -> String {
    check.capabilities.settings = Support::Supported;
    let detail = if models.is_empty() {
        "The provider returned an empty model list. Install or enable a model, then check again."
            .into()
    } else if selected.is_empty() {
        match models.len() {
            1 => "Found one model. This check sent no message.".into(),
            count => format!("Found {count} models. This check sent no message."),
        }
    } else if models.iter().any(|model| model.id == selected) {
        "Your model is listed. This check sent no message.".into()
    } else {
        "Your model is missing from the list. Send a test message to check whether it answers."
            .into()
    };
    check.settings = json!({"models":models});
    detail
}

async fn probe_program(
    config: &acp::Config,
    check: &mut Check,
    program: &mut Option<CheckedAgent>,
) -> Result<String, String> {
    check.stage = Stage::Executable;
    acp::resolve(config)?;
    check.stage = Stage::Handshake;
    let connection = acp::Connection::open(config).await?;
    check.capabilities = Capabilities::harness(&connection);
    let agent = program.insert(CheckedAgent {
        connection,
        session: None,
    });
    check.stage = Stage::Session;
    let options = agent.connection.open_options(config).await.map_err(|error| {
        if matches!(error, acp::OpenError::SignInRequired) {
            check.stage = Stage::Authentication;
            if agent.connection.info.auth_methods.is_empty() {
                return "Authentication required. Sign in through the program's own settings, then choose Check.".into();
            }
        }
        error.message()
    })?;
    check.capabilities.settings = (!options.options.is_empty()).into();
    check.settings = json!({"session":options.session,"options":options.options});
    agent.session = Some(options);
    Ok("The agent opened a session. Send a message in a thread to test it.".into())
}

/// The caller keeps the checked program for sign-in and choices, or closes it.
pub async fn probe_account(
    profile: &Profile,
    catalog: &Catalog,
    credential: Option<&Secret>,
    session: Option<super::auth::Session>,
) -> (Check, Option<CheckedAgent>) {
    let mut check = Check {
        profile: profile.id.clone(),
        ready: false,
        detail: String::new(),
        capabilities: Capabilities::default(),
        settings: Value::Null,
        stage: Stage::Configuration,
    };
    let mut configured = profile.clone();
    if let Err(detail) = configured.validate() {
        check.detail = detail;
        return (check, None);
    }
    let profile = &configured;
    let mut program = None;
    let result = match &profile.connection {
        Connection::Harness { config } => probe_program(config, &mut check, &mut program).await,
        Connection::Model { settings } => {
            check.capabilities = Capabilities::model();
            // An account is checked without a model: listing its models is what the check is for.
            let mut settings = settings.clone();
            match catalog
                .validate_account(&mut settings)
                .and_then(|_| catalog.method(&settings).map(|method| method.kind))
            {
                Err(error) => Err(error),
                Ok(kind) => {
                    check.stage = Stage::Authentication;
                    if kind != AuthKind::None && credential.is_none() {
                        Err(match kind {
                            AuthKind::Browser => "Complete this connection's browser login.".into(),
                            _ => "Save an API key for this connection.".into(),
                        })
                    } else if settings.provider.0 == super::auth::PROVIDER {
                        check.capabilities.tools = Support::Supported;
                        check.capabilities.resume = Support::Supported;
                        check.capabilities.images = Support::Unknown;
                        check.capabilities.embedded_content = Support::Unknown;
                        check.stage = Stage::ModelDiscovery;
                        let selected = settings.model.clone();
                        match super::chatgpt::ChatGpt::new(
                            settings,
                            session.unwrap_or_else(|| super::auth::Session {
                                auth: super::auth::Auth::production()
                                    .expect("valid fixed native issuer"),
                                store: std::sync::Arc::new(super::auth::MemoryCredential(
                                    tokio::sync::Mutex::new(
                                        credential.cloned().unwrap_or_default(),
                                    ),
                                )),
                                lock: Default::default(),
                            }),
                        ) {
                            Err(error) => Err(error),
                            Ok(provider) => provider
                                .models()
                                .await
                                .map(|models| record_models(&mut check, &selected, &models)),
                        }
                    } else if catalog.driver(&settings.provider).is_some() {
                        check.capabilities.images = Support::Unsupported;
                        check.capabilities.embedded_content = Support::Unsupported;
                        Ok("This connection supports text and tools. Attachments are unavailable. This check sent no message.".into())
                    } else {
                        check.stage = Stage::ModelDiscovery;
                        match GenaiProvider::new(
                            &settings,
                            &credential.cloned().unwrap_or_default(),
                        ) {
                            Err(error) => Err(error),
                            Ok(provider) => Provider::models(&provider)
                                .await
                                .map(|models| record_models(&mut check, &settings.model, &models)),
                        }
                    }
                }
            }
        }
        Connection::External => {
            check.capabilities = Capabilities::external();
            Ok("Open the connection in Thread details. Send messages from the outside app.".into())
        }
    };
    match result {
        Ok(detail) => {
            check.ready = true;
            check.detail = detail;
        }
        Err(detail) => check.detail = detail,
    }
    (check, program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ProviderKind, Settings};

    /// A one-request endpoint on 127.0.0.1 that answers a model list request with `body`, after
    /// `expect` has looked at the request's head.
    async fn model_list(
        path: &'static str,
        body: &'static str,
        expect: fn(&str),
    ) -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
                let mut chunk = [0; 4096];
                let read = socket.read(&mut chunk).await.unwrap();
                assert!(read > 0);
                bytes.extend_from_slice(&chunk[..read]);
                assert!(bytes.len() <= 16384);
            }
            let request = String::from_utf8(bytes).unwrap();
            assert!(request.starts_with(&format!("GET {path} ")), "{request}");
            expect(&request.to_ascii_lowercase());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        (format!("http://{address}/v1/"), server)
    }

    #[tokio::test]
    async fn a_failed_local_check_points_to_the_server_without_requesting_a_key() {
        let (endpoint, server) = model_list("/api/tags", "invalid", |request| {
            assert!(!request.contains("authorization:"));
        })
        .await;
        let provider = GenaiProvider::new(
            &Settings {
                provider: ProviderKind("ollama".into()),
                endpoint: endpoint.trim_end_matches("v1/").into(),
                ..Default::default()
            },
            &Secret::default(),
        )
        .unwrap();
        let error = provider.check_models().await.unwrap_err();
        assert!(error.contains("Ollama is running") && error.contains("server address"));
        assert!(!error.contains("key"));
        server.await.unwrap();
    }

    /// Plan F1: an account is connected first and its models are discovered after, so checking one
    /// needs no model; the list keeps each model's human name, and falls back to its identifier.
    #[tokio::test]
    async fn an_account_is_checked_without_a_model_and_its_models_keep_their_names() {
        let root = tempfile::tempdir().unwrap();
        let (endpoint, server) = model_list(
            "/v1/models",
            r#"{"object":"list","data":[{"id":"brisk-1","object":"model","name":"Scripted Brisk","display_name":"Scripted Brisk"},{"id":"careful-2","object":"model","name":"Scripted Careful","context_length":32768},{"id":"plain-3","object":"model"}]}"#,
            |request| assert!(!request.contains("authorization:"), "{request}"),
        )
        .await;
        let catalog = Catalog::load(root.path()).await.unwrap();
        let account = Settings {
            provider: ProviderKind("openai".into()),
            auth_method: "none".into(),
            endpoint: endpoint.clone(),
            ..Default::default()
        };
        // A Fiote's settings need a model; an account does not.
        assert_eq!(
            catalog.validate(&mut account.clone()),
            Err("Enter a model name.".to_string())
        );
        catalog.validate_account(&mut account.clone()).unwrap();
        assert!(catalog.custom_endpoint(&account));
        let mut own = Settings {
            provider: ProviderKind("openai".into()),
            ..Default::default()
        };
        catalog.validate_account(&mut own).unwrap();
        assert!(!catalog.custom_endpoint(&own));
        let profile = Profile {
            id: "endpoint".into(),
            name: "Custom endpoint".into(),
            connection: Connection::Model { settings: account },
        };
        let mut check = probe(&profile, &catalog, None).await;
        assert!(check.ready, "{}", check.detail);
        assert_eq!(check.stage, Stage::ModelDiscovery);
        assert_eq!(check.detail, "Found 3 models. This check sent no message.");
        let models: Vec<crate::communication::provider::Model> =
            serde_json::from_value(check.settings["models"].clone()).unwrap();
        let named: Vec<(&str, &str)> = models
            .iter()
            .map(|model| (model.id.as_str(), model.name.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                ("brisk-1", "Scripted Brisk"),
                ("careful-2", "Scripted Careful"),
                ("plain-3", "plain-3")
            ]
        );
        // A context window in tokens becomes a limit in bytes, as the ChatGPT catalog's does.
        assert_eq!(models[1].context_budget_bytes, Some(32768 * 3));
        assert_eq!(models[0].context_budget_bytes, None);
        assert_eq!(
            record_models(&mut check, "brisk-1", &models),
            "Your model is listed. This check sent no message."
        );
        assert!(record_models(&mut check, "another", &models).contains("Send a test message"));
        assert_eq!(check.settings["models"].as_array().unwrap().len(), 3);
        assert!(record_models(&mut check, "", &[]).contains("empty model list"));
        assert_eq!(check.settings["models"], json!([]));
        server.await.unwrap();
    }

    /// Anthropic's list carries `display_name` and takes the key as `x-api-key`, never in the
    /// address.
    #[tokio::test]
    async fn an_anthropic_list_keeps_display_names_and_sends_the_key_in_its_header() {
        let root = tempfile::tempdir().unwrap();
        let (endpoint, server) = model_list(
            "/v1/models",
            r#"{"data":[{"type":"model","id":"claude-fixture-1","display_name":"Claude Fixture"}],"has_more":false}"#,
            |request| {
                assert!(request.contains("x-api-key: fixture-key"), "{request}");
                assert!(request.contains("anthropic-version: "), "{request}");
                assert!(!request.contains("authorization:"), "{request}");
            },
        )
        .await;
        let catalog = Catalog::load(root.path()).await.unwrap();
        let profile = Profile {
            id: "anthropic".into(),
            name: "Anthropic".into(),
            connection: Connection::Model {
                settings: Settings {
                    provider: ProviderKind("anthropic".into()),
                    endpoint,
                    ..Default::default()
                },
            },
        };
        let check = probe(&profile, &catalog, Some(&Secret("fixture-key".into()))).await;
        assert!(check.ready, "{}", check.detail);
        assert_eq!(check.settings["models"][0]["id"], "claude-fixture-1");
        assert_eq!(check.settings["models"][0]["name"], "Claude Fixture");
        server.await.unwrap();
    }

    #[test]
    fn a_model_list_names_each_model_and_refuses_what_it_cannot_show() {
        use crate::communication::provider::listed_models;
        let models = listed_models(&serde_json::json!({"data":[
            {"id":"a","display_name":"  Model A  ","name":"ignored"},
            {"id":"b","name":""},
            {"id":"c","name":"bad\nname","context_window":1000}
        ]}))
        .unwrap();
        let named: Vec<(&str, &str)> = models
            .iter()
            .map(|model| (model.id.as_str(), model.name.as_str()))
            .collect();
        assert_eq!(named, [("a", "Model A"), ("b", "b"), ("c", "c")]);
        assert_eq!(models[2].context_budget_bytes, None);
        assert!(listed_models(&serde_json::json!({"models":[]})).is_err());
        assert!(listed_models(&serde_json::json!({"data":[{"id":""}]})).is_err());
        assert!(listed_models(&serde_json::json!({"data":[{"name":"No id"}]})).is_err());
    }
}
