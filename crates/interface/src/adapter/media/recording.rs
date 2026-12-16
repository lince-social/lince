use super::{RunCtx, devices, library::Clip};
use crate::bus::{Progress, Reply};
use lince_av::audio::{MAX_TAKE_SECONDS, TakeEvent};
use lince_media_components::Finish;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Notify;

pub(super) async fn record(physical: bool, microphone: Option<String>, ctx: &RunCtx) -> Result<Clip, Arc<str>> {
    let finish = Arc::new(Notify::new());
    let button = finish.clone();
    let control = Reply::new(Finish(Arc::new(move || button.notify_one())));
    let report = |seconds: f64, level: f32| {
        ctx.progress(Progress {
            done: seconds as u64,
            total: MAX_TAKE_SECONDS.into(),
            note: Some(
                format!(
                    "Recording · {seconds:.1} / {MAX_TAKE_SECONDS} s · level {:.0}%",
                    level * 100.
                )
                .into(),
            ),
            partial: Some(control.clone()),
        })
    };
    let mut timer = tokio::time::interval(Duration::from_millis(160));
    if !physical {
        let start = Instant::now();
        loop {
            tokio::select! {
                _ = finish.notified() => break,
                _ = timer.tick() => {
                    let elapsed = start.elapsed().as_secs_f64();
                    if elapsed >= MAX_TAKE_SECONDS as f64 { break; }
                    report(elapsed, 0.15);
                }
            }
        }
        let rate = 16000;
        let count = (start
            .elapsed()
            .as_secs_f64()
            .clamp(0.1, MAX_TAKE_SECONDS as f64)
            * rate as f64) as usize;
        return Ok(Clip {
            rate,
            samples: (0..count)
                .map(|n| (n as f32 * 440. * std::f32::consts::TAU / rate as f32).sin() * 0.15)
                .collect(),
        });
    }
    let _lease = devices::claim_microphone("Recorder Castle")?;
    let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let mut take = Some(devices::audio()?.record(
        microphone,
        MAX_TAKE_SECONDS,
        Box::new(move |evt| {
            let _ = events.send(evt);
        }),
    ));
    loop {
        tokio::select! {
            event = receiver.recv() => match event {
                Some(TakeEvent::Started { .. }) => report(0., 0.),
                Some(TakeEvent::Done { clip, .. }) => return Ok(Clip { rate: clip.rate, samples: clip.samples.to_vec() }),
                Some(TakeEvent::Failed(why)) => return Err(why.into()),
                None => return Err("Microphone service stopped".into()),
            },
            _ = timer.tick(), if take.is_some() => {
                if let Some(take) = &take { report(take.seconds(), take.level()); }
            }
            _ = finish.notified(), if take.is_some() => {
                if let Some(take) = take.take() { take.finish(); }
            }
        }
    }
}
