//! The decision engine only sees offered names and descriptions. The host
//! owns grants, bindings, tickets and the sealed, typed skill arguments.
use super::experiment::{Offer, read};
use fiote::{
    communication::decision::{Engine, Input, qwen},
    provider::{Message, Provider, Reply, ToolCall, ToolDefinition},
    tools::Registry,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, atomic::AtomicBool};

struct Router<'a> {
    model: &'a Engine,
    offers: [&'a Offer; 2],
    generation: u64,
    ticket: &'a str,
    choice: Mutex<Option<Value>>,
    result: Mutex<Option<Value>>,
}

#[async_trait::async_trait]
impl Provider for Router<'_> {
    async fn complete(
        &self,
        _: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        match messages.last() {
            Some(Message::User(text)) => {
                assert!(tools.iter().any(|tool| tool.name == "lince_geist"));
                assert!(self.choice.lock().unwrap().is_none());
                let request_id = nucleus::new_uid("route");
                let input = Input {
                    request_id: request_id.clone(),
                    generation: self.generation,
                    text: text.clone(),
                    context: String::new(),
                    admission: false,
                    routing: true,
                    candidates: self.offers.map(|offer| offer.description.clone()).into(),
                };
                let output = self.model.submit(input, Arc::new(AtomicBool::new(false)))?
                    .await.map_err(|error| error.to_string())??;
                if output.request_id != request_id || output.generation != self.generation
                    || output.model != qwen::ID || output.revision != qwen::REVISION
                {
                    return Err("Stale language decision".into());
                }
                let selected = output.destination.and_then(|choice| choice.value)
                    .ok_or("No unique destination selected")?;
                let index = self.offers.iter().position(|offer| offer.description.record == selected)
                    .ok_or("Unknown skill")?;
                let offer = self.offers[index];
                let request = offer.invoke(self.ticket);
                *self.choice.lock().unwrap() = Some(json!({
                    "offers":self.offers.map(|entry| &entry.description.title),
                    "selected":index + 1,"generation":output.generation,
                    "model_load_ms":output.cold_load_ms,"model_inference_ms":output.inference_ms,
                    "request_digest":nucleus::json::sha256_hex(&request).unwrap()
                }));
                Ok(Reply {
                    calls:vec![ToolCall {
                        id:self.ticket.into(),
                        name:"lince_geist".into(),
                        arguments:json!({"request":request.to_string()}),
                        signatures:None,
                    }],
                    ..Default::default()
                })
            }
            Some(Message::Tool {id, name, result})
                if id == self.ticket && name == "lince_geist" => {
                assert!(self.choice.lock().unwrap().is_some());
                assert!(self.result.lock().unwrap().replace(result.clone()).is_none());
                if result["ok"] != true {
                    return Err(format!("Native tool failed: {}",result["error"]));
                }
                // Never send the private trace, operator profile, or another
                // model prompt after an accepted call.
                Ok(Reply {text:"Experiment received.".into(), ..Default::default()})
            }
            _ => Err("Unexpected turn".into()),
        }
    }
}

pub async fn run(
    model: &Engine,
    tools: &Registry,
    text: &str,
    offers: [&Offer; 2],
    generation: u64,
    ticket: &str,
) -> Result<(Value, Value), String> {
    let router = Router {
        model,
        offers,
        generation,
        ticket,
        choice: Default::default(),
        result: Default::default(),
    };
    let (_cancel, stop) = tokio::sync::watch::channel(false);
    let reply = fiote::runtime::run(&router, "Choose one offered skill.",
        vec![Message::User(text.into())], tools, stop).await?;
    assert_eq!(reply, "Experiment received.");
    let result = router.result.into_inner().unwrap().ok_or("Missing Fiote receipt")?;
    let choice = router.choice.into_inner().unwrap().ok_or("Missing model decision")?;
    Ok((read(tools, result).await, choice))
}
