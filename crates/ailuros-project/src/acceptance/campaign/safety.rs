//! Prior evidence and operator arrangements for reviewing physical
//! repetitions. This data cannot enable, dispatch, or resume motion.
use super::*;

pub mod measurement;
mod review;
pub mod simulated;

fn study_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 96
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(format!("Invalid stop study name · {id}"));
    }
    Ok(())
}

pub fn window(ns: u64, speed: f64, workspace: [f64; 4], braking: f64) -> String {
    format!("{ns} ns · {speed} m/s · workspace {workspace:?} m · braking {braking} m")
}

pub const FAULTS: [&str; 3] = ["link", "unknown", "calibration"];
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub cause: String,
    pub kind: String,
    pub path: String,
    pub conclusion: String,
    pub passed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Safeguards {
    pub limits: String,
    pub controller: String,
    pub serials: [String; 2],
    pub duration_ns: u64,
    pub window: String,
    pub human_stop: String,
    pub stationary: String,
    /// One successful simulated interruption and recovery per required fault.
    pub simulation: BTreeMap<String, String>,
    /// Which faults were actually tried. Missing rows stay untested.
    pub physical: Vec<Stop>,
    pub pins: Pins,
}
impl Safeguards {
    pub fn check(&self, p: &Plan) -> Result<(), String> {
        name(&self.controller)?;
        name(&self.limits)?;
        label("the operator and local stop", &self.human_stop)?;
        label("stationary input and fallback", &self.stationary)?;
        label("the physical operating window", &self.window)?;
        let pair = p
            .repeat
            .as_ref()
            .ok_or("Identify the moving configuration.")?;
        let [left, right] = &self.serials;
        if left == right || pair.left == pair.right
            || p.build.unit(left)?.0 != pair.left
            || p.build.unit(right)?.0 != pair.right
            || self.duration_ns == 0
        {
            return Err(
                "Operating limits must match both fitted pods and a bounded authorization window."
                    .into(),
            );
        }
        let mut observed = BTreeSet::new();
        if self.simulation.len() != FAULTS.len()
            || FAULTS.iter().any(|&cause| {
                self.simulation
                    .get(cause)
                    .is_none_or(|path| {
                        !path.starts_with("experiments/drive_fault.")
                            || !path.ends_with(".field.json")
                            || !observed.insert(path.as_str())
                            || !self.pins.contains_key(path)
                    })
            })
        {
            return Err("Simulate link loss, an incompatible pod and stale calibration for this controller first.".into());
        }
        for stop in &self.physical {
            label("the observed cause", &stop.cause)?;
            if !matches!(stop.kind.as_str(), "floor" | "restrained")
                || !stop.path.starts_with("evidence/stopping/")
                || !observed.insert(stop.path.as_str())
            {
                return Err(format!("Choose a distinct measured stop for {}.", stop.cause));
            }
        }
        if let Some(f) = self
            .physical
            .iter()
            .find(|r| !self.pins.contains_key(&r.path) || !r.passed)
        {
            return Err(format!(
                "Review the measured {} stop before a moving trial · {}",
                f.cause, f.conclusion
            ));
        }
        Ok(())
    }
    /// A simulated fault and a restrained response leave floor travel untested.
    /// Report gaps for the configuration being inspected, without borrowing
    /// observations from a different run or adding an activation requirement.
    pub fn unobserved_stops(&self) -> Vec<String> {
        let mut missing = Vec::new();
        for fault in FAULTS {
            for kind in ["restrained", "floor"] {
                if !self.physical.iter().any(|s| s.cause == fault && s.kind == kind) {
                    missing.push(format!("{fault} · {kind}"));
                }
            }
        }
        missing
    }

    pub fn summary(&self) -> String {
        let mut text = vec![
            format!("{} · {}", self.controller, self.window),
            format!(
                "Human stop {} · stationary fallback {}",
                self.human_stop, self.stationary
            ),
        ];
        for fault in FAULTS {
            let tests = self
                .physical
                .iter()
                .filter(|v| v.cause == fault)
                .map(|v| format!("{} {} · {}", v.kind, v.path, v.conclusion))
                .collect::<Vec<_>>();
            text.push(format!(
                "{fault} · simulation {} · physical {}",
                self.simulation.get(fault).map_or("unrun", String::as_str),
                if tests.is_empty() {
                    "untested".to_owned()
                } else {
                    tests.join(" / ")
                }
            ))
        }
        for stop in self
            .physical
            .iter()
            .filter(|v| !FAULTS.contains(&v.cause.as_str()))
        {
            text.push(format!(
                "Physical {} · {} · {} · {}",
                stop.cause, stop.kind, stop.path, stop.conclusion
            ))
        }
        let missing = self.unobserved_stops();
        if !missing.is_empty() {
            text.push(format!("No stop observation recorded for {}", missing.join(", ")));
        }
        text.join("\n")
    }
}
