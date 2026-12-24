//! A local Fiote is a named guest of this device. All grants are call-local.
//! The call coordinator distributes the names, modalities and device consent.
//! The media worker never waits for speech recognition or a provider.
mod capture;
mod dialogue;

use super::{Joined, Media, Operation, Session, Snapshot, Tracks, VideoFrame, key, own, send};
use cell::{
    fiote::Host,
    fiote_communication::{call::Endpoint, speech::recognition::ModelId},
};
use lince_media_components::calls::fiotes::{
    Change, Choice, Controls, Listen, Policy, Profile, Recognizer, Trigger,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

type Pictures = Arc<Mutex<BTreeMap<String, (Instant, VideoFrame)>>>;
type People = BTreeMap<String, String>;

enum Input {
    Speech {
        id: String,
        speaker: String,
        samples: Vec<f32>,
        wake: bool,
    },
    Chat {
        speaker: String,
        text: String,
    },
    Ask(String, String),
    Save,
}
enum Output {
    Note(String),
    Audio(u64, Vec<i16>),
    Interrupt,
}
struct Live {
    people: People,
    input: mpsc::Sender<Input>,
    output: mpsc::Receiver<Output>,
    stop: watch::Sender<u64>,
    jobs: Vec<JoinHandle<()>>,
    pictures: Pictures,
    camera: bool,
    screen: bool,
    visible: BTreeMap<String, Option<engine::calls::WindowShare>>,
}
impl Drop for Live {
    fn drop(&mut self) {
        self.stop.send_modify(|n| *n += 1);
        for job in &self.jobs {
            job.abort();
        }
    }
}

pub(super) struct Room {
    pub(super) controls: Controls,
    pub(super) revision: u64,
    epoch: u64,
    host: Arc<Host>,
    speech: Option<Arc<cell::speech::Host>>,
    changes: mpsc::Receiver<Change>,
    live: Option<Live>,
}

fn model(p: &Profile) -> Option<ModelId> {
    match p.recognizer {
        Recognizer::System => None,
        Recognizer::Tiny => Some(ModelId::MoonshineTiny),
        Recognizer::Small => Some(ModelId::MoonshineSmall),
        Recognizer::Phonon => Some(ModelId::Phonon),
    }
}

fn endpoint(p: &Profile) -> Endpoint {
    Endpoint {
        address: p.url.clone(),
        model: p.model.clone(),
        key_variable: p.key.clone(),
    }
}

fn requires_recognition(p: &Policy) -> bool {
    p.listen != Listen::Off
        && (!p.responds()
            || !p.profile.direct
            || (p.listen == Listen::Local && p.trigger != Trigger::Natural))
}

fn permitted(snapshot: &Snapshot) -> bool {
    !snapshot.participants.is_empty()
        && snapshot
            .participants
            .iter()
            .all(|member| member.tracks.allow_fiotes)
}

impl Room {
    pub(super) async fn new(cell: &cell::CellRuntime, joined: Option<&Joined>) -> Option<Self> {
        joined?;
        let host = cell.fiote.clone()?;
        let (tx, changes) = mpsc::channel(16);
        let mut room = Self {
            controls: Controls {
                send: Arc::new(move |c| tx.try_send(c).is_ok()),
                consent: false,
                choices: vec![],
                status: "No Fiotes in this call.".into(),
            },
            epoch: host.call_epoch(),
            host,
            speech: cell.speech.clone(),
            revision: 0,
            changes,
            live: None,
        };
        if let Err(e) = room.refresh().await {
            room.note(e);
        }
        Some(room)
    }

    async fn refresh(&mut self) -> Result<(), String> {
        let mut entries = vec![];
        for (uid, name, model, native) in self.host.call_choices().await? {
            if let Some(c) = self
                .controls
                .choices
                .iter()
                .find(|c| c.active && c.uid == uid)
            {
                entries.push(c.clone());
            } else {
                let data = self.host.call_preferences(&uid, None).await?;
                let profile: Profile = serde_json::from_value(data).unwrap_or_default();
                entries.push(Choice {
                    uid,
                    name,
                    model,
                    native,
                    active: false,
                    policy: Policy {
                        post: native || profile.direct,
                        profile,
                        ..Policy::default()
                    },
                });
            }
        }
        self.controls.choices = entries;
        self.revision += 1;
        Ok(())
    }

    fn note(&mut self, text: String) {
        if self.controls.status != text {
            self.controls.status = text;
            self.revision += 1;
        }
    }

    fn change_live(&mut self, s: &Session) -> Result<(), String> {
        if self.live.take().is_some() {
            // Attempt both even if the other stream is shutting down.
            let playback = send(s, Media::Interrupt);
            let monitor = send(s, Media::Monitor(None));
            playback?;
            monitor?;
        }
        Ok(())
    }

    fn check(&self, policy: &Policy) -> Result<(), String> {
        policy.validate()?;
        if policy.profile.direct
            && (policy.responds()
                || !policy.profile.key.is_empty()
                || !policy.profile.url.is_empty())
        {
            endpoint(&policy.profile).validate()?;
        }
        if requires_recognition(policy) {
            self.speech
                .as_ref()
                .ok_or("Local speech is unavailable.")?
                .call_recognizer(model(&policy.profile))?;
        }
        if policy.listen == Listen::Wake
            && self.speech.as_ref().and_then(|h| h.call_wake()).is_none()
        {
            return Err("Record your wake sound in Fiote → Settings → Voice.".into());
        }
        Ok(())
    }

    async fn change(&mut self, c: Change, s: &Session) -> Result<bool, String> {
        match c {
            Change::Consent(yes) => self.controls.consent = yes,
            Change::Apply(uid, policy) => {
                self.check(&policy)?;
                self.host.check_call_agent(&uid).await?;
                if policy.responds()
                    && !policy.profile.direct
                    && self
                        .controls
                        .choices
                        .iter()
                        .any(|c| c.uid == uid && !c.native)
                {
                    return Err("Choose Multimodal, set up a Fiote provider or turn replies off for local notes.".into());
                }
                if self
                    .controls
                    .choices
                    .iter()
                    .filter(|c| c.active && c.uid != uid)
                    .count()
                    >= 6
                {
                    return Err("This device already hosts six Fiotes.".into());
                }
                let choice = self
                    .controls
                    .choices
                    .iter_mut()
                    .find(|c| c.uid == uid)
                    .ok_or("Refresh Fiotes first.")?;
                let data = serde_json::to_value(&policy.profile).map_err(|e| e.to_string())?;
                self.host.call_preferences(&uid, Some(data)).await?;
                choice.policy = policy;
                choice.active = true;
            }
            Change::Remove(uid) => {
                if let Some(c) = self.controls.choices.iter_mut().find(|c| c.uid == uid) {
                    c.active = false;
                }
            }
            Change::Refresh => {
                let was_active = self.controls.choices.iter().filter(|c| c.active).count();
                self.refresh().await?;
                return Ok(was_active != self.controls.choices.iter().filter(|c| c.active).count());
            }
            Change::Interrupt => {
                if let Some(live) = &self.live {
                    live.stop.send_modify(|n| *n += 1);
                }
                send(s, Media::Interrupt)?;
                self.note("Stopped the current reply.".into());
                return Ok(false);
            }
            Change::Task(uid, text) => {
                if !self
                    .controls
                    .choices
                    .iter()
                    .any(|c| c.uid == uid && c.active)
                {
                    return Err("Choose a participating Fiote.".into());
                }
                let thread = self.host.call_task(uid, text).await?;
                self.note(format!("Private task sent · {thread}"));
                return Ok(false);
            }
            change => {
                let live = self
                    .live
                    .as_ref()
                    .ok_or("Wait for everyone to allow call Fiotes.")?;
                let request = match change {
                    Change::Ask(uid, text) => Input::Ask(uid, text),
                    Change::SaveTranscript => Input::Save,
                    _ => unreachable!(),
                };
                live.input
                    .try_send(request)
                    .map_err(|_| "Call Fiotes are busy.")?;
                return Ok(false);
            }
        }
        self.revision += 1;
        Ok(true)
    }

    pub(super) async fn update(
        &mut self,
        s: &Session,
        j: &Joined,
        snapshot: &mut Snapshot,
        tracks: &mut Tracks,
    ) -> Result<(), String> {
        // Withdraw before processing a queued request (including an explicit
        // transcript save), even when reannouncing the local tracks takes time.
        if self.live.is_some() && !permitted(snapshot) {
            self.change_live(s)?;
            self.note(
                "Paused · Everyone must allow call Fiotes. Temporary context cleared.".into(),
            );
        }
        let mut change = false;
        if self.epoch != self.host.call_epoch() {
            self.epoch = self.host.call_epoch();
            self.controls.consent = false;
            for c in &mut self.controls.choices {
                c.active = false;
            }
            while self.changes.try_recv().is_ok() {}
            self.revision += 1;
            change = true;
        } else if let Ok(c) = self.changes.try_recv() {
            match self.change(c, s).await {
                Ok(changed) => change = changed,
                Err(e) => self.note(e),
            }
        }
        let active: Vec<_> = self
            .controls
            .choices
            .iter()
            .filter(|c| c.active)
            .cloned()
            .collect();
        let labels: Vec<_> = active
            .iter()
            .map(|c| c.policy.announcement(&c.name))
            .collect();
        if change || tracks.fiotes != labels || tracks.allow_fiotes != self.controls.consent {
            self.change_live(s)?;
            tracks.fiotes = labels;
            tracks.allow_fiotes = self.controls.consent;
            *snapshot =
                j.me.act(Operation::Tracks {
                    call: j.call.clone(),
                    tracks: tracks.clone(),
                })
                .await?;
            self.note(if active.is_empty() {
                "No local Fiotes in this call.".into()
            } else {
                "Waiting for everyone to allow call Fiotes.".into()
            });
        }
        let me = own(snapshot, &j.me).ok_or("Call membership lost.")?;
        if active.is_empty()
            || !self.controls.consent
            || !permitted(snapshot)
            || me.tracks.fiotes != tracks.fiotes
        {
            if self.live.is_some() {
                self.change_live(s)?;
                self.note(
                    "Paused · Everyone must allow call Fiotes. Temporary context cleared.".into(),
                );
            }
            return Ok(());
        }
        let people: People = snapshot
            .participants
            .iter()
            .map(|m| {
                (
                    if m.identity == me.identity {
                        "local".to_owned()
                    } else {
                        key(&m.identity)
                    },
                    m.name.clone(),
                )
            })
            .collect();
        if self.live.as_ref().is_some_and(|l| l.people != people) {
            self.change_live(s)?;
        }
        if self.live.is_none() {
            let mut chat_authors = People::new();
            for person in &snapshot.participants {
                chat_authors.insert(person.identity.person.clone(), person.name.clone());
                chat_authors.insert(person.identity.organ.clone(), person.organ_name.clone());
            }
            chat_authors.insert("local".into(), me.name.clone());
            self.live = Some(Live::start(
                s,
                people,
                active,
                self.host.clone(),
                self.speech.clone(),
                j.me.thread.clone(),
                chat_authors,
            )?);
            self.note("Call Fiotes active · temporary context starts now.".into());
        }
        let mut notes = Vec::new();
        if let Some(live) = &mut self.live {
            if live.screen || live.camera {
                let mut visible = BTreeMap::new();
                for participant in &snapshot.participants {
                    let (who, media) = if participant.identity == me.identity {
                        ("local".to_string(), &*tracks)
                    } else {
                        (key(&participant.identity), &participant.tracks)
                    };
                    if media.screen && live.screen {
                        visible.insert(format!("{who}/screen"), media.window.clone());
                    }
                    if media.camera && live.camera {
                        visible.insert(format!("{who}/camera"), None);
                    }
                }
                // A window can be replaced without turning off the screen track.
                // Cancel any pending encoding/reply before accepting its new frames.
                let withdrawn = live
                    .visible
                    .iter()
                    .any(|(tile, source)| visible.get(tile) != Some(source));
                if withdrawn {
                    live.stop.send_modify(|n| *n += 1);
                }
                {
                    let mut frames = live
                        .pictures
                        .lock()
                        .map_err(|_| "Call images unavailable.")?;
                    frames.retain(|tile, (at, _)| {
                        visible.contains_key(tile)
                            && live.visible.get(tile) == visible.get(tile)
                            && at.elapsed() < Duration::from_secs(2)
                    });
                }
                live.visible = visible;
                if withdrawn {
                    send(s, Media::Interrupt)?;
                }
            }
            for _ in 0..64 {
                match live.output.try_recv() {
                    Ok(Output::Audio(id, pcm)) if id == *live.stop.borrow() => {
                        send(s, Media::Speak(pcm))?
                    }
                    Ok(Output::Audio(..)) => {}
                    Ok(Output::Note(n)) => notes.push(n),
                    Ok(Output::Interrupt) => send(s, Media::Interrupt)?,
                    Err(_) => break,
                }
            }
        }
        for note in notes {
            self.note(note);
        }
        Ok(())
    }

    pub(super) fn picture(&mut self, key: &str, frame: &VideoFrame) {
        if let Some(live) = &self.live
            && live.visible.contains_key(key)
            && let Ok(mut frames) = live.pictures.try_lock()
        {
            let now = Instant::now();
            if frames
                .get(key)
                .is_none_or(|(at, _)| now.duration_since(*at) > Duration::from_millis(500))
            {
                frames.insert(key.into(), (now, frame.clone()));
            }
        }
    }
}

impl Live {
    fn start(
        s: &Session,
        people: People,
        active: Vec<Choice>,
        host: Arc<Host>,
        speech: Option<Arc<cell::speech::Host>>,
        thread: String,
        chat_authors: People,
    ) -> Result<Self, String> {
        let (input, requests) = mpsc::channel(24);
        let (tx, output) = mpsc::channel(128);
        let (stop, cancel) = watch::channel(0);
        let pictures = Pictures::default();
        let camera = active.iter().any(|a| a.policy.camera);
        let screen = active.iter().any(|a| a.policy.screen);
        let mut jobs = Vec::new();
        let local = active.iter().any(|c| c.policy.listen == Listen::Local);
        let wake = active
            .iter()
            .any(|c| c.policy.listen == Listen::Wake)
            .then(|| speech.as_ref()?.call_wake())
            .flatten();
        if local || wake.is_some() {
            let (mic, rx) = std::sync::mpsc::sync_channel(256);
            send(s, Media::Monitor(Some(mic)))?;
            let feed = capture::Capture {
                people: people.clone(),
                input: input.clone(),
                output: tx.clone(),
                stop: stop.clone(),
                local,
                wake,
            };
            jobs.push(tokio::task::spawn_blocking(move || feed.run(rx)));
        }
        if active.iter().any(|c| c.policy.chat) {
            jobs.push(tokio::spawn(dialogue::chat(
                host.clone(),
                thread.clone(),
                chat_authors,
                input.clone(),
                tx.clone(),
            )));
        }
        let worker =
            dialogue::Worker::new(host, speech, active, pictures.clone(), thread, tx, cancel);
        jobs.push(tokio::spawn(worker.run(requests)));
        Ok(Self {
            people,
            input,
            output,
            stop,
            jobs,
            pictures,
            camera,
            screen,
            visible: Default::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::calls::{Identity, Participant};

    #[test]
    fn every_device_including_a_late_joiner_must_allow_fiotes() {
        let mut snapshot = Snapshot::default();
        assert!(!permitted(&snapshot));
        let member = |device: &str| Participant {
            identity: Identity {
                organ: "cell".into(),
                person: "Ana".into(),
                device: device.into(),
            },
            name: "Ana".into(),
            organ_name: "cell".into(),
            tracks: Default::default(),
        };
        snapshot.participants.push(member("phone"));
        assert!(!permitted(&snapshot));
        snapshot.participants[0].tracks.allow_fiotes = true;
        assert!(permitted(&snapshot));
        snapshot.participants.push(member("desktop"));
        assert!(!permitted(&snapshot));
        snapshot.participants[1].tracks.allow_fiotes = true;
        assert!(permitted(&snapshot));
        snapshot.participants[0].tracks.allow_fiotes = false;
        assert!(!permitted(&snapshot));
    }

    #[test]
    fn local_address_detection_and_passive_notes_need_a_recognizer() {
        let mut p = Policy::default();
        assert!(requires_recognition(&p));
        p.profile.direct = true;
        assert!(requires_recognition(&p));
        p.trigger = Trigger::Natural;
        assert!(!requires_recognition(&p));
        p.post = false;
        assert!(requires_recognition(&p));
        p.listen = Listen::Off;
        assert!(!requires_recognition(&p));
        p.profile.recognizer = Recognizer::Tiny;
        assert_eq!(model(&p.profile), Some(ModelId::MoonshineTiny));
    }
}
