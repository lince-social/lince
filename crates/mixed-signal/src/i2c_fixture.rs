//! An independent, revisioned bus stimulus at 100 kHz, with an open-drain device at 0x48.
use crate::{
    dialect::{EVALUATOR, NATIVE_DIALECT},
    i2c::Capture,
    *,
};
use lince_kernel::Stepping;
use lince_network_solver::{Element, Model};
fn line(id: u64, pull: bool) -> Result<Circuit, Failure> {
    let mut elements = vec![Element {
        id: 1,
        a: 1,
        b: 0,
        model: Model::Voltage { volts: 3.3 },
    }];
    if pull {
        elements.push(Element {
            id: 2,
            a: 1,
            b: 2,
            model: Model::Resistor { ohms: 2200. },
        });
    }
    Circuit::new(
        EVALUATOR,
        NATIVE_DIALECT,
        BusModel {
            authority: id,
            revision: 1,
            elements,
            reference: 0,
            supply: 1,
            line: 2,
            low_volts: 0.8,
            high_volts: 2.,
            drivers: (1..=if id == 2 { 2 } else { 1 })
                .map(|source| Driver {
                    source,
                    stage: OutputStage::OpenDrain,
                    strength: Strength::Strong,
                    on_ohms: 10.,
                    off_ohms: 1e12,
                    initial: Logic::High,
                })
                .collect(),
        },
    )
}
/// The target samples the bus, not the requested address. SDA driver 1
/// belongs to the master and driver 2 to the device at 0x48. A high command
/// releases the pin and leaves the resistor network to resolve the level.
pub struct Bus {
    scl: Circuit,
    sda: Circuit,
    cap: Capture,
    active: bool,
    address: bool,
    selected: bool,
    bits: u8,
    shift: u8,
    ack: bool,
}
impl Bus {
    pub fn new(pull: bool) -> Result<Self, String> {
        Ok(Self {
            scl: line(1, true).map_err(|e| format!("{e:?}"))?,
            sda: line(2, pull).map_err(|e| format!("{e:?}"))?,
            // Retain every sample of a failed start, too.
            cap: Capture::new(128, 128)?,
            active: false,
            address: false,
            selected: false,
            bits: 0,
            shift: 0,
            ack: false,
        })
    }
    pub fn drive(&mut self, ns: u64, clock: bool, data: bool) -> Result<(), String> {
        let last = (self.scl.receiver(), self.sda.receiver());
        if self.active && last.0 == Logic::High && !clock {
            if self.bits == 8 {
                if self.address {
                    self.selected = self.shift == 0x48 << 1;
                }
                self.ack = self.selected;
            } else if self.bits == 9 {
                self.ack = false;
                self.address = false;
                self.bits = 0;
                self.shift = 0;
            }
        }
        self.sda
            .schedule(ns, 2, if self.ack { Logic::Low } else { Logic::High })
            .map_err(|e| format!("{e:?}"))?;
        for (c, value) in [(&mut self.scl, clock), (&mut self.sda, data)] {
            c.schedule(ns, 1, if value { Logic::High } else { Logic::Low })
                .map_err(|e| format!("{e:?}"))?;
            c.advance_to(ns);
            if let Some(e) = c.failure() {
                return Err(format!("{e:?}"));
            }
        }
        self.cap.observe(ns, &self.scl, &self.sda)?;
        let (clk, sda) = (self.scl.receiver(), self.sda.receiver());
        if clk == Logic::High && last.0 == Logic::High {
            if last.1 == Logic::High && sda == Logic::Low {
                self.active = true;
                self.address = true;
                self.selected = false;
                self.bits = 0;
                self.shift = 0;
            } else if last.1 == Logic::Low && sda == Logic::High {
                self.active = false;
            }
        } else if self.active && clk == Logic::High && last.0 == Logic::Low {
            if self.bits < 8 {
                self.shift = (self.shift << 1) | u8::from(sda == Logic::High);
            }
            self.bits += 1;
        }
        Ok(())
    }
    pub fn levels(&self) -> (Logic, Logic) {
        (self.scl.receiver(), self.sda.receiver())
    }
    pub fn finish(self) -> Capture {
        self.cap
    }
}

/// Independent timing reference. Master releases SDA for the ninth bit,
/// and stops transmitting on a NACK.
pub fn run(address: u8, pull: bool) -> Result<Capture, String> {
    if address > 127 {
        return Err("invalid address".into());
    }
    let mut bus = Bus::new(pull)?;
    let mut t = 0;
    let mut edge = |clk: bool, data: bool| -> Result<bool, String> {
        bus.drive(t, clk, data)?;
        t += 2500;
        Ok(bus.levels().1 == Logic::Low)
    };
    edge(true, true)?;
    edge(true, false)?;
    for byte in [address << 1, 0xa5] {
        let mut ack = false;
        for b in (0..8).rev().map(|i| byte & (1 << i) != 0).chain([true]) {
            edge(false, b)?;
            edge(true, b)?;
            ack = edge(true, b)?;
            edge(false, b)?;
        }
        if !ack {
            break;
        }
    }
    edge(false, false)?;
    edge(true, false)?;
    edge(true, true)?;
    Ok(bus.finish())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::i2c::{Event, decode};
    #[test]
    fn real_receivers_ack_the_target_and_emit_the_known_payload() {
        let c = run(0x48, true).unwrap();
        let e = decode(c.samples());
        assert!(e.iter().any(|(_, v)| *v
            == Event::Address {
                address: 0x48,
                read: false,
                ack: true
            }));
        assert!(e.iter().any(|(_, v)| *v
            == Event::Byte {
                value: 0xa5,
                ack: true
            }));
        assert_eq!(e.last().unwrap().1, Event::Stop);
        let bad = decode(run(0x49, true).unwrap().samples());
        assert!(bad.iter().any(|(_, v)| *v
            == Event::Address {
                address: 0x49,
                read: false,
                ack: false
            }));
    }
}
