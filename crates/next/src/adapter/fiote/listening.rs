//! A listening generation belongs to its mounted view and its Cell. Dropping the run releases
//! the microphone and cancels the matching generation, including while a host reply is pending.
use super::{
    acoustic::Gate,
    audio::{Input, Voice, encode, note},
};
use crate::{
    adapter::runs::RunCtx,
    bus::{Progress, Reply},
};
use cell::{
    FioteSecret,
    fiote_communication::speech::segment,
    speech::{Host, ListeningMode, Request, Service},
};
use lince_tools_fiote::session::voice::Feedback;
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

pub(super) enum Event {
    Notice(String),
    Segment {
        generation: u64,
        id: u64,
        audio: String,
    },
    WokenSegment {
        generation: u64,
        id: u64,
        audio: String,
    },
}
struct Session {
    host: Arc<Host>,
    owner: String,
}
impl Drop for Session {
    fn drop(&mut self) {
        let host = self.host.clone();
        let owner = self.owner.clone();
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            h.spawn(async move {
                if let Ok(s) = host.handle(Request::Inspect).await
                    && s.listening.enabled
                    && s.listening.owner.as_ref() == Some(&owner)
                {
                    let _ = host
                        .handle(Request::StopListening {
                            owner,
                            generation: s.listening.generation,
                        })
                        .await;
                }
            });
        }
    }
}

pub(super) async fn listen(
    voice: &Voice,
    host: Arc<Host>,
    ctx: &RunCtx,
    device: Option<String>,
    mode: String,
    target: Option<String>,
    routing: bool,
) -> Result<Feedback, String> {
    let mode = match mode.as_str() {
        "Wake" => ListeningMode::Wake,
        "Addressed" => ListeningMode::Addressed,
        "Model" => ListeningMode::Model,
        _ => return Err("Unknown assistant listening mode".into()),
    };
    let owner = nucleus::new_uid("voice");
    let _session = Session {
        host: host.clone(),
        owner: owner.clone(),
    };
    let mut saved = host
        .handle(Request::StartListening {
            mode,
            owner: owner.clone(),
            target,
            routing,
        })
        .await?;
    let generation = saved.listening.generation;
    let mut poll = Instant::now();
    loop {
        if !saved.listening.enabled
            || saved.listening.owner.as_ref() != Some(&owner)
            || saved.listening.generation != generation
        {
            return Ok(Feedback::Note(saved.listening.detail));
        }
        if voice.speaking().load(Ordering::Acquire) {
            host.handle(Request::PauseListening {
                owner: owner.clone(),
                generation,
            })
            .await?;
            note(ctx, "Listening paused during spoken reply");
            while voice.speaking().load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            saved = host
                .handle(Request::ResumeListening {
                    owner: owner.clone(),
                    generation,
                })
                .await?;
            continue;
        }
        let mut gate = if mode == ListeningMode::Wake {
            Some(Gate::new(
                saved
                    .wake_profile
                    .clone()
                    .ok_or("Record or import a wake reference first")?,
                generation,
            )?)
        } else {
            None
        };
        let mut segmenter = segment::Segmenter::new(generation);
        let mut input = Input::open(voice.device()?.as_ref(), device.clone())?;
        note(ctx, "Preparing microphone");
        let mut samples = input.ready().await?;
        note(ctx, &saved.listening.detail);
        loop {
            if voice.speaking().load(Ordering::Acquire) {
                break;
            }
            if !saved.listening.enabled
                || saved.listening.owner.as_ref() != Some(&owner)
                || saved.listening.generation != generation
            {
                return Ok(Feedback::Note(saved.listening.detail));
            }
            if let Some(g) = &mut gate {
                g.set_conversation(saved.listening.conversation.is_some());
            }
            for block in samples.chunks(16000) {
                let events = if let Some(g) = &mut gate {
                    g.push(block)?
                } else {
                    segmenter
                        .push(block)?
                        .into_iter()
                        .map(|event| match event {
                            segment::Event::Utterance {
                                generation,
                                id,
                                samples,
                            } => Ok(Event::Segment {
                                generation,
                                id,
                                audio: encode(&samples)?,
                            }),
                            segment::Event::Rejected { reason } => Ok(Event::Notice(reason.into())),
                        })
                        .collect::<Result<Vec<_>, String>>()?
                };
                for event in events {
                    let request = match event {
                        Event::Notice(text) => {
                            note(ctx, &text);
                            continue;
                        }
                        Event::WokenSegment {
                            generation,
                            id,
                            audio,
                        } => Request::WokenSegment {
                            owner: owner.clone(),
                            generation,
                            segment: id,
                            audio: FioteSecret(audio),
                        },
                        Event::Segment {
                            generation,
                            id,
                            audio,
                        } => Request::ListeningSegment {
                            owner: owner.clone(),
                            generation,
                            segment: id,
                            audio: FioteSecret(audio),
                        },
                    };
                    if saved.listening.pending {
                        note(ctx, "Another utterance is still pending");
                        continue;
                    }
                    saved = host.handle(request).await?;
                    poll = Instant::now();
                }
            }
            if poll.elapsed() >= Duration::from_millis(400) {
                let next = host.handle(Request::Inspect).await?;
                if next.listening.detail != saved.listening.detail
                    || next.listening.unsent.is_some()
                {
                    let state = serde_json::to_value(&next.listening).map_err(|e| e.to_string())?;
                    ctx.progress(Progress {
                        note: Some(next.listening.detail.clone().into()),
                        partial: Some(Reply::new(Feedback::Listening(state))),
                        ..Default::default()
                    });
                }
                saved = next;
                poll = Instant::now();
            }
            samples = input.next().await?;
            if let Some(end) = gate.as_ref().and_then(Gate::deadline)
                && end <= Instant::now()
                && let Some(g) = gate.as_mut()
            {
                for ev in g.push(&[])? {
                    if let Event::Notice(text) = ev {
                        note(ctx, &text);
                    }
                }
            }
        }
    }
}
