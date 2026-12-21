//! Re-read the bounded observations on every admission. Frozen labels
//! describe a past decision. Only current study fields and operator samples
//! can support a new observation.
use super::*;
use crate::session::Staged;

#[derive(Deserialize)]
struct Key {
    kind: String,
    id: String,
}
#[derive(Deserialize)]
struct Recipe<T> {
    schema: String,
    key: Key,
    data: T,
}
#[derive(Deserialize)]
struct Field<T> {
    schema: String,
    key: Key,
    producer: String,
    inputs: Pins,
    data: T,
}

// Only the columns used to bind the accepted policy and its operating window.
#[derive(Deserialize)]
struct Operating {
    adopted: String,
    folder: String,
}
#[derive(Deserialize)]
struct Envelope {
    activation_ns: u64,
    motion: [f64; 3],
    protection: [f64; 3],
    zone: [f64; 4],
    serials: [String; 2],
    physical: bool,
}
#[derive(Deserialize)]
struct Controller {
    timing: [u64; 4],
    protection: [f64; 3],
    missed: Vec<u64>,
}
#[derive(Deserialize)]
struct Adoption {
    controller: String,
    comparison: String,
    digest: String,
}
#[derive(Deserialize)]
struct Scores {
    scores: [Score; 2],
}
#[derive(Deserialize)]
struct Score {
    name: String,
    period: u64,
    duration: u64,
    complete: bool,
}

struct Review<'a> {
    session: &'a Session,
    pins: &'a Pins,
}

fn decode<T: DeserializeOwned>(file: &Staged, path: &str) -> Result<T, String> {
    if file.bytes.len() > 32 * 1024 * 1024 {
        return Err(format!("Stop evidence exceeds 32 MiB · {path}"));
    }
    serde_json::from_slice(&file.bytes).map_err(|e| format!("Review {path} · {e}"))
}

fn recipe(kind: &str, id: &str) -> String {
    format!("experiments/{kind}.{id}.study.json")
}

impl Review<'_> {
    fn pinned(&self, path: &str, role: Role) -> Result<&Staged, String> {
        self.session
            .sources()
            .get(path)
            .filter(|f| f.role == role && self.pins.get(path) == Some(&f.digest))
            .ok_or_else(|| format!("Missing or changed stop evidence · {path}"))
    }

    fn read<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<T, String> {
        study_id(id)?;
        let path = recipe(kind, id);
        let r: Recipe<T> = decode(self.pinned(&path, Role::Source)?, &path)?;
        if r.schema != "ailuros.study/1" || r.key.kind != kind || r.key.id != id {
            return Err(format!("Review the stop recipe identity · {path}"));
        }
        Ok(r.data)
    }

    fn field<T: DeserializeOwned>(
        &self,
        kind: &str,
        id: &str,
        producer: &str,
        required: &[&str],
    ) -> Result<T, String> {
        study_id(id)?;
        let path = format!("experiments/{kind}.{id}.field.json");
        let file = self.pinned(&path, Role::Derived)?;
        let field: Field<T> = decode(file, &path)?;
        if field.schema != "ailuros.field/1"
            || field.key.kind != kind
            || field.key.id != id
            || field.producer != producer
            || file.producer.as_deref() != Some(producer)
            || !field.inputs.keys().eq(file.inputs.iter())
            || !field.inputs.contains_key(&recipe(kind, id))
            || required.iter().any(|key| !field.inputs.contains_key(*key))
            || field
                .inputs
                .iter()
                .any(|(key, d)| self.pins.get(key) != Some(d))
        {
            return Err(format!("Review the stop study and its inputs · {path}"));
        }
        Ok(field.data)
    }

    fn limits(&self, g: &Safeguards) -> Result<(Controller, u64), String> {
        let choice: Operating = self.read("operating", &g.limits)?;
        let controller: Controller = self.read("controller", &g.controller)?;
        let adopted: Adoption = self.read("adopted", &choice.adopted)?;
        let selected = recipe("controller", &g.controller);
        let comparison = format!("experiments/policies.{}.field.json", choice.adopted);
        let policy: Scores = self.field(
            "policies",
            &choice.adopted,
            "controller-comparison/1",
            &[&selected],
        )?;
        let score = policy
            .scores
            .iter()
            .find(|r| r.name == g.controller)
            .ok_or("The adopted controller is missing from the comparison.")?;
        if adopted.controller != g.controller
            || adopted.comparison != choice.adopted
            || self.pins.get(&comparison) != Some(&adopted.digest)
            || policy.scores.iter().any(|r| !r.complete)
            || score.period != controller.timing[0]
            || score.duration == 0
        {
            return Err("Review the controller comparison and adoption.".into());
        }
        let field: Envelope = self.field(
            "operating",
            &g.limits,
            "assembled-limits/1",
            &[&selected, &comparison, &recipe("adopted", &choice.adopted)],
        )?;
        if !field.physical
            || field.serials != g.serials
            || field.activation_ns != g.duration_ns
            || field.protection[2] != controller.protection[2]
            || field.protection[2] <= 0.
            || g.window
                != window(
                    field.activation_ns,
                    field.motion[0],
                    field.zone,
                    field.protection[2],
                )
        {
            return Err("Review the operating window and fitted pair.".into());
        }
        let root = format!("firmware/{}/", choice.folder);
        for (file, role) in [
            ("src/configured.rs", Role::Source),
            ("installation.json", Role::Source),
            ("build/build.json", Role::Derived),
        ] {
            self.pinned(&format!("{root}{file}"), role)?;
        }
        Ok((controller, score.duration))
    }

    fn physical(
        &self,
        g: &Safeguards,
        stop: &Stop,
        pair: &sequence::Repeat,
        margin: f64,
    ) -> Result<(), String> {
        let file = self.pinned(&stop.path, Role::Evidence)?;
        let t: measurement::Trial = decode(file, &stop.path)?;
        let controller = recipe("controller", &g.controller);
        if t.label()? != stop.path
            || t.controller != g.controller
            || t.kind != stop.kind
            || t.condition != stop.cause
            || t.units != g.serials
            || t.slots[0] != pair.left
            || t.slots[1] != pair.right
            || !t.inputs.contains_key(&controller)
            || t.inputs
                .iter()
                .any(|(key, d)| self.pins.get(key) != Some(d))
            || self.session.sources().keys().any(|path| {
                path.starts_with("firmware/")
                    && !path.contains("/build/")
                    && !t.inputs.contains_key(path)
            })
        {
            return Err(format!(
                "Review the measured stop configuration · {}",
                stop.path
            ));
        }
        let result = measurement::recovery_evidence(&t.samples, t.accuracy, margin, t.recovery)?;
        if result.status != Status::Passed
            || result.restarts != 0
            || result.summary != stop.conclusion
        {
            return Err(format!(
                "Review the measured {} stop · {}",
                t.condition, result.summary
            ));
        }
        Ok(())
    }
}

impl Safeguards {
    pub fn current(&self, s: &Session, p: &Plan) -> Result<(), String> {
        self.check(p)?;
        let pair = p
            .repeat
            .as_ref()
            .ok_or("Identify the moving configuration.")?;
        let stale = s.stale_derivations();
        for (path, d) in &self.pins {
            if stale.contains_key(path) || s.sources().get(path).map(|f| &f.digest) != Some(d) {
                return Err(format!("Stale controller or stop evidence · {path}"));
            }
        }
        let r = Review {
            session: s,
            pins: &self.pins,
        };
        let (ctrl, end) = r.limits(self)?;
        for (cause, path) in &self.simulation {
            let id = path
                .strip_prefix("experiments/drive_fault.")
                .and_then(|v| v.strip_suffix(".field.json"))
                .ok_or("Choose the recorded fault study.")?;
            let c: simulated::Scenario = r.read("drive_fault", id)?;
            if c.cause != *cause || c.controller != self.controller {
                return Err(format!("Wrong fault or controller · {path}"));
            }
            let result: simulated::Outcome = r.field(
                "drive_fault",
                id,
                "stop-scenario/2",
                &[&recipe("controller", &self.controller)],
            )?;
            result.verify(&c, ctrl.timing[0], &ctrl.missed, end)?;
        }
        for stop in &self.physical {
            r.physical(self, stop, pair, ctrl.protection[2])?;
        }
        Ok(())
    }
}
