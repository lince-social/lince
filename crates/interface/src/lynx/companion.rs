use super::*;
use lince_boards::communication::{CallRequest, Intent, OPEN_CALL};
use lince_content::runs::RunState;
use lince_fiote_castle::session::{
    Companion, Status, ThreadPage, WATCH, Watch, voice::companion as voice,
};

pub(crate) fn install(w: &mut World) {
    voice::install(w);
    w.set_ext(Rc::new(voice::Partner(Rc::new(|w, at| {
        let pid = find(w, at)?.pid;
        Some(crate::fiote::partner(w, at, pid)?.1)
    }))));
    w.set_ext(Rc::new(lince_workspace::toolbar::VoiceIndicator(Rc::new(
        voice::toolbar,
    ))));
}

pub(crate) fn switched(w: &mut World) {
    voice::switched(w)
}

pub(crate) fn binding(who: &Companion) -> crate::saving::Settings {
    [
        ("lynx.fiote", &who.fiote),
        ("lynx.thread", &who.thread),
        ("lynx.source", &who.source),
        ("lynx.name", &who.name),
    ]
    .into_iter()
    .map(|(key, s)| (key.into(), Value::Text(s.as_str().into())))
    .collect()
}

fn restored(settings: &[(Text, Value)]) -> Option<Companion> {
    let read = |field: &str| {
        settings
            .iter()
            .find_map(|(key, v)| match v {
                Value::Text(s) if key.as_ref() == field => Some(s.to_string()),
                _ => None,
            })
            .unwrap_or_default()
    };
    let fiote = read("lynx.fiote");
    let thread = read("lynx.thread");
    if !nucleus::valid_uid(&fiote, "r") || !nucleus::valid_uid(&thread, "r") {
        return None;
    }
    Some(Companion {
        fiote,
        thread,
        name: read("lynx.name"),
        source: read("lynx.source"),
    })
}

pub(super) struct Link {
    who: RefCell<Option<Companion>>,
    changed: Signal<()>,
}

impl Link {
    pub(super) fn new(w: &mut World, item: ItemId, settings: &[(Text, Value)]) -> Self {
        let scope = w.kept_scope(item);
        let changed = w.within(scope, |w| {
            w.on_cleanup(move |w| voice::stop(w, item));
            w.signal(())
        });
        Self {
            who: RefCell::new(restored(settings)),
            changed,
        }
    }
    pub(super) fn saved(&self) -> crate::saving::Settings {
        self.who.borrow().as_ref().map(binding).unwrap_or_default()
    }
    pub(super) fn inspect(&self) -> Json {
        self.who
            .borrow()
            .as_ref()
            .map(|x| json!({"record":x.fiote,"thread":x.thread,"name":x.name}))
            .unwrap_or(Json::Null)
    }
    fn set(&self, w: &mut World, item: ItemId, who: Option<Companion>) {
        voice::stop(w, item);
        self.who.replace(who);
        w.notify(self.changed.id);
    }
}

pub(crate) fn connect(w: &mut World, from: ItemId, link: &str, who: &Companion) -> bool {
    for item in ids(w) {
        if let Some(handle) = find(w, item)
            && handle.pid.to_string() == link
            && w.cell_source(from) == w.cell_source(item)
        {
            handle.link.set(w, item, Some(who.clone()));
            w.notices
                .push(format!("{} is connected to the Lynx", who.name).into());
            return true;
        }
    }
    false
}

pub(super) fn open(w: &mut World, item: ItemId, h: &Handle, setup: bool) {
    crate::fiote::beside(w, item, h.pid, h.link.who.borrow().as_ref(), setup);
}

fn activity(w: &mut World, item: ItemId, body: NodeIdx, who: &Companion) {
    let query = Watch {
        record: who.fiote.clone(),
        participant: who.fiote.clone(),
        thread: who.thread.clone(),
        full: false,
    };
    let Ok(spec) = serde_json::to_string(&query) else {
        return;
    };
    let id = w.run(Some(item), None, &format!("{WATCH}{spec}"));
    w.on_cleanup(move |w| w.forget_run(id));
    let uid = who.fiote.clone();
    look::status(w, body, "Lynx activity", move |w| match w.run_state(id) {
        Some(RunState::Running(progress)) => {
            let Some(snapshot) = progress
                .partial
                .as_ref()
                .and_then(|r| r.get::<Arc<Status>>())
            else {
                return "Connecting…".into();
            };
            let person = snapshot.visible["participants"]
                .as_array()
                .and_then(|a| a.iter().find(|p| p["id"] == uid && p["kind"] == "fiote"));
            if let Some(p) = person {
                if p["replying"] == true {
                    return "Replying…".into();
                }
                if let Some(s) = p["activity"].as_str().filter(|s| !s.is_empty()) {
                    return s.into();
                }
            }
            "Connected".into()
        }
        Some(RunState::Failed(why)) => why,
        _ => "Reopen Xeno to choose a conversation".into(),
    });
}

fn read_replies(w: &mut World, row: NodeIdx, item: ItemId, thread: u64, fiote: String) {
    use lince_fiote_castle::session::voice::{Command, INPUT, Operation};
    let enabled = w.signal(false);
    let b = look::bound_button(
        w,
        row,
        "Read new replies aloud",
        move |w| {
            if w.get(enabled) {
                "Stop reading".into()
            } else {
                "Read replies".into()
            }
        },
        move |w| {
            let next = !w.get(enabled);
            w.set(enabled, next);
        },
    );
    w.part_key(b, "geist-authority");
    look::tip(
        w,
        b,
        "Read new messages from this Fiote aloud while the Lynx is open. The microphone stays off.",
        false,
    );
    w.effect(move |w| {
        if !w.get(enabled) || voice::listening(w) {
            return;
        }
        let output = Rc::new(Cell::new(None));
        let old = output.clone();
        w.on_cleanup(move |w| {
            if let Some(id) = old.take() {
                w.forget_run(id)
            }
        });
        lince_boards::threads::follow_replies(w, thread, fiote.clone(), move |w, text| {
            if let Some(prior) = output.take() {
                w.forget_run(prior);
            }
            let devices = voice::devices(w, item);
            if devices.muted {
                return;
            }
            let cmd = Command {
                owner: item.to_string(),
                view: format!("reader-{thread}"),
                microphone: None,
                speaker: devices.speaker,
                op: Operation::Read {
                    text: text.to_string(),
                    voice: String::new(),
                    volume: 100,
                },
            };
            let Ok(body) = serde_json::to_string(&cmd) else {
                return;
            };
            let id = w.run(Some(item), None, &format!("{INPUT}{body}"));
            output.set(Some(id));
            let run = output.clone();
            w.on_run_end(id, move |w, result| {
                if run.get() == Some(id) {
                    run.set(None);
                    if let RunState::Failed(reason) = result {
                        w.notices.push(reason.clone());
                    }
                }
                w.forget_run(id);
            });
        });
    });
}

pub(super) fn header(w: &mut World, parent: NodeIdx, item: ItemId, h: &Rc<Handle>) {
    if w.is_inert(item) {
        return;
    }
    let parent = look::column(w, parent, 4.);
    let handle = h.clone();
    w.effect(move |w| {
        w.get(handle.link.changed);
        w.untrack(|w| {
            let selected = handle.link.who.borrow().clone();
            let row = look::wrap_row(w, parent);
            if let Some(who) = &selected {
                look::name_tag(w, row, &who.name);
            }
            let label = if selected.is_some() {
                "Conversation"
            } else {
                "Connect Fiote"
            };
            let h = handle.clone();
            look::button(w, row, label, move |w| open(w, item, &h, false));
            let h = handle.clone();
            look::button(w, row, "Voice settings", move |w| open(w, item, &h, true));
            if let Some(shared) = w.ext::<lince_sync::workspace::OpenSharedWorkspaces>() {
                look::button(w, row, "Share workspace", move |w| (shared.0)(w, ""));
            }
            let Some(who) = selected else { return };
            let h = handle.clone();
            look::button(w, row, "Disconnect", move |w| h.link.set(w, item, None));
            if let Some(page) = w.ext::<ThreadPage>()
                && let Some(thread) = (page.record)(w, item, &who.thread)
            {
                read_replies(w, row, item, thread, who.fiote.clone());
                call_button(w, row, item, thread, who.fiote.clone());
            }
            activity(w, item, parent, &who);
            voice::controls(w, parent, item, who);
        });
    });
}

fn call_button(w: &mut World, row: NodeIdx, item: ItemId, thread: u64, requested: String) {
    let (scope, name) = (w.current_scope(), w.rt.event_name(OPEN_CALL));
    let b = look::button(w, row, "Audio call", move |w| {
        voice::stop(w, item);
        lince_media_components::calls::fiotes::suggest(w, thread, &requested);
        w.emit(
            scope,
            name,
            Rc::new(CallRequest {
                thread,
                intent: Intent::Audio,
            }),
        );
    });
    w.part_key(b, "geist-authority");
    look::tip(
        w,
        b,
        "Choose your person, start the thread call, then invite this Fiote under Fiotes.",
        false,
    );
}

#[test]
fn only_record_and_thread_pairs_can_bind_and_microphone_state_is_never_saved() {
    let who = Companion {
        fiote: nucleus::new_uid("r"),
        thread: nucleus::new_uid("r"),
        source: String::new(),
        name: "Frost".into(),
    };
    let mut settings = binding(&who);
    assert_eq!(settings.len(), 4);
    let restored_who = restored(&settings).unwrap();
    assert_eq!(
        (&restored_who.fiote, &restored_who.thread),
        (&who.fiote, &who.thread)
    );
    settings.retain(|(k, _)| &**k != "lynx.thread");
    assert!(restored(&settings).is_none());
}

#[test]
fn reading_skips_history_partial_text_and_other_speakers() {
    use lince_content::{
        bus::{Body, Envelope, Row, Snapshot, Value as Field},
        harness::headless_content,
        text::{FontDb, face_from_bytes},
    };
    let mut fonts = FontDb::default();
    let lato = include_bytes!("../../../../institute/assets/fonts/Lato/Lato-Regular.ttf");
    fonts.push(face_from_bytes(Arc::new(lato.to_vec()), 0).unwrap());
    let (mut content, _block) = headless_content(Arc::new(fonts)).unwrap();
    let w = &mut content.w;
    for (id, name) in crate::fields::FIELDS {
        w.schema.insert(name, id);
    }
    let heard = Rc::new(RefCell::new(Vec::new()));
    let replies = heard.clone();
    let parent = w.current_scope();
    let scope = w.new_scope_in(parent);
    w.within(scope, |w| {
        lince_boards::threads::follow_replies(w, 7, "lynx".into(), move |_, text| {
            replies.borrow_mut().push(text.to_string());
        });
    });
    w.flush();
    let sub = *w.store.subs.keys().next().unwrap();
    let send = |w: &mut World, rev, messages: &[(u64, &str, &str, &str)]| {
        let rows: Vec<Row> = messages
            .iter()
            .map(|&(id, name, state, text)| {
                let mut row = Row {
                    key: id,
                    record: id,
                    rev,
                    values: Default::default(),
                };
                for (key, value) in [("author", name), ("body", text), ("message_state", state)] {
                    row.values
                        .push((crate::fields::id(key).unwrap(), Field::Text(value.into())));
                }
                row.values.push((
                    crate::fields::id("created_at").unwrap(),
                    Field::Text(id.to_string().into()),
                ));
                row
            })
            .collect();
        let total = rows.len() as u32;
        w.apply_envelope(&Envelope {
            stamp: rev,
            body: Body::Snapshot(Box::new(Snapshot {
                sub,
                rev,
                total,
                keys: rows.iter().map(|r| r.key).collect::<Vec<_>>().into(),
                window: 0..total,
                rows: rows.into(),
            })),
        });
        w.flush();
    };
    let prior = (1, "lynx", "finished", "History");
    let other = (2, "elsewhere", "finished", "An unrelated reply");
    let reply = (3, "lynx", "finished", "Any time.");
    send(w, 1, &[prior]);
    send(w, 2, &[(3, "lynx", "writing", "Any"), other, prior]);
    assert!(heard.borrow().is_empty());
    send(w, 3, &[reply, other, prior]);
    send(w, 4, &[reply, other, prior]);
    assert_eq!(heard.borrow().as_slice(), &["Any time."]);
    w.dispose(scope);
    assert!(!w.store.subs.contains_key(&sub));
}
