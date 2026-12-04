//! The headless host: off-screen targets and a virtual vblank.
//!
//! It stands in for a display plane without a display. Each output has a virtual vblank at
//! `phase + k · period` on `CLOCK_MONOTONIC`. A presented frame flips at the first vblank at or
//! after its target at which its GPU work has completed — what an atomic commit with an input
//! fence does — and the flip is reported with the vblank's own timestamp. So "on time" means
//! the same thing here as on a display plane: the frame was complete before its vblank.
//!
//! An output with no frame pending holds no timer.

use super::{AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo};
use crate::gpu::target::{SDR_TARGET, TargetFormat};
use crate::gpu::{Gpu, GpuResult, OffscreenTarget};
use crate::scene::damage::Region;
use crate::time::{NS_PER_SEC, Ns, now_ns};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

/// Configuration of one headless output.
#[derive(Clone, Debug)]
pub struct HeadlessOutput {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub period_ns: u64,
    pub scale: f32,
    /// Offset of this output's vblank phase from the host's start time.
    pub phase_offset_ns: u64,
}

impl HeadlessOutput {
    /// The external output of the reference setup: 1920×1080 at 60 Hz, scale 1.
    pub fn reference_e() -> Self {
        HeadlessOutput {
            name: "E".into(),
            width: 1920,
            height: 1080,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 0,
        }
    }

    /// The laptop panel of the reference setup: 1366×768 at 60 Hz, scale 1; its vblank is 6 ms
    /// after E's.
    pub fn reference_l() -> Self {
        HeadlessOutput {
            name: "L".into(),
            width: 1366,
            height: 768,
            period_ns: 16_666_667,
            scale: 1.0,
            phase_offset_ns: 6_000_000,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Pending {
    serial: u64,
    /// The vblank at which the flip is next checked.
    check_at: Ns,
    gpu_done: Option<Ns>,
}

struct Out {
    target: OffscreenTarget,
    /// Whether the image holds a complete frame.
    rendered: bool,
    pending: Option<Pending>,
    timer: OwnedFd,
    period_ns: u64,
}

/// Off-screen outputs with virtual vblanks.
pub struct HeadlessHost {
    descs: Vec<OutputDesc>,
    outs: Vec<Out>,
}

impl std::fmt::Debug for HeadlessHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeadlessHost")
            .field("outputs", &self.descs)
            .finish()
    }
}

fn arm_timer(fd: &OwnedFd, at: Ns) {
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec {
            tv_sec: (at / NS_PER_SEC) as i64,
            tv_nsec: (at % NS_PER_SEC).max(1) as i64,
        },
    };
    let _ = timerfd_settime(fd, TimerfdTimerFlags::ABSTIME, &spec);
}

impl HeadlessHost {
    pub fn new(gpu: &Gpu, outputs: &[HeadlessOutput]) -> GpuResult<HeadlessHost> {
        let start = now_ns();
        let mut descs = Vec::new();
        let mut outs = Vec::new();
        for o in outputs {
            let target = OffscreenTarget::new(gpu, o.width, o.height)?;
            let timer = timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )
            .map_err(|e| crate::gpu::GpuError::Platform(format!("timerfd: {e}")))?;
            descs.push(OutputDesc {
                name: o.name.clone(),
                width: o.width,
                height: o.height,
                period_ns: o.period_ns,
                scale: o.scale,
                phase: Some(start + o.phase_offset_ns),
                present_latency_ns: 0,
                needs_present_wait: false,
                reports_presentation: false,
                shows_at_once_when_idle: false,
            });
            outs.push(Out {
                target,
                rendered: false,
                pending: None,
                timer,
                period_ns: o.period_ns,
            });
        }
        Ok(HeadlessHost { descs, outs })
    }

    /// Reads an output's image back as BGRA8 rows. Blocks; tests and image dumps only.
    pub fn read_bgra(&self, gpu: &Gpu, o: OutputId) -> GpuResult<(u32, u32, Vec<u8>)> {
        let out = &self.outs[o];
        let (w, h) = out.target.size();
        Ok((w, h, out.target.read_bgra(gpu)?))
    }

    /// Marks an output's image contents as lost, so the next frame redraws everything.
    pub fn invalidate(&mut self, o: OutputId) {
        self.outs[o].rendered = false;
    }
}

impl Host for HeadlessHost {
    fn outputs(&self) -> &[OutputDesc] {
        &self.descs
    }

    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        self.outs.iter().map(|o| o.timer.as_fd()).collect()
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        vec![SDR_TARGET]
    }

    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget> {
        let out = self.outs.get(o)?;
        if out.pending.is_some() {
            return None;
        }
        Some(AcquiredTarget {
            image: out.target.target(u8::from(out.rendered)),
            wait: None,
        })
    }

    fn present(
        &mut self,
        o: OutputId,
        frame: PresentInfo,
        _damage: &Region,
        _cursor: CursorUpdate,
    ) {
        let Some(out) = self.outs.get_mut(o) else {
            return;
        };
        out.rendered = true;
        out.pending = Some(Pending {
            serial: frame.serial,
            check_at: frame.target_vblank,
            gpu_done: None,
        });
        arm_timer(&out.timer, frame.target_vblank);
    }

    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns) {
        if let Some(Some(p)) = self.outs.get_mut(o).map(|out| out.pending.as_mut())
            && p.serial == serial
        {
            p.gpu_done = Some(t_done);
        }
    }

    fn read_back(&self, gpu: &Gpu, o: OutputId) -> Option<(u32, u32, Vec<u8>)> {
        if !self.outs.get(o)?.rendered {
            return None;
        }
        self.read_bgra(gpu, o).ok()
    }

    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        for (o, out) in self.outs.iter_mut().enumerate() {
            let Some(p) = out.pending.as_mut() else {
                continue;
            };
            if now < p.check_at {
                continue;
            }
            let mut buf = [0u8; 8];
            let _ = rustix::io::read(&out.timer, &mut buf);
            match p.gpu_done {
                Some(done) if done <= p.check_at => {
                    events.push(HostEvent::Flip {
                        output: o,
                        serial: p.serial,
                        ts: p.check_at,
                    });
                    out.pending = None;
                    events.push(HostEvent::TargetReady { output: o });
                }
                _ => {
                    p.check_at += out.period_ns;
                    arm_timer(&out.timer, p.check_at);
                }
            }
        }
    }
}
