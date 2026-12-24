use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::enm::{self, Analysis, Mode};
use crate::specimen::{self, Specimen};

pub const METHOD: &str = "laboratory.normal-modes";
pub const PROTOCOL: &str =
    "Elastic-network normal modes (ANM over alpha carbons) against the file's B-factors";
pub const CLAIM: &str = "Harmonic fluctuations about the deposited conformation: no folding or molecular dynamics is inferred.";
pub const SCHEMA: u32 = 1;

pub const CA_REFERENCE: f64 = 3.80;
pub const CA_TOLERANCE: f64 = 0.05;
pub const BREAK: f64 = 4.2;
pub const CIS_LIKE: f64 = 3.3;

pub const CONTROL_CUTOFF: f64 = 15.0;
pub const CUTOFFS: [f64; 4] = [8.0, 10.0, 13.0, 18.0];
pub const MODE_COUNTS: [usize; 3] = [3, 6, 10];
pub const REPLICA_COUNTS: [usize; 4] = [0, 32, 1024, 1];
pub const MAX_REPLICAS: usize = 4096;
const REPLICA_WORK: f64 = 2e11;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conditions {
    pub cutoff: f64,
    pub control_cutoff: f64,
    pub modes: usize,
    pub replicas: usize,
    pub temperature: f64,
    pub seed: u64,
}

impl Default for Conditions {
    fn default() -> Self {
        Conditions {
            cutoff: CUTOFFS[1],
            control_cutoff: CONTROL_CUTOFF,
            modes: MODE_COUNTS[1],
            replicas: REPLICA_COUNTS[0],
            temperature: 300.0,
            seed: 135,
        }
    }
}

impl Conditions {
    pub fn check(&self, residues: usize) -> Result<(), String> {
        for (what, cutoff) in [("condition", self.cutoff), ("control", self.control_cutoff)] {
            if !(cutoff.is_finite() && (4.0..=40.0).contains(&cutoff)) {
                return Err(format!("the {what} cutoff {cutoff} Å is outside 4 to 40 Å"));
            }
        }
        if !(self.temperature.is_finite() && self.temperature > 0.0) {
            return Err(format!(
                "the temperature {} K is not positive",
                self.temperature
            ));
        }
        if self.modes > 3 * residues {
            return Err(format!("{} modes asked of {residues} residues", self.modes));
        }
        let most = replica_budget(residues);
        if self.replicas > most {
            return Err(format!(
                "{} replicas asked: at most {most} for {residues} residues",
                self.replicas
            ));
        }
        Ok(())
    }

    pub fn line(&self) -> String {
        format!(
            "control {} Å · condition {} Å · {} modes · {} · {} K",
            self.control_cutoff,
            self.cutoff,
            self.modes,
            match self.replicas {
                0 => "no replicas".to_string(),
                1 => "1 replica".to_string(),
                n => format!("{n} replicas"),
            },
            self.temperature
        )
    }
}

pub fn replica_budget(residues: usize) -> usize {
    let n = (3 * residues.max(1)) as f64;
    ((REPLICA_WORK / (n * n * n)) as usize).min(MAX_REPLICAS)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Parameters {
    pub name: String,
    pub conditions: Conditions,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    pub steps: usize,
    pub mean: f64,
    pub deviation: f64,
    pub shortest: f64,
    pub longest: f64,
    pub breaks: usize,
    pub cis_like: usize,
    pub reference: f64,
    pub tolerance: f64,
    pub agrees: bool,
    pub radius_of_gyration: f64,
    pub compact_reference: f64,
}

pub fn measure(specimen: &Specimen) -> Measurement {
    let mut steps = Vec::new();
    let (mut breaks, mut cis_like) = (0, 0);
    for pair in specimen.residues.windows(2) {
        if pair[0].chain != pair[1].chain {
            continue;
        }
        let d = distance(pair[0].position, pair[1].position);
        if d > BREAK {
            breaks += 1;
        } else if d < CIS_LIKE {
            cis_like += 1;
        } else {
            steps.push(d);
        }
    }
    let n = steps.len();
    let (mean, deviation, shortest, longest) = if n == 0 {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        let mean = steps.iter().sum::<f64>() / n as f64;
        let var = steps.iter().map(|d| (d - mean) * (d - mean)).sum::<f64>() / n as f64;
        let shortest = steps.iter().copied().fold(f64::INFINITY, f64::min);
        let longest = steps.iter().copied().fold(0.0, f64::max);
        (mean, var.sqrt(), shortest, longest)
    };
    let positions = specimen.positions();
    let count = positions.len().max(1) as f64;
    let mut centre = [0.0; 3];
    for p in &positions {
        for (c, v) in centre.iter_mut().zip(p) {
            *c += v / count;
        }
    }
    let rg = (positions
        .iter()
        .map(|p| {
            let d = distance(*p, centre);
            d * d
        })
        .sum::<f64>()
        / count)
        .sqrt();
    Measurement {
        steps: n,
        mean,
        deviation,
        shortest,
        longest,
        breaks,
        cis_like,
        reference: CA_REFERENCE,
        tolerance: CA_TOLERANCE,
        agrees: n > 0 && (mean - CA_REFERENCE).abs() <= CA_TOLERANCE,
        radius_of_gyration: rg,
        compact_reference: 2.2 * count.powf(0.38),
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub label: String,
    pub cutoff: f64,
    pub contacts: usize,
    pub zero_modes: usize,
    pub rigid: bool,
    pub correlation: Option<f64>,
    pub scale: Option<f64>,
    pub stiffness: Option<f64>,
    pub predicted: Vec<f64>,
    pub modes: Vec<Mode>,
    pub milliseconds: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Replicas {
    pub count: usize,
    pub mean: f64,
    pub low: f64,
    pub high: f64,
    pub perturbation: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Comparison {
    pub correlation_change: Option<f64>,
    pub overlaps: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Results {
    pub schema: u32,
    pub method: String,
    pub version: String,
    pub protocol: String,
    pub claim: String,
    pub specimen: Specimen,
    pub conditions: Conditions,
    pub measurement: Measurement,
    pub control: Run,
    pub condition: Run,
    pub replicas: Option<Replicas>,
    pub comparison: Comparison,
}

impl Results {
    pub fn experimental(&self) -> Vec<Option<f64>> {
        self.specimen.residues.iter().map(|r| r.b_factor).collect()
    }
}

fn paired(fluctuations: &[f64], experimental: &[Option<f64>]) -> (Vec<f64>, Vec<f64>) {
    fluctuations
        .iter()
        .zip(experimental)
        .filter_map(|(p, b)| b.map(|b| (*p, b)))
        .unzip()
}

fn fluctuation_run(
    label: &str,
    positions: &[[f64; 3]],
    experimental: &[Option<f64>],
    cutoff: f64,
    conditions: &Conditions,
) -> Result<(Run, Analysis), String> {
    let began = Instant::now();
    let analysis = enm::analyse(positions, cutoff, conditions.modes)?;
    let (p, o) = paired(&analysis.fluctuations, experimental);
    let correlation = enm::pearson(&p, &o);
    let scale = enm::fit_scale(&p, &o);
    let predicted = analysis
        .fluctuations
        .iter()
        .map(|f| scale.map_or(*f, |s| s * f))
        .collect();
    let run = Run {
        label: label.to_string(),
        cutoff,
        contacts: analysis.contacts,
        zero_modes: analysis.zero_modes,
        rigid: analysis.rigid(),
        correlation,
        scale,
        stiffness: scale.map(|s| enm::stiffness(s, conditions.temperature)),
        predicted,
        modes: analysis.modes.clone(),
        milliseconds: began.elapsed().as_secs_f64() * 1e3,
    };
    Ok((run, analysis))
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn uniform(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        let u1 = 1.0 - self.uniform();
        let u2 = self.uniform();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

fn replicas(
    positions: &[[f64; 3]],
    experimental: &[Option<f64>],
    conditions: &Conditions,
) -> Option<Replicas> {
    if conditions.replicas == 0 {
        return None;
    }
    let mut random = Random(conditions.seed);
    let sigma: Vec<f64> = experimental
        .iter()
        .map(|b| {
            b.map_or(0.0, |b| {
                (b.max(0.0) / (8.0 * std::f64::consts::PI * std::f64::consts::PI)).sqrt()
            })
        })
        .collect();
    let mut found = Vec::with_capacity(conditions.replicas);
    for _ in 0..conditions.replicas {
        let perturbed: Vec<[f64; 3]> = positions
            .iter()
            .zip(&sigma)
            .map(|(p, s)| {
                [
                    p[0] + s * random.normal(),
                    p[1] + s * random.normal(),
                    p[2] + s * random.normal(),
                ]
            })
            .collect();
        let Ok(analysis) = enm::analyse(&perturbed, conditions.cutoff, 0) else {
            continue;
        };
        let (p, o) = paired(&analysis.fluctuations, experimental);
        if let Some(r) = enm::pearson(&p, &o) {
            found.push(r);
        }
    }
    if found.is_empty() {
        return None;
    }
    found.sort_by(f64::total_cmp);
    let n = found.len();
    let at = |q: f64| found[((q * (n - 1) as f64).round() as usize).min(n - 1)];
    Some(Replicas {
        count: n,
        mean: found.iter().sum::<f64>() / n as f64,
        low: at(0.025),
        high: at(0.975),
        perturbation: format!(
            "coordinates perturbed by σ = √(B/8π²) per axis, seed {}",
            conditions.seed
        ),
    })
}

pub fn run(name: &str, bytes: &[u8], conditions: &Conditions) -> Result<Results, String> {
    let specimen = specimen::open(name, bytes)?;
    conditions.check(specimen.residues.len())?;
    let positions = specimen.positions();
    let experimental: Vec<Option<f64>> = specimen.residues.iter().map(|r| r.b_factor).collect();
    let measurement = measure(&specimen);
    let (control, control_modes) = fluctuation_run(
        "Control",
        &positions,
        &experimental,
        conditions.control_cutoff,
        conditions,
    )?;
    let (condition, condition_modes) = fluctuation_run(
        "Condition",
        &positions,
        &experimental,
        conditions.cutoff,
        conditions,
    )?;
    let overlaps = (1..=conditions.modes)
        .map_while(|k| {
            let a = control_modes.mode_vector(k)?;
            let b = condition_modes.mode_vector(k)?;
            enm::overlap(a, b)
        })
        .collect();
    drop((control_modes, condition_modes));
    let comparison = Comparison {
        correlation_change: condition
            .correlation
            .zip(control.correlation)
            .map(|(a, b)| a - b),
        overlaps,
    };
    let replicas = replicas(&positions, &experimental, conditions);
    Ok(Results {
        schema: SCHEMA,
        method: METHOD.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        protocol: PROTOCOL.to_string(),
        claim: CLAIM.to_string(),
        specimen,
        conditions: conditions.clone(),
        measurement,
        control,
        condition,
        replicas,
        comparison,
    })
}

pub fn method(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    let parameters: Parameters =
        serde_json::from_slice(parameters).map_err(|e| format!("its parameters: {e}"))?;
    let results = run(&parameters.name, input, &parameters.conditions)?;
    serde_json::to_vec(&results).map_err(|e| format!("its results: {e}"))
}

pub fn decode(answer: &[u8]) -> Result<Results, String> {
    let results: Results =
        serde_json::from_slice(answer).map_err(|e| format!("the results do not read: {e}"))?;
    if results.schema != SCHEMA {
        return Err(format!(
            "the results have layout {}, this program reads {SCHEMA}",
            results.schema
        ));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FIXTURE;

    fn fixture(conditions: &Conditions) -> Results {
        run("hairpin.mmcif", FIXTURE.as_bytes(), conditions).expect("the study runs")
    }

    #[test]
    fn the_measurement_agrees_with_the_trans_peptide_reference() {
        let results = fixture(&Conditions::default());
        let m = &results.measurement;
        assert_eq!(m.steps, 35);
        assert_eq!((m.breaks, m.cis_like), (0, 0));
        assert!((m.mean - 3.8015).abs() < 2e-3, "mean {}", m.mean);
        assert!(m.agrees);
        assert!(m.shortest > 3.79 && m.longest < 3.81);
        assert!(
            (m.radius_of_gyration - 9.809).abs() < 0.01,
            "{}",
            m.radius_of_gyration
        );
        assert!((m.compact_reference - 8.5865).abs() < 1e-3);
    }

    #[test]
    fn normal_modes_track_the_files_b_factors_at_both_cutoffs() {
        let results = fixture(&Conditions::default());
        let control = &results.control;
        assert_eq!(control.contacts, 428);
        assert_eq!(control.zero_modes, 6);
        assert!(control.rigid);
        let r = control.correlation.expect("r");
        assert!((r - 0.8535).abs() < 2e-3, "control r {r}");
        assert!((control.modes[0].eigenvalue - 0.21046).abs() < 1e-4);
        assert_eq!(control.modes[0].peak, 18);
        let gamma = control.stiffness.expect("γ");
        assert!((gamma - 0.6750).abs() < 5e-3, "γ {gamma}");
        let condition = &results.condition;
        assert_eq!(condition.contacts, 220);
        assert!(condition.rigid);
        let r10 = condition.correlation.expect("r");
        assert!((r10 - 0.8529).abs() < 2e-3, "condition r {r10}");
        assert_eq!(condition.modes.len(), 6);
        assert_eq!(condition.predicted.len(), 36);
        let file_mean = results.experimental().iter().flatten().sum::<f64>() / 36.0;
        let predicted_mean = condition.predicted.iter().sum::<f64>() / 36.0;
        let ratio = predicted_mean / file_mean;
        assert!((0.6..1.0).contains(&ratio), "ratio {ratio}");
        assert_eq!(results.comparison.overlaps.len(), 6);
        assert!(
            results
                .comparison
                .overlaps
                .iter()
                .all(|o| (0.0..=1.0 + 1e-12).contains(o))
        );
        assert!(results.replicas.is_none());
    }

    #[test]
    fn a_short_cutoff_leaves_the_network_floppy_and_says_so() {
        let conditions = Conditions {
            cutoff: 8.0,
            ..Conditions::default()
        };
        let results = fixture(&conditions);
        assert_eq!(results.condition.zero_modes, 8);
        assert!(!results.condition.rigid);
    }

    #[test]
    fn replicas_are_reproducible_and_bounded() {
        let conditions = Conditions {
            replicas: 8,
            ..Conditions::default()
        };
        let a = fixture(&conditions).replicas.expect("replicas");
        let b = fixture(&conditions).replicas.expect("replicas");
        assert_eq!(a, b, "a fixed seed gives the same replicas");
        assert_eq!(a.count, 8);
        assert!(a.low <= a.mean && a.mean <= a.high);
        assert!(a.high <= 1.0 && a.low > 0.0);
        let too_many = Conditions {
            replicas: replica_budget(1_000) + 1,
            ..Conditions::default()
        };
        assert!(too_many.check(1_000).is_err());
        assert!(replica_budget(36) >= REPLICA_COUNTS[2]);
        assert!(
            Conditions {
                cutoff: 2.0,
                ..Conditions::default()
            }
            .check(36)
            .is_err()
        );
    }

    #[test]
    fn the_method_answers_json_that_decodes_to_the_same_results() {
        let parameters = Parameters {
            name: "hairpin.mmcif".into(),
            conditions: Conditions::default(),
        };
        let answer = method(
            FIXTURE.as_bytes(),
            &serde_json::to_vec(&parameters).expect("encoded"),
        )
        .expect("answered");
        let mut decoded = decode(&answer).expect("decoded");
        let mut direct = fixture(&Conditions::default());
        decoded.control.milliseconds = 0.0;
        decoded.condition.milliseconds = 0.0;
        direct.control.milliseconds = 0.0;
        direct.condition.milliseconds = 0.0;
        assert_eq!(decoded, direct);
        assert!(method(b"data_x\n", b"{}").is_err());
        assert!(decode(b"[]").is_err());
    }
}
