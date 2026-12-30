use lince_dynamics::jointed::study::{RollingBase, Travel};
use lince_ecad::{
    Copper, Document, Shape, Side, fabrication, fabrication_review,
    functional::Package,
    powered::{Lamp, Reading},
    routing::{self, B43_DRIVE},
    rules::{self, Limits},
};
use lince_network_solver::motor::Motor;
use lince_scene::{Text, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Setup {
    pub supply: bool,
    pub jumper: bool,
    pub target: bool,
    pub load: i64,
    pub tracks: i64,
    pub bridge: bool,
    pub reversed: bool,
    pub steering: i64,
    pub delay: i64,
    pub traction: i64,
    pub cargo: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            supply: true,
            jumper: false,
            target: false,
            load: 100,
            tracks: 3,
            bridge: false,
            reversed: false,
            steering: 0,
            delay: 0,
            traction: 100,
            cargo: false,
        }
    }
}

impl Setup {
    pub fn read(settings: &[(Text, Value)]) -> Self {
        let mut s = Self::default();
        for (key, value) in settings {
            match (&**key, value) {
                ("bench.supply", Value::Bool(v)) => s.supply = *v,
                ("bench.jumper", Value::Bool(v)) => s.jumper = *v,
                ("bench.target", Value::Bool(v)) => s.target = *v,
                ("bench.load", Value::Int(v @ 50..=400)) => s.load = *v,
                ("bench.tracks", Value::Int(v @ 0..=3)) => s.tracks = *v,
                ("bench.bridge", Value::Bool(v)) => s.bridge = *v,
                ("bench.reversed", Value::Bool(v)) => s.reversed = *v,
                ("bench.steering", Value::Int(v @ -40..=40)) => s.steering = *v,
                ("bench.delay", Value::Int(v @ 0..=400)) => s.delay = *v,
                ("bench.traction", Value::Int(v @ 50..=100)) => s.traction = *v,
                ("bench.cargo", Value::Bool(v)) => s.cargo = *v,
                _ => {}
            }
        }
        s
    }

    pub fn settings(&self) -> Vec<(Text, Value)> {
        vec![
            ("bench.supply".into(), Value::Bool(self.supply)),
            ("bench.jumper".into(), Value::Bool(self.jumper)),
            ("bench.target".into(), Value::Bool(self.target)),
            ("bench.load".into(), Value::Int(self.load)),
            ("bench.tracks".into(), Value::Int(self.tracks)),
            ("bench.bridge".into(), Value::Bool(self.bridge)),
            ("bench.reversed".into(), Value::Bool(self.reversed)),
            ("bench.steering".into(), Value::Int(self.steering)),
            ("bench.delay".into(), Value::Int(self.delay)),
            ("bench.traction".into(), Value::Int(self.traction)),
            ("bench.cargo".into(), Value::Bool(self.cargo)),
        ]
    }

    pub fn board(self) -> Result<Board, String> {
        let mut doc = Package::fixture()?.source()?;
        doc.edit(doc.revision(), |d| {
            routing::unroute(d, B43_DRIVE);
            for segment in routing::b43_drive_segments()
                .iter()
                .take(self.tracks as usize)
            {
                routing::route(d, segment)?;
            }
            if self.bridge {
                d.board.copper.insert(
                    100,
                    Copper::new(
                        1,
                        [6_000_000, 2_000_000],
                        Shape::Track {
                            end: [6_000_000, 4_000_000],
                            width: 300_000,
                            side: Side::Top,
                        },
                    ),
                );
            }
            Ok(())
        })?;
        let limits = Limits {
            clearance: 200_000,
            min_width: 200_000,
            min_drill: 250_000,
            min_ring: 100_000,
            edge: 300_000,
        };
        let rules = rules::check(&doc, limits, &[])?;
        let clean = rules.passes(&doc, limits);
        let design = doc.design();
        let connected = routing::connectivity(design, B43_DRIVE)?.connected();
        let chip = &design.parts[&design.instances[&3].part];
        let candidate = if self.reversed {
            ["STIM", "GND", "VCC", "TIMER"]
        } else {
            ["VCC", "GND", "STIM", "TIMER"]
        };
        let mut mismatches = Vec::new();
        for (id, terminal) in &chip.terminals {
            let presented = candidate
                .get(*id as usize - 1)
                .ok_or("Unknown threshold pin")?;
            if *presented != terminal.label {
                mismatches.push(format!(
                    "pad {} needs {} (got {})",
                    terminal.pad, terminal.label, presented
                ));
            }
        }
        let fault = if !mismatches.is_empty() {
            Some(format!("U1 pinout · {}", mismatches.join(", ")))
        } else if !connected {
            Some("Open DRIVE · route the top trace, via and bottom trace.".into())
        } else if !clean {
            Some(format!(
                "Copper check · {} findings. Remove the VCC to GND bridge.",
                rules.findings.len()
            ))
        } else {
            None
        };
        Ok(Board { doc, fault })
    }

    pub fn capture(self, board: &Board) -> Result<Vec<Reading>, String> {
        let mut lamp = Lamp::new(1).map_err(electrical)?;
        lamp.load(self.load as f64).map_err(electrical)?;
        lamp.supply(self.supply && !self.bridge && !self.reversed)
            .map_err(electrical)?;
        lamp.return_path(self.jumper).map_err(electrical)?;
        (0..180)
            .map(|tick| {
                lamp.step(tick == 20 && self.target && board.fault.is_none())
                    .map_err(electrical)
            })
            .collect()
    }

    pub fn qualify(self) -> Result<Kit, String> {
        let board = self.board()?;
        if let Some(fault) = board.fault {
            return Err(fault);
        }
        if !self.supply {
            return Err("Restore the 5 V supply before testing.".into());
        }
        let test = Self {
            target: true,
            ..self
        };
        let trace = test.capture(&board)?;
        let expected = 5.0 / (self.load as f64 + 0.2);
        if (trace[60].amps - expected).abs() > 1e-6 || trace[60].brightness <= 0.0 {
            return Err("No lamp current. Check the return jumper.".into());
        }
        if trace[0].brightness > 0.
            || trace[179].brightness > 0.
            || (Self {
                jumper: false,
                ..test
            })
            .capture(&board)?[60]
                .brightness
                > 0.
        {
            return Err("Release or open-return check failed.".into());
        }
        let doc = &board.doc;
        let bytes = Package::bind(doc, 1)?.save()?;
        let reopened = Package::reopen(&bytes)?;
        let pin = reopened.probe(&reopened.source()?, "out")?;
        if pin.net != Some(B43_DRIVE) {
            return Err("Output is not on DRIVE.".into());
        }
        let files = fabrication::export(doc, doc.revision())?;
        let review = fabrication_review::compare(doc, &files)?;
        let report = format!(
            "B43 · {} parts · {} terminals · {} nets · J2 pad {} on DRIVE\n{} Ω · {:.2} mA · pulse, release and open return passed",
            review.packages,
            review.terminals,
            review.nets,
            pin.pad,
            self.load,
            trace[60].amps * 1000.
        );
        Ok(Kit {
            report,
            bytes,
            files,
        })
    }
}

fn electrical(error: lince_network_solver::Error) -> String {
    format!("Circuit could not advance · {error:?}")
}

pub(super) struct Board {
    pub doc: Document,
    pub fault: Option<String>,
}

pub(super) struct Kit {
    pub report: String,
    pub bytes: Vec<u8>,
    pub files: fabrication::Files,
}

impl Kit {
    pub fn export(&self) -> Result<String, String> {
        let folder = tempfile::Builder::new()
            .prefix("ailuros-repair-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        let write = |name: &str, bytes: &[u8]| {
            std::fs::write(folder.path().join(name), bytes).map_err(|e| e.to_string())
        };
        for (name, text) in &self.files {
            write(name, text.as_bytes())?;
        }
        write("movement.json", &self.bytes)?;
        write("acceptance.txt", self.report.as_bytes())?;
        Ok(format!("Exported repair kit · {}", folder.keep().display()))
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) struct Frame {
    pub pose: Travel,
    pub ideal: Travel,
    pub amps: f64,
    pub speed: f64,
    pub heat: f64,
    pub braking: bool,
}

pub(super) fn drive(setup: Setup) -> Result<Vec<Frame>, String> {
    let test = Setup {
        target: true,
        ..setup
    };
    let crossing = test.capture(&test.board()?)?;
    let delay = crossing
        .iter()
        .position(|r| r.brightness > 0.)
        .map(|i| i as i64 - 20 + setup.delay);
    let brake_ms = delay.map_or(2000, |ms| 1000 + ms);
    let robot = RollingBase::AILUROS;
    let mut motor = Motor::default();
    if setup.cargo {
        motor.load_kg_m2 *= 2.;
    }
    let mut shafts = [
        motor.connect(0., false).map_err(electrical)?,
        motor.connect(0., false).map_err(electrical)?,
    ];
    let mut trace = Vec::with_capacity(301);
    let mut frame = Frame::default();
    trace.push(frame);
    let turn = setup.steering as f64 / 100.;
    let mut prev = [0.; 2];
    for tick in 1..=800 {
        let mut angles = [0.; 2];
        let mut speed = 0.;
        frame.amps = 0.;
        frame.braking = (tick - 1) * 10 >= brake_ms;
        for (i, shaft) in shafts.iter_mut().enumerate() {
            let ratio = if i == 0 { 1. - turn } else { 1. + turn };
            shaft
                .set_drive(if frame.braking { 0. } else { 4. * ratio })
                .map_err(electrical)?;
            let out = shaft
                .advance(tick as u64 * 10_000_000, 0.)
                .map_err(electrical)?;
            frame.amps += out.amps.abs();
            frame.heat += out.amps * out.amps * motor.ohms * 0.01;
            angles[i] = (prev[i] + out.radians_per_s) * 0.005;
            prev[i] = out.radians_per_s;
            speed += out.radians_per_s * robot.wheel_radius_m / 2.;
        }
        let grip = setup.traction as f64 / 100.;
        frame.speed = speed * grip;
        frame.pose = robot.advance(&frame.pose, angles[0], angles[1], grip);
        frame.ideal = robot.advance(&frame.ideal, angles[0], angles[1], 1.);
        trace.push(frame);
        if frame.braking && frame.speed.abs() < 0.01 {
            break;
        }
    }
    Ok(trace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnose_current_from_the_gate_and_return() {
        let mut s = Setup {
            target: true,
            ..Setup::default()
        };
        let board = s.board().unwrap();
        let fault = s.capture(&board).unwrap();
        assert!(fault[60].gate_v > 4.8);
        assert_eq!(fault[60].brightness, 0.);
        assert!(s.qualify().err().unwrap().contains("jumper"));
        s.jumper = true;
        let good = s.capture(&board).unwrap();
        assert!((good[60].amps * 1000. - 49.9).abs() < 0.01);
        assert!(good[60].brightness > 0.9);
        s.load = 200;
        assert!((s.capture(&board).unwrap()[60].amps * 1000. - 24.975).abs() < 0.01);
        s.supply = false;
        assert!(
            s.capture(&board)
                .unwrap()
                .iter()
                .all(|f| f.gate_v < 0.01 && f.brightness == 0.)
        );
    }

    #[test]
    fn repair_and_recheck_before_issue() {
        let mut s = Setup {
            jumper: true,
            target: true,
            ..Setup::default()
        };
        for tracks in 0..3 {
            s.tracks = tracks;
            assert!(s.qualify().err().unwrap().contains("Open DRIVE"));
        }
        s.tracks = 3;
        s.bridge = true;
        assert!(s.qualify().err().unwrap().contains("Copper"));
        s.bridge = false;
        s.reversed = true;
        assert_eq!(Setup::read(&s.settings()), s);
        let failure = s.qualify().err().unwrap();
        assert!(failure.contains("VCC") && failure.contains("STIM"));
        s.reversed = false;
        let kit = s.qualify().unwrap();
        assert!(kit.report.contains("49.90 mA"));
        assert!(!kit.files.is_empty());
        assert!(Package::reopen(&kit.bytes).is_ok());
    }

    #[test]
    fn steering_slip_and_late_stop_are_reproducible() {
        let s = Setup {
            jumper: true,
            ..Setup::default()
        };
        let straight = drive(s).unwrap();
        let end = straight.last().unwrap();
        assert!(end.braking && end.heat > 0.);
        assert!(end.pose.body_travel_m > 0.);
        let late = drive(Setup { delay: 300, ..s }).unwrap();
        assert!(late.last().unwrap().pose.body_travel_m > end.pose.body_travel_m);
        assert_eq!(drive(s).unwrap(), straight);
        let broken = drive(Setup::default()).unwrap();
        assert!(!broken[200].braking && broken[201].braking);
        assert!(
            broken.last().unwrap().pose.body_travel_m > late.last().unwrap().pose.body_travel_m
        );
        let cargo = drive(Setup { cargo: true, ..s }).unwrap();
        assert_ne!(cargo[40].speed, straight[40].speed);
        let turn = drive(Setup {
            steering: 25,
            traction: 70,
            ..s
        })
        .unwrap();
        let end = turn.last().unwrap();
        assert!(end.pose.heading_rad > 0.);
        assert!(end.ideal.body_travel_m > end.pose.body_travel_m);
    }
}
