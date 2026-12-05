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
            drivers: vec![Driver {
                source: 1,
                stage: OutputStage::OpenDrain,
                strength: Strength::Strong,
                on_ohms: 10.,
                off_ohms: 1e12,
                initial: Logic::High,
            }],
        },
    )
}
pub fn run(address: u8, pull: bool) -> Result<Capture, String> {
    if address > 127 {
        return Err("invalid address".into());
    }
    let mut scl = line(1, true).map_err(|e| format!("{e:?}"))?;
    let mut sda = line(2, pull).map_err(|e| format!("{e:?}"))?;
    let mut cap = Capture::new(4, 128)?;
    let mut t = 0;
    let mut edge = |clk: bool, data: bool| -> Result<(), String> {
        for (c, value) in [(&mut scl, clk), (&mut sda, data)] {
            c.schedule(t, 1, if value { Logic::High } else { Logic::Low })
                .map_err(|e| format!("{e:?}"))?;
            c.advance_to(t);
            if let Some(e) = c.failure() {
                return Err(format!("{e:?}"));
            }
        }
        cap.observe(t, &scl, &sda)?;
        t += 2500;
        Ok(())
    };
    edge(true, true)?;
    edge(true, false)?;
    for (byte, ack) in [(address << 1, address == 0x48), (0xa5, true)] {
        for b in (0..8).rev().map(|i| byte & (1 << i) != 0).chain([!ack]) {
            edge(false, b)?;
            edge(true, b)?;
            edge(true, b)?;
            edge(false, b)?;
        }
        if !ack {
            break;
        }
    }
    edge(false, false)?;
    edge(true, false)?;
    edge(true, true)?;
    Ok(cap)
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
