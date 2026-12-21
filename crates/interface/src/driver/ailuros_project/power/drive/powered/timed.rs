//! The named study is always offline. Only an explicit one-shot operator
//! action can construct Live. Captures have an independent evidence path.
use super::*;
use crate::driver::ailuros_project::studies::{self, Generated, jobs};
use lince_ailuros::{
    firmware,
    serial::{
        self, Cancellation,
        timed::{Feedback, Live, Tick},
    },
};
use std::{cell::RefCell, time::SystemTime};

const SCHEMA: &str = "isolated-controller/1";
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Timing {
    powered: String,
    folder: String,
    period: u64,
    stop: u64,
}

struct Bench {
    rig: Rig,
    c: Spec,
    timing: Timing,
}
impl Timing {
    fn check(&self, c: &Spec) -> Result<(), String> {
        c.check()?;
        if !(20_000_000..=500_000_000).contains(&self.period)
            || self.period % c.step != 0
            || c.end() % self.period != 0
            || c.end() < 2 * self.period
            || c.end() > 30_000_000_000
            || self.stop >= c.end()
            || self.stop % self.period != 0
        {
            return Err("Choose a 20 to 500 ms controller period in whole Powered travel steps. Use 2 or more whole periods up to 30 s and put stop on a period boundary before the end.".into());
        }
        Ok(())
    }
    fn bind(&self, s: &Session, key: &Key) -> Result<(Bench, Inputs), String> {
        let source = Key::new(Run::KIND, &self.powered)?;
        let c = source.read::<Spec>(s)?;
        self.check(&c)?;
        let mut read = key.inputs(s, [source.path(), firmware::PATH.into()])?;
        let controllers = firmware::Controllers::read(s.bytes_of(firmware::PATH))?;
        let target = controllers
            .all()
            .iter()
            .find(|t| t.folder == self.folder)
            .ok_or("Choose the folder of an isolated bench controller in Rust firmware.")?;
        let (board, chip, pins) =
            crate::driver::ailuros_project::firmware::target_and_pins(s, target)?;
        let fixed = firmware::isolated_bindings();
        if chip != lince_ailuros::profile::Chip::Esp32C3 || board.transport != "wired"
            || pins.by_signal.len() != fixed.by_signal.len()
            || fixed.by_signal.iter().any(|(name, pin)| {
                pins.by_signal.get(name).is_none_or(|b| b.gpio != pin.gpio || b.role != pin.role)
            })
        {
            return Err("Choose the isolated wired C3 fixture with its serial and disconnect pins.".into());
        }
        for name in ["src/main.rs", "src/loopback.rs", "src/lib.rs", "src/motion.rs",
            "pins.json", "target.json", "board.json", "Cargo.toml", "Cargo.lock"]
        {
            read.add(s, &target.path(name))?;
        }
        let prefix = target.path("");
        for path in s.sources().keys().filter(|path| {
            path.strip_prefix(&prefix).is_some_and(|inside| {
                !inside.starts_with(firmware::record::BUILD) && !firmware::origin::is_device_record(inside)
            })
        }) {
            read.add(s, path)?;
        }
        let rig = Rig::read(s, &c, &mut read)?;
        Ok((
            Bench {
                rig,
                c,
                timing: self.clone(),
            },
            read,
        ))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Capture {
    schema: String,
    name: String,
    inputs: Inputs,
    started_unix_ms: u64,
    ticks: Vec<Tick>,
    ended: String,
}
fn path(key: &Key) -> String {
    format!("evidence/controller/{}.json", key.id)
}
fn feedback(
    speed: [f64; 2],
    rail: f64,
    ns: u64,
    p: &Timing,
    latch: bool,
) -> Result<Feedback, String> {
    Feedback::from_si(speed, rail, latch || ns >= p.stop)
}

/// The reply for period n is available for period n+1. Missing and
/// late replies latch zero. Physical outputs are outside this interface.
fn next(t: &Tick, period: u64, latched: &mut bool) -> [f64; 2] {
    *latched |= t.input.stop || t.stopped == Some(true) || !t.accepted(period) || t.overrun(period);
    if *latched {
        [0.; 2]
    } else {
        t.response.unwrap_or([0; 2]).map(|x| f64::from(x) * 0.0001)
    }
}

// A capture may only advance. The offline study has no link to this clock.
trait CaptureClock {
    fn next(&mut self, input: Feedback) -> Result<Tick, String>;
    fn now(&self) -> u64;
}

impl CaptureClock for Live {
    fn next(&mut self, input: Feedback) -> Result<Tick, String> {
        Live::next(self, input)
    }
    fn now(&self) -> u64 {
        Live::now(self)
    }
}

impl Bench {
    fn record(
        &self,
        live: &mut impl CaptureClock,
        key: &Key,
        read: Inputs,
    ) -> Result<Generated, String> {
        let started_unix_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_millis() as u64;
        let mut capture = Capture {
            schema: SCHEMA.into(),
            name: key.id.clone(),
            inputs: read.clone(),
            started_unix_ms,
            ticks: vec![],
            ended: "Complete".into(),
        };
        let dt = self.c.step as f64 * 1e-9;
        let mut ground = self.rig.base.initial(dt)?;
        let mut state = State::default();
        let mut rail = self.rig.axle.supply_v - self.rig.axle.other_a * self.rig.axle.shared_ohm;
        let mut duty = [0.; 2];
        let mut latch = false;
        while state.ns < self.c.end() {
            let input = feedback(state.speed, rail, state.ns, &self.timing, latch)?;
            let mut tick = match live.next(input) {
                Ok(tick) => tick,
                Err(e) => {
                    capture.ended = e;
                    break;
                }
            };
            let end = state.ns + self.timing.period;
            while state.ns < end {
                let (out, motion) =
                    self.rig
                        .advance(state, &ground, state.ns + self.c.step, duty)?;
                if motion.separated.contains(&true)
                    || motion.tipping
                    || out.rail_v <= 0.
                    || out.mid_rail_v <= 0.
                {
                    return Err(format!(
                        "Prediction left its support or voltage range at {} ns.",
                        out.state.ns
                    ));
                }
                state = out.state;
                ground = motion;
                rail = out.rail_v;
            }
            tick.model_done_ns = live.now();
            duty = next(&tick, self.timing.period, &mut latch);
            let end = tick.error.clone();
            capture.ticks.push(tick);
            if let Some(error) = end {
                capture.ended = error;
                break;
            }
        }
        if capture.ticks.is_empty() {
            return Err(capture.ended);
        }
        Ok(Generated {
            files: vec![],
            path: path(key),
            inputs: read,
            producer: SCHEMA.into(),
            bytes: serde_json::to_vec(&capture).map_err(|e| e.to_string())?,
        })
    }
    fn replay(&self, record: &Capture) -> Result<(Report, Vec<Point>), String> {
        let period = self.timing.period;
        self.timing.check(&self.c)?;
        if record.schema != SCHEMA
            || record.ticks.is_empty()
            || record.ticks.len() as u64 > self.c.end() / period
            || record.ticks.windows(2).any(|p| p[0].model_done_ns > p[1].dispatch_ns)
            || record.ended.trim().is_empty()
            || record.ended == "Complete" && (record.ticks.len() as u64 != self.c.end() / period
                || record.ticks.iter().any(|t| t.error.is_some()))
        {
            return Err("Capture length or protocol disagrees with this bench.".into());
        }
        let mut c = self.c.clone();
        c.steps = (record.ticks.len() as u64 * period / c.step) as u32;
        c.commands.clear();
        let mut duty = [0.; 2];
        let mut latch = false;
        let mut old = None;
        let mut rows = Vec::new();
        let mut peak = 0i128;
        let mut missed = 0;
        let mut late = 0;
        let mut discarded = 0u64;
        for (i, t) in record.ticks.iter().enumerate() {
            let ns = i as u64 * period;
            if t.input.stop != (latch || ns >= self.timing.stop) {
                return Err(format!("Divergent stop input at {ns} ns."));
            }
            t.check(period, i as u32 + 1, t.input, old)?;
            c.commands.push(Command { ns, duty });
            duty = next(t, period, &mut latch);
            let device = old
                .zip(t.device_us)
                .map(|(a, b)| (i128::from(b) - i128::from(a)) * 1000 - i128::from(period));
            old = t.device_us;
            peak = peak.max(t.jitter().abs());
            if !t.accepted(period) {
                missed += 1
            }
            if t.overrun(period) {
                late += 1
            }
            discarded += u64::from(t.discarded);
            rows.push(format!("Sample {} · due {ns} ns · dispatch {} ns · jitter {} ns · finish {} ns · model done {} ns · overrun {}\nController {:?} µs · period error {:?} ns · {:?} mrad/s · {} mV · stop {} · reply {:?} /10000 · discarded {} · {}",
                t.seq,t.dispatch_ns,t.jitter(),t.finish_ns,t.model_done_ns,t.overrun(period),t.device_us,device,t.input.speed,t.input.mv,t.input.stop,t.response,t.discarded,t.error.as_deref().unwrap_or("received")));
        }
        c.check()?;
        let (travel, points) = run(&c, &self.rig)?;
        travel.require_complete(&c)?;
        for t in &record.ticks {
            let f = travel
                .frames
                .get((t.due_ns / c.step) as usize)
                .ok_or("Missing feedback timestamp.")?;
            if Feedback::from_si(f.omega, f.rail_v, t.input.stop)? != t.input {
                return Err(format!(
                    "First divergent simulated feedback at {} ns.",
                    t.due_ns
                ));
            }
        }
        let summary = format!(
            "Offline replay · {} · matching simulated feedback at {} samples · {missed} dropped · {discarded} foreign or stale replies · {late} overruns · peak host dispatch jitter {peak} ns\nStarted near Unix {} ms · {} · device timestamps are relative to device boot. No clock synchronization or physical stopping evidence.\n{}",
            self.timing.folder,
            record.ticks.len(),
            record.started_unix_ms,
            record.ended,
            travel.summary
        );
        Ok((
            Report {
                summary,
                rows,
                travel,
            },
            points,
        ))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    summary: String,
    rows: Vec<String>,
    travel: Travel,
}
struct Offline;
impl Study<4> for Offline {
    type Config = Timing;
    type Output = Report;
    const KIND: &'static str = "timed";
    const TITLE: &'static str = "Controller replay";
    const BUDGET_MS: u64 = 30000;
    fn parse(&self, _: &Shared, [powered, folder, p, stop]: [String; 4]) -> Result<Timing, String> {
        Ok(Timing {
            powered,
            folder,
            period: p.parse().map_err(|_| "Give period ns.")?,
            stop: stop.parse().map_err(|_| "Give stop ns.")?,
        })
    }
    fn fields(&self, c: &Timing) -> [String; 4] {
        [
            c.powered.clone(),
            c.folder.clone(),
            c.period.to_string(),
            c.stop.to_string(),
        ]
    }
    fn destination(&self, s: &Session, key: &Key, c: &Timing) -> Result<(), String> {
        if s.bytes_of(&path(key)).is_some() && key.read::<Timing>(s)? != *c {
            return Err(
                "Keep the captured configuration. Use a new study name for changes.".into(),
            );
        }
        Ok(())
    }
    fn prepare(&self, s: &Session, key: Key, c: Timing) -> Result<Job, String> {
        let (bench, mut read) = c.bind(s, &key)?;
        let file = path(&key);
        let capture =
            studies::decode::<Capture>(s.bytes_of(&file).ok_or(
                "Capture from the disconnected fixture first. Replay never opens a device.",
            )?)?;
        if capture.name != key.id || capture.inputs != read {
            return Err("The controller or simulated assembly inputs changed. Retain this capture with its original revision.".into());
        }
        read.add(s, &file)?;
        Ok(Box::new(move || {
            let (out, points) = bench.replay(&capture)?;
            key.produce(read, "timed-controller-replay/1", out, points)
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Timing,
        f: &Field<Report>,
        q: &str,
    ) -> Result<String, String> {
        if q.is_empty() || q == "summary" {
            return Ok(f.data.summary.clone());
        }
        if let Some(index) = q.strip_prefix("sample ") {
            let i = index
                .parse::<usize>()
                .ok()
                .and_then(|v| v.checked_sub(1))
                .ok_or("Samples start at 1.")?;
            return f.data.rows.get(i).cloned().ok_or("No such sample.".into());
        }
        let t = q
            .parse::<u64>()
            .map_err(|_| "Inspect summary, sample followed by a number, or motion time in ns.")?;
        Ok(f.data
            .travel
            .frames
            .iter()
            .find(|f| f.ns == t)
            .ok_or("No such motion time.")?
            .text())
    }
}

#[derive(Default)]
struct StopOnClose(RefCell<Option<Cancellation>>);
impl StopOnClose {
    fn stop(&self) {
        if let Some(cancel) = self.0.borrow_mut().take() {
            cancel.cancel()
        }
    }
}
impl Drop for StopOnClose {
    fn drop(&mut self) {
        self.stop()
    }
}
pub(super) fn controls(w: &mut World, body: NodeIdx, v: &Rc<Castle>) {
    let form = forms::panel(
        w,
        body,
        v,
        Offline,
        &[
            "Controller replay is offline. Save a named timing study before capturing. The isolated C3 bench application receives simulated wheel speed, rail and stop. Its replies take effect one controller period later. A missed reply or overrun latches zero.",
            "Use Add isolated controller in Rust firmware on a separate controller. The fixture uses UART1, a disconnect contact and no drive outputs. Its simulated set point is 2 rad/s. The fixture assumes 300 K, zero current feedback and the workspace origin. Only the simulated rail and encoder speeds come from the plant. Keep physical drive outputs disconnected.",
            "Capture once under a new name, save the project and run Controller replay with no device. Inspect sample 1, summary or a motion time in ns.",
        ],
        [
            ("Controller travel", "first", 120.),
            ("Isolated firmware folder", "", 170.),
            ("Period ns", "20000000", 125.),
            ("Simulated stop ns", "800000000", 140.),
        ],
        "summary",
    );
    let local = Rc::new(StopOnClose::default());
    let row = look::wrap_row(w, form.section);
    let address = forms::input(w, row, "Local serial port", "", 190.);
    let confirm = forms::input(w, row, "Type disconnected to capture and retain", "", 165.);
    let view = v.clone();
    look::button(w, row, "List local ports", move |w| match serial::ports() {
        Ok(list) if list.is_empty() => view.say(w, "No serial ports listed."),
        Ok(list) => view.say(
            w,
            list.into_iter()
                .map(|p| p.path)
                .collect::<Vec<_>>()
                .join(" · "),
        ),
        Err(e) => view.say(w, e),
    });
    let view = v.clone();
    let safety = local.clone();
    look::button(w, row, "Capture isolated controller once", move |w| {
        let Some(shared) = view.shared(w) else {
            return view.say(w, "Open the assembly first.");
        };
        if look::field_text(w, confirm).trim() != "disconnected" {
            return view.say(w,"Confirm that the drives are physically disconnected and consent to retaining this capture.");
        }
        w.set_field_text(confirm, "");
        let port = look::field_text(w, address).trim().to_owned();
        let prepared = (|| -> Result<_, String> {
            let key = Key::new(Offline::KIND, look::field_text(w, form.id).trim())?;
            let s = shared.session.borrow();
            if s.bytes_of(&path(&key)).is_some() {
                return Err("Choose a new name for a new capture.".into());
            }
            let c = key.read::<Timing>(&s)?;
            if c != Offline.parse(
                &shared,
                form.entries
                    .map(|i| look::field_text(w, i).trim().to_owned()),
            )? {
                return Err("Save the timing study with these inputs first.".into());
            }
            let (bench, read) = c.bind(&s, &key)?;
            Ok((key, bench, read))
        })();
        match prepared {
            Err(e) => view.say(w, e),
            Ok((key, bench, read)) => {
                safety.stop();
                let cancel = Cancellation::default();
                *safety.0.borrow_mut() = Some(cancel.clone());
                jobs::submit(
                    w,
                    &view,
                    &shared,
                    "Isolated capture · live rewind disabled",
                    35000,
                    move || {
                        let mut connection =
                            Live::connect(&port, bench.timing.period, true, cancel)?;
                        bench.record(&mut connection, &key, read)
                    },
                )
            }
        }
    });
    let view = v.clone();
    look::button(w, row, "End isolated capture", move |w| {
        local.stop();
        view.say(
            w,
            "Ending isolated capture. Replay accesses only retained samples.",
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const PERIOD: u64 = 20_000_000;

    struct Script {
        seq: u32,
        missing: bool,
    }
    impl CaptureClock for Script {
        fn next(&mut self, input: Feedback) -> Result<Tick, String> {
            self.seq += 1;
            let seq = self.seq;
            let due_ns = u64::from(seq - 1) * PERIOD;
            let missing = self.missing && seq == 2;
            // The second computation ends one nanosecond late. The third
            // input must latch stop before the fourth scheduled request.
            assert_eq!(input.stop, seq >= 3);
            let response = if input.stop { [0; 2] } else { [2000; 2] };
            let finish_ns = due_ns + if missing { PERIOD } else { 5_000_000 };
            Ok(Tick {
                seq,
                input,
                due_ns,
                dispatch_ns: due_ns + 500,
                finish_ns,
                device_us: (!missing).then_some(u64::from(seq) * 20_000),
                response: (!missing).then_some(response),
                stopped: (!missing).then_some(input.stop),
                error: missing.then(|| "Sample missing at deadline.".into()),
                model_done_ns: finish_ns,
                discarded: u32::from(seq == 2),
            })
        }

        fn now(&self) -> u64 {
            let start = u64::from(self.seq - 1) * PERIOD;
            start + if self.seq == 2 { PERIOD + 1 } else { 6_000_000 }
        }
    }

    #[test]
    fn capture_the_simulated_drive_before_replaying_a_gap_or_model_overrun() {
        use lince_ailuros_project::session::Seed;
        let (mut c, rig) = super::super::tests::fixture();
        c.steps = 80;
        let bench = Bench {
            rig,
            c,
            timing: Timing {
                powered: "base".into(),
                folder: "fixture".into(),
                period: PERIOD,
                stop: 3 * PERIOD,
            },
        };
        let (mut project, _) = Session::new_project("Synthetic", Seed::Assembly).unwrap();
        for missing in [false, true] {
            let key = Key::new("timed", if missing { "gap" } else { "late" }).unwrap();
            let capture = || {
                bench
                    .record(&mut Script { seq: 0, missing }, &key, Inputs::default())
                    .unwrap()
            };
            let output = capture();
            assert_eq!(output.path, path(&key));
            output.stage(&mut project).unwrap();
            assert!(capture().stage(&mut project).is_err());
            let mut saved: Capture =
                serde_json::from_slice(project.bytes_of(&path(&key)).unwrap()).unwrap();
            assert_eq!(saved.ticks.len(), if missing { 2 } else { 4 });
            assert_eq!(
                saved.ended,
                if missing {
                    "Sample missing at deadline."
                } else {
                    "Complete"
                }
            );
            let second = &saved.ticks[1];
            assert_eq!(second.jitter(), 500);
            assert_eq!(second.model_done_ns, 2 * PERIOD + 1);
            assert_eq!(second.response.is_none(), missing);
            let (report, _) = bench.replay(&saved).unwrap();
            let drops = usize::from(missing);
            assert!(report.summary.contains(&format!("{drops} dropped · 1 foreign or stale replies · 1 overruns · peak host dispatch jitter 500 ns")));
            // Only the first reply reaches the model, during [20, 40) ms.
            let mut expected = bench.c.clone();
            expected.commands = vec![
                Command {
                    ns: 0,
                    duty: [0.; 2],
                },
                Command {
                    ns: PERIOD,
                    duty: [0.2; 2],
                },
            ];
            if missing {
                expected.steps = 40;
                saved.ended = "Complete".into();
            } else {
                expected.commands.push(Command {
                    ns: 2 * PERIOD,
                    duty: [0.; 2],
                });
                saved.ticks[2].input.stop = false;
            }
            assert!(report.travel.frames == run(&expected, &bench.rig).unwrap().0.frames);
            assert!(bench.replay(&saved).is_err());
        }
    }

    #[test]
    fn timed_controller_replay_drops_a_late_reply_without_a_port() {
        let (mut c, rig) = super::super::tests::fixture();
        c.steps = 60;
        let period = 20_000_000;
        let b = Bench {
            rig,
            c,
            timing: Timing {
                powered: "base".into(),
                folder: "fixture".into(),
                period,
                stop: 40_000_000,
            },
        };
        let mut two = b.c.clone();
        two.commands = vec![
            Command {
                ns: 0,
                duty: [0.; 2],
            },
            Command {
                ns: period,
                duty: [0.2; 2],
            },
            Command {
                ns: 2 * period,
                duty: [0.; 2],
            },
        ];
        let (expected, _) = run(&two, &b.rig).unwrap();
        let mut ticks = Vec::new();
        for seq in 1..=3u32 {
            let due_ns = u64::from(seq - 1) * period;
            let f = &expected.frames[(due_ns / two.step) as usize];
            let missed = seq == 2;
            let finish_ns = due_ns + if missed { period + 1 } else { 7_000_000 };
            ticks.push(Tick {
                seq,
                input: Feedback::from_si(f.omega, f.rail_v, seq == 3).unwrap(),
                due_ns,
                dispatch_ns: due_ns + 500,
                finish_ns,
                device_us: Some(u64::from(seq) * 20_000),
                response: Some(if seq == 3 { [0; 2] } else { [2000; 2] }),
                stopped: Some(seq == 3),
                error: missed.then(|| "Late".into()),
                model_done_ns: finish_ns,
                discarded: 0,
            });
        }
        let mut saved = Capture {
            schema: SCHEMA.into(),
            name: "bench".into(),
            inputs: Inputs::default(),
            started_unix_ms: 0,
            ticks,
            ended: "Synthetic".into(),
        };
        let (a, _) = b.replay(&saved).unwrap();
        assert!(a.summary.contains("1 dropped") && a.summary.contains("1 overruns"));
        assert!(a.travel.frames == expected.frames);
        saved.ticks[2].dispatch_ns = 2 * period;
        assert!(b.replay(&saved).is_err());
        saved.ticks[2].dispatch_ns += 500;
        saved.ticks[1].input.mv -= 1;
        assert!(b.replay(&saved).is_err());
    }
}
