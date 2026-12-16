use super::{Finish, Request, request};
use lince_component_hosts::InsertTranscript;
use lince_content::{
    bus::MutationId,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, Role, Semantics},
    runs::RunState,
    style::{LayoutStyle, Sizing},
    vocab::{FileMode, FileScope, ItemId},
    world::{ShellEvent, World},
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc, sync::Arc};

#[derive(Clone, PartialEq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub url: String,
    pub model: String,
    pub allow_cloud: bool,
    pub requires_key: bool,
}

#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    Inspect,
    Inputs,
    Mode(bool),
    Select(String),
    Install(Option<String>),
    Configure(Endpoint, Option<String>),
    Dictate {
        microphone: Option<String>,
        endpoint: Option<Endpoint>,
    },
}

pub struct Answer {
    pub detail: String,
    pub endpoint: Option<Endpoint>,
    pub uses_endpoint: bool,
    pub transcript: Option<String>,
}
pub struct Inputs(pub Vec<String>);

/// Moves a credential to the program by a short-lived, one-use reference.
pub struct Credential(pub Rc<dyn Fn(String) -> Option<String>>);

struct Form {
    item: ItemId,
    run: Signal<Option<MutationId>>,
    note: Signal<Arc<str>>,
    text: Signal<Arc<str>>,
    mics: Signal<Vec<String>>,
    mic: Signal<Option<String>>,
    mode: Signal<bool>,
    cloud: Signal<bool>,
    requires_key: Signal<bool>,
    url: NodeIdx,
    model: NodeIdx,
    key: NodeIdx,
}
impl Form {
    fn fields(&self, w: &mut World) -> Endpoint {
        Endpoint {
            url: look::field_text(w, self.url).trim().into(),
            model: look::field_text(w, self.model).trim().into(),
            allow_cloud: w.get(self.cloud),
            requires_key: w.get(self.requires_key),
        }
    }
    fn send(self: &Rc<Self>, w: &mut World, op: Operation) {
        if w.get(self.run).is_some() {
            return w.set(
                self.note,
                "Finish the current speech operation first".into(),
            );
        }
        let id = request(w, self.item, Request::Speech(op));
        w.set(self.run, Some(id));
        w.set(self.note, "Waiting for speech service…".into());
        let form = self.clone();
        w.on_run_end(id, move |w, state| {
            w.set(form.run, None);
            if let Some(answer) = state.reply().and_then(|r| r.get::<Answer>()) {
                w.set(form.note, answer.detail.as_str().into());
                if let Some(text) = &answer.transcript {
                    w.set(form.text, text.as_str().into());
                } else {
                    w.set(form.mode, answer.uses_endpoint);
                    if let Some(endpoint) = &answer.endpoint {
                        w.set_field_text(form.url, &endpoint.url);
                        w.set_field_text(form.model, &endpoint.model);
                        w.set(form.cloud, endpoint.allow_cloud);
                        w.set(form.requires_key, endpoint.requires_key);
                    }
                }
            } else if let Some(inputs) = state.reply().and_then(|r| r.get::<Inputs>()) {
                w.set(form.mics, inputs.0.clone());
                w.set(form.note, "Choose a microphone".into());
            } else {
                w.set(
                    form.note,
                    match state {
                        RunState::Failed(e) => e.clone(),
                        _ => "Dictation cancelled".into(),
                    },
                );
            }
            w.forget_run(id);
        });
    }
}

pub fn controls(w: &mut World, item: ItemId, parent: NodeIdx, insert: InsertTranscript) {
    let root = look::column(w, parent, 4.);
    w.part_key(root, "geist-authority");
    let row = look::row(w, root, 4.);
    let expanded = w.signal(false);
    let settings = look::column(w, root, 4.);
    let field = |w: &mut World, name: &str| {
        look::input(
            w,
            settings,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            name,
            "",
            8192,
        )
    };
    let url = field(w, "Transcription endpoint URL");
    let model = field(w, "Transcription model");
    let key = field(w, "Transcription endpoint key");
    if let Some(f) = w.fields.get_mut(&key) {
        f.field.secret = true;
    }
    w.semantics(
        key,
        Semantics {
            role: Role::TextInput,
            name: Some("Transcription endpoint key".into()),
            secret: true,
            ..Default::default()
        },
    );
    let form = Rc::new(Form {
        item,
        run: w.signal(None),
        note: w.signal("Dictation inserts editable text".into()),
        text: w.signal("".into()),
        mics: w.signal(Vec::new()),
        mic: w.signal(None),
        mode: w.signal(false),
        cloud: w.signal(false),
        requires_key: w.signal(false),
        url,
        model,
        key,
    });
    let f = form.clone();
    crate::mounted::register(w, item, "speech", move |w, op:&Request, apply| {
        let Request::Speech(operation) = op else { return Err("Choose a speech operation".into()) };
        if w.peek(f.run) != Some(None) { return Err("Finish the current speech operation".into()); }
        let mode = w.peek(f.mode).ok_or("Speech form closed")?;
        let mic = w.peek(f.mic).flatten();
        if let Operation::Dictate {microphone, endpoint} = operation {
            if microphone.is_none() || microphone != &mic || endpoint != &mode.then(|| f.fields(w))
                || !w.peek(f.mics).is_some_and(|m| mic.as_ref().is_some_and(|n| m.contains(n))) {
                return Err("Choose a listed microphone and inspect the exact endpoint first".into());
            }
        }
        if apply { f.send(w,operation.clone()); }
        Ok(serde_json::json!([mode, mic]))
    });
    let f = form.clone();
    look::button(w, row, "Dictate", move |w| {
        let microphone = w.get(f.mic);
        let endpoint = w.get(f.mode).then(|| f.fields(w));
        f.send(
            w,
            Operation::Dictate {
                microphone,
                endpoint,
            },
        );
    });
    let run = form.run;
    look::button(w, row, "Stop and transcribe", move |w| {
        if let Some(id) = w.get(run)
            && let Some(state) = w.run_state(id)
            && let Some(finish) = state
                .progress()
                .and_then(|p| p.partial.as_ref())
                .and_then(|r| r.get::<Finish>())
        {
            (finish.0)();
        }
    });
    look::button(w, row, "Cancel", move |w| {
        if let Some(id) = w.get(run) {
            w.stop(id);
        }
    });
    let f = form.clone();
    look::button(w, row, "Speech settings", move |w| {
        let opened = !w.get(expanded);
        w.set(expanded, opened);
        if opened {
            f.send(w, Operation::Inspect);
        }
    });
    let f = form.clone();
    look::button(w, root, "Insert recognized text", move |w| {
        let text = w.get(f.text);
        if text.is_empty() {
            return;
        }
        match insert(w, &text) {
            Ok(()) => {
                w.set(f.text, "".into());
                w.set(f.note, "Transcript added to your draft".into());
            }
            Err(e) => w.set(f.note, e),
        }
    });
    let text = form.text;
    look::status(w, root, "Recognized text", move |w| w.get(text));
    let note = form.note;
    look::status(w, root, "Dictation status", move |w| {
        w.get(run)
            .and_then(|id| w.run_state(id))
            .and_then(|s| s.progress()?.note.clone())
            .unwrap_or_else(|| w.get(note))
    });
    for (label, op) in [
        ("Local English speech", Operation::Mode(false)),
        ("Saved endpoint", Operation::Mode(true)),
        ("Moonshine Tiny", Operation::Select("MoonshineTiny".into())),
        (
            "Moonshine Small",
            Operation::Select("MoonshineSmall".into()),
        ),
        ("Phonon-2", Operation::Select("Phonon".into())),
        ("Download model", Operation::Install(None)),
        ("List microphones", Operation::Inputs),
    ] {
        let f = form.clone();
        look::button(w, settings, label, move |w| f.send(w, op.clone()));
    }
    let choosing = Rc::new(Cell::new(false));
    let picked = choosing.clone();
    let f = form.clone();
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted {
            item: owner,
            grants,
        } if *owner == item && picked.replace(false) => {
            if let Some(g) = grants.first() {
                f.send(w, Operation::Install(Some(g.source.to_string())));
            }
        }
        ShellEvent::FileRefused { item: owner, .. } if *owner == item => picked.set(false),
        _ => {}
    }));
    for (name, scope) in [
        ("Import model folder", FileScope::Folder),
        ("Import model archive", FileScope::File),
    ] {
        let choosing = choosing.clone();
        look::button(w, settings, name, move |w| {
            choosing.set(true);
            w.pick_file(item, FileMode::Read, scope, false);
        });
    }
    for (signal, label) in [
        (form.cloud, "Allow cloud transcription"),
        (form.requires_key, "Endpoint requires key"),
    ] {
        look::toggle(
            w,
            settings,
            move |w| format!("{label} · {}", if w.get(signal) { "On" } else { "Off" }).into(),
            move |w| {
                let old = w.get(signal);
                w.set(signal, !old);
            },
        );
    }
    let f = form.clone();
    look::button(w, settings, "Save transcription endpoint", move |w| {
        let endpoint = f.fields(w);
        let secret = look::field_text(w, f.key);
        let token = if secret.is_empty() {
            None
        } else {
            let Some(id) = w.ext::<Credential>().and_then(|host| (host.0)(secret)) else {
                return w.set(f.note, "Credential service is busy".into());
            };
            w.set_field_text(f.key, "");
            Some(id)
        };
        f.send(w, Operation::Configure(endpoint, token));
    });
    let mic = form.mic;
    let mics = form.mics;
    let list = look::column(w, settings, 2.);
    look::status(w, list, "Microphone", move |w| {
        format!(
            "Microphone · {}",
            w.get(mic).as_deref().unwrap_or("system default")
        )
        .into()
    });
    look::button(w, list, "System default", move |w| w.set(mic, None));
    look::keyed(
        w,
        list,
        move |w| w.get(mics),
        move |w, parent, name: &String| {
            let choice = name.clone();
            look::button(w, parent, name, move |w| w.set(mic, Some(choice.clone())))
        },
    );
    w.effect(move |w| {
        let show = w.get(expanded);
        w.rows.detach(settings);
        if show {
            w.rows.append(root, settings);
        }
        w.rows.mark(root, lince_content::rows::dirty::PLACE);
    });
    w.on_cleanup(move |w| {
        if let Some(id) = w.peek(run).flatten() {
            w.forget_run(id);
        }
    });
}
