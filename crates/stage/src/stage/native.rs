use super::*;
use std::cell::Cell;
use std::thread;
use std::time::Duration;

pub(super) type Timer = Cell<Option<Ns>>;

pub(super) fn set_timer(timer: &Timer, action: TimerAction) {
    match action {
        TimerAction::Keep => {}
        TimerAction::Clear => timer.set(None),
        TimerAction::Set(at) => timer.set(Some(at)),
    }
}

impl<H: Host> Stage<H> {
    fn wait_for_work(&mut self) {
        self.links.wake.arm();
        if !self.has_mail() && self.clock_step.is_none() && !self.host.wants_poll() {
            let now = now_ns();
            let pipelines = (!self.spatial.scale.views.is_empty()
                && !self.gfx.world_pipelines_made())
            .then_some(now + NS_PER_SEC / 60);
            let deadline = self
                .outputs
                .iter()
                .filter_map(|out| out.timer.get())
                .chain(self.input_deadline())
                .chain(self.host.wake_deadline())
                .chain(pipelines)
                .min();
            match deadline {
                Some(at) if at > now => thread::park_timeout(Duration::from_nanos(at - now)),
                Some(_) => {}
                None => thread::park(),
            }
            self.stats.woke();
        }
        self.links.wake.disarm();
    }

    fn collect_frames(&mut self) {
        let reached = self.gfx.timeline_reached();
        if let gfx::Gfx::Vulkan(gfx) = &self.gfx
            && gfx.frames.fence_failures().unwrap_or(0) != 0
        {
            self.status.fatal.store(true, Ordering::Relaxed);
            self.stop = true;
            return;
        }
        while let Some((slot, _)) = self
            .in_flight
            .iter()
            .enumerate()
            .filter_map(|(slot, frame)| Some((slot, frame.as_ref()?.serial)))
            .filter(|&(_, serial)| serial <= reached)
            .min_by_key(|&(_, serial)| serial)
        {
            let f = self.in_flight[slot].take().unwrap();
            self.frame_completed(f.serial, slot, f.output, f.class, f.predicted_ns);
        }
    }

    pub fn run_with<E: crate::surfaces::StageExtension<H>>(&mut self, ext: &mut E) -> StageReport {
        self.stats.register();
        self.arm_dirty(now_ns());
        while !self.stop {
            self.collect_frames();
            self.on_host();
            if self.host.disconnected() {
                self.status.fatal.store(true, Ordering::Relaxed);
                break;
            }
            let now = now_ns();
            let mut timers = 0;
            for (i, out) in self.outputs.iter().enumerate() {
                if out.timer.get().is_some_and(|at| at <= now) {
                    timers |= 1 << i;
                    out.timer.set(None);
                }
            }
            let (timers, _) = self.virtual_due(timers, 0);
            self.on_timers(timers);
            self.on_ctl();
            self.input_tick();
            self.compose_due();
            ext.dispatch(self, now_ns());
            self.arm_dirty(now_ns());
            self.compose_due();
            self.on_mail();
            self.compose_due();
            self.tell_window_outputs();
            if !self.surfaces.events.is_empty() {
                let mut events = std::mem::take(&mut self.surfaces.events);
                ext.surface_events(self, &events);
                events.clear();
                self.surfaces.events = events;
            }
            if !self.seat.program.is_empty() {
                let mut events = std::mem::take(&mut self.seat.program);
                ext.program_input(self, &events);
                events.clear();
                self.seat.program = events;
            }
            self.screenshot_events();
            self.guest_capture_events();
            if !self.surfaces.captures.events.is_empty() {
                let events = std::mem::take(&mut self.surfaces.captures.events);
                ext.capture_events(self, &events);
            }
            ext.file_gestures(self);
            self.pump_batches();
            self.stats.worked();
            self.step_clock();
            if !self.stop {
                self.wait_for_work();
            }
        }
        self.report()
    }
}
