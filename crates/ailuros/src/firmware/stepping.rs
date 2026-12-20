//! Laboratory RV32I on the coupled clock. No board, serial port, compiler,
//! credential or installer is reachable here. A cycle is one emulated
//! instruction. Sleeping advances time without retiring instructions.
use crate::project::counter;
use lince_firmware_build::mcu::{Mcu, QUANTUM_NS, Stop};
use lince_wire::stepping::{
    Advanced, Clock, Dim, Port, PortId, Snapshot, StateHasher, StepError, Stepping, Time, Ty, Value,
};
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct Processor {
    image: [u8; 32],
    cpu: Mcu,
    now: Time,
    due: Option<Time>,
    wait: bool,
    request: bool,
    adc: [Option<f64>; 2],
    inputs: u32,
    failed: Option<String>,
    limit: u64,
}

impl Processor {
    fn hash(&self) -> u64 {
        let mut h = StateHasher::new();
        h.bytes(&self.image);
        h.u64(self.limit);
        h.u64(self.now);
        h.u64(self.due.unwrap_or(u64::MAX));
        h.u32(u32::from(self.wait));
        h.u32(u32::from(self.request));
        h.u32(self.inputs);
        for level in self.adc {
            h.f64(level.unwrap_or(-1.))
        }
        h.u64(self.cpu.retired());
        let s = self.cpu.state();
        h.u64(s.ns);
        h.u32(s.pc);
        for r in s.r {
            h.u32(r)
        }
        for segment in &s.memory {
            h.u32(segment.address);
            h.u32(segment.flags);
            h.u64(segment.data.len() as u64);
            h.bytes(&segment.data);
        }
        h.u32(s.output);
        h.u32(s.enable);
        h.u64(s.alarm_ns);
        h.u32(s.period_ticks);
        h.u64(s.timer_latch.unwrap_or(u64::MAX));
        h.u32(s.duty);
        h.bytes(&s.uart);
        if let Some(e) = &self.failed {
            h.bytes(e.as_bytes())
        }
        h.finish()
    }
    fn resume(&mut self) {
        self.wait = false;
        self.request = false;
        self.due = self.now.checked_add(QUANTUM_NS - self.now % QUANTUM_NS);
        if self.due.is_none() {
            self.failed = Some("Laboratory cycle exceeds the clock range.".into());
        }
    }
    fn step(&mut self) -> Result<(), String> {
        if self.wait {
            self.cpu
                .wake_at_alarm()
                .map_err(|e| format!("Alarm · {e:?}"))?;
            self.resume();
            return Ok(());
        }
        if self.cpu.retired() >= self.limit {
            return Err(format!(
                "Laboratory instruction budget of {} exhausted at {} ns.",
                self.limit, self.now
            ));
        }
        self.cpu.state_mut().ns = self.now - QUANTUM_NS;
        let stop = self.cpu.step().map_err(|e| {
            format!(
                "Laboratory fault at {} ns, PC {:#x} · {e:?}",
                self.now,
                self.cpu.pc()
            )
        })?;
        // ADC and pad state are in the CPU. UART stays bounded by its
        // peripheral. The master watches the exposed register changes.
        let _ = self.cpu.take_events();
        self.due = None;
        match stop {
            Some(Stop::Halt) => (),
            Some(Stop::Wait) => {
                self.wait = true;
                if self.request {
                    self.resume()
                } else if self.cpu.state().period_ticks > 0 {
                    self.due = Some(self.cpu.state().alarm_ns.max(self.now));
                }
            }
            _ => {
                self.due = Some(
                    self.now
                        .checked_add(QUANTUM_NS)
                        .ok_or("Laboratory clock overflow.")?,
                )
            }
        }
        Ok(())
    }
}

pub struct Firmware {
    ports: Vec<Port>,
    state: Processor,
}
impl Firmware {
    pub fn new(elf: &[u8], instructions: u64) -> Result<Self, String> {
        if !(1..=250_000).contains(&instructions) {
            return Err("Choose a Laboratory budget of 1 to 250000 retired instructions.".into());
        }
        counter::bindable(elf)?;
        let cpu = Mcu::boot(elf).map_err(|e| format!("Laboratory boot · {e:?}"))?;
        let volt = Ty::real(Dim([2, 1, -3, -1, 0, 0, 0]));
        Ok(Self {
            ports: vec![
                Port::input("adc0", volt),
                Port::input("adc1", volt),
                Port::input("sample", Ty::Bool),
                Port::input("gpio_in", Ty::Int),
                Port::output("gpio2", Ty::Bool),
                Port::output("driver", Ty::Int),
                Port::output("cycles", Ty::Int),
                Port::output("pwm", Ty::real(Dim::NONE)),
                Port::output("waiting", Ty::Bool),
                Port::output("uart_bytes", Ty::Int),
            ],
            state: Processor {
                image: Sha256::digest(elf).into(),
                cpu,
                now: 0,
                due: Some(QUANTUM_NS),
                wait: false,
                request: false,
                adc: [None; 2],
                inputs: 0,
                failed: None,
                limit: instructions,
            },
        })
    }
}
impl Stepping for Firmware {
    fn name(&self) -> &str {
        "Laboratory RV32I"
    }
    fn clock(&self) -> Clock {
        Clock::fixed(QUANTUM_NS)
    }
    fn ports(&self) -> &[Port] {
        &self.ports
    }
    fn feedthrough(&self) -> Vec<(PortId, PortId)> {
        vec![(2, 8)]
    }
    fn now(&self) -> Time {
        self.state.now
    }
    fn next_due(&self) -> Option<Time> {
        self.state.due
    }
    fn set_input(&mut self, port: PortId, value: Value) -> Result<(), StepError> {
        let p = self
            .ports
            .get(usize::from(port))
            .ok_or(StepError::NoSuchPort(port))?;
        let invalid = || StepError::WrongType {
            port,
            expected: p.ty,
        };
        let s = &mut self.state;
        match port {
            0 | 1 => {
                let x = value.as_real().ok_or_else(invalid)?;
                s.cpu
                    .set_adc(usize::from(port), Some(x))
                    .map_err(|_| invalid())?;
                s.adc[usize::from(port)] = Some(x);
            }
            2 => {
                if value.as_bool().ok_or_else(invalid)? {
                    if s.wait {
                        s.resume()
                    } else if s.due.is_some() {
                        s.request = true
                    }
                }
            }
            3 => {
                s.inputs = value
                    .as_int()
                    .and_then(|i| u32::try_from(i).ok())
                    .ok_or_else(invalid)?;
                s.cpu.set_inputs(s.inputs);
            }
            _ => return Err(StepError::NotAnInput(port)),
        }
        Ok(())
    }
    fn output(&self, port: PortId) -> Option<Value> {
        let (levels, enabled) = self.state.cpu.gpio();
        let drives = enabled & 4 != 0;
        let high = levels & 4 != 0;
        Some(match port {
            4 => Value::Bool(drives && high),
            // Mixed-signal four-state logic. A disabled output floats.
            5 => Value::Int(if drives { i64::from(high) } else { 3 }),
            6 => Value::Int(self.state.cpu.retired() as i64),
            7 => Value::Real(f64::from(self.state.cpu.state().duty) / 4096.),
            8 => Value::Bool(self.state.wait),
            9 => Value::Int(self.state.cpu.uart().len() as i64),
            _ => return None,
        })
    }
    fn advance_to(&mut self, t: Time) -> Advanced {
        let mut work = 0;
        while let Some(due) = self.state.due.filter(|d| *d <= t) {
            self.state.now = due;
            if let Err(e) = self.state.step() {
                self.state.failed = Some(e);
                self.state.due = None;
                break;
            }
            work += 1;
        }
        if self.state.failed.is_none() {
            self.state.now = self.state.now.max(t)
        }
        Advanced {
            reached: self.now(),
            work,
        }
    }
    fn advance_failure(&self) -> Option<String> {
        self.state.failed.clone()
    }
    fn state_hash(&self) -> u64 {
        self.state.hash()
    }
    fn get_state(&self) -> Snapshot {
        Snapshot {
            time: self.now(),
            hash: self.state_hash(),
            state: Box::new(self.state.clone()),
        }
    }
    fn set_state(&mut self, s: &Snapshot) -> Result<(), StepError> {
        let p = s
            .state
            .downcast_ref::<Processor>()
            .filter(|p| {
                p.image == self.state.image
                    && p.limit == self.state.limit
                    && p.now == s.time
                    && p.hash() == s.hash
            })
            .ok_or(StepError::ForeignSnapshot)?;
        self.state = p.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_request_wakes_the_retained_image_on_the_next_laboratory_cycle() {
        let mut f = Firmware::new(counter::ELF, 10000).unwrap();
        f.advance_to(1_000_001);
        assert_eq!(f.output(8), Some(Value::Bool(true)));
        let prior = f.get_state();
        for (volts, expected) in [(3., 1), (0.3, 0)] {
            f.set_state(&prior).unwrap();
            f.set_input(0, Value::Real(volts)).unwrap();
            f.set_input(2, Value::Bool(true)).unwrap();
            assert_eq!(f.next_due(), Some(1_000_025));
            f.advance_to(2_000_000);
            assert_eq!(f.output(5), Some(Value::Int(expected)));
            assert!(f.advance_failure().is_none());
        }
    }
}
