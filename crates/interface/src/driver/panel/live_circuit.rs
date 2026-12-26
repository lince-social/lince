use super::instrument::{Instrument, Task};
use crate::media::devices::{self, OutputState};
use lince_av::audio::circuit::{Filter, preflight};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const PANEL: Instrument = Instrument {
    title: TITLE,
    caption: CAPTION,
    initial: INITIAL,
    actions: &ACTIONS,
    done: DONE,
    task: Task::StreamAudio(run),
};

const TITLE: &str = "Live audio circuit";
const CAPTION: &str = "Device sample rate Hz, RC seconds";
const INITIAL: &str = "48000 0.000030056146685";
const ACTIONS: [&str; 2] = [
    "Check offline transfer",
    "Grant microphone and output for 5 s",
];
const DONE: &str = "Audio preflight complete";

fn run(action: &str, input: &str, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    dispatch(action, input, cancel, stream)
}

fn dispatch(
    action: &str,
    input: &str,
    cancel: &AtomicBool,
    live: impl FnOnce(u32, Filter, &AtomicBool) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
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
    let filter = Filter::new(rate, tau)?;
    if action == ACTIONS[0] {
        return Ok(vec![
            "audio-rc-zoh/1 step and impulse match the 48 kHz reference within 1e-10".into(),
        ]);
    }
    if action != ACTIONS[1] {
        return Err("Select an audio circuit action".into());
    }
    if rate != 48_000 {
        return Err(
            "Live capture and mixer require 48000 Hz. No rate conversion is enabled.".into(),
        );
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Live capture cancelled".into());
    }
    live(rate, filter, cancel)
}

fn output_open(state: &OutputState, faults: u64) -> Result<bool, String> {
    if state.failures != faults {
        return Err(state
            .last_failure
            .clone()
            .unwrap_or_else(|| "Output disconnected".into()));
    }
    Ok(state.open)
}

fn stream(rate: u32, mut filter: Filter, cancel: &AtomicBool) -> Result<Vec<String>, String> {
    use lince_av::audio::ListenerState;
    use std::time::{Duration, Instant};

    let _lease = devices::claim_microphone("Live audio circuit")?;
    let output = devices::watch_output();
    let faults = output.borrow().failures;
    let audio = devices::audio()?;
    #[cfg(not(target_os = "linux"))]
    let wake = {
        let current = std::thread::current();
        lince_wire::Wake::callback(move || current.unpark())
    };
    #[cfg(target_os = "linux")]
    let wake = lince_wire::Wake::eventfd_always().map_err(|e| e.to_string())?;
    let mut playback = audio
        .monitor_voice(Arc::new(lince_wire::media::MediaClock::new()), wake)
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let ready = |voice: &lince_av::audio::VoiceWriter| -> Result<bool, String> {
        let admitted = voice.output_ready();
        let open = output_open(&output.borrow(), faults)?;
        Ok(admitted.map_err(|e| e.to_string())? && open)
    };
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Live capture cancelled".into());
        }
        if started.elapsed() >= Duration::from_secs(5) {
            return Err("No live output confirmed during the grant".into());
        }
        if ready(&playback)? {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let mut capture = audio.listen(None, 0.05, None);
    let mut used = 0;
    let mut dropped = 0;
    let mut peak = 0;
    let mut raw = [0f32; 256];
    let mut volts = [0.; 256];
    let mut filtered = [0.; 256];
    let mut stereo = [0f32; 512];
    while started.elapsed() < Duration::from_secs(5) && !cancel.load(Ordering::Acquire) {
        if !ready(&playback)? {
            return Err("Monitored output closed".into());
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
    if cancel.load(Ordering::Acquire) {
        return Err("Live capture cancelled".into());
    }
    if !ready(&playback)? || used == 0 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_action_checks_step_and_impulse_at_48_khz() {
        let result = run(ACTIONS[0], INITIAL, &AtomicBool::new(false)).unwrap();
        assert!(result[0].contains("step and impulse match the 48 kHz reference within 1e-10"));
        let tau = 1. / (48_000. * std::f64::consts::LN_2);
        for step in [true, false] {
            let mut filter = Filter::new(48_000, tau).unwrap();
            let mut input = [if step { 1. } else { 0. }; 16];
            input[0] = 1.;
            let mut out = [0.; 16];
            filter.block(&input[..7], &mut out[..7]).unwrap();
            filter.block(&input[7..], &mut out[7..]).unwrap();
            for (i, v) in out.into_iter().enumerate() {
                let decay = 0.5_f64.powi(i as i32 + 1);
                let expected = if step { 1. - decay } else { decay };
                assert!((v - expected).abs() <= 1e-10);
            }
        }
    }

    #[test]
    fn disconnect_is_reported_even_when_output_recovers_before_the_final_check() {
        let state = OutputState {
            open: true,
            failures: 2,
            last_failure: Some("Output unplugged".into()),
            ..OutputState::default()
        };
        assert_eq!(output_open(&state, 1).unwrap_err(), "Output unplugged");
        assert!(output_open(&state, 2).unwrap());
    }

    #[test]
    fn only_an_explicit_uncancelled_48_khz_grant_reaches_devices() {
        fn no_devices(_: u32, _: Filter, _: &AtomicBool) -> Result<Vec<String>, String> {
            panic!("unexpected device access")
        }
        let cancel = AtomicBool::new(false);
        let refusal =
            dispatch(ACTIONS[1], "44100 0.000030056146685", &cancel, no_devices).unwrap_err();
        assert!(refusal.contains("require 48000 Hz"));
        assert!(dispatch("", INITIAL, &cancel, no_devices).is_err());
        dispatch(ACTIONS[1], INITIAL, &cancel, |rate, _, _| {
            assert_eq!(rate, 48_000);
            Ok(vec![])
        })
        .unwrap();
        cancel.store(true, Ordering::Release);
        assert_eq!(
            run(ACTIONS[1], "44100 0.000030056146685", &cancel).unwrap_err(),
            refusal
        );
        assert_eq!(
            dispatch(ACTIONS[1], INITIAL, &cancel, no_devices).unwrap_err(),
            "Live capture cancelled"
        );
    }
}
