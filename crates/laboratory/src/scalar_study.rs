//! Shared, revisioned envelope for bounded scalar study specimens.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Specimen {
    pub source: String,
    pub parameters: String,
    pub resolution: usize,
}
impl Specimen {
    pub fn parse<const N: usize>(&self) -> Result<[f64; N], String> {
        let v = self
            .parameters
            .split_whitespace()
            .map(|s| {
                s.parse::<f64>()
                    .map_err(|_| format!("invalid numeric input {s}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if v.iter().any(|n| !n.is_finite()) {
            return Err("all inputs must be finite".into());
        }
        v.try_into()
            .map_err(|_| format!("expected {N} numeric inputs"))
    }
}
pub trait Study {
    const METHOD: &'static str;
    const TITLE: &'static str;
    const LABELS: &'static str;
    const DEFAULT: &'static str;
    const SOURCE: &'static str;
    /// Applies only to the revision that computed this result.
    const DOMAIN: &'static str = "";
    fn admits_source(source: &str) -> bool {
        source == Self::SOURCE
    }
    fn solve(s: &Specimen) -> Result<String, String>;
}
pub fn evaluate<S: Study>(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() > 2048 || parameters != S::METHOD.as_bytes() {
        return Err("method revision or specimen size refused".into());
    }
    let s: Specimen = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    if !(4..=128).contains(&s.resolution)
        || s.source.len() > 96
        || !S::admits_source(&s.source)
        || s.parameters.len() > 800
    {
        return Err("unsupported source revision, parameters longer than 800 bytes, or subdivisions outside 4–128".into());
    }
    let mut output = S::solve(&s)?;
    if !S::DOMAIN.is_empty() {
        output.push('\n');
        output.push_str(S::DOMAIN);
        output.push_str(" · 4–128 subdivisions");
    }
    Ok(format!(
        "{} · {} · {} subdivisions\n{}",
        S::METHOD,
        s.source,
        s.resolution,
        output
    )
    .into_bytes())
}
pub fn range(x: f64, lo: f64, hi: f64) -> Result<f64, String> {
    if !(lo..=hi).contains(&x) {
        return Err(format!("{x} outside {lo}..{hi}"));
    }
    Ok(x)
}
