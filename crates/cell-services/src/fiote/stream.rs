use super::*;
use std::sync::{Mutex as SyncMutex, Weak};
use std::time::Instant;

type Channel = watch::Sender<HashMap<String, Draft>>;

#[derive(Default)]
pub(super) struct Streams(SyncMutex<HashMap<String, Weak<Channel>>>);

struct Draft {
    fiote: String,
    message: String,
    body: String,
    offset: usize,
    first: Instant,
    initial: usize,
    rate: Option<u64>,
}

#[derive(Clone)]
pub struct Replies {
    channel: Arc<Channel>,
    changes: watch::Receiver<HashMap<String, Draft>>,
}

impl Replies {
    pub async fn changed(&mut self) {
        let _ = self.changes.changed().await;
    }

    pub fn snapshot(&self) -> Vec<(String, Arc<str>, Option<u64>, String)> {
        self.channel
            .borrow()
            .values()
            .filter_map(|draft| {
                let body = draft.body.get(draft.offset..)?;
                (!body.is_empty()).then(|| {
                    (
                        draft.message.clone(),
                        Arc::from(body),
                        draft.rate,
                        draft.fiote.clone(),
                    )
                })
            })
            .collect()
    }
}

impl Host {
    pub fn live_replies(&self, thread: &str) -> Replies {
        let channel = self.streams.channel(thread);
        Replies {
            changes: channel.subscribe(),
            channel,
        }
    }
}

impl Streams {
    fn channel(&self, thread: &str) -> Arc<Channel> {
        let mut threads = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(channel) = threads.get(thread).and_then(Weak::upgrade) {
            return channel;
        }
        threads.retain(|_, channel| channel.strong_count() > 0);
        let channel = Arc::new(watch::Sender::new(HashMap::new()));
        threads.insert(thread.into(), Arc::downgrade(&channel));
        channel
    }

    pub(super) fn writer(&self, thread: &str, root: &str, fiote: &str) -> Writer {
        Writer {
            channel: self.channel(thread),
            root: root.into(),
            fiote: fiote.into(),
        }
    }
}

pub(super) struct Writer {
    fiote: String,
    channel: Arc<Channel>,
    root: String,
}

impl Writer {
    pub fn preview(&self, prefix: &str, text: &str, delta: &str) {
        self.channel.send_modify(|drafts| {
            let separator = if prefix.is_empty() || text.is_empty() {
                ""
            } else {
                "\n\n"
            };
            let size = prefix.len() + separator.len() + text.len();
            let draft = if let Some(draft) = drafts.get_mut(&self.root) {
                draft
            } else {
                drafts.entry(self.root.clone()).or_insert_with(|| Draft {
                    message: self.root.clone(),
                    fiote: self.fiote.clone(),
                    body: String::new(),
                    offset: 0,
                    first: Instant::now(),
                    initial: size,
                    rate: None,
                })
            };
            if !delta.is_empty() && draft.body.len() + delta.len() == size {
                draft.body.push_str(delta);
            } else {
                draft.body.clear();
                draft.body.push_str(prefix);
                draft.body.push_str(separator);
                draft.body.push_str(text);
            }
            if draft.initial <= prefix.len() || size < draft.initial {
                draft.first = Instant::now();
                draft.initial = size;
                draft.rate = None;
            }
            let elapsed = draft.first.elapsed().as_secs_f64();
            if elapsed >= 0.25 {
                draft.rate = Some(((size - draft.initial) as f64 / (3. * elapsed)).round() as u64);
            }
        });
    }

    pub fn segment(&self, message: &str, offset: usize) {
        self.channel.send_if_modified(|drafts| {
            let Some(draft) = drafts.get_mut(&self.root) else {
                return false;
            };
            if draft.message == message {
                return false;
            }
            message.clone_into(&mut draft.message);
            draft.offset = offset;
            true
        });
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.channel
            .send_if_modified(|drafts| drafts.remove(&self.root).is_some());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn streams_are_per_thread_follow_acp_segments_and_drop_with_the_turn() {
        let streams = Streams::default();
        let writer = streams.writer("first", "one", "a");
        let channel = streams.channel("first");
        let feed = Replies {
            changes: channel.subscribe(),
            channel,
        };
        writer.preview("", "café", "café");
        writer.preview("café", "next", "next");
        writer.preview("café", "next!", "!");
        assert_eq!(&*feed.snapshot()[0].1, "café\n\nnext!");
        assert!(streams.channel("other").borrow().is_empty());
        writer.segment("two", "café\n\n".len());
        assert_eq!(
            feed.snapshot(),
            vec![("two".into(), Arc::from("next!"), None, "a".into())]
        );
        let other = streams.writer("first", "three", "b");
        other.preview("", "parallel", "parallel");
        assert!(feed.snapshot().iter().any(|r| r.0 == "three" && r.3 == "b"));
        drop(writer);
        assert_eq!(&*feed.snapshot()[0].1, "parallel");
        drop(other);
        assert!(feed.snapshot().is_empty());
    }
}
