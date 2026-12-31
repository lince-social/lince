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
    previews: AtomicUsize,
    values: Mutex<Vec<String>>,
    usage: Mutex<Vec<Usage>>,
}

#[async_trait::async_trait]
impl TextOutput for Sink {
    fn preview(&self, prefix: &str, text: &str, delta: &str) {
        let index = self.previews.fetch_add(1, Ordering::Relaxed);
        if delta == "ç" {
            assert!(prefix.is_empty());
            assert_eq!(text.len(), (index + 1) * 2);
            if index < 10 {
                assert!(self.values.lock().unwrap().is_empty());
            }
        }
    }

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
        assert_eq!(sink.previews.load(Ordering::Relaxed), 1000);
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

const TIMED_PROMPT: &str = "Output the integers 1 through 220 in ascending order, separated by single spaces. Output only the numbers on one line. No punctuation, explanation, Markdown, code blocks, or tools.";

struct TimedOutput {
    start: std::time::Instant,
    first_byte: std::sync::OnceLock<Duration>,
    first_text: std::sync::OnceLock<Duration>,
    last_text: Mutex<(Duration, usize)>,
    usage: std::sync::OnceLock<Usage>,
}

#[async_trait::async_trait]
impl TextOutput for TimedOutput {
    fn first_byte(&self) {
        self.first_byte.get_or_init(|| self.start.elapsed());
    }

    async fn update(&self, text: &str) -> Result<(), String> {
        if !text.is_empty() {
            let now = self.start.elapsed();
            self.first_text.get_or_init(|| now);
            let mut last = self.last_text.lock().unwrap();
            if last.1 != text.len() {
                *last = (now, text.len());
            }
        }
        Ok(())
    }

    async fn usage(&self, usage: Usage) -> Result<(), String> {
        self.usage
            .set(usage)
            .map_err(|_| "Expected a single request.".to_string())
    }
}

async fn timed_request(provider: &dyn Provider, direct: bool, model: &str, sample: usize) {
    let input = vec![Message::User(TIMED_PROMPT.into())];
    let registry = Registry::default();
    let (_tx, rx) = watch::channel(false);
    let sink = TimedOutput {
        start: std::time::Instant::now(),
        first_byte: Default::default(),
        first_text: Default::default(),
        last_text: Default::default(),
        usage: Default::default(),
    };
    let text = tokio::time::timeout(Duration::from_secs(180), async {
        if direct {
            provider
                .stream("Answer briefly.", &input, &[], &sink)
                .await
                .map(|r| r.text)
        } else {
            run_streamed(provider, "Answer briefly.", input, &registry, rx, &sink).await
        }
    })
    .await
    .unwrap()
    .unwrap();
    let elapsed = sink.start.elapsed();
    let info = sink.usage.get().expect("reported usage");
    let first_byte = sink.first_byte.get().expect("a streamed response body");
    let first_seen = sink.first_text.get().expect("streamed text");
    let (last_seen, delivered) = *sink.last_text.lock().unwrap();
    let first = info
        .timing
        .as_ref()
        .and_then(|t| t.first_text_ms)
        .unwrap_or(first_seen.as_millis() as u64);
    let last = info
        .timing
        .as_ref()
        .and_then(|t| t.last_text_ms)
        .unwrap_or(last_seen.as_millis() as u64);
    let tokens = info.output_tokens.expect("reported output tokens");
    let visible = tokens.saturating_sub(info.reasoning_tokens.unwrap_or_default());
    let span = last.saturating_sub(first);
    let tps = (span != 0).then(|| visible.saturating_sub(1) as f64 * 1000. / span as f64);
    println!(
        "{}",
        json!({
            "model":model, "sample":sample, "route":if direct {"provider"} else {"harness"},
            "effort":"low", "tier":info.service_tier, "first_body_byte_ms":first_byte.as_millis(),
            "first_text_ms":first, "last_text_ms":last, "first_display_ms":first_seen.as_millis(),
            "last_display_ms":last_seen.as_millis(), "wall_ms":elapsed.as_millis(),
            "input_tokens":info.input_tokens, "cached_input_tokens":info.cached_input_tokens,
            "output_tokens":tokens, "reasoning_tokens":info.reasoning_tokens,
            "estimated_visible_tokens":visible, "estimated_decode_tps":tps,
            "estimated_wall_tps":visible as f64 / elapsed.as_secs_f64(),
            "timing":info.timing,
        })
    );
    assert_eq!(delivered, text.len());
    let expected = (1..=220)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(text.trim(), expected);
    assert!(visible >= 300);
}

#[tokio::test]
#[ignore = "Explicit local benchmark with a signed-in native account"]
async fn live_chatgpt_timed_text() {
    let (settings, key) = native_connection::existing_connection().await.unwrap();
    assert_eq!(settings.provider.0, "chatgpt");
    assert_eq!(settings.reasoning.as_deref(), Some("low"));
    assert!(!settings.fast);
    let mode = std::env::var("LINCE_FIOTE_BENCH_MODE").unwrap_or_else(|_| "harness".into());
    assert!(matches!(mode.as_str(), "harness" | "direct" | "both"));
    let runs = std::env::var("LINCE_FIOTE_BENCH_RUNS").map_or(3, |n| n.parse::<usize>().unwrap());
    assert!((1..=5).contains(&runs));
    let provider = native::provider(&settings, &key, None, None).unwrap();
    for sample in 1..=runs {
        for direct in [sample % 2 == 0, sample % 2 != 0] {
            if mode == "both" || direct == (mode == "direct") {
                timed_request(provider.as_ref(), direct, &settings.model, sample).await;
            }
        }
    }
}
