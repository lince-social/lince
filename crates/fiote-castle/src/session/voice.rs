//! The view owns capture, enrollment and playback runs. Receipts and validated transcripts
//! are their only results in Content; PCM and local wake references stay in the Program.
use super::*;
use lince_content::bus::MutationId;
use serde::{Deserialize, Serialize};
pub mod permission;
pub const INPUT: &str = "fiote.input ";
#[derive(Serialize, Deserialize)]
pub struct Command {
    pub owner: String,
    pub view: String,
    pub microphone: Option<String>,
    pub speaker: Option<String>,
    pub op: Operation,
}
#[derive(Serialize, Deserialize, Clone)]
pub enum Operation {
    Devices,
    EndConversation,
    Check,
    Example,
    Forget,
    SaveExamples,
    Import {
        path: String,
    },
    Listen {
        mode: String,
        target: Option<String>,
        routing: bool,
    },
    Read {
        text: String,
    },
}
#[derive(Clone)]
pub enum Feedback {
    Note(String),
    Devices {
        inputs: Result<Vec<String>, String>,
        outputs: Result<Vec<String>, String>,
    },
    Listening(Value),
}
#[derive(Clone, Default)]
pub(super) struct State {
    mic: Option<String>,
    speaker: Option<String>,
    inputs: Vec<String>,
    outputs: Vec<String>,
    pub(super) routing: bool,
    automatic: bool,
    muted: bool,
    heard: String,
    pub(super) recovery: Option<Value>,
    pub(super) recovered: Option<String>,
    pub(super) summary: Value,
}
#[derive(Default)]
pub(super) struct Jobs {
    input: Cell<Option<MutationId>>,
    listening: Cell<Option<MutationId>>,
    generation: Cell<u64>,
    output: Cell<Option<MutationId>>,
    setup: Cell<Option<MutationId>>,
    scopes: RefCell<BTreeMap<MutationId, lince_content::reactive::ScopeId>>,
}

impl Panel {
    fn clear_audio(&self, w: &mut World) {
        for slot in [&self.jobs.input, &self.jobs.output, &self.jobs.setup] {
            if let Some(id) = slot.take() {
                self.release_job(w, id);
            }
        }
        let command = Command {
            owner: self.item.to_string(),
            view: self.view.clone(),
            microphone: None,
            speaker: None,
            op: Operation::Forget,
        };
        if let Ok(s) = serde_json::to_string(&command) {
            let id = w.run(Some(self.item), None, &format!("{INPUT}{s}"));
            w.on_run_end(id, move |w, _| w.forget_run(id));
        }
        self.voice.borrow_mut().automatic = false;
    }
    pub(super) fn voice_job(self: &Rc<Self>, w: &mut World, op: Operation) {
        if let Err(message) = self.queue_voice(w, op) {
            w.set(self.voice_status, message.into());
        }
    }
    fn queue_voice(self: &Rc<Self>, w: &mut World, op: Operation) -> Result<MutationId, String> {
        let listening = matches!(op, Operation::Listen { .. });
        let read = matches!(op, Operation::Read { .. });
        let slot = if read {
            &self.jobs.output
        } else {
            &self.jobs.input
        };
        if slot.get().is_some() {
            return Err("Finish or stop the active operation first".into());
        }
        let st = self.voice.borrow();
        if read && st.muted {
            return Err("Spoken replies are muted".into());
        }
        let cmd = Command {
            owner: self.item.to_string(),
            view: self.view.clone(),
            microphone: st.mic.clone(),
            speaker: st.speaker.clone(),
            op,
        };
        drop(st);
        let s = serde_json::to_string(&cmd).map_err(|_| "Cannot prepare this voice request")?;
        let id = w.run(Some(self.item), None, &format!("{INPUT}{s}"));
        if listening {
            self.jobs.listening.set(Some(id));
        }
        slot.set(Some(id));
        self.track(w, id, if read { 1 } else { 0 });
        Ok(id)
    }
    fn track(self: &Rc<Self>, w: &mut World, id: MutationId, kind: u8) {
        self.jobs.generation.set(self.jobs.generation.get().wrapping_add(1));
        let p = self.clone();
        let parent = w.kept_scope(self.item);
        let scope = w.new_scope_in(parent);
        self.jobs.scopes.borrow_mut().insert(id, scope);
        w.within(scope, |w| {
            w.effect(move |w| {
                let Some(state) = w.run_state(id) else { return };
                if let RunState::Running(progress) = &state {
                    if let Some(note) = &progress.note {
                        w.set(p.voice_status, note.clone());
                    }
                    if let Some(Feedback::Listening(v)) =
                        progress.partial.as_ref().and_then(|r| r.get::<Feedback>())
                    {
                        let unsent = v
                            .get("unsent")
                            .filter(|x| {
                                x.is_object()
                                    && x["owner"] == v["owner"]
                                    && x["generation"] == v["generation"]
                                    && x["request"]["request_id"].as_str()
                                        != p.voice.borrow().recovered.as_deref()
                            })
                            .cloned();
                        if let Some(receipt) = v.get("receipt").filter(|r| r.is_object()) {
                            p.observe_voice(w, receipt);
                        }
                        if p.voice.borrow().recovery != unsent {
                            p.voice.borrow_mut().recovery = unsent;
                            w.notify(p.voice_changed.id);
                        }
                    }
                }
            });
        });
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            let slot = match kind {
                0 => &p.jobs.input,
                1 => &p.jobs.output,
                _ => &p.jobs.setup,
            };
            if slot.get() != Some(id) {
                return;
            }
            slot.set(None);
            match state {
                RunState::Done(Some(r)) => {
                    if let Some(result) = r.get::<Feedback>() {
                        match result {
                            Feedback::Note(n) => w.set(p.voice_status, n.as_str().into()),
                            Feedback::Devices { inputs, outputs } => {
                                let mut st = p.voice.borrow_mut();
                                st.inputs = inputs.clone().unwrap_or_default();
                                st.outputs = outputs.clone().unwrap_or_default();
                                let err = inputs
                                    .as_ref()
                                    .err()
                                    .or(outputs.as_ref().err())
                                    .map_or("Select an audio device", String::as_str);
                                w.set(p.voice_status, err.into());
                                w.notify(p.voice_changed.id);
                            }
                            Feedback::Listening(_) => (),
                        }
                    } else if let Some(s) = r.get::<Arc<Value>>() {
                        p.voice.borrow_mut().summary = (**s).clone();
                        w.set(p.voice_status, text(s, "detail").into());
                        w.notify(p.voice_changed.id);
                    }
                }
                RunState::Failed(e) => w.set(p.voice_status, e.clone()),
                _ => w.set(p.voice_status, "Stopped".into()),
            }
            p.release_job(w, id);
        });
    }
    pub(super) fn speech(self: &Rc<Self>, w: &mut World, req: Value) {
        if self.jobs.setup.get().is_some() {
            w.set(
                self.voice_status,
                "Finish or cancel the model operation first".into(),
            );
            return;
        }
        let id = w.run(Some(self.item), None, &format!("{SPEECH}{req}"));
        self.jobs.setup.set(Some(id));
        self.track(w, id, 2);
    }
    fn release_job(&self, w: &mut World, id: MutationId) {
        if self.jobs.listening.get() == Some(id) {
            self.jobs.listening.set(None);
        }
        w.forget_run(id);
        if let Some(scope) = self.jobs.scopes.borrow_mut().remove(&id) {
            w.dispose(scope);
        }
    }
    fn stop_voice(&self, w: &mut World, slot: &Cell<Option<MutationId>>) {
        if let Some(id) = slot.take() {
            self.release_job(w, id);
            w.set(self.voice_status, "Stopped".into());
        }
    }
    fn end_conversation(&self, w: &mut World) -> Result<MutationId, String> {
        let command = Command {
            owner: self.item.to_string(),
            view: self.view.clone(),
            microphone: None,
            speaker: None,
            op: Operation::EndConversation,
        };
        let body = serde_json::to_string(&command).map_err(|_| "Cannot prepare the end request")?;
        self.stop_voice(w, &self.jobs.output);
        self.jobs.generation.set(self.jobs.generation.get().wrapping_add(1));
        let id = w.run(Some(self.item), None, &format!("{INPUT}{body}"));
        let status = self.voice_status;
        w.on_run_end(id, move |w, state| {
            if w.rt.signal_alive(status.id) && let RunState::Failed(err) = state {
                w.set(status, err.clone());
            }
            w.forget_run(id);
        });
        Ok(id)
    }
    pub(super) fn spoken(self: &Rc<Self>, w: &mut World, receipt: &Value, reply: &str) {
        let id = text(receipt, "request_id");
        if text(receipt, "state") != "completed" || id.is_empty() || reply.is_empty() {
            return;
        }
        let mut state = self.voice.borrow_mut();
        if state.heard == id {
            return;
        }
        state.heard = id.to_owned();
        let play = state.automatic && !state.muted;
        drop(state);
        self.entry.reply.replace(reply.to_owned());
        self.stop_voice(w, &self.jobs.output);
        if play {
            self.voice_job(w, Operation::Read { text: reply.into() });
        }
    }
}
pub(super) fn mount(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let note = p.voice_status;
    look::status(w, body, "Assistant audio", move |w| w.get(note));
    permission::mount(p, w, body);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.voice_changed);
        w.untrack(|w| show(&panel, w, body));
    });
    p.speech(w, json!("Inspect"));
    let panel = p.clone();
    w.on_cleanup(move |w| panel.clear_audio(w));
}
fn show(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let st = p.voice.borrow().clone();
    let row = look::row(w, body, 4.);
    p.button(w, row, "Choose audio devices", |p, w| {
        p.voice_job(w, Operation::Devices)
    });
    for (output, devices, selected) in [
        (false, &st.inputs, &st.mic),
        (true, &st.outputs, &st.speaker),
    ] {
        let list: Vec<Arc<str>> = std::iter::once(Arc::from("System default"))
            .chain(devices.iter().map(|s| Arc::from(s.as_str())))
            .collect();
        let current = selected
            .as_ref()
            .and_then(|s| devices.iter().position(|n| n == s))
            .map_or(0, |i| i + 1);
        let choices = list.clone();
        let panel = p.clone();
        lince_controls::dropdown::dropdown(
            w,
            body,
            lince_controls::dropdown::DropdownDef {
                name: if output { "Speaker" } else { "Microphone" },
                placeholder: "System default",
            },
            move |_| choices.clone(),
            move |_| Some(current),
            move |w, i| {
                let mut st = panel.voice.borrow_mut();
                let value = i
                    .checked_sub(1)
                    .and_then(|n| list.get(n + 1))
                    .map(ToString::to_string);
                if output {
                    st.speaker = value;
                } else {
                    st.mic = value;
                }
                w.notify(panel.voice_changed.id);
            },
        );
    }
    for (label, op) in [
        ("Check microphone (3 seconds)", Operation::Check),
        ("Record wake example (4 seconds)", Operation::Example),
        ("Save wake examples", Operation::SaveExamples),
        ("Discard wake examples", Operation::Forget),
    ] {
        p.button(w, body, label, move |p, w| p.voice_job(w, op.clone()));
    }
    p.button(w, body, "Import wake reference", |p, w| {
        p.pick(w, assistant::Pick::Wake(None))
    });
    p.button(w, body, "Check wake reference", |p, w| {
        p.speech(w, json!("Inspect"))
    });
    p.button(w, body, "Clear wake reference", |p, w| {
        p.speech(w, json!({"ConfigureWake":{"profile":null}}))
    });
    caption(
        w,
        body,
        if st.summary["has_wake_profile"] == true {
            "Wake reference configured"
        } else {
            "No wake reference configured"
        },
    );
    for (label, mode) in [
        ("Listen for addressed requests", "Addressed"),
        ("Listen for Hey Fiote", "Wake"),
        ("Listen with local speech admission", "Model"),
    ] {
        p.button(w, body, label, move |p, w| {
            let target = p.recipient.borrow().clone();
            let routing = p.voice.borrow().routing;
            p.voice_job(
                w,
                Operation::Listen {
                    mode: mode.into(),
                    target,
                    routing,
                },
            );
        });
    }
    p.button(
        w,
        body,
        "Stop listening / cancel microphone check",
        |p, w| p.stop_voice(w, &p.jobs.input),
    );
    p.button(w, body, "End voice conversation", |p, w| {
        if let Err(message) = p.end_conversation(w) {
            w.set(p.voice_status, message.into());
        }
    });
    if let Some(v) = st.recovery {
        let recovery = v.clone();
        p.button(w, body, "Recover unsent voice request", move |p, w| {
            p.recover_voice(w, &recovery)
        });
        let text = text(&v["request"], "text").to_owned();
        caption(w, body, &text);
        p.button(w, body, "Copy unsent request", move |_, w| {
            w.copy_text(&text)
        });
    }
    for (label, kind) in [
        ("Download English voice", 0),
        ("Import English voice", 1),
        ("Check English voice", 2),
    ] {
        p.button(w, body, label, move |p, w| {
            if kind == 1 {
                p.pick(w, assistant::Pick::Voice);
                return;
            }
            let r = if kind == 2 {
                json!("Inspect")
            } else {
                json!({"Install":{"job":"","source":null}})
            };
            p.speech(w, json!({"Voice":{"request":r}}));
        });
    }
    p.button(
        w,
        body,
        if st.automatic {
            "Disable automatic spoken replies"
        } else {
            "Enable automatic spoken replies"
        },
        |p, w| {
            let mut s = p.voice.borrow_mut();
            s.automatic = !s.automatic;
            drop(s);
            w.notify(p.voice_changed.id);
        },
    );
    p.button(
        w,
        body,
        if st.muted {
            "Unmute spoken replies"
        } else {
            "Mute spoken replies"
        },
        |p, w| {
            p.stop_voice(w, &p.jobs.output);
            let mut s = p.voice.borrow_mut();
            s.muted = !s.muted;
            drop(s);
            w.notify(p.voice_changed.id);
        },
    );
    p.button(w, body, "Read last reply aloud", |p, w| {
        let text = p.entry.reply.borrow().clone();
        p.voice_job(w, Operation::Read { text });
    });
    p.button(w, body, "Stop speaking / cancel model setup", |p, w| {
        p.stop_voice(w, &p.jobs.output);
        p.stop_voice(w, &p.jobs.setup);
    });
    look::label(w, body, look::BODY, look::INK, "Local destination routing");
    p.button(
        w,
        body,
        if st.routing {
            "Disable destination routing"
        } else {
            "Enable destination routing"
        },
        |p, w| {
            let mut s = p.voice.borrow_mut();
            s.routing = !s.routing;
            drop(s);
            w.notify(p.voice_changed.id);
        },
    );
    for (label, model) in [
        ("Laya decision model", "Laya"),
        ("Small English classifier", "EnglishNli"),
        ("Qwen local classifier", "Qwen"),
    ] {
        p.button(w, body, label, move |p, w| {
            p.speech(w, json!({"SelectDecision":{"model":model}}))
        });
    }
    for (label, import) in [
        ("Download selected decision model", false),
        ("Import selected decision model", true),
    ] {
        p.button(w, body, label, move |p, w| {
            if import {
                p.pick(w, assistant::Pick::Decision)
            } else {
                p.speech(w, json!({"InstallDecision":{"job":"","source":null}}))
            }
        });
    }
    p.button(w, body, "Check decision model", |p, w| {
        p.speech(w, json!("Inspect"))
    });
    for key in ["decision_model", "local", "voice"] {
        let model = &st.summary[key];
        if !model.is_null() {
            caption(
                w,
                body,
                &format!(
                    "{key} · {} · {} / {} bytes",
                    if model["present"] == true {
                        "Installed"
                    } else {
                        "Unavailable"
                    },
                    model["acquired_bytes"],
                    model["required_bytes"]
                ),
            );
        }
    }
}
