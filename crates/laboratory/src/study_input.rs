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
