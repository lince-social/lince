mod agents;
use super::{Outcome, RunCtx, devices, tiles::Tiles};
use crate::bus::{Progress, Reply};
use crate::media::guests;
use engine::calls::{
    Identity, InputEvent, Operation, Participant as Member, Signal, Snapshot, Tracks, WindowShare,
};
use lince_media::native::{
    capture::AudioInput,
    peer,
    preview::{Command as Capture, Devices, Preview},
    session::{Command as Media, Event, Feed, Session},
};
use lince_media::video::{LatestVideo, VideoFrame};
use lince_media_components::calls::{Command, Controls, Intent, RemoteInput};
use lince_stage::stage::guests::{GuestEvent, GuestFeed};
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

/// This device in the call's snapshot.
fn own<'a>(snapshot: &'a Snapshot, me: &Participant) -> Option<&'a Member> {
    snapshot
        .participants
        .iter()
        .find(|p| p.identity.device == me.device && p.identity.person == me.person)
}

/// While this device is in a call, the Park knows who else is in it (to offer each an input
/// grant); when the call task ends, for whatever reason, every guest grant is withdrawn.
struct InCall;
impl Drop for InCall {
    fn drop(&mut self) {
        guests::call_ended();
    }
}

/// The Park window this device publishes as its screen source (stage 026): its feed, the
/// pictures handed to the media worker and what the call is told of it.
struct Sharing {
    window: u32,
    feed: GuestFeed,
    frames: LatestVideo,
    share: WindowShare,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// What the call is told of a shared window: its title (cut to the call's bound), the admitted
/// rate, when the grant ends and who may operate it.
fn window_share(s: &guests::Shared) -> WindowShare {
    let mut title: String = s.title.chars().filter(|c| !c.is_control()).collect();
    while title.len() > engine::calls::MAX_SHARE_TITLE {
        title.pop();
    }
    WindowShare {
        title,
        rate_hz: s.rate_hz.clamp(1, engine::calls::MAX_SHARE_RATE_HZ),
        expires_at: s.expires_at,
        controllers: s
            .controllers
            .iter()
            .filter(|k| k.len() <= engine::calls::MAX_CONTROLLER_NAME)
            .take(engine::calls::MAX_CONTROLLERS)
            .map(|k| k.to_string())
            .collect(),
    }
}

/// A participant's shared window in words, for both sides' participant lines: the call's
/// resource view of the stream.
fn share_words(share: &WindowShare, members: &[Member]) -> String {
    let left = share.expires_at.saturating_sub(unix_now()) / 60;
    let mut words = format!(
        " · sharing window “{}” · {} pictures a second · {} min left",
        share.title, share.rate_hz, left
    );
    if !share.controllers.is_empty() {
        let names: Vec<&str> = share
            .controllers
            .iter()
            .map(|k| {
                members
                    .iter()
                    .find(|m| &key(&m.identity) == k)
                    .map_or("a guest who left", |m| m.name.as_str())
            })
            .collect();
        words.push_str(&format!(" · operated by {}", names.join(", ")));
    }
    words
}

/// A host's view of a guest's input event.
fn guest_event(e: &InputEvent) -> GuestEvent {
    match *e {
        InputEvent::Motion { x, y } => GuestEvent::Motion { at: [x, y] },
        InputEvent::Button {
            x,
            y,
            button,
            pressed,
        } => GuestEvent::Button {
            at: [x, y],
            button,
            pressed,
        },
        InputEvent::Wheel { x, y, dx, dy } => GuestEvent::Axis {
            at: [x, y],
            steps: [dx, dy],
        },
        InputEvent::Key {
            keysym,
            mods,
            pressed,
        } => GuestEvent::Key {
            keysym,
            mods: lince_wire::Mods(mods),
            pressed,
        },
    }
}

/// The events a guest's tile input sends: a click is a motion, a press and a release; a key is a
/// press and a release.
fn remote_events(input: &RemoteInput) -> Vec<InputEvent> {
    let f = |v: u16| f32::from(v.min(10_000)) / 10_000.;
    match *input {
        RemoteInput::Click { at } => {
            let (x, y) = (f(at[0]), f(at[1]));
            vec![
                InputEvent::Motion { x, y },
                InputEvent::Button {
                    x,
                    y,
                    button: 0x110,
                    pressed: true,
                },
                InputEvent::Button {
                    x,
                    y,
                    button: 0x110,
                    pressed: false,
                },
            ]
        }
        RemoteInput::Wheel { at, steps } => vec![InputEvent::Wheel {
            x: f(at[0]),
            y: f(at[1]),
            dx: f32::from(steps[0]),
            dy: f32::from(steps[1]),
        }],
        RemoteInput::Key { keysym, mods } => vec![
            InputEvent::Key {
                keysym,
                mods,
                pressed: true,
            },
            InputEvent::Key {
                keysym,
                mods,
                pressed: false,
            },
        ],
    }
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
    guests::in_call(
        snapshot
            .participants
            .iter()
            .filter(|p| key(&p.identity) != own)
            .map(|p| guests::Person {
                key: key(&p.identity).into(),
                name: p.name.as_str().into(),
            })
            .collect(),
    );
    for message in &snapshot.signals {
        let signal = match message.signal.clone() {
            Signal::Input(events) => {
                guests::push_input(key(&message.from).into(), events.iter().map(guest_event));
                continue;
            }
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
    cell: cell::CellRuntime,
    who: Option<(String, String, Intent, Option<Vec<Command>>)>,
    ctx: RunCtx,
) -> Outcome {
    let mut participants = Snapshot::default();
    let mut tracks = Tracks::default();
    let mut session = None;
    let mut joined = None;
    let mut in_call = None;
    let mut sharing: Option<Sharing> = None;
    let mut share_tried: Option<Instant> = None;
    let mut initial = Vec::new();
    if let Some((thread, person, intent, inputs)) = who {
        ctx.progress(Progress {
            note: Some("Requesting admission…".into()),
            ..Default::default()
        });
        let me = Participant {
            engine: cell.engine.clone(),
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
        initial = inputs.unwrap_or_else(|| match intent {
            Intent::Audio => vec![Command::Mic(None)],
            Intent::Video => vec![Command::Mic(None), Command::Camera("0".into())],
            Intent::Screen => vec![Command::Screen(None)],
            Intent::Join => vec![],
        });
        joined = Some(member);
        session = Some(media);
        in_call = Some(InCall);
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
    let mut agents = agents::Room::new(&cell, joined.as_ref()).await;
    let mut probe_at = None;
    let mut links = BTreeMap::new();
    let mut timer = tokio::time::interval(Duration::from_millis(66));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = timer.tick() => {}
            Some(command) = commands.recv() => {
                if matches!(command, Command::Leave | Command::End) {
                    drop(agents.take());
                    drop(in_call.take());
                    drop(session.take());
                    drop(lease.take());
                    if let Some(j) = joined.as_mut() {
                        let op = if command == Command::End { Operation::End { call: j.call.clone() } } else { Operation::Leave { call: j.call.clone() } };
                        j.me.act(op).await?; j.left = true;
                    }
                    return Ok(None);
                }
                let requested = async {
                    if let Command::Remote { tile, input } = &command {
                        let j = joined.as_ref().ok_or("Join a call to operate a shared window")?;
                        let to = tile
                            .rsplit_once('/')
                            .filter(|(_, source)| *source == "screen")
                            .and_then(|(peer, _)| {
                                participants
                                    .participants
                                    .iter()
                                    .find(|p| key(&p.identity) == peer)
                            })
                            .ok_or("This tile is not a shared window")?;
                        let me = own(&participants, &j.me)
                            .map(|p| key(&p.identity))
                            .ok_or("This device lost call admission")?;
                        if !to
                            .tracks
                            .window
                            .as_ref()
                            .is_some_and(|share| share.controllers.contains(&me))
                        {
                            return Err("Its host has not let you operate this window".into());
                        }
                        j.me.act(Operation::Signal {
                            call: j.call.clone(),
                            to: to.identity.clone(),
                            signal: Signal::Input(remote_events(input)),
                        })
                        .await?;
                        return Ok("Sent to the shared window".to_string());
                    }
                    if sharing.is_some() && matches!(command, Command::Screen(_)) {
                        return Err("A Park window is shared. Stop sharing it before choosing a screen.".into());
                    }
                    if sharing.is_some() && command == Command::StopScreen {
                        guests::stop_sharing();
                    }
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
            let operated = !tracks.fiotes.is_empty() || sharing
                .as_ref()
                .is_some_and(|s| !s.share.controllers.is_empty());
            let every = if operated {
                Duration::from_millis(200)
            } else {
                Duration::from_secs(1)
            };
            if poll.elapsed() >= every {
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
                            fiotes: tracks.fiotes.clone(),
                            allow_fiotes: tracks.allow_fiotes,
                            window: sharing.as_ref().filter(|_| screen).map(|s| s.share.clone()),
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
            let granted = guests::shared().filter(|g| g.feed.live());
            if let Some(cur) = &sharing
                && !granted
                    .as_ref()
                    .is_some_and(|g| g.window == cur.window && g.feed.same(&cur.feed))
            {
                let _ = send(s, Media::Feed(None));
                sharing = None;
                share_tried = None;
            }
            if let Some(g) = &granted
                && sharing.is_none()
                && share_tried.is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
            {
                share_tried = Some(Instant::now());
                let share = window_share(g);
                let mut reserve = tracks.clone();
                reserve.screen = true;
                reserve.window = Some(share.clone());
                let ack =
                    j.me.act(Operation::Tracks {
                        call: j.call.clone(),
                        tracks: reserve,
                    })
                    .await;
                if ack.is_ok_and(|ack| {
                    own(&ack, &j.me).is_some_and(|p| p.tracks.window.as_ref() == Some(&share))
                }) {
                    let frames = LatestVideo::default();
                    send(
                        s,
                        Media::Feed(Some(Feed {
                            frames: frames.clone(),
                            live: g.feed.live_flag(),
                        })),
                    )?;
                    status = format!("Sharing “{}” with the call", share.title);
                    sharing = Some(Sharing {
                        window: g.window,
                        feed: g.feed.clone(),
                        frames,
                        share,
                    });
                } else {
                    status = "Someone else is sharing a screen. The Park window is shared once they stop.".into();
                }
            }
            if let (Some(cur), Some(g)) = (sharing.as_mut(), &granted) {
                let share = window_share(g);
                if share != cur.share {
                    cur.share = share;
                    if tracks.screen {
                        tracks.window = Some(cur.share.clone());
                        j.me.act(Operation::Tracks {
                            call: j.call.clone(),
                            tracks: tracks.clone(),
                        })
                        .await?;
                    }
                }
                if let Some(picture) = cur.feed.take()
                    && let Ok(frame) = VideoFrame::new(picture.width, picture.height, picture.rgba)
                {
                    cur.frames.publish(frame);
                }
            }
            if let Some(room) = &mut agents {
                room.update(s, j, &mut participants, &mut tracks).await?;
            }
            for (key, frame) in s.frames() {
                if let Some(room) = &mut agents {
                    room.picture(&key, &frame);
                }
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
                window: None,
                ..Default::default()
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
        let me = joined.as_ref().and_then(|j| own(&participants,&j.me)).map(|p| key(&p.identity));
        let operable = participants.participants.iter().filter(|p|
            p.tracks.window.as_ref().is_some_and(|share|
                me.as_ref().is_some_and(|id| share.controllers.contains(id))))
            .map(|p| format!("{}/screen",key(&p.identity))).collect::<Vec<_>>();
        let members = participants
            .participants
            .iter()
            .map(|p| {
                format!(
                    "{} · {} · {}{}{}",
                    p.name,
                    p.organ_name,
                    if p.tracks.microphone {
                        "microphone on"
                    } else {
                        "muted"
                    },
                    p.tracks
                        .window
                        .as_ref()
                        .map(|share| share_words(share, &participants.participants))
                        .unwrap_or_default(),
                    links
                        .get(&key(&p.identity))
                        .map(|s| format!(" · {s}"))
                        .unwrap_or_default()
                )
            })
            .collect::<Vec<_>>();
        let mut members = members;
        if participants.participants.iter().any(|p| !p.tracks.fiotes.is_empty()) {
            for (label, p) in members.iter_mut().zip(&participants.participants) {
                label.push_str(if p.tracks.allow_fiotes { " · allows Fiotes" } else { " · Fiotes paused" });
            }
        }
        for member in &participants.participants {
            for agent in &member.tracks.fiotes {
                members.push(format!("Fiote · {agent} · hosted by {}", member.name));
            }
        }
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
            operable.clone(),
            screens.iter().map(|t| t.serial).collect::<Vec<_>>(),
            agents.as_ref().map(|a| a.revision),
        );
        if last.as_ref() != Some(&signature) {
            last = Some(signature);
            ctx.progress(Progress {
                note: Some(message.into()),
                partial: Some(Reply::new(Controls {
                    send: emitter.clone(),
                    fiotes: agents.as_ref().map(|a| a.controls.clone()),
                    devices: choices,
                    participants: members,
                    operable,
                    tiles: screens,
                })),
                ..Default::default()
            });
        }
    }
}
