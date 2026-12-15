//! Headless, opt-in timing case. One independently cancellable activity node
//! per role. No frame loop, frontend, worker, device or remote provider.

use super::{Decision, Policy, Reading, Welcome, greeting};
use lince_kernel::{
    Activity, End, Form, Master, Port, PortId, Quantity, SECOND, Ty, Value, check,
    form::{Effect, Op, Trigger},
    master::Input,
};
use std::sync::Arc;
use std::time::Instant;

const ADMISSION_LIMIT: usize = 1_000;
const AT: u64 = 60 * SECOND;

struct Bank {
    clock: Master,
    due: Vec<PortId>,
    active: Vec<PortId>,
    start: Vec<Input>,
    release: Vec<Input>,
    evaluations: usize,
}

impl Bank {
    fn arm(count: usize) -> Result<Self, &'static str> {
        if !(1..=ADMISSION_LIMIT).contains(&count) {
            return Err("greeting admission limit");
        }
        let mut form = Form::new("scheduled greeting");
        let cancel = form.port(Port::input("release", Ty::Bool));
        let start = form.port(Port::input("start", Ty::Bool));
        let ready = form.port(Port::output("ready", Ty::Bool));
        let busy = form.port(Port::output("busy", Ty::Bool));
        let driver = form.port(Port::output("override", Ty::Bool));
        let high = form.push(Op::Const(Value::Bool(true), Ty::Bool));
        let low = form.push(Op::Const(Value::Bool(false), Ty::Bool));
        let wake = form.timer();
        let delay = form.push(Quantity::seconds(60.0).op());
        let emit = |port, value| Effect::Emit {
            port,
            value,
            delay: 0,
        };
        form.react(
            Trigger::Start,
            None,
            vec![Effect::Arm {
                timer: wake,
                after: delay,
            }],
        );
        form.react(Trigger::Timer(wake), None, vec![emit(ready, high)]);
        let mut trigger = vec![emit(ready, low), emit(busy, high), emit(driver, high)];
        let mut stop = vec![
            Effect::Cancel(wake),
            emit(ready, low),
            emit(busy, low),
            emit(driver, low),
        ];
        let (edges, expiry) = greeting(0).ok_or("timing")?;
        for (time, level) in edges.into_iter().skip(1).chain([(expiry, false)]) {
            let timer = form.timer();
            let after = form.push(Quantity::seconds(time as f64 / SECOND as f64).op());
            trigger.push(Effect::Arm { timer, after });
            stop.push(Effect::Cancel(timer));
            let change = if time == expiry {
                emit(busy, low)
            } else {
                emit(driver, if level { high } else { low })
            };
            form.react(Trigger::Timer(timer), None, vec![change]);
        }
        form.react(Trigger::Input(start), None, trigger);
        form.react(Trigger::Input(cancel), None, stop);
        let checked = Arc::new(check(form).map_err(|_| "timer schema")?);
        let mut activity = Activity::new("independent greetings", 4096);
        let mut bank = Self {
            clock: Master::new(),
            due: Vec::with_capacity(count),
            active: Vec::with_capacity(count),
            start: Vec::with_capacity(count),
            release: Vec::with_capacity(count),
            evaluations: 0,
        };
        for i in 0..count {
            let node = activity
                .add("visitor", (i + 1) as u32, checked.clone())
                .map_err(|_| "role")?;
            let mut port = |port, name| {
                activity
                    .expose(End { node, port }, name)
                    .map_err(|_| "activity port")
            };
            bank.due.push(port(ready, "ready")?);
            bank.active.push(port(busy, "busy")?);
            let input = |port| Input {
                domain: 0,
                port,
                value: Value::Bool(true),
            };
            bank.start.push(input(port(start, "greet")?));
            bank.release.push(input(port(cancel, "release")?));
        }
        bank.clock.add(Box::new(activity));
        bank.clock.advance_to(0);
        Ok(bank)
    }

    fn level(&self, port: PortId) -> bool {
        self.clock.domain(0).and_then(|d| d.output(port)) == Some(Value::Bool(true))
    }

    fn run_until(&mut self, end: u64) -> Result<(), &'static str> {
        while let Some(at) = self.clock.next_due().filter(|&at| at <= end) {
            self.clock.advance_to(at);
            for (i, &port) in self.due.iter().enumerate() {
                if !self.level(port) {
                    continue;
                }
                let input = Reading {
                    entered: true,
                    at_ns: at,
                    last_push_ns: None,
                };
                self.evaluations += 1;
                if let Decision::Apply(_) = Welcome.decide(&input, &mut ())? {
                    let start = self.start[i];
                    self.clock
                        .set_input(start.domain, start.port, start.value)
                        .map_err(|_| "greeting failed")?;
                }
            }
        }
        self.clock.advance_to(end);
        Ok(())
    }

    fn cancel(&mut self) {
        self.clock.batch(&self.release).expect("release every role");
    }

    fn active_count(&self) -> usize {
        self.active.iter().filter(|&&p| self.level(p)).count()
    }
}

#[test]
#[ignore = "opt-in headless idle and cancellation timing"]
fn measure_greeting_idle_and_release() {
    assert!(Bank::arm(ADMISSION_LIMIT + 1).is_err());
    for count in [1, 10, 100, ADMISSION_LIMIT] {
        let before = Instant::now();
        let mut bank = Bank::arm(count).unwrap();
        let setup_ns = before.elapsed().as_nanos();
        assert_eq!(bank.clock.next_due(), Some(AT));
        let initial = bank.clock.wakes();
        let before = Instant::now();
        // The regular case checks the full simulated interval in CI.
        // The isolated release run additionally keeps the live bank armed
        // for a real minute. Frontend wakes are measured in the Park driver.
        let wall = count == ADMISSION_LIMIT
            && std::env::var("LINCE_GEIST_EXCLUSIVE").as_deref() == Ok("1");
        if wall {
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        bank.run_until(AT - 1).unwrap();
        let idle_ns = before.elapsed().as_nanos();
        let idle_wakes = bank.clock.wakes() - initial;
        let idle_evaluations = bank.evaluations;
        assert_eq!((idle_wakes, idle_evaluations), (0, 0));
        let checkpoint = bank.clock.checkpoint();
        let before = Instant::now();
        bank.cancel();
        let cancel_sleeping_ns = before.elapsed().as_nanos();
        assert_eq!(bank.clock.next_due(), None);
        bank.run_until(AT + SECOND).unwrap();
        assert_eq!(bank.evaluations, 0);

        // A positive control catches a bank that never actually armed.
        bank.clock.rewind(&checkpoint).unwrap();
        let before = Instant::now();
        bank.run_until(AT).unwrap();
        let wake_and_dispatch_ns = before.elapsed().as_nanos();
        assert_eq!(bank.evaluations, count);
        assert_eq!(bank.active_count(), count);
        let before = Instant::now();
        bank.cancel();
        let cancel_active_ns = before.elapsed().as_nanos();
        let remaining = bank.active_count();
        let next_due = bank.clock.next_due();
        assert_eq!((remaining, next_due), (0, None));
        bank.run_until(AT + SECOND).unwrap();
        assert_eq!(bank.evaluations, count);
        println!(
            "GEIST_HOST {}",
            serde_json::json!({
                "scope": "headless kernel and local policy",
                "roles": count, "admission_limit": ADMISSION_LIMIT, "wall_minute": wall,
                "idle_simulated_ns": AT - 1, "kernel_wakes_while_idle": idle_wakes,
                "idle_evaluations": idle_evaluations, "evaluations_after_trigger": bank.evaluations,
                "setup_ns": setup_ns, "idle_wall_ns": idle_ns,
                "trigger_and_dispatch_ns": wake_and_dispatch_ns,
                "cancel_sleeping_ns": cancel_sleeping_ns, "cancel_active_ns": cancel_active_ns,
                "remaining_active": remaining, "next_due": next_due,
            })
        );
    }
}
