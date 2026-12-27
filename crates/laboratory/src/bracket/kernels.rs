use super::{
    Sketch, TOL_MM,
    history::{BRACKET, History},
};
use lince_worker::{
    Budget, Cancel, Discard, Input, Job, JobResult, Launcher, Limits, Outcome, Request,
    Requirement, SealedBlob,
};
use lince_world::cad_history::{Face, Match, trace};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path, time::Instant};

pub const METHOD: &str = "cad.kernel-comparison/1";
pub const BRACKET_SHAPE: &str = "bracket";
pub const REFERENCE_DRIVER: &str = "occt";
pub const ANALYTIC_VOLUME_MM3: f64 = 0.01;
pub const ANALYTIC_LENGTH_MM: f64 = 0.001;
pub const DRIVERS: [(&str, &str); 6] = [
    ("OCCT", "occt"),
    ("truck", "truck"),
    ("monstertruck", "monstertruck"),
    ("SolidCraft + truck patches", "solidcraft"),
    ("arris", "arris"),
    ("brepkit", "brepkit"),
];

pub(super) fn dispatch(
    launcher: &Launcher,
    method: &str,
    input: &[u8],
    parameters: &[u8],
    cancel: &Cancel,
) -> Result<Vec<u8>, String> {
    if cancel.is_cancelled() {
        return Err("CAD run cancelled".into());
    }
    let limits = Limits::CAD_KERNEL;
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).map_err(|e| e.to_string())?;
    let blob = SealedBlob::from_bytes("cad-source", input).map_err(|e| e.to_string())?;
    let report = launcher.run(
        Request {
            name: "cad-kernel".into(),
            job: Job::Method {
                name: method.into(),
                input: 0,
                parameters: parameters.to_vec(),
            },
            inputs: vec![Input::Sealed(blob)],
            limits,
            readable: Vec::new(),
            requirement: Requirement::Confined,
        },
        lease,
        cancel,
        &mut Discard,
    );
    match report.outcome {
        Outcome::Completed(JobResult::Method { name, answer, .. })
            if name == method && !cancel.is_cancelled() =>
        {
            Ok(answer)
        }
        other => Err(other.words()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Operation {
    Sketch,
    Overconstraint,
    Extrusion,
    BoreBoolean,
    Fillet,
    Shell,
    Loft,
    HealStep,
    Section,
    HiddenLines,
    NearTolerance,
    Resize,
    SplitTop,
    Cancellation,
    CrashRecovery,
}
const OPERATIONS: [Operation; 15] = {
    use Operation::*;
    [
        Sketch,
        Overconstraint,
        Extrusion,
        BoreBoolean,
        Fillet,
        Shell,
        Loft,
        HealStep,
        Section,
        HiddenLines,
        NearTolerance,
        Resize,
        SplitTop,
        Cancellation,
        CrashRecovery,
    ]
};

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trial {
    pub driver: String,
    pub source: [u8; 32],
    pub operations: Vec<Operation>,
    pub bracket: Sketch,
    pub conflict_width: f64,
    pub tolerance_mm: f64,
    pub near_bore_mm: f64,
    pub fillet_mm: f64,
    pub shell_mm: f64,
    pub loft_scale: f64,
    pub resize_mm: f64,
    pub section_z_mm: f64,
}
#[derive(Serialize, Deserialize)]
pub enum ResultKind {
    Supported,
    Refused(String),
    Unavailable(String),
    Failed(String),
}
#[derive(Serialize, Deserialize)]
pub struct Measurement {
    pub outcome: ResultKind,
    pub elapsed_ns: u64,
    pub detail: String,
    pub history: Option<History>,
}
#[derive(Serialize, Deserialize)]
pub struct Evidence {
    pub driver: String,
    pub version: String,
    pub source: [u8; 32],
    pub tolerance_mm: f64,
    pub results: BTreeMap<Operation, Measurement>,
    pub volume_mm3: Option<f64>,
    pub volume_error_mm3: Option<f64>,
    #[serde(default)]
    pub readback_mm3: Option<f64>,
    #[serde(default)]
    pub readback_error_mm3: Option<f64>,
    pub bore: Option<Face>,
    pub top: Option<Face>,
    pub rim: Option<Face>,
    pub ifc_limits: String,
}

impl Evidence {
    fn lines(&self, analytic: Option<&Analytic>, reference: Option<f64>) -> Vec<String> {
        let mut lines = vec![format!(
            "{} {} · absolute tolerance {} mm · IFC {}",
            self.driver, self.version, self.tolerance_mm, self.ifc_limits
        )];
        for op in OPERATIONS {
            let Some(result) = self.results.get(&op) else {
                lines.push(format!("{op:?} · unavailable, no result"));
                continue;
            };
            let state = match &result.outcome {
                ResultKind::Supported => "supported".into(),
                ResultKind::Refused(e) => format!("refused · {e}"),
                ResultKind::Failed(e) => format!("failed · {e}"),
                ResultKind::Unavailable(e) => format!("unavailable · {e}"),
            };
            let history = result
                .history
                .as_ref()
                .map(|h| {
                    format!(
                        " · generated {:?}, modified {:?}, deleted {:?}",
                        h.generated, h.modified, h.deleted
                    )
                })
                .unwrap_or_default();
            lines.push(format!(
                "{op:?} · {state} · {} ns · {}{history}",
                result.elapsed_ns, result.detail
            ));
        }
        match (self.volume_mm3, self.volume_error_mm3) {
            (Some(v), Some(e)) if v.is_finite() && v > 0. && e.is_finite() && e >= 0. => {
                let occt = reference.map_or_else(
                    || "OCCT reference unavailable".into(),
                    |r| format!("OCCT Δ {:.6e} mm³", (v - r).abs()),
                );
                let analytic = analytic.map_or_else(
                    || "no closed form".to_owned(),
                    |a| {
                        let deviation = (v - a.volume_mm3).abs();
                        let within = if deviation <= e {
                            "within estimate"
                        } else {
                            "outside estimate"
                        };
                        format!("analytic Δ {deviation:.6e} mm³ · {within}")
                    },
                );
                lines.push(format!(
                    "Volume {v} mm³ · estimate {e:.6e} mm³ · {analytic} · {occt}"
                ));
            }
            _ => lines.push("Mass properties or error estimate unavailable".into()),
        }
        match (self.readback_mm3, analytic) {
            (Some(v), Some(a)) => lines.push(format!(
                "STEP read back {v} mm³ · analytic Δ {:.6e} mm³",
                (v - a.volume_mm3).abs()
            )),
            (Some(v), None) => lines.push(format!("STEP read back {v} mm³")),
            (None, _) => lines.push("STEP read back without a measured volume".into()),
        }
        lines.push(self.history_description());
        lines
    }

    fn references(&self) -> Option<(Match, Match, Face)> {
        let map = |op| {
            self.results
                .get(&op)
                .filter(|m| matches!(m.outcome, ResultKind::Supported))
                .and_then(|m| m.history.as_ref())
                .map(|h| &h.map)
        };
        let resize = map(Operation::Resize)?;
        let split = map(Operation::SplitTop)?;
        Some((
            trace(self.bore?, std::slice::from_ref(resize)),
            trace(self.top?, &[resize.clone(), split.clone()]),
            self.rim?,
        ))
    }

    pub fn history_description(&self) -> String {
        match self.references() {
            Some((bore, top, rim)) => format!(
                "{} {} · resized bore {bore:?} · split top {top:?} · proposed rim {rim}",
                self.driver, self.version
            ),
            None => format!(
                "{} · complete resize and split history unavailable",
                self.driver
            ),
        }
    }

    pub fn qualify(
        &self,
        reference: Option<&Analytic>,
        occt: Option<f64>,
        axis: Option<[f64; 3]>,
    ) -> Qualification {
        Qualification {
            topology: self.topology_verdict(),
            precision: self.precision_verdict(reference, occt),
            step_readback: self.readback_verdict(reference, axis),
            redistribution: self.redistribution_verdict(),
        }
    }

    fn outcome(&self, op: Operation) -> Option<&ResultKind> {
        self.results.get(&op).map(|m| &m.outcome)
    }

    fn supported(&self, ops: &[Operation]) -> Verdict {
        for op in ops {
            match self.outcome(*op) {
                None => return Verdict::Untested,
                Some(ResultKind::Supported) => (),
                Some(ResultKind::Refused(e)) => return Verdict::Failed(format!("{op:?} refused · {e}")),
                Some(ResultKind::Failed(e)) => return Verdict::Failed(format!("{op:?} failed · {e}")),
                Some(ResultKind::Unavailable(e)) => {
                    return Verdict::Failed(format!("{op:?} unavailable · {e}"));
                }
            }
        }
        Verdict::Passed
    }

    fn topology_verdict(&self) -> Verdict {
        match self.references() {
            None => Verdict::Untested,
            Some((Match::Exact(_), top @ Match::Split(_), rim)) => match top.repair(rim) {
                Some(_) => Verdict::Passed,
                None => Verdict::Failed(format!(
                    "the proposed rim {rim} is outside the recorded split candidates"
                )),
            },
            Some((bore, top, _)) => Verdict::Failed(format!(
                "resized bore {bore:?} and split top {top:?} are not a unique face and a split"
            )),
        }
    }

    fn precision_verdict(&self, reference: Option<&Analytic>, occt: Option<f64>) -> Verdict {
        let Some(analytic) = reference else {
            return Verdict::Untested;
        };
        let (Some(volume), Some(estimate)) = (self.volume_mm3, self.volume_error_mm3) else {
            return Verdict::Untested;
        };
        if !volume.is_finite() || volume <= 0. || !estimate.is_finite() || estimate < 0. {
            return Verdict::Failed(format!("volume {volume} mm³ with estimate {estimate} mm³"));
        }
        let deviation = (volume - analytic.volume_mm3).abs();
        if deviation > ANALYTIC_VOLUME_MM3 {
            return Verdict::Failed(format!(
                "volume is {deviation:.6e} mm³ from the analytic {} mm³, over the {ANALYTIC_VOLUME_MM3} mm³ limit",
                analytic.volume_mm3
            ));
        }
        if deviation > estimate {
            return Verdict::Failed(format!(
                "volume is {deviation:.6e} mm³ from the analytic value, outside the adapter's own {estimate:.6e} mm³ estimate"
            ));
        }
        if let Some(r) = occt
            && (volume - r).abs() > ANALYTIC_VOLUME_MM3
        {
            return Verdict::Failed(format!(
                "volume is {:.6e} mm³ from the OCCT reference, over the {ANALYTIC_VOLUME_MM3} mm³ limit",
                (volume - r).abs()
            ));
        }
        Verdict::Passed
    }

    fn readback_verdict(&self, reference: Option<&Analytic>, axis: Option<[f64; 3]>) -> Verdict {
        let supported = self.supported(&[
            Operation::HealStep,
            Operation::Section,
            Operation::HiddenLines,
        ]);
        if !supported.passed() {
            return supported;
        }
        let Some(analytic) = reference else {
            return Verdict::Untested;
        };
        let Some(volume) = self.readback_mm3 else {
            return Verdict::Failed("the STEP solid was read back without a measured volume".into());
        };
        if !volume.is_finite() || volume <= 0. {
            return Verdict::Failed(format!("the STEP solid read back as {volume} mm³"));
        }
        let deviation = (volume - analytic.volume_mm3).abs();
        if deviation > ANALYTIC_VOLUME_MM3 {
            return Verdict::Failed(format!(
                "the STEP solid read back {deviation:.6e} mm³ from the analytic {} mm³, over the {ANALYTIC_VOLUME_MM3} mm³ limit",
                analytic.volume_mm3
            ));
        }
        match axis {
            Some(measured) if !analytic.axis_matches(measured) => Verdict::Failed(format!(
                "the bore axis read back as {measured:?}, not {:?}",
                analytic.bore_axis
            )),
            _ => Verdict::Passed,
        }
    }

    fn redistribution_verdict(&self) -> Verdict {
        let mut seen = false;
        for op in [Operation::Resize, Operation::SplitTop] {
            let Some(measurement) = self.results.get(&op) else {
                continue;
            };
            if !matches!(measurement.outcome, ResultKind::Supported) {
                continue;
            }
            let Some(history) = measurement.history.as_ref() else {
                return Verdict::Failed(format!("{op:?} reported no face history"));
            };
            seen = true;
            if let Err(why) = history.redistributed() {
                return Verdict::Failed(format!("{op:?}: {why}"));
            }
        }
        if seen { Verdict::Passed } else { Verdict::Untested }
    }

    pub fn choose_rim(&self) -> Result<Repair, String> {
        let Some((Match::Exact(bore), top @ Match::Split(_), rim)) = self.references() else {
            return Err("Repair needs a unique resized bore and an ambiguous top.".into());
        };
        let rim = top
            .repair(rim)
            .ok_or("Rim outside the recorded split candidates.")?;
        Ok(Repair { bore, rim })
    }
}

#[derive(Clone, Copy, Serialize)]
pub struct Repair {
    pub bore: Face,
    pub rim: Face,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Analytic {
    pub name: &'static str,
    pub volume_mm3: f64,
    pub area_mm2: f64,
    pub bore_axis: Option<[f64; 3]>,
}

impl Analytic {
    pub fn axis_matches(&self, axis: [f64; 3]) -> bool {
        self.bore_axis.is_some_and(|want| {
            axis.iter()
                .zip(want.iter())
                .all(|(a, b)| (a - b).abs() <= ANALYTIC_LENGTH_MM)
        })
    }
}

pub fn analytic_of(plate: Sketch) -> Result<Analytic, String> {
    plate.validate()?;
    if plate.fillet != 0. || plate.shell != 0. || plate.top_scale != 1. {
        return Err("Only a plain plate with one through bore has a closed form here".into());
    }
    Ok(analytic_plate(plate.width, plate.depth, plate.height, plate.bore))
}

pub fn analytic_plate(width: f64, depth: f64, height: f64, bore: f64) -> Analytic {
    let radius = bore / 2.;
    let section = width * depth - std::f64::consts::PI * radius * radius;
    Analytic {
        name: "plate with one through bore",
        volume_mm3: section * height,
        area_mm2: 2. * section
            + 2. * (width + depth) * height
            + std::f64::consts::PI * bore * height,
        bore_axis: Some([0., 0., 1.]),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Verdict {
    Passed,
    Failed(String),
    Untested,
}

impl Verdict {
    pub fn passed(&self) -> bool {
        matches!(self, Verdict::Passed)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Qualification {
    pub topology: Verdict,
    pub precision: Verdict,
    pub step_readback: Verdict,
    pub redistribution: Verdict,
}

impl Qualification {
    pub fn release_ready(&self) -> bool {
        [
            &self.topology,
            &self.precision,
            &self.step_readback,
            &self.redistribution,
        ]
        .iter()
        .all(|v| v.passed())
    }
}

#[derive(Serialize)]
pub struct Comparison {
    pub shapes: Vec<String>,
    pub lines: Vec<String>,
    pub records: BTreeMap<String, Evidence>,
    pub qualifications: BTreeMap<String, Qualification>,
}

impl Comparison {
    pub fn candidates(&self) -> BTreeMap<&str, &Evidence> {
        self.records
            .iter()
            .filter(|(key, _)| !key.ends_with(REFERENCE_DRIVER))
            .map(|(key, record)| (key.as_str(), record))
            .collect()
    }
}

pub const RELEASED_DRIVER: &str = "brepkit";

pub const DEPENDENCIES: [(&str, &str); 6] = [
    (
        "occt",
        "the system's Open CASCADE data-exchange and modelling libraries (C++), linked by its \
         build script",
    ),
    (
        "truck",
        "crates.io truck-modeling 0.6.0, truck-meshalgo 0.4.0, truck-shapeops 0.4.0, \
         truck-stepio 0.3.0, rayon",
    ),
    (
        "monstertruck",
        "crates.io monstertruck-modeling, -meshing, -solid, -io and -healing 0.4.3, rayon",
    ),
    (
        "solidcraft",
        "the truck crates patched from SolidCraft v0.18.2 at a pinned git revision, rayon",
    ),
    ("arris", "crates.io arris 0.14.0 with its paranoid checks"),
    (
        "brepkit",
        "crates.io brepkit-math, -topology, -operations, -io and -algo 4.12.9, rayon",
    ),
];

pub fn worker_path(root: &Path, driver: &str) -> std::path::PathBuf {
    root.join(format!("lince-cad-{driver}"))
}

impl Evidence {
    pub fn losses(&self) -> Vec<String> {
        let mut out = Vec::new();
        for op in OPERATIONS {
            match self.outcome(op) {
                None => out.push(format!("{op:?} never ran")),
                Some(ResultKind::Supported) => {}
                Some(ResultKind::Refused(e)) => out.push(format!("{op:?} refused · {e}")),
                Some(ResultKind::Failed(e)) => out.push(format!("{op:?} failed · {e}")),
                Some(ResultKind::Unavailable(e)) => out.push(format!("{op:?} unavailable · {e}")),
            }
        }
        for op in [Operation::BoreBoolean, Operation::Resize, Operation::SplitTop] {
            if let Some(m) = self.results.get(&op)
                && matches!(m.outcome, ResultKind::Supported)
                && m.history.is_none()
            {
                out.push(format!("{op:?} kept no face history"));
            }
        }
        if self.volume_error_mm3.is_none() {
            out.push("no volume with an error estimate".into());
        }
        if self.readback_mm3.is_none() {
            out.push("no volume for the STEP solid read back".into());
        }
        out
    }

    pub fn supported_count(&self) -> usize {
        OPERATIONS
            .iter()
            .filter(|op| matches!(self.outcome(**op), Some(ResultKind::Supported)))
            .count()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub selected: Option<String>,
    pub reasons: Vec<String>,
    pub rejected: BTreeMap<String, String>,
}

impl std::fmt::Display for Selection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.selected {
            Some(driver) => write!(f, "selected {driver}: {}", self.reasons.join("; "))?,
            None => f.write_str("no kernel selected")?,
        }
        for (driver, why) in &self.rejected {
            write!(f, " · {driver} not selected: {why}")?;
        }
        Ok(())
    }
}

pub fn select(comparison: &Comparison) -> Selection {
    let mut by_driver: BTreeMap<String, Vec<(&String, &Evidence)>> = BTreeMap::new();
    for (key, record) in &comparison.records {
        if key.ends_with(REFERENCE_DRIVER) {
            continue;
        }
        let slug = key.rsplit('/').next().unwrap_or(key);
        by_driver
            .entry(slug.to_owned())
            .or_default()
            .push((key, record));
    }
    let mut rejected = BTreeMap::new();
    let mut eligible: Vec<(usize, usize, String)> = Vec::new();
    'drivers: for (driver, records) in &by_driver {
        if comparison.shapes.len() > 1 {
            for shape in &comparison.shapes {
                let key = format!("{shape}/{driver}");
                if !comparison.records.contains_key(&key) {
                    rejected.insert(driver.clone(), format!("{key} returned no usable result"));
                    continue 'drivers;
                }
            }
        }
        for (key, record) in records {
            let Some(q) = comparison.qualifications.get(*key) else {
                rejected.insert(driver.clone(), format!("{key} was not qualified"));
                continue 'drivers;
            };
            if !q.release_ready() {
                let why = [
                    ("topology", &q.topology),
                    ("precision", &q.precision),
                    ("STEP readback", &q.step_readback),
                    ("redistribution", &q.redistribution),
                ]
                .into_iter()
                .find(|(_, v)| !v.passed())
                .map_or(String::new(), |(name, v)| format!("{name} {v:?}"));
                rejected.insert(driver.clone(), format!("{key} is not release-ready: {why}"));
                continue 'drivers;
            }
            let why = match record.supported(&[Operation::Fillet, Operation::Shell]) {
                Verdict::Passed => continue,
                Verdict::Failed(why) => why,
                Verdict::Untested => "rounding or shelling never ran".to_owned(),
            };
            rejected.insert(driver.clone(), format!("{key} cannot round and shell: {why}"));
            continue 'drivers;
        }
        let supported = records.iter().map(|(_, r)| r.supported_count()).min().unwrap_or(0);
        let losses = records.iter().map(|(_, r)| r.losses().len()).max().unwrap_or(0);
        eligible.push((supported, losses, driver.clone()));
    }
    eligible.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let Some((supported, losses, driver)) = eligible.first().cloned() else {
        return Selection {
            selected: None,
            reasons: Vec::new(),
            rejected,
        };
    };
    for (s, l, other) in eligible.iter().skip(1) {
        rejected.insert(
            other.clone(),
            format!("{s} supported operations and {l} losses, against {supported} and {losses}"),
        );
    }
    let dependencies = DEPENDENCIES
        .iter()
        .find(|(slug, _)| *slug == driver)
        .map_or("dependencies not recorded", |(_, d)| *d);
    Selection {
        reasons: vec![
            "release-ready on every shape (topology, precision within 0.01 mm³ of the closed \
             form, STEP readback, redistribution)"
                .to_owned(),
            "rounds and shells natively".to_owned(),
            format!("{supported} of {} operations supported, {losses} losses", OPERATIONS.len()),
            format!("links {dependencies}"),
        ],
        selected: Some(driver),
        rejected,
    }
}

#[derive(Clone, Copy)]
pub struct Shape<'a> {
    pub name: &'a str,
    pub step: &'a [u8],
    pub plate: Sketch,
}

pub fn compare_approved(step: &[u8], cancel: &Cancel) -> Result<Comparison, String> {
    compare_shapes(
        &[Shape {
            name: BRACKET_SHAPE,
            step,
            plate: BRACKET,
        }],
        cancel,
    )
}

pub fn compare_shapes(shapes: &[Shape<'_>], cancel: &Cancel) -> Result<Comparison, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let root = exe.parent().ok_or("application directory unavailable")?;
    compare_shapes_in(root, shapes, cancel)
}

fn check_step_plate(
    workers: &Path,
    step: &[u8],
    plate: Sketch,
    cancel: &Cancel,
) -> Result<(), String> {
    let reader = worker_path(workers, RELEASED_DRIVER);
    if !reader.is_file() {
        return Err("STEP dimensions require the Brepkit adapter".into());
    }
    let report =
        super::solids::import_with(&reader, "mechanical/imports/trial.step", step, cancel)?;
    let Some(part) = &report.imported else {
        return Err(report.summary());
    };
    let size = part.extent_mm.map(|[lo, hi]| hi - lo);
    let expected = [plate.width, plate.depth, plate.height];
    if size
        .iter()
        .zip(expected)
        .any(|(a, b)| (a - b).abs() > ANALYTIC_LENGTH_MM)
    {
        return Err(format!(
            "STEP dimensions {size:?} mm differ from {expected:?} mm"
        ));
    }
    let center = part.extent_mm.map(|[lo, hi]| (lo + hi) / 2.);
    if part.cylinders.is_empty() {
        return Err("STEP has no cylindrical bore".into());
    }
    for face in &part.cylinders {
        let [dx, dy, dz] = face.direction;
        if (face.radius_mm * 2. - plate.bore).abs() > ANALYTIC_LENGTH_MM
            || dz.abs() < 1. - ANALYTIC_LENGTH_MM
        {
            return Err(format!(
                "STEP bore differs from the vertical Ø{} mm bore",
                plate.bore
            ));
        }
        let [x, y, z] = face.origin_mm;
        for cap in part.extent_mm[2] {
            let t = (cap - z) / dz;
            if (x + t * dx - center[0]).hypot(y + t * dy - center[1]) > ANALYTIC_LENGTH_MM {
                return Err("STEP bore misses the centre of a plate face".into());
            }
        }
    }
    Ok(())
}

pub fn compare_shapes_in(
    workers: &Path,
    shapes: &[Shape<'_>],
    cancel: &Cancel,
) -> Result<Comparison, String> {
    if shapes.is_empty() || shapes.len() > 32 {
        return Err("Supply between 1 and 32 shapes to compare".into());
    }
    let mut names = std::collections::BTreeSet::new();
    for Shape { name, step, plate } in shapes {
        if name.trim().is_empty() || name.contains('/') || !names.insert(*name) {
            return Err("Name each shape once, without a path separator".into());
        }
        if step.len() > 32 * 1024 * 1024
            || !step.starts_with(b"ISO-10303-21;")
            || *step == super::exchange::EXAMPLE
        {
            return Err(format!(
                "Supply a third-party STEP document of at most 32 MiB for {name}"
            ));
        }
        analytic_of(*plate).map_err(|e| format!("{name}: {e}"))?;
    }
    let one = shapes.len() == 1;
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    let mut records = BTreeMap::new();
    let mut qualifications = BTreeMap::new();
    for &Shape {
        name: shape,
        step,
        plate,
    } in shapes
    {
        let analytic = analytic_of(plate)?;
        lines.push(if one {
            format!(
                "STEP {} · kernel choice pending owner review",
                blake3::hash(step).to_hex()
            )
        } else {
            format!(
                "STEP {} · {shape} · kernel choice pending owner review",
                blake3::hash(step).to_hex()
            )
        });
        let geometry = check_step_plate(workers, step, plate, cancel);
        let mut reference = None;
        for (driver, slug) in DRIVERS {
            if cancel.is_cancelled() {
                return Err("Comparison cancelled".into());
            }
            let path = worker_path(workers, slug);
            if !path.is_file() {
                lines.push(format!(
                    "{driver} · adapter absent · unavailable {OPERATIONS:?}"
                ));
                continue;
            }
            let started = Instant::now();
            match evaluate(&path, scratch.path(), driver, step, plate, cancel) {
                Ok(record) => {
                    if slug == REFERENCE_DRIVER {
                        reference = record.volume_mm3.filter(|v| {
                            v.is_finite()
                                && *v > 0.
                                && record
                                    .results
                                    .get(&Operation::BoreBoolean)
                                    .is_some_and(|r| matches!(r.outcome, ResultKind::Supported))
                        });
                    }
                    lines.extend(record.lines(Some(&analytic), reference));
                    let key = if one {
                        slug.to_owned()
                    } else {
                        format!("{shape}/{slug}")
                    };
                    let mut qualification = record.qualify(Some(&analytic), reference, None);
                    if qualification.step_readback.passed()
                        && let Err(reason) = &geometry
                    {
                        qualification.step_readback = Verdict::Failed(reason.clone());
                    }
                    lines.push(format!("{driver} · {qualification:?}"));
                    qualifications.insert(key.clone(), qualification);
                    records.insert(key, record);
                }
                Err(e) => lines.push(format!(
                    "{driver} · {e} · no usable result for {OPERATIONS:?}"
                )),
            }
            lines.push(format!(
                "{driver} · complete worker elapsed {:?}",
                started.elapsed()
            ));
        }
    }
    if cancel.is_cancelled() {
        return Err("Comparison cancelled".into());
    }
    Ok(Comparison {
        shapes: shapes.iter().map(|shape| shape.name.to_owned()).collect(),
        lines,
        records,
        qualifications,
    })
}

pub fn trial_for(driver: &str, step: &[u8], plate: Sketch) -> Trial {
    Trial {
        driver: driver.to_owned(),
        source: *blake3::hash(step).as_bytes(),
        operations: OPERATIONS.to_vec(),
        bracket: plate,
        conflict_width: plate.width + 1.,
        tolerance_mm: TOL_MM,
        near_bore_mm: TOL_MM * 0.5,
        fillet_mm: plate.width.min(plate.depth) / 10.,
        shell_mm: plate.height / 4.,
        loft_scale: 1.1,
        resize_mm: plate.width * 1.25,
        section_z_mm: plate.height / 2.,
    }
}

fn evaluate(
    path: &Path,
    scratch: &Path,
    driver: &str,
    step: &[u8],
    plate: Sketch,
    cancel: &Cancel,
) -> Result<Evidence, String> {
    let launcher = Launcher::new(path, vec![lince_worker::CHILD_COMMAND.into()], scratch);
    let trial = trial_for(driver, step, plate);
    let args = serde_json::to_vec(&trial).map_err(|e| e.to_string())?;
    let answer = dispatch(&launcher, METHOD, step, &args, cancel)?;
    let e: Evidence = serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
    if e.driver != driver
        || e.source != trial.source
        || e.version.trim().is_empty()
        || e.ifc_limits.trim().is_empty()
        || !e.tolerance_mm.is_finite()
        || e.tolerance_mm <= 0.
    {
        return Err("incomplete or mismatched adapter evidence".into());
    }
    Ok(e)
}

pub trait KernelAdapter {
    fn identity(&self) -> (&'static str, &str);
    fn tolerance_mm(&self) -> f64;
    fn ifc_limits(&self) -> String;
    fn evaluate(
        &mut self,
        op: Operation,
        trial: &Trial,
        step: &[u8],
    ) -> Result<OperationResult, String>;
}

pub struct OperationResult {
    pub outcome: ResultKind,
    pub detail: String,
    pub history: Option<History>,
    pub mass: Option<(f64, f64)>,
    pub selected: Option<(Face, Face)>,
    pub rim: Option<Face>,
}

pub fn adapter_method(
    driver: &mut dyn KernelAdapter,
    step: &[u8],
    params: &[u8],
) -> Result<Vec<u8>, String> {
    if params.len() > 4096 || step.len() > 32 * 1024 * 1024 {
        return Err("CAD comparison payload exceeds bound".into());
    }
    let trial: Trial = serde_json::from_slice(params).map_err(|e| e.to_string())?;
    let (name, version) = driver.identity();
    if !DRIVERS.iter().any(|&(n, _)| n == name)
        || !step.starts_with(b"ISO-10303-21;")
        || analytic_of(trial.bracket).is_err()
        || trial != trial_for(name, step, trial.bracket)
    {
        return Err("candidate, sketch, operations or STEP digest mismatch".into());
    }
    let mut record = Evidence {
        driver: name.to_owned(),
        version: version.to_owned(),
        source: trial.source,
        tolerance_mm: driver.tolerance_mm(),
        ifc_limits: driver.ifc_limits(),
        results: BTreeMap::new(),
        bore: None,
        top: None,
        rim: None,
        volume_mm3: None,
        volume_error_mm3: None,
        readback_mm3: None,
        readback_error_mm3: None,
    };
    for op in OPERATIONS {
        let start = Instant::now();
        let answer = driver.evaluate(op, &trial, step);
        let elapsed_ns = start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64;
        let measurement = match answer {
            Ok(result) => {
                if matches!(result.outcome, ResultKind::Supported) {
                    match op {
                        Operation::BoreBoolean => {
                            if let Some((volume, error)) = result.mass {
                                record.volume_mm3 = Some(volume);
                                record.volume_error_mm3 = Some(error);
                            }
                        }
                        Operation::Resize => {
                            if let Some((bore, top)) = result.selected {
                                record.bore = Some(bore);
                                record.top = Some(top);
                            }
                        }
                        Operation::HealStep => {
                            if let Some((volume, error)) = result.mass {
                                record.readback_mm3 = Some(volume);
                                record.readback_error_mm3 = Some(error);
                            }
                        }
                        Operation::SplitTop => record.rim = result.rim,
                        _ => (),
                    }
                }
                Measurement {
                    elapsed_ns,
                    outcome: result.outcome,
                    detail: result.detail,
                    history: result.history,
                }
            }
            Err(reason) => Measurement {
                elapsed_ns,
                outcome: ResultKind::Failed(reason),
                detail: String::new(),
                history: None,
            },
        };
        record.results.insert(op, measurement);
    }
    serde_json::to_vec(&record).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bracket::history::{Build, Patch};

    struct ProtocolProbe {
        driver: &'static str,
        operations: Vec<Operation>,
    }

    impl KernelAdapter for ProtocolProbe {
        fn identity(&self) -> (&'static str, &str) {
            (self.driver, "protocol fixture")
        }
        fn tolerance_mm(&self) -> f64 {
            TOL_MM
        }
        fn ifc_limits(&self) -> String {
            "unavailable".into()
        }
        fn evaluate(
            &mut self,
            op: Operation,
            trial: &Trial,
            _: &[u8],
        ) -> Result<OperationResult, String> {
            self.operations.push(op);
            let mut result = OperationResult {
                outcome: ResultKind::Supported,
                detail: "synthetic protocol check".into(),
                history: None,
                mass: None,
                selected: None,
                rim: None,
            };
            match op {
                Operation::NearTolerance => {
                    result.outcome = ResultKind::Refused("below tolerance".into())
                }
                Operation::BoreBoolean => {
                    let solid = Build::first(trial.bracket)?.solid;
                    result.mass = Some((solid.exact_mm3, 1e-8));
                }
                Operation::Resize | Operation::SplitTop => {
                    let base = Build::first(trial.bracket)?;
                    let wide = base.apply(format!("width={}", trial.resize_mm).as_bytes())?;
                    if op == Operation::Resize {
                        result.selected = Some((base.id(Patch::Bore), base.id(Patch::Top)));
                        result.history = Some(wide.history);
                    } else {
                        let split = wide.apply(format!("shell={}", trial.shell_mm).as_bytes())?;
                        result.rim = Some(split.id(Patch::Top));
                        result.history = Some(split.history);
                    }
                }
                Operation::Section => return Err("fixture failure".into()),
                _ => result.outcome = ResultKind::Unavailable("no adapter".into()),
            }
            Ok(result)
        }
    }

    #[test]
    fn each_driver_checks_its_trial_before_evaluating_any_operation() {
        let step = b"ISO-10303-21;synthetic protocol input";
        for (driver, _) in DRIVERS {
            let mut probe = ProtocolProbe {
                driver,
                operations: Vec::new(),
            };
            for tamper in ["digest", "operations", "dimensions", "tolerance"] {
                let mut trial = trial_for(driver, step, BRACKET);
                match tamper {
                    "digest" => trial.source[0] ^= 1,
                    "operations" => trial.operations.swap(0, 1),
                    "dimensions" => trial.bracket.width += 1.,
                    _ => trial.tolerance_mm *= 2.,
                }
                assert!(
                    adapter_method(&mut probe, step, &serde_json::to_vec(&trial).unwrap()).is_err()
                );
                assert!(probe.operations.is_empty());
            }
            let trial = trial_for(driver, step, BRACKET);
            let bytes =
                adapter_method(&mut probe, step, &serde_json::to_vec(&trial).unwrap()).unwrap();
            assert_eq!(probe.operations, OPERATIONS);
            let mut evidence: Evidence = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(evidence.source, trial.source);
            assert_eq!(evidence.version, "protocol fixture");
            let plate = analytic_of(BRACKET).unwrap();
            let lines = evidence.lines(Some(&plate), None).join("\n");
            for expected in [
                "NearTolerance · refused",
                "Section · failed",
                "CrashRecovery · unavailable",
                "within estimate",
                "STEP read back",
            ] {
                assert!(lines.contains(expected), "{lines}");
            }
            let choice = evidence.choose_rim().unwrap();
            assert_eq!(Some(choice.rim), evidence.rim);
            evidence.rim = Some(u64::MAX);
            assert!(evidence.choose_rim().is_err());
            evidence.rim = Some(choice.rim);
            let resize = evidence
                .results
                .get_mut(&Operation::Resize)
                .unwrap()
                .history
                .as_mut()
                .unwrap();
            resize
                .map
                .get_mut(&evidence.bore.unwrap())
                .unwrap()
                .insert(u64::MAX);
            assert!(evidence.choose_rim().is_err());
        }
    }

    fn probe_evidence(driver: &'static str) -> Evidence {
        let step = b"ISO-10303-21;synthetic protocol input";
        let mut probe = ProtocolProbe {
            driver,
            operations: Vec::new(),
        };
        let trial = trial_for(driver, step, BRACKET);
        let bytes =
            adapter_method(&mut probe, step, &serde_json::to_vec(&trial).unwrap()).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn the_analytic_plate_is_the_closed_form_of_the_carrier() {
        let plate = analytic_plate(80., 40., 8., 10.);
        assert!((plate.volume_mm3 - 24_971.6815).abs() < 1e-4, "{}", plate.volume_mm3);
        let area = 2. * (3200. - 25. * std::f64::consts::PI)
            + 240. * 8.
            + 80. * std::f64::consts::PI;
        assert!((plate.area_mm2 - area).abs() < 1e-9, "{}", plate.area_mm2);
        assert_eq!(plate.bore_axis, Some([0., 0., 1.]));
        assert!(plate.axis_matches([0., 0.0005, 1.]));
        assert!(!plate.axis_matches([0., 0.002, 1.]));
    }

    #[test]
    fn a_kernel_earns_four_separate_verdicts_against_the_closed_form() {
        let plate = analytic_plate(80., 40., 8., 10.);
        let mut evidence = probe_evidence("brepkit");
        let q = evidence.qualify(Some(&plate), None, Some([0., 0., 1.]));
        assert_eq!(q.topology, Verdict::Passed);
        assert_eq!(q.precision, Verdict::Passed);
        assert_eq!(q.redistribution, Verdict::Passed);
        assert!(
            matches!(&q.step_readback, Verdict::Failed(why) if why.starts_with("HealStep unavailable")),
            "{:?}",
            q.step_readback
        );
        assert!(!q.release_ready());
        assert!(matches!(
            &evidence.results[&Operation::Section].outcome,
            ResultKind::Failed(why) if why == "fixture failure"
        ));

        let support = |evidence: &mut Evidence, op: Operation| {
            evidence.results.get_mut(&op).unwrap().outcome = ResultKind::Supported;
        };
        support(&mut evidence, Operation::HealStep);
        let q = evidence.qualify(Some(&plate), None, Some([0., 0., 1.]));
        assert!(
            matches!(&q.step_readback, Verdict::Failed(why) if why.starts_with("Section failed")),
            "{:?}",
            q.step_readback
        );
        support(&mut evidence, Operation::Section);
        support(&mut evidence, Operation::HiddenLines);
        let q = evidence.qualify(Some(&plate), None, Some([0., 0., 1.]));
        assert!(
            matches!(&q.step_readback, Verdict::Failed(why) if why.contains("without a measured volume")),
            "{:?}",
            q.step_readback
        );
        evidence.readback_mm3 = Some(plate.volume_mm3 + 0.02);
        let q = evidence.qualify(Some(&plate), None, Some([0., 0., 1.]));
        assert!(
            matches!(&q.step_readback, Verdict::Failed(why) if why.contains("read back")),
            "{:?}",
            q.step_readback
        );
        assert!(q.precision.passed(), "the bored plate's own volume is still exact");
        evidence.readback_mm3 = Some(plate.volume_mm3 + 0.005);
        let q = evidence.qualify(Some(&plate), None, Some([0., 0., 1.]));
        assert!(q.release_ready(), "{q:?}");
        let crooked = evidence.qualify(Some(&plate), None, Some([0.01, 0., 1.]));
        assert!(matches!(crooked.step_readback, Verdict::Failed(_)));
        assert!(crooked.topology.passed() && crooked.precision.passed());
        assert_eq!(evidence.qualify(None, None, None).precision, Verdict::Untested);

        let exact = evidence.volume_mm3.unwrap();
        evidence.volume_mm3 = Some(exact + 0.02);
        evidence.volume_error_mm3 = Some(1.);
        let off = evidence.qualify(Some(&plate), None, None);
        assert!(
            matches!(&off.precision, Verdict::Failed(why) if why.contains("over the 0.01 mm³ limit")),
            "{:?}",
            off.precision
        );
        evidence.volume_mm3 = Some(exact + 0.005);
        evidence.volume_error_mm3 = Some(1e-6);
        assert!(matches!(
            evidence.qualify(Some(&plate), None, None).precision,
            Verdict::Failed(_)
        ));
        evidence.volume_mm3 = Some(exact);
        evidence.volume_error_mm3 = Some(1e-8);
        assert!(evidence.qualify(Some(&plate), Some(exact), None).precision.passed());
        assert!(matches!(
            evidence.qualify(Some(&plate), Some(exact + 0.05), None).precision,
            Verdict::Failed(_)
        ));

        let resize = evidence
            .results
            .get_mut(&Operation::Resize)
            .unwrap()
            .history
            .as_mut()
            .unwrap();
        let lost = *resize.modified.keys().next().expect("a modified face");
        resize.modified.remove(&lost);
        let q = evidence.qualify(Some(&plate), None, None);
        assert!(
            matches!(&q.redistribution, Verdict::Failed(why) if why.contains("neither modified nor deleted")),
            "{:?}",
            q.redistribution
        );
        assert!(q.precision.passed(), "the other verdicts stand on their own evidence");
    }

    #[test]
    fn every_plain_plate_is_a_trial_with_its_own_closed_form() {
        let step = b"ISO-10303-21;synthetic protocol input";
        let bracket = trial_for("brepkit", step, BRACKET);
        assert_eq!(
            (
                bracket.conflict_width,
                bracket.fillet_mm,
                bracket.shell_mm,
                bracket.resize_mm,
                bracket.section_z_mm
            ),
            (81., 4., 2., 100., 4.)
        );
        assert_eq!(analytic_of(BRACKET), Ok(analytic_plate(80., 40., 8., 10.)));
        for other in [
            Sketch { fillet: 4., ..BRACKET },
            Sketch { shell: 2., ..BRACKET },
            Sketch { top_scale: 1.1, ..BRACKET },
        ] {
            assert!(analytic_of(other).is_err());
        }

        let wide = Sketch {
            width: 120.,
            depth: 60.,
            height: 10.,
            bore: 12.,
            ..BRACKET
        };
        let closed = analytic_of(wide).unwrap();
        assert!((closed.volume_mm3 - (7200. - 36. * std::f64::consts::PI) * 10.).abs() < 1e-9);
        let mut probe = ProtocolProbe {
            driver: "brepkit",
            operations: Vec::new(),
        };
        let mut stale = trial_for("brepkit", step, BRACKET);
        stale.bracket = wide;
        assert!(adapter_method(&mut probe, step, &serde_json::to_vec(&stale).unwrap()).is_err());
        assert!(probe.operations.is_empty());
        let rounded = trial_for("brepkit", step, Sketch { fillet: 4., ..BRACKET });
        assert!(adapter_method(&mut probe, step, &serde_json::to_vec(&rounded).unwrap()).is_err());
        assert!(probe.operations.is_empty());

        let trial = trial_for("brepkit", step, wide);
        let bytes = adapter_method(&mut probe, step, &serde_json::to_vec(&trial).unwrap()).unwrap();
        assert_eq!(probe.operations, OPERATIONS);
        let evidence: Evidence = serde_json::from_slice(&bytes).unwrap();
        let q = evidence.qualify(Some(&closed), None, None);
        assert!(q.precision.passed(), "{:?}", q.precision);
        let bracket_form = analytic_of(BRACKET).unwrap();
        assert!(matches!(
            evidence.qualify(Some(&bracket_form), None, None).precision,
            Verdict::Failed(_)
        ));
    }

    #[test]
    fn the_release_rule_selects_on_verdicts_rounding_shelling_and_losses() {
        let ready = || Qualification {
            topology: Verdict::Passed,
            precision: Verdict::Passed,
            step_readback: Verdict::Passed,
            redistribution: Verdict::Passed,
        };
        let complete = |driver| {
            let mut e = probe_evidence(driver);
            for m in e.results.values_mut() {
                m.outcome = ResultKind::Supported;
            }
            e.readback_mm3 = Some(1.);
            e
        };
        let mut records = BTreeMap::new();
        let mut qualifications = BTreeMap::new();
        for shape in ["plate", "wide"] {
            records.insert(format!("{shape}/brepkit"), complete("brepkit"));
            let mut truck = complete("truck");
            truck.results.get_mut(&Operation::Fillet).unwrap().outcome =
                ResultKind::Unavailable("No edge-rounding adapter".into());
            records.insert(format!("{shape}/truck"), truck);
            let mut monster = complete("monstertruck");
            monster.results.get_mut(&Operation::Loft).unwrap().outcome =
                ResultKind::Refused("no loft".into());
            records.insert(format!("{shape}/monstertruck"), monster);
            records.insert(format!("{shape}/arris"), complete("arris"));
            records.insert(format!("{shape}/occt"), complete("OCCT"));
            for slug in ["brepkit", "truck", "monstertruck", "arris", "occt"] {
                qualifications.insert(format!("{shape}/{slug}"), ready());
            }
        }
        qualifications.get_mut("wide/arris").unwrap().precision =
            Verdict::Failed("over the 0.01 mm³ limit".into());
        let comparison = Comparison {
            shapes: vec!["plate".into(), "wide".into()],
            lines: Vec::new(),
            records,
            qualifications,
        };
        let selection = select(&comparison);
        assert_eq!(selection.selected.as_deref(), Some(RELEASED_DRIVER));
        assert_eq!(
            selection.rejected.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["arris", "monstertruck", "truck"]
        );
        assert!(selection.rejected["truck"].contains("cannot round and shell"));
        assert!(selection.rejected["arris"].contains("precision"));
        assert!(selection.rejected["monstertruck"].starts_with("14 supported operations"));
        assert!(!selection.rejected.contains_key("occt"));
        assert!(selection.to_string().starts_with("selected brepkit: release-ready"));
        assert!(
            comparison.records["plate/monstertruck"]
                .losses()
                .contains(&"Loft refused · no loft".to_owned())
        );
        let mut none = comparison;
        none.records.remove("wide/brepkit");
        none.qualifications.remove("wide/brepkit");
        let incomplete = select(&none);
        assert_eq!(incomplete.selected.as_deref(), Some("monstertruck"));
        assert!(incomplete.rejected["brepkit"].contains("wide/brepkit"));
        none.shapes.push("missing".into());
        assert_eq!(select(&none).selected, None);
        none.shapes.pop();
        for q in none.qualifications.values_mut() {
            q.topology = Verdict::Untested;
        }
        assert_eq!(select(&none).selected, None);
        assert_eq!(
            DEPENDENCIES.map(|(slug, _)| slug),
            DRIVERS.map(|(_, slug)| slug),
            "every driver states its dependencies"
        );
    }

    #[test]
    fn the_reference_driver_is_never_a_candidate() {
        let mut records = BTreeMap::new();
        for slug in ["occt", "brepkit", "truck"] {
            records.insert(slug.to_owned(), probe_evidence("brepkit"));
        }
        records.insert("plate/occt".to_owned(), probe_evidence("OCCT"));
        records.insert("plate/brepkit".to_owned(), probe_evidence("brepkit"));
        let comparison = Comparison {
            shapes: vec!["plate".into()],
            lines: Vec::new(),
            records,
            qualifications: BTreeMap::new(),
        };
        let candidates: Vec<&str> = comparison.candidates().into_keys().collect();
        assert_eq!(candidates, vec!["brepkit", "plate/brepkit", "truck"]);
    }
}
