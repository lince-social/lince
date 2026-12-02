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
use lince_fiote_castle::session::voice::Feedback;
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
                // This owner is unique to this run. Generation zero also cancels a pending
                // startup and a generation that was paused when its view closed.
                let _ = host
                    .handle(Request::StopListening {
                        owner,
                        generation: 0,
                    })
                    .await;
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
    entries: super::Entries,
    view: &str,
    restart: &std::sync::atomic::AtomicBool,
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
    let start = Request::StartListening {
        mode,
        owner: owner.clone(),
        target,
        routing,
    };
    let mut saved = host.handle(start.clone()).await?;
    let mut generation = saved.listening.generation;
    let mut poll = Instant::now();
    let mut published = None;
    let mut remembered = None;
    loop {
        if restart.swap(false, Ordering::AcqRel) {
            host.handle(Request::StopListening {
                owner: owner.clone(),
                generation,
            })
            .await?;
            saved = host.handle(start.clone()).await?;
            generation = saved.listening.generation;
            published = None;
            remembered = None;
        }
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
            generation = saved.listening.generation;
            published = None;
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
            if restart.load(Ordering::Acquire) || voice.speaking().load(Ordering::Acquire) {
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
            let mut changed = published.is_none();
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
                    changed = true;
                }
            }
            if poll.elapsed() >= Duration::from_millis(400) {
                let next = host.handle(Request::Inspect).await?;
                saved = next;
                changed = true;
                poll = Instant::now();
            }
            if changed
                && saved.listening.owner.as_ref() == Some(&owner)
                && saved.listening.generation == generation
            {
                let receipt = saved
                    .listening
                    .receipt
                    .as_ref()
                    .map(|r| (r.request_id.clone(), Some(r.target.clone())));
                let uncertain = saved
                    .listening
                    .unsent
                    .as_ref()
                    .filter(|r| r.uncertain && r.owner == owner && r.generation == generation)
                    .map(|r| (r.request.request_id.clone(), r.request.target.clone()));
                if let Some((id, target)) = uncertain.or(receipt)
                    && remembered.as_ref() != Some(&id)
                {
                    entries.remember(view, id.clone(), target).await?;
                    remembered = Some(id);
                }
                let state = serde_json::to_value(&saved.listening).map_err(|e| e.to_string())?;
                if published.as_ref() != Some(&state) {
                    ctx.progress(Progress {
                        note: Some(saved.listening.detail.clone().into()),
                        partial: Some(Reply::new(Feedback::Listening(state.clone()))),
                        ..Default::default()
                    });
                    published = Some(state);
                }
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
