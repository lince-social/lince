use super::{Outcome, RunCtx, devices};
use crate::bus::{Progress, Reply};
use lince_av::{Event, Media, Options, Player};
use lince_content::media::MediaSource;
use lince_media_components::video::{Action, Playback, Settings};
use std::{
    io::Write,
    sync::{Arc, Mutex},
};

fn staged(bytes: &[u8]) -> Result<(tempfile::NamedTempFile, Media), String> {
    let gif = bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a");
    let riff = bytes.starts_with(b"RIFF") && matches!(bytes.get(8..12), Some(b"WAVE" | b"AVI "));
    if !(gif
        || riff
        || bytes.get(4..8) == Some(b"ftyp")
        || bytes.starts_with(b"\x1aE\xdf\xa3")
        || bytes.starts_with(b"OggS")
        || bytes.starts_with(b"fLaC")
        || bytes.starts_with(b"ID3")
        || bytes.starts_with(b"FLV")
        || (bytes.len() > 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0))
    {
        return Err("Choose a GIF, MP4, WebM, AVI, Ogg, MP3, FLAC or WAV file".into());
    }
    let mut temp = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    temp.write_all(bytes).map_err(|e| e.to_string())?;
    let path = temp.path().to_owned();
    Ok((
        temp,
        if gif {
            Media::Gif(path)
        } else {
            Media::File(path)
        },
    ))
}

pub(super) async fn play(
    engine: Arc<engine::Engine>,
    settings: Settings,
    attachment: Option<(String, usize)>,
    physical: bool,
    ctx: RunCtx,
) -> Outcome {
    if !settings.file {
        return super::signal::watch(engine, &settings.source, ctx).await;
    }
    let source = &settings.source;
    let mut begin = 0u64;
    let mut end = None;
    let (_file, media) = if let Some(json) = source.strip_prefix("resource:") {
        let resource: lince_resources::Resource =
            serde_json::from_str(json).map_err(|e| e.to_string())?;
        begin = resource.locator.start_ms.unwrap_or(0);
        end = resource.locator.end_ms;
        let bytes = super::resource::read(&engine, resource, true, physical).await?;
        let (file, media) = tokio::task::spawn_blocking(move || staged(&bytes))
            .await
            .map_err(|e| e.to_string())??;
        (Some(file), media)
    } else if source.starts_with("https://") || source.starts_with("http://") {
        if !physical {
            return Err("External video is unavailable in a practice Cell".into());
        }
        let url = lince_sands::media::web_url(source)?;
        (None, Media::Url(url.to_string().into_boxed_str()))
    } else {
        let bytes = if let Some((uid, part)) = attachment {
            super::super::boards::threads::attachment_bytes(&engine, uid, part, 64 << 20).await?
        } else {
            if !source.starts_with("file:") && !source.starts_with("asset:") {
                return Err("Choose a granted media file".into());
            }
            if !physical && source.starts_with("file:") {
                return Err("External files are unavailable in practice".into());
            }
            engine
                .fetch_bytes(None, source, 64 << 20)
                .await
                .map_err(|e| e.to_string())?
        };
        let (file, media) = tokio::task::spawn_blocking(move || staged(&bytes))
            .await
            .map_err(|e| e.to_string())??;
        (Some(file), media)
    };
    let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
    let opts = Options {
        paused: settings.paused,
        muted: settings.muted,
        sound: if physical {
            Some(devices::audio()?.mixer().clone())
        } else {
            None
        },
        position: ns(settings.position_ms.max(begin).min(end.unwrap_or(u64::MAX))),
        ..Default::default()
    };
    let (player, first) = Player::open(
        media,
        opts,
        Box::new(move |evt| {
            let _ = send.send(evt);
        }),
    )
    .map_err(|e| e.to_string())?;
    let player = Arc::new(Mutex::new(player));
    let first = Arc::new(Mutex::new(Some(first)));
    let mut partial = None;
    let mut at_end = false;
    loop {
        let event = tokio::select! {
            event=events.recv()=>match event{Some(event)=>event,None=>break},
            _=tokio::time::sleep(std::time::Duration::from_millis(100)),if end.is_some()=>{
                if let Some(limit)=end && let Ok(mut p)=player.lock() {
                    if p.position()>=ns(limit) {
                        if !at_end {p.pause();p.seek(ns(limit));at_end=true;}
                    } else {at_end=false;}
                }
                continue;
            }
        };
        let message = match event {
            Event::Ready(info) => {
                let weak = Arc::downgrade(&player);
                let first = first.clone();
                let picture = (info.size != [0, 0]).then(|| {
                    MediaSource::new(info.size, move || {
                        first
                            .lock()
                            .ok()?
                            .take()
                            .or_else(|| Some(weak.upgrade()?.lock().ok()?.stream()))
                    })
                });
                let weak = Arc::downgrade(&player);
                partial = Some(Reply::new(Arc::new(Playback {
                    picture,
                    command: Box::new(move |action| {
                        let Some(player) = weak.upgrade() else {
                            return 0;
                        };
                        let Ok(mut player) = player.lock() else {
                            return 0;
                        };
                        match action {
                            Action::Pause(true) => player.pause(),
                            Action::Pause(false) => {
                                if end.is_some_and(|ms| player.position() >= ns(ms)) {
                                    player.seek(ns(begin));
                                }
                                player.play();
                            }
                            Action::Mute(m) => player.set_muted(m),
                            Action::Seek(ms) => {
                                player.seek(ns(ms.max(begin).min(end.unwrap_or(u64::MAX))))
                            }
                            Action::Position => {}
                        }
                        (player.position().max(0) / 1_000_000) as u64
                    }),
                })));
                info.duration.map_or_else(
                    || "Media ready".to_owned(),
                    |ns| format!("Duration {:.1} s", ns as f64 / 1e9),
                )
            }
            Event::State(s) => format!("{s:?}"),
            Event::Failed(error) => return Err(error.to_string().into()),
            Event::SoundFailed(why) => format!("Sound unavailable · {why}"),
        };
        ctx.progress(Progress {
            note: Some(message.into()),
            partial: partial.clone(),
            ..Default::default()
        });
    }
    Ok(None)
}

fn ns(ms: u64) -> i64 {
    i64::try_from(ms.saturating_mul(1_000_000)).unwrap_or(i64::MAX)
}
