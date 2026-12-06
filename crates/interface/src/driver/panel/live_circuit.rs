use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default)]
pub(super) struct Bench {
    input: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    lines: Vec<String>,
}

pub(super) fn show(
    w: &mut World,
    body: NodeIdx,
    state: &Rc<RefCell<Bench>>,
    revision: Signal<u64>,
) {
    let bench = state.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    let field = look::field(
        w,
        body,
        CAPTION,
        bench.input.as_deref().unwrap_or(INITIAL),
        65536,
    );
    if let Some(f) = w.fields.get_mut(&field) {
        f.field.multiline = true;
    }
    let row = look::wrap_row(w, body);
    for action in ACTIONS {
        let state = state.clone();
        look::button(w, row, action, move |w| {
            if state.borrow().cancel.is_some() {
                return;
            }
            let input = look::field_text(w, field);
            let cancel = Arc::new(AtomicBool::new(false));
            {
                let mut b = state.borrow_mut();
                b.input = Some(input.clone());
                b.cancel = Some(cancel.clone());
                b.lines = vec!["Running".into()];
            }
            let reply = Rc::downgrade(&state);
            w.job(
                move || {
                    let start = std::time::Instant::now();
                    let result = run(action, &input, &cancel);
                    (result, start.elapsed(), cancel.load(Ordering::Relaxed))
                },
                move |w, (result, elapsed, stopped)| {
                    let Some(reply) = reply.upgrade() else { return };
                    let mut b = reply.borrow_mut();
                    b.cancel = None;
                    b.lines = if stopped {
                        vec!["Paused. Device grants released.".into()]
                    } else {
                        match result {
                            Ok(mut rows) => {
                                rows.insert(
                                    0,
                                    if action == ACTIONS[0] {
                                        DONE.into()
                                    } else {
                                        "Device grants released".into()
                                    },
                                );
                                rows.push(format!(
                                    "Elapsed {:.3} ms",
                                    elapsed.as_secs_f64() * 1000.
                                ));
                                rows
                            }
                            Err(e) => vec![e],
                        }
                    };
                    let n = w.get(revision);
                    w.set(revision, n + 1);
                },
            );
            let n = w.get(revision);
            w.set(revision, n + 1);
        });
    }
    if let Some(cancel) = bench.cancel.clone() {
        look::button(w, row, "Pause and revoke", move |_| {
            cancel.store(true, Ordering::Relaxed)
        });
    }
    for line in &bench.lines {
        look::label(w, body, look::BODY, look::INK, line);
    }
}
const TITLE: &str = "Live audio circuit";
const CAPTION: &str = "Device sample rate Hz, RC seconds";
const INITIAL: &str = "48000 0.000030056146685";
const ACTIONS: [&str; 2] = [
    "Check offline transfer",
    "Grant microphone and output for 5 s",
];
const DONE: &str = "Audio preflight complete";

impl Drop for Bench {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }
}

fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use crate::media::devices;
    use lince_av::audio::{
        ListenerState,
        circuit::{Filter, preflight},
    };
    use std::time::{Duration, Instant};

    let mut args = input.split_whitespace();
    let rate: u32 = args
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or("Enter the capture rate in Hz")?;
    let tau: f64 = args
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or("Enter RC in seconds")?;
    if args.next().is_some() {
        return Err("Expected a sample rate and RC".into());
    }
    preflight()?;
    let mut filter = Filter::new(rate, tau)?;
    if action == ACTIONS[0] {
        return Ok(vec![
            "audio-rc-zoh/1 step and impulse match the 48 kHz reference within 1e-10".into(),
        ]);
    }
    if rate != 48_000 {
        return Err(
            "Live capture and mixer require 48000 Hz. No rate conversion is enabled.".into(),
        );
    }
    let _lease = devices::claim_microphone("Live audio circuit")?;
    let audio = devices::audio()?;
    let output = devices::watch_output();
    let faults = output.borrow().failures;
    let mut capture = audio.listen(None, 0.05, None);
    let wake = lince_wire::Wake::eventfd_always().map_err(|e| e.to_string())?;
    let mut playback = audio
        .mixer()
        .voice(Arc::new(lince_wire::media::MediaClock::new()), wake)
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut used = 0;
    let mut dropped = 0;
    let mut peak = 0;
    let mut raw = [0f32; 256];
    let mut volts = [0.; 256];
    let mut filtered = [0.; 256];
    let mut stereo = [0f32; 512];
    while started.elapsed() < Duration::from_secs(5) && !cancel.load(Ordering::Acquire) {
        if output.borrow().failures != faults {
            return Err(output
                .borrow()
                .last_failure
                .clone()
                .unwrap_or_else(|| "Output disconnected".into()));
        }
        match capture.state() {
            ListenerState::Failed(reason) => return Err(reason),
            ListenerState::Live { rate: actual } if actual != rate => {
                return Err(format!("Device delivered {actual} Hz, expected {rate} Hz"));
            }
            ListenerState::Opening => {
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            ListenerState::Live { .. } => {}
        }
        let pending = capture.available();
        peak = peak.max(pending + playback.buffered());
        let n = capture.read(&mut raw);
        if n == 0 {
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        for (v, &sample) in volts.iter_mut().zip(&raw[..n]) {
            *v = f64::from(sample.clamp(-1., 1.));
        }
        filter.block(&volts[..n], &mut filtered[..n])?;
        if pending > 1024 || playback.buffered() + n > 1024 {
            dropped += n;
            continue;
        }
        for (pair, v) in stereo.chunks_exact_mut(2).zip(&filtered[..n]) {
            pair.fill(*v as f32);
        }
        let sent = playback.write(&stereo[..n * 2]);
        used += sent;
        dropped += n - sent;
        if sent > 0 && !playback.playing() {
            playback.set_playing(true);
        }
    }
    playback.set_playing(false);
    if used == 0 || !output.borrow().open {
        return Err("No live output confirmed during the grant".into());
    }
    Ok(vec![
        format!("audio-rc-live/1 · {used} mono frames at {rate} Hz, duplicated to stereo"),
        format!(
            "Peak software queue delay {:.2} ms. Dropped {dropped}, capture lost {}, playback starved {} frames.",
            peak as f64 * 1000. / rate as f64,
            capture.lost(),
            playback.starved()
        ),
    ])
}
