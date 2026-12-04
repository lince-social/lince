use super::{Outcome, RunCtx, devices, tiles::Tiles};
use crate::bus::{Progress, Reply};
use engine::calls::{Identity, Operation, Signal, Snapshot, Tracks};
use lince_media::native::{
    capture::AudioInput,
    peer,
    preview::{Command as Capture, Devices, Preview},
    session::{Command as Media, Event, Session},
};
use lince_media_components::calls::{Command, Controls, Intent};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Participant {
    engine: Arc<engine::Engine>,
    thread: String,
    person: String,
    device: String,
}
impl Participant {
    async fn act(&self, op: Operation) -> Result<Snapshot, String> {
        tokio::time::timeout(
            Duration::from_secs(10),
            self.engine.call_for_session(
                self.thread.clone(),
                Some(self.person.clone()),
                None,
                &self.device,
                op,
            ),
        )
        .await
        .map_err(|_| "No answer from the Cell")?
        .map_err(|e| e.to_string())
    }
}
struct Joined {
    me: Participant,
    call: String,
    left: bool,
}
impl Drop for Joined {
    fn drop(&mut self) {
        if !self.left
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let me = self.me.clone();
            let call = self.call.clone();
            runtime.spawn(async move {
                let _ = me.act(Operation::Leave { call }).await;
            });
        }
    }
}
fn key(id: &Identity) -> String {
    format!("{}:{}:{}", id.organ, id.person, id.device)
}

fn admitted(media: &Session, me: &Participant, snapshot: &Snapshot) -> Result<(), String> {
    let own = snapshot
        .participants
        .iter()
        .find(|p| p.identity.device == me.device && p.identity.person == me.person)
        .ok_or("This device lost call admission")?;
    let own = key(&own.identity);
    let peers = snapshot
        .participants
        .iter()
        .map(|p| key(&p.identity))
        .filter(|id| id != &own)
        .map(|id| {
            let offer = own < id;
            (id, offer)
        })
        .collect();
    send(media, Media::Renew)?;
    send(media, Media::Attendance(peers))?;
    for message in &snapshot.signals {
        let signal = match message.signal.clone() {
            Signal::Offer(s) => peer::Signal::Offer(s),
            Signal::Answer(s) => peer::Signal::Answer(s),
            Signal::Candidate {
                mid,
                line,
                candidate,
            } => peer::Signal::Candidate {
                mid,
                line,
                candidate,
            },
        };
        send(
            media,
            Media::Signal {
                peer: key(&message.from),
                signal,
            },
        )?;
    }
    Ok(())
}
fn send(session: &Session, cmd: Media) -> Result<(), String> {
    session.send(cmd).map_err(|e| e.to_string())
}

fn choices(devices: &Devices) -> Vec<(String, Command)> {
    let mut choices = Vec::new();
    for (prefix, items) in [
        ("Microphone", &devices.microphones),
        ("Speaker", &devices.speakers),
        ("Camera", &devices.cameras),
        ("Screen", &devices.screens),
        ("Application audio", &devices.applications),
    ] {
        for d in items.iter().take(128) {
            let command = match prefix {
                "Microphone" => Command::Mic(Some(d.id.clone())),
                "Speaker" => Command::Speaker(Some(d.id.clone())),
                "Camera" => Command::Camera(d.id.clone()),
                "Screen" => {
                    let Ok(id) = d.id.parse() else { continue };
                    Command::Screen(Some(id))
                }
                _ => {
                    let Ok(pid) = d.id.parse() else { continue };
                    if pid == std::process::id() {
                        continue;
                    }
                    Command::Application(pid)
                }
            };
            choices.push((format!("{prefix} · {}", d.label), command));
        }
    }
    choices
}

fn capture(cmd: Command) -> Result<Capture, &'static str> {
    Ok(match cmd {
        Command::Mic(name) => Capture::Microphone(name),
        Command::Camera(id) => Capture::Camera(id),
        Command::Screen(id) => Capture::Screen(id),
        Command::System => Capture::SharedAudio(AudioInput::System(None)),
        Command::Application(pid) if pid != std::process::id() => {
            Capture::SharedAudio(AudioInput::Application(pid))
        }
        Command::Speaker(name) => Capture::Speaker(name),
        Command::Volume(pct) => Capture::Volume(f32::from(pct.min(100)) / 100.),
        Command::StopMic => Capture::StopMicrophone,
        Command::StopCamera => Capture::StopCamera,
        Command::StopScreen => Capture::StopScreen,
        Command::StopAudio => Capture::StopSharedAudio,
        Command::Pattern => Capture::Pattern,
        Command::Devices => Capture::Devices,
        _ => return Err("Invalid capture source"),
    })
}

pub(super) async fn run(
    engine: Arc<engine::Engine>,
    who: Option<(String, String, Intent)>,
    ctx: RunCtx,
) -> Outcome {
    let mut participants = Snapshot::default();
    let mut tracks = Tracks::default();
    let mut session = None;
    let mut joined = None;
    let mut initial = Vec::new();
    if let Some((thread, person, intent)) = who {
        ctx.progress(Progress {
            note: Some("Requesting admission…".into()),
            ..Default::default()
        });
        let me = Participant {
            engine,
            thread,
            person,
            device: nucleus::new_uid("call-device"),
        };
        let operation = if matches!(intent, Intent::Join) {
            Operation::Join {
                call: me
                    .act(Operation::Inspect)
                    .await?
                    .call
                    .ok_or("There is no active call")?,
            }
        } else {
            Operation::Start
        };
        participants = me.act(operation).await?;
        let call = participants
            .call
            .clone()
            .ok_or("Call admission was refused")?;
        let member = Joined {
            me,
            call,
            left: false,
        };
        let media = Session::spawn(peer::Network::from_environment().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        admitted(&media, &member.me, &participants)?;
        initial = match intent {
            Intent::Audio => vec![Command::Mic(None)],
            Intent::Video => vec![Command::Mic(None), Command::Camera("0".into())],
            Intent::Screen => vec![Command::Screen(None)],
            Intent::Join => vec![],
        };
        joined = Some(member);
        session = Some(media);
    }
    let probe = Preview::spawn().map_err(|e| e.to_string())?;
    let (tx, mut commands) = tokio::sync::mpsc::channel(24);
    for cmd in initial {
        tx.try_send(cmd).map_err(|_| "Capture controls are busy")?;
    }
    let emitter: Arc<dyn Fn(Command) -> bool + Send + Sync> =
        Arc::new(move |cmd| tx.try_send(cmd).is_ok());
    let mut tiles = Tiles::default();
    let mut lease = None;
    let mut mic_opened = false;
    let mut mic_request = None;
    let mut status = if session.is_some() {
        "Joined call".to_string()
    } else {
        "Choose a source to preview".to_string()
    };
    let mut last = None;
    let mut poll = Instant::now();
    let mut probe_at = None;
    let mut links = BTreeMap::new();
    let mut timer = tokio::time::interval(Duration::from_millis(66));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = timer.tick() => {}
            Some(command) = commands.recv() => {
                if matches!(command, Command::Leave | Command::End) {
                    drop(session.take());
                    drop(lease.take());
                    if let Some(j) = joined.as_mut() {
                        let op = if command == Command::End { Operation::End { call: j.call.clone() } } else { Operation::Leave { call: j.call.clone() } };
                        j.me.act(op).await?; j.left = true;
                    }
                    return Ok(None);
                }
                let requested = async {
                    if command == Command::Devices || (command == Command::Screen(None) && !lince_media::native::preview::screen_uses_picker()) {
                        probe.send(Capture::Devices).map_err(|e| e.to_string())?;
                        probe_at = Some(Instant::now());
                        return Ok::<_,String>("Choose a device".to_string());
                    }
                    if matches!(command, Command::Mic(_)) && lease.is_none() {
                        lease = Some(devices::claim_microphone(if joined.is_some() { "Call" } else { "Local media preview" })?);
                        mic_request = Some(Instant::now());
                    }
                    if let (Some(j), Command::Screen(_)) = (&joined, &command) {
                        let mut reserve = tracks.clone(); reserve.screen = true;
                        let ack = j.me.act(Operation::Tracks { call: j.call.clone(), tracks: reserve }).await?;
                        if !ack.participants.iter().any(|p| p.identity.device == j.me.device && p.tracks.screen) { return Err("Screen reservation was refused".into()); }
                    }
                    if command == Command::StopCamera { tiles.retain(|name| name != "Camera"); }
                    if command == Command::StopScreen { tiles.retain(|name| name != "Screen"); }
                    let cmd = capture(command)?;
                    if let Some(s) = &session { send(s, Media::Capture(cmd))?; } else { probe.send(cmd).map_err(|e| e.to_string())?; }
                    Ok("Media controls updated".to_string())
                }.await;
                status = requested.unwrap_or_else(|why| why);
            }
        }
        let local = probe.status();
        if let Some(s) = &session {
            let j = joined.as_ref().ok_or("Call ended")?;
            if !s.active() {
                return Err("Media stopped. Join again to reconnect".into());
            }
            if poll.elapsed() >= Duration::from_secs(1) {
                participants =
                    j.me.act(Operation::Poll {
                        call: j.call.clone(),
                    })
                    .await?;
                admitted(s, &j.me, &participants)?;
                poll = Instant::now();
            }
            for _ in 0..32 {
                let Some(e) = s.event() else { break };
                match e {
                    Event::Ended => return Err("Media stopped. Join again to reconnect".into()),
                    Event::Connection { peer, state } => {
                        links.insert(peer, state);
                    }
                    Event::Error(reason) => status = reason,
                    Event::Tracks {
                        microphone,
                        camera,
                        screen,
                        shared_audio,
                    } => {
                        tracks = Tracks {
                            microphone,
                            camera,
                            screen,
                            shared_audio,
                        };
                        if microphone {
                            mic_opened = true;
                            mic_request = None;
                        }
                        j.me.act(Operation::Tracks {
                            call: j.call.clone(),
                            tracks: tracks.clone(),
                        })
                        .await?;
                    }
                    Event::Signal { peer, signal } => {
                        let Some(to) = participants
                            .participants
                            .iter()
                            .find(|p| key(&p.identity) == peer)
                        else {
                            continue;
                        };
                        let signal = match signal {
                            peer::Signal::Offer(s) => Signal::Offer(s),
                            peer::Signal::Answer(s) => Signal::Answer(s),
                            peer::Signal::Candidate {
                                mid,
                                line,
                                candidate,
                            } => Signal::Candidate {
                                mid,
                                line,
                                candidate,
                            },
                        };
                        j.me.act(Operation::Signal {
                            call: j.call.clone(),
                            to: to.identity.clone(),
                            signal,
                        })
                        .await?;
                    }
                }
            }
            for (key, frame) in s.frames() {
                tiles.frame(key, frame)?;
            }
            tiles.retain(|name| {
                let Some((peer, source)) = name.rsplit_once('/') else {
                    return false;
                };
                let tracks = if peer == "local" {
                    Some(&tracks)
                } else {
                    participants
                        .participants
                        .iter()
                        .find(|p| key(&p.identity) == peer)
                        .map(|p| &p.tracks)
                };
                tracks.is_some_and(|t| {
                    (source == "camera" && t.camera) || (source == "screen" && t.screen)
                })
            });
        } else {
            if let Some(frame) = probe.camera.take() {
                tiles.frame("Camera".into(), frame)?;
            }
            if let Some(frame) = probe.screen.take() {
                tiles.frame("Screen".into(), frame)?;
            }
            tracks = Tracks {
                microphone: local.microphone,
                camera: local.camera,
                screen: local.screen,
                shared_audio: local.shared_audio,
            };
            if local.microphone {
                mic_opened = true;
                mic_request = None;
            }
        }
        if !tracks.microphone
            && (mic_opened
                || mic_request.is_some_and(|t: Instant| t.elapsed() > Duration::from_secs(5)))
        {
            if let Some(s) = &session {
                let _ = send(s, Media::Capture(Capture::StopMicrophone));
            } else {
                let _ = probe.send(Capture::StopMicrophone);
            }
            lease.take();
            mic_opened = false;
            mic_request = None;
        }
        if probe_at.is_some_and(|t: Instant| t.elapsed() >= Duration::from_secs(4)) {
            probe.send(Capture::Devices).map_err(|e| e.to_string())?;
            probe_at = Some(Instant::now());
        }
        tiles.paint();
        let screens = tiles.list();
        let members = participants
            .participants
            .iter()
            .map(|p| {
                format!(
                    "{} · {} · {}{}",
                    p.name,
                    p.organ_name,
                    if p.tracks.microphone {
                        "microphone on"
                    } else {
                        "muted"
                    },
                    links
                        .get(&key(&p.identity))
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>();
        let choices = choices(&local.devices);
        let message = if session.is_some() {
            format!(
                "{status} · mic {} · camera {} · screen {}",
                tracks.microphone, tracks.camera, tracks.screen
            )
        } else if status == "Media controls updated" {
            format!(
                "{} · mic {:.0}% · shared audio {:.0}%",
                local.message,
                local.microphone_peak * 100.,
                local.shared_audio_peak * 100.
            )
        } else {
            status.clone()
        };
        let signature = (
            message.clone(),
            choices.clone(),
            members.clone(),
            screens.iter().map(|t| t.serial).collect::<Vec<_>>(),
        );
        if last.as_ref() != Some(&signature) {
            last = Some(signature);
            ctx.progress(Progress {
                note: Some(message.into()),
                partial: Some(Reply::new(Controls {
                    send: emitter.clone(),
                    devices: choices,
                    participants: members,
                    tiles: screens,
                })),
                ..Default::default()
            });
        }
    }
}
