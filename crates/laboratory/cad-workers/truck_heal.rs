//! Closed-edge/face splitting only. A conversion dropping faces is a failure.
use exchange::r#in::Table;
use lince_laboratory::bracket::TOL_MM;
use ops::RobustSplitClosedEdgesAndFaces;

pub(super) fn heal(step: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(step).map_err(|e| e.to_string())?;
    let table = Table::from_step(text).ok_or("STEP parse failed")?;
    if table.shell.is_empty() {
        return Err("No STEP shells".into());
    }
    let (mut before, mut after) = (0usize, 0usize);
    for (&id, source) in &table.shell {
        let mut shell = table
            .to_compressed_shell(source)
            .map_err(|e| format!("STEP #{id}: {e:?}"))?;
        if shell.faces.is_empty() || shell.faces.len() != source.cfs_faces.len() {
            return Err(format!("Missing faces in STEP shell #{id}"));
        }
        before += shell.faces.len();
        shell.robust_split_closed_edges_and_faces(TOL_MM);
        after += shell.faces.len();
    }
    Ok(format!(
        "Closed-edge and face splitting only, {} shells, {before} → {after} faces. Assumes STEP coordinates in mm.",
        table.shell.len()
    ))
}
