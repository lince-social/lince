//! The view owns capture, enrollment and playback runs. Receipts and validated transcripts
//! are their only results in Content; PCM and local wake references stay in the Program.
//! Settings → Voice ([`mount`]) sets devices, dictation, Hey Fiote and spoken replies; listening
//! and dictating start and stop in the conversation (+ in a thread), never there.
use super::settings::parts::{
    Choice, Choices, Chosen, Step, action, action_named, buttons, combo, download,
    download_titled, field, guard,
    line, live_words, note, only_when, picker_following, secret, section, status as status_line,
    on_caption_line, toggle,
};
use super::*;
use lince_content::{bus::MutationId, reactive::Memo, world::ShellEvent};
use lince_media_components::speech as dictating;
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
    /// The devices were listed since Voice opened: opening Microphone or Speaker lists them once.
    scanned: bool,
    /// Wake examples recorded and not saved.
    examples: u8,
    /// The next folder chosen for a model is dictation's local model, not the decision model.
    speech_import: bool,
}
#[derive(Default)]
pub(super) struct Jobs {
    input: Cell<Option<MutationId>>,
    sample: Cell<Option<MutationId>>,
    listening: Cell<Option<MutationId>>,
    generation: Cell<u64>,
    output: Cell<Option<MutationId>>,
    setup: Cell<Option<MutationId>>,
    scopes: RefCell<BTreeMap<MutationId, lince_content::reactive::ScopeId>>,
}

// Keep the effect of a recording on its own completion handler. Forgetting
// a cancelled run drops that handler along with the operation.
#[derive(Clone, Copy)]
enum VoiceJob {
    Input,
    RecordExample,
    ClearExamples,
    Output,
    Setup,
    Inspect,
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
        self.stop_sample(w);
        {
            let mut st = self.voice.borrow_mut();
            st.examples = 0;
            st.scanned = false;
        }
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
    fn start_sample(self: &Rc<Self>, w: &mut World, op: Operation) {
        if self.jobs.input.get().is_some() || self.jobs.output.get().is_some() {
            w.set(
                self.voice_status,
                "Finish or stop the active voice operation first".into(),
            );
            return;
        }
        match self.queue_voice(w, op) {
            Ok(id) if self.jobs.scopes.borrow().contains_key(&id) => {
                self.jobs.sample.set(Some(id));
                w.notify(self.voice_changed.id);
            }
            Ok(_) => {}
            Err(message) => w.set(self.voice_status, message.into()),
        }
    }
    fn stop_sample(&self, w: &mut World) {
        if let Some(id) = self.jobs.sample.get() {
            self.stop_operation(w, id);
        }
    }
    fn stop_operation(&self, w: &mut World, id: MutationId) -> bool {
        for slot in [&self.jobs.input, &self.jobs.output] {
            if slot.get() == Some(id) {
                self.stop_voice(w, slot);
                return true;
            }
        }
        false
    }
    fn queue_voice(self: &Rc<Self>, w: &mut World, op: Operation) -> Result<MutationId, String> {
        let listening = matches!(op, Operation::Listen { .. });
        let read = matches!(op, Operation::Read { .. });
        let kind = match op {
            Operation::Example => VoiceJob::RecordExample,
            Operation::SaveExamples | Operation::Forget => VoiceJob::ClearExamples,
            Operation::Read { .. } => VoiceJob::Output,
            _ => VoiceJob::Input,
        };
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
        self.track(w, id, kind);
        Ok(id)
    }
    fn track(self: &Rc<Self>, w: &mut World, id: MutationId, kind: VoiceJob) {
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
                VoiceJob::Input | VoiceJob::RecordExample | VoiceJob::ClearExamples => {
                    &p.jobs.input
                }
                VoiceJob::Output => &p.jobs.output,
                VoiceJob::Setup | VoiceJob::Inspect => &p.jobs.setup,
            };
            if slot.get() != Some(id) {
                return;
            }
            slot.set(None);
            // Recorded examples, 0 of 3: one more after a recording, none after Save or Discard.
            if matches!(kind, VoiceJob::RecordExample | VoiceJob::ClearExamples)
                && matches!(state, RunState::Done(_))
            {
                let mut st = p.voice.borrow_mut();
                st.examples = if matches!(kind, VoiceJob::RecordExample) {
                    st.examples.saturating_add(1).min(8)
                } else {
                    0
                };
                drop(st);
                w.notify(p.voice_changed.id);
            }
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
                        // Opening a page asks quietly: only what a person asked for is said.
                        if !matches!(kind, VoiceJob::Inspect) {
                            w.set(p.voice_status, text(s, "detail").into());
                        }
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
        self.track(w, id, VoiceJob::Setup);
    }
    /// Asks what the speech models, the endpoint and the wake reference are, saying nothing
    /// unless it fails: a page that opens asks this.
    fn inspect_speech(self: &Rc<Self>, w: &mut World) {
        if self.jobs.setup.get().is_some() {
            return;
        }
        let id = w.run(Some(self.item), None, &format!("{SPEECH}{}", json!("Inspect")));
        self.jobs.setup.set(Some(id));
        self.track(w, id, VoiceJob::Inspect);
    }
    fn release_job(&self, w: &mut World, id: MutationId) {
        if self.jobs.sample.get() == Some(id) {
            self.jobs.sample.set(None);
            w.notify(self.voice_changed.id);
        }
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
                // Dictation's local model is a folder too: the page that asked says which.
                Some(assistant::Pick::Decision)
                    if std::mem::take(&mut panel.voice.borrow_mut().speech_import) =>
                {
                    panel.speech(w, json!({"InstallLocal":{"job":"","source":source}}))
                }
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
            panel.voice.borrow_mut().speech_import = false;
            w.set(panel.voice_status, reason.to_string().into());
        }
        _ => (),
    }));
}

/// Settings → Voice: devices, dictation, Hey Fiote and spoken replies, under the page's `top`
/// (its title and what it says). Nothing here starts listening or dictating; leaving discards
/// examples that were not saved.
pub(super) fn mount(p: &Rc<Panel>, w: &mut World, top: NodeIdx, body: NodeIdx) {
    guard(w, body);
    status_line(w, top, "Voice status", p.voice_status);
    p.sync_routing(w);
    picks(p, w);
    devices(p, w, body);
    dictation(p, w, body);
    wake(p, w, body);
    replies(p, w, body);
    p.inspect_speech(w);
    let panel = p.clone();
    w.on_cleanup(move |w| panel.leave_voice(w));
}

/// Microphone and Speaker: opening either lists the devices once, and its list fills in as they
/// are found. Both checks are explicit and stop when the page closes.
fn devices(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Devices");
    for output in [false, true] {
        let name = if output { "Speaker" } else { "Microphone" };
        let value = line(w, s, name);
        let choices: Choices = {
            let panel = p.clone();
            Rc::new(move |w: &mut World| {
                let scan = {
                    let mut st = panel.voice.borrow_mut();
                    !std::mem::replace(&mut st.scanned, true)
                };
                if scan {
                    panel.voice_job(w, Operation::Devices);
                }
                let st = panel.voice.borrow();
                let (devices, selected) = if output {
                    (&st.outputs, &st.speaker)
                } else {
                    (&st.inputs, &st.mic)
                };
                std::iter::once(Choice {
                    key: String::new(),
                    name: "System default".into(),
                    detail: String::new(),
                    current: selected.is_none(),
                })
                .chain(devices.iter().map(|d| Choice {
                    key: d.clone(),
                    name: d.clone(),
                    detail: String::new(),
                    current: selected.as_deref() == Some(d.as_str()),
                }))
                .collect()
            })
        };
        let chosen: Chosen = {
            let panel = p.clone();
            Rc::new(move |w: &mut World, c: &Choice| {
                let value = (!c.key.is_empty()).then(|| c.key.clone());
                let mut st = panel.voice.borrow_mut();
                if output {
                    st.speaker = value;
                } else {
                    st.mic = value;
                }
                drop(st);
                w.notify(panel.voice_changed.id);
            })
        };
        let (panel, follow) = (p.clone(), p.clone());
        picker_following(
            w,
            value,
            name,
            move |w| {
                w.get(panel.voice_changed);
                let st = panel.voice.borrow();
                let selected = if output { &st.speaker } else { &st.mic };
                Arc::from(selected.as_deref().unwrap_or("System default"))
            },
            choices,
            chosen,
            Rc::new(move |w: &mut World| w.get(follow.voice_changed)),
        );
    }
    let row = buttons(w, s);
    let panel = p.clone();
    action(w, row, "Check microphone (3 seconds)", move |w| {
        panel.start_sample(w, Operation::Check)
    });
    let panel = p.clone();
    action(w, row, "Test speaker", move |w| {
        panel.start_sample(
            w,
            Operation::Read {
                text: "This is Fiote. Your speaker is playing a test.".into(),
            },
        )
    });
    let panel = p.clone();
    let stop = action(w, row, "Stop test", move |w| panel.stop_sample(w));
    let panel = p.clone();
    only_when(w, stop, move |w| {
        w.get(panel.voice_changed);
        panel.jobs.sample.get().is_some()
    });
    note(
        w,
        s,
        "The microphone check shows the level and discards the audio. Test speaker reads a short phrase with the English voice.",
    );
}

/// Asks the dictation service to run on this computer or on the saved endpoint, or to save the
/// endpoint; says what it answered and asks for the page's state again.
fn dictate_setting(p: &Rc<Panel>, w: &mut World, said: Signal<Arc<str>>, op: dictating::Operation) {
    let id = lince_media_components::request(w, p.item, lince_media_components::Request::Speech(op));
    w.set(said, "Saving…".into());
    let panel = p.clone();
    w.on_run_end(id, move |w, state| {
        match state {
            RunState::Failed(e) => w.set(said, e.clone()),
            _ => {
                let answer = state
                    .reply()
                    .and_then(|r| r.get::<dictating::Answer>())
                    .map(|a| Arc::from(a.detail.as_str()));
                w.set(said, answer.unwrap_or_else(|| "".into()));
            }
        }
        w.forget_run(id);
        panel.inspect_speech(w);
    });
}

/// Dictation: on this computer, with the chosen model's download row, or a saved endpoint, with
/// its address, model, key and Allow cloud transcription. Dictating starts from + in a thread.
fn dictation(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Dictation");
    let panel = p.clone();
    let summary = w.memo(move |w| {
        w.get(panel.voice_changed);
        panel.voice.borrow().summary.clone()
    });
    let endpoint = w.memo(move |w| w.read(summary)["mode"] == "Endpoint");
    let said = w.signal(Arc::<str>::from(""));
    let value = line(w, s, "Runs");
    let panel = p.clone();
    combo(
        w,
        value,
        "Dictation runs",
        "On this computer",
        |_| vec!["On this computer".into(), "A saved endpoint".into()],
        move |w| Some(usize::from(w.read(endpoint))),
        move |w, i| dictate_setting(&panel, w, said, dictating::Operation::Mode(i == 1)),
    );
    // On this computer: which model, and its one download row; or the saved endpoint. Only the
    // one in use is drawn.
    let local = look::column(w, s, 8.);
    only_when(w, local, move |w| !w.read(endpoint));
    let panel = p.clone();
    w.effect(move |w| {
        if w.read(endpoint) {
            return;
        }
        w.untrack(|w| on_this_computer(&panel, w, local, summary));
    });
    let remote = look::column(w, s, 8.);
    only_when(w, remote, move |w| w.read(endpoint));
    let panel = p.clone();
    w.effect(move |w| {
        if !w.read(endpoint) {
            return;
        }
        w.untrack(|w| saved_endpoint(&panel, w, remote, summary, said));
    });
    status_line(w, s, "Dictation status", said);
}

/// Dictation on this computer: which model, and its one download row.
fn on_this_computer(p: &Rc<Panel>, w: &mut World, local: NodeIdx, summary: Memo<Value>) {
    let value = line(w, local, "Model");
    const MODELS: [(&str, &str); 3] = [
        ("Phonon", "Phonon-2"),
        ("MoonshineTiny", "Moonshine Tiny"),
        ("MoonshineSmall", "Moonshine Small"),
    ];
    let chosen = p.clone();
    combo(
        w,
        value,
        "Speech model",
        MODELS[0].1,
        |_| MODELS.iter().map(|(_, n)| Arc::from(*n)).collect(),
        move |w| {
            let now = w.read(summary);
            Some(
                MODELS
                    .iter()
                    .position(|(m, _)| now["local_selection"] == *m)
                    .unwrap_or(0),
            )
        },
        move |w, i| {
            if let Some((model, _)) = MODELS.get(i) {
                chosen.speech(w, json!({"SelectLocal":{"model":model}}));
            }
        },
    );
    let panel = p.clone();
    let state = move |w: &mut World| row_state(&panel, w, "local");
    let (get, import) = (p.clone(), p.clone());
    download_titled(
        w,
        value,
        "Speech model",
        move |w| {
            let now = w.read(summary);
            let name = MODELS
                .iter()
                .find(|(m, _)| now["local_selection"] == *m)
                .map_or(MODELS[0].1, |(_, n)| *n);
            Arc::from(name)
        },
        state,
        move |w, step| match step {
            Step::Download => get.speech(w, json!({"InstallLocal":{"job":"","source":null}})),
            Step::Cancel => get.stop_voice(w, &get.jobs.setup),
            Step::Check => get.speech(w, json!("Inspect")),
        },
        move |w| {
            import.voice.borrow_mut().speech_import = true;
            import.pick(w, assistant::Pick::Decision)
        },
    );
}

/// Dictation with a saved endpoint: its address, model and key, and Allow cloud transcription,
/// because audio leaves this computer.
fn saved_endpoint(
    p: &Rc<Panel>,
    w: &mut World,
    remote: NodeIdx,
    summary: Memo<Value>,
    said: Signal<Arc<str>>,
) {
    let saved = w.memo(move |w| w.read(summary)["endpoint"].clone());
    let value = line(w, remote, "Address");
    let url = field(w, value, "Transcription endpoint address", "", 2048);
    let value = line(w, remote, "Model");
    let model = field(w, value, "Transcription endpoint model", "", 256);
    let value = line(w, remote, "Key");
    let key = secret(w, value, "Transcription endpoint key");
    let cloud = w.signal(false);
    let keyed = w.signal(false);
    // What is saved fills the form whenever it changes.
    w.effect(move |w| {
        let now = w.read(saved);
        w.untrack(|w| {
            w.set_field_text(url, text(&now, "url"));
            w.set_field_text(model, text(&now, "model"));
            w.set(cloud, now["allow_cloud"] == true);
            w.set(keyed, now["requires_key"] == true);
        });
    });
    toggle(
        w,
        remote,
        "Allow cloud transcription",
        move |w| w.get(cloud),
        move |w| {
            let now = w.peek(cloud).unwrap_or(false);
            w.set(cloud, !now);
        },
    );
    toggle(
        w,
        remote,
        "Endpoint needs a key",
        move |w| w.get(keyed),
        move |w| {
            let now = w.peek(keyed).unwrap_or(false);
            w.set(keyed, !now);
        },
    );
    let row = buttons(w, remote);
    let panel = p.clone();
    action(w, row, "Save endpoint", move |w| {
        let settings = dictating::Endpoint {
            url: look::field_text(w, url),
            model: look::field_text(w, model),
            allow_cloud: w.peek(cloud).unwrap_or(false),
            requires_key: w.peek(keyed).unwrap_or(false),
        };
        let typed = look::field_text(w, key);
        let token = if typed.is_empty() {
            None
        } else {
            let Some(id) = w
                .ext::<dictating::Credential>()
                .and_then(|host| (host.0)(typed))
            else {
                w.set(said, "The key could not be kept. Try again.".into());
                return;
            };
            w.set_field_text(key, "");
            Some(id)
        };
        dictate_setting(&panel, w, said, dictating::Operation::Configure(settings, token));
    });
    note(
        w,
        remote,
        "Leave the key empty to keep the saved one. Audio leaves this computer for the endpoint.",
    );
}

/// Hey Fiote: recorded examples, 0 of 3, with Record, Save and Discard; a reference to import,
/// check or clear; and what listening waits for.
fn wake(p: &Rc<Panel>, w: &mut World, body: NodeIdx) {
    let s = section(w, body, "Wake phrase");
    note(
        w,
        s,
        "Record the same short phrase three times, then save it. Try “Hey Fiote” or “banana split”.",
    );
    // Each value: its words on the caption's line, its buttons under them, so the buttons of
    // both lines start at one edge.
    let value = line(w, s, "Examples");
    let row = on_caption_line(w, value);
    let panel = p.clone();
    live_words(w, row, look::BODY, look::INK, move |w| {
        w.get(panel.voice_changed);
        let n = panel.voice.borrow().examples;
        format!("{n} of 3 recorded").into()
    });
    let acts = buttons(w, value);
    let panel = p.clone();
    let recorded = w.memo(move |w| {
        w.get(panel.voice_changed);
        panel.voice.borrow().examples > 0
    });
    for (label, name, op) in [
        ("Record", "Record wake example", Operation::Example),
        ("Save", "Save wake examples", Operation::SaveExamples),
        ("Discard", "Discard wake examples", Operation::Forget),
    ] {
        let panel = p.clone();
        let saving = !matches!(op, Operation::Example);
        let b = action_named(w, acts, label, name, move |w| {
            panel.voice_job(w, op.clone())
        });
        // Save and Discard once something is recorded.
        if saving {
            only_when(w, b, move |w| w.read(recorded));
        }
    }
    let value = line(w, s, "Reference");
    let row = on_caption_line(w, value);
    let panel = p.clone();
    live_words(w, row, look::BODY, look::INK, move |w| {
        w.get(panel.voice_changed);
        let has = panel.voice.borrow().summary["has_wake_profile"] == true;
        Arc::from(if has { "Set" } else { "None yet" })
    });
    let acts = buttons(w, value);
    let panel = p.clone();
    action_named(w, acts, "Import", "Import wake reference", move |w| {
        panel.pick(w, assistant::Pick::Wake(None))
    });
    let panel = p.clone();
    action_named(w, acts, "Check", "Check wake reference", move |w| {
        panel.speech(w, json!("Inspect"))
    });
    let panel = p.clone();
    action_named(w, acts, "Clear", "Clear wake reference", move |w| {
        panel.speech(w, json!({"ConfigureWake":{"profile":null}}))
    });
    let value = line(w, s, "Listens for");
    let defaults = p.defaults;
    let modes: [(&str, &str); 3] = [
        ("Addressed", "Requests addressed to a Fiote"),
        ("Wake", "Your recorded phrase"),
        ("Model", "The local speech check"),
    ];
    combo(
        w,
        value,
        "Listens for",
        modes[0].1,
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
    toggle(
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
    toggle(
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
    combo(
        w,
        value,
        "Local model",
        models[0].1,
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
        move |w| {
            import.voice.borrow_mut().speech_import = false;
            import.pick(w, assistant::Pick::Decision)
        },
    );
    status_line(w, value, "Local model status", p.voice_status);
    p.inspect_speech(w);
    let panel = p.clone();
    w.on_cleanup(move |w| {
        if let Some(id) = panel.jobs.setup.take() {
            panel.release_job(w, id);
        }
    });
}
