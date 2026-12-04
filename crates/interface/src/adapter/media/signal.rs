use super::{Outcome, RunCtx};
use crate::bus::{Progress, Reply};
use lince_content::media::MediaSource;
use lince_media_components::video::Playback;
use lince_wire::Wake;
use lince_wire::media::{Layout, MediaClock, PixelFormat, StreamWriter, stream};
use std::{sync::Arc, time::Duration};

async fn resolve(engine: &engine::Engine, source: &str) -> Result<String, Arc<str>> {
    let record = store::records::resolve(&engine.store.pool, source.trim().trim_start_matches('@'))
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Signal not found")?;
    Ok(record.uid)
}

pub(super) async fn configure(
    engine: &engine::Engine,
    signal: String,
    kind: Option<String>,
    url: Option<String>,
    physical: bool,
) -> Outcome {
    let signal = resolve(engine, &signal).await?;
    let source_url = url.unwrap_or_default();
    if !physical && !source_url.is_empty() {
        return Err("Upstream connections are unavailable in practice".into());
    }
    let mut conn = engine
        .store
        .pool
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    let previous = store::signal_streams::get_on(&mut conn, &signal)
        .await
        .map_err(|e| e.to_string())?;
    drop(conn);
    engine
        .act(
            engine::actions::Action::SignalEndpoints {
                request: engine::signal_endpoints::Request::ConfigureStream {
                    signal,
                    value_type: kind,
                    source_url,
                    expected_revision: previous.map(|s| s.revision),
                },
            },
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(None)
}

fn paint(writer: &mut StreamWriter, layout: Layout, bytes: &[u8]) {
    writer.configure(layout);
    if bytes.len() == layout.bytes()
        && let Some(mut frame) = writer.take()
    {
        frame.bytes_mut()[..bytes.len()].copy_from_slice(bytes);
        writer.publish(frame, 0, None);
    }
}

pub(super) async fn watch(engine: Arc<engine::Engine>, source: &str, ctx: RunCtx) -> Outcome {
    let uid = resolve(&engine, source).await?;
    let channel = engine
        .stream_channel(&uid, None)
        .await
        .map_err(|e| e.to_string())?;
    let mut watch = channel.subscribe().map_err(|e| e.to_string())?;
    let mut authority = engine.watch_query_changes();
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    let (attachments, mut attached) = tokio::sync::mpsc::channel::<StreamWriter>(2);
    let wake = Wake::eventfd().map_err(|e| e.to_string())?;
    let mut writer = None;
    let mut picture: Option<(Layout, Vec<u8>)> = None;
    let mut partial = None;
    let mut seen = (String::new(), 0);
    let mut skipped = 0u64;
    let mut status = String::new();
    loop {
        let snapshot = watch.updates.borrow_and_update().clone();
        if snapshot.status == "Configuration changed" {
            return Err("Signal configuration changed. Reopen it.".into());
        }
        if seen.0 != snapshot.epoch {
            seen = (snapshot.epoch, 0);
        }
        if let Some(value) = snapshot.value {
            let n = value.metadata.sequence;
            if n != seen.1 {
                skipped = skipped.saturating_add(n.saturating_sub(seen.1.saturating_add(1)));
                seen.1 = n;
                if value.metadata.content_type == "image/jpeg" {
                    let bytes = value.bytes.clone();
                    let (width, height, rgba) = tokio::task::spawn_blocking(move || {
                        engine::signal_streams::decode_jpeg(&bytes)
                    })
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())?;
                    let layout = Layout::new(width, height, PixelFormat::Rgbx8)
                        .ok_or("Signal frame is too large")?;
                    if picture.as_ref().is_none_or(|(old, _)| *old != layout) {
                        let tx = attachments.clone();
                        let wake = wake.clone();
                        let source = MediaSource::new([width, height], move || {
                            let (w, src) = stream(Arc::new(MediaClock::new()), wake.clone());
                            tx.try_send(w).ok()?;
                            Some(src)
                        });
                        partial = Some(Reply::new(Arc::new(Playback {
                            picture: Some(source),
                            command: Box::new(|_| 0),
                        })));
                        status = format!("Live · {width} × {height} · {skipped} skipped");
                        ctx.progress(Progress {
                            note: Some(status.clone().into()),
                            partial: partial.clone(),
                            ..Default::default()
                        });
                    }
                    if let Some(w) = &mut writer {
                        paint(w, layout, &rgba);
                    }
                    picture = Some((layout, rgba));
                } else {
                    picture = None;
                    partial = None;
                    let text = format!("Value · {}", String::from_utf8_lossy(&value.bytes));
                    if status != text {
                        status = text;
                        ctx.progress(Progress {
                            note: Some(status.clone().into()),
                            ..Default::default()
                        });
                    }
                }
            }
        } else if status != snapshot.status {
            status = snapshot.status;
            ctx.progress(Progress {
                note: Some(status.clone().into()),
                partial: partial.clone(),
                ..Default::default()
            });
        }
        tokio::select! {
            Some(mut fresh) = attached.recv() => {
                if let Some((layout, rgba)) = &picture { paint(&mut fresh, *layout, rgba); }
                writer = Some(fresh);
            }
            changed = watch.updates.changed() => { changed.map_err(|_| "Stream closed")?; }
            _ = authority.changed() => {
                let current = engine.stream_channel(&uid, None).await.map_err(|e| e.to_string())?;
                if !Arc::ptr_eq(&current, &channel) { return Err("Signal access changed".into()); }
            }
            _ = timer.tick() => {
                let current = engine.stream_channel(&uid, None).await.map_err(|e| e.to_string())?;
                if !Arc::ptr_eq(&current, &channel) { return Err("Signal access changed".into()); }
            }
        }
    }
}
