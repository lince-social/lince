use super::mixer::AudioError;
use super::{CHANNELS, RATE};
use lince_wire::time::{Ns, now_ns};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub type RenderFn = Box<dyn FnMut(&mut [f32], Ns) + Send>;
pub type CaptureFn = Box<dyn FnMut(&[f32]) + Send>;
pub type FailFn = Box<dyn FnMut(String) + Send>;

pub trait Stream {
    fn rate(&self) -> u32;
    fn name(&self) -> &str;
}

pub trait Backend: Send {
    fn outputs(&mut self) -> Result<Vec<String>, AudioError>;
    fn inputs(&mut self) -> Result<Vec<String>, AudioError>;
    fn open_output(
        &mut self,
        name: Option<&str>,
        render: RenderFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError>;
    fn open_input(
        &mut self,
        name: Option<&str>,
        capture: CaptureFn,
        failed: FailFn,
    ) -> Result<Box<dyn Stream>, AudioError>;
}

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

pub struct Null {
    pump: Option<Arc<Mutex<Pumped>>>,
    next: Arc<AtomicU64>,
    input_rate: u32,
}

impl std::fmt::Debug for Null {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Null")
            .field("manual", &self.pump.is_some())
            .finish()
    }
}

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
    pub fn paced() -> Null {
        Null {
            pump: None,
            next: Arc::default(),
            input_rate: RATE,
        }
    }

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

    pub fn capture(&self, samples: &[f32]) {
        if let Ok(mut slots) = self.slots.lock() {
            for slot in &mut slots.inputs {
                (slot.call)(samples);
            }
        }
    }

    pub fn fail_output(&self, why: &str) {
        if let Ok(mut slots) = self.slots.lock() {
            for slot in &mut slots.outputs {
                (slot.failed)(why.to_owned());
            }
        }
    }

    pub fn fail_input(&self, why: &str) {
        if let Ok(mut slots) = self.slots.lock() {
            for slot in &mut slots.inputs {
                (slot.failed)(why.to_owned());
            }
        }
    }

    pub fn outputs(&self) -> usize {
        self.slots.lock().map_or(0, |s| s.outputs.len())
    }

    pub fn inputs(&self) -> usize {
        self.slots.lock().map_or(0, |s| s.inputs.len())
    }
}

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
