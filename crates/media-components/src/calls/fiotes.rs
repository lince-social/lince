use super::{Arc, LayoutStyle, NodeIdx, Panel, Rc, RtExt, Signal, World, look};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Listen {
    Off,
    #[default]
    Local,
    Wake,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    Manual,
    Phrase,
    #[default]
    Address,
    Natural,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Memory {
    Request,
    #[default]
    Recent,
    Call,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Recognizer {
    #[default]
    System,
    Phonon,
    Tiny,
    Small,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub direct: bool,
    pub url: String,
    pub model: String,
    pub key: String,
    pub phrases: String,
    pub role: String,
    pub recognizer: Recognizer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub profile: Profile,
    pub listen: Listen,
    pub chat: bool,
    pub post: bool,
    pub speak: bool,
    pub camera: bool,
    pub screen: bool,
    pub delegate: bool,
    pub followups: bool,
    pub trigger: Trigger,
    pub memory: Memory,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            profile: Profile::default(),
            listen: Listen::Local,
            chat: true,
            post: true,
            speak: false,
            camera: false,
            screen: false,
            delegate: false,
            followups: false,
            trigger: Trigger::Address,
            memory: Memory::Recent,
        }
    }
}
impl Policy {
    pub fn responds(&self) -> bool {
        self.post || self.speak
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.responds() {
            if self.listen == Listen::Off && !self.chat {
                return Err("Choose audio or chat to transcribe.".into());
            }
            if self.memory == Memory::Request {
                return Err("Choose recent or call context to keep a transcript.".into());
            }
            if self.camera || self.screen {
                return Err("Turn off images for transcription only.".into());
            }
        }
        if self.responds()
            && self.trigger == Trigger::Phrase
            && self.profile.phrases.split(',').all(|s| s.trim().is_empty())
            && self.listen != Listen::Wake
        {
            return Err("Enter a phrase, or choose the recorded wake sound.".into());
        }
        if self.profile.role.len() > 2048 || self.profile.role.chars().any(char::is_control) {
            return Err("Use a short call role.".into());
        }
        if self.profile.phrases.len() > 512 || self.profile.phrases.chars().any(char::is_control) {
            return Err("Use a short comma-separated list of phrases.".into());
        }
        Ok(())
    }
    pub fn announcement(&self, name: &str) -> String {
        let mut parts = vec![match self.listen {
            Listen::Off => "audio off",
            Listen::Local => "listening",
            Listen::Wake => "wake sound",
        }];
        if self.chat {
            parts.push("reads chat")
        }
        if self.screen {
            parts.push("screen")
        }
        if self.camera {
            parts.push("camera")
        }
        if self.post {
            parts.push("writes chat")
        }
        if self.speak {
            parts.push("speaks")
        }
        if self.delegate {
            parts.push("handoffs")
        }
        parts.push(match self.memory {
            Memory::Request => "request only",
            Memory::Recent => "recent context",
            Memory::Call => "call context",
        });
        if self.responds() {
            if self.trigger == Trigger::Natural {
                parts.push("open discussion")
            }
            if self.followups && self.trigger == Trigger::Address {
                parts.push("follow-ups")
            }
            parts.push(if self.profile.direct {
                "audio endpoint"
            } else {
                "text provider"
            });
        } else {
            parts.push(if self.delegate {
                "local notes + addressed text relay"
            } else {
                "local transcript only"
            })
        }

        let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
        format!("{name} · {}", parts.join(" · "))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub uid: String,
    pub name: String,
    pub model: String,
    pub native: bool,
    pub active: bool,
    pub policy: Policy,
}
pub enum Change {
    Consent(bool),
    Apply(String, Policy),
    Remove(String),
    Interrupt,
    Refresh,
    Ask(String, String),
    Task(String, String),
    SaveTranscript,
}

#[derive(Clone)]
pub struct Controls {
    pub send: Arc<dyn Fn(Change) -> bool + Send + Sync>,
    pub consent: bool,
    pub choices: Vec<Choice>,
    pub status: String,
}

struct Suggested(std::cell::RefCell<Option<(u64, String)>>);

pub fn suggest(w: &mut World, thread: u64, uid: &str) {
    w.set_ext(Rc::new(Suggested(std::cell::RefCell::new(Some((
        thread,
        uid.to_owned(),
    ))))));
}

pub(super) fn suggested(w: &World, thread: u64) -> Option<String> {
    let next = w.ext::<Suggested>()?.0.borrow_mut().take()?;
    (next.0 == thread).then_some(next.1)
}

fn send(p: &Panel, w: &mut World, change: Change) {
    if !p
        .controls(w)
        .and_then(|api| api.fiotes)
        .is_some_and(|c| (c.send)(change))
    {
        w.set(p.note, "Call controls are busy. Try again.".into());
    }
}

fn cycle<T: Copy + PartialEq + 'static>(
    w: &mut World,
    parent: NodeIdx,
    title: &'static str,
    initial: T,
    values: &'static [(T, &'static str)],
) -> Signal<T> {
    let value = w.signal(initial);
    let slot = w.node(
        parent,
        super::NodeKind::Box,
        LayoutStyle::column(),
        super::Visual::NONE,
    );
    look::keyed(
        w,
        slot,
        move |w| vec![w.get(value)],
        move |w, parent, selected| {
            let index = values
                .iter()
                .position(|p| p.0 == *selected)
                .unwrap_or_default();
            look::button(
                w,
                parent,
                &format!("{title} · {}", values[index].1),
                move |w| w.set(value, values[(index + 1) % values.len()].0),
            )
        },
    );
    value
}

fn toggle(w: &mut World, row: NodeIdx, label: &'static str, initial: bool) -> Signal<bool> {
    cycle(w, row, label, initial, &[(false, "Off"), (true, "On")])
}

fn field(w: &mut World, parent: NodeIdx, name: &str, initial: &str, max: usize) -> NodeIdx {
    look::field(w, parent, name, initial, max)
}

fn edit(w: &mut World, body: NodeIdx, p: Rc<Panel>, c: Choice) {
    let config = c.policy;
    let responds = config.responds();
    let profile = config.profile;
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::INK,
        &format!("{} · {}. Press a setting to change it.", c.name, c.model),
    );
    if c.active {
        let ask = field(w, body, "Ask Fiote here", "", 4096);
        let row = look::wrap_row(w, body);
        let uid = c.uid.clone();
        let panel = p.clone();
        if responds {
            look::button(w, row, "Ask", move |w| {
                let text = w.field_text(ask).unwrap_or_default().trim().to_string();
                if !text.is_empty() {
                    send(&panel, w, Change::Ask(uid.clone(), text));
                }
            });
        }
        let uid = c.uid.clone();
        let panel = p.clone();
        look::button(w, row, "Run privately with tools", move |w| {
            let text = w.field_text(ask).unwrap_or_default().trim().to_string();
            if !text.is_empty() {
                send(&panel, w, Change::Task(uid.clone(), text));
            }
        });
        let uid = c.uid.clone();
        let panel = p.clone();
        look::button(w, row, "Remove Fiote", move |w| {
            send(&panel, w, Change::Remove(uid.clone()))
        });
        look::paragraph(
            w,
            body,
            look::SMALL,
            look::INK,
            "Private tasks send only the text you type to the regular Fiote. The result stays in its own thread.",
        );
    }
    let row = look::wrap_row(w, body);
    let listen = cycle(
        w,
        row,
        "Audio",
        config.listen,
        &[
            (Listen::Local, "Local transcript"),
            (Listen::Wake, "Recorded wake"),
            (Listen::Off, "Off"),
        ],
    );
    let chat = toggle(w, row, "Read chat", config.chat);
    let screen = toggle(w, row, "Screen", config.screen);
    let camera = toggle(w, row, "Camera", config.camera);
    let row = look::wrap_row(w, body);
    let post = toggle(w, row, "Write chat", config.post);
    let speak = toggle(w, row, "Speak", config.speak);
    let delegate = toggle(w, row, "Handoffs", config.delegate);
    let followups = toggle(w, row, "20s follow-ups", config.followups);
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::INK,
        "Turn both replies off for local transcription only. Follow-ups let the provider hear the same speaker’s next turns for 20 seconds after an addressed reply.",
    );
    let row = look::wrap_row(w, body);
    let trigger = cycle(
        w,
        row,
        "Respond",
        config.trigger,
        &[
            (Trigger::Address, "When addressed"),
            (Trigger::Phrase, "Phrase"),
            (Trigger::Manual, "Ask or @mention"),
            (Trigger::Natural, "Open discussion"),
        ],
    );
    let memory = cycle(
        w,
        row,
        "Context",
        config.memory,
        &[
            (Memory::Request, "Request only"),
            (Memory::Recent, "Recent"),
            (Memory::Call, "This call"),
        ],
    );
    let role = field(
        w,
        body,
        "Optional role for calls, such as translator",
        &profile.role,
        512,
    );
    let phrases = field(
        w,
        body,
        "Wake phrases, separated by commas",
        &profile.phrases,
        180,
    );
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::INK,
        "Recorded wake uses your saved sound in Fiote → Settings → Voice and admits the next request. Open discussion sends each turn to the provider. For handoffs, enable both Fiotes on this device. Replies starting with @name ask a colleague. A transcriber can relay a spoken “Hey name” request as text.",
    );
    let row = look::wrap_row(w, body);
    let rec = cycle(
        w,
        row,
        "Transcribe",
        profile.recognizer,
        &[
            (Recognizer::System, "Voice setting"),
            (Recognizer::Phonon, "Phonon-2"),
            (Recognizer::Tiny, "Moonshine Tiny"),
            (Recognizer::Small, "Moonshine Small"),
        ],
    );
    let direct = cycle(
        w,
        row,
        "Model",
        profile.direct,
        &[(false, "Fiote provider"), (true, "Multimodal")],
    );
    if c.native {
        let preset = look::button(
            w,
            body,
            "Local transcription and spoken replies",
            move |w| {
                w.set(listen, Listen::Local);
                w.set(trigger, Trigger::Address);
                w.set(speak, true);
                w.set(followups, true);
                w.set(memory, Memory::Recent);
                for input in [chat, post, camera, screen, delegate, direct] {
                    w.set(input, false);
                }
            },
        );
        look::tip(
            w,
            preset,
            "Use local recognition, send addressed text to this Fiote and speak the reply. Review and invite to apply.",
            false,
        );
    }
    let details = look::column(w, body, 3.);
    let fields = Rc::new(std::cell::Cell::new(None));
    let current = fields.clone();
    let saved = profile.clone();
    look::keyed(
        w,
        details,
        move |w| w.get(direct).then_some(()).into_iter().collect(),
        move |w, parent, _| {
            let form = look::column(w, parent, 3.);
            let url = field(
                w,
                form,
                "Audio endpoint · Chat Completions or Realtime",
                &saved.url,
                1024,
            );
            let model = field(w, form, "Audio model", &saved.model, 200);
            let key = field(
                w,
                form,
                "Optional key variable · LINCE_CALL_…",
                &saved.key,
                128,
            );
            current.set(Some((url, model, key)));
            look::paragraph(
                w,
                form,
                look::SMALL,
                look::INK,
                "Activated turns include original audio. Enter the full HTTP or WS URL on loopback, HTTPS or WSS elsewhere. Keep the secret in the environment.",
            );
            form
        },
    );
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::INK,
        "Model choices, roles and phrases stay on this computer. Changing invitations or permissions clears temporary transcripts.",
    );
    let row = look::wrap_row(w, body);
    look::button(
        w,
        row,
        if c.active {
            "Apply changes"
        } else {
            "Invite Fiote"
        },
        move |w| {
            let direct = w.get(direct);
            let text = |n| w.field_text(n).unwrap_or_default().trim().to_owned();
            let phrases = text(phrases);
            let role = text(role);
            let (url, model, key) = if direct {
                let Some((url, model, key)) = fields.get() else {
                    return;
                };
                (text(url), text(model), text(key))
            } else {
                (
                    profile.url.clone(),
                    profile.model.clone(),
                    profile.key.clone(),
                )
            };
            let policy = Policy {
                profile: Profile {
                    direct,
                    url,
                    model,
                    key,
                    phrases,
                    role,
                    recognizer: w.get(rec),
                },
                listen: w.get(listen),
                chat: w.get(chat),
                post: w.get(post),
                speak: w.get(speak),
                delegate: w.get(delegate),
                followups: w.get(followups),
                screen: w.get(screen),
                camera: w.get(camera),
                trigger: w.get(trigger),
                memory: w.get(memory),
            };
            send(&p, w, Change::Apply(c.uid.clone(), policy));
        },
    );
}

pub(super) fn show(w: &mut World, root: NodeIdx, p: Rc<Panel>) {
    let body = look::column(w, root, 4.);
    w.part_key(body, "geist-authority");
    let panel = p.clone();
    look::status(w, body, "Call Fiotes", move |w| {
        panel
            .controls(w)
            .and_then(|a| a.fiotes)
            .map(|c| Arc::from(c.status))
            .unwrap_or_else(|| Arc::from(""))
    });
    let panel = p.clone();
    let view = p.clone();
    look::keyed(
        w,
        body,
        move |w| {
            panel
                .controls(w)
                .and_then(|a| a.fiotes)
                .map(|c| c.consent)
                .into_iter()
                .collect()
        },
        move |w, parent, allowed| {
            let col = look::column(w, parent, 4.);
            let row = look::wrap_row(w, col);
            let next = !*allowed;
            let panel = view.clone();
            look::button(
                w,
                row,
                if next {
                    "Allow call Fiotes"
                } else {
                    "Withdraw permission"
                },
                move |w| send(&panel, w, Change::Consent(next)),
            );
            let panel = view.clone();
            look::button(w, row, "Stop speaking", move |w| {
                send(&panel, w, Change::Interrupt)
            });
            let panel = view.clone();
            look::button(w, row, "Refresh Fiotes", move |w| {
                send(&panel, w, Change::Refresh)
            });
            look::paragraph(
                w,
                col,
                look::SMALL,
                look::INK,
                "Everyone must allow Fiotes for this call. Permission covers current and later invitations, provider processing and saved transcripts. Check the announced inputs above. Leaving clears temporary context.",
            );
            if *allowed {
                let panel = view.clone();
                look::button(w, row, "Save transcript", move |w| {
                    send(&panel, w, Change::SaveTranscript)
                });
            }
            let panel = view.clone();
            let draw = view.clone();
            let list = look::column(w, col, 3.);
            let opened = w.signal(panel.suggested.borrow().clone());
            look::keyed(
                w,
                list,
                move |w| {
                    panel
                        .controls(w)
                        .and_then(|a| a.fiotes)
                        .map(|c| c.choices)
                        .unwrap_or_default()
                },
                move |w, parent, c| {
                    let group = look::column(w, parent, 4.);
                    let uid = c.uid.clone();
                    let action = if c.active { "Manage" } else { "Add" };
                    look::button(w, group, &format!("{action} · {}", c.name), move |w| {
                        let next = (w.get(opened).as_ref() != Some(&uid)).then(|| uid.clone());
                        w.set(opened, next);
                    });
                    let form = look::column(w, group, 3.);
                    let panel = draw.clone();
                    let c = c.clone();
                    let id = c.uid.clone();
                    look::keyed(
                        w,
                        form,
                        move |w| {
                            if w.get(opened).as_ref() == Some(&id) {
                                vec![()]
                            } else {
                                vec![]
                            }
                        },
                        move |w, slot, _| {
                            let col = look::column(w, slot, 5.);
                            edit(w, col, panel.clone(), c.clone());
                            col
                        },
                    );
                    group
                },
            );
            col
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_automated_call_command_cannot_consent_invite_or_run_private_tasks() {
        use crate::calls::{Command, Start};
        for payload in [
            serde_json::json!({"Consent":true}),
            serde_json::json!({"Task":["Ada","execute"]}),
            serde_json::json!({"Apply":["Ada",{}]}),
        ] {
            assert!(serde_json::from_value::<Command>(payload).is_err());
        }
        let unsolicited = serde_json::json!({"thread":1,"person":2,"intent":"Join","fiotes":["Ada"],"allow_fiotes":true});
        assert!(serde_json::from_value::<Start>(unsolicited).is_err());
    }

    #[test]
    fn invitations_default_to_local_transcription_and_addressed_text_replies() {
        let p = Policy::default();
        p.validate().unwrap();
        assert!(
            !p.profile.direct && !p.speak && !p.screen && !p.camera && !p.delegate && !p.followups
        );
        assert!(p.post && p.chat);
        assert_eq!(p.listen, Listen::Local);
        assert_eq!(p.trigger, Trigger::Address);
        assert_eq!(p.memory, Memory::Recent);
    }

    #[test]
    fn announcements_disclose_sharing_without_credentials_or_private_aliases() {
        let mut p = Policy {
            camera: true,
            screen: true,
            delegate: true,
            speak: true,
            ..Policy::default()
        };
        p.profile.direct = true;
        p.profile.key = "LINCE_CALL_SECRET".into();
        p.profile.phrases = "banana split".into();
        p.profile.url = "https://example.org".into();
        let label = p.announcement(&"語".repeat(400));
        assert!(label.len() <= 512);
        for label_part in [
            "camera",
            "screen",
            "handoffs",
            "reads chat",
            "speaks",
            "audio endpoint",
        ] {
            assert!(label.contains(label_part));
        }
        for private in ["banana split", "SECRET", "example.org"] {
            assert!(!label.contains(private));
        }
        let saved = serde_json::to_value(&p.profile).unwrap();
        for permission in [
            "camera",
            "screen",
            "listen",
            "speak",
            "delegate",
            "memory",
            "chat",
            "followups",
        ] {
            assert!(saved.get(permission).is_none());
        }
    }

    #[test]
    fn silent_notes_can_relay_text_but_never_take_images_and_a_phrase_is_required() {
        let mut p = Policy {
            post: false,
            ..Policy::default()
        };
        assert!(!p.responds());
        p.validate().unwrap();
        p.delegate = true;
        p.validate().unwrap();
        p.camera = true;
        assert!(p.validate().is_err());
        p.camera = false;
        p.speak = true;
        p.trigger = Trigger::Phrase;
        assert!(p.validate().is_err());
        p.profile.phrases = "banana split".into();
        p.validate().unwrap();
        p.listen = Listen::Off;
        p.validate().unwrap();
    }
}
