//! A local scripted provider and the actual Fiote registry. No external
//! requests, credentials, provider inference or operator conversation.
use super::*;
use fiote::{
    provider::{Message, Provider, Reply, ToolCall, ToolDefinition},
    tools::Registry,
};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::watch,
    time::{Duration, timeout},
};

struct Script {
    command: Value,
    turns: AtomicUsize,
    receipt: Mutex<Option<Value>>,
}

impl Script {
    fn new(command: Value) -> Self {
        Self { command, turns: Default::default(), receipt: Default::default() }
    }

    async fn run(&self, tools: &Registry, stop: watch::Receiver<bool>) -> Result<String,String> {
        fiote::runtime::run(self, "Use the single approved behavior.",
            vec![Message::User("Run the selected behavior once.".into())], tools, stop).await
    }
}

#[async_trait::async_trait]
impl Provider for Script {
    async fn complete(
        &self, _: &str, messages: &[Message], tools: &[ToolDefinition],
    ) -> Result<Reply,String> {
        match self.turns.fetch_add(1, Ordering::Relaxed) {
            0 => {
                assert!(tools.iter().any(|tool| tool.name == "lince_geist"));
                Ok(Reply { calls:vec![ToolCall {
                    id:"one".into(), name:"lince_geist".into(),
                    arguments:json!({"request":self.command.to_string()}), signatures:None,
                }], ..Default::default() })
            }
            1 => {
                let Some(Message::Tool {id, name, result}) = messages.last() else {
                    panic!("missing Fiote tool receipt");
                };
                assert_eq!(id, "one");
                assert_eq!(name, "lince_geist");
                assert_eq!(result["ok"], true, "{result}");
                assert_eq!(result["result"]["status"], "committed");
                *self.receipt.lock().unwrap() = Some(result["result"].clone());
                Ok(Reply {text:"Behavior completed.".into(), ..Default::default()})
            }
            _ => panic!("unexpected extra turn"),
        }
    }
}

pub(super) async fn invoke(tools: &Registry, command: Value) -> Value {
    let script = Script::new(command);
    let (_stop, rx) = watch::channel(false);
    assert_eq!(script.run(tools, rx).await.unwrap(), "Behavior completed.");
    assert_eq!(script.turns.load(Ordering::Relaxed), 2);
    script.receipt.into_inner().unwrap().unwrap()
}

#[tokio::test]
async fn cancelling_a_fiote_turn_withdraws_the_pending_provider_and_ignores_its_late_action() {
    let (engine, root) = host().await;
    let counter = record(&engine, "motion").await;
    let socket = root.path().join("sensor");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    request(&engine, json!({"do":"provider","name":"sensor","socket":socket})).await.unwrap();
    let binding = enable(&engine, json!({
        "name":"Private sensor","budget_ms":30000,"fiotes":["observer"],"reads":{},
        "runtime":{"structured":{"provider":"sensor","inputs":{"sample":{"literal":7}},
            "outputs":{"move":"boolean"}}},
        "actions":[{"when":{"read":"/model/move"},"call":{"owner":"engine","version":1,
            "member":"set-quantity-exact","subject":counter,"args":{"amount":"3"}}}]
    })).await;
    let (_connection, tools) = conversation(&engine, "observer");
    let ask = |ticket:&str| json!({"do":"invoke","binding":binding,"ticket":ticket});
    let (stop, rx) = watch::channel(false);
    let script = Script::new(ask("stopped"));
    let wait = Duration::from_secs(10);
    let next = || async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let len = stream.read_u32().await.unwrap() as usize;
        assert!((1..8192).contains(&len));
        let mut body = vec![0;len];
        stream.read_exact(&mut body).await.unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["inputs"], json!({"sample":7}));
        let bytes = serde_json::to_vec(&json!({"version":1,"nonce":value["nonce"],
            "outputs":{"move":true}})).unwrap();
        let mut reply = (bytes.len() as u32).to_be_bytes().to_vec();
        reply.extend_from_slice(&bytes);
        (stream, reply)
    };
    let turn = script.run(&tools, rx);
    tokio::pin!(turn);
    let (mut stream, reply) = tokio::select! {
        completed = &mut turn => panic!("Fiote finished before provider dispatch: {completed:?}"),
        accepted = timeout(wait, next()) => accepted.unwrap(),
    };
    stop.send(true).unwrap();
    let stopped = timeout(wait, &mut turn).await.unwrap().unwrap_err();
    assert!(stopped.contains("Stopped by you"), "{stopped}");
    assert_eq!(script.turns.load(Ordering::Relaxed), 1);
    assert!(script.receipt.lock().unwrap().is_none());
    // The accepted socket must lose its recipient immediately. Delayed
    // replies cannot be consumed by a subsequent ticket.
    let mut closed = [0;1];
    assert_eq!(timeout(wait, stream.read(&mut closed)).await.unwrap().unwrap(), 0);
    let _ = stream.write_all(&reply).await;
    let state = request(&engine, json!({"do":"inspect","binding":binding})).await.unwrap();
    assert!(state["pending"].is_null());
    let history = request(&engine, json!({"do":"history","binding":binding})).await.unwrap();
    assert_eq!(history[0]["status"], "withdrawn");
    assert_eq!(history[0]["effects"], 0);
    assert_eq!(level(&engine, &counter).await, DecimalValue::from_integer(0));
    assert_eq!(timeout(wait, tool(&tools, ask("stopped"))).await.unwrap()["ok"], false);

    let responder = async {
        let (mut stream, reply) = next().await;
        stream.write_all(&reply).await.unwrap();
    };
    let (seen, ()) = timeout(wait, async {
        tokio::join!(invoke(&tools, ask("new")), responder)
    }).await.unwrap();
    assert_eq!(seen["effects"].as_array().unwrap().len(), 1);
    assert_eq!(level(&engine, &counter).await, DecimalValue::from_integer(3));
}
