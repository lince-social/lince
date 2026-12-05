//! Cross-probe a powered physical sensor net and an independent ADC input load.
//! The wired observations are also the public read-only interface of this module.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::{
    Document, Pin,
    prototype::{self, Command, Jumper, Prototype, Seat},
};
use lince_network_solver::{Element, Model, groups};
use std::{cell::RefCell, rc::Rc};

struct Device {
    design: Document,
    wired: Prototype,
    sensor: f64,
    detail: bool,
}
#[derive(Default)]
pub struct Bench {
    device: Option<Device>,
    error: String,
}
impl Device {
    fn fixture() -> Result<Self, String> {
        let design = prototype::demo_document()?;
        let mut wired = Prototype::new(132, &design);
        for (id, hole) in [(1, "bb.E1"), (2, "socket.1")] {
            wired.accept(
                &design,
                wired.revision(),
                &Command::Seat {
                    instance: id,
                    pose: Seat {
                        anchor_terminal: 11,
                        anchor_hole: hole.into(),
                        quarter_turns: 0,
                    },
                },
            )?;
        }
        let mut device = Self {
            design,
            wired,
            sensor: 1.,
            detail: true,
        };
        device.link()?;
        Ok(device)
    }
    fn link(&mut self) -> Result<(), String> {
        let cmd = if self.wired.jumpers().contains_key(&1) {
            Command::Detach { id: 1 }
        } else {
            Command::Attach {
                id: 1,
                wire: Jumper {
                    ends: ["bb.A1".into(), "socket.post1".into()],
                    bends: Vec::new(),
                    rgb: [40, 120, 170],
                },
            }
        };
        self.wired
            .accept(&self.design, self.wired.revision(), &cmd)?;
        Ok(())
    }
    fn reopen(&mut self) -> Result<(), String> {
        let design = Document::reopen(&self.design.save()?)?;
        let wired = Prototype::reopen(&design, &self.wired.save()?)?;
        self.design = design;
        self.wired = wired;
        Ok(())
    }
    fn sample(&self) -> Result<(f64, f64, String), String> {
        let topology = self.wired.topology(&self.design)?;
        let contact = |instance| {
            topology
                .pin_hole
                .get(&Pin {
                    instance,
                    terminal: 11,
                })
                .ok_or_else(|| "unseated signal terminal".to_string())
        };
        let sensor = contact(1)?;
        let adc = contact(2)?;
        let n = |contact: &str| topology.hole_net[contact] + 1;
        let vs = u64::MAX;
        // The fixture explicitly shares an ideal instrument reference. The signal path uses only actual contacts.
        let circuit = [
            Element {
                id: 1,
                a: vs,
                b: 0,
                model: Model::Voltage { volts: self.sensor },
            },
            Element {
                id: 2,
                a: vs,
                b: n(sensor),
                model: Model::Resistor { ohms: 1_000. },
            },
            Element {
                id: 3,
                a: n(adc),
                b: 0,
                model: Model::Resistor { ohms: 100_000. },
            },
        ];
        let domains =
            groups(132, self.wired.revision(), &circuit, &[0]).map_err(|e| format!("{e:?}"))?;
        let volts = domains
            .iter()
            .find_map(|g| g.volts(n(adc)).ok())
            .ok_or("missing ADC port")?;
        let current = domains
            .iter()
            .find_map(|g| g.amps(1).ok())
            .ok_or("missing source")?;
        Ok((
            volts,
            -current,
            format!(
                "SIGNAL · U1 terminal 11 / {sensor} → U2 terminal 11 / {adc} · realized nets {} and {}",
                n(sensor),
                n(adc)
            ),
        ))
    }
}
pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let mut bench = b.borrow_mut();
    if bench.device.is_none() {
        match Device::fixture() {
            Ok(d) => bench.device = Some(d),
            Err(e) => bench.error = e,
        }
    }
    look::label(w, body, look::TITLE, look::INK, "Device ports");
    if !bench.error.is_empty() {
        look::paragraph(w, body, look::BODY, look::INK, &bench.error);
    }
    let Some(d) = &bench.device else { return };
    match d.sample() {
        Ok((v, i, mapping)) => {
            look::label(
                w,
                body,
                look::BODY,
                look::INK,
                &format!("ADC {v:.5} V · sensor current {:.3} µA", i * 1e6),
            );
            if d.detail {
                look::paragraph(w, body, look::BODY, look::INK, &mapping);
            }
        }
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, &e);
        }
    }
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        "Firmware and motor providers are unavailable for this fixture.",
    );
    let row = look::wrap_row(w, body);
    for action in [
        "Change sensor voltage",
        "Toggle signal jumper",
        "Switch observation detail",
        "Reopen device offline",
    ] {
        let b = b.clone();
        look::button(w, row, action, move |w| {
            let mut b = b.borrow_mut();
            if let Some(d) = &mut b.device {
                let result = match action {
                    "Change sensor voltage" => {
                        d.sensor = if d.sensor == 1. { 2. } else { 1. };
                        Ok(())
                    }
                    "Toggle signal jumper" => d.link(),
                    "Switch observation detail" => {
                        d.detail = !d.detail;
                        Ok(())
                    }
                    _ => d.reopen(),
                };
                b.error = result.err().unwrap_or_default();
            }
            let rev = w.get(changed);
            w.set(changed, rev + 1);
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn open_signal_and_offline_reopen() {
        let mut d = Device::fixture().unwrap();
        let (v, i, _) = d.sample().unwrap();
        assert!((v - 100. / 101.).abs() < 1e-9);
        assert!((i - 1. / 101000.).abs() < 1e-10);
        d.link().unwrap();
        assert!(d.sample().unwrap().0.abs() < 1e-9);
        d.reopen().unwrap();
        assert!(d.sample().unwrap().0.abs() < 1e-9);
        d.link().unwrap();
        assert_eq!(d.sample().unwrap().0, v);
    }
}
