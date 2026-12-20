#[path = "../../truck_family.rs"]
mod family;
use family::Cut;
use model::{
    Edge, Point3, Shell, Solid, Vector3,
    builder::{self, extrude},
};

const DIRECT_BORE: bool = false;
const ID: (&str, &str) = ("monstertruck", "modeling, solid and meshing 0.4.3");

fn revolve(line: &Edge) -> Shell {
    builder::revolve(
        line,
        Point3::new(0., 0., 0.),
        Vector3::unit_z(),
        builder::SweepAngle::Closed,
        4,
    )
}

fn subtract(stock: &Solid, tool: Solid, tol: f64) -> Cut {
    ops::difference(stock, &tool, tol)
        .map(|solid| (solid, None))
        .map_err(|e| format!("monstertruck difference failed: {e:?}"))
}

fn main() -> std::process::ExitCode {
    family::run()
}

fn heal(step: &[u8]) -> Result<String, String> {
    use exchange::step::load::Table;
    use healing::SplitClosedEdgesAndFaces;
    use lince_laboratory::bracket::TOL_MM;
    let table = Table::from_step_bytes(step).map_err(|e| e.to_string())?;
    if table.shell.is_empty() {
        return Err("No STEP shells".into());
    }
    let (mut before, mut after) = (0usize, 0usize);
    for (&id, source) in &table.shell {
        let (mut shell, report) = table
            .to_compressed_shell_reported(source)
            .map_err(|e| format!("STEP #{id}: {e}"))?;
        if !report.is_lossless() || shell.faces.is_empty() {
            return Err(format!("Incomplete STEP shell #{id}: {report}"));
        }
        before += shell.faces.len();
        shell.split_closed_edges_and_faces(TOL_MM);
        after += shell.faces.len();
    }
    Ok(format!(
        "Closed-edge and face splitting only, {} shells, {before} → {after} faces. Assumes STEP coordinates in mm.",
        table.shell.len()
    ))
}
