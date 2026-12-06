//! Fit a treatment-specific growth trajectory to the 1988 Sitka observations.
//! Entire trees are held out. Only the first measurement of a held-out tree
//! is disclosed to the predictor; its later sizes are comparison data.
use serde::Deserialize;
use serde_json::{Value, json};

const DAYS: [u16; 5] = [152, 174, 201, 227, 258];
const DATA: &[u8] = include_bytes!("sitka_1988.json");

#[derive(Deserialize)]
struct Tree {
    id: u8,
    chamber: String,
    log_size: [f64; 5],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Experiment {
    treatment: String,
    held_out_tree: u8,
    day_since_jan1: u16,
}

crate::study_profile!(
    "spruce-growth",
    "Observe spruce growth",
    "1988 Sitka spruce chamber trial. Predict log(height × diameter²) from a measured baseline within days 152–258. Control or ozone only. Authored appearance is independent.",
    r#"{"treatment":"control","held_out_tree":60,"day_since_jan1":227}"#,
    Experiment,
    study
);

/// Interpolate change from the initial size within the observed time interval.
fn growth(tree: &Tree, day: u16) -> f64 {
    let j = DAYS.windows(2).position(|v| day <= v[1]).unwrap_or(3);
    let f = f64::from(day - DAYS[j]) / f64::from(DAYS[j + 1] - DAYS[j]);
    tree.log_size[j] - tree.log_size[0] + f * (tree.log_size[j + 1] - tree.log_size[j])
}
fn quantile(sorted: &[f64], q: f64) -> f64 {
    let rank = q * (sorted.len() - 1) as f64;
    let lo = rank.floor() as usize;
    sorted[lo] + rank.fract() * (sorted[(lo + 1).min(sorted.len() - 1)] - sorted[lo])
}
fn prediction(training: &[&Tree], baseline: f64, day: u16) -> [f64; 3] {
    let mut changes: Vec<_> = training.iter().map(|tree| growth(tree, day)).collect();
    changes.sort_by(f64::total_cmp);
    [
        baseline + quantile(&changes, 0.10),
        baseline + changes.iter().sum::<f64>() / changes.len() as f64,
        baseline + quantile(&changes, 0.90),
    ]
}
fn study(e: Experiment) -> Result<Value, String> {
    if !matches!(e.treatment.as_str(), "ozone" | "control") {
        return Err("Available chamber treatments: ozone and control".into());
    }
    if !(152..=258).contains(&e.day_since_jan1) {
        return Err("Query is outside the measured 1988 interval, days 152–258".into());
    }
    let trees: Vec<Tree> = serde_json::from_slice(DATA).map_err(|e| e.to_string())?;
    let trial = trees
        .iter()
        .find(|x| x.id == e.held_out_tree && x.id % 5 == 0 && x.chamber == e.treatment)
        .ok_or("Choose a held-out tree (ID divisible by five) from the selected treatment")?;
    let training: Vec<_> = trees
        .iter()
        .filter(|x| x.id % 5 != 0 && x.chamber == e.treatment)
        .collect();
    if training.len() < 2 {
        return Err("Calibration sample unavailable".into());
    }
    let forecast = prediction(&training, trial.log_size[0], e.day_since_jan1);
    let mut timeline = Vec::new();
    let mut squared = 0.;
    let mut covered = 0;
    for (i, &day) in DAYS.iter().enumerate() {
        let [low, mean, high] = prediction(&training, trial.log_size[0], day);
        let observed = trial.log_size[i];
        timeline.push(
            json!({"day":day,"prediction":mean,"empirical_10_90":[low,high],"observed":observed}),
        );
        if i > 0 {
            squared += (mean - observed).powi(2);
            covered += u8::from((low..=high).contains(&observed));
        }
    }
    Ok(
        json!({"summary":format!("Tree {}, day {}: predicted log size {:.3}, empirical interval {:.3}–{:.3}",trial.id,e.day_since_jan1,forecast[1],forecast[0],forecast[2]),
        "comparison":{"rmse_of_four_heldout_observations":(squared/4.).sqrt(),"inside_empirical_band":covered,"count":4,"timeline":timeline},
        "at_query":{"day":e.day_since_jan1,"mean_log_size":forecast[1],"empirical_10_90":[forecast[0],forecast[2]],"observed_at_query":DAYS.iter().position(|d|*d==e.day_since_jan1).map(|i|trial.log_size[i])},
        "calibration":{"dataset":"MASS Sitka 1988","digest":blake3::hash(DATA).to_hex().to_string(),"training_trees":training.len(),"treatment":e.treatment,"held_out_tree":trial.id,"baseline_log_size":trial.log_size[0],"method":"Piecewise-linear treatment mean of paired within-tree changes, measured baseline. Empirical individual quantiles, without a coverage guarantee."},
        "appearance":"The report records time-linked growth. It makes no authored visual edits."}),
    )
}
