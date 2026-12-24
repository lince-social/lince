use std::time::Duration;

use lince_worker::launcher::Report;
use lince_worker::{
    Adopt, Budget, Cancel, Input, Job, JobResult, Launcher, Limits, MIB, Outcome, Request,
    Requirement, SealedBlob,
};

use crate::study::{self, Conditions, Parameters, Results};

const BASE_MEMORY: u64 = 96 * MIB;

pub fn limits_for(residues: usize) -> Limits {
    let n = 3 * residues as u64;
    let matrix = n * n * 8;
    let memory = (BASE_MEMORY + 6 * matrix).min(Limits::LABORATORY.memory);
    let wall = if residues <= 200 {
        Duration::from_secs(60)
    } else {
        Limits::LABORATORY.wall
    };
    Limits {
        memory,
        cores: 1,
        processes: 4,
        wall,
    }
}

#[derive(Debug)]
pub struct Bounded {
    pub report: Report,
    pub limits: Limits,
    pub results: Option<Results>,
    pub answer: Option<(Vec<u8>, String)>,
    pub worker: String,
}

impl Bounded {
    pub fn status(&self) -> String {
        match (&self.report.outcome, &self.results) {
            (Outcome::Completed(_), Some(_)) => "completed".into(),
            (Outcome::Completed(JobResult::Failed(why)), None) => format!("failed: {why}"),
            (other, _) => other.words(),
        }
    }
}

pub fn worker_identity(report: &Report, limits: &Limits) -> String {
    format!(
        "{} {} · {} · {} MiB, {} core{}, {} s",
        study::METHOD,
        env!("CARGO_PKG_VERSION"),
        report
            .enforcement
            .as_ref()
            .map_or_else(|| "not started".to_string(), |e| e.trust().words()),
        limits.memory / MIB,
        limits.cores,
        if limits.cores == 1 { "" } else { "s" },
        limits.wall.as_secs()
    )
}

pub fn run(
    launcher: &Launcher,
    name: &str,
    bytes: &[u8],
    residues: usize,
    conditions: &Conditions,
    cancel: &Cancel,
    store: &mut dyn Adopt,
) -> Result<Bounded, String> {
    conditions.check(residues)?;
    let limits = limits_for(residues);
    let parameters = serde_json::to_vec(&Parameters {
        name: name.to_string(),
        conditions: conditions.clone(),
    })
    .map_err(|e| format!("its parameters: {e}"))?;
    let source = SealedBlob::from_bytes("protein-specimen", bytes)
        .map_err(|e| format!("the specimen could not be sealed: {e}"))?;
    let lease = Budget::new(limits.memory, limits.cores)
        .reserve(&limits)
        .map_err(|e| e.to_string())?;
    let request = Request {
        name: "protein-study".into(),
        job: Job::Method {
            name: study::METHOD.into(),
            input: 0,
            parameters,
        },
        inputs: vec![Input::Sealed(source)],
        limits,
        readable: Vec::new(),
        requirement: Requirement::LabelTrusted,
    };
    let report = launcher.run(request, lease, cancel, store);
    let worker = worker_identity(&report, &limits);
    let (results, answer) = match &report.outcome {
        Outcome::Completed(JobResult::Method { answer, .. }) => {
            let results = study::decode(answer)?;
            let hash = blake3::hash(answer).to_hex().to_string();
            (Some(results), Some((answer.clone(), hash)))
        }
        _ => (None, None),
    };
    Ok(Bounded {
        report,
        limits,
        results,
        answer,
        worker,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_sized_to_the_specimen_under_the_laboratory_ceiling() {
        let small = limits_for(36);
        assert_eq!(small.memory, BASE_MEMORY + 6 * 108 * 108 * 8);
        assert_eq!(small.cores, 1);
        assert_eq!(small.wall, Duration::from_secs(60));
        let large = limits_for(1_000);
        assert!(large.memory <= Limits::LABORATORY.memory);
        assert_eq!(large.wall, Limits::LABORATORY.wall);
    }
}
