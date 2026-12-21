// non-lean-yet

use nucleus::{Cause, CauseKind, NewFact};

struct Origin {
    agent: String,
    thread: String,
    message: Option<String>,
}

tokio::task_local! {
    static ORIGIN: Origin;
    static EXTERNAL: ExternalAgent;
}

/// An operator-paired client has an identity independent of any conversation.
/// Only the local MCP dispatcher sets this scope, never an Action argument.
#[derive(Clone)]
pub struct ExternalAgent {
    pub id: String,
    pub write: bool,
    pub manage_commands: bool,
    pub execute_commands: bool,
}

impl ExternalAgent {
    pub async fn scope<F: std::future::Future>(&self, work: F) -> F::Output {
        EXTERNAL.scope(self.clone(), work).await
    }
}

pub(crate) fn external_agent() -> Option<ExternalAgent> {
    EXTERNAL.try_with(Clone::clone).ok()
}

pub async fn fiote<F: std::future::Future>(agent: &str, thread: &str, work: F) -> F::Output {
    fiote_from_message(agent, thread, None, work).await
}

pub async fn fiote_from_message<F: std::future::Future>(
    agent: &str,
    thread: &str,
    message: Option<&str>,
    work: F,
) -> F::Output {
    ORIGIN
        .scope(
            Origin {
                agent: agent.into(),
                thread: thread.into(),
                message: message.map(str::to_string),
            },
            work,
        )
        .await
}

pub(crate) fn stamp(fact: &mut NewFact) {
    if matches!(
        fact.cause.kind,
        CauseKind::UserEdit | CauseKind::TextEdit | CauseKind::Action
    ) {
        let payload = |fact: &NewFact| {
            fact.payload
                .as_deref()
                .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
                .filter(serde_json::Value::is_object)
                .unwrap_or_else(|| match &fact.payload {
                    Some(value) => serde_json::json!({"original_payload":value}),
                    None => serde_json::json!({}),
                })
        };
        if let Some(client) = external_agent() {
            let mut data = payload(fact);
            data["mcp_client"] = client.id.into();
            fact.payload = Some(data.to_string());
        }
        let _ = ORIGIN.try_with(|origin| {
            let mut payload = payload(fact);
            payload["fiote"] = serde_json::json!({"agent":origin.agent,"thread":origin.thread});
            if let Some(message) = &origin.message {
                payload["fiote"]["message"] = serde_json::json!(message);
            }
            fact.payload = Some(payload.to_string());
            fact.cause = Cause {
                kind: CauseKind::Fiote,
                uid: Some(origin.thread.clone()),
            };
        });
    }
}

/// The calling program cannot provide or override its Fiote identity.
pub fn current_fiote() -> Option<(String, String)> {
    ORIGIN
        .try_with(|origin| (origin.agent.clone(), origin.thread.clone()))
        .ok()
}

/// Only the local host constructs this receipt. It is never an Action
/// supplied by a native tool, a generated binding or a Karma program.
pub struct Handoff<'a> {
    pub fiote: &'a str,
    pub author: &'a str,
    pub thread: &'a str,
    pub message: &'a str,
    pub chain: &'a [String],
    pub request_id: &'a str,
}

impl Handoff<'_> {
    pub(crate) fn matches_origin(&self) -> bool {
        ORIGIN
            .try_with(|origin| {
                self.author == origin.agent
                    && self.thread == origin.thread
                    && origin
                        .message
                        .as_deref()
                        .is_none_or(|id| id == self.message)
            })
            .unwrap_or(true)
    }
}

/// A local host may pin the receiving conversation only for the already
/// recorded handoff that came from this exact parent turn.
pub(crate) fn permits_child_session(stored: &serde_json::Value, recipient: &str) -> bool {
    ORIGIN.try_with(|origin| {
        let source = &stored["source"];
        source["author"] == origin.agent
            && source["thread"] == origin.thread
            && origin.message.as_deref().is_none_or(|id| source["message"] == id)
            && stored["chain"].as_array().and_then(|chain| chain.last())
                .and_then(serde_json::Value::as_str) == Some(recipient)
    }).unwrap_or(false)
}

/// Check for delegated work without copying the origin's private identifiers.
pub fn is_fiote() -> bool {
    ORIGIN.try_with(|_| ()).is_ok()
}

pub(crate) fn component_origin() -> Option<nucleus::component::composition::Origin> {
    ORIGIN
        .try_with(|origin| nucleus::component::composition::Origin {
            agent: origin.agent.clone(),
            thread: origin.thread.clone(),
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nucleus::karma::{Consequence, Consequences};

    #[tokio::test]
    async fn mcp_cannot_defer_ungranted_actions_by_adding_a_rule() {
        let engine = crate::Engine::open_memory().await.unwrap();
        let mut client = ExternalAgent {
            id: nucleus::new_uid("mcp"),
            write: false,
            manage_commands: false,
            execute_commands: false,
        };
        let target = nucleus::new_uid("r");
        let check = async |client: &ExternalAgent, effect: Consequence| {
            let effects = Consequences::new(vec![effect]).unwrap();
            let result = client
                .scope(engine.validate_automatic_rule(&target, &effects, None, None))
                .await;
            assert!(external_agent().is_none());
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("cannot schedule that consequence")
            );
        };
        check(
            &client,
            Consequence::SetQuantity {
                value: Some(store::exact::one()),
            },
        )
        .await;
        check(
            &client,
            Consequence::InvokeCommand {
                command: "@test".into(),
            },
        )
        .await;
        client.execute_commands = true;
        check(
            &client,
            Consequence::RunCommand {
                command: "test".into(),
            },
        )
        .await;
        client.manage_commands = true;
        client.write = true;
        check(
            &client,
            Consequence::RunAction {
                action: "{}".into(),
            },
        )
        .await;
        check(&client, Consequence::ActivateFiote).await;
    }
}
