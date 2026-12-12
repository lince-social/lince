//! Validated study parameters sent to a confined worker separately from sealed source bytes.
use std::ops::RangeInclusive;
pub type Answer = Result<Vec<u8>, String>;
pub fn fields<const N: usize>(data: &[u8]) -> Result<[String; N], String> {
    if data.len() > 8192 {
        return Err("study parameters exceed 8 KiB".into());
    }
    let fields: Vec<String> = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    fields
        .try_into()
        .map_err(|_| format!("expected {N} study parameters"))
}
pub fn number(s: &str, label: &str, range: RangeInclusive<f64>) -> Result<f64, String> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| range.contains(n))
        .ok_or_else(|| format!("{label} must be within {range:?}"))
}
pub fn integer(s: &str, label: &str, range: RangeInclusive<u32>) -> Result<u32, String> {
    s.trim()
        .parse::<u32>()
        .ok()
        .filter(|n| range.contains(n))
        .ok_or_else(|| format!("{label} must be an integer within {range:?}"))
}
pub fn source(input: &[u8], expected: &[u8]) -> Result<(), String> {
    if input != expected {
        return Err("source revision does not match the selected study".into());
    }
    Ok(())
}

/// A fixed-size RGB section travels with its textual measurement and provenance.
pub fn section_answer(text: String, pixel: impl Fn(f64, f64) -> [u8; 3]) -> Answer {
    const N: usize = 96;
    let mut rgb = Vec::with_capacity(3 * N * N);
    for row in 0..N {
        for col in 0..N {
            let u = |i: usize| (2. * i as f64 + 1.) / (N as f64) - 1.;
            rgb.extend_from_slice(&pixel(u(col), u(row)));
        }
    }
    serde_json::to_vec(&(text, rgb)).map_err(|e| e.to_string())
}

/// Report an absolute discrepancy on the original values, before display rounding.
/// The caller supplies a numerical tolerance in the same units as the error.
/// A result outside tolerance remains inspectable for refinement.
pub(crate) fn comparison(label: &str, error: f64, limit: f64, unit: &str) -> String {
    let status = if !error.is_finite() || !limit.is_finite() || limit < 0. {
        "invalid comparison"
    } else if error.abs() <= limit {
        "within tolerance"
    } else {
        "outside tolerance"
    };
    format!(
        "{label} · error {:.5e} {unit} · tolerance {limit:.5e} {unit} · {status}",
        error.abs()
    )
}
