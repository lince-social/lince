//! Sealed, bounded B12 fixture calculation. Neither meshing nor solving opens a user file.
use lince_world::elasticity::{PINNED, Setup, solve};
pub const METHOD: &str = "continuum.elastic-hex8/1";
pub fn run(input: &[u8], params: &[u8]) -> Result<Vec<u8>, String> {
    if input != PINNED || params.len() > 4096 {
        return Err("Pinned mesh or parameter revision mismatch".into());
    }
    let setup: Setup = serde_json::from_slice(params).map_err(|e| e.to_string())?;
    let result = solve(setup)?;
    serde_json::to_vec(&result).map_err(|e| e.to_string())
}
