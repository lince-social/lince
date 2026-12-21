//! A restart stores the differential drive state. Rebuild hidden solver
//! state (including the Rapier warm start) by replaying the prefix exactly.
//! A key match alone is insufficient. Require the entire ordered result to
//! match before replacing the current trace.
use super::*;
use lince_ailuros_project::session::sha256_hex;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Keys {
    pub assembly: String,
    pub solver: String,
    pub inputs: String,
}

pub fn solver() -> String {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        let src = concat!(
            include_str!("../motion.rs"),
            include_str!("timeline.rs"),
            include_str!("mass.rs"),
            include_str!("drives.rs"),
            include_str!("road.rs"),
            include_str!("branch.rs"),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/jointed/ground.rs"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/articulation/spatial/motor.rs"
            )),
            include_str!("replay.rs"),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/jointed.rs"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/jointed/driven.rs"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/jointed/study.rs"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/jointed/assembly.rs"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/articulation/spatial.rs"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../dynamics/src/articulation/spatial/principal.rs"
            )),
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        );
        format!(
            "{SOLVER}/{}/{}/{}/{}",
            spatial::PRECISION,
            std::env::consts::ARCH,
            std::env::consts::OS,
            sha256_hex(src.as_bytes())
        )
    })
    .clone()
}

pub(super) fn keys(m: &Model, c: &Config, inputs: &Inputs, k: &Key) -> Result<Keys, String> {
    let mut sources = inputs.clone();
    sources.0.remove(&k.path());
    let assembly = study::assembly_hash(&m.assembly.bodies, &m.assembly.constraints);
    let digest = |bytes: Result<Vec<u8>, serde_json::Error>| {
        bytes.map(|b| sha256_hex(&b)).map_err(|e| e.to_string())
    };
    Ok(Keys {
        assembly: digest(serde_json::to_vec(&(
            assembly,
            &m.anchors,
            sources,
            &c.measured,
            &c.chassis,
        )))?,
        solver: solver(),
        inputs: digest(serde_json::to_vec(c))?,
    })
}
impl Timeline {
    fn checkpoint(&self, i: usize) -> Result<study::Checkpoint, String> {
        let s = self.samples.get(i).ok_or("No such checkpoint")?;
        Ok(study::Checkpoint {
            assembly_hash: self.keys.assembly.clone(),
            solver: self.keys.solver.clone(),
            inputs_hash: self.keys.inputs.clone(),
            at_ns: s.at_ns,
            state: s.pose.encode(),
        })
    }
}

pub(super) struct Resume {
    pub source: String,
    pub point: study::Checkpoint,
    pub samples: Vec<Sample>,
}
impl Resume {
    pub fn check(&self, k: &Keys) -> Result<study::Sample, String> {
        self.point
            .accepts(&k.assembly, &k.solver, &k.inputs)
            .map_err(|e| e.to_string())?;
        study::Sample::restored(&self.point).map_err(|e| e.to_string())
    }
    pub fn compare(&self, samples: &[Sample]) -> Result<String, String> {
        if samples.len() != self.samples.len() {
            return Err("Checkpoint has a different number of samples".into());
        }
        for (i, (a, b)) in samples.iter().zip(&self.samples).enumerate() {
            if a != b {
                return Err(format!("Replay differs at step {i} · original trace kept"));
            }
        }
        Ok(format!(
            "Restored {} at {} ns · {} ordered samples identical",
            self.source,
            self.point.at_ns,
            samples.len()
        ))
    }
}

pub(super) fn restore(s: &Session, k: Key, from: &str, at: &str) -> Result<Job, String> {
    let source = if from.is_empty() {
        k.clone()
    } else {
        key(from)?
    };
    let old = source.historical::<Timeline>(s)?;
    let i = index(&old.data, at)?;
    let resume = Resume {
        source: source.id,
        point: old.data.checkpoint(i)?,
        samples: old.data.samples,
    };
    let c = k.read::<Config>(s)?;
    prepare_run(s, k, c, Some(resume))
}

pub(super) fn controls<const N: usize>(w: &mut World, view: &Rc<Castle>, form: &forms::Form<N>) {
    caption(
        w,
        form.section,
        "Restore uses the saved inputs and the inspected step. Leave the checkpoint name empty to replay this same run. A difference keeps the original result.",
    );
    let row = look::wrap_row(w, form.section);
    let source = forms::input(w, row, "Checkpoint name", "", 140.);
    let (id, query) = (form.id, form.query);
    let v = view.clone();
    look::button(w, row, "Restore motion checkpoint", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let result = key(forms::text(w, id).trim()).and_then(|k| {
            let text = forms::text(w, query);
            restore(
                &shared.session.borrow(),
                k.clone(),
                forms::text(w, source).trim(),
                text.split_whitespace().next().unwrap_or("last"),
            ).map(|job| (k, job))
        });
        match result {
            // A replay writes a new timeline, even when all samples agree.
            // Record the new receipt after checking the checkpoint, exactly
            // as Run does. A refused checkpoint leaves the prior run current.
            Ok((key, job)) => studies::jobs::submit_study(
                w, &v, &shared, Motion::TITLE, Motion::BUDGET_MS, key, job,
            ),
            Err(e) => v.say(w, format!("Restore refused · {e}")),
        }
    });
}
