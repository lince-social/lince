use super::*;
use fiote::config::{
    Activity, Failure, ParticipantKind, Recipient, Repair, ThreadChoice, ThreadList, ThreadQuery,
    ThreadRow,
};

pub(super) fn always(id: &str) -> Recipient {
    Recipient {
        id: id.into(),
        mode: RecipientMode::Always,
    }
}

pub(super) async fn add_fiote(host: &Host, base: &str, head: &str) -> String {
    let record = host
        .handle(Request::Create {
            initial_role: None,
            head: head.into(),
            instructions: String::new(),
        })
        .await
        .unwrap()
        .record;
    let mut config = host.load(base).unwrap().unwrap();
    config.author = record.clone();
    save(&host.path(&record).unwrap(), &config).unwrap();
    record
}

pub(super) async fn person(host: &Host, head: &str) -> String {
    host.engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Person,
                head: head.into(),
                body: String::new(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap()
}

fn by_people(authors: &[String], fiotes: &[&str]) -> usize {
    authors
        .iter()
        .filter(|author| !fiotes.contains(&author.as_str()))
        .count()
}

async fn authors(host: &Host, thread: &str) -> Vec<String> {
    let mut authors = Vec::new();
    for row in rows(host, thread).await.into_iter().rev() {
        let metadata =
            store::records::get_extension(&host.engine.store.pool, &row.uid, "lince.message")
                .await
                .unwrap()
                .unwrap();
        authors.push(metadata["author"].as_str().unwrap().to_string());
    }
    authors
}

fn count(authors: &[String], who: &str) -> usize {
    authors.iter().filter(|author| *author == who).count()
}

pub(super) async fn settle(host: &Host) {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        let mut quiet = 0;
        while quiet < 30 {
            let busy = !host.running.lock().await.is_empty();
            if !busy && host.waiting.lock().await.is_empty() {
                quiet += 1;
            } else {
                quiet = 0;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

pub(super) async fn list(host: &Host, query: ThreadQuery) -> Vec<ThreadRow> {
    host.handle(Request::ThreadList { query })
        .await
        .unwrap()
        .thread_list
        .unwrap()
        .rows
}

pub(super) fn row<'a>(rows: &'a [ThreadRow], thread: &str) -> &'a ThreadRow {
    rows.iter().find(|row| row.thread == thread).unwrap()
}

struct Gate {
    replies: Vec<(String, String)>,
    gates: Vec<(String, Arc<tokio::sync::Semaphore>)>,
    observed: std::sync::Mutex<Vec<(String, Vec<Message>)>>,
}

impl Gate {
    fn new(records: &[&str]) -> Arc<Self> {
        Self::talking(
            records
                .iter()
                .map(|record| ((*record).to_string(), "Done.".to_string()))
                .collect(),
            records,
        )
    }

    fn talking(replies: Vec<(String, String)>, held: &[&str]) -> Arc<Self> {
        Arc::new(Self {
            replies,
            gates: held
                .iter()
                .map(|record| {
                    (
                        (*record).to_string(),
                        Arc::new(tokio::sync::Semaphore::new(0)),
                    )
                })
                .collect(),
            observed: Default::default(),
        })
    }

    async fn attach(self: &Arc<Self>, host: &mut Arc<Host>) {
        for (record, _) in &self.replies {
            host.engine
                .act(
                    Action::EditRecordText {
                        target: record.clone(),
                        head: None,
                        body: Some(format!("Test speaker {record}")),
                    },
                    None,
                )
                .await
                .unwrap();
        }
        Arc::get_mut(host).unwrap().provider = Some(self.clone());
    }

    fn open(&self, record: &str) {
        for (gated, gate) in &self.gates {
            if gated == record {
                gate.add_permits(1);
            }
        }
    }

    fn sent(&self, record: &str) -> Vec<Vec<Message>> {
        self.observed
            .lock()
            .unwrap()
            .iter()
            .filter(|(sent, _)| sent == record)
            .map(|(_, messages)| messages.clone())
            .collect()
    }

    async fn calls(&self, record: &str, calls: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            while self.sent(record).len() < calls {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[async_trait::async_trait]
impl Provider for Gate {
    fn validate_content(&self, content: &[nucleus::message::MessagePart]) -> Result<(), String> {
        nucleus::message::validate(content)
    }

    async fn complete(
        &self,
        prompt: &str,
        messages: &[Message],
        _: &[ToolDefinition],
    ) -> Result<Reply, String> {
        let fiote = self
            .replies
            .iter()
            .find(|(record, _)| prompt.ends_with(&format!("Test speaker {record}")))
            .cloned();
        let text = match fiote {
            Some((record, text)) => {
                self.observed
                    .lock()
                    .unwrap()
                    .push((record.clone(), messages.to_vec()));
                let gate = self
                    .gates
                    .iter()
                    .find(|(gated, _)| *gated == record)
                    .map(|(_, gate)| gate.clone());
                if let Some(gate) = gate {
                    gate.acquire()
                        .await
                        .map_err(|error| error.to_string())?
                        .forget();
                }
                text
            }
            None => "Done.".into(),
        };
        Ok(Reply {
            usage: None,
            replay: Vec::new(),
            text,
            calls: vec![],
        })
    }
}

#[tokio::test]
async fn automatic_thinking_stays_with_the_thread_until_the_model_is_reset() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let mut pinned = host.own_choice(&design).unwrap().unwrap();
    pinned.reasoning = None;
    pinned.fast = false;
    pinned.chat_only = true;
    host.thread_choose(&thread, pinned).await.unwrap();

    let mut config = host.load(&design).unwrap().unwrap();
    config.settings.reasoning = Some("high".into());
    config.settings.fast = true;
    let mut active = config.clone();
    assert!(
        host.apply_thread_choice(&thread, &design, &mut active)
            .await
            .unwrap()
    );
    assert_eq!(active.settings.reasoning, None);
    assert!(!active.settings.fast);

    host.thread_choose(
        &thread,
        ThreadChoice {
            fiote: design.clone(),
            chat_only: true,
            ..ThreadChoice::default()
        },
    )
    .await
    .unwrap();
    assert!(
        host.apply_thread_choice(&thread, &design, &mut config)
            .await
            .unwrap()
    );
    assert_eq!(config.settings.reasoning.as_deref(), Some("high"));
    assert!(config.settings.fast);
}

#[tokio::test]
async fn chat_only_withholds_tools_for_one_speaker_in_one_thread() {
    struct Probe;
    #[async_trait::async_trait]
    impl Provider for Probe {
        async fn complete(
            &self,
            prompt: &str,
            messages: &[Message],
            definitions: &[ToolDefinition],
        ) -> Result<Reply, String> {
            let mut calls = Vec::new();
            assert!(!prompt.contains("Chat only is on"));
            let text = if definitions.is_empty() {
                match messages.last() {
                    Some(Message::User(_)) => {
                        calls.push(ToolCall {
                            id: "unsolicited".into(),
                            name: "lince_describe".into(),
                            arguments: json!({}),
                            signatures: None,
                        });
                        ""
                    }
                    Some(Message::Tool { result, .. }) if result["ok"] == false => "Blocked.",
                    _ => return Err("Unexpected tool result.".into()),
                }
            } else if definitions.iter().any(|tool| tool.name == "lince_describe") {
                "Tools available."
            } else {
                return Err("Unexpected tools.".into());
            };
            Ok(Reply {
                text: text.into(),
                calls,
                replay: Vec::new(),
                usage: None,
            })
        }
    }

    let (mut host, _, _root, design, other) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    enable_lince_tools(&host, &design);
    enable_lince_tools(&host, &research);
    Arc::get_mut(&mut host).unwrap().provider = Some(Arc::new(Probe));
    let (thread, _) = host
        .new_thread(
            None,
            "Conversation".into(),
            vec![always(&design), always(&research)],
            vec![ThreadChoice {
                fiote: design.clone(),
                chat_only: true,
                ..ThreadChoice::default()
            }],
        )
        .await
        .unwrap();
    let kept = host.thread_choice(&thread, &design).unwrap().unwrap();
    assert!(kept.chat_only && !kept.account.is_empty());
    assert_eq!(kept.model, "test-model");
    assert!(
        !host
            .thread_choice(&thread, &research)
            .unwrap()
            .unwrap()
            .chat_only
    );
    host.set_recipients(&other, vec![always(&design)])
        .await
        .unwrap();
    let mut session = local(&host);
    session.handle(send(&thread, "Ask both")).await;
    settle(&host).await;
    let seen = rows(&host, &thread).await;
    assert!(seen.iter().any(|r| r.body == "Blocked."));
    assert!(seen.iter().any(|r| r.body == "Tools available."));
    session.handle(send(&other, "Ask separately")).await;
    settle(&host).await;
    assert_eq!(rows(&host, &other).await[0].body, "Tools available.");
    host.thread_choose(
        &thread,
        ThreadChoice {
            chat_only: false,
            ..kept
        },
    )
    .await
    .unwrap();
    host.set_recipients(&thread, vec![always(&design)])
        .await
        .unwrap();
    session.handle(send(&thread, "Ask again")).await;
    settle(&host).await;
    assert_eq!(rows(&host, &thread).await[0].body, "Tools available.");
}

#[tokio::test]
async fn inspecting_a_secondary_fiote_does_not_reroute_the_thread() {
    let (host, _, _root, first, thread) = fixture(false).await;
    let second = add_fiote(&host, &first, "Research").await;
    let other = add_fiote(&host, &first, "Other").await;
    let actor = person(&host, "Gabriel").await;
    let selected = vec![
        always(&first),
        Recipient {
            id: second.clone(),
            mode: RecipientMode::Mentioned,
        },
        always(&actor),
    ];
    host.set_recipients(&thread, selected.clone())
        .await
        .unwrap();
    let inspect = |record: &str| Request::InspectParticipant {
        thread: thread.clone(),
        record: record.into(),
    };
    let view = host.handle(inspect(&second)).await.unwrap();
    assert_eq!(view.record, second);
    assert_eq!(view.recipients, selected);
    assert_eq!(host.thread_fiote(&thread).await.unwrap(), first);
    assert_eq!(
        host.session_target(&thread, Some(second.clone()))
            .await
            .unwrap(),
        second
    );
    assert!(host.session_target(&thread, Some(actor)).await.is_err());
    assert!(host.session_target(&thread, Some(other)).await.is_err());
    let choice = ThreadChoice {
        fiote: second.clone(),
        reasoning: Some("high".into()),
        ..Default::default()
    };
    let view = host
        .handle(Request::ThreadChoose {
            thread: thread.clone(),
            choice: choice.clone(),
        })
        .await
        .unwrap();
    assert_eq!(view.record, second);
    assert_eq!(view.thread_choices, vec![choice]);
    assert_eq!(view.recipients, selected);
    host.set_recipients(&thread, vec![always(&first)])
        .await
        .unwrap();
    assert_eq!(host.handle(inspect(&second)).await.unwrap().record, first);
    assert!(host.session_target(&thread, Some(second)).await.is_err());
}

#[tokio::test]
async fn routing_examples_start_one_reply_per_addressed_fiote_and_no_loop() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let third = add_fiote(&host, &design, "Fiote-3").await;
    let gabriel = person(&host, "Gabriel").await;
    let status = host
        .handle(Request::Recipients {
            thread: thread.clone(),
            recipients: vec![
                always(&design),
                always(&research),
                always(&gabriel),
                Recipient {
                    id: third.clone(),
                    mode: RecipientMode::Mentioned,
                },
            ],
        })
        .await
        .unwrap();
    assert_eq!(status.recipients.len(), 4);
    let mut session = local(&host);

    let response = session.handle(send(&thread, "Review this")).await;
    assert!(matches!(&response[0], ServerMessage::ActionOk { .. }));
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(by_people(&seen, &[&design, &research, &third]), 1);
    assert_eq!(count(&seen, &design), 1);
    assert_eq!(count(&seen, &research), 1);
    assert_eq!(count(&seen, &third), 0);
    let standing: serde_json::Value =
        serde_json::from_slice(&std::fs::read(host.directory.join("recipients.json")).unwrap())
            .unwrap();
    let sent = standing["sent"].as_array().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0][1], json!([design, research]));

    session
        .handle(send(&thread, &format!("@{third} check navigation")))
        .await;
    settle(&host).await;
    session.handle(send(&thread, "And now?")).await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 3);
    assert_eq!(count(&seen, &research), 3);
    assert_eq!(count(&seen, &third), 1);

    session
        .handle(send(
            &thread,
            &format!("@{design} @{design} ask @{research}"),
        ))
        .await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 4);
    assert_eq!(count(&seen, &research), 4);
    assert_eq!(count(&seen, &third), 1);

    session
        .handle(ClientMessage::Act {
            id: "fiote".into(),
            action: Action::CreateMessage {
                content: Vec::new(),
                thread: thread.clone(),
                body: format!("@{research} please check this"),
                author: Some(design.clone()),
                state: MessageState::Finished,
                parent: None,
                references: vec![],
            },
        })
        .await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &research), 4);
    assert_eq!(count(&seen, &design), 5, "the Fiote's own message");

    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: Vec::new(),
    })
    .await
    .unwrap();
    let before = authors(&host, &thread).await.len();
    let response = session.handle(send(&thread, "Just a note")).await;
    assert!(matches!(&response[0], ServerMessage::ActionOk { .. }));
    settle(&host).await;
    assert_eq!(authors(&host, &thread).await.len(), before + 1);

    session
        .handle(send(&thread, &format!("@{design} and @{third}, please")))
        .await;
    settle(&host).await;
    session
        .handle(send(&thread, &format!("Example: `@{research}`")))
        .await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 6);
    assert_eq!(count(&seen, &third), 2);
    assert_eq!(count(&seen, &research), 4);
}

#[tokio::test]
async fn a_failed_participant_is_asked_again_alone() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let mut config = host.load(&research).unwrap().unwrap();
    config.settings.account = "second-account".into();
    save(&host.path(&research).unwrap(), &config).unwrap();
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design), always(&research)],
    })
    .await
    .unwrap();
    let response = local(&host).handle(send(&thread, "Review this")).await;
    assert!(
        matches!(&response[0], ServerMessage::ActionOk { warnings, .. } if !warnings.is_empty())
    );
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(by_people(&seen, &[&design, &research]), 1);
    assert_eq!(count(&seen, &design), 1);
    assert_eq!(count(&seen, &research), 1);
    let rows = list(&host, ThreadQuery::default()).await;
    let listed = row(&rows, &thread);
    let failed = listed
        .participants
        .iter()
        .find(|participant| participant.id == research)
        .unwrap();
    assert_eq!(failed.activity, Activity::Failed);
    assert_eq!(failed.kind, ParticipantKind::Fiote);
    assert_eq!(
        failed.failure,
        Some(Failure {
            reason: "It isn't signed in.".into(),
            repair: Repair::SignIn,
        })
    );
    let wire = serde_json::to_value(failed).unwrap();
    assert_eq!(wire["failure"]["repair"], "sign-in");
    assert!(
        listed
            .participants
            .iter()
            .filter(|participant| participant.id != research)
            .all(|participant| participant.failure.is_none())
    );
    assert!(
        listed.words.ends_with("couldn't answer"),
        "{}",
        listed.words
    );

    host.credentials
        .put(
            credentials::slot(&config.settings),
            Secret("second-key".into()),
        )
        .await
        .unwrap();
    host.handle(Request::AskAgain {
        thread: thread.clone(),
        fiote: research.clone(),
    })
    .await
    .unwrap();
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(
        by_people(&seen, &[&design, &research]),
        1,
        "the message was not posted again"
    );
    assert_eq!(count(&seen, &design), 1, "only the failed Fiote was asked");
    assert_eq!(count(&seen, &research), 2);
    let rows = list(&host, ThreadQuery::default()).await;
    assert!(
        row(&rows, &thread)
            .participants
            .iter()
            .all(|participant| participant.activity != Activity::Failed)
    );
}

#[tokio::test]
async fn messages_wait_for_a_busy_fiote_and_stop_clears_only_its_own() {
    let (mut host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let gate = Gate::new(&[&design, &research]);
    gate.attach(&mut host).await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design), always(&research)],
    })
    .await
    .unwrap();
    let mut session = local(&host);
    session.handle(send(&thread, "first")).await;
    gate.calls(&design, 1).await;
    gate.calls(&research, 1).await;
    assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), -1.);
    let working = list(&host, ThreadQuery::default()).await;
    assert!(row(&working, &thread).running);
    assert_eq!(row(&working, &thread).quantity, "-1");
    assert!(
        host.handle(Request::ThreadMove {
            thread: thread.clone(),
            quantity: 0,
            order: vec![],
        })
        .await
        .is_err()
    );
    for body in ["second", "third"] {
        let response = session.handle(send(&thread, body)).await;
        assert!(matches!(&response[0], ServerMessage::ActionOk { .. }));
    }
    assert_eq!(rows(&host, &thread).await.len(), 5);
    {
        let waiting = host.waiting.lock().await;
        assert_eq!(waiting.len(), 2);
        assert!(waiting.iter().all(|entry| entry.messages.len() == 2));
    }
    let status = host
        .handle(Request::InspectThread {
            thread: thread.clone(),
        })
        .await
        .unwrap();
    for fiote in [&design, &research] {
        let participant = status
            .participants
            .iter()
            .find(|participant| &participant.id == fiote)
            .unwrap();
        assert_eq!(participant.activity, Activity::Working);
        assert!(participant.waiting);
        assert_eq!(
            status
                .waiting
                .iter()
                .filter(|waiting| &waiting.fiote == fiote)
                .count(),
            2
        );
    }
    let listed = list(&host, ThreadQuery::default()).await;
    assert!(
        row(&listed, &thread)
            .participants
            .iter()
            .filter(|participant| participant.kind == ParticipantKind::Fiote)
            .all(|participant| participant.waiting)
    );
    let wire = serde_json::to_value(&status).unwrap();
    assert!(wire["waiting"][0]["message"].is_string() && wire["waiting"][0]["fiote"].is_string());
    host.handle(Request::StopFiote {
        thread: thread.clone(),
        fiote: design.clone(),
    })
    .await
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while host
            .running
            .lock()
            .await
            .contains_key(&(thread.clone(), design.clone()))
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        host.running
            .lock()
            .await
            .contains_key(&(thread.clone(), research.clone()))
    );
    assert!(
        host.waiting
            .lock()
            .await
            .iter()
            .all(|entry| entry.fiote == research)
    );
    let listed = list(&host, ThreadQuery::default()).await;
    let stopped = row(&listed, &thread)
        .participants
        .iter()
        .find(|participant| participant.id == design)
        .unwrap();
    assert_eq!(stopped.activity, Activity::Stopped);
    assert!(!stopped.waiting);
    assert!(row(&listed, &thread).running);
    assert_eq!(row(&listed, &thread).quantity, "-1");
    let design_digest = host.live_digest(&design).await;
    let thread_digest = host.thread_digest(&thread).await;
    gate.open(&research);
    gate.calls(&research, 2).await;
    assert_eq!(host.live_digest(&design).await, design_digest);
    assert_ne!(host.thread_digest(&thread).await, thread_digest);
    let answered = gate.sent(&research);
    assert!(matches!(
        answered[1].last(),
        Some(Message::User(body)) if body == "second\n\nthird"
    ));
    assert_eq!(
        gate.sent(&design).len(),
        1,
        "nothing followed Stop by itself"
    );
    host.handle(Request::AskAgain {
        thread: thread.clone(),
        fiote: design.clone(),
    })
    .await
    .unwrap();
    gate.calls(&design, 2).await;
    host.handle(Request::AskAgain {
        thread: thread.clone(),
        fiote: design.clone(),
    })
    .await
    .unwrap();
    assert!(
        !host
            .waiting
            .lock()
            .await
            .iter()
            .any(|q| q.thread == thread && q.fiote == design)
    );
    assert!(matches!(
        gate.sent(&design)[1].last(),
        Some(Message::User(body)) if body == "first\n\nsecond\n\nthird"
    ));
    gate.open(&design);
    gate.open(&research);
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 2);
    assert_eq!(count(&seen, &research), 2);
    assert_eq!(seen.len(), 7);
    assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), 1.);
    let ended = list(&host, ThreadQuery::default()).await;
    assert!(!row(&ended, &thread).running);
    assert_eq!(row(&ended, &thread).quantity, "1");
}

#[tokio::test]
async fn a_ninth_run_waits_instead_of_being_refused() {
    let (host, _, _root, design, thread) = fixture(false).await;
    for index in 0..8 {
        let (stop, _) = watch::channel(false);
        host.running.lock().await.insert(
            (format!("busy-{index}"), design.clone()),
            Running {
                shutdown: Default::default(),
                record: design.clone(),
                stop,
            },
        );
    }
    let response = local(&host).handle(send(&thread, "ninth")).await;
    assert!(matches!(&response[0], ServerMessage::ActionOk { .. }));
    assert_eq!(rows(&host, &thread).await.len(), 1);
    assert_eq!(host.waiting.lock().await.len(), 1);
    host.running.lock().await.clear();
    host.dispatch_waiting().await;
    settle(&host).await;
    assert_eq!(count(&authors(&host, &thread).await, &design), 1);
}

#[tokio::test]
async fn the_list_orders_pins_first_searches_titles_and_sources_and_marks_unread() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let groceries = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Groceries".into(),
                body: "Milk".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let notes = host
        .handle(Request::NewThread {
            source: Some(groceries.clone()),
            title: "Weekly list".into(),
            recipients: vec![always(&design)],
            choices: Vec::new(),
        })
        .await
        .unwrap()
        .opened_thread
        .unwrap();
    host.send(&thread, "hello").await.unwrap().unwrap();
    settle(&host).await;

    let rows = list(&host, ThreadQuery::default()).await;
    let first = rows.iter().position(|row| row.thread == thread).unwrap();
    let second = rows.iter().position(|row| row.thread == notes).unwrap();
    assert!(first < second, "newest activity first");
    let listed = row(&rows, &thread);
    assert!(listed.unread);
    assert_eq!(listed.preview, "Hello!");
    assert_eq!(listed.words, "");
    assert!(
        listed
            .participants
            .iter()
            .any(|participant| participant.id == design
                && participant.kind == ParticipantKind::Fiote
                && participant.activity == Activity::Rest)
    );
    assert_eq!(row(&rows, &notes).source_title, "Groceries");

    host.handle(Request::ThreadMark {
        thread: notes.clone(),
        pinned: Some(true),
        read: false,
    })
    .await
    .unwrap();
    let rows = list(&host, ThreadQuery::default()).await;
    assert_eq!(rows[0].thread, notes);
    assert!(rows[0].pinned);

    for search in ["weekly", "grocer"] {
        let found = list(
            &host,
            ThreadQuery {
                search: search.into(),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(found.len(), 1, "{search}");
        assert_eq!(found[0].thread, notes);
    }
    let by_record = list(
        &host,
        ThreadQuery {
            record: Some(groceries.clone()),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(by_record.len(), 1);
    let page = host
        .handle(Request::ThreadList {
            query: ThreadQuery {
                limit: 1,
                ..Default::default()
            },
        })
        .await
        .unwrap()
        .thread_list
        .unwrap();
    assert_eq!(page.rows.len(), 1);
    assert!(page.total >= 2);

    host.handle(Request::ThreadMark {
        thread: thread.clone(),
        pinned: None,
        read: true,
    })
    .await
    .unwrap();
    let rows = list(&host, ThreadQuery::default()).await;
    assert!(!row(&rows, &thread).unread);
    host.send(&thread, "again").await.unwrap().unwrap();
    settle(&host).await;
    let rows = list(&host, ThreadQuery::default()).await;
    assert!(row(&rows, &thread).unread, "a new reply is unread again");
}

#[tokio::test]
async fn a_new_empty_thread_waits_for_its_source_before_appearing_in_history() {
    let (host, _script, _root, design, _thread) = fixture(false).await;
    let pool = &host.engine.store.pool;
    let pending = store::records::create(
        pool,
        store::records::NewRecord {
            slug: None,
            kind: RecordKind::Thread,
            head: "Tool transcript",
            body: "",
            quantity: store::exact::zero(),
        },
    )
    .await
    .unwrap();
    let before = list(&host, ThreadQuery::default()).await;
    assert!(!before.iter().any(|r| r.thread == pending.uid));
    let predicate = store::vocabulary::feature_write(pool, "thread")
        .await
        .unwrap();
    store::assertions::assert(
        pool,
        store::assertions::NewAssertion {
            subject_uid: &pending.uid,
            predicate_uid: &predicate,
            object_uid: Some(&design),
            role: store::assertions::AssertionRole::Ordinary,
            quantity: None,
            unit_uid: None,
            asserted_by: None,
        },
    )
    .await
    .unwrap();
    let after = list(&host, ThreadQuery::default()).await;
    let visible = row(&after, &pending.uid);
    assert_eq!(visible.source.as_deref(), Some(design.as_str()));
    assert_eq!(visible.quantity, "0");
}

#[tokio::test]
async fn checked_threads_reopen_accept_messages_and_are_selected_by_quantity() {
    let (host, script, _root, design, thread) = fixture(false).await;
    let protein = host
        .engine
        .act(
            Action::SaveProtein {
                slug: "threads.checked".into(),
                head: "Checked threads".into(),
                ast: json!({
                    "source":"record", "fields":["uid","quantity"],
                    "where":[{"all":[{"kind_eq":"thread"},{"quantity_eq":"0"}]}]
                }),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let checked = ThreadQuery {
        protein: Some(protein),
        ..Default::default()
    };
    assert!(list(&host, checked.clone()).await.is_empty());
    let move_to = |thread: &str, quantity, order| Request::ThreadMove {
        thread: thread.to_owned(),
        quantity,
        order,
    };
    assert!(host.handle(move_to(&design, 0, vec![])).await.is_err());
    assert!(host.handle(move_to(&thread, 2, vec![])).await.is_err());
    host.handle(move_to(&thread, 0, vec![])).await.unwrap();
    assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), 0.);
    let mut reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    reopened.provider = Some(script);
    drop(host);
    let host = Arc::new(reopened);
    let visible = list(&host, checked.clone()).await;
    assert_eq!(row(&visible, &thread).quantity, "0");
    let source = row(&visible, &thread).source.clone().unwrap();
    for include in [true, false] {
        let dashboard = serde_json::from_value(json!({
            "source":"record","where":[{"uid_eq":source}],
            "fields":["uid","threads"],"include":{"threads":{"fiote_sessions":include}}
        }))
        .unwrap();
        let projected = protein::execute(&host.engine.store, &dashboard)
            .await
            .unwrap();
        assert_eq!(
            projected[0]["threads"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["uid"] == thread && row["quantity"] == 0.),
            include
        );
    }
    assert_eq!(
        list(
            &host,
            ThreadQuery {
                workspace: Some(vec![source]),
                ..checked.clone()
            }
        )
        .await
        .len(),
        1
    );
    assert!(
        list(
            &host,
            ThreadQuery {
                workspace: Some(vec![thread.clone()]),
                ..checked.clone()
            }
        )
        .await
        .is_empty()
    );
    host.handle(Request::InspectThread {
        thread: thread.clone(),
    })
    .await
    .unwrap();
    host.send(&thread, "hello").await.unwrap().unwrap();
    settle(&host).await;
    assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), 1.);
    assert!(list(&host, checked).await.is_empty());
    let listed = list(&host, ThreadQuery::default()).await;
    assert_eq!(row(&listed, &thread).preview, "Hello!");
}

#[tokio::test]
async fn manual_thread_order_survives_a_restart_and_preserves_pins() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let other = host
        .handle(Request::NewThread {
            source: Some(design.clone()),
            title: "Second".into(),
            recipients: vec![always(&design)],
            choices: vec![],
        })
        .await
        .unwrap()
        .opened_thread
        .unwrap();
    let before = list(&host, Default::default()).await;
    let mut order: Vec<_> = before.iter().map(|r| r.thread.clone()).collect();
    assert!(order.contains(&thread) && order.contains(&other));
    order.reverse();
    let unranked = host.fiote_thread(&design, "Third").await.unwrap();
    host.engine
        .act(
            Action::SetQuantity {
                target: thread.clone(),
                value: 4.2,
            },
            None,
        )
        .await
        .unwrap();
    host.handle(Request::ThreadMove {
        thread: thread.clone(),
        quantity: 1,
        order: order.clone(),
    })
    .await
    .unwrap();
    let reopened = Host::open(host.engine.clone(), host.directory.clone())
        .await
        .unwrap();
    let after = list(&reopened, Default::default()).await;
    assert_eq!(host.record(&thread).await.unwrap().quantity_f64(), 4.2);
    assert_eq!(row(&after, &thread).quantity, "4.2");
    order.push(unranked.clone());
    assert_eq!(
        after.iter().map(|r| r.thread.clone()).collect::<Vec<_>>(),
        order
    );
    let pin = unranked;
    host.handle(Request::ThreadMark {
        thread: pin.clone(),
        pinned: Some(true),
        read: false,
    })
    .await
    .unwrap();
    assert_eq!(list(&host, Default::default()).await[0].thread, pin);
    for quantity in [-1, 0, 1] {
        host.handle(Request::ThreadMove {
            thread: thread.clone(),
            quantity,
            order: vec![],
        })
        .await
        .unwrap();
        let moved = list(&host, Default::default()).await;
        assert_eq!(row(&moved, &thread).quantity, quantity.to_string());
        assert!(!row(&moved, &thread).running);
        assert_eq!(
            host.record(&thread).await.unwrap().quantity_f64(),
            f64::from(quantity)
        );
    }
}

#[tokio::test]
async fn the_list_keeps_the_threads_a_protein_or_the_workspace_selects() {
    let (host, _, _root, design, _) = fixture(false).await;
    let mut sources = Vec::new();
    let mut threads = Vec::new();
    for head in ["Groceries", "Garden"] {
        let source = host
            .engine
            .act(
                Action::CreateRecord {
                    slug: None,
                    kind: RecordKind::Plain,
                    head: head.into(),
                    body: String::new(),
                    quantity: 0.0,
                },
                None,
            )
            .await
            .unwrap()
            .created
            .unwrap();
        let thread = host
            .handle(Request::NewThread {
                source: Some(source.clone()),
                title: format!("{head} plans"),
                recipients: vec![always(&design)],
                choices: Vec::new(),
            })
            .await
            .unwrap()
            .opened_thread
            .unwrap();
        sources.push(source);
        threads.push(thread);
    }
    let groceries = sources[0].clone();
    let protein = host
        .engine
        .act(
            Action::SaveProtein {
                slug: "threads.groceries".into(),
                head: "Groceries only".into(),
                ast: json!({"source":"record","where":[{"all":[{"uid_eq":groceries}]}]}),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let ask = |query: ThreadQuery| {
        let host = host.clone();
        async move {
            host.handle(Request::ThreadList { query })
                .await
                .map(|status| status.thread_list.unwrap())
        }
    };
    let all = ask(ThreadQuery::default()).await.unwrap();
    assert!(
        all.proteins
            .iter()
            .any(|choice| choice.id == protein && choice.title == "Groceries only"),
        "{:?}",
        all.proteins
    );
    let kept = |list: &ThreadList| -> Vec<String> {
        list.rows
            .iter()
            .map(|row| row.thread.clone())
            .filter(|thread| threads.contains(thread))
            .collect()
    };
    assert_eq!(kept(&all).len(), 2);
    let by_protein = ask(ThreadQuery {
        protein: Some(protein.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(kept(&by_protein), [threads[0].clone()]);
    assert_eq!(by_protein.total, 1);
    let here = ask(ThreadQuery {
        workspace: Some(vec![sources[1].clone()]),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(kept(&here), [threads[1].clone()]);
    let both = ask(ThreadQuery {
        protein: Some(protein),
        workspace: Some(vec![sources[1].clone()]),
        ..Default::default()
    })
    .await
    .unwrap();
    assert!(both.rows.is_empty());
    let unknown = ask(ThreadQuery {
        protein: Some(sources[0].clone()),
        ..Default::default()
    })
    .await;
    assert_eq!(unknown.unwrap_err(), "Choose a Protein to filter by.");
}

#[tokio::test]
async fn new_threads_keep_recipients_and_leave_their_source_unchanged() {
    let (host, _, _root, design, _) = fixture(false).await;
    let groceries = host
        .engine
        .act(
            Action::CreateRecord {
                slug: None,
                kind: RecordKind::Plain,
                head: "Groceries".into(),
                body: "Milk".into(),
                quantity: 0.0,
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let before = host.record(&groceries).await.unwrap();
    let thread = host
        .handle(Request::NewThread {
            source: Some(groceries.clone()),
            title: "   ".into(),
            recipients: vec![always(&design), always(&design)],
            choices: Vec::new(),
        })
        .await
        .unwrap()
        .opened_thread
        .unwrap();
    assert_eq!(host.record(&thread).await.unwrap().head, "Thread");
    let after = host.record(&groceries).await.unwrap();
    assert_eq!((after.head, after.body), (before.head, before.body));
    assert!(
        store::records::get_extension(&host.engine.store.pool, &groceries, "lince.fiote")
            .await
            .unwrap()
            .is_none()
    );
    let status = host
        .handle(Request::InspectThread {
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.recipients, vec![always(&design)]);
    let mut config = host.load(&design).unwrap().unwrap();
    let started = ThreadChoice {
        fiote: design.clone(),
        account: credentials::slot(&config.settings),
        model: config.settings.model.clone(),
        reasoning: config.settings.reasoning.clone(),
        fast: config.settings.fast,
        chat_only: false,
    };
    assert!(!started.model.is_empty());
    assert_eq!(status.thread_choices, vec![started.clone()]);
    config.settings.model = "another-model".into();
    save(&host.path(&design).unwrap(), &config).unwrap();
    let status = host
        .handle(Request::InspectThread {
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.thread_choices, vec![started.clone()]);
    config.settings.model = started.model.clone();
    save(&host.path(&design).unwrap(), &config).unwrap();
    host.send(&thread, "hello").await.unwrap().unwrap();
    settle(&host).await;
    assert_eq!(count(&authors(&host, &thread).await, &design), 1);

    let own = host
        .handle(Request::NewThread {
            source: None,
            title: "Plans".into(),
            recipients: vec![always(&design)],
            choices: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(own.opened_source.as_ref(), Some(&design));
    let own = own.opened_thread.unwrap();
    assert_eq!(host.thread_fiote(&own).await.unwrap(), design);
    let picked = host.intake_selection().await.unwrap().unwrap().record;
    let opened = host
        .handle(Request::NewThread {
            source: None,
            title: "From the canvas".into(),
            recipients: vec![always("automatic")],
            choices: Vec::new(),
        })
        .await
        .unwrap();
    assert_eq!(opened.opened_source.as_ref(), Some(&picked));
    let thread = opened.opened_thread.unwrap();
    let sidebar = list(&host, ThreadQuery::default()).await;
    assert_eq!(row(&sidebar, &thread).source.as_ref(), Some(&picked));
    assert_eq!(host.thread_fiote_of(&thread).await.unwrap(), None);
    let status = host
        .handle(Request::InspectThread { thread })
        .await
        .unwrap();
    assert_eq!(status.recipients, vec![always("automatic")]);
    assert!(
        host.handle(Request::NewThread {
            source: None,
            title: "Nobody".into(),
            recipients: Vec::new(),
            choices: Vec::new(),
        })
        .await
        .is_err()
    );
}

#[tokio::test]
async fn writing_travels_as_presence_without_text_and_ends_at_once() {
    let (host, _, _root, _, thread) = fixture(false).await;
    host.handle(Request::Writing {
        thread: thread.clone(),
        writing: true,
    })
    .await
    .unwrap();
    let cursors = host.engine.presence.cursors(&thread);
    assert!(
        cursors
            .iter()
            .any(|cursor| cursor.property == engine::presence::WRITING
                && cursor.anchor.is_empty()
                && cursor.focus.is_empty())
    );
    let rows = list(&host, ThreadQuery::default()).await;
    assert_eq!(row(&rows, &thread).words, "");
    host.handle(Request::Writing {
        thread: thread.clone(),
        writing: false,
    })
    .await
    .unwrap();
    assert!(host.engine.presence.cursors(&thread).is_empty());

    let gabriel = person(&host, "Gabriel").await;
    host.engine.presence.cursor(
        &thread,
        engine::presence::Cursor {
            session: "gabriel-composer".into(),
            person: Some(gabriel.clone()),
            organ: None,
            property: engine::presence::WRITING.into(),
            anchor: String::new(),
            focus: String::new(),
        },
    );
    let rows = list(&host, ThreadQuery::default()).await;
    let listed = row(&rows, &thread);
    assert_eq!(listed.words, "Gabriel is writing…");
    assert_eq!(listed.participants[0].id, gabriel);
    assert_eq!(listed.participants[0].activity, Activity::Writing);
    host.engine
        .presence
        .stop_writing(&thread, "gabriel-composer");
    let rows = list(&host, ThreadQuery::default()).await;
    assert!(
        row(&rows, &thread)
            .participants
            .iter()
            .all(|participant| participant.id != gabriel || participant.activity == Activity::Rest)
    );
}

#[tokio::test]
async fn without_recipients_only_a_mention_starts_a_reply() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let bare = host
        .engine
        .act(
            Action::CreateThread {
                target: design.clone(),
                head: "Bare".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    let status = host
        .handle(Request::InspectThread {
            thread: bare.clone(),
        })
        .await
        .unwrap();
    assert!(status.recipients.is_empty());
    let rows = list(&host, ThreadQuery::default()).await;
    assert!(
        row(&rows, &bare)
            .participants
            .iter()
            .all(|participant| participant.id != design)
    );
    assert!(host.send(&bare, "A note").await.unwrap().is_none());
    host.send(&bare, &format!("@{design} look"))
        .await
        .unwrap()
        .unwrap();
    settle(&host).await;
    assert_eq!(count(&authors(&host, &bare).await, &design), 1);

    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: Vec::new(),
    })
    .await
    .unwrap();
    let status = host
        .handle(Request::InspectThread {
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert!(status.recipients.is_empty());
    assert!(host.send(&thread, "plain").await.unwrap().is_none());
    settle(&host).await;
    assert_eq!(count(&authors(&host, &thread).await, &design), 0);
}

#[tokio::test]
async fn a_fiote_mentioned_in_another_fiotes_reply_answers_that_reply_once() {
    let (mut host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let gate = Gate::talking(
        vec![
            (
                design.clone(),
                format!("@{research} please check the numbers"),
            ),
            (research.clone(), "Checked.".into()),
        ],
        &[],
    );
    gate.attach(&mut host).await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design)],
    })
    .await
    .unwrap();
    local(&host).handle(send(&thread, "Plan this")).await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 1);
    assert_eq!(count(&seen, &research), 1);
    assert!(matches!(
        gate.sent(&research)[0].last(),
        Some(Message::User(body)) if body.starts_with("Fiote wrote:\n@")
    ));
    let messages = rows(&host, &thread).await;
    let reply_to = store::concepts::resolve(&host.engine.store.pool, "reply-to")
        .await
        .unwrap()
        .unwrap();
    let answers = store::assertions::subjects_pointing_to(
        &host.engine.store.pool,
        &reply_to,
        &messages[1].uid,
    )
    .await
    .unwrap();
    assert!(answers.iter().any(|answer| answer.uid == messages[0].uid));
}

#[tokio::test]
async fn two_fiotes_answer_each_other_at_most_twice_in_a_row() {
    let (mut host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let gate = Gate::talking(
        vec![
            (design.clone(), format!("@{research} your turn")),
            (research.clone(), format!("@{design} your turn")),
        ],
        &[],
    );
    gate.attach(&mut host).await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design)],
    })
    .await
    .unwrap();
    local(&host).handle(send(&thread, "Start")).await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 2);
    assert_eq!(count(&seen, &research), 1);
}

#[tokio::test]
async fn fiotes_talk_at_most_four_replies_after_each_message_of_a_person() {
    let (mut host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let writer = add_fiote(&host, &design, "Writer").await;
    let gate = Gate::talking(
        vec![
            (design.clone(), format!("@{research} over to you")),
            (research.clone(), format!("@{writer} over to you")),
            (writer.clone(), format!("@{design} over to you")),
        ],
        &[],
    );
    gate.attach(&mut host).await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design)],
    })
    .await
    .unwrap();
    let mut session = local(&host);
    session.handle(send(&thread, "Start")).await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 2);
    assert_eq!(count(&seen, &research), 2);
    assert_eq!(count(&seen, &writer), 1);
    session.handle(send(&thread, "Again")).await;
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 4);
    assert_eq!(count(&seen, &research), 4);
    assert_eq!(count(&seen, &writer), 2);
}

#[tokio::test]
async fn stop_ends_fiotes_answering_each_other() {
    let (mut host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    let gate = Gate::talking(
        vec![
            (design.clone(), format!("@{research} check this")),
            (research.clone(), format!("@{design} done")),
        ],
        &[&research],
    );
    gate.attach(&mut host).await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design)],
    })
    .await
    .unwrap();
    local(&host).handle(send(&thread, "Start")).await;
    gate.calls(&research, 1).await;
    let listed = list(&host, ThreadQuery::default()).await;
    assert_eq!(row(&listed, &thread).talk, Some((1, 4)));
    host.handle(Request::Stop {
        thread: thread.clone(),
    })
    .await
    .unwrap();
    settle(&host).await;
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &design), 1);
    assert_eq!(count(&seen, &research), 1);
    assert_eq!(host.talk_budget(&thread).await, None);
    let last = rows(&host, &thread).await[0].uid.clone();
    host.talk_after(&thread, &design, &last, &format!("@{research} again"))
        .await;
    settle(&host).await;
    assert_eq!(count(&authors(&host, &thread).await, &research), 1);
    assert_eq!(gate.sent(&research).len(), 1);
}

#[tokio::test]
async fn automatic_asks_the_fiote_the_hierarchy_picks_when_nobody_else_answers() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let picked = host.intake_selection().await.unwrap().unwrap().record;
    let mut config = host.load(&design).unwrap().unwrap();
    config.author = picked.clone();
    save(&host.path(&picked).unwrap(), &config).unwrap();
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always("automatic")],
    })
    .await
    .unwrap();
    let mut session = local(&host);
    session.handle(send(&thread, "Who answers this?")).await;
    settle(&host).await;
    assert_eq!(count(&authors(&host, &thread).await, &picked), 1);
    config.settings.enabled = false;
    save(&host.path(&picked).unwrap(), &config).unwrap();
    let response = session.handle(send(&thread, "And now?")).await;
    assert!(
        matches!(&response[0], ServerMessage::ActionOk { warnings, .. } if !warnings.is_empty())
    );
    settle(&host).await;
    let messages = rows(&host, &thread).await;
    assert!(messages[0].body.contains("is off"), "{}", messages[0].body);
    assert_eq!(messages[1].body, "And now?");
    if picked != design {
        config.settings.enabled = true;
        save(&host.path(&picked).unwrap(), &config).unwrap();
        host.handle(Request::Recipients {
            thread: thread.clone(),
            recipients: vec![always("automatic"), always(&design)],
        })
        .await
        .unwrap();
        session.handle(send(&thread, "Only Design")).await;
        settle(&host).await;
        let seen = authors(&host, &thread).await;
        assert_eq!(count(&seen, &picked), 2);
        assert_eq!(count(&seen, &design), 1);
    }
}

#[tokio::test]
async fn each_fiote_keeps_its_own_session_entry() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&research), always(&design)],
    })
    .await
    .unwrap();
    let mut session = local(&host);
    session.handle(send(&thread, "Review this")).await;
    settle(&host).await;
    let saved =
        store::records::get_extension(&host.engine.store.pool, &thread, "lince.fiote-session")
            .await
            .unwrap()
            .unwrap();
    for fiote in [&design, &research] {
        assert!(
            saved["fiotes"][fiote.as_str()]["sources"].is_array(),
            "{saved}"
        );
        assert!(host.thread_participant(&thread, fiote).await.unwrap());
    }
    assert_eq!(host.thread_fiote(&thread).await.unwrap(), research);
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: Vec::new(),
    })
    .await
    .unwrap();
    session
        .handle(send(&thread, &format!("@{design} one more")))
        .await;
    settle(&host).await;
    assert_eq!(host.thread_fiote_of(&thread).await.unwrap(), None);
    let status = host
        .handle(Request::InspectThread {
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.record, "");
    assert!(status.recipients.is_empty());
    assert!(status.session.is_none());
    assert!(status.fiotes.iter().any(|fiote| fiote.record == design));
    assert!(host.thread_participant(&thread, &design).await.unwrap());
    let automatic = host
        .handle(Request::Recipients {
            thread: thread.clone(),
            recipients: vec![always("automatic")],
        })
        .await
        .unwrap();
    assert!(automatic.record.is_empty());
    let latest = automatic.session.unwrap().context.unwrap();
    assert_eq!(latest["fiote"], design);
    assert!(latest["messages"].to_string().contains("one more"));
    assert_eq!(host.thread_fiote_of(&thread).await.unwrap(), None);
}

#[tokio::test]
async fn a_side_thread_is_listed_under_the_thread_it_came_from() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let child = host
        .engine
        .act(
            Action::CreateThread {
                target: design.clone(),
                head: "Delegated from Fiote".into(),
            },
            None,
        )
        .await
        .unwrap()
        .created
        .unwrap();
    host.engine
        .act(
            Action::SetExtension {
                target: child.clone(),
                namespace: "lince.fiote-handoff".into(),
                fds: json!({
                    "chain": [design, design],
                    "request_id": "side-thread",
                    "source": {"fiote": design, "author": design, "thread": thread, "message": thread}
                }),
            },
            None,
        )
        .await
        .unwrap();
    let rows = list(&host, ThreadQuery::default()).await;
    assert_eq!(
        row(&rows, &child).parent_thread.as_deref(),
        Some(thread.as_str())
    );
    assert_eq!(row(&rows, &thread).parent_thread, None);
}

async fn open_tools(host: &Host, record: &str, thread: &str) -> Vec<fiote::config::ToolConnection> {
    host.handle(Request::OpenTools {
        record: record.into(),
        thread: thread.into(),
    })
    .await
    .unwrap()
    .tool_connections
}

#[tokio::test]
async fn two_fiotes_in_one_thread_keep_their_own_tool_connections() {
    let (host, _, _root, design, thread) = fixture(false).await;
    let research = add_fiote(&host, &design, "Research").await;
    host.handle(Request::Recipients {
        thread: thread.clone(),
        recipients: vec![always(&design), always(&research)],
    })
    .await
    .unwrap();
    local(&host).handle(send(&thread, "Hello both")).await;
    settle(&host).await;
    assert_eq!(host.session_owner(&design, &thread).await.unwrap(), design);
    assert_eq!(
        host.session_owner(&research, &thread).await.unwrap(),
        research
    );
    let designs = open_tools(&host, &design, &thread).await;
    let researchs = open_tools(&host, &research, &thread).await;
    assert_eq!((designs.len(), researchs.len()), (1, 1));
    assert_ne!(designs[0].token.0, researchs[0].token.0);
    assert_ne!(designs[0].url, researchs[0].url);
    assert_eq!(
        open_tools(&host, &design, &thread).await[0].url,
        designs[0].url
    );
    let status = host
        .handle(Request::CloseTools {
            record: design.clone(),
            thread: thread.clone(),
        })
        .await
        .unwrap();
    assert!(status.tool_connections.is_empty());
    let kept = host
        .handle(Request::Inspect {
            record: research.clone(),
        })
        .await
        .unwrap()
        .tool_connections;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].token.0, researchs[0].token.0);
}

#[tokio::test]
async fn fiote_recipients_with_duplicate_names_keep_their_own_replies() {
    let (host, _, _root, base, thread) = fixture(false).await;
    let first = add_fiote(&host, &base, "Review").await;
    let second = add_fiote(&host, &base, "Review").await;
    assert_ne!(first, second);
    let mut session = local(&host);
    for (recipient, body) in [(&first, "Check the form"), (&second, "Check the copy")] {
        host.handle(Request::Recipients {
            thread: thread.clone(),
            recipients: vec![always(recipient)],
        })
        .await
        .unwrap();
        let reply = session.handle(send(&thread, body)).await;
        assert!(matches!(&reply[0], ServerMessage::ActionOk { .. }));
        settle(&host).await;
        let seen = authors(&host, &thread).await;
        assert_eq!(seen.last(), Some(recipient));
    }
    let seen = authors(&host, &thread).await;
    assert_eq!(count(&seen, &first), 1);
    assert_eq!(count(&seen, &second), 1);
    assert_eq!(by_people(&seen, &[&first, &second, &base]), 2);
}
