//! The view owns capture, enrollment and playback runs. Receipts and validated transcripts
//! are their only results in Content; PCM and local wake references stay in the Program.
//! Settings → Voice ([`mount`]) sets devices, dictation, Hey Fiote and spoken replies; listening
//! starts and stops in the conversation, never there.
use super::settings::parts::{
    Step, action, buttons, download, guard, line, note, section, status as status_line, switch,
    words,
};
use super::*;
use lince_component_hosts::Dictation;
use lince_content::{bus::MutationId, world::ShellEvent};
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
    /// Listening routes requests with the local decision model when the person chose that for
    /// Automatic (Settings → Threads).
    pub(super) fn sync_routing(&self, w: &World) {
        let local = w
            .peek(self.defaults)
            .is_some_and(|d| d["automatic"] == "local");
        self.voice.borrow_mut().routing = local;
    }
    /// Whether a voice conversation listens in this view now.
    pub(super) fn listening(&self) -> bool {
        self.jobs.listening.get().is_some()
    }
    /// Starts a voice conversation in the shown thread, listening as Settings → Voice says
    /// (`defaults["listen"]`: Addressed, Wake or Model) and routing as Settings → Threads says.
    pub(super) fn start_conversation(self: &Rc<Self>, w: &mut World) {
        let mode = w
            .peek(self.defaults)
            .and_then(|d| d["listen"].as_str().map(str::to_owned))
            .filter(|m| matches!(m.as_str(), "Addressed" | "Wake" | "Model"))
            .unwrap_or_else(|| "Addressed".into());
        self.sync_routing(w);
        let target = self.recipient.borrow().clone();
        let routing = self.voice.borrow().routing;
        self.voice_job(
            w,
            Operation::Listen {
                mode,
                target,
                routing,
            },
        );
        w.notify(self.voice_changed.id);
    }
    /// Leaving a page that records: a microphone check or a wake recording stops, a model
    /// operation stops, and examples not saved are discarded. A voice conversation goes on.
    pub(super) fn leave_voice(&self, w: &mut World) {
        let listening = self.jobs.listening.get();
        if self.jobs.input.get() != listening
            && let Some(id) = self.jobs.input.take()
        {
            self.release_job(w, id);
        }
        if let Some(id) = self.jobs.setup.take() {
            self.release_job(w, id);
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
            w.notify(self.voice_changed.id);
        }
        w.forget_run(id);
        if let Some(scope) = self.jobs.scopes.borrow_mut().remove(&id) {
            w.dispose(scope);
        }
    }
    pub(super) fn stop_voice(&self, w: &mut World, slot: &Cell<Option<MutationId>>) {
        if let Some(id) = slot.take() {
            self.release_job(w, id);
            w.set(self.voice_status, "Stopped".into());
        }
    }
    pub(super) fn end_conversation(&self, w: &mut World) -> Result<MutationId, String> {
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

/// A model's state, as its download row says it, and what the row offers now.
fn model_state(m: &Value) -> (Arc<str>, Step) {
    let mb = |b: &Value| b.as_u64().unwrap_or(0).div_ceil(1_048_576);
    if m.is_null() {
        ("Not checked yet".into(), Step::Check)
    } else if m["busy"] == true {
        let words = if m["present"] == true {
            "Downloaded · working".into()
        } else {
            format!(
                "Downloading · {} of {} MB",
                mb(&m["acquired_bytes"]),
                mb(&m["required_bytes"])
            )
            .into()
        };
        (words, Step::Cancel)
    } else if m["present"] == true {
        ("Downloaded".into(), Step::Check)
    } else if mb(&m["required_bytes"]) > 0 {
        (
            format!("{} MB · not downloaded", mb(&m["required_bytes"])).into(),
            Step::Download,
        )
    } else {
        ("Not downloaded".into(), Step::Download)
    }
}

/// A download row's state: while a model operation runs, what it says and Cancel.
fn row_state(p: &Panel, w: &mut World, key: &str) -> (Arc<str>, Step) {
    w.get(p.voice_changed);
    let said = w.get(p.voice_status);
    if p.jobs.setup.get().is_some() {
        let words = if said.is_empty() {
            "Working…".into()
        } else {
            said
        };
        return (words, Step::Cancel);
    }
    model_state(&p.voice.borrow().summary[key])
}

/// Files chosen for Hey Fiote's reference, the English voice or a decision model go where
/// they were asked for, while a settings page that asks for them is open.
pub(super) fn picks(p: &Rc<Panel>, w: &mut World) {
    let panel = p.clone();
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted { item, grants } if *item == panel.item => {
            let pick = panel.entry.pick.get();
            if matches!(pick, None | Some(assistant::Pick::Files)) {
                return;
            }
            panel.entry.pick.take();
            let Some(g) = grants.first() else { return };
            let source = g.source.to_string();
            match pick {
                Some(assistant::Pick::Wake(None)) => {
                    panel.voice_job(w, Operation::Import { path: source })
                }
                Some(assistant::Pick::Wake(Some(ticket))) => {
                    permission::selected(w, &panel, ticket, source)
                }
                Some(assistant::Pick::Voice) => panel.speech(
                    w,
                    json!({"Voice":{"request":{"Install":{"job":"","source":source}}}}),
                ),
                Some(assistant::Pick::Decision) => {
                    panel.speech(w, json!({"InstallDecision":{"job":"","source":source}}))
                }
                _ => (),
            }
        }
        ShellEvent::FileRefused { item, reason }
            if *item == panel.item
                && !matches!(panel.entry.pick.get(), None | Some(assistant::Pick::Files)) =>
        {
            panel.entry.pick.take();
            w.set(panel.voice_status, reason.to_string().into());
        }
        _ => (),
    }));
}

/// Settings → Voice: devices, dictation, Hey Fiote and spoken replies. Nothing here starts
/// listening; leaving discards examples that were not saved.
pub(super) fn mount(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    guard(w, body);
    status_line(w, body, "Voice status", p.voice_status);
    p.sync_routing(w);
    picks(p, w);
    devices(p, w, body);
    dictation(p, w, body);
    wake(p, w, body);
    replies(p, w, body);
    if p.jobs.setup.get().is_none() {
        p.speech(w, json!("Inspect"));
    }
    let panel = p.clone();
    w.on_cleanup(move |w| panel.leave_voice(w));
}

fn devices(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Devices");
    let lists = look::column(w, s, 8.);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.voice_changed);
        w.untrack(|w| {
            let st = panel.voice.borrow().clone();
            for (output, devices, selected) in [
                (false, &st.inputs, &st.mic),
                (true, &st.outputs, &st.speaker),
            ] {
                let name = if output { "Speaker" } else { "Microphone" };
                let value = line(w, lists, name);
                let list: Vec<Arc<str>> = std::iter::once(Arc::from("System default"))
                    .chain(devices.iter().map(|s| Arc::from(s.as_str())))
                    .collect();
                let current = selected
                    .as_ref()
                    .and_then(|s| devices.iter().position(|n| n == s))
                    .map_or(0, |i| i + 1);
                let choices = list.clone();
                let p = panel.clone();
                lince_controls::dropdown::dropdown(
                    w,
                    value,
                    lince_controls::dropdown::DropdownDef {
                        name,
                        placeholder: "System default",
                    },
                    move |_| choices.clone(),
                    move |_| Some(current),
                    move |w, i| {
                        let mut st = p.voice.borrow_mut();
                        let value = (i > 0)
                            .then(|| list.get(i))
                            .flatten()
                            .map(ToString::to_string);
                        if output {
                            st.speaker = value;
                        } else {
                            st.mic = value;
                        }
                        drop(st);
                        w.notify(p.voice_changed.id);
                    },
                );
            }
        });
    });
    let row = buttons(w, s);
    let panel = p.clone();
    action(w, row, "Choose audio devices", move |w| {
        panel.voice_job(w, Operation::Devices)
    });
    let panel = p.clone();
    action(w, row, "Check microphone (3 seconds)", move |w| {
        panel.voice_job(w, Operation::Check)
    });
    note(w, s, "The check listens for three seconds and shows the level it heard.");
}

/// Dictation: on this computer or a saved endpoint, from the dictation control's settings.
fn dictation(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Dictation");
    let Some(controls) = w.ext::<Dictation>() else {
        note(w, s, "Dictation is not available on this computer.");
        return;
    };
    note(
        w,
        s,
        "Speech settings choose this computer or a saved endpoint. Dictated text goes into a thread's message.",
    );
    let insert: lince_component_hosts::InsertTranscript =
        Rc::new(|_: &mut World, _: &str| -> Result<(), Arc<str>> {
            Err(Arc::from(
                "Dictated text goes into a thread's message: dictate from the conversation.",
            ))
        });
    (controls.0)(w, p.item, s, insert);
}

fn wake(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Hey Fiote");
    note(
        w,
        s,
        "Record three examples of you saying “Hey Fiote”, then save them.",
    );
    let row = buttons(w, s);
    for (label, op) in [
        ("Record wake example (4 seconds)", Operation::Example),
        ("Save wake examples", Operation::SaveExamples),
        ("Discard wake examples", Operation::Forget),
    ] {
        let panel = p.clone();
        action(w, row, label, move |w| panel.voice_job(w, op.clone()));
    }
    let row = buttons(w, s);
    let panel = p.clone();
    action(w, row, "Import wake reference", move |w| {
        panel.pick(w, assistant::Pick::Wake(None))
    });
    let panel = p.clone();
    action(w, row, "Check wake reference", move |w| {
        panel.speech(w, json!("Inspect"))
    });
    let panel = p.clone();
    action(w, row, "Clear wake reference", move |w| {
        panel.speech(w, json!({"ConfigureWake":{"profile":null}}))
    });
    let shown = look::column(w, s, 4.);
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.voice_changed);
        w.untrack(|w| {
            let has = panel.voice.borrow().summary["has_wake_profile"] == true;
            words(
                w,
                shown,
                if has {
                    "A wake reference is set."
                } else {
                    "No wake reference yet."
                },
            );
        });
    });
    let value = line(w, s, "Listens for");
    let defaults = p.defaults;
    let modes: [(&str, &str); 3] = [
        ("Addressed", "Requests addressed to a Fiote"),
        ("Wake", "The phrase “Hey Fiote”"),
        ("Model", "The local speech check"),
    ];
    lince_controls::dropdown::dropdown(
        w,
        value,
        lince_controls::dropdown::DropdownDef {
            name: "Listens for",
            placeholder: modes[0].1,
        },
        move |_| modes.iter().map(|(_, n)| Arc::from(*n)).collect(),
        move |w| {
            let now = w.get(defaults);
            Some(modes.iter().position(|(m, _)| now["listen"] == *m).unwrap_or(0))
        },
        move |w, i| {
            let Some((mode, _)) = modes.get(i) else {
                return;
            };
            let mut now = w.peek(defaults).unwrap_or(Value::Null);
            if !now.is_object() {
                now = json!({});
            }
            now["listen"] = (*mode).into();
            w.set(defaults, now);
        },
    );
    note(
        w,
        s,
        "Examples that are not saved are discarded when you leave this page.",
    );
}

fn replies(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Spoken replies");
    let (on, flip) = (p.clone(), p.clone());
    switch(
        w,
        s,
        "Read replies aloud",
        move |w| {
            w.get(on.voice_changed);
            on.voice.borrow().automatic
        },
        move |w| {
            let mut st = flip.voice.borrow_mut();
            st.automatic = !st.automatic;
            drop(st);
            w.notify(flip.voice_changed.id);
        },
    );
    let (on, flip) = (p.clone(), p.clone());
    switch(
        w,
        s,
        "Mute spoken replies",
        move |w| {
            w.get(on.voice_changed);
            on.voice.borrow().muted
        },
        move |w| {
            flip.stop_voice(w, &flip.jobs.output);
            let mut st = flip.voice.borrow_mut();
            st.muted = !st.muted;
            drop(st);
            w.notify(flip.voice_changed.id);
        },
    );
    let panel = p.clone();
    let state = move |w: &mut World| row_state(&panel, w, "voice");
    let (get, import) = (p.clone(), p.clone());
    download(
        w,
        s,
        "English voice",
        state,
        move |w, step| match step {
            Step::Download => get.speech(
                w,
                json!({"Voice":{"request":{"Install":{"job":"","source":null}}}}),
            ),
            Step::Cancel => get.stop_voice(w, &get.jobs.setup),
            Step::Check => get.speech(w, json!({"Voice":{"request":"Inspect"}})),
        },
        move |w| import.pick(w, assistant::Pick::Voice),
    );
}

/// The local model that decides where a request goes when the person chooses Automatic
/// (Settings → Threads): which one, and its download row.
pub(super) fn decision(p: &Rc<Panel>, w: &mut World, parent: NodeIdx) {
    picks(p, w);
    let value = line(w, parent, "Local model");
    let models: [(&str, &str); 3] = [
        ("Laya", "Laya decision model"),
        ("EnglishNli", "Small English classifier"),
        ("Qwen", "Qwen local classifier"),
    ];
    let panel = p.clone();
    let chosen = p.clone();
    lince_controls::dropdown::dropdown(
        w,
        value,
        lince_controls::dropdown::DropdownDef {
            name: "Local model",
            placeholder: models[0].1,
        },
        move |_| models.iter().map(|(_, n)| Arc::from(*n)).collect(),
        move |w| {
            w.get(panel.voice_changed);
            let summary = panel.voice.borrow().summary.clone();
            Some(
                models
                    .iter()
                    .position(|(m, _)| summary["decision_selection"] == *m)
                    .unwrap_or(0),
            )
        },
        move |w, i| {
            if let Some((model, _)) = models.get(i) {
                chosen.speech(w, json!({"SelectDecision":{"model":model}}));
            }
        },
    );
    let panel = p.clone();
    let state = move |w: &mut World| row_state(&panel, w, "decision_model");
    let (get, import) = (p.clone(), p.clone());
    download(
        w,
        value,
        "Decision model",
        state,
        move |w, step| match step {
            Step::Download => get.speech(w, json!({"InstallDecision":{"job":"","source":null}})),
            Step::Cancel => get.stop_voice(w, &get.jobs.setup),
            Step::Check => get.speech(w, json!("Inspect")),
        },
        move |w| import.pick(w, assistant::Pick::Decision),
    );
    status_line(w, value, "Local model status", p.voice_status);
    if p.jobs.setup.get().is_none() {
        p.speech(w, json!("Inspect"));
    }
    let panel = p.clone();
    w.on_cleanup(move |w| {
        if let Some(id) = panel.jobs.setup.take() {
            panel.release_job(w, id);
        }
    });
}
