//! The null host: outputs with a virtual vblank and no GPU behind them (DECISIONS.md D-60).
//!
//! Paired with a Stage built by `Stage::new_null`, it lets the Stage and Content run together
//! without a device: every frame is composed as on a display plane — at its latch, for its
//! vblank, with the same damage, draw lists and clocks — and "completes" at once; it flips at the
//! first virtual vblank at or after both its target and its completion, as an atomic commit with
//! a fence would (a frame composed late flips late). Each output's vblank
//! is `phase + k · period` on `CLOCK_MONOTONIC`. An output with no frame pending holds no timer.

use super::headless::HeadlessOutput;
use super::{AcquiredTarget, CursorUpdate, Host, HostEvent, OutputDesc, OutputId, PresentInfo};
use crate::gpu::TargetImage;
use crate::gpu::target::TargetFormat;
use crate::scene::damage::Region;
use crate::time::{NS_PER_SEC, Ns, now_ns};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

#[derive(Clone, Copy, Debug)]
struct Pending {
    serial: u64,
    check_at: Ns,
    done: bool,
}

struct Out {
    width: u32,
    height: u32,
    /// Frames shown so far: the age of the one virtual image is 1 after the first.
    shown: u64,
    pending: Option<Pending>,
    timer: OwnedFd,
    period_ns: u64,
}

/// Outputs with virtual vblanks and no images.
pub struct NullHost {
    descs: Vec<OutputDesc>,
    outs: Vec<Out>,
    /// Frames presented, per output (for tests).
    pub presented: Vec<u64>,
    simulated: Option<Vec<super::OutputState>>,
    modes: Vec<Vec<super::OutputMode>>,
    refuse_next_change: bool,
}

impl std::fmt::Debug for NullHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NullHost")
            .field("outputs", &self.descs)
            .finish()
    }
}

/// The first vblank at or after `t` on the grid `phase + k · period`.
fn vblank_at_or_after(phase: Ns, period: Ns, t: Ns) -> Ns {
    if t <= phase {
        return phase;
    }
    phase + (t - phase).div_ceil(period) * period
}

fn arm_timer(fd: &OwnedFd, at: Ns) {
    let at = crate::time::timer_ns(at);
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

impl NullHost {
    pub fn new(outputs: &[HeadlessOutput]) -> std::io::Result<NullHost> {
        let start = now_ns();
        let mut descs = Vec::new();
        let mut outs = Vec::new();
        for o in outputs {
            let timer = timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?;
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
                width: o.width,
                height: o.height,
                shown: 0,
                pending: None,
                timer,
                period_ns: o.period_ns,
            });
        }
        let presented = vec![0; outs.len()];
        Ok(NullHost {
            descs,
            outs,
            presented,
            simulated: None,
            modes: Vec::new(),
            refuse_next_change: false,
        })
    }

    /// Opt into simulated arrangement controls in an isolated Stage fixture.
    /// Ordinary null sessions still expose no display configuration rights.
    pub fn simulate_display_controls(&mut self) {
        self.simulated = Some(self.descs.iter().map(|output| super::OutputState {
            enabled:true, scale:output.scale, position:None, adaptive_sync:false,
            adaptive_sync_capable:true, rotation:super::magnify::QuarterTurn::Normal,
        }).collect());
        // A second refresh rate lets Stage exercise the real transactional
        // trial and its rollback without replacing the headless frame buffers.
        self.modes = self.descs.iter().map(|d| {
            let rate = (1e12 / d.period_ns.max(1) as f64).round() as u32;
            let alternate = if rate == 30_000 {60_000} else {30_000};
            [rate,alternate].into_iter().map(|refresh_mhz| super::OutputMode {
                width:d.width, height:d.height, refresh_mhz,
                preferred:refresh_mhz==rate, current:refresh_mhz==rate,
            }).collect()
        }).collect();
    }

    /// Exercise recovery after a failed virtual modeset without touching a device.
    pub fn refuse_next_display_change(&mut self) {
        self.refuse_next_change = true;
    }

    /// Changes what output `o` describes (its mode, scale or phase), as a mode set would; the
    /// Stage hears of it from `HostEvent::OutputChanged` (tests of P-2).
    pub fn set_output(&mut self, o: usize, desc: OutputDesc) {
        if let (Some(d), Some(out)) = (self.descs.get_mut(o), self.outs.get_mut(o)) {
            out.width = desc.width;
            out.height = desc.height;
            out.period_ns = desc.period_ns.max(1);
            *d = desc;
        }
    }
}

impl Host for NullHost {
    fn outputs(&self) -> &[OutputDesc] {
        &self.descs
    }

    fn output_state(&self, o: OutputId) -> Option<super::OutputState> {
        self.simulated.as_ref()?.get(o).copied()
    }

    fn output_modes(&self, o: OutputId) -> Vec<super::OutputMode> {
        self.modes.get(o).cloned().unwrap_or_default()
    }

    fn set_output_mode(&mut self, o: OutputId, width:u32, height:u32, refresh_mhz:u32) -> Result<(),String> {
        if std::mem::take(&mut self.refuse_next_change) {
            return Err("The virtual display refused this mode".into());
        }
        let modes = self.modes.get_mut(o).ok_or("No simulated display controls")?;
        let index = modes.iter().position(|m|
            (m.width,m.height,m.refresh_mhz)==(width,height,refresh_mhz)
        ).ok_or("Unknown simulated display mode")?;
        for (i,mode) in modes.iter_mut().enumerate() {
            mode.current = i==index;
        }
        let mut desc = self.descs[o].clone();
        desc.period_ns = (1e12 / f64::from(refresh_mhz.max(1))).round() as u64;
        self.set_output(o,desc);
        Ok(())
    }

    fn change_output(&mut self, o: OutputId, change:super::OutputChange) -> Result<(),String> {
        use super::OutputChange;
        if std::mem::take(&mut self.refuse_next_change) {
            return Err("The virtual display refused this change".into());
        }
        let states = self.simulated.as_mut().ok_or("No simulated display controls")?;
        if change == OutputChange::Enabled(false)
            && !states.iter().enumerate().any(|(i,s)| i != o && s.enabled) {
            return Err("Keep at least one display enabled".into());
        }
        let state = states.get_mut(o).ok_or("Display disconnected")?;
        match change {
            OutputChange::Enabled(on) => state.enabled = on,
            OutputChange::Scale(scale) => {
                if !(0.5..=4.).contains(&scale) { return Err("Scale outside display range".into()); }
                state.scale = scale;
                self.descs[o].scale = scale;
            }
            OutputChange::Position(position) => state.position = position,
            OutputChange::AdaptiveSync(on) => state.adaptive_sync = on,
            OutputChange::Rotation(turn) => state.rotation = turn,
        }
        Ok(())
    }

    fn sources(&self) -> Vec<BorrowedFd<'_>> {
        self.outs.iter().map(|o| o.timer.as_fd()).collect()
    }

    fn target_formats(&self) -> Vec<TargetFormat> {
        Vec::new()
    }

    fn acquire(&mut self, o: OutputId) -> Option<AcquiredTarget> {
        let out = self.outs.get(o)?;
        if out.pending.is_some() {
            return None;
        }
        Some(AcquiredTarget {
            image: TargetImage::null(out.width, out.height, u8::from(out.shown > 0)),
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
        out.pending = Some(Pending {
            serial: frame.serial,
            check_at: frame.target_vblank,
            done: false,
        });
        arm_timer(&out.timer, frame.target_vblank);
        self.presented[o] += 1;
    }

    fn frame_completed(&mut self, o: OutputId, serial: u64, t_done: Ns) {
        let phase = self.descs.get(o).and_then(|d| d.phase).unwrap_or(0);
        let Some(out) = self.outs.get_mut(o) else {
            return;
        };
        let period = out.period_ns.max(1);
        let Some(p) = out.pending.as_mut().filter(|p| p.serial == serial) else {
            return;
        };
        p.done = true;
        if p.check_at < t_done {
            p.check_at = vblank_at_or_after(phase, period, t_done);
            arm_timer(&out.timer, p.check_at);
        }
    }

    /// A frame whose virtual vblank has come under a test's virtual clock (DS-79) flips in the
    /// turn the clock reached it, not when its timer fires: the clock moved when the test moved
    /// it. With the real clock its timer has fired by then, or is about to.
    fn wants_poll(&self) -> bool {
        let now = now_ns();
        self.outs
            .iter()
            .any(|o| o.pending.is_some_and(|p| now >= p.check_at))
    }

    fn before_block(&mut self) -> bool {
        self.wants_poll()
    }

    fn poll(&mut self, now: Ns, events: &mut Vec<HostEvent>) {
        for (o, out) in self.outs.iter_mut().enumerate() {
            let Some(p) = out.pending.as_mut() else {
                continue;
            };
            let mut buf = [0u8; 8];
            if now < p.check_at {
                if rustix::io::read(&out.timer, &mut buf).is_ok() {
                    arm_timer(&out.timer, p.check_at);
                }
                continue;
            }
            let _ = rustix::io::read(&out.timer, &mut buf);
            if p.done {
                events.push(HostEvent::Flip {
                    output: o,
                    serial: p.serial,
                    ts: p.check_at,
                });
                out.pending = None;
                out.shown += 1;
                events.push(HostEvent::TargetReady { output: o });
            } else {
                p.check_at += out.period_ns;
                arm_timer(&out.timer, p.check_at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::vblank_at_or_after;

    #[test]
    fn a_frame_done_late_flips_at_the_next_vblank_on_the_grid() {
        assert_eq!(vblank_at_or_after(1_000, 100, 900), 1_000);
        assert_eq!(vblank_at_or_after(1_000, 100, 1_000), 1_000);
        assert_eq!(vblank_at_or_after(1_000, 100, 1_001), 1_100);
        assert_eq!(vblank_at_or_after(1_000, 100, 1_350), 1_400);
    }
}
