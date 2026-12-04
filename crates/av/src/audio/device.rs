//! Audio devices behind a trait (MD-21): the system's ([`super::system::System`], with the
//! `device` feature) and the null device, which is the only one tests and measurements use and
//! what sound plays to when no output works.
//!
//! A backend opens streams; a stream calls back from a thread of its own for as long as it
//! lives. The mixer's side of the contract is fixed: an output is asked for interleaved stereo
//! frames at [`RATE`](super::RATE) and converts to what its device takes; an input hands over one
//! channel at the rate it reports.

use super::mixer::AudioError;
use super::{CHANNELS, RATE};
use lince_wire::time::{Ns, now_ns};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Fills a buffer of interleaved stereo frames at [`RATE`](super::RATE). The second value is the
/// monotonic time at which the buffer's first frame is heard. Called on the device's thread: it
/// must not block.
pub type RenderFn = Box<dyn FnMut(&mut [f32], Ns) + Send>;
/// Takes captured sound: one channel at the stream's rate, in the order captured. Called on the
/// device's thread: it must not block.
pub type CaptureFn = Box<dyn FnMut(&[f32]) + Send>;
/// Told when a stream stops by itself (unplugged, the sound server went away).
pub type FailFn = Box<dyn FnMut(String) + Send>;

/// An open stream. Dropped, it closes; it stays on the thread that opened it.
pub trait Stream {
    /// An input: the rate of what it captures. An output: the device's own rate.
    fn rate(&self) -> u32;
    /// The device's name, for the user.
    fn name(&self) -> &str;
}

/// Where streams come from. Used by the audio thread only.
pub trait Backend: Send {
    /// The names of the output devices, for a chooser.
    fn outputs(&mut self) -> Result<Vec<String>, AudioError>;
    /// The names of the input devices.
    fn inputs(&mut self) -> Result<Vec<String>, AudioError>;
    /// Opens the output named `name` (`None`: the system's default) and starts it.
    fn open_output(
        &mut self,
        name: Option<&str>,
        render: RenderFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError>;
    /// Opens the input named `name` (`None`: the system's default) and starts it.
    fn open_input(
        &mut self,
        name: Option<&str>,
        capture: CaptureFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError>;
}

/// Frames the null output asks for at a time: 10 ms.
pub const NULL_PERIOD_FRAMES: usize = RATE as usize / 100;
const NULL_PERIOD: Duration = Duration::from_millis(10);

struct Slot<F> {
    id: u64,
    call: F,
    failed: FailFn,
}

#[derive(Default)]
struct Pumped {
    outputs: Vec<Slot<RenderFn>>,
    inputs: Vec<Slot<CaptureFn>>,
}

/// The null device: sound goes nowhere and comes from nowhere.
///
/// - [`Null::paced`]: an open output takes a buffer every 10 ms on a thread of its own, as a
///   device would, and drops it. It has no input ("No microphone available").
/// - [`Null::manual`]: nothing moves until the test's [`Pump`] moves it, so a test decides when
///   each buffer is taken and what a microphone hears, on its own clock.
pub struct Null {
    pump: Option<Arc<Mutex<Pumped>>>,
    next: Arc<AtomicU64>,
    /// The rate its input reports.
    input_rate: u32,
}

impl std::fmt::Debug for Null {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Null")
            .field("manual", &self.pump.is_some())
            .finish()
    }
}

/// A test's hand on a manual null device.
#[derive(Clone)]
pub struct Pump {
    slots: Arc<Mutex<Pumped>>,
}

impl std::fmt::Debug for Pump {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pump")
            .field("outputs", &self.outputs())
            .field("inputs", &self.inputs())
            .finish()
    }
}

impl Null {
    /// A null device that runs by itself.
    pub fn paced() -> Null {
        Null {
            pump: None,
            next: Arc::default(),
            input_rate: RATE,
        }
    }

    /// A null device a test drives, whose input captures at `input_rate`.
    pub fn manual(input_rate: u32) -> (Null, Pump) {
        let slots = Arc::new(Mutex::new(Pumped::default()));
        (
            Null {
                pump: Some(slots.clone()),
                next: Arc::default(),
                input_rate,
            },
            Pump { slots },
        )
    }
}

impl Pump {
    /// The open output takes `frames` frames, heard now: what it mixed (empty with no output
    /// open).
    pub fn render(&self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * CHANNELS];
        let Ok(mut slots) = self.slots.lock() else {
            return Vec::new();
        };
        match slots.outputs.first_mut() {
            Some(slot) => (slot.call)(&mut out, now_ns()),
            None => out.clear(),
        }
        out
    }

    /// Every open input captures `samples`.
    pub fn capture(&self, samples: &[f32]) {
        if let Ok(mut slots) = self.slots.lock() {
            for slot in &mut slots.inputs {
                (slot.call)(samples);
            }
        }
    }

    /// The open output stops by itself.
    pub fn fail_output(&self, why: &str) {
        if let Ok(mut slots) = self.slots.lock() {
            for slot in &mut slots.outputs {
                (slot.failed)(why.to_owned());
            }
        }
    }

    /// The open inputs stop by themselves.
    pub fn fail_input(&self, why: &str) {
        if let Ok(mut slots) = self.slots.lock() {
            for slot in &mut slots.inputs {
                (slot.failed)(why.to_owned());
            }
        }
    }

    /// Outputs open now.
    pub fn outputs(&self) -> usize {
        self.slots.lock().map_or(0, |s| s.outputs.len())
    }

    /// Inputs open now.
    pub fn inputs(&self) -> usize {
        self.slots.lock().map_or(0, |s| s.inputs.len())
    }
}

/// A manual stream: its slot goes when it is dropped.
struct ManualStream {
    slots: Arc<Mutex<Pumped>>,
    id: u64,
    rate: u32,
}

impl Stream for ManualStream {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn name(&self) -> &str {
        "Null device"
    }
}

impl Drop for ManualStream {
    fn drop(&mut self) {
        if let Ok(mut slots) = self.slots.lock() {
            slots.outputs.retain(|s| s.id != self.id);
            slots.inputs.retain(|s| s.id != self.id);
        }
    }
}

/// A paced output: a thread that takes a buffer every 10 ms until the stream is dropped.
struct PacedStream {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Stream for PacedStream {
    fn rate(&self) -> u32 {
        RATE
    }

    fn name(&self) -> &str {
        "No audio output"
    }
}

impl Drop for PacedStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Backend for Null {
    fn outputs(&mut self) -> Result<Vec<String>, AudioError> {
        Ok(Vec::new())
    }

    fn inputs(&mut self) -> Result<Vec<String>, AudioError> {
        Ok(Vec::new())
    }

    fn open_output(
        &mut self,
        _name: Option<&str>,
        mut render: RenderFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if let Some(slots) = &self.pump {
            slots
                .lock()
                .map_err(|_| AudioError::Busy)?
                .outputs
                .push(Slot {
                    id,
                    call: render,
                    failed,
                });
            return Ok(Box::new(ManualStream {
                slots: slots.clone(),
                id,
                rate: RATE,
            }));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = std::thread::Builder::new()
            .name("av-null-out".into())
            .spawn(move || {
                let mut buffer = vec![0.0f32; NULL_PERIOD_FRAMES * CHANNELS];
                let mut next = Instant::now() + NULL_PERIOD;
                while !stopped.load(Ordering::Acquire) {
                    render(&mut buffer, now_ns() + NULL_PERIOD.as_nanos() as Ns);
                    let now = Instant::now();
                    match next.checked_duration_since(now) {
                        Some(wait) => std::thread::sleep(wait),
                        None if now.duration_since(next) > NULL_PERIOD * 10 => next = now,
                        None => {}
                    }
                    next += NULL_PERIOD;
                }
            })
            .map_err(|e| AudioError::Device(e.to_string()))?;
        Ok(Box::new(PacedStream {
            stop,
            thread: Some(thread),
        }))
    }

    fn open_input(
        &mut self,
        _name: Option<&str>,
        capture: CaptureFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError> {
        let Some(slots) = &self.pump else {
            return Err(AudioError::Unavailable("No microphone available".into()));
        };
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        slots
            .lock()
            .map_err(|_| AudioError::Busy)?
            .inputs
            .push(Slot {
                id,
                call: capture,
                failed,
            });
        Ok(Box::new(ManualStream {
            slots: slots.clone(),
            id,
            rate: self.input_rate,
        }))
    }
}

/// A tone for tests: `frames` samples of a sine at `hz`, at `rate`, continuing from sample
/// `from`.
pub fn tone(hz: f32, rate: u32, from: u64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            ((from + i as u64) as f64 * f64::from(hz) * std::f64::consts::TAU / f64::from(rate))
                .sin() as f32
                * 0.5
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manual_null_device_moves_only_when_pumped_and_closes_with_its_stream() {
        let (mut null, pump) = Null::manual(16_000);
        assert_eq!((pump.outputs(), pump.inputs()), (0, 0));
        assert!(pump.render(4).is_empty(), "no output open");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let sink = asked.clone();
        let out = null
            .open_output(
                None,
                Box::new(move |buf, _| sink.lock().expect("lock").push(buf.len())),
                Box::new(|_| {}),
            )
            .expect("an output");
        assert_eq!((out.rate(), pump.outputs()), (RATE, 1));
        assert_eq!(pump.render(480).len(), 960);
        assert_eq!(*asked.lock().expect("lock"), vec![960]);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = heard.clone();
        let input = null
            .open_input(
                None,
                Box::new(move |s| sink.lock().expect("lock").extend_from_slice(s)),
                Box::new(|_| {}),
            )
            .expect("an input");
        assert_eq!(input.rate(), 16_000);
        pump.capture(&tone(440.0, 16_000, 0, 160));
        assert_eq!(heard.lock().expect("lock").len(), 160);
        drop((out, input));
        assert_eq!((pump.outputs(), pump.inputs()), (0, 0));
    }

    #[test]
    fn a_paced_null_device_has_no_microphone() {
        let mut null = Null::paced();
        assert!(matches!(
            null.open_input(None, Box::new(|_| {}), Box::new(|_| {}))
                .err(),
            Some(AudioError::Unavailable(_))
        ));
    }
}
