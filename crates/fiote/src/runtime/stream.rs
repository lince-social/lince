use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use nucleus::operation::{RequestTiming, Usage};
use tokio::sync::{oneshot, watch};

use crate::provider::{Message, Provider, Reply, TextOutput, ToolDefinition};

pub(super) fn elapsed(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

#[derive(Default)]
struct Reports {
    first: Option<u64>,
    last: Option<u64>,
    updates: usize,
    usage: Vec<Usage>,
}

struct Stream<'a> {
    start: Instant,
    reports: &'a Mutex<Reports>,
    output: &'a dyn TextOutput,
    latest: watch::Sender<String>,
}

#[async_trait::async_trait]
impl TextOutput for Stream<'_> {
    fn plan_window(&self, window: crate::provider::PlanWindow) {
        self.output.plan_window(window);
    }

    fn first_byte(&self) {
        self.output.first_byte();
    }

    async fn usage(&self, usage: Usage) -> Result<(), String> {
        self.reports
            .lock()
            .expect("stream reports")
            .usage
            .push(usage);
        Ok(())
    }

    async fn update(&self, text: &str) -> Result<(), String> {
        self.append(text, "").await
    }

    async fn append(&self, text: &str, delta: &str) -> Result<(), String> {
        if text.len() > super::MAX_CONTEXT_BYTES {
            return Err("The reply exceeds the text limit.".into());
        }
        if !self.latest.send_if_modified(|previous| {
            if !delta.is_empty() && previous.len() + delta.len() == text.len() {
                previous.push_str(delta);
                return true;
            }
            if previous == text {
                return false;
            }
            text.clone_into(previous);
            true
        }) {
            return Ok(());
        }
        self.output.preview("", text, delta);
        let first = {
            let mut reports = self.reports.lock().expect("stream reports");
            let now = elapsed(self.start);
            reports.first.get_or_insert(now);
            reports.last = Some(now);
            reports.updates += 1;
            reports.updates == 1
        };
        if first {
            tokio::task::yield_now().await;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn receive(
    provider: &dyn Provider,
    system: &str,
    messages: &[Message],
    tools: &[ToolDefinition],
    output: &dyn TextOutput,
    stop: &mut watch::Receiver<bool>,
    prepare_ms: u64,
    preceding_timeline_ms: u64,
) -> Result<(Reply, bool), String> {
    let (latest, mut updates) = watch::channel(String::new());
    let (finished, mut completion) = oneshot::channel::<()>();
    let reports = Mutex::new(Reports::default());
    let start = Instant::now();
    let stream = Stream {
        start,
        latest,
        reports: &reports,
        output,
    };
    let read = async {
        let result = tokio::select! {
            biased;
            _ = stop.changed() => Err("Stopped by you.".into()),
            result = provider.stream(system, messages, tools, &stream) => result,
        };
        let result = result.map(|reply| {
            let flushed = reply.text == *stream.latest.borrow();
            (reply, flushed)
        });
        drop(stream);
        drop(finished);
        Ok::<_, (String, String)>((result, elapsed(start)))
    };
    let write = async {
        let mut first = None;
        let mut count = 0;
        let mut busy = 0;
        let mut ready = tokio::time::Instant::now();
        while updates.changed().await.is_ok() {
            if tokio::time::Instant::now() < ready {
                tokio::select! {
                    _ = tokio::time::sleep_until(ready) => {},
                    _ = &mut completion => {},
                }
            }
            let text = updates.borrow_and_update().clone();
            let started = tokio::time::Instant::now();
            let saving = Instant::now();
            if let Err(error) = output.update(&text).await {
                return Err((error, text));
            }
            busy += elapsed(saving);
            let interval = started
                .elapsed()
                .saturating_mul(2)
                .clamp(Duration::from_millis(60), Duration::from_millis(200));
            ready = started + interval;
            first.get_or_insert(elapsed(start));
            count += 1;
        }
        Ok((first, count, busy))
    };
    let joined = tokio::try_join!(read, write);
    let ((reply, provider_ms), (first_save_ms, saves, save_ms)) = match joined {
        Ok(result) => result,
        Err((error, attempted)) => {
            let pending = updates.borrow().clone();
            if pending != attempted {
                let _ = output.update(&pending).await;
            }
            return Err(error);
        }
    };
    let reports = reports.into_inner().expect("stream reports");
    for mut usage in reports.usage {
        usage.timing = Some(RequestTiming {
            prepare_ms,
            first_text_ms: reports.first,
            last_text_ms: reports.last,
            first_save_ms,
            provider_ms,
            save_ms,
            updates: reports.updates,
            saves,
            preceding_timeline_ms,
        });
        output.usage(usage).await?;
    }
    reply
}
