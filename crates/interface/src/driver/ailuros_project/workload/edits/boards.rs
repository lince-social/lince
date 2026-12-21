//! A local J1 edit in a populated assembly. Each slot has an independent
//! board and cutout. Equal inputs share the same envelope mesh. Re-request
//! every slot after repair so an unrelated cache miss cannot go unnoticed.
use super::{BOARD, Clock, Measured, OWNER, divider, populated, slot};
use crate::driver::ailuros_project::{
    assembly::clearance::{self, Wall, correction},
    board, delivery,
};
use crate::heap_audit;
use lince_ailuros_package::{Limits, PackagePath, read::Archive, write::write_snapshot};
use lince_ailuros_project::{
    opening,
    session::{Edit, Expectation, Session},
};
use lince_ecad::kicad::board::BoardFile;
use lince_incremental::{
    mesh::Mesh,
    products::{Grant, Operator, Product, Products, Source},
};
use lince_world::interference::Placed;
use serde_json::{Value, json};
use std::{collections::BTreeMap, io};

const BINDINGS: &str = "assembly/bindings.json";
const PCB: &str = "divider.kicad_pcb";
const INPUTS: [&str; 3] = [BOARD, opening::PATH, BINDINGS];

fn path(i: usize, name: &str) -> String {
    if i == 0 || name == BINDINGS {
        name.into()
    } else {
        format!("assembly/{}/{name}", slot(i))
    }
}

fn timed<T>(f: impl FnOnce() -> Measured<T>) -> Measured<(T, Value)> {
    let _ = heap_audit::scope_interval(OWNER);
    let start = Clock::start();
    let result = heap_audit::scope(OWNER, f)?;
    Ok((result, start.end()))
}

struct Connector;

impl Operator for Connector {
    const NAME: &'static str = "ailuros.connector-envelope";
    const VERSION: u32 = 1;
    type Params = u32;

    fn run(&self, inputs: &[&[u8]], segments: &u32) -> io::Result<Vec<u8>> {
        let [pcb, cutout, bindings] = inputs else {
            return Err(io::Error::other("Expected a board, cutout and bindings"));
        };
        let binding: Value = serde_json::from_slice(bindings)?;
        let uuid = binding["footprint_uuid"]
            .as_str()
            .ok_or_else(|| io::Error::other("Unbound plug"))?;
        let board = BoardFile::parse(PCB, pcb).map_err(io::Error::other)?;
        let plug = board
            .placement(uuid)
            .ok_or_else(|| io::Error::other("Missing plug"))?;
        let opening = lince_world::opening::Opening::from_json(cutout).map_err(io::Error::other)?;
        let mut vertices = Vec::new();
        let mut faces = Vec::new();
        for body in opening.envelopes(plug.at[0] as f64 / 1e6) {
            let envelope = Placed::tessellated(&body, *segments as usize);
            let base = vertices.len() as u32;
            let n = envelope.section_mm.len() as u32;
            for z in envelope.z_mm {
                vertices.extend(envelope.section_mm.iter().map(|&[x, y]| [x, y, z]));
            }
            for i in 0..n {
                let a = base + i;
                let b = base + (i + 1) % n;
                faces.extend([[a, b, a + n], [a + n, b, b + n]]);
                if i > 0 && i + 1 < n {
                    faces.extend([[base, b, a], [base + n, a + n, b + n]]);
                }
            }
        }
        Ok(Mesh::new(vertices, faces).encode())
    }
}

fn mesh(session: &Session, cache: &Products, i: usize) -> Measured<Product> {
    let sources = INPUTS.map(|p| path(i, p));
    let inputs = sources
        .iter()
        .map(|p| session.bytes_of(p))
        .collect::<Option<Vec<_>>>()
        .ok_or("Missing geometry input")?;
    Ok(cache.produce(&Connector, &inputs, &32, Grant(1))?)
}

fn check_mesh(product: &Product, x: f64) -> Measured<()> {
    // The plug and both walls are rectangular solids. Read the refreshed
    // triangles independently of the exact distance computation.
    let geometry = Mesh::decode(&product.bytes).ok_or("Unreadable mesh")?;
    let mut xs = geometry.positions.iter().map(|v| v[0]).collect::<Vec<_>>();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    if geometry.positions.len() != 24
        || geometry.triangles.len() != 36
        || xs != [x - 7., x - 3., x - 2.5, x + 2.5, x + 3., x + 7.]
    {
        return Err(format!("Incorrect envelope at {x} mm: {xs:?}").into());
    }
    Ok(())
}

fn fit(session: &Session, expected: [f64; 2]) -> Measured<[f64; 2]> {
    let cutout = clearance::opening_of(session)?;
    let plug = clearance::plug_of(session, &cutout)?;
    let gaps = [Wall::Left, Wall::Right].map(|side| clearance::gap(&cutout, plug.x_mm, side));
    for (gap, target) in gaps.iter().zip(expected) {
        if gap.bound_mm != 0. || (gap.gap_mm - target).abs() > 0.001 {
            return Err(format!("J1 expected {target} mm, got {gap:?}").into());
        }
    }
    Ok(gaps.map(|g| g.gap_mm))
}

fn sample(copies: usize, root: &std::path::Path, warm: bool) -> Measured<Value> {
    let scratch = tempfile::tempdir()?;
    let from = scratch.path().join("card-2.ailuros");
    let mut snapshot = populated(&divider(true)?, copies)?;
    for i in 1..copies {
        for name in [BOARD, opening::PATH] {
            let source = snapshot.members[&PackagePath::new(name)?].clone();
            snapshot
                .members
                .insert(PackagePath::new(&path(i, name))?, source);
        }
    }
    write_snapshot(&snapshot, &from, &Expectation::absent(), Limits::DEFAULT)?;
    let input_sha = super::file_sha256(&from)?;
    let (mut session, _) = Session::open(&mut Archive::open_path(&from)?, Limits::DEFAULT)?;
    // Keep the two sizes independent. Warm profiles must hit the products
    // written by the same exercise in the priming process, for both the
    // original mesh and the repaired one. A cold profile must build each.
    let cache = Products::open(root.join(copies.to_string()))?;
    let expected_builds = u64::from(!warm);
    let mut targets = Vec::new();
    let mut original = Vec::new();
    for i in 0..copies {
        if !session.scene().placements.contains_key(&slot(i)) {
            return Err("Missing assembly placement".into());
        }
        let mut read = BTreeMap::new();
        for name in INPUTS {
            let key = path(i, name);
            read.insert(key.clone(), session.sources()[&key].digest.clone());
        }
        targets.push(session.track_result(&format!("fit-{i}"), read)?);
        let product = mesh(&session, &cache, i)?;
        check_mesh(&product, 10.)?;
        let cached = warm || i != 0;
        if product.source != if cached { Source::Cache } else { Source::Computed } {
            return Err(format!("Unexpected initial mesh source at {}: {product:?}", slot(i)).into());
        }
        original.push(product.key);
    }
    if cache.computed() != expected_builds || !session.refresh().is_empty() {
        return Err("Equal placements did not share a current product".into());
    }
    fit(&session, [0.5, 0.5])?;
    let initial = delivery::prepare(&session, "board", None, "m")?;
    let board = BoardFile::parse(PCB, session.bytes_of(BOARD).ok_or("Missing PCB")?)?;
    let before = clearance::terminals_of(&board)?;
    let _ = session.take_stats();
    let counters = super::super::counts();
    let (preview, time_to_preview) = timed(|| {
        let changes = board::move_part(&board, PCB, "J1", [11_000_000, 5_000_000])?;
        let edit = Edit::Batch(changes.into_iter().map(Edit::Sheet).collect());
        Ok(session.preview(&edit)?)
    })?;
    let (change, move_time) = timed(|| super::publish(&mut session, |s| s.apply(preview)))?;
    let (obstruction, exact_fit) = timed(|| fit(&session, [1.5, -0.5]))?;
    let (after, copper) = timed(|| {
        let board = BoardFile::parse(PCB, session.bytes_of(BOARD).ok_or("Missing PCB")?)?;
        Ok(clearance::terminals_of(&board)?)
    })?;
    if before != after || !after.contains("7 pads · 3 connected group(s)") {
        return Err(format!("J1 broke the accepted copper: {after}").into());
    }
    let stale = delivery::current(&session, &initial);
    if !stale
        .changed_sources()
        .iter()
        .any(|s| s.path.as_str() == BOARD)
        || stale.publishable(&delivery::revision(&session), &session.verified_review())
    {
        return Err("The older delivery cleared the board change".into());
    }
    let fields = ["11", "0.1", "-0.2"];
    let (proposal, repair_preview) = timed(|| {
        Ok(correction::preview(
            &session,
            correction::Owner::Housing,
            fields,
        )?)
    })?;
    let (repair, publish_repair) = timed(|| {
        let edit = proposal.publish(&session, fields)?;
        let preview = session.preview(&edit)?;
        super::publish(&mut session, |s| s.apply(preview))
    })?;
    let events = super::publications(counters, super::super::counts())?;
    let (repaired, repaired_fit) = timed(|| fit(&session, [0.5, 0.5]))?;
    let affected = session.refresh();
    let stats = session.take_stats();
    if affected != targets[..1]
        || change.stale != affected
        || repair.stale != affected
        || stats.ran != 1
    {
        return Err(format!(
            "Expected one invalidated placement, saw {} and {} evaluations",
            affected.len(),
            stats.ran
        )
        .into());
    }
    let before_mesh = cache.computed();
    let (product, refresh_mesh) = timed(|| mesh(&session, &cache, 0))?;
    check_mesh(&product, 11.)?;
    let expected = if warm { Source::Cache } else { Source::Computed };
    if product.key == original[0] || product.source != expected {
        return Err("Stale mesh after repair".into());
    }
    for (i, key) in original.iter().enumerate().skip(1) {
        let product = mesh(&session, &cache, i)?;
        if product.source != Source::Cache || product.key != *key {
            return Err(format!("Rebuilt unrelated slot {}", slot(i)).into());
        }
    }
    let rebuilt = cache.computed() - before_mesh;
    let (prepared, verify_delivery) =
        timed(|| Ok(delivery::prepare(&session, "board", None, "m")?))?;
    let observed = prepared
        .delivery
        .readback
        .as_ref()
        .ok_or("No IPC-2581 readback")?;
    let jobs = super::super::counts()
        .zip(counters)
        .map(|(end, start)| end.1.wrapping_sub(start.1));
    if rebuilt != expected_builds
        || jobs.is_some_and(|n| n != 0)
        || !prepared.unread.is_empty()
        || !prepared.findings.is_empty()
        || !delivery::current(&session, &prepared)
            .changed_sources()
            .is_empty()
        || (
            observed.placements,
            observed.component_holes,
            observed.vias,
            observed.groups,
        ) != (3, 3, 1, 3)
    {
        return Err(format!("Unexpected work or incorrect delivery: {rebuilt} meshes, {jobs:?} jobs, {observed:?}, {:?}", prepared.findings).into());
    }
    Ok(
        json!({"input_sha256":input_sha,"occurrences":copies,"affected":affected.len(),"rebuilt":rebuilt,
        "primed":warm,"initial_mesh_builds":before_mesh,"refreshed_from_cache":warm,
        "query_evaluations":stats.ran,"query_hits":stats.hits,"jobs":jobs,"events":events,
        "obstruction_mm":obstruction,"repaired_mm":repaired,"time_to_preview":time_to_preview,
        "move":move_time,"exact_fit":exact_fit,"copper":copper,"repair_preview":repair_preview,
        "publish_repair":publish_repair,"repaired_fit":repaired_fit,"refresh_mesh":refresh_mesh,
        "verify_delivery":verify_delivery}),
    )
}

pub(crate) fn compare(root: &std::path::Path, warm: bool) -> Result<Value, String> {
    let mut samples = Vec::new();
    for n in [1, 100] {
        samples.push(sample(n, root, warm).map_err(|e| format!("{n} assembly placements: {e}"))?);
    }
    Ok(json!({"samples": samples}))
}
