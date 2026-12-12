//! The Capture page (stage 143): the B41 mechanism of stage 142 recorded over a selected interval
//! as its command log plus a snapshot every eight ticks, with both hinge angles cached for
//! scrubbing; an interrupted capture reopened as a partial recording; the recorded commands
//! replayed from the first snapshot in an inert copy, to the recorded final hash.
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::{cell::RefCell, rc::Rc};

use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_dynamics::TICK_NS;
use lince_dynamics::articulation::{
    Articulation, CONTROLLER, LinkPort, MECHANISM_MAP, link_port, mechanism_chain, mechanism_rig,
};
use lince_kernel::capture::{Capture, CaptureError, Plan, Recording};
use lince_wire::stepping::{SECOND, Stepping, Value};

pub const TITLE: &str = "Capture";

fn mechanism() -> Result<Articulation, String> {
    Articulation::new(
        "mechanism",
        mechanism_chain(),
        &mechanism_rig(),
        &MECHANISM_MAP,
    )
    .map_err(|e| e.to_string())
}

fn plan() -> Plan {
    Plan {
        selection: "Mechanism: upper and lower links".into(),
        source: "Laboratory swing".into(),
        stride: 8,
        observe: vec![link_port(0, LinkPort::Angle), link_port(1, LinkPort::Angle)],
        observe_stride: 2,
        bodies: 2,
        max_bytes: 1024 * 1024,
        max_duration: 5 * SECOND,
    }
}

/// `steps` steps of a one-hertz swing through the capture; the motors take over at 0.4 s.
fn drive(cap: &mut Capture, a: &mut Articulation, steps: u32) -> Result<(), CaptureError> {
    for _ in 0..steps {
        if a.now() == 48 * TICK_NS {
            cap.input(a, CONTROLLER, Value::Int(1))?;
        }
        let next = a.now().saturating_add(TICK_NS);
        let (s, c) = (TAU * next as f64 * 1e-9).sin_cos();
        let q = [
            (-80.0 + 20.0 * s).to_radians(),
            (60.0 + 10.0 * s).to_radians(),
        ];
        let r = [(20.0 * TAU * c).to_radians(), (10.0 * TAU * c).to_radians()];
        for (k, (q, r)) in q.iter().zip(&r).enumerate() {
            cap.input(a, link_port(k, LinkPort::Target), Value::Real(*q))?;
            cap.input(a, link_port(k, LinkPort::TargetRate), Value::Real(*r))?;
        }
        cap.advance(a, next)?;
    }
    Ok(())
}

#[derive(Default)]
pub struct Bench {
    /// Captures made by this page, each in a scratch folder of its own.
    made: u32,
    dir: Option<PathBuf>,
    recording: Option<Recording>,
    lines: Vec<String>,
    status: String,
}

impl Bench {
    /// A new scratch folder (outside the owner's data), the previous one removed.
    fn fresh_dir(&mut self) -> PathBuf {
        if let Some(old) = self.dir.take() {
            let _ = std::fs::remove_dir_all(old);
        }
        self.made = self.made.saturating_add(1);
        let dir = std::env::temp_dir().join(format!(
            "lince-laboratory-capture-{}-{}",
            std::process::id(),
            self.made
        ));
        let _ = std::fs::remove_dir_all(&dir);
        self.dir = Some(dir.clone());
        dir
    }

    fn record(&mut self, steps: u32, stop: bool) {
        let dir = self.fresh_dir();
        let result = (|| -> Result<String, String> {
            let mut a = mechanism()?;
            let mut cap = Capture::start(&dir, plan(), &a).map_err(|e| e.to_string())?;
            let estimate = cap.estimate(u64::from(steps) * TICK_NS);
            drive(&mut cap, &mut a, steps).map_err(|e| e.to_string())?;
            let bytes = cap.bytes();
            if stop {
                cap.stop(&a).map_err(|e| e.to_string())?;
                Ok(format!(
                    "Recorded {:.2} s · {bytes} bytes (estimated {estimate} before commands) · final hash {:016x}",
                    a.now() as f64 * 1e-9,
                    a.state_hash()
                ))
            } else {
                drop(cap);
                Ok(format!(
                    "Interrupted at {:.2} s · {bytes} bytes gathered; what was not yet written is lost",
                    a.now() as f64 * 1e-9
                ))
            }
        })();
        self.recording = None;
        self.lines.clear();
        self.status = result.unwrap_or_else(|e| format!("The capture failed: {e}"));
    }

    fn reopen(&mut self) {
        let Some(dir) = &self.dir else {
            self.status = "Nothing recorded yet.".into();
            return;
        };
        match Recording::open(dir) {
            Ok(r) => {
                self.lines = r.lines();
                self.status = "Reopened.".into();
                self.recording = Some(r);
            }
            Err(e) => self.status = e.to_string(),
        }
    }

    fn seek(&mut self, tick: u64) {
        if self.recording.is_none() {
            self.reopen();
        }
        let Some(r) = &self.recording else { return };
        self.status=(||->Result<String,String>{
            let domain=mechanism()?;
            let reference=mechanism()?;
            let budget=mechanism()?;
            let target=tick*TICK_NS;
            let s=r.seek(target,||domain).map_err(|e|e.to_string())?;
            let sequential=r.sequential(target,||reference).map_err(|e|e.to_string())?;
            if s.hash!=sequential.hash{return Err("Inert scrub differs from sequential replay".into());}
            let eight=r.sequential(8*TICK_NS,||budget).map_err(|e|e.to_string())?;
            Ok(format!("Tick {tick} · joints {:?} rad · sequential hash {:016x} matches · snapshot {} · restore {:?} · {} replay steps {:?} vs eight measured {:?}",
                s.domain.angles(),s.hash,s.checkpoint/TICK_NS,s.restore,s.steps,s.replay,eight.replay))
        })().unwrap_or_else(|e|e);
    }

    fn replay(&mut self) {
        if self.recording.is_none() {
            self.reopen();
        }
        let Some(r) = &self.recording else {
            return;
        };
        self.status = match mechanism() {
            Err(e) => e,
            Ok(mut copy) => match r.replay(&mut copy) {
                Ok(hash) => match r.final_hash {
                    Some(recorded) => format!(
                        "Replay from the first snapshot · final hash {hash:016x} · recorded {recorded:016x} · equal"
                    ),
                    None => format!(
                        "Replay from the first snapshot to the last one · hash {hash:016x} · equal to that snapshot's"
                    ),
                },
                Err(e) => format!("Replay failed: {e}"),
            },
        };
    }
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    if !s.status.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &s.status);
    }
    for line in &s.lines {
        look::paragraph(w, body, look::SMALL, look::INK, line);
    }
    let row = look::wrap_row(w, body);
    for label in [
        "Record 1 s",
        "Interrupt at 0.6 s",
        "Reopen",
        "Replay",
        "Seek tick 48",
        "Seek tick 55",
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            {
                let mut s = b.borrow_mut();
                match label {
                    "Record 1 s" => s.record(120, true),
                    "Interrupt at 0.6 s" => s.record(72, false),
                    "Reopen" => s.reopen(),
                    "Seek tick 48" => s.seek(48),
                    "Seek tick 55" => s.seek(55),
                    _ => s.replay(),
                }
            }
            let n = w.get(changed);
            w.set(changed, n.wrapping_add(1));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn articulated_seek_matches_sequential_across_controller_takeover() {
        let dir = tempfile::tempdir().unwrap();
        let mut live = mechanism().unwrap();
        let mut cap = Capture::start(dir.path(), plan(), &live).unwrap();
        drive(&mut cap, &mut live, 120).unwrap();
        let recording = cap.stop(&live).unwrap();
        let before = (live.now(), live.state_hash());
        let eight = recording
            .sequential(8 * TICK_NS, || mechanism().unwrap())
            .unwrap();
        assert_eq!(eight.steps, 8);
        for tick in [55, 48, 47] {
            let target = tick * TICK_NS;
            let seek = recording.seek(target, || mechanism().unwrap()).unwrap();
            let reference = recording
                .sequential(target, || mechanism().unwrap())
                .unwrap();
            assert_eq!(seek.checkpoint, (tick / 8) * 8 * TICK_NS);
            assert_eq!(u64::from(seek.steps), tick % 8);
            assert_eq!(seek.hash, reference.hash);
            assert_eq!(seek.domain.angles(), reference.domain.angles());
            eprintln!(
                "tick {tick} restore {:?}, {} steps {:?}, eight steps {:?}",
                seek.restore, seek.steps, seek.replay, eight.replay
            );
        }
        assert_eq!((live.now(), live.state_hash()), before);
    }

    #[test]
    fn a_capture_is_recorded_reopened_and_replayed() {
        let mut b = Bench::default();
        b.record(120, true);
        assert!(b.status.starts_with("Recorded 1.00 s"), "{}", b.status);
        b.replay();
        assert!(b.status.ends_with(" · equal"), "{}", b.status);
        assert!(b.lines[0].starts_with("Recording Complete"));
        b.record(72, false);
        assert!(
            b.status.starts_with("Interrupted at 0.60 s"),
            "{}",
            b.status
        );
        b.reopen();
        assert!(b.lines[0].starts_with("Recording Interrupted (partial)"));
        b.replay();
        assert!(
            b.status.contains("equal to that snapshot's"),
            "{}",
            b.status
        );
        if let Some(dir) = b.dir.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
