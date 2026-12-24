//! Per-output frame clock (design: `04c` C10, `02a` §1.1–1.2).
//!
//! Deadline-scheduled with a late latch: a frame is composed at `vblank − lead`, so input that
//! arrives while the clock is armed still makes the frame. The lead is per frame class (a
//! partial frame is cheap; the first full redraw after partial frames must not be late), and
//! the latch also waits for the GPU queue to be free.
//!
//! An idle output has no timer (invariant I4): the clock is a pure state machine that tells the
//! Stage which timer action to take, and `Idle` asks for none.
//!
//! Everything here is O(1) per event and takes `now` as an argument, so the scheduling
//! decisions are unit-tested without real time.

use crate::time::{NS_PER_MS, Ns};

/// Frame class, known when the clock is armed: from the damage and the view kind.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameClass {
    Partial = 0,
    FullFlat = 1,
    Spatial = 2,
}

const WINDOW: usize = 60;
const PARENT_EXTRA_MAX_NS: Ns = 2 * NS_PER_MS;
const PARENT_RECOVERY_FRAMES: u32 = 2 * WINDOW as u32;
const SAFETY_DECAY_FRAMES: u32 = 600;
pub const SAFETY_MIN_NS: u32 = NS_PER_MS as u32;
pub const SAFETY_MAX_NS: u32 = 3 * NS_PER_MS as u32;
pub const LEAD_MIN_NS: u64 = 1_500_000;
pub(crate) const SPATIAL_GPU_PRIOR_NS: u32 = 10_000_000;

#[derive(Clone, Debug)]
struct Window {
    v: [u32; WINDOW],
    n: usize,
    next: usize,
}

impl Window {
    fn new() -> Self {
        Window {
            v: [0; WINDOW],
            n: 0,
            next: 0,
        }
    }

    fn push(&mut self, x: u32) {
        self.v[self.next] = x;
        self.next = (self.next + 1) % WINDOW;
        self.n = (self.n + 1).min(WINDOW);
    }

    /// 98th percentile of the window: with 60 samples the second largest, so one slow frame a
    /// second does not count and two do (DR-51).
    fn p98(&self) -> Option<u32> {
        if self.n == 0 {
            return None;
        }
        let mut tmp = [0u32; WINDOW];
        tmp[..self.n].copy_from_slice(&self.v[..self.n]);
        let k = (self.n * 98).div_ceil(100) - 1;
        let (_, x, _) = tmp[..self.n].select_nth_unstable(k);
        Some(*x)
    }

    /// 95th percentile of the window: the smallest value that at least 95 % of samples do not
    /// exceed.
    fn p95(&self) -> Option<u32> {
        if self.n == 0 {
            return None;
        }
        let mut tmp = [0u32; WINDOW];
        tmp[..self.n].copy_from_slice(&self.v[..self.n]);
        let k = (self.n * 95).div_ceil(100) - 1;
        let (_, x, _) = tmp[..self.n].select_nth_unstable(k);
        Some(*x)
    }
}

/// Rolling p95 of compose CPU time and GPU time per frame class, plus the adaptive safety
/// margin (1.0 … 3.0 ms).
#[derive(Clone, Debug)]
pub struct LeadEstimator {
    cpu: [Window; 3],
    gpu: [Window; 3],
    pub cpu_p95: [u32; 3],
    pub gpu_p95: [u32; 3],
    /// The GPU's recent tail per class: the window's 98th percentile (DR-51).
    pub gpu_tail: [u32; 3],
    pub safety_ns: u32,
    on_time_run: u32,
    /// Per class: the submit-to-fence time of the newest frame that missed its vblank on the GPU,
    /// and how many frames of the class were measured since (DW-8).
    late_gpu: [u32; 3],
    late_age: [u32; 3],
}

impl Default for LeadEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl LeadEstimator {
    /// Priors used until measurements exist: generous, so the first frames are not late.
    pub fn new() -> Self {
        LeadEstimator {
            cpu: [Window::new(), Window::new(), Window::new()],
            gpu: [Window::new(), Window::new(), Window::new()],
            cpu_p95: [500_000, 600_000, 1_500_000],
            gpu_p95: [1_000_000, 4_000_000, SPATIAL_GPU_PRIOR_NS],
            gpu_tail: [0; 3],
            safety_ns: SAFETY_MIN_NS,
            on_time_run: 0,
            late_gpu: [0; 3],
            late_age: [WINDOW as u32; 3],
        }
    }

    pub fn record_cpu(&mut self, class: FrameClass, ns: u32) {
        let c = class as usize;
        self.cpu[c].push(ns);
        if let Some(p) = self.cpu[c].p95() {
            self.cpu_p95[c] = p;
        }
    }

    pub fn record_gpu(&mut self, class: FrameClass, ns: u32) {
        let c = class as usize;
        self.gpu[c].push(ns);
        if let Some(p) = self.gpu[c].p95() {
            self.gpu_p95[c] = p;
        }
        if let Some(t) = self.gpu[c].p98() {
            self.gpu_tail[c] = t;
        }
        self.late_age[c] = self.late_age[c].saturating_add(1);
    }

    /// The frame of `class` just measured (`record_gpu`) missed its vblank on the GPU, its fence
    /// `ns` after its submission (DW-8): the next frames of the class lead by at least that while
    /// it is among their last [`WINDOW`]. The clock that made it slow — the GPU's lowest, which the
    /// driver keeps at a light duty — is most likely still low for the frame after.
    pub fn record_late_gpu(&mut self, class: FrameClass, ns: u32) {
        let c = class as usize;
        self.late_gpu[c] = ns;
        self.late_age[c] = 0;
    }

    /// The newest late frame's submit-to-fence time for `class` while it is among the class's last
    /// [`WINDOW`] frames, else 0 (DW-8). `LINCE_STAGE_LATE_HOLD=off` leaves it out (before-and-after
    /// runs).
    pub fn late_hold(&self, class: FrameClass) -> u32 {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let on =
            *ON.get_or_init(|| std::env::var("LINCE_STAGE_LATE_HOLD").map_or(true, |v| v != "off"));
        let c = class as usize;
        if on && self.late_age[c] < WINDOW as u32 {
            self.late_gpu[c]
        } else {
            0
        }
    }

    /// A flip arrived. Late: the margin grows by 0.5 ms (up to 3 ms). On time: after every 600
    /// on-time frames it shrinks by 0.1 ms (down to 1 ms).
    pub fn record_flip(&mut self, late: bool) {
        if late {
            self.safety_ns = (self.safety_ns + 500_000).min(SAFETY_MAX_NS);
            self.on_time_run = 0;
        } else {
            self.on_time_run += 1;
            if self.on_time_run >= SAFETY_DECAY_FRAMES {
                self.on_time_run = 0;
                self.safety_ns = self.safety_ns.saturating_sub(100_000).max(SAFETY_MIN_NS);
            }
        }
    }

    /// Largest compose CPU p95 over the classes: what another output must allow for, because
    /// the Stage composes one output at a time.
    pub fn compose_cpu_p95(&self) -> u32 {
        self.cpu_p95[0].max(self.cpu_p95[1]).max(self.cpu_p95[2])
    }

    /// GPU time to expect for a frame of `class`: measured p95 or the governor's prediction,
    /// whichever is larger. A spatial frame's time swings with the GPU's clock as much as with
    /// its scene (H2: p50 2.3 ms, p95 4.8, p99 7.5 at 60 Hz pacing), so its p95 counts half
    /// again (DR-23).
    pub fn gpu_estimate(&self, class: FrameClass, governor_predicted: u32) -> u32 {
        let p95 = self.gpu_p95[class as usize];
        let measured = if class == FrameClass::Spatial {
            p95.saturating_add(p95 / 2)
        } else {
            p95
        };
        measured.max(governor_predicted)
    }

    /// Reuse an existing latch window as soon as a full redraw has missed,
    /// while that miss still contributes to the lead. Only sustained pressure
    /// can extend this beyond the normal history or change the lead itself.
    pub(crate) fn reuse_redraw_slack(&self, class: FrameClass) -> bool {
        class == FrameClass::FullFlat
            && (self.late_hold(class) != 0 || self.full_redraw_pressure(class))
    }

    /// The GPU recently missed a full redraw and the safety margin has saturated.
    fn full_redraw_pressure(&self, class: FrameClass) -> bool {
        let c = FrameClass::FullFlat as usize;
        class == FrameClass::FullFlat
            && self.safety_ns == SAFETY_MAX_NS
            && self.late_gpu[c] != 0
            && self.late_age[c] < SAFETY_DECAY_FRAMES
    }

    /// `lead(o, class) = clamp(cpu_p95 + max(gpu_p95, governor.predicted) + safety
    ///                         + max over other outputs of their compose CPU p95,
    ///                         1.5 ms, period − 1.0 ms)`
    ///
    /// A flat frame's GPU time also counts its recent tail when that is longer (DR-51): at a
    /// light duty the GPU idles at its lowest clock, and a frame that meets it slow takes a
    /// multiple of its p95 (design issue 9). The tail counts up to half the period, so the lead
    /// grows only while slow frames recur, and by no more than that. So does the newest frame of
    /// the class that missed its vblank on the GPU, from the frame right after it (DW-8): the
    /// clock is most likely still low then, and the tail would wait for a second slow frame.
    pub fn lead(
        &self,
        class: FrameClass,
        governor_predicted: u32,
        other_outputs_cpu: u32,
        period_ns: u64,
    ) -> u64 {
        let g = self.gpu_estimate(class, governor_predicted) as u64;
        let g = if class == FrameClass::Spatial {
            g
        } else {
            let c = class as usize;
            let mut tail = self.gpu_tail[c].max(self.late_hold(class));
            // Under sustained pressure, misses on a full redraw can be more
            // than one window apart. Allow the same clock swing as in a
            // spatial frame while safety is saturated, still capped at half
            // the period. Keep the queue estimate and partial updates intact.
            if self.full_redraw_pressure(class) {
                let p95 = self.gpu_p95[c];
                tail = tail.max(p95.saturating_add(p95 / 2));
            }
            g.max(u64::from(tail).min(period_ns / 2))
        };
        let raw = self.cpu_p95[class as usize] as u64
            + g
            + self.safety_ns as u64
            + other_outputs_cpu as u64;
        raw.clamp(
            LEAD_MIN_NS,
            period_ns.saturating_sub(NS_PER_MS).max(LEAD_MIN_NS),
        )
    }
}

/// Predicted time at which everything submitted so far has finished on the one queue;
/// corrected whenever a frame fence signals.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuQueue {
    pub free_at: Ns,
    /// Sum of the predictions of frames still in flight.
    in_flight_ns: u64,
}

impl GpuQueue {
    /// `gpu.free_at = max(now, gpu.free_at) + predicted GPU time of what was submitted`.
    pub fn submitted(&mut self, now: Ns, predicted_ns: u32) {
        self.free_at = self.free_at.max(now) + predicted_ns as u64;
        self.in_flight_ns += predicted_ns as u64;
    }

    /// A frame fence signalled: what remains is the frames submitted after it.
    pub fn completed(&mut self, now: Ns, predicted_ns: u32) {
        self.in_flight_ns = self.in_flight_ns.saturating_sub(predicted_ns as u64);
        self.free_at = now + self.in_flight_ns;
    }
}

/// State of a clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockState {
    /// No damage, no continuous source: no timer.
    Idle,
    /// A frame will be composed at `latch` for the vblank at `target`.
    Armed {
        latch: Ns,
        target: Ns,
        class: FrameClass,
    },
    /// A frame was submitted for the vblank at `target`; waiting for its flip.
    FlipPending { target: Ns, class: FrameClass },
}

/// What the Stage must do with the output's timer after a clock transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerAction {
    /// Leave the timer as it is.
    Keep,
    /// Arm the one-shot timer for this instant.
    Set(Ns),
    /// Disarm the timer.
    Clear,
}

/// Inputs to an arming decision that come from outside the clock.
#[derive(Clone, Copy, Debug)]
pub struct ArmCtx {
    pub now: Ns,
    pub class: FrameClass,
    /// Elapsed time in a precomputed camera slot with this output's period.
    pub orbit_phase: Option<Ns>,
    /// Governor's predicted GPU time for the next frame of this output (0 = none).
    pub governor_predicted: u32,
    /// Largest compose CPU p95 among the other outputs.
    pub other_outputs_cpu: u32,
    /// When the GPU queue is predicted to be free.
    pub gpu_free_at: Ns,
    /// The vblank whose latch last answered programs' frame callbacks: a program pacing on them
    /// draws for the latch after it, so until that vblank an idle output is not composed at once
    /// on a host that shows frames at once (render's DR-62). 0: none.
    pub paced_until: Ns,
}

/// Frame clock of one output.
#[derive(Clone, Debug)]
pub struct FrameClock {
    /// Nominal refresh period.
    pub period_ns: u64,
    /// Timestamp of the last completed flip (or the phase reference before the first).
    pub last_vblank: Ns,
    pub state: ClockState,
    /// Damage arrived, or a continuous source wants the next frame.
    pub needs_frame: bool,
    pub lead: LeadEstimator,
    /// Consecutive late flips.
    pub missed: u32,
    /// A future instant at which a frame is wanted although nothing is damaged yet (settle
    /// frames, C6.4). An idle output with a pending wake holds a one-shot timer for it.
    pub wake_at: Option<Ns>,
    /// Whether the phase of `last_vblank` is known. False before the first flip of a host that
    /// cannot be asked for its vblank time: the first frame is then composed at once.
    pub phase_known: bool,
    /// Time from a frame's target vblank to the moment the host shows it (zero for a display
    /// plane; one host period for a nested host whose compositor latches at its own vblank).
    pub present_latency_ns: u64,
    // A parent compositor can take a commit before the vblank to which the nested
    // host snaps its callback. Learn that handoff interval independently of GPU work.
    parent_advance: Window,
    parent_advance_p95: u32,
    // Slack for an occasional missed handoff even when presentation was
    // on time. Shift only the child latch, never its target or GPU budget.
    parent_extra_ns: Ns,
    parent_recovery: u32,
    /// The host shows a frame as soon as it is given one while the output is idle (a window in
    /// another compositor, which repaints on a commit when it has nothing pending). The first
    /// frame after idle is then composed at once instead of at `target − lead`: waiting would
    /// only move it to a later host refresh. Same shape as the design's variable-refresh
    /// branch of `on_damage`. Frames that follow a flip keep the late latch.
    pub at_once_when_idle: bool,
    /// Target of a frame armed before the phase was known: it has no deadline to miss.
    unphased_target: Option<Ns>,
    /// Measurement only (DR-29): compose the next frame as soon as the clock is armed, for the
    /// vblank right after, instead of at the late latch — frames back to back, so their rate is
    /// the Stage's headroom. Never set in the product.
    pub unpaced: bool,
}

impl FrameClock {
    pub fn new(period_ns: u64, phase: Option<Ns>) -> Self {
        FrameClock {
            period_ns,
            last_vblank: phase.unwrap_or(0),
            state: ClockState::Idle,
            needs_frame: false,
            lead: LeadEstimator::new(),
            missed: 0,
            wake_at: None,
            phase_known: phase.is_some(),
            present_latency_ns: 0,
            parent_advance: Window::new(),
            parent_advance_p95: 0,
            parent_extra_ns: 0,
            parent_recovery: 0,
            at_once_when_idle: false,
            unphased_target: None,
            unpaced: false,
        }
    }

    /// The first vblank at or after `t`, on this clock's phase.
    #[inline]
    pub fn vblank_at_or_after(&self, t: Ns) -> Ns {
        if t <= self.last_vblank {
            return self.last_vblank;
        }
        let k = (t - self.last_vblank).div_ceil(self.period_ns);
        self.last_vblank + k * self.period_ns
    }

    /// The first vblank strictly after `t`.
    #[inline]
    pub fn next_vblank_after(&self, t: Ns) -> Ns {
        let v = self.vblank_at_or_after(t);
        if v > t { v } else { v + self.period_ns }
    }

    /// The parent samples ready buffers at its latch. GPU completion and the
    /// interval from that latch to vblank are consecutive, even if the host
    /// has already received the commit. Only GPU work occupies our queue.
    fn parent_handoff_ns(&self) -> Ns {
        if self.present_latency_ns == 0 {
            0
        } else {
            u64::from(self.parent_advance_p95).min(self.period_ns / 2)
        }
    }

    fn finish_margin_ns(&self) -> Ns {
        u64::from(self.lead.safety_ns) + self.parent_handoff_ns()
    }

    pub fn lead_for(&self, ctx: &ArmCtx) -> u64 {
        let lead = self.lead.lead(
            ctx.class,
            ctx.governor_predicted,
            ctx.other_outputs_cpu,
            self.period_ns,
        );
        (lead + self.parent_handoff_ns())
            .min(self.period_ns.saturating_sub(NS_PER_MS).max(LEAD_MIN_NS))
    }

    /// `arm(o)`: `T` = first vblank with `T − lead ≥ now` and `T − finish_margin − g ≥ gpu.free_at`;
    /// `latch = T − lead`.
    fn pick(&self, ctx: &ArmCtx, not_before: Ns) -> (Ns, Ns) {
        if self.unpaced {
            let latch = ctx.now.max(not_before.saturating_sub(1));
            return (latch, self.next_vblank_after(latch));
        }
        let lead = self.lead_for(ctx);
        let g = self.lead.gpu_estimate(ctx.class, ctx.governor_predicted) as u64;
        let c = ctx.class as usize;
        let share = lead.saturating_sub(
            self.lead.cpu_p95[c] as u64 + self.finish_margin_ns() + ctx.other_outputs_cpu as u64,
        );
        let g = if Self::late_flip_rule() {
            g.min(share)
        } else {
            g
        };
        let gpu_ready = ctx.gpu_free_at + self.finish_margin_ns() + g;
        let earliest = (ctx.now + lead).max(gpu_ready).max(not_before);
        let target = self.vblank_at_or_after(earliest);
        (target - lead, target)
    }

    /// A nested parent may take a frame one refresh after its target and
    /// still present it within the allowed latency. That callback costs the
    /// child its next slot. Reserve some of the existing slack on flat frames.
    /// Ignore initial calibration and longer gaps such as hidden windows.
    fn parent_callback(&mut self, ts: Ns) {
        let ClockState::FlipPending { target, class } = self.state else {
            return;
        };
        if self.unpaced || !self.phase_known || class == FrameClass::Spatial {
            return;
        }
        let delay = ts.saturating_sub(target);
        if delay > self.period_ns + self.period_ns / 2 {
            return;
        }
        if delay > self.period_ns / 2 {
            self.parent_extra_ns = (self.parent_extra_ns + NS_PER_MS / 2)
                .min(PARENT_EXTRA_MAX_NS)
                .min(self.period_ns / 8);
            self.parent_recovery = 0;
        } else if self.parent_extra_ns != 0 {
            self.parent_recovery += 1;
            if self.parent_recovery >= PARENT_RECOVERY_FRAMES {
                self.parent_extra_ns = self.parent_extra_ns.saturating_sub(NS_PER_MS / 8);
                self.parent_recovery = 0;
            }
        }
    }

    fn arm(&mut self, ctx: &ArmCtx, not_before: Ns) -> TimerAction {
        if !self.phase_known {
            let target = ctx.now + self.lead_for(ctx);
            self.unphased_target = Some(target);
            self.state = ClockState::Armed {
                latch: ctx.now,
                target,
                class: ctx.class,
            };
            return TimerAction::Set(ctx.now);
        }
        let (latch, target) = self.pick(ctx, not_before);
        // All cameras are ready. Give the GPU a stable start even when the
        // previous angle was cheap. Preserve the chosen vblank and queue
        // estimate. If that start catches a slot about to expire, wait for
        // the next camera instead of submitting the previous one twice.
        let latch = if let Some(phase) = ctx.orbit_phase
            && self.period_ns > 2 * NS_PER_MS
            && !self.unpaced
        {
            let early = target
                .saturating_sub(self.period_ns - NS_PER_MS)
                .max(ctx.now);
            let until = self.period_ns - (phase + (early - ctx.now)) % self.period_ns;
            if until <= NS_PER_MS {
                early + until
            } else {
                early
            }
        } else if self.present_latency_ns > 0
            && self.parent_extra_ns > 0
            && ctx.class != FrameClass::Spatial
            && !self.unpaced
        {
            // pick() already chose this target. Do not force a later target
            // when little time remains or the normal lead is at its cap.
            let available = self
                .period_ns
                .saturating_sub(NS_PER_MS)
                .saturating_sub(target.saturating_sub(latch))
                .min(latch.saturating_sub(ctx.now));
            latch - self.parent_extra_ns.min(self.period_ns / 8).min(available)
        } else {
            latch
        };
        self.state = ClockState::Armed {
            latch,
            target,
            class: ctx.class,
        };
        TimerAction::Set(latch)
    }

    /// Arms an idle output: at the late latch, or at once on a host that shows a frame as
    /// soon as it gets one (the target is still the vblank the frame is expected at).
    fn arm_from_idle(&mut self, ctx: &ArmCtx, repeat: bool, button_until: Option<Ns>) -> TimerAction {
        if self.at_once_when_idle && self.phase_known && ctx.now >= ctx.paced_until {
            let (latest, target) = self.pick(ctx, 0);
            // A nested window can have only one commit awaiting its parent's callback.
            // A repaint of the turn already on screen, just across a refresh boundary,
            // can take that slot for a whole period while a button reply is in flight.
            // A repeated turn can coalesce only near a known flip. A fresh
            // button is timed from dispatch, even after a long idle gap.
            // Neither can move the target or restart an armed timer.
            let recent = repeat && ctx.now.saturating_sub(self.last_vblank) <= self.period_ns * 2;
            let latch = if (recent || button_until.is_some_and(|until| until > ctx.now))
                && !self.unpaced
                && self.present_latency_ns != 0
                && ctx.class != FrameClass::Spatial
                && ctx.orbit_phase.is_none()
            {
                target
                    .saturating_sub(self.period_ns - self.period_ns / 4)
                    .min(latest)
                    .min(button_until.unwrap_or(latest))
                    .max(ctx.now)
            } else {
                ctx.now
            };
            self.state = ClockState::Armed {
                latch,
                target,
                class: ctx.class,
            };
            return TimerAction::Set(latch);
        }
        self.arm(ctx, 0)
    }

    /// `on_damage(o)`: damage was recorded for this output (or its class changed).
    pub fn on_damage(&mut self, ctx: &ArmCtx) -> TimerAction {
        self.on_turn_damage(ctx, false, None)
    }

    /// `repeat` identifies a repaint of the local turn already on screen.
    /// A button sent to Content has its own fixed deadline for joining it.
    pub(crate) fn on_turn_damage(
        &mut self,
        ctx: &ArmCtx,
        repeat: bool,
        button_until: Option<Ns>,
    ) -> TimerAction {
        self.needs_frame = true;
        match self.state {
            ClockState::Idle => self.arm_from_idle(ctx, repeat, button_until),
            ClockState::Armed {
                latch,
                target,
                class,
            } => {
                if ctx.class as usize > class as usize {
                    let lead = self.lead_for(ctx);
                    let new_latch = target.saturating_sub(lead);
                    if new_latch >= ctx.now && new_latch < latch {
                        self.state = ClockState::Armed {
                            latch: new_latch,
                            target,
                            class: ctx.class,
                        };
                        return TimerAction::Set(new_latch);
                    }
                    self.state = ClockState::Armed {
                        latch,
                        target,
                        class: ctx.class,
                    };
                }
                TimerAction::Keep
            }
            ClockState::FlipPending { .. } => TimerAction::Keep,
        }
    }

    /// A button reply or its new image can arrive on either side of the
    /// parent callback. The first upload can raise the GPU estimate without
    /// changing the frame class, so evaluate the current lead again here.
    /// Do not start a new frame, postpone an earlier latch or move the target.
    pub(crate) fn local_latch(
        &mut self,
        ctx: &ArmCtx,
        action: TimerAction,
        answered: bool,
    ) -> TimerAction {
        if !self.at_once_when_idle || self.present_latency_ns == 0 {
            return action;
        }
        self.advance_local(ctx, action, answered)
    }

    /// A static Content turn is ready for a display plane. The ordinary
    /// lead has already chosen a vblank. When the GPU tail takes a quarter
    /// refresh or a miss has raised the margin, use the remaining time for
    /// drawing this turn instead of waiting at the late latch. A second
    /// output, a pending button reply or a paced client gets its slot first.
    pub(crate) fn ready_turn_latch(
        &mut self,
        ctx: &ArmCtx,
        action: TimerAction,
        button_until: Option<Ns>,
    ) -> TimerAction {
        if self.present_latency_ns != 0
            || self.at_once_when_idle
            || ctx.other_outputs_cpu != 0
            || (self.lead.safety_ns == SAFETY_MIN_NS
                && u64::from(self.lead.gpu_tail[ctx.class as usize]) < self.period_ns / 4)
        {
            return action;
        }
        let mut ready = *ctx;
        ready.paced_until = ready.paced_until.max(button_until.unwrap_or(0));
        self.advance_local(&ready, action, true)
    }

    fn advance_local(
        &mut self,
        ctx: &ArmCtx,
        action: TimerAction,
        answered: bool,
    ) -> TimerAction {
        let ClockState::Armed {
            latch,
            target,
            class,
        } = self.state
        else {
            return action;
        };
        if !self.phase_known
            || self.unpaced
            || self.period_ns <= 2 * NS_PER_MS
            || class == FrameClass::Spatial
            || ctx.class == FrameClass::Spatial
            || ctx.orbit_phase.is_some()
        {
            return action;
        }
        // Until Content answers, allow a short interval to coalesce
        // related repaints. Once the first reply is ready, use the
        // remaining window for building it and handing it to the host.
        let lead = if answered {
            self.period_ns - NS_PER_MS
        } else {
            self.lead_for(ctx)
                .max(self.period_ns - self.period_ns / 4)
                .min(self.period_ns - NS_PER_MS)
        };
        let early = target
            .saturating_sub(lead)
            .max(ctx.now)
            .max(ctx.gpu_free_at)
            .max(ctx.paced_until);
        if early >= latch {
            return action;
        }
        self.state = ClockState::Armed {
            latch: early,
            target,
            class,
        };
        TimerAction::Set(early)
    }

    /// A frame is wanted at or after `at` although nothing is damaged yet.
    pub fn request_wake(&mut self, now: Ns, at: Ns) -> TimerAction {
        let at = at.max(now);
        self.wake_at = Some(self.wake_at.map_or(at, |w| w.min(at)));
        match self.state {
            ClockState::Idle => TimerAction::Set(self.wake_at.unwrap_or(at)),
            _ => TimerAction::Keep,
        }
    }

    /// The timer fired. Returns `true` when the output must be composed now; `false` when the
    /// timer was a pending wake, which the caller turns into damage (`on_damage`).
    pub fn on_timer(&mut self, now: Ns) -> bool {
        match self.state {
            ClockState::Armed { latch, .. } => now >= latch,
            _ => false,
        }
    }

    /// Takes a pending wake that is due.
    pub fn take_due_wake(&mut self, now: Ns) -> bool {
        match self.wake_at {
            Some(w) if w <= now => {
                self.wake_at = None;
                true
            }
            _ => false,
        }
    }

    /// `compose` found no damage and nothing forced: the clock goes idle. A pending wake keeps
    /// a one-shot timer.
    pub fn compose_idle(&mut self) -> TimerAction {
        self.state = ClockState::Idle;
        self.needs_frame = false;
        match self.wake_at {
            Some(w) => TimerAction::Set(w),
            None => TimerAction::Clear,
        }
    }

    /// `compose` could not produce a frame now (no target image, no frame slot, GPU error):
    /// try again one period later.
    pub fn compose_deferred(&mut self, ctx: &ArmCtx) -> TimerAction {
        let not_before = match self.state {
            ClockState::Armed { target, .. } => target + 1,
            _ => 0,
        };
        self.state = ClockState::Idle;
        if !self.phase_known {
            let latch = ctx.now + self.period_ns;
            let target = latch + self.lead_for(ctx);
            self.unphased_target = Some(target);
            self.state = ClockState::Armed {
                latch,
                target,
                class: ctx.class,
            };
            return TimerAction::Set(latch);
        }
        self.arm(ctx, not_before)
    }

    /// `compose` submitted a frame for the armed vblank. `continuous` says whether a visible
    /// continuous source wants the following frame too.
    pub fn frame_submitted(&mut self, continuous: bool) -> TimerAction {
        if let ClockState::Armed { target, class, .. } = self.state {
            self.state = ClockState::FlipPending { target, class };
        }
        self.needs_frame = continuous;
        TimerAction::Clear
    }

    /// Target vblank of the frame being composed or awaited.
    pub fn target(&self) -> Option<Ns> {
        match self.state {
            ClockState::Armed { target, .. } | ClockState::FlipPending { target, .. } => {
                Some(target)
            }
            ClockState::Idle => None,
        }
    }

    /// `LINCE_STAGE_LATE_FLIP=off` leaves DW-7 out (before-and-after runs): a flip handled after
    /// the next vblank's latch waits for the first vblank whose latch is ahead, and the queue rule
    /// counts the whole GPU estimate.
    fn late_flip_rule() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("LINCE_STAGE_LATE_FLIP").map_or(true, |v| v != "off"))
    }

    /// Whether a frame composed now is still ready for `target` by its measured cost (DW-7): its
    /// compose CPU p95, its class's GPU p95 (without DR-23's half or the governor's prediction,
    /// margins on top of it), the safety margin and the other outputs' compose; and the GPU queue
    /// free in time.
    fn fits_now(&self, ctx: &ArmCtx, target: Ns) -> bool {
        let c = ctx.class as usize;
        let (cpu, gpu, margin) = (
            self.lead.cpu_p95[c] as u64,
            self.lead.gpu_p95[c] as u64,
            self.finish_margin_ns(),
        );
        ctx.now + cpu + gpu + margin + ctx.other_outputs_cpu as u64 <= target
            && ctx.gpu_free_at + margin + gpu <= target
    }

    /// `on_flip(o, ts)`: the host took the pending frame at its vblank `ts`. For a display
    /// plane this is the page flip; for a nested host it is the host compositor's latch. Sets
    /// the phase and re-arms if a frame is wanted, else goes idle.
    pub fn on_flip(&mut self, ts: Ns, ctx: &ArmCtx) -> TimerAction {
        if self.present_latency_ns > 0 {
            self.parent_callback(ts);
            self.parent_advance
                .push(ts.saturating_sub(ctx.now).min(self.period_ns / 2) as u32);
            self.parent_advance_p95 = self.parent_advance.p95().unwrap_or(0);
        }
        self.last_vblank = ts;
        self.phase_known = true;
        self.state = ClockState::Idle;
        if self.needs_frame {
            let next = ts + self.period_ns;
            if !self.unpaced
                && Self::late_flip_rule()
                && ctx.now + self.lead_for(ctx) > next
                && self.fits_now(ctx, next)
            {
                self.state = ClockState::Armed {
                    latch: ctx.now,
                    target: next,
                    class: ctx.class,
                };
                return TimerAction::Set(ctx.now);
            }
            self.arm(ctx, ts + 1)
        } else {
            match self.wake_at {
                Some(w) => TimerAction::Set(w),
                None => TimerAction::Clear,
            }
        }
    }

    /// A frame composed for the vblank `target` was shown at `ts`. Late means more than half a
    /// period after `target + present_latency`. Feeds the safety margin. Returns whether it
    /// was late.
    pub fn on_presented(&mut self, target: Ns, ts: Ns) -> bool {
        let late = if self.unphased_target == Some(target) {
            self.unphased_target = None;
            false
        } else {
            ts > target + self.present_latency_ns + self.period_ns / 2
        };
        self.lead.record_flip(late);
        self.missed = if late { self.missed + 1 } else { 0 };
        late
    }
}

/// One frame of look-ahead across outputs (C10 `arm`, second half): non-preemptive
/// earliest-deadline-first.
///
/// Output `o` was just armed with a heavy frame (GPU estimate above 2 ms) that will occupy the
/// queue during `[o.latch + c(o), o.latch + c(o) + g(o)]`. Every other armed output `p` whose
/// next vblank falls after the start of that window, and whose own frame would not be done in
/// time if it had to wait behind `o`, is latched earlier: `p.latch = min(p.latch, o.latch −
/// c(p))`, so its small frame runs before the heavy one. Returns a bit per output whose latch
/// moved; the caller re-sets those timers. `clock_of` projects an element to its clock, so the
/// function works in place on the Stage's per-output state.
pub fn look_ahead<T>(
    items: &mut [T],
    clock_of: impl Fn(&mut T) -> &mut FrameClock,
    o: usize,
    now: Ns,
    governor_predicted: &[u32],
) -> u32 {
    let heavy = clock_of(&mut items[o]);
    let (o_latch, o_class) = match heavy.state {
        ClockState::Armed { latch, class, .. } => (latch, class),
        _ => return 0,
    };
    let g_o = heavy
        .lead
        .gpu_estimate(o_class, governor_predicted.get(o).copied().unwrap_or(0))
        as u64;
    if g_o <= 2 * NS_PER_MS {
        return 0;
    }
    let c_o = heavy.lead.cpu_p95[o_class as usize] as u64;
    let busy_from = o_latch + c_o;
    let busy_until = busy_from + g_o;
    let mut moved = 0u32;
    for (p, item) in items.iter_mut().enumerate() {
        if p == o {
            continue;
        }
        let clock = clock_of(item);
        let ClockState::Armed {
            latch,
            target,
            class,
        } = clock.state
        else {
            continue;
        };
        let g_p = clock
            .lead
            .gpu_estimate(class, governor_predicted.get(p).copied().unwrap_or(0))
            as u64;
        let c_p = clock.lead.cpu_p95[class as usize] as u64;
        let margin = clock.finish_margin_ns();
        let waits_behind = latch + c_p >= busy_from;
        if target > busy_from && waits_behind && target.saturating_sub(margin + g_p) < busy_until {
            let new_latch = o_latch.saturating_sub(c_p);
            if new_latch < latch && new_latch >= now {
                clock.state = ClockState::Armed {
                    latch: new_latch,
                    target,
                    class,
                };
                moved |= 1 << p;
            }
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u64 = 16_666_667;
    const MS: u64 = NS_PER_MS;

    fn ctx(now: Ns, class: FrameClass) -> ArmCtx {
        ArmCtx {
            now,
            class,
            orbit_phase: None,
            governor_predicted: 0,
            other_outputs_cpu: 0,
            gpu_free_at: 0,
            paced_until: 0,
        }
    }

    /// A clock whose lead is exactly `cpu + gpu + 1 ms` for every class.
    fn clock(cpu_us: u32, gpu_us: u32) -> FrameClock {
        let mut c = FrameClock::new(P, Some(1_000 * MS));
        c.lead.cpu_p95 = [cpu_us * 1000; 3];
        c.lead.gpu_p95 = [gpu_us * 1000; 3];
        c
    }

    #[test]
    fn p95_of_a_window() {
        let mut w = Window::new();
        assert_eq!(w.p95(), None);
        for x in 1..=20 {
            w.push(x);
        }
        assert_eq!(w.p95(), Some(19), "19 of 20 samples are ≤ 19");
        for _ in 0..200 {
            w.push(7);
        }
        assert_eq!(w.p95(), Some(7), "old samples leave the window");
    }

    /// DR-51: a flat frame's lead counts the GPU's recent tail (the second slowest of the last 60
    /// frames) when it is longer than the p95, up to half the period; one slow frame does not
    /// count; spatial frames keep DR-23's rule.
    #[test]
    fn a_recurring_gpu_tail_lengthens_a_flat_frames_lead_up_to_half_the_period() {
        let mut e = LeadEstimator::new();
        e.cpu_p95 = [400_000; 3];
        for _ in 0..58 {
            e.record_gpu(FrameClass::FullFlat, 1_700_000);
        }
        e.record_gpu(FrameClass::FullFlat, 12_000_000);
        e.record_gpu(FrameClass::FullFlat, 1_700_000);
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            400_000 + 1_700_000 + 1_000_000
        );
        e.record_gpu(FrameClass::FullFlat, 6_000_000);
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            400_000 + 6_000_000 + 1_000_000
        );
        e.record_gpu(FrameClass::FullFlat, 14_000_000);
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            400_000 + P / 2 + 1_000_000
        );
        for _ in 0..60 {
            e.record_gpu(FrameClass::Spatial, 2_000_000);
        }
        e.record_gpu(FrameClass::Spatial, 9_000_000);
        e.record_gpu(FrameClass::Spatial, 9_000_000);
        assert_eq!(
            e.lead(FrameClass::Spatial, 0, 0, P),
            400_000 + 3_000_000 + 1_000_000
        );
    }

    #[test]
    fn full_redraws_allow_for_clock_swings_only_under_recent_gpu_pressure() {
        let mut e = LeadEstimator::new();
        let full = FrameClass::FullFlat;
        e.cpu_p95 = [500_000; 3];
        e.gpu_p95 = [4_000_000; 3];
        for _ in 0..4 {
            e.record_flip(true);
        }
        assert_eq!(e.safety_ns, SAFETY_MAX_NS);
        assert_eq!(e.lead(full, 0, 0, P), 7_500_000, "no late GPU frame");
        e.record_late_gpu(full, 8_000_000);
        for _ in 0..WINDOW {
            e.record_gpu(full, 4_000_000);
        }
        assert_eq!(e.late_hold(full), 0);
        assert_eq!(e.lead(full, 0, 0, P), 9_500_000);
        assert_eq!(e.gpu_estimate(full, 0), 4_000_000);
        assert_eq!(e.lead(FrameClass::Partial, 0, 0, P), 7_500_000);
        assert_eq!(e.lead(FrameClass::Spatial, 0, 0, P), 9_500_000);
        assert_eq!(e.lead(full, 0, 0, 10 * MS), 8_500_000);
        assert_eq!(e.lead(full, 9_000_000, 0, P), 12_500_000);
        let mut cooled = e.clone();
        for _ in 0..SAFETY_DECAY_FRAMES {
            cooled.record_flip(false);
        }
        assert_eq!(cooled.lead(full, 0, 0, P), 7_400_000);
        for _ in WINDOW as u32..SAFETY_DECAY_FRAMES {
            e.record_gpu(full, 4_000_000);
        }
        assert_eq!(e.lead(full, 0, 0, P), 7_500_000, "old GPU miss");
    }

    #[test]
    fn lead_is_the_sum_clamped() {
        let mut e = LeadEstimator::new();
        e.cpu_p95 = [400_000; 3];
        e.gpu_p95 = [2_900_000; 3];
        assert_eq!(e.lead(FrameClass::FullFlat, 0, 0, P), 4_300_000);
        assert_eq!(e.lead(FrameClass::FullFlat, 0, 300_000, P), 4_600_000);
        assert_eq!(e.lead(FrameClass::FullFlat, 9_300_000, 0, P), 10_700_000);
        e.cpu_p95 = [10_000; 3];
        e.gpu_p95 = [20_000; 3];
        assert_eq!(e.lead(FrameClass::Partial, 0, 0, P), 1_500_000);
        e.gpu_p95 = [40_000_000; 3];
        assert_eq!(e.lead(FrameClass::Partial, 0, 0, P), P - MS);
    }

    #[test]
    fn idle_output_arms_for_the_next_vblank_minus_lead() {
        let mut c = clock(400, 2_900);
        let now = 1_000 * MS + 3 * P + 5 * MS;
        let act = c.on_damage(&ctx(now, FrameClass::FullFlat));
        let target = 1_000 * MS + 4 * P;
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: target - 4_300_000,
                target,
                class: FrameClass::FullFlat
            }
        );
        assert_eq!(act, TimerAction::Set(target - 4_300_000));
        assert!(c.needs_frame);
    }

    #[test]
    fn damage_inside_the_lead_goes_to_the_vblank_after() {
        let mut c = clock(400, 2_900);
        let now = 1_000 * MS + 4 * P - 2 * MS;
        c.on_damage(&ctx(now, FrameClass::FullFlat));
        assert_eq!(c.target(), Some(1_000 * MS + 5 * P));
    }

    #[test]
    fn re_phases_after_a_long_idle_by_period_arithmetic() {
        let mut c = clock(400, 2_900);
        let now = 1_000 * MS + 600 * P + MS;
        c.on_damage(&ctx(now, FrameClass::FullFlat));
        assert_eq!(c.target(), Some(1_000 * MS + 601 * P));
    }

    #[test]
    fn a_busy_gpu_pushes_the_frame_to_a_later_vblank() {
        let mut c = clock(400, 2_900);
        let now = 1_000 * MS + 3 * P + 5 * MS;
        let mut a = ctx(now, FrameClass::FullFlat);
        a.gpu_free_at = 1_000 * MS + 4 * P - MS;
        c.on_damage(&a);
        assert_eq!(c.target(), Some(1_000 * MS + 5 * P));
    }

    #[test]
    fn idle_has_no_timer_and_damage_while_armed_keeps_the_latch() {
        let mut c = clock(400, 2_900);
        assert_eq!(c.state, ClockState::Idle);
        assert_eq!(
            c.compose_idle(),
            TimerAction::Clear,
            "an idle output holds no timer"
        );
        let now = 1_000 * MS + 5 * MS;
        let first = c.on_damage(&ctx(now, FrameClass::FullFlat));
        assert!(matches!(first, TimerAction::Set(_)));
        assert_eq!(
            c.on_damage(&ctx(now + MS, FrameClass::FullFlat)),
            TimerAction::Keep
        );
    }

    #[test]
    fn partial_damage_that_grows_to_full_moves_the_latch_earlier() {
        let mut c = clock(300, 0);
        c.lead.gpu_p95 = [200_000, 2_900_000, 9_000_000];
        let now = 1_000 * MS + 2 * MS;
        c.on_damage(&ctx(now, FrameClass::Partial));
        let target = 1_000 * MS + P;
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: target - 1_500_000,
                target,
                class: FrameClass::Partial
            }
        );
        let act = c.on_damage(&ctx(now + MS, FrameClass::FullFlat));
        assert_eq!(act, TimerAction::Set(target - 4_200_000));
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: target - 4_200_000,
                target,
                class: FrameClass::FullFlat
            }
        );
        let mut d = clock(300, 0);
        d.lead.gpu_p95 = [200_000, 2_900_000, 9_000_000];
        d.on_damage(&ctx(now, FrameClass::Partial));
        let late_now = target - 2 * MS;
        assert_eq!(
            d.on_damage(&ctx(late_now, FrameClass::FullFlat)),
            TimerAction::Keep
        );
        assert_eq!(
            d.state,
            ClockState::Armed {
                latch: target - 1_500_000,
                target,
                class: FrameClass::FullFlat
            }
        );
    }

    #[test]
    fn flip_re_arms_while_frames_are_wanted_and_goes_idle_otherwise() {
        let mut c = clock(400, 2_900);
        let t0 = 1_000 * MS;
        c.on_damage(&ctx(t0 + MS, FrameClass::FullFlat));
        let target = t0 + P;
        assert!(c.on_timer(target - 4_300_000));
        assert_eq!(c.frame_submitted(true), TimerAction::Clear);
        assert_eq!(
            c.state,
            ClockState::FlipPending {
                target,
                class: FrameClass::FullFlat
            }
        );
        let act = c.on_flip(target, &ctx(target + 50_000, FrameClass::FullFlat));
        assert!(!c.on_presented(target, target));
        assert_eq!(act, TimerAction::Set(target + P - 4_300_000));
        assert_eq!(c.last_vblank, target);
        c.frame_submitted(false);
        let act = c.on_flip(target + P, &ctx(target + P + 50_000, FrameClass::FullFlat));
        assert!(!c.on_presented(target + P, target + P));
        assert_eq!(act, TimerAction::Clear);
        assert_eq!(c.state, ClockState::Idle);
    }

    #[test]
    fn late_flips_grow_the_safety_margin_and_on_time_runs_shrink_it() {
        let mut c = clock(400, 2_900);
        let t0 = 1_000 * MS;
        c.on_damage(&ctx(t0 + MS, FrameClass::FullFlat));
        c.frame_submitted(true);
        c.on_flip(t0 + 2 * P, &ctx(t0 + 2 * P, FrameClass::FullFlat));
        assert!(c.on_presented(t0 + P, t0 + 2 * P));
        assert_eq!(c.missed, 1);
        assert_eq!(c.lead.safety_ns, 1_500_000);
        for _ in 0..10 {
            c.lead.record_flip(true);
        }
        assert_eq!(c.lead.safety_ns, SAFETY_MAX_NS, "capped at 3 ms");
        for _ in 0..600 {
            c.lead.record_flip(false);
        }
        assert_eq!(c.lead.safety_ns, SAFETY_MAX_NS - 100_000);
        for _ in 0..600 * 40 {
            c.lead.record_flip(false);
        }
        assert_eq!(c.lead.safety_ns, SAFETY_MIN_NS, "floored at 1 ms");
    }

    #[test]
    fn planned_orbit_uses_the_same_target_and_avoids_an_expiring_slot() {
        let mut c = clock(400, 2_900);
        let now = c.last_vblank;
        let mut input = ctx(now, FrameClass::Partial);
        input.orbit_phase = Some(0);
        assert_eq!(c.on_damage(&input), TimerAction::Set(now + MS));
        assert_eq!(c.target(), Some(now + P));
        c.frame_submitted(false);
        c.needs_frame = true;
        input.now += P;
        input.orbit_phase = Some(P - MS - MS / 2);
        assert_eq!(
            c.on_flip(now + P, &input),
            TimerAction::Set(now + P + MS + MS / 2)
        );
        assert_eq!(c.target(), Some(now + 2 * P));
    }

    #[test]
    fn nested_latch_lead_tracks_early_callbacks_without_extending_the_deadline() {
        let mut c = clock(400, 2_900);
        let t = 1_000 * MS;
        let early = ctx(t - 7 * MS, FrameClass::FullFlat);
        c.on_flip(t, &early);
        assert_eq!(c.lead_for(&early), 4_300_000);
        c.present_latency_ns = P;
        c.needs_frame = true;
        assert_eq!(c.on_flip(t, &early), TimerAction::Set(t + P - 11_300_000));
        assert_eq!(c.lead.gpu_estimate(early.class, 0), 2_900_000);
        assert!(c.on_presented(t + P, t + 2 * P + P / 2 + 1));
        c.needs_frame = false;
        for i in 1..=WINDOW as u64 {
            let v = t + i * P;
            c.on_flip(v, &ctx(v + MS, FrameClass::FullFlat));
        }
        assert_eq!(c.parent_advance_p95, 0);
    }

    #[test]
    fn nested_buffer_must_finish_before_the_parent_samples_it() {
        let mut c = clock(460, 2_600);
        c.present_latency_ns = P;
        c.needs_frame = true;
        let t = c.last_vblank;
        let next = t + P;
        let mut input = ctx(t - 4 * MS, FrameClass::FullFlat);
        // A 4 ms early callback leaves the child 8.06 ms before its
        // target for composition, GPU execution, safety and handoff.
        assert_eq!(c.on_flip(t, &input), TimerAction::Set(next - 8_060_000));
        assert_eq!(c.target(), Some(next));
        assert_eq!(c.lead.gpu_estimate(input.class, 0), 2_600_000);
        // The queue can be released exactly at the submit deadline.
        input.gpu_free_at = next - 7_600_000;
        assert!(c.fits_now(&input, next));
        assert_eq!(c.pick(&input, t + 1).1, next);
        input.gpu_free_at += 1;
        assert!(!c.fits_now(&input, next));
        assert_eq!(c.pick(&input, t + 1).1, next + P);
    }

    #[test]
    fn nested_lead_caps_at_one_period_and_leaves_display_planes_unchanged() {
        let mut c = clock(400, 10_000);
        let t = c.last_vblank;
        let input = ctx(t - 7 * MS, FrameClass::FullFlat);
        c.present_latency_ns = P;
        c.on_flip(t, &input);
        assert_eq!(c.lead_for(&input), P - MS);
        c.present_latency_ns = 0;
        assert_eq!(c.lead_for(&input), 11_400_000);
        assert_eq!(c.finish_margin_ns(), MS);
    }

    #[test]
    fn a_delayed_parent_callback_spends_only_existing_latch_slack() {
        let mut c = clock(400, 2_600);
        c.present_latency_ns = P;
        let class = FrameClass::FullFlat;
        c.on_damage(&ctx(c.last_vblank, class));
        for n in 1..=6 {
            let target = c.target().unwrap();
            c.frame_submitted(true);
            let ts = target + P;
            let input = ctx(ts - 4 * MS, class);
            let action = c.on_flip(ts, &input);
            let extra = (n * MS / 2).min(2 * MS);
            assert_eq!(c.parent_extra_ns, extra);
            assert_eq!(c.last_vblank, ts);
            assert_eq!(c.target(), Some(ts + P));
            assert_eq!(c.lead_for(&input), 8 * MS);
            assert_eq!(action, TimerAction::Set(ts + P - 8 * MS - extra));
            assert!(!c.on_presented(target, ts));
            assert_eq!(c.missed, 0);
            assert_eq!(c.lead.safety_ns, SAFETY_MIN_NS);
        }
        for _ in 0..PARENT_RECOVERY_FRAMES {
            let target = c.target().unwrap();
            c.frame_submitted(true);
            c.on_flip(target, &ctx(target - 4 * MS, class));
        }
        assert_eq!(c.parent_extra_ns, 2 * MS - MS / 8);
    }

    #[test]
    fn callback_slack_preserves_the_target_near_now_and_at_the_lead_cap() {
        let mut c = clock(400, 2_600);
        let target = c.last_vblank + P;
        let class = FrameClass::Partial;
        let input = ctx(target - 4 * MS - 100_000, class);
        c.parent_extra_ns = 2 * MS;
        assert_eq!(c.arm(&input, 0), TimerAction::Set(target - 4 * MS));
        c.present_latency_ns = P;
        assert_eq!(c.arm(&input, 0), TimerAction::Set(input.now));
        assert_eq!(c.target(), Some(target));
        let now = c.last_vblank;
        let spatial = ctx(now, FrameClass::Spatial);
        let usual = target - c.lead_for(&spatial);
        assert_eq!(c.arm(&spatial, 0), TimerAction::Set(usual));
        c.lead.gpu_p95[class as usize] = 18_000_000;
        assert_eq!(c.arm(&ctx(now, class), 0), TimerAction::Set(now + MS));
        assert_eq!(c.target(), Some(target));
    }

    #[test]
    fn ignore_parent_clock_calibration_large_gaps_and_unpaced_runs() {
        let mut c = FrameClock::new(P, None);
        c.present_latency_ns = P;
        let class = FrameClass::FullFlat;
        let input = ctx(100 * P, class);
        c.on_damage(&input);
        c.frame_submitted(false);
        c.on_flip(c.target().unwrap() + P, &input);
        assert_eq!(c.parent_extra_ns, 0);
        for (delay, unpaced) in [(P / 2, false), (2 * P, false), (P, true)] {
            let target = c.last_vblank + P;
            c.state = ClockState::FlipPending { target, class };
            c.unpaced = unpaced;
            c.on_flip(target + delay, &ctx(target + delay, class));
            assert_eq!(c.parent_extra_ns, 0);
        }
        c.unpaced = false;
        c.period_ns = 3 * MS;
        let target = c.last_vblank + c.period_ns;
        c.state = ClockState::FlipPending { target, class };
        c.on_flip(target + 3 * MS, &ctx(target + 3 * MS, class));
        assert_eq!(c.parent_extra_ns, 3 * MS / 8);
    }

    #[test]
    fn half_a_period_of_slack_before_a_flip_counts_as_late() {
        let mut c = clock(400, 2_900);
        let t0 = 1_000 * MS;
        c.on_damage(&ctx(t0 + MS, FrameClass::FullFlat));
        c.frame_submitted(false);
        assert!(
            !c.on_presented(t0 + P, t0 + P + P / 2 - 1),
            "jitter of the timestamp is not lateness"
        );
        assert!(c.on_presented(t0 + P, t0 + P + P / 2 + 1));
        c.present_latency_ns = P;
        assert!(!c.on_presented(t0 + P, t0 + 2 * P));
        assert!(c.on_presented(t0 + P, t0 + 3 * P));
    }

    #[test]
    fn a_pending_wake_keeps_one_timer_on_an_idle_output() {
        let mut c = clock(400, 2_900);
        let now = 1_000 * MS + MS;
        let at = now + 150 * MS;
        assert_eq!(c.request_wake(now, at), TimerAction::Set(at));
        assert_eq!(c.state, ClockState::Idle);
        assert!(!c.on_timer(at));
        assert!(c.take_due_wake(at));
        assert!(!c.take_due_wake(at), "taken once");
        assert_eq!(c.compose_idle(), TimerAction::Clear);
        c.on_damage(&ctx(now, FrameClass::Partial));
        assert_eq!(c.request_wake(now, at), TimerAction::Keep);
        assert_eq!(c.compose_idle(), TimerAction::Set(at));
    }

    #[test]
    fn unknown_phase_composes_at_once_and_learns_it_from_the_first_flip() {
        let mut c = FrameClock::new(P, None);
        let now = 5_000 * MS;
        assert_eq!(
            c.on_damage(&ctx(now, FrameClass::FullFlat)),
            TimerAction::Set(now)
        );
        assert!(c.on_timer(now));
        c.frame_submitted(true);
        let ts = now + 9 * MS;
        let target = c.target().unwrap();
        let act = c.on_flip(ts, &ctx(ts + 100_000, FrameClass::FullFlat));
        assert!(
            !c.on_presented(target, ts + 3 * P),
            "the first frame has no deadline to miss"
        );
        assert!(c.phase_known);
        let lead = c.lead_for(&ctx(0, FrameClass::FullFlat));
        assert_eq!(act, TimerAction::Set(ts + P - lead));
    }

    #[test]
    fn a_ready_flat_turn_spends_slack_without_moving_its_display_deadline() {
        for class in [FrameClass::Partial, FrameClass::FullFlat] {
            let mut c = clock(400, 2_500);
            let mut work = ctx(c.last_vblank, class);
            let action = c.on_damage(&work);
            let target = c.target().unwrap();
            let before = c.state;
            assert_eq!(c.ready_turn_latch(&work, action, None), action);
            c.lead.gpu_tail[class as usize] = 5_000_000;
            work.other_outputs_cpu = 1;
            assert_eq!(c.ready_turn_latch(&work, action, None), action);
            work.other_outputs_cpu = 0;
            let spatial = ctx(work.now, FrameClass::Spatial);
            assert_eq!(c.ready_turn_latch(&spatial, action, None), action);
            assert_eq!(c.state, before);

            work.gpu_free_at = work.now + 2 * MS;
            work.paced_until = work.now + 3 * MS;
            let until = work.now + 4 * MS;
            assert_eq!(c.ready_turn_latch(&work, action, Some(until)), TimerAction::Set(until));
            assert_eq!(c.ready_turn_latch(&work, TimerAction::Keep, None),
                       TimerAction::Set(work.paced_until));
            work.paced_until = 0;
            assert_eq!(c.ready_turn_latch(&work, TimerAction::Keep, None),
                       TimerAction::Set(work.gpu_free_at));
            assert_eq!(c.target(), Some(target));
            c.frame_submitted(true);
            assert_eq!(c.ready_turn_latch(&work, TimerAction::Keep, None), TimerAction::Keep);
            work.now = target;
            work.gpu_free_at = 0;
            c.lead.gpu_tail[class as usize] = 0;
            c.lead.record_flip(true);
            let after = c.on_flip(target, &work);
            assert_eq!(c.ready_turn_latch(&work, after, None), TimerAction::Set(target + MS));
            assert_eq!(c.target(), Some(target + P));
        }
    }

    #[test]
    fn a_nested_repaint_can_include_the_button_reply_without_moving_its_target() {
        let mut c = clock(400, 2_500);
        c.at_once_when_idle = true;
        c.present_latency_ns = P;
        c.last_vblank = 100 * P;
        for now in [101 * P - 2 * MS, 101 * P + 100_000] {
            let mut c = c.clone();
            let paint = ctx(now, FrameClass::FullFlat);
            let (latest, target) = c.pick(&paint, 0);
            assert_eq!(target, 102 * P);
            let TimerAction::Set(latch) = c.on_turn_damage(&paint, true, None) else {
                panic!("the repaint needs a timer");
            };
            assert!(latch > now && latch <= latest);
            assert_eq!(latch, 101 * P + P / 4);
            let reply = ctx(101 * P + MS, FrameClass::FullFlat);
            assert!(!c.on_timer(reply.now));
            assert_eq!(c.on_damage(&reply), TimerAction::Keep);
            assert_eq!(c.target(), Some(target));
            assert!(c.on_timer(latch));
            c.frame_submitted(false);
            assert_eq!(
                c.on_flip(target, &ctx(target, FrameClass::FullFlat)),
                TimerAction::Clear
            );
        }
    }

    #[test]
    fn native_button_after_two_idle_periods_can_join_the_original_target() {
        let mut base = clock(400, 2_500);
        base.at_once_when_idle = true;
        base.present_latency_ns = P;
        base.last_vblank = 100 * P;
        let boundary = 102 * P;
        let paint = ctx(boundary + MS / 2, FrameClass::FullFlat);
        let (latest, target) = base.pick(&paint, 0);
        assert_eq!(target, boundary + P);
        for repeat in [false, true] {
            for deadline in [None, Some(paint.now)] {
                let mut c = base.clone();
                let timer = c.on_turn_damage(&paint, repeat, deadline);
                assert_eq!(timer, TimerAction::Set(paint.now));
                assert_eq!(c.target(), Some(target));
            }
            for sent in [boundary - MS / 2, boundary + MS / 4] {
                let until = sent + P / 4;
                let mut c = base.clone();
                let latch = (boundary + P / 4).min(until).min(latest);
                let timer = c.on_turn_damage(&paint, repeat, Some(until));
                assert_eq!(timer, TimerAction::Set(latch));
                let reply = ctx(boundary + 2 * MS, FrameClass::FullFlat);
                assert!(!c.on_timer(reply.now));
                assert_eq!(c.on_damage(&reply), TimerAction::Keep);
                let early = c.local_latch(&reply, TimerAction::Keep, true);
                assert_eq!(early, TimerAction::Set(reply.now));
                assert_eq!(c.target(), Some(target));
                assert!(c.on_timer(reply.now));
            }
        }
    }

    #[test]
    fn native_button_reply_keeps_its_target_on_both_sides_of_the_parent_callback() {
        for after_callback in [false, true] {
            let mut c = clock(400, 2_600);
            c.present_latency_ns = P;
            c.at_once_when_idle = true;
            let class = FrameClass::FullFlat;
            let start = c.last_vblank;
            c.on_damage(&ctx(start, class));
            let ts = c.target().unwrap();
            c.frame_submitted(true);
            let mut input = ctx(ts + MS, class);
            let mut action = c.on_flip(ts, &input);
            let target = ts + P;
            let TimerAction::Set(late) = action else {
                panic!("missing repaint");
            };
            assert!(late > ts + P / 4);
            if after_callback {
                input.now = ts + 3 * MS;
                action = c.on_damage(&input);
                assert_eq!(action, TimerAction::Keep);
            }
            let early = ts + P / 4;
            assert_eq!(c.local_latch(&input, action, false), TimerAction::Set(early));
            assert_eq!(c.target(), Some(target));
            assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
            assert!(!c.on_timer(early - 1));
            assert!(c.on_timer(early));
            c.frame_submitted(false);
            assert_eq!(c.on_flip(target, &ctx(target, class)), TimerAction::Clear);
        }
    }

    #[test]
    fn a_ready_reply_can_use_the_rest_of_the_chosen_refresh() {
        let mut c = clock(400, 2_600);
        c.at_once_when_idle = true;
        c.present_latency_ns = P;
        let ts = c.last_vblank;
        let mut input = ctx(ts - MS, FrameClass::FullFlat);
        input.paced_until = ts;
        let action = c.arm(&input, ts + 1);
        assert_eq!(c.target(), Some(ts + P));
        let first = c.local_latch(&input, action, false);
        assert_eq!(first, TimerAction::Set(ts + P / 4));
        input.gpu_free_at = ts + 2 * MS;
        let second = c.local_latch(&input, first, true);
        assert_eq!(second, TimerAction::Set(ts + 2 * MS));
        input.gpu_free_at = ts;
        let earlier = c.local_latch(&input, second, true);
        assert_eq!(earlier, TimerAction::Set(ts + MS));
        assert_eq!(c.target(), Some(ts + P));
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
        assert!(c.on_timer(ts + MS));
    }

    #[test]
    fn first_upload_reprices_an_armed_flat_frame_without_retargeting_it() {
        let mut c = clock(400, 2_600);
        c.at_once_when_idle = true;
        c.present_latency_ns = P;
        let class = FrameClass::FullFlat;
        let ts = c.last_vblank;
        let mut input = ctx(ts + MS, class);
        let TimerAction::Set(late) = c.arm(&input, ts + 1) else {
            panic!("missing ordinary flat latch");
        };
        // A target started on the memory worker. Even when its GPU
        // estimate is still zero it could be ready at composition.
        let early = ts + P / 4;
        assert!(late > early);
        assert_eq!(c.on_damage(&input), TimerAction::Keep);
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Set(early));
        // The worker returns in time for this same frame. Account for
        // the new estimate, including when it is larger than the reserve.
        input.now = ts + 2 * MS;
        input.governor_predicted = 12_000_000;
        let earlier = ts + P - c.lead_for(&input);
        assert!(input.now < earlier && earlier < early);
        assert_eq!(c.on_damage(&input), TimerAction::Keep);
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Set(earlier));
        assert_eq!(c.target(), Some(ts + P));
        input.governor_predicted = 0;
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
        assert!(c.on_timer(earlier));
    }

    #[test]
    fn native_button_latch_respects_gpu_availability_and_program_pacing() {
        let mut c = clock(400, 2_600);
        c.at_once_when_idle = true;
        let class = FrameClass::FullFlat;
        let ts = c.last_vblank;
        let mut input = ctx(ts + MS, class);
        assert_eq!(c.local_latch(&input, TimerAction::Clear, false), TimerAction::Clear);
        let normal = ts + 10 * MS;
        c.state = ClockState::Armed {
            latch: normal,
            target: ts + P,
            class,
        };
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
        c.present_latency_ns = P;
        input.orbit_phase = Some(0);
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
        input.orbit_phase = None;
        input.class = FrameClass::Spatial;
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
        input.class = class;
        input.gpu_free_at = ts + 6 * MS;
        input.paced_until = ts + 7 * MS;
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Set(ts + 7 * MS));
        input.paced_until = 0;
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Set(ts + 6 * MS));
        input.now = ts + 8 * MS;
        assert_eq!(c.local_latch(&input, TimerAction::Keep, false), TimerAction::Keep);
        assert_eq!(c.target(), Some(ts + P));
    }

    #[test]
    fn an_idle_or_new_turn_is_immediate_and_a_repeat_never_waits_past_the_lead() {
        let mut c = clock(600, 12_000);
        c.at_once_when_idle = true;
        c.present_latency_ns = P;
        c.last_vblank = 100 * P;
        let paint = ctx(101 * P + MS, FrameClass::FullFlat);
        let (latest, target) = c.pick(&paint, 0);
        let TimerAction::Set(latch) = c.on_turn_damage(&paint, true, None) else {
            panic!("the repaint needs a timer");
        };
        assert!(latch >= paint.now && latch <= latest);
        assert_eq!(c.target(), Some(target));
        c.compose_idle();
        assert_eq!(c.on_damage(&paint), TimerAction::Set(paint.now));
        c.compose_idle();
        let idle = ctx(104 * P, FrameClass::FullFlat);
        assert_eq!(c.on_turn_damage(&idle, true, None), TimerAction::Set(idle.now));
        c.compose_idle();
        c.present_latency_ns = 0;
        assert_eq!(c.on_turn_damage(&paint, true, None), TimerAction::Set(paint.now));
    }

    #[test]
    fn a_host_that_shows_at_once_gets_its_first_frame_at_once_and_later_ones_at_the_late_latch() {
        let mut c = clock(300, 2_000);
        c.at_once_when_idle = true;
        c.last_vblank = 100 * P;
        let now = 100 * P + 3 * MS;
        let a = c.on_damage(&ctx(now, FrameClass::Partial));
        assert_eq!(a, TimerAction::Set(now));
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: now,
                target: 101 * P,
                class: FrameClass::Partial
            }
        );
        assert!(c.on_timer(now));
        c.frame_submitted(true);
        let lead = c.lead_for(&ctx(now, FrameClass::Partial));
        let a = c.on_flip(100 * P, &ctx(now + MS, FrameClass::Partial));
        assert_eq!(a, TimerAction::Set(101 * P - lead));
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: 101 * P - lead,
                target: 101 * P,
                class: FrameClass::Partial
            }
        );
    }

    #[test]
    fn deferred_compose_without_a_phase_waits_one_period_instead_of_spinning() {
        let mut c = FrameClock::new(P, None);
        let now = 5_000 * MS;
        assert_eq!(
            c.on_damage(&ctx(now, FrameClass::FullFlat)),
            TimerAction::Set(now)
        );
        assert_eq!(
            c.compose_deferred(&ctx(now, FrameClass::FullFlat)),
            TimerAction::Set(now + P)
        );
        assert!(!c.on_timer(now + 1));
        assert!(c.on_timer(now + P));
    }

    #[test]
    fn deferred_compose_moves_to_the_following_vblank() {
        let mut c = clock(400, 2_900);
        let t0 = 1_000 * MS;
        c.on_damage(&ctx(t0 + MS, FrameClass::FullFlat));
        let target = t0 + P;
        let act = c.compose_deferred(&ctx(target - 4_300_000, FrameClass::FullFlat));
        assert_eq!(act, TimerAction::Set(target + P - 4_300_000));
        assert_eq!(c.target(), Some(target + P));
    }

    #[test]
    fn a_cheap_frame_is_latched_before_another_outputs_heavy_frame() {
        let t0 = 1_000 * MS;
        let mut heavy = FrameClock::new(P, Some(t0));
        heavy.lead.cpu_p95 = [1_000_000; 3];
        heavy.lead.gpu_p95 = [9_800_000, 9_800_000, 6_000_000];
        let mut cheap = FrameClock::new(P, Some(t0 + 6 * MS));
        cheap.lead.cpu_p95 = [250_000; 3];
        cheap.lead.gpu_p95 = [100_000; 3];

        heavy.on_damage(&ArmCtx {
            governor_predicted: 9_800_000,
            ..ctx(t0 + 100_000, FrameClass::Spatial)
        });
        cheap.on_damage(&ctx(t0 + 100_000, FrameClass::Partial));
        let heavy_latch = t0 + P - 11_800_000;
        assert_eq!(
            heavy.state,
            ClockState::Armed {
                latch: heavy_latch,
                target: t0 + P,
                class: FrameClass::Spatial
            }
        );
        let ClockState::Armed {
            latch: cheap_latch,
            target: cheap_target,
            ..
        } = cheap.state
        else {
            panic!()
        };
        assert_eq!(cheap_target, t0 + 6 * MS);
        assert!(cheap_latch < heavy_latch, "this one already runs first");

        let mut cheap = FrameClock::new(P, Some(t0 + 8 * MS - P));
        cheap.lead.cpu_p95 = [250_000; 3];
        cheap.lead.gpu_p95 = [100_000; 3];
        cheap.on_damage(&ctx(t0 + 100_000, FrameClass::Partial));
        let ClockState::Armed { latch, target, .. } = cheap.state else {
            panic!()
        };
        assert_eq!((latch, target), (t0 + 8 * MS - 1_500_000, t0 + 8 * MS));
        let mut clocks = [heavy.clone(), cheap];
        let moved = look_ahead(&mut clocks, |c| c, 0, t0 + 100_000, &[9_800_000, 0]);
        assert_eq!(moved, 0b10);
        assert_eq!(
            clocks[1].state,
            ClockState::Armed {
                latch: heavy_latch - 250_000,
                target,
                class: FrameClass::Partial
            }
        );

        let mut clocks2 = [clocks[1].clone(), heavy];
        assert_eq!(look_ahead(&mut clocks2, |c| c, 0, t0, &[0, 0]), 0);
    }

    #[test]
    fn a_spatial_frame_leads_by_its_tail_or_its_prediction() {
        let mut c = FrameClock::new(P, Some(1_000 * MS));
        c.lead.gpu_p95 = [2_000_000, 2_000_000, 4_000_000];
        assert_eq!(c.lead.gpu_estimate(FrameClass::Spatial, 0), 6_000_000);
        assert_eq!(
            c.lead.gpu_estimate(FrameClass::Spatial, 7_000_000),
            7_000_000
        );
        assert_eq!(c.lead.gpu_estimate(FrameClass::FullFlat, 0), 2_000_000);
        c.lead.gpu_p95[2] = u32::MAX;
        assert_eq!(
            c.lead.gpu_estimate(FrameClass::Spatial, 0),
            u32::MAX,
            "saturates"
        );
    }

    #[test]
    fn an_unpaced_clock_composes_at_once_for_the_next_vblank() {
        let mut c = clock(400, 6_000);
        c.unpaced = true;
        let now = 1_000 * MS + 3 * P + 5 * MS;
        let mut x = ctx(now, FrameClass::FullFlat);
        x.gpu_free_at = now + 20 * MS;
        let act = c.on_damage(&x);
        assert_eq!(act, TimerAction::Set(now));
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: now,
                target: 1_000 * MS + 4 * P,
                class: FrameClass::FullFlat
            }
        );
    }

    /// DW-7: a flip handled after the next vblank's latch still gets that vblank, composed at once,
    /// while the frame's measured cost fits before it; beyond that, the vblank after.
    #[test]
    fn a_flip_handled_after_the_next_latch_still_gets_the_next_vblank_while_the_frame_fits() {
        let t0 = 1_000 * MS;
        let flip_handled_after = |late_by: u64| {
            let mut c = clock(1_000, 10_000);
            c.on_damage(&ctx(t0 - P + 100_000, FrameClass::Spatial));
            c.frame_submitted(true);
            let act = c.on_flip(t0, &ctx(t0 + late_by, FrameClass::Spatial));
            (c, act)
        };
        let (c, act) = flip_handled_after(500_000);
        assert_eq!((act, c.target()), (TimerAction::Set(t0 + MS), Some(t0 + P)));
        let (c, act) = flip_handled_after(1_500_000);
        assert_eq!(act, TimerAction::Set(t0 + 1_500_000));
        assert_eq!(
            c.state,
            ClockState::Armed {
                latch: t0 + 1_500_000,
                target: t0 + P,
                class: FrameClass::Spatial
            }
        );
        let (c, act) = flip_handled_after(6_000_000);
        assert_eq!(
            (act, c.target()),
            (TimerAction::Set(t0 + P + MS), Some(t0 + 2 * P))
        );
    }

    /// DW-7: the queue rule takes the GPU estimate capped like the lead, so an estimate above the
    /// period does not hold the frame from a free queue's next vblank.
    #[test]
    fn an_estimate_above_the_period_does_not_hold_a_frame_from_a_free_queue() {
        let mut c = clock(1_000, 6_000);
        let ts = 1_000 * MS + 5 * P;
        c.needs_frame = true;
        c.state = ClockState::FlipPending {
            target: ts,
            class: FrameClass::Spatial,
        };
        let a = ArmCtx {
            governor_predicted: 18_000_000,
            gpu_free_at: ts - 70_000,
            ..ctx(ts + 20_000, FrameClass::Spatial)
        };
        assert_eq!(c.on_flip(ts, &a), TimerAction::Set(ts + MS));
        assert_eq!(c.target(), Some(ts + P));
        let mut d = clock(1_000, 6_000);
        d.needs_frame = true;
        d.state = ClockState::FlipPending {
            target: ts,
            class: FrameClass::Spatial,
        };
        let busy = ArmCtx {
            gpu_free_at: ts + 8 * MS,
            ..a
        };
        d.on_flip(ts, &busy);
        assert_eq!(d.target(), Some(ts + 2 * P));
    }

    /// DW-8: a frame that missed its vblank on the GPU leads the next frames of its class by its
    /// time while it is among their last 60, at most half the period; spatial frames keep DR-23's
    /// rule and other classes are unaffected.
    #[test]
    fn a_late_frames_time_leads_the_next_frames_of_its_class_for_a_window() {
        let mut e = LeadEstimator::new();
        e.cpu_p95 = [300_000; 3];
        for _ in 0..60 {
            e.record_gpu(FrameClass::FullFlat, 1_100_000);
        }
        let base = e.lead(FrameClass::FullFlat, 0, 0, P);
        assert_eq!(base, 300_000 + 1_100_000 + 1_000_000);
        e.record_gpu(FrameClass::FullFlat, 4_200_000);
        assert_eq!(e.lead(FrameClass::FullFlat, 0, 0, P), base);
        e.record_late_gpu(FrameClass::FullFlat, 4_200_000);
        let held = 300_000 + 4_200_000 + 1_000_000;
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            held,
            "the frame right after"
        );
        for _ in 0..59 {
            e.record_gpu(FrameClass::FullFlat, 1_100_000);
        }
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            held,
            "59 frames later"
        );
        e.record_gpu(FrameClass::FullFlat, 1_100_000);
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            base,
            "out of the window"
        );
        e.record_late_gpu(FrameClass::FullFlat, 14_000_000);
        assert_eq!(
            e.lead(FrameClass::FullFlat, 0, 0, P),
            300_000 + P / 2 + 1_000_000
        );
        assert_eq!(
            e.lead(FrameClass::Partial, 0, 0, P),
            300_000 + 1_000_000 + 1_000_000
        );
        for _ in 0..60 {
            e.record_gpu(FrameClass::Spatial, 2_000_000);
        }
        e.record_late_gpu(FrameClass::Spatial, 12_000_000);
        assert_eq!(
            e.lead(FrameClass::Spatial, 0, 0, P),
            300_000 + 3_000_000 + 1_000_000
        );
    }

    #[test]
    fn gpu_queue_model() {
        let mut q = GpuQueue::default();
        q.submitted(100 * MS, 3_000_000);
        assert_eq!(q.free_at, 103 * MS);
        q.submitted(101 * MS, 500_000);
        assert_eq!(q.free_at, 103 * MS + 500_000);
        q.completed(102 * MS, 3_000_000);
        assert_eq!(q.free_at, 102 * MS + 500_000);
        q.completed(102 * MS + 200_000, 500_000);
        assert_eq!(q.free_at, 102 * MS + 200_000);
        q.submitted(200 * MS, 1_000_000);
        assert_eq!(q.free_at, 201 * MS);
    }
}
