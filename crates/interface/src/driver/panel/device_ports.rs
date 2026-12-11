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
use lince_laboratory::firmware_mcu as mcu;
use lince_network_solver::{Element, Model, groups};
use lince_wire::time::thread_cpu_ns;
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, rc::Rc, sync::Arc};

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
    selected: usize,
    rows: Vec<Reading>,
    running: Option<Arc<lince_worker::Cancel>>,
    archive: String,
    replayed: bool,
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
    fn board(&self) -> Result<Board, String> {
        Ok(Board {
            design: self.design.save()?,
            wiring: self.wired.save()?,
            volts: self.sensor,
        })
    }
    fn endpoints(&self, wired: bool) -> Result<(u64, u64, String), String> {
        if !wired {
            let net = |instance| {
                self.design
                    .design()
                    .select(Pin {
                        instance,
                        terminal: 11,
                    })
                    .and_then(|p| p.net)
                    .ok_or("missing authored terminal 11")
            };
            let (from, to) = (net(1)?, net(2)?);
            return Ok((
                from,
                to,
                format!("SIGNAL · U1.11 → U2.11 · authored nets {from} and {to}"),
            ));
        }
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
        let node = |name: &str| {
            topology
                .hole_net
                .get(name)
                .and_then(|n| n.checked_add(1))
                .ok_or("missing contact group")
        };
        let a = node(sensor)?;
        let b = node(adc)?;
        Ok((
            a,
            b,
            format!(
                "SIGNAL · U1 terminal 11 / {sensor} → U2 terminal 11 / {adc} · realized nets {a} and {b}"
            ),
        ))
    }
    fn sample(&self) -> Result<(f64, f64, String), String> {
        let (source, adc, mapping) = self.endpoints(true)?;
        let reading = sensor_dc(source, adc, self.sensor, self.wired.revision())?;
        Ok((reading.volts, reading.current, mapping))
    }
}

struct Dc {
    volts: f64,
    current: f64,
    sizes: Vec<(usize, usize)>,
}

fn sensor_dc(source: u64, adc: u64, voltage: f64, revision: u64) -> Result<Dc, String> {
    let rail = u64::MAX;
    if [source, adc].iter().any(|&n| n == 0 || n == rail) {
        return Err("Signal net collides with an instrument reference".into());
    }
    // One shared ideal instrument return. Only these two signal terminals
    // may be joined by the jumper. A missing jumper leaves the ADC loaded.
    let circuit = [
        Element {
            id: 1,
            a: rail,
            b: 0,
            model: Model::Voltage { volts: voltage },
        },
        Element {
            id: 2,
            a: rail,
            b: source,
            model: Model::Resistor { ohms: 1_000. },
        },
        Element {
            id: 3,
            a: adc,
            b: 0,
            model: Model::Resistor { ohms: 100_000. },
        },
    ];
    let domains = groups(132, revision, &circuit, &[0]).map_err(|e| format!("{e:?}"))?;
    let volts = domains
        .iter()
        .find_map(|g| g.volts(adc).ok())
        .ok_or("missing ADC port")?;
    let current = -domains
        .iter()
        .find_map(|g| g.amps(1).ok())
        .ok_or("missing source")?;
    Ok(Dc {
        volts,
        current,
        sizes: domains
            .iter()
            .map(|g| (g.unknowns(), g.retained_bytes()))
            .collect(),
    })
}

const MODES: [&str; 3] = ["Authored circuit", "Functional transfer", "Wired contacts"];
const CHANGE: usize = 16;
const STEPS: usize = CHANGE * 2;

#[derive(Clone, Serialize, Deserialize)]
struct Board {
    design: Vec<u8>,
    wiring: Vec<u8>,
    volts: f64,
}
impl Board {
    fn open(&self) -> Result<Device, String> {
        if self.volts != 1. && self.volts != 2. {
            return Err("Unsupported sensor range in device recording".into());
        }
        let design = Document::reopen(&self.design)?;
        let wired = Prototype::reopen(&design, &self.wiring)?;
        Ok(Device {
            design,
            wired,
            sensor: self.volts,
            detail: true,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    board: Board,
    flash: String,
    wired_steps: Vec<mcu::Sample>,
}

struct Reading {
    mapping: String,
    sensor: [f64; 2],
    drive: mcu::ControlLoop,
    resources: String,
}

impl Reading {
    fn run(
        d: &Device,
        mode: usize,
        scratch: &std::path::Path,
        cancel: &lince_worker::Cancel,
    ) -> Result<Self, String> {
        let mut resources = Vec::new();
        let started = thread_cpu_ns();
        let (source, adc, mut mapping) = d.endpoints(mode == 2)?;
        let revision = if mode == 2 {
            d.wired.revision()
        } else {
            d.design.revision()
        };
        if mode == 1 {
            mapping = "Functional module · SIGNAL to ADC0 · loaded divider transfer".into();
        }
        let mut sensor = [0.; 2];
        for (i, supply) in [d.sensor, 3. - d.sensor].into_iter().enumerate() {
            let expected = if source == adc {
                supply * 100. / 101.
            } else {
                0.
            };
            if mode == 1 {
                sensor[i] = expected;
                continue;
            }
            let input = sensor_dc(source, adc, supply, revision)?;
            if (input.volts - expected).abs() > 1e-8
                || (input.current - expected / 100_000.).abs() > 1e-9
            {
                return Err("ADC net disagrees with the loaded divider reference".into());
            }
            sensor[i] = input.volts;
            if i == 0 {
                resources = input.sizes;
            }
        }
        let dc_ns = thread_cpu_ns() - started;
        let demand = (0..STEPS)
            .map(|k| sensor[usize::from(k >= CHANGE)])
            .collect();
        let drive = mcu::drive(scratch, demand, cancel)?;
        let end_ns = drive.steps.last().ok_or("No device output")?.ns;
        if drive.steps.len() != STEPS || end_ns == 0 || drive.max_speed_error > 1e-4 {
            return Err("Rigid load does not follow the integrated shaft".into());
        }
        let ms = end_ns as f64 / 1e6;
        let us = |ns: u64| ns as f64 / ms / 1000.;
        let factor = end_ns as f64 / drive.mcu_wall_ns.max(1) as f64;
        let within = |size: (usize, usize)| size.0 <= 16 && size.1 <= 16 * 1024 * 1024;
        let winding = (drive.unknowns, drive.retained_bytes);
        let meets = factor >= 1.
            && within(winding)
            && resources.iter().copied().all(within)
            && us(dc_ns) <= 1000.
            && us(drive.shaft_cpu_ns) <= 1000.;
        let resources = format!(
            "MCU {} instructions · {factor:.2}× · {:.3} µs CPU/ms · body {:.3} µs CPU/ms\nADC groups (unknowns, bytes) {resources:?} · {:.3} µs CPU/ms combined · winding {winding:?} · {:.3} µs CPU/ms · {}\nRigid speed residual {:.3e} rad/s · energy residual {:.3e} J\nTwo-pole reference · max ΔI {:.3e} A · max Δω {:.3e} rad/s",
            drive.retired,
            us(drive.mcu_cpu_ns),
            us(drive.body_cpu_ns),
            us(dc_ns),
            us(drive.shaft_cpu_ns),
            if meets {
                "within budget"
            } else {
                "budget exceeded"
            },
            drive.max_speed_error,
            drive.energy_residual,
            drive.analytic_current_error,
            drive.analytic_speed_error
        );
        Ok(Self {
            mapping,
            sensor,
            drive,
            resources,
        })
    }

    fn difference(&self, other: &Self) -> (f64, f64, f64) {
        let mut error = (0.0_f64, 0.0_f64, 0.0_f64);
        for (a, b) in self.drive.steps.iter().zip(&other.drive.steps) {
            error.0 = error.0.max((a.duty - b.duty).abs());
            error.1 = error.1.max((a.amps - b.amps).abs());
            error.2 = error.2.max((a.speed - b.speed).abs());
        }
        error
    }
    fn compatible(&self, other: &Self) -> bool {
        self.drive.flash == other.drive.flash
            && self
                .sensor
                .iter()
                .zip(other.sensor)
                .all(|(a, b)| (*a - b).abs() <= 1e-8)
            && self
                .drive
                .steps
                .iter()
                .zip(&other.drive.steps)
                .all(|(a, b)| a.ns == b.ns && a.adc == b.adc && a.x2 == b.x2)
            && matches!(self.difference(other), (d,i,w) if d == 0. && i <= 1e-8 && w <= 1e-6)
    }
}

fn compare(
    board: Board,
    replay: Option<String>,
    cancel: &lince_worker::Cancel,
) -> Result<(Vec<Reading>, String, Board), String> {
    use std::io::{Read, Write};
    let saved = if let Some(path) = &replay {
        let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            return Err("Expected a device archive up to 1 MiB".into());
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .and_then(|f| f.take(1024 * 1024 + 1).read_to_end(&mut bytes))
            .map_err(|e| e.to_string())?;
        if bytes.len() > 1024 * 1024 {
            return Err("Device archive too large".into());
        }
        Some(serde_json::from_slice::<Record>(&bytes).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let source = saved.as_ref().map_or(&board, |r| &r.board);
    let d = source.open()?;
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut rows = Vec::new();
    for mode in 0..MODES.len() {
        if cancel.is_cancelled() {
            return Err("Device run cancelled".into());
        }
        rows.push(Reading::run(&d, mode, scratch.path(), cancel)?);
    }
    let wired = &rows[2].drive;
    if let Some(r) = saved.as_ref()
        && (r.flash != wired.flash || r.wired_steps != wired.steps)
    {
        return Err("Offline replay changed the controller or a recorded tick".into());
    }
    let bytes = serde_json::to_vec(&Record {
        board: source.clone(),
        flash: wired.flash.clone(),
        wired_steps: wired.steps.clone(),
    })
    .map_err(|e| e.to_string())?;
    let path = if let Some(path) = replay {
        path
    } else {
        let mut tmp = tempfile::Builder::new()
            .prefix("lince-drive-")
            .suffix(".json")
            .tempfile()
            .map_err(|e| e.to_string())?;
        tmp.write_all(&bytes).map_err(|e| e.to_string())?;
        if cancel.is_cancelled() {
            return Err("Device run cancelled".into());
        }
        let (_, path) = tmp.keep().map_err(|e| e.to_string())?;
        path.display().to_string()
    };
    Ok((rows, path, source.clone()))
}

fn run(w: &mut World, bench: Rc<RefCell<Bench>>, changed: Signal<u64>, replay: Option<String>) {
    let prepared = (|| -> Result<_, String> {
        let mut b = bench.borrow_mut();
        let device = b.device.as_mut().ok_or("Missing device")?;
        let board = device.board()?;
        let previous = replay.clone();
        let cancel = Arc::new(lince_worker::Cancel::new().map_err(|e| e.to_string())?);
        b.running = Some(cancel.clone());
        b.error.clear();
        Ok((board, previous, cancel))
    })();
    let (board, previous, cancel) = match prepared {
        Ok(v) => v,
        Err(e) => {
            bench.borrow_mut().error = e;
            return;
        }
    };
    crate::study_waiter::wait(
        w,
        move || compare(board, previous, &cancel),
        move |w, result| {
            let mut b = bench.borrow_mut();
            if b.running.take().is_some_and(|c| c.is_cancelled()) {
                b.error = "Cancelled · previous result retained".into();
            } else {
                match result {
                    Ok((rows, archive, source)) => {
                        b.device = source.open().ok();
                        b.archive = archive;
                        b.rows = rows;
                        b.selected = 2;
                        b.replayed = replay.is_some();
                    }
                    Err(e) => b.error = e,
                }
            }
            drop(b);
            let n = w.get(changed);
            w.set(changed, n + 1);
        },
    );
}

fn results(
    w: &mut World,
    body: NodeIdx,
    bench: &Bench,
    b: &Rc<RefCell<Bench>>,
    changed: Signal<u64>,
) {
    let Some(row) = bench.rows.get(bench.selected) else {
        return;
    };
    let chips = look::wrap_row(w, body);
    for (idx, other) in bench.rows.iter().enumerate() {
        let (duty, amps, speed) = row.difference(other);
        let label = format!(
            "{} · Δmax {:.3} duty, {:.4} A, {:.4} rad/s",
            MODES[idx], duty, amps, speed
        );
        if row.compatible(other) && idx != bench.selected {
            let b = b.clone();
            look::button(w, chips, &label, move |w| {
                b.borrow_mut().selected = idx;
                let n = w.get(changed);
                w.set(changed, n + 1);
            });
        } else {
            let state = if idx == bench.selected {
                "selected"
            } else {
                "incompatible"
            };
            look::label(
                w,
                chips,
                look::BODY,
                look::INK,
                &format!("{label} · {state}"),
            );
        }
    }
    let state = if bench.replayed {
        "Offline replay matched every tick"
    } else {
        "Firmware restarted per run"
    };
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        &format!(
            "{state} · representation selection preserves the trace · flash {}\n{}\nADC0 {:.6} → {:.6} V · U2 PWM → 6 V bridge → winding → flywheel → ADC1",
            row.drive.flash, row.mapping, row.sensor[0], row.sensor[1]
        ),
    );
    for i in [0, CHANGE - 1, CHANGE, STEPS - 1] {
        let s = &row.drive.steps[i];
        look::label(
            w,
            body,
            look::BODY,
            look::INK,
            &format!(
                "{} ns · ADC {:?} · x2 {} at {} ns · duty {:.3}% · {:.5} A · {:.4} rad/s · {:.5} rad",
                s.ns,
                s.adc,
                s.x2,
                s.compare_ns,
                s.duty * 100.,
                s.amps,
                s.speed,
                s.angle
            ),
        );
    }
    look::paragraph(w, body, look::BODY, look::INK, &row.resources);
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        "Targets · MCU ≥1× · ≤16 unknowns, 16 MiB retained and 1000 µs CPU per simulated ms per solve group. ADC time includes reconstruction of both DC states.",
    );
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
    if let Some(c) = bench.running.clone() {
        look::button(w, body, "Cancel device run", move |_| c.cancel());
        return;
    }
    look::paragraph(w, body, look::BODY, look::INK, mcu::TARGET);
    let file = look::field(w, body, "Offline device recording", &bench.archive, 4096);
    let row = look::wrap_row(w, body);
    for (label, replay) in [
        ("Run controller and change sensor", false),
        ("Reopen and replay offline", true),
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            if b.borrow().running.is_none() {
                let path = replay.then(|| look::field_text(w, file).trim().to_string());
                run(w, b.clone(), changed, path);
                let rev = w.get(changed);
                w.set(changed, rev + 1);
            }
        });
    }
    results(w, body, &bench, b, changed);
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
                if result.is_ok()
                    && matches!(action, "Change sensor voltage" | "Toggle signal jumper")
                {
                    b.rows.clear();
                    b.archive.clear();
                }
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
