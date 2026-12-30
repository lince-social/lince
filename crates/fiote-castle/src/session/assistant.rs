use super::*;
use lince_content::{
    vocab::{FileMode, FileScope},
    world::ShellEvent,
};
use serde::{Deserialize, Serialize};
pub const PREFIX: &str = "fiote.entry ";
#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub struct Attachment {
    pub name: String,
    pub mime: String,
    pub source: String,
}
#[derive(Deserialize, Serialize)]
pub enum Command {
    Directory {
        view: String,
        offset: usize,
    },
    Inspect {
        view: String,
    },
    Send {
        view: String,
        text: String,
        target: Option<String>,
        routing: bool,
        attachments: Vec<Attachment>,
        reference: Option<(String, String)>,
    },
}
impl Command {
    pub fn view(&self) -> &str {
        match self {
            Self::Directory { view, .. } | Self::Inspect { view } | Self::Send { view, .. } => view,
        }
    }
}
#[derive(Clone)]
pub enum Answer {
    Empty,
    Directory(Value),
    Receipt { receipt: Value, reply: String },
}
#[derive(Default)]
pub(super) struct Entry {
    directory: RefCell<Value>,
    receipt: RefCell<Value>,
    pub(super) reply: RefCell<String>,
    files: RefCell<Vec<Attachment>>,
    pub(super) pick: Cell<Option<Pick>>,
    pending: Cell<Option<u64>>,
    directory_run: Cell<Option<u64>>,
    generation: Cell<u64>,
}
#[derive(Copy, Clone)]
pub(super) enum Pick {
    Files,
    Wake(Option<u64>),
    Decision,
    Voice,
}
fn mime(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "md" => "text/markdown",
        "txt" | "csv" => "text/plain",
        _ => "application/octet-stream",
    }
}
impl Panel {
    pub(super) fn cancel_inspection(&self, w: &mut World) {
        self.entry
            .generation
            .set(self.entry.generation.get().wrapping_add(1));
        if let Some(id) = self.entry.pending.take() {
            w.forget_run(id);
        }
    }
    pub(super) fn observe_voice(self: &Rc<Self>, w: &mut World, receipt: &Value) {
        if *self.entry.receipt.borrow() != *receipt {
            self.entry.receipt.replace(receipt.clone());
            w.notify(self.entry_changed.id);
            self.receive(
                w,
                Command::Inspect {
                    view: self.view.clone(),
                },
            );
        }
    }
    pub(super) fn recover_voice(self: &Rc<Self>, w: &mut World, recovery: &Value) {
        let id = text(&recovery["request"], "request_id");
        let receipt = self.entry.receipt.borrow();
        let same = text(&receipt, "request_id") == id;
        let reason = if self.entry.pending.get().is_some() {
            Some("Wait for the current request to finish")
        } else if same && receipt["message"].is_string() {
            Some("This voice request was already delivered. Open its conversation.")
        } else if recovery["uncertain"] == true
            && !(same && receipt["state"] == "failed" && receipt["thread"].is_null())
        {
            Some("Delivery is uncertain. Inspect the original request before recovering its text.")
        } else {
            None
        };
        if let Some(reason) = reason {
            w.set(self.voice_status, reason.into());
            return;
        }
        drop(receipt);
        let shown = self.handle.borrow().clone();
        if let Some(handle) = shown {
            (handle.draft)(w, text(&recovery["request"], "text"));
            self.voice.borrow_mut().recovered = Some(id.into());
            self.voice.borrow_mut().recovery = None;
            w.notify(self.voice_changed.id);
            w.set(
                self.voice_status,
                "Voice text added to the message for review".into(),
            );
            return;
        }
        let mut draft = self.value(w, "activation");
        if !draft.is_empty() && !draft.ends_with('\n') {
            draft.push_str("\n\n");
        }
        draft.push_str(text(&recovery["request"], "text"));
        if draft.len() > 65_536 {
            w.set(
                self.voice_status,
                "Shorten the draft before recovering voice text".into(),
            );
            return;
        }
        if let Some(edit) = self.drafts.borrow_mut().get_mut("activation") {
            if let Some(n) = edit.live {
                w.set_field_text(n, &draft);
            }
            edit.text = draft;
        }
        self.voice.borrow_mut().recovered = Some(id.into());
        self.voice.borrow_mut().recovery = None;
        w.notify(self.voice_changed.id);
        w.set(
            self.voice_status,
            "Voice text added to the draft for review".into(),
        );
    }
    pub(super) fn pick(&self, w: &mut World, pick: Pick) {
        if self.directory_pick.borrow().is_some() || self.entry.pick.get().is_some() {
            return;
        }
        self.entry.pick.set(Some(pick));
        w.pick_file(
            self.item,
            FileMode::Read,
            if matches!(pick, Pick::Decision | Pick::Voice) {
                FileScope::Folder
            } else {
                FileScope::File
            },
            false,
        );
    }
    fn receive(self: &Rc<Self>, w: &mut World, cmd: Command) {
        let directory = matches!(cmd, Command::Directory { .. });
        let slot = if directory {
            &self.entry.directory_run
        } else {
            &self.entry.pending
        };
        if slot.get().is_some() {
            return;
        }
        let Ok(s) = serde_json::to_string(&cmd) else {
            return;
        };
        let id = w.run(Some(self.item), None, &format!("{PREFIX}{s}"));
        slot.set(Some(id));
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            let slot = if directory {
                &p.entry.directory_run
            } else {
                &p.entry.pending
            };
            if slot.get() != Some(id) {
                return;
            }
            slot.set(None);
            match state {
                RunState::Done(Some(r)) => match r.get::<Answer>() {
                    Some(Answer::Receipt { receipt, reply }) => {
                        if receipt["message"].is_string()
                            && let Command::Send {
                                text,
                                target,
                                attachments,
                                reference,
                                ..
                            } = &cmd
                            && &p.value(w, "activation") == text
                            && *p.recipient.borrow() == *target
                            && p.entry.files.borrow().as_slice() == attachments
                            && reference.as_ref().map_or_else(
                                || p.value(w, "ref.uri").trim().is_empty(),
                                |(name, uri)| {
                                    p.value(w, "ref.uri") == *uri && p.value(w, "ref.name") == *name
                                },
                            )
                        {
                            for field in ["activation", "ref.name", "ref.uri"] {
                                if let Some(edit) = p.drafts.borrow_mut().get_mut(field) {
                                    edit.text.clear();
                                    if let Some(node) = edit.live {
                                        w.set_field_text(node, "");
                                    }
                                }
                            }
                            p.entry.files.borrow_mut().clear();
                        }
                        p.entry.receipt.replace(receipt.clone());
                        p.spoken(w, receipt, reply);
                        w.notify(p.entry_changed.id);
                        w.set(p.entry_note, text(receipt, "detail").into());
                        if text(receipt, "state") == "running" {
                            let panel = Rc::downgrade(&p);
                            let generation = p.entry.generation.get();
                            let request = text(receipt, "request_id").to_owned();
                            w.after(500_000_000, move |w: &mut World| {
                                if let Some(p) = panel.upgrade()
                                    && p.entry.generation.get() == generation
                                    && text(&p.entry.receipt.borrow(), "request_id") == request
                                {
                                    p.receive(
                                        w,
                                        Command::Inspect {
                                            view: p.view.clone(),
                                        },
                                    );
                                }
                            });
                        }
                    }
                    Some(Answer::Directory(page)) => {
                        p.entry.directory.replace(page.clone());
                        w.notify(p.entry_changed.id);
                    }
                    Some(Answer::Empty) => {
                        w.set(p.entry_note, "No previous request in this view".into())
                    }
                    None => (),
                },
                RunState::Failed(e) => w.set(p.entry_note, e.clone()),
                _ => w.set(p.entry_note, "Assistant request stopped".into()),
            }
            w.forget_run(id);
        });
    }
}
pub(super) fn mount(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let panel = p.clone();
    w.on_shell(Rc::new(move|w,event|match event{
        ShellEvent::FileGranted{item,grants} if *item==panel.item=>match panel.entry.pick.take(){
            Some(Pick::Files)=>{let mut files=panel.entry.files.borrow_mut();for g in grants.iter().take(16usize.saturating_sub(files.len())){
                files.push(Attachment{name:g.name.to_string(),mime:mime(&g.name).into(),source:g.source.to_string()});}drop(files);w.notify(panel.entry_changed.id);}
            Some(pick)=>if let Some(g)=grants.first(){match pick{
                Pick::Wake(None)=>panel.voice_job(w,voice::Operation::Import{path:g.source.to_string()}),
                Pick::Wake(Some(ticket))=>voice::permission::selected(w,&panel,ticket,g.source.to_string()),
                Pick::Voice=>panel.speech(w,json!({"Voice":{"request":{"Install":{"job":"","source":g.source}}}})),
                Pick::Decision=>panel.speech(w,json!({"InstallDecision":{"job":"","source":g.source}})),Pick::Files=>(),
            }},
            None=>(),
        },
        ShellEvent::FileRefused{item,reason} if *item==panel.item && panel.entry.pick.take().is_some()=>w.set(panel.entry_note,reason.clone().into()),
        _=>(),
    }));
    let view = p.view.clone();
    p.input(w, body, "activation", "Assistant request", "", false, 65536);
    p.input(w, body, "ref.name", "Reference name", "", false, 256);
    p.input(w, body, "ref.uri", "Reference URI", "", false, 4096);
    p.button(w, body, "Attach files", |p, w| p.pick(w, Pick::Files));
    p.button(w, body, "Send assistant request", |p, w| {
        let uri = p.value(w, "ref.uri");
        let cmd = Command::Send {
            view: p.view.clone(),
            text: p.value(w, "activation"),
            target: p.recipient.borrow().clone(),
            routing: p.voice.borrow().routing,
            attachments: p.entry.files.borrow().clone(),
            reference: (!uri.trim().is_empty()).then(|| (p.value(w, "ref.name"), uri)),
        };
        p.receive(w, cmd);
    });
    p.button(w, body, "Inspect last request", |p, w| {
        p.receive(
            w,
            Command::Inspect {
                view: p.view.clone(),
            },
        )
    });
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.entry_changed);
        w.untrack(|w| details(&panel, w, body));
    });
    let state = p.entry_note;
    look::status(w, body, "Assistant request status", move |w| w.get(state));
    p.receive(w, Command::Inspect { view: view.clone() });
    p.receive(w, Command::Directory { view, offset: 0 });
    let panel = p.clone();
    w.on_cleanup(move |w| {
        panel.entry.pick.take();
        panel
            .entry
            .generation
            .set(panel.entry.generation.get().wrapping_add(1));
        for slot in [&panel.entry.pending, &panel.entry.directory_run] {
            if let Some(id) = slot.take() {
                w.forget_run(id);
            }
        }
    });
}
fn details(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let dir = p.entry.directory.borrow().clone();
    let chosen = p.recipient.borrow().clone();
    let name = chosen
        .as_deref()
        .and_then(|id| {
            array(&dir["fiotes"])
                .iter()
                .find(|f| text(f, "record") == id)
        })
        .map(|f| text(f, "title"))
        .or(chosen.as_deref());
    if let Some(name) = name {
        caption(w, body, &format!("Recipient · {name}"));
    } else {
        let intake = &dir["intake"];
        caption(
            w,
            body,
            &format!(
                "Automatic assistant · {} · {} direct children",
                text(intake, "title"),
                intake["children"].as_u64().unwrap_or(0)
            ),
        );
    }
    p.button(w, body, "Use automatic assistant", |p, w| {
        p.recipient.take();
        w.notify(p.entry_changed.id);
    });
    for f in array(&dir["fiotes"]) {
        let id = text(f, "record").to_owned();
        p.button(w, body, text(f, "title"), move |p, w| {
            p.recipient.replace(Some(id.clone()));
            w.notify(p.entry_changed.id);
        });
    }
    for (name, offset) in [
        ("First recipients", Some(0)),
        (
            "More recipients",
            dir["next_offset"].as_u64().map(|n| n as usize),
        ),
    ] {
        if let Some(offset) = offset {
            p.button(w, body, name, move |p, w| {
                p.receive(
                    w,
                    Command::Directory {
                        view: p.view.clone(),
                        offset,
                    },
                )
            });
        }
    }
    let target = chosen.or_else(|| dir["intake"]["record"].as_str().map(str::to_owned));
    if let Some(uid) = target {
        p.button(w, body, "Configure recipient", move |p, w| {
            p.choose(w, &uid);
            p.open_page(w, Page::Settings(Section::Fiotes));
        });
    }
    for (i, f) in p.entry.files.borrow().iter().enumerate() {
        p.button(
            w,
            body,
            &format!("Remove attachment · {}", f.name),
            move |p, w| {
                let mut files = p.entry.files.borrow_mut();
                if i < files.len() {
                    files.remove(i);
                }
                w.notify(p.entry_changed.id);
            },
        );
    }
    let receipt = p.entry.receipt.borrow().clone();
    if !receipt.is_null() {
        caption(
            w,
            body,
            &format!(
                "{} · {} · {}",
                text(&receipt, "request_id"),
                text(&receipt, "state"),
                text(&receipt, "target")
            ),
        );
        caption(w, body, &p.entry.reply.borrow());
        if let Some(thread) = receipt["thread"].as_str() {
            let thread = thread.to_owned();
            let target = text(&receipt, "target").to_owned();
            p.send_button(
                w,
                body,
                "Stop this Fiote run",
                "Stop",
                json!({"thread":thread}),
            );
            p.button(w, body, "Open request conversation", move |p, w| {
                p.record.replace(target.clone());
                p.open_thread(w, "", &thread);
            });
        }
    }
}
