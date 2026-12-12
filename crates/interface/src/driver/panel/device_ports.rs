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
use mcu::Mode::{Authored, Functional, Wired};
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
    route: Option<[mcu::Mode; 4]>,
    transition: String,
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
        let (v, i) = mcu::SignalNets {
            source,
            adc,
            revision: self.wired.revision(),
        }
        .sample(self.sensor)?;
        Ok((v, i, mapping))
    }

    fn plan(&self, modes: [mcu::Mode; 4]) -> Result<(mcu::DrivePlan, [String; 3]), String> {
        let (source, adc, design) = self.endpoints(false)?;
        let authored = mcu::SignalNets {
            source,
            adc,
            revision: self.design.revision(),
        };
        let (source, adc, contacts) = self.endpoints(true)?;
        let wired = mcu::SignalNets {
            source,
            adc,
            revision: self.wired.revision(),
        };
        Ok((
            mcu::DrivePlan {
                authored,
                wired,
                initial_volts: self.sensor,
                modes,
            },
            [
                design,
                "Functional module · SIGNAL to ADC0 · loaded divider transfer".into(),
                contacts,
            ],
        ))
    }
}

const MODES: [&str; 4] = [
    "Authored circuit",
    "Functional transfer",
    "Wired contacts",
    "Live transitions",
];
const DEFAULT_ROUTE: [mcu::Mode; 4] = [Authored, Functional, Wired, Authored];
const STEPS: usize = mcu::DEVICE_STEPS;
const CHANGE: usize = STEPS / 2;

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
    #[serde(default)]
    trial: Option<Trial>,
}

/// Keep deterministic evidence separate from measurements of this execution.
#[derive(Serialize, Deserialize, PartialEq)]
struct Trial {
    plan: mcu::DrivePlan,
    references: [Vec<mcu::Sample>; 2],
    // None means the requested transition failed the reference comparisons.
    run: Option<(Vec<mcu::Switch>, Vec<mcu::Sample>)>,
}

struct Reading {
    mapping: String,
    sensor: [f64; 2],
    drive: mcu::ControlLoop,
    resources: String,
}

fn resources(drive: &mcu::ControlLoop, end_ns: u64) -> String {
    const MAX_BYTES: usize = 16 * 1024 * 1024;
    let mut lines = Vec::new();
    let mut group = |name: &str, unknowns: usize, bytes: usize, cpu_ns: u64, active_ns: u64| {
        let cost = cpu_ns as f64 * 1000. / active_ns as f64;
        let ok = unknowns <= 16 && bytes <= MAX_BYTES && cost <= 1000.;
        lines.push(format!(
            "{name} · {unknowns} unknowns · {bytes} state bytes · {cost:.3} µs CPU/ms over {:.2} ms · {}",
            active_ns as f64 / 1e6,
            if ok { "within budget" } else { "budget exceeded" }
        ));
    };
    for (idx, port) in drive.ports.iter().enumerate() {
        if port.active_ns != 0 {
            group(
                MODES[idx],
                port.unknowns,
                port.retained_bytes,
                port.cpu_ns,
                port.active_ns,
            );
        }
    }
    group(
        "Winding and shaft",
        drive.unknowns,
        drive.retained_bytes,
        drive.shaft_cpu_ns,
        end_ns,
    );
    group(
        "Flywheel · 6 velocity degrees of freedom",
        6,
        drive.body_bytes,
        drive.body_cpu_ns,
        end_ns,
    );
    group(
        "MCU · discrete",
        0,
        drive.mcu_bytes,
        drive.mcu_cpu_ns,
        end_ns,
    );
    let factor = end_ns as f64 / drive.mcu_wall_ns.max(1) as f64;
    lines.push(format!(
        "MCU {} instructions · {factor:.2}× · {}
Rigid speed residual {:.3e} rad/s · energy residual {:.3e} J
Two-pole reference · max ΔI {:.3e} A · max Δω {:.3e} rad/s",
        drive.retired,
        if factor >= 1. {
            "real time met"
        } else {
            "below real time"
        },
        drive.max_speed_error,
        drive.energy_residual,
        drive.analytic_current_error,
        drive.analytic_speed_error
    ));
    lines.join(
        "
",
    )
}

impl Reading {
    fn run(
        plan: mcu::DrivePlan,
        mapping: String,
        scratch: &std::path::Path,
        cancel: &lince_worker::Cancel,
    ) -> Result<Self, String> {
        if cancel.is_cancelled() {
            return Err("Device run cancelled".into());
        }
        let drive = mcu::drive_plan(scratch, plan, cancel)?;
        let end_ns = drive.steps.last().ok_or("No device output")?.ns;
        if drive.steps.len() != STEPS
            || drive.volts.len() != STEPS
            || end_ns == 0
            || drive.max_speed_error > 1e-4
            || drive.ports.iter().map(|p| p.active_ns).sum::<u64>() != end_ns
        {
            return Err("Incomplete device run or rigid load diverged from the shaft".into());
        }
        let resources = resources(&drive, end_ns);
        Ok(Self {
            mapping,
            sensor: [drive.volts[0], drive.volts[CHANGE]],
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
                .all(|(a, b)| {
                    a.ns == b.ns
                        && a.compare_ns == b.compare_ns
                        && a.adc == b.adc
                        && a.x2 == b.x2
                        && (a.angle - b.angle).abs() <= 1e-6
                })
            && matches!(self.difference(other), (d,i,w) if d == 0. && i <= 1e-8 && w <= 1e-6)
    }
}

struct Comparison {
    rows: Vec<Reading>,
    path: String,
    board: Board,
    route: [mcu::Mode; 4],
    transition: String,
}

fn compare(
    board: Board,
    replay: Option<String>,
    requested: [mcu::Mode; 4],
    cancel: &lince_worker::Cancel,
) -> Result<Comparison, String> {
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
    let recorded = saved.as_ref().and_then(|r| r.trial.as_ref());
    let route = recorded.map_or(requested, |t| t.plan.modes);
    let (plan, mapping) = d.plan(route)?;
    if recorded.is_some_and(|r| r.plan != plan) {
        return Err("Saved signal terminals or component revisions changed".into());
    }
    let mut rows = Vec::new();
    for mode in [Authored, Functional, Wired] {
        let reference = mcu::DrivePlan {
            modes: [mode; 4],
            ..plan
        };
        rows.push(Reading::run(
            reference,
            mapping[mode as usize].clone(),
            scratch.path(),
            cancel,
        )?);
    }
    let mut trial = Trial {
        plan,
        references: [rows[0].drive.steps.clone(), rows[1].drive.steps.clone()],
        run: None,
    };
    let transition = if saved.is_some() && recorded.is_none() {
        "Legacy archive · wired trace only, no transitions recorded".to_string()
    } else if let Some(pair) = route
        .windows(2)
        .find(|p| !rows[p[0] as usize].compatible(&rows[p[1] as usize]))
    {
        format!(
            "Switch refused · {:?} to {:?} changes the signal or controller response. Check the jumper.",
            pair[0], pair[1]
        )
    } else {
        let live = Reading::run(
            plan,
            mapping.join(
                "
",
            ),
            scratch.path(),
            cancel,
        )?;
        if !live.compatible(&rows[route[0] as usize]) {
            return Err("The switched controller diverged from its validated reference".into());
        }
        let mut events = vec![format!(
            "One boot · pinned firmware, winding and load · start {:?}",
            route[0]
        )];
        for e in &live.drive.switches {
            events.push(format!(
                "{} ns · {:?} → {:?} · PC {:#x} · x2 {} · {} retired",
                e.ns, e.from, e.to, e.pc, e.x2, e.retired
            ));
        }
        trial.run = Some((live.drive.switches.clone(), live.drive.steps.clone()));
        rows.push(live);
        events.join(
            "
",
        )
    };
    let wired = &rows[2].drive;
    if let Some(r) = saved.as_ref()
        && (r.flash != wired.flash
            || r.wired_steps != wired.steps
            || recorded.is_some_and(|t| t != &trial))
    {
        return Err("Offline replay changed the controller, a switch or a recorded tick".into());
    }
    let bytes = serde_json::to_vec(&Record {
        board: source.clone(),
        flash: wired.flash.clone(),
        wired_steps: wired.steps.clone(),
        trial: Some(trial),
    })
    .map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 && replay.is_none() {
        return Err("Device archive exceeds the 1 MiB replay limit".into());
    }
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
    Ok(Comparison {
        rows,
        path,
        board: source.clone(),
        route,
        transition,
    })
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
        Ok((board, previous, cancel, b.route.unwrap_or(DEFAULT_ROUTE)))
    })();
    let (board, previous, cancel, route) = match prepared {
        Ok(v) => v,
        Err(e) => {
            bench.borrow_mut().error = e;
            return;
        }
    };
    crate::study_waiter::wait(
        w,
        move || compare(board, previous, route, &cancel),
        move |w, result| {
            let mut b = bench.borrow_mut();
            if b.running.take().is_some_and(|c| c.is_cancelled()) {
                b.error = "Cancelled · previous result retained".into();
            } else {
                match result {
                    Ok(result) => {
                        b.device = result.board.open().ok();
                        b.archive = result.path;
                        b.rows = result.rows;
                        b.selected = b.rows.len() - 1;
                        b.route = Some(result.route);
                        b.transition = result.transition;
                        b.replayed = replay.is_some();
                    }
                    Err(e) => b.error = e,
                }
            }
            drop(b);
            if let Some(n) = w.peek(changed) {
                w.set(changed, n + 1);
            }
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
    look::paragraph(w, body, look::BODY, look::INK, &bench.transition);
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Inspect recorded traces. Reference runs each boot the same firmware.",
    );
    let chips = look::wrap_row(w, body);
    for (idx, other) in bench.rows.iter().enumerate() {
        let (duty, amps, speed) = row.difference(other);
        let label = format!(
            "{}{} · Δmax {:.3} duty, {:.4} A, {:.4} rad/s",
            MODES[idx],
            if row.compatible(other) {
                ""
            } else {
                " (incompatible)"
            },
            duty,
            amps,
            speed
        );
        if idx != bench.selected {
            let b = b.clone();
            look::button(w, chips, &label, move |w| {
                b.borrow_mut().selected = idx;
                let n = w.get(changed);
                w.set(changed, n + 1);
            });
        } else {
            look::label(
                w,
                chips,
                look::BODY,
                look::INK,
                &format!("{label} · selected"),
            );
        }
    }
    let state = if bench.replayed {
        "Offline replay matched every tick"
    } else {
        "Recorded in this session"
    };
    look::paragraph(
        w,
        body,
        look::BODY,
        look::INK,
        &format!(
            "{state} · flash {}\n{}\nADC0 {:.6} → {:.6} V · U2 PWM → 6 V bridge → winding → flywheel → ADC1",
            row.drive.flash, row.mapping, row.sensor[0], row.sensor[1]
        ),
    );
    let quarter = STEPS / 4;
    for i in [
        0,
        quarter - 1,
        quarter,
        CHANGE - 1,
        CHANGE,
        CHANGE + quarter - 1,
        CHANGE + quarter,
        STEPS - 1,
    ] {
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
        "Targets per group · ≤16 unknowns, 16 MiB of state and 1000 µs CPU per active simulated ms. MCU ≥1×. State includes circuit storage, CPU and loaded segments, and the world and body structures. Excludes traces, allocator overhead, inactive GPIO and engine scratch.",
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
    look::paragraph(
        w,
        body,
        look::SMALL,
        look::MUTED,
        "Choose the sensor path at each boundary. Click to cycle paths. Voltage changes at step 16. Offline replay uses the saved sequence.",
    );
    let sequence = look::wrap_row(w, body);
    for (k, mode) in bench.route.unwrap_or(DEFAULT_ROUTE).into_iter().enumerate() {
        let b = b.clone();
        let label = format!("Step {} · {:?}", k * (STEPS / 4), mode);
        look::button(w, sequence, &label, move |w| {
            let mut b = b.borrow_mut();
            let route = b.route.get_or_insert(DEFAULT_ROUTE);
            route[k] = match route[k] {
                Authored => Functional,
                Functional => Wired,
                Wired => Authored,
            };
            b.rows.clear();
            b.error.clear();
            drop(b);
            let rev = w.get(changed);
            w.set(changed, rev + 1);
        });
    }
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
