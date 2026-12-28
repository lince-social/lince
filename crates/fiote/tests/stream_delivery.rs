use fiote::{
    communication::native,
    config::{Secret, Settings},
    provider::{Message, Provider, Reply, TextOutput, ToolDefinition},
    runtime::run_streamed,
    tools::{Registry, Tool},
};
use nucleus::operation::Usage;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, watch};

#[path = "support/native_connection.rs"]
mod native_connection;

#[derive(Default)]
struct Sink {
    values: Mutex<Vec<String>>,
    usage: Mutex<Vec<Usage>>,
}

#[async_trait::async_trait]
impl TextOutput for Sink {
    async fn update(&self, text: &str) -> Result<(), String> {
        if self.values.lock().unwrap().last().is_none_or(|s| s != text) {
            tokio::time::sleep(Duration::from_millis(250)).await;
            self.values.lock().unwrap().push(text.into());
        }
        Ok(())
    }
    async fn usage(&self, usage: Usage) -> Result<(), String> {
        self.usage.lock().unwrap().push(usage);
        Ok(())
    }
}

struct Burst(Option<watch::Sender<bool>>);

#[async_trait::async_trait]
impl Provider for Burst {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        unreachable!()
    }
    async fn stream(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
        output: &dyn TextOutput,
    ) -> Result<Reply, String> {
        let mut text = String::new();
        for _ in 0..1000 {
            text.push('ç');
            output.append(&text, "ç").await?;
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        if let Some(stop) = &self.0 {
            stop.send_replace(true);
            std::future::pending::<()>().await;
        }
        output
            .usage(Usage::request("fixture".into(), None, None, None))
            .await?;
        Ok(Reply {
            text,
            ..Default::default()
        })
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_writer_does_not_hold_up_generation_and_stop_flushes_latest_text() {
    for cancel in [false, true] {
        let sink = Sink::default();
        let (tx, rx) = watch::channel(false);
        let start = tokio::time::Instant::now();
        let result = run_streamed(
            &Burst(cancel.then(|| tx.clone())),
            "",
            vec![],
            &Registry::default(),
            rx,
            &sink,
        )
        .await;
        assert_eq!(result.is_err(), cancel);
        assert!(start.elapsed() < Duration::from_secs(3));
        let saved = sink.values.lock().unwrap();
        assert_eq!(saved.first().unwrap(), "ç");
        assert_eq!(saved.last().unwrap(), &"ç".repeat(1000));
        assert!(saved.windows(2).all(|w| w[1].starts_with(&w[0])));
        assert!(saved.len() < 14);
        if !cancel {
            let reports = sink.usage.lock().unwrap();
            let timing = reports[0].timing.as_ref().unwrap();
            assert_eq!(timing.updates, 1000);
            assert_eq!(timing.saves, saved.len());
        }
    }
}

struct Lookup(Arc<AtomicUsize>);

#[async_trait::async_trait]
impl Tool for Lookup {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "lookup_test_code".into(),
            description: "Get the current test code. Takes no arguments.".into(),
            schema: json!({"type":"object","properties":{},"additionalProperties":false}),
        }
    }
    async fn run(&self, _: Value) -> Result<Value, String> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(json!({"code":"ORCHID-347"}))
    }
}

async fn smoke(settings: Settings, key: Secret) {
    let provider = native::provider(&settings, &key, None, None).unwrap();
    for kind in ["first", "repeat", "tool"] {
        let sink = Sink::default();
        let (_tx, rx) = watch::channel(false);
        let calls = Arc::new(AtomicUsize::new(0));
        let mut tools = Registry::default();
        let prompt = if kind == "tool" {
            tools.register(Lookup(calls.clone()));
            "Call lookup_test_code once with no arguments. Read the result and reply with the exact test code. /no_think"
        } else {
            "Print the numbers 1 through 30 in order, separated by spaces, with no other text. /no_think"
        };
        let input = vec![Message::User(prompt.into())];
        let result = tokio::time::timeout(
            Duration::from_secs(120),
            run_streamed(
                provider.as_ref(),
                "Answer briefly.",
                input,
                &tools,
                rx,
                &sink,
            ),
        )
        .await
        .unwrap()
        .unwrap();
        let saved = sink.values.lock().unwrap();
        assert_eq!(saved.last(), Some(&result));
        for report in sink.usage.lock().unwrap().iter() {
            println!(
                "{} {kind} input={:?} output={:?} cached={:?} reasoning={:?} tier={:?} timing={:?}",
                settings.model,
                report.input_tokens,
                report.output_tokens,
                report.cached_input_tokens,
                report.reasoning_tokens,
                report.service_tier,
                report.timing
            );
        }
        if kind == "tool" {
            assert_eq!(calls.load(Ordering::Relaxed), 1, "{result}");
            assert!(result.contains("ORCHID-347"), "{result}");
        } else {
            assert!(result.contains("30"), "{result}");
        }
    }
}

#[tokio::test]
#[ignore = "Uses the explicitly selected signed-in test account"]
async fn live_chatgpt_stream() {
    let (settings, key) = native_connection::existing_connection().await.unwrap();
    assert_eq!(settings.provider.0, "chatgpt");
    smoke(settings, key).await;
}

#[tokio::test]
#[ignore = "Requires a local Ollama server with qwen3:0.6b"]
async fn live_ollama_stream() {
    let server = std::env::var("OLLAMA_HOST").unwrap_or("127.0.0.1:11434".into());
    assert!(server.starts_with("127.0.0.1:"));
    smoke(
        Settings {
            provider: fiote::config::ProviderKind("ollama".into()),
            model: "qwen3:0.6b".into(),
            endpoint: format!("http://{server}/"),
            ..Default::default()
        },
        Secret::default(),
    )
    .await;
}

struct PartialFailure;
#[async_trait::async_trait]
impl Provider for PartialFailure {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        unreachable!()
    }
    async fn stream(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
        output: &dyn TextOutput,
    ) -> Result<Reply, String> {
        output.append("Test", "Test").await?;
        output.append("Test…", "…").await?;
        Err("interrupted stream".into())
    }
}

#[tokio::test(start_paused = true)]
async fn interruption_drains_unicode_text_before_reporting_the_error() {
    let sink = Sink::default();
    let (_tx, rx) = watch::channel(false);
    let error = run_streamed(&PartialFailure, "", vec![], &Registry::default(), rx, &sink)
        .await
        .unwrap_err();
    assert!(error.contains("interrupted stream"));
    assert_eq!(sink.values.lock().unwrap().last().unwrap(), "Test…");
}

struct SavingRace {
    writing: Notify,
    queued: Notify,
    attempts: Mutex<Vec<String>>,
    stop: Option<watch::Sender<bool>>,
    persistent: bool,
}

#[async_trait::async_trait]
impl TextOutput for SavingRace {
    async fn update(&self, text: &str) -> Result<(), String> {
        self.attempts.lock().unwrap().push(text.into());
        if text == "A" {
            self.writing.notify_one();
            self.queued.notified().await;
            return Err("First prefix failed".into());
        }
        if self.persistent {
            return Err("Still unavailable".into());
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Provider for SavingRace {
    async fn complete(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        unreachable!()
    }
    async fn stream(
        &self,
        _: &str,
        _: &[Message],
        _: &[ToolDefinition],
        output: &dyn TextOutput,
    ) -> Result<Reply, String> {
        output.update("A").await?;
        self.writing.notified().await;
        output.append("AB", "B").await?;
        output.append("ABC…", "C…").await?;
        self.queued.notify_one();
        if let Some(stop) = &self.stop {
            stop.send_replace(true);
            std::future::pending::<()>().await;
        }
        Ok(Reply {
            text: "ABC…".into(),
            calls: vec![fiote::provider::ToolCall {
                id: "blocked".into(),
                name: "lookup_test_code".into(),
                arguments: json!({}),
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[tokio::test(start_paused = true)]
async fn failed_prefix_saves_keep_the_latest_text_for_interruption_and_never_run_tools() {
    for cancel in [false, true] {
        for persistent in [false, true] {
            let (tx, rx) = watch::channel(false);
            let race = SavingRace {
                writing: Notify::new(),
                queued: Notify::new(),
                attempts: Mutex::default(),
                stop: cancel.then(|| tx.clone()),
                persistent,
            };
            let calls = Arc::new(AtomicUsize::new(0));
            let mut tools = Registry::default();
            tools.register(Lookup(calls.clone()));
            let error = tokio::time::timeout(
                Duration::from_secs(2),
                run_streamed(&race, "", vec![], &tools, rx, &race),
            )
            .await
            .unwrap()
            .unwrap_err();
            assert_eq!(error, "First prefix failed");
            assert_eq!(*race.attempts.lock().unwrap(), ["A", "ABC…"]);
            assert_eq!(calls.load(Ordering::Relaxed), 0);
        }
    }
}

struct Interleaved;
#[async_trait::async_trait]
impl Provider for Interleaved {
    async fn complete(
        &self,
        system: &str,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<Reply, String> {
        assert_eq!(system, "Ancestor\n\nFiote");
        assert_eq!(
            messages.first(),
            Some(&Message::User("Skill configured\nOnly this skill".into()))
        );
        assert_eq!(
            messages
                .iter()
                .filter(|v| matches!(v,Message::User(s) if s.contains("Only this skill")))
                .count(),
            1
        );
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "lookup_test_code");
        if let Some(Message::Tool { result, .. }) = messages.last() {
            assert_eq!(result["result"]["code"], "ORCHID-347");
            return Ok(Reply {
                text: "Answer".into(),
                ..Default::default()
            });
        }
        Ok(Reply {
            text: "Checking".into(),
            calls: vec![fiote::provider::ToolCall {
                id: "a".into(),
                name: "lookup_test_code".into(),
                arguments: json!({}),
                signatures: None,
            }],
            ..Default::default()
        })
    }
}

#[derive(Default)]
struct Captured {
    saves: Mutex<Vec<String>>,
    history: Mutex<Vec<Message>>,
    refuse: bool,
}

#[async_trait::async_trait]
impl TextOutput for Captured {
    async fn update(&self, text: &str) -> Result<(), String> {
        if self.refuse {
            return Err("Failed to save".into());
        }
        self.saves.lock().unwrap().push(text.into());
        Ok(())
    }
    async fn context(&self, messages: &[Message]) -> Result<(), String> {
        *self.history.lock().unwrap() = messages.to_vec();
        Ok(())
    }
}

#[tokio::test]
async fn configured_startup_is_not_journaled_and_each_stream_flushes_once_before_tools() {
    for refuse in [false, true] {
        let sink = Captured {
            refuse,
            ..Default::default()
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let mut tools = Registry::default();
        tools
            .startup
            .push(("Skill configured".into(), "Only this skill".into()));
        tools.register(Lookup(calls.clone()));
        tools.retain(|name| name == "lookup_test_code");
        let (_tx, rx) = watch::channel(false);
        let user = Message::User("Please check".into());
        let result = run_streamed(
            &Interleaved,
            "Ancestor\n\nFiote",
            vec![user.clone()],
            &tools,
            rx,
            &sink,
        )
        .await;
        assert_eq!(sink.history.lock().unwrap().first(), Some(&user));
        if refuse {
            assert_eq!(result.unwrap_err(), "Failed to save");
            assert_eq!(calls.load(Ordering::Relaxed), 0);
        } else {
            assert_eq!(result.unwrap(), "Checking\n\nAnswer");
            assert_eq!(
                *sink.saves.lock().unwrap(),
                vec!["Checking", "Checking\n\nAnswer"]
            );
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            assert_eq!(sink.history.lock().unwrap().len(), 4);
        }
    }
}
