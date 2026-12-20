//! Feature products for the bounded bracket adapter. Record each patch at
//! the instant its facets are generated. Neither facet labels nor proximity
//! participate in reference resolution.
//!
//! The reusable parts are no longer here: the per-operation face correspondence is
//! [`lince_world::cad_history::Correspondence`] (re-exported as [`History`], the same name, fields
//! and encoding as before), the transactional feature chain with its bounded checkpoints is
//! [`lince_world::cad_history::Rebuild`], the check that a worker's reply maps exactly the faces it
//! was given onto the faces it returned is [`History::accounts_for`], and the ordered features with
//! their united parameters and persistent references are [`lince_world::cad::history`]. This
//! module is a client of all of them: it keeps only what is specific to the bounded bracket — its
//! patches, their facet ranges, the fixture [`BRACKET`] and the worker that applies one bracket
//! operation — and [`carrier`] expresses one bracket sketch as a native feature history.
//!
//! **Brackets become parts.** [`carrier`] migrates every bracket the analytic evaluator accepts
//! (lofted, rounded and shelled ones included) to an editable part; [`bracket_of`] reads a part
//! back as the bracket it still is, so the analytic [`super::Solid`] stays its independent
//! reference; [`follow`] writes bracket fields onto a part without renumbering it.
//!
//! **Any part's feature sequence.** [`part_features`] is the bounded sequence of a part's own
//! ordered features, and [`PartRebuild`] rebuilds it step by step in confined workers
//! ([`PART_METHOD`]) with the same checkpoints, cancellation and reply checks as the bracket's.
use super::{Sketch, Solid, TOL_MM};
use lince_worker::{Cancel, Launcher};
use lince_world::cad::history::{
    self as part, FeatureKind, Parameter, Placement, Reference as PartReference,
};
use lince_world::cad_history::{self as chain, Error, Face, Key, Product};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

/// What one bracket operation did to the faces it was given (`lince-world`).
pub use lince_world::cad_history::Correspondence as History;

pub const METHOD: &str = "cad.bracket-feature/1";
pub const BRACKET: Sketch = Sketch {
    width: 80.,
    depth: 40.,
    height: 8.,
    bore: 10.,
    fillet: 0.,
    shell: 0.,
    top_scale: 1.,
};

#[repr(u8)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Patch {
    Outer = 1,
    Base,
    Bore,
    Ledge,
    Wall,
    Top,
}
impl Patch {
    pub fn name(self) -> &'static str {
        match self {
            Self::Outer => "outer",
            Self::Base => "base",
            Self::Bore => "bore",
            Self::Ledge => "ledge",
            Self::Wall => "wall",
            Self::Top => "top",
        }
    }

    /// This patch as a persistent reference published by `feature`. A face is named by the feature
    /// that made it and its role, never by a facet index.
    pub fn reference(self, feature: part::FeatureId) -> PartReference {
        let tag = match self {
            Self::Outer => "left",
            Self::Base => "bottom",
            Self::Bore => "bore",
            Self::Ledge => "floor",
            Self::Wall => "wall",
            Self::Top => "top",
        };
        PartReference::new(feature, "face", tag)
    }
}

#[derive(Serialize, Deserialize)]
pub struct Surface {
    pub handle: Face,
    pub facets: Range<usize>,
}

#[derive(Serialize, Deserialize)]
pub struct Build {
    pub solid: Solid,
    pub faces: BTreeMap<Patch, Surface>,
    pub history: History,
    revision: u64,
}
impl Build {
    pub fn first(sketch: Sketch) -> Result<Self, String> {
        Self::generate(sketch, None)
    }
    fn generate(sketch: Sketch, previous: Option<&Build>) -> Result<Self, String> {
        let revision = previous.map_or(1, |old| old.revision.saturating_add(1));
        if revision > 4097 {
            return Err("bracket history exceeds feature limit".into());
        }
        let mut faces = BTreeMap::new();
        let mut history = History::default();
        if let Some(old) = previous {
            for face in old.faces.values() {
                history.map.insert(face.handle, BTreeSet::new());
            }
        }
        let solid = Solid::generate(sketch, |patch, facets| {
            let handle = revision * 16 + faces.len() as Face;
            faces.insert(patch, Surface { handle, facets });
            // A pocket cuts the prior upper cap into a lowered ledge and a
            // retained rim. Its vertical wall is a newly generated surface.
            let parent = previous.and_then(|old| {
                let origin = if patch == Patch::Ledge && old.solid.sketch.shell == 0. {
                    Patch::Top
                } else {
                    patch
                };
                old.faces.get(&origin)
            });
            match parent {
                Some(s) => {
                    history.map.entry(s.handle).or_default().insert(handle);
                }
                None => {
                    history.generated.insert(handle);
                }
            }
        })?;
        history.classify();
        Ok(Self {
            solid,
            faces,
            history,
            revision,
        })
    }
    pub fn id(&self, p: Patch) -> Face {
        self.faces[&p].handle
    }
    pub fn name(&self, id: Face) -> &'static str {
        self.faces
            .iter()
            .find_map(|(p, s)| (s.handle == id).then(|| p.name()))
            .unwrap_or("unknown")
    }
    fn update(&self, op: &[u8]) -> Result<Sketch, String> {
        let text = std::str::from_utf8(op).map_err(|e| e.to_string())?;
        let (field, value) = text
            .split_once('=')
            .ok_or("expected a single dimensional feature")?;
        let value = value.parse::<f64>().map_err(|e| e.to_string())?;
        let mut s = self.solid.sketch;
        match field {
            "width" => s.width = value,
            "depth" => s.depth = value,
            "height" => s.height = value,
            "bore" => s.bore = value,
            "fillet" => s.fillet = value,
            "shell" => s.shell = value,
            "top_scale" => s.top_scale = value,
            _ => return Err(format!("unknown feature {field}")),
        }
        s.validate()?;
        Ok(s)
    }
    pub fn apply(&self, op: &[u8]) -> Result<Self, String> {
        Self::generate(self.update(op)?, Some(self))
    }
    pub fn product(self) -> Product<Self> {
        // The patch table and operation maps have at most six entries each.
        let bytes = size_of::<Self>()
            + self.solid.xyz.capacity() * 24
            + self.solid.triangles.capacity() * 12
            + self.solid.face.capacity()
            + 16 * 1024;
        Product { shape: self, bytes }
    }
    fn check(&self) -> Result<(), String> {
        self.solid.sketch.validate()?;
        let n = self.solid.triangles.len();
        if self.revision == 0
            || self.revision > 4097
            || n == 0
            || self.solid.face.len() != n
            || self
                .solid
                .triangles
                .iter()
                .flatten()
                .any(|&i| i as usize >= self.solid.xyz.len())
            || self.solid.xyz.iter().flatten().any(|x| !x.is_finite())
        {
            return Err("invalid bracket shape".into());
        }
        let mut cursor = 0;
        for (i, p) in [
            Patch::Outer,
            Patch::Base,
            Patch::Bore,
            Patch::Ledge,
            Patch::Wall,
            Patch::Top,
        ]
        .into_iter()
        .filter(|p| self.solid.sketch.shell != 0. || !matches!(p, Patch::Wall | Patch::Ledge))
        .enumerate()
        {
            let face = self.faces.get(&p).ok_or("incomplete face history")?;
            if face.handle != self.revision * 16 + i as u64
                || face.facets.start != cursor
                || face.facets.is_empty()
                || face.facets.end > n
                || self.solid.face[face.facets.clone()]
                    .iter()
                    .any(|&label| label != p as u8)
            {
                return Err("invalid face ownership".into());
            }
            cursor = face.facets.end;
        }
        if cursor != n || self.faces.len() != if self.solid.sketch.shell == 0. { 4 } else { 6 } {
            return Err("invalid face coverage".into());
        }
        Ok(())
    }
}

/// One bracket sketch as a native ordered feature history — how every saved bracket becomes an
/// editable part: a plane, a rectangular sketch whose width is the named dimension `width_mm`, an
/// extrusion (tapered by the sketch's `top_scale`), the top pocket, the central through bore and
/// the four edge rounds, each where the sketch asks for it. The left face is the assembly datum,
/// held at x = 0. Every bracket the analytic evaluator accepts has one; the analytic bracket in
/// [`super::Sketch`] stays the independent reference its volume is checked against.
pub fn carrier(sketch: Sketch) -> Result<part::History, String> {
    sketch.validate()?;
    let say = |e: part::Error| e.to_string();
    let mm = |value: f64| Parameter::of(value, "mm").map_err(say);
    let mut history = part::History::default();
    history
        .parameters
        .insert("width_mm".into(), mm(sketch.width)?);
    let plane = history
        .push(FeatureKind::Plane, Vec::new(), BTreeMap::new())
        .map_err(say)?;
    let profile = history
        .push(
            FeatureKind::Sketch,
            vec![PartReference::new(plane, "plane", "base")],
            BTreeMap::from([
                (
                    "width_mm".into(),
                    Parameter::driven("width_mm", "mm").map_err(say)?,
                ),
                ("depth_mm".into(), mm(sketch.depth)?),
            ]),
        )
        .map_err(say)?;
    let mut extrusion = BTreeMap::from([("height_mm".to_owned(), mm(sketch.height)?)]);
    if sketch.top_scale != 1. {
        extrusion.insert(
            "top_scale".into(),
            Parameter::of(sketch.top_scale, "1").map_err(say)?,
        );
    }
    let body = history
        .push(
            FeatureKind::Extrude,
            vec![PartReference::new(profile, "face", "profile")],
            extrusion,
        )
        .map_err(say)?;
    if sketch.shell > 0. {
        history
            .push(
                FeatureKind::Shell,
                vec![PartReference::new(body, "face", "top")],
                BTreeMap::from([("thickness_mm".into(), mm(sketch.shell)?)]),
            )
            .map_err(say)?;
    }
    history
        .push(
            FeatureKind::Hole,
            vec![PartReference::new(body, "face", "top")],
            BTreeMap::from([
                ("diameter_mm".into(), mm(sketch.bore)?),
                ("x_mm".into(), mm(0.)?),
                ("y_mm".into(), mm(0.)?),
            ]),
        )
        .map_err(say)?;
    if sketch.fillet > 0. {
        for edge in ["left-front", "left-back", "right-front", "right-back"] {
            history
                .push(
                    FeatureKind::Fillet,
                    vec![PartReference::new(body, "edge", edge)],
                    BTreeMap::from([("radius_mm".into(), mm(sketch.fillet)?)]),
                )
                .map_err(say)?;
        }
    }
    history.placement = Some(Placement {
        datum: PartReference::new(body, "face", "left"),
        at_mm: [0., 0., 0.],
    });
    Ok(history)
}

/// The bracket a part still is, read back from its rebuilt features: the inverse of [`carrier`],
/// so a migrated part keeps the analytic bracket as its reference for as long as its edits stay
/// inside the bracket family. Refused, with the reason, once the part leaves it — another
/// feature, a hole off the axis or blind, rounds of unequal radius — or fails to rebuild.
pub fn bracket_of(history: &part::History) -> Result<Sketch, String> {
    let built = part::rebuild(history).map_err(|f| part::describe(&f))?;
    let live: Vec<&part::Feature> = history.features.iter().filter(|f| !f.suppressed).collect();
    let value = |feature: &part::Feature, name: &str| {
        built
            .resolved
            .get(&format!("{}/{name}", feature.id.0))
            .map(|p| p.value)
    };
    let mut sketch = Sketch {
        width: 0.,
        depth: 0.,
        height: 0.,
        bore: 0.,
        fillet: 0.,
        shell: 0.,
        top_scale: 1.,
    };
    let mut rounds = Vec::new();
    let mut edges = BTreeSet::new();
    let mut counts = BTreeMap::new();
    for &feature in &live {
        *counts.entry(feature.kind).or_insert(0usize) += 1;
        match feature.kind {
            FeatureKind::Plane => {}
            FeatureKind::Sketch => {
                sketch.width = value(feature, "width_mm").unwrap_or_default();
                sketch.depth = value(feature, "depth_mm").unwrap_or_default();
            }
            FeatureKind::Extrude => {
                sketch.height = value(feature, "height_mm").unwrap_or_default();
                sketch.top_scale = value(feature, "top_scale").unwrap_or(1.);
            }
            FeatureKind::Shell => sketch.shell = value(feature, "thickness_mm").unwrap_or_default(),
            FeatureKind::Hole => sketch.bore = value(feature, "diameter_mm").unwrap_or_default(),
            FeatureKind::Fillet => {
                rounds.push(value(feature, "radius_mm").unwrap_or_default());
                edges.extend(feature.inputs.iter().map(|r| r.tag.clone()));
            }
            other => return Err(format!("a {} is outside the bracket family", other.word())),
        }
    }
    for (kind, want) in [
        (FeatureKind::Sketch, 1),
        (FeatureKind::Extrude, 1),
        (FeatureKind::Hole, 1),
    ] {
        if counts.get(&kind).copied().unwrap_or(0) != want {
            return Err(format!("a bracket has exactly one {}", kind.word()));
        }
    }
    if counts.get(&FeatureKind::Shell).copied().unwrap_or(0) > 1 {
        return Err("a bracket has at most one pocket".into());
    }
    match rounds.as_slice() {
        [] => {}
        [r, rest @ ..] if rest.len() == 3 && rest.iter().all(|x| x == r) && edges.len() == 4 => {
            sketch.fillet = *r
        }
        _ => return Err("a bracket rounds all four vertical edges alike, or none".into()),
    }
    let [hole] = built.solid.holes.as_slice() else {
        return Err("a bracket has exactly one bore".into());
    };
    let height = built.solid.extent_mm[2][1] - built.solid.extent_mm[2][0];
    if hole.centre_mm.iter().any(|c| c.abs() > TOL_MM) || (hole.depth_mm - height).abs() > TOL_MM
    {
        return Err("a bracket's bore goes through the plate on its axis".into());
    }
    sketch.validate()?;
    Ok(sketch)
}

/// A bracket part with the bracket fields of `sketch` written onto its own features, every feature
/// identity kept: a dimension is set where it lives (on the named dimension that drives it, if one
/// does), a pocket or rounds the part lacks are appended, and ones the sketch drops are suppressed
/// rather than deleted, so they come back under the same identities. Refused once the part has
/// left the bracket family ([`bracket_of`]); then only its features are edited.
pub fn follow(current: &part::History, sketch: Sketch) -> Result<part::History, String> {
    bracket_of(current)?;
    sketch.validate()?;
    let say = |e: part::Error| e.to_string();
    let mm = |value: f64| Parameter::of(value, "mm").map_err(say);
    let mut next = current.clone();
    let live = |history: &part::History, kind: FeatureKind| {
        history
            .features
            .iter()
            .find(|f| f.kind == kind && !f.suppressed)
            .map(|f| f.id)
            .ok_or_else(|| format!("the bracket part has no {}", kind.word()))
    };
    let sketched = live(&next, FeatureKind::Sketch)?;
    let body = live(&next, FeatureKind::Extrude)?;
    let bore = live(&next, FeatureKind::Hole)?;
    set(&mut next, sketched, "width_mm", mm(sketch.width)?)?;
    set(&mut next, sketched, "depth_mm", mm(sketch.depth)?)?;
    set(&mut next, body, "height_mm", mm(sketch.height)?)?;
    if sketch.top_scale == 1. {
        if let Some(f) = next.feature_mut(body) {
            f.parameters.remove("top_scale");
        }
    } else {
        set(
            &mut next,
            body,
            "top_scale",
            Parameter::of(sketch.top_scale, "1").map_err(say)?,
        )?;
    }
    set(&mut next, bore, "diameter_mm", mm(sketch.bore)?)?;
    let pocket = next
        .features
        .iter()
        .find(|f| f.kind == FeatureKind::Shell)
        .map(|f| f.id);
    match (pocket, sketch.shell > 0.) {
        (Some(id), true) => {
            set(&mut next, id, "thickness_mm", mm(sketch.shell)?)?;
            suppress(&mut next, id, false);
        }
        (Some(id), false) => suppress(&mut next, id, true),
        (None, true) => {
            next.push(
                FeatureKind::Shell,
                vec![PartReference::new(body, "face", "top")],
                BTreeMap::from([("thickness_mm".into(), mm(sketch.shell)?)]),
            )
            .map_err(say)?;
        }
        (None, false) => {}
    }
    for edge in ["left-front", "left-back", "right-front", "right-back"] {
        let input = PartReference::new(body, "edge", edge);
        let round = next
            .features
            .iter()
            .find(|f| f.kind == FeatureKind::Fillet && f.inputs == [input.clone()])
            .map(|f| f.id);
        match (round, sketch.fillet > 0.) {
            (Some(id), true) => {
                set(&mut next, id, "radius_mm", mm(sketch.fillet)?)?;
                suppress(&mut next, id, false);
            }
            (Some(id), false) => suppress(&mut next, id, true),
            (None, true) => {
                next.push(
                    FeatureKind::Fillet,
                    vec![input],
                    BTreeMap::from([("radius_mm".into(), mm(sketch.fillet)?)]),
                )
                .map_err(say)?;
            }
            (None, false) => {}
        }
    }
    let reached = bracket_of(&next)?;
    if reached != sketch {
        return Err("the part's features do not read back as the bracket asked for".into());
    }
    Ok(next)
}

/// Sets `name` of `feature` to `value`, or the named dimension that drives it.
fn set(
    history: &mut part::History,
    feature: part::FeatureId,
    name: &str,
    value: Parameter,
) -> Result<(), String> {
    let driver = history
        .feature(feature)
        .ok_or_else(|| format!("the part has no {feature}"))?
        .parameters
        .get(name)
        .and_then(|p| p.drives())
        .map(str::to_owned);
    match driver {
        Some(driver) => {
            history.parameters.insert(driver, value);
        }
        None => {
            if let Some(f) = history.feature_mut(feature) {
                f.parameters.insert(name.to_owned(), value);
            }
        }
    }
    Ok(())
}

fn suppress(history: &mut part::History, feature: part::FeatureId, suppressed: bool) {
    if let Some(f) = history.feature_mut(feature) {
        f.suppressed = suppressed;
    }
}

/// The confined worker method of a general part's feature chain: one feature added to the part
/// built so far.
pub const PART_METHOD: &str = "cad.part-feature/1";
/// The most bytes one step of a part's chain may hold: its part file so far.
pub const PART_STEP_BYTES: usize = 256 * 1024;

/// One product of a part's feature chain: the part as far as this step, the volume its features
/// evaluate to and the persistent references they publish, each under a face handle that the same
/// reference keeps at every step, with what this step did to the handles it was given.
#[derive(Clone, Serialize, Deserialize)]
pub struct Step {
    /// The part file (`ailuros.features/1`) holding the features so far.
    pub file: String,
    pub features: usize,
    /// 0 while the part has no body yet.
    pub volume_mm3: f64,
    /// Each published reference as the editor writes it (`3/face:top`), with its handle.
    pub faces: BTreeMap<String, Face>,
    pub history: History,
}

impl Step {
    /// The chain's base: the part's named dimensions and nothing built yet.
    pub fn base(full: &part::History) -> Result<Step, String> {
        let empty = prefix(full, 0);
        Ok(Step {
            file: String::from_utf8(empty.to_json()).map_err(|e| e.to_string())?,
            features: 0,
            volume_mm3: 0.,
            faces: BTreeMap::new(),
            history: History::default(),
        })
    }

    pub fn part(&self) -> Result<part::History, String> {
        part::from_json(self.file.as_bytes()).map_err(|e| e.to_string())
    }

    /// The step adding the last feature of `file` to `self`. Refused unless `file` is this step's
    /// part with exactly one more feature, every other field unchanged, and unless that part
    /// evaluates.
    fn extend(&self, file: &[u8]) -> Result<Step, String> {
        if file.len() > PART_STEP_BYTES {
            return Err(format!("a step of the part holds at most {PART_STEP_BYTES} bytes"));
        }
        let before = self.part()?;
        let after = part::from_json(file).map_err(|e| e.to_string())?;
        let Some((added, kept)) = after.features.split_last() else {
            return Err("a step adds one feature, and this part has none".into());
        };
        let placed = match (&before.placement, &after.placement) {
            (a, b) if a == b => true,
            (None, Some(p)) => p.datum.feature == added.id,
            _ => false,
        };
        let mut drawn = after.drawings.clone();
        drawn.remove(&added.id);
        if kept != before.features.as_slice()
            || drawn != before.drawings
            || after.parameters != before.parameters
            || after.removed != before.removed
            || after.name != before.name
            || !placed
        {
            return Err("the step is not the part so far with one more feature".into());
        }
        let built = part::evaluate(&after).map_err(|f| part::describe(&f))?;
        let faces: BTreeMap<String, Face> = built
            .references
            .iter()
            .map(|r| (r.to_string(), handle(&r.to_string())))
            .collect();
        let mut history = History::default();
        for handle in self.faces.values() {
            let kept: BTreeSet<Face> = faces.values().filter(|h| *h == handle).copied().collect();
            history.map.insert(*handle, kept);
        }
        for (_, handle) in faces.iter().filter(|(name, _)| !self.faces.contains_key(*name)) {
            history.generated.insert(*handle);
        }
        history.classify();
        Ok(Step {
            file: String::from_utf8(file.to_vec()).map_err(|e| e.to_string())?,
            features: after.features.len(),
            volume_mm3: built.solid.volume_mm3,
            faces,
            history,
        })
    }

    pub fn product(self) -> Product<Self> {
        let bytes = size_of::<Self>() + self.file.len() + self.faces.len() * 64 + 1024;
        Product { shape: self, bytes }
    }
}

/// A persistent reference's face handle: the same reference has the same handle at every step.
fn handle(reference: &str) -> Face {
    let hash = blake3::Hasher::new_derive_key("Lince part reference handle v1")
        .update(reference.as_bytes())
        .finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&hash.as_bytes()[..8]);
    Face::from_le_bytes(bytes)
}

/// `full` cut to its first `count` features. The assembly datum is held only once the feature
/// publishing it is among them.
fn prefix(full: &part::History, count: usize) -> part::History {
    let features = &full.features[..count.min(full.features.len())];
    let ids: std::collections::BTreeSet<_> = features.iter().map(|f| f.id).collect();
    part::History {
        name: full.name.clone(),
        features: features.to_vec(),
        parameters: full.parameters.clone(),
        placement: full.placement.clone().filter(|p| ids.contains(&p.datum.feature)),
        removed: full.removed.iter().filter(|r| ids.contains(&r.feature)).cloned().collect(),
        drawings: full.drawings.iter().filter(|(id, _)| ids.contains(*id))
            .map(|(id, d)| (*id, d.clone())).collect(),
        names: full.names.iter().filter(|(id, _)| ids.contains(*id))
            .map(|(id, name)| (*id, name.clone())).collect(),
        choices: full.choices.iter().filter(|(r, _)| ids.contains(&r.feature))
            .map(|(r, point)| (r.clone(), *point)).collect(),
        imports: full.imports.iter().filter(|(id, _)| ids.contains(*id))
            .map(|(id, solid)| (*id, solid.clone())).collect(),
    }
}

/// The bounded feature sequence of any part, read from its own ordered features: step i is the
/// part's file through feature i. An edit to feature k changes steps k onward only, so a rebuild
/// starts from the checkpoint before it; an edit to a named dimension changes them all.
pub fn part_features(full: &part::History) -> Result<Vec<Vec<u8>>, String> {
    if full.features.len() > part::MAX_FEATURES {
        return Err(format!("a part holds at most {} features", part::MAX_FEATURES));
    }
    let steps: Vec<Vec<u8>> = (1..=full.features.len())
        .map(|count| prefix(full, count).to_json())
        .collect();
    if let Some(long) = steps.iter().find(|s| s.len() > PART_STEP_BYTES) {
        return Err(format!(
            "the part's file grows to {} bytes, past the {PART_STEP_BYTES} a step holds",
            long.len()
        ));
    }
    Ok(steps)
}

/// The worker entry of [`PART_METHOD`]: a serialized [`Step`] and the next step's part file.
pub fn part_method(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() > 2 * PART_STEP_BYTES + 1024 * 1024 || parameters.len() > PART_STEP_BYTES {
        return Err("part step exceeds bound".into());
    }
    let before: Step = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    serde_json::to_vec(&before.extend(parameters)?).map_err(|e| e.to_string())
}

/// A part's feature chain over [`lince_world::cad_history::Rebuild`]: each step evaluated in a
/// confined worker, every reply checked against the step it extends, checkpoints kept within the
/// worker memory budget. The chain is keyed by the part's base — its name and named dimensions —
/// so one part's checkpoints serve its next feature edit and never another part; a part whose
/// base changed starts a chain of its own.
#[derive(Clone)]
pub struct PartRebuild {
    chain: chain::Rebuild<Step>,
}

impl PartRebuild {
    pub fn new(full: &part::History) -> Result<Self, String> {
        let limit = lince_worker::Limits::CAD_KERNEL.memory as usize / 4;
        let base = Step::base(full)?;
        let mut h = blake3::Hasher::new_derive_key("Lince part feature source v1");
        h.update(PART_METHOD.as_bytes());
        h.update(base.file.as_bytes());
        Ok(Self {
            chain: chain::Rebuild::new(*h.finalize().as_bytes(), base.product(), limit, 3),
        })
    }
    pub fn accepted(&self) -> &Step {
        self.chain.accepted()
    }
    pub fn stats(&self) -> (usize, usize, usize) {
        self.chain.stats()
    }
    /// Rebuilds `full` from its latest matching checkpoint in confined workers. Returns how many
    /// features had to be evaluated. A failure, a cancel or a reply for another step keeps the
    /// accepted product.
    pub fn rebuild(
        &mut self,
        full: &part::History,
        launcher: &Launcher,
        cancel: &Cancel,
    ) -> Result<usize, String> {
        self.rebuild_with(full, cancel, |input, op| {
            super::kernels::dispatch(launcher, PART_METHOD, input, op, cancel)
        })
    }
    fn rebuild_with(
        &mut self,
        full: &part::History,
        cancel: &Cancel,
        mut dispatch: impl FnMut(&[u8], &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<usize, String> {
        let ops = part_features(full)?;
        if self.chain.base().file != Step::base(full)?.file {
            // Another base: a chain of its own, which replaces this one only once it completes.
            let mut fresh = Self::new(full)?;
            let count = fresh.rebuild_with(full, cancel, dispatch)?;
            *self = fresh;
            return Ok(count);
        }
        self.chain
            .rebuild(
                &ops,
                || cancel.is_cancelled(),
                |before: &Step, op: &[u8]| {
                    let input = serde_json::to_vec(before).map_err(|e| e.to_string())?;
                    let answer = dispatch(&input, op)?;
                    let after: Step =
                        serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
                    // The reply must be exactly the step this side computes, faces and all.
                    let expected = before.extend(op)?;
                    let given: BTreeSet<Face> = before.faces.values().copied().collect();
                    let returned: BTreeSet<Face> = after.faces.values().copied().collect();
                    if after.file != expected.file
                        || after.faces != expected.faces
                        || (after.volume_mm3 - expected.volume_mm3).abs() > 1e-9
                        || after.history.accounts_for(&given, &returned).is_err()
                        || after.history.redistributed().is_err()
                    {
                        return Err("feature worker returned an unrelated product".to_owned());
                    }
                    Ok::<Product<Step>, String>(after.product())
                },
            )
            .map_err(|e| match e {
                Error::Cancelled => "cancelled, retained accepted geometry".to_owned(),
                Error::Adapter(reason) => reason,
                Error::TooManyFeatures => "feature limit".to_owned(),
            })
    }
}

pub fn source_key(sketch: Sketch) -> Key {
    let mut h = blake3::Hasher::new_derive_key("Lince bracket feature source v1");
    h.update(METHOD.as_bytes());
    h.update(&TOL_MM.to_le_bytes());
    for v in [
        sketch.width,
        sketch.depth,
        sketch.height,
        sketch.bore,
        sketch.fillet,
        sketch.shell,
        sketch.top_scale,
    ] {
        h.update(&v.to_le_bytes());
    }
    *h.finalize().as_bytes()
}

/// The ten bracket-field operations of the fixed bracket study (`cad.bracket-feature/1`). A part's
/// own bounded sequence is [`part_features`], rebuilt by [`PartRebuild`].
pub fn features() -> Vec<Vec<u8>> {
    [
        "width=90",
        "depth=45",
        "height=10",
        "bore=12",
        "fillet=4",
        "shell=2",
        "top_scale=1.1",
        "width=96",
        "depth=48",
        "bore=14",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect()
}

pub fn method(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() > 1024 * 1024 || parameters.len() > 128 {
        return Err("feature input exceeds bound".into());
    }
    let before: Build = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    before.check()?;
    serde_json::to_vec(&before.apply(parameters)?).map_err(|e| e.to_string())
}

/// Cache only complete feature products. A failed dispatch, corrupt response,
/// cancelled solve or crashed process cannot replace the accepted geometry.
///
/// The bracket's chain is [`lince_world::cad_history::Rebuild`] over [`Build`] products: this
/// wrapper only names the worker method and checks each reply against the bracket it came from.
#[derive(Clone)]
pub struct Rebuild {
    chain: chain::Rebuild<Build>,
}
impl Rebuild {
    pub fn new(base: Sketch) -> Result<Self, String> {
        let limit = lince_worker::Limits::CAD_KERNEL.memory as usize / 4;
        let first = Build::first(base)?.product();
        Ok(Self {
            chain: chain::Rebuild::new(source_key(base), first, limit, 3),
        })
    }
    pub fn accepted(&self) -> &Build {
        self.chain.accepted()
    }
    pub fn stats(&self) -> (usize, usize, usize) {
        self.chain.stats()
    }
    pub fn rebuild(
        &mut self,
        ops: &[Vec<u8>],
        launcher: &Launcher,
        cancel: &Cancel,
    ) -> Result<usize, String> {
        self.rebuild_with(ops, cancel, |input, op| {
            super::kernels::dispatch(launcher, METHOD, input, op, cancel)
        })
    }
    fn rebuild_with(
        &mut self,
        ops: &[Vec<u8>],
        cancel: &Cancel,
        mut dispatch: impl FnMut(&[u8], &[u8]) -> Result<Vec<u8>, String>,
    ) -> Result<usize, String> {
        self.chain
            .rebuild(
                ops,
                || cancel.is_cancelled(),
                |before: &Build, op: &[u8]| {
                    let input = serde_json::to_vec(before).map_err(|e| e.to_string())?;
                    let answer = dispatch(&input, op)?;
                    let after: Build =
                        serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
                    after.check()?;
                    let given: BTreeSet<Face> =
                        before.faces.values().map(|f| f.handle).collect();
                    let returned: BTreeSet<Face> =
                        after.faces.values().map(|f| f.handle).collect();
                    if after.solid.sketch != before.update(op)?
                        || after.revision != before.revision + 1
                        || after.history.accounts_for(&given, &returned).is_err()
                    {
                        return Err("feature worker returned an unrelated product".to_owned());
                    }
                    Ok::<Product<Build>, String>(after.product())
                },
            )
            .map_err(|e| match e {
                Error::Cancelled => "cancelled, retained accepted geometry".to_owned(),
                Error::Adapter(reason) => reason,
                Error::TooManyFeatures => "feature limit".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::cad_history::{Match, trace};

    /// Every bracket the analytic evaluator accepts migrates to a native feature history that
    /// rebuilds to the very volume the analytic bracket states, lofted, rounded and shelled ones
    /// included, and reads back as the same bracket. The analytic evaluator stays the independent
    /// reference: nothing here replaces it.
    #[test]
    fn every_bracket_migrates_to_a_part_with_the_analytic_volume() {
        let lofted = Sketch { top_scale: 1.1, ..BRACKET };
        for (label, sketch) in [
            ("plain", BRACKET),
            ("rounded", Sketch { fillet: 4., ..BRACKET }),
            ("shelled", Sketch { shell: 2., ..BRACKET }),
            ("rounded and shelled", Sketch { fillet: 4., shell: 2., ..BRACKET }),
            ("rounds inside the wall", Sketch { fillet: 1.5, shell: 2., ..BRACKET }),
            ("lofted", lofted),
            ("narrowing", Sketch { top_scale: 0.8, ..BRACKET }),
            ("everything", Sketch { fillet: 4., shell: 2., ..lofted }),
        ] {
            let history = carrier(sketch).expect("a native feature history");
            let built = part::rebuild(&history).expect("the rebuilt part");
            let analytic = Solid::build(sketch).expect("the analytic bracket").exact_mm3;
            assert!(
                (built.solid.volume_mm3 - analytic).abs() <= 0.01,
                "{label}: {} mm³ against the analytic {analytic} mm³",
                built.solid.volume_mm3
            );
            assert!(bracket_of(&history) == Ok(sketch), "{label}");
            let saved = part::from_json(&history.to_json()).expect("the saved part");
            assert!(bracket_of(&saved) == Ok(sketch), "{label} after saving");
        }
        // By hand, not by either evaluator: the 80 × 40 × 8 plate lofted to 1.1 holds
        // (3200 − 25π) × ∫₀⁸ (1 + 0.1 z / 8)² dz = (3200 − 25π) × 8 × (1.1³ − 1) / 0.3 mm³.
        let by_hand = (3200. - 25. * std::f64::consts::PI) * 8. * (1.1f64.powi(3) - 1.) / 0.3;
        let built = part::rebuild(&carrier(lofted).unwrap()).unwrap();
        assert!((built.solid.volume_mm3 - by_hand).abs() <= 0.01);
        assert_eq!(built.solid.taper, Some(1.1));
        // The bore keeps a persistent reference of its own, named by the feature that drilled it.
        let history = carrier(BRACKET).expect("a native feature history");
        let hole = history
            .features
            .iter()
            .find(|f| f.kind == FeatureKind::Hole)
            .expect("the bore feature")
            .id;
        let built = part::rebuild(&history).expect("the rebuilt part");
        assert!(built.bore(&Patch::Bore.reference(hole)).is_some());
    }

    /// The bracket fields follow onto a migrated part without renumbering it: a pocket and rounds
    /// are appended, dropped ones are suppressed and come back under the same identities. A part
    /// that has left the bracket family is refused.
    #[test]
    fn bracket_fields_follow_onto_the_part_keeping_identities() {
        let start = carrier(BRACKET).unwrap();
        let rounded = Sketch { fillet: 4., shell: 2., top_scale: 1.1, ..BRACKET };
        let ids = |h: &part::History| h.features.iter().map(|f| f.id).collect::<Vec<_>>();
        let grown = follow(&start, rounded).expect("the pocket and rounds appended");
        assert_eq!(ids(&grown)[..start.features.len()], ids(&start)[..]);
        assert_eq!(grown.features.len(), start.features.len() + 5);
        let analytic = Solid::build(rounded).unwrap().exact_mm3;
        let built = part::rebuild(&grown).unwrap();
        assert!((built.solid.volume_mm3 - analytic).abs() <= 0.01);
        let plain = follow(&grown, Sketch { width: 100., ..BRACKET }).expect("dropped back");
        assert_eq!(ids(&plain), ids(&grown));
        assert_eq!(plain.parameters["width_mm"].value, 100.);
        let back = follow(&plain, rounded).expect("restored");
        assert_eq!(ids(&back), ids(&grown));
        assert!(back.features.iter().all(|f| !f.suppressed));
        let mut chamfered = start.clone();
        let body = chamfered.features[2].id;
        chamfered
            .push(
                FeatureKind::Chamfer,
                vec![PartReference::new(body, "edge", "left-front")],
                BTreeMap::from([("distance_mm".into(), Parameter::of(2., "mm").unwrap())]),
            )
            .unwrap();
        assert!(follow(&chamfered, BRACKET).is_err());
        assert!(bracket_of(&chamfered).is_err());
    }

    /// A part's own features are the bounded sequence: rebuilt step by step through the worker
    /// entry, it reaches the volume of its direct rebuild and of the analytic bracket, an edit to
    /// the last feature evaluates only that step, and a reply for another step is refused with the
    /// accepted product kept.
    #[test]
    fn a_parts_own_features_rebuild_through_the_worker_chain() {
        let sketch = Sketch { fillet: 4., shell: 2., top_scale: 1.1, ..BRACKET };
        let full = carrier(sketch).unwrap();
        let cancel = Cancel::new().unwrap();
        let mut chain = PartRebuild::new(&full).unwrap();
        let count = chain
            .rebuild_with(&full, &cancel, part_method)
            .expect("the chain");
        assert_eq!(count, full.features.len());
        let analytic = Solid::build(sketch).unwrap().exact_mm3;
        assert!((chain.accepted().volume_mm3 - analytic).abs() <= 0.01);
        assert_eq!(chain.accepted().part().unwrap().to_json(), full.to_json());
        let mut edited = full.clone();
        let last = edited.features.last().unwrap().id;
        edited.feature_mut(last).unwrap().parameters.insert(
            "radius_mm".into(),
            Parameter::of(3., "mm").unwrap(),
        );
        let count = chain.rebuild_with(&edited, &cancel, part_method).unwrap();
        assert_eq!(count, 1);
        let direct = part::rebuild(&edited).unwrap().solid.volume_mm3;
        assert!((chain.accepted().volume_mm3 - direct).abs() <= 1e-9);
        // A worker that answers with another step is refused, and the edit before it stays.
        let mut wrong = edited.clone();
        wrong.feature_mut(last).unwrap().parameters.insert(
            "radius_mm".into(),
            Parameter::of(2., "mm").unwrap(),
        );
        let liar = |input: &[u8], _: &[u8]| {
            let before: Step = serde_json::from_slice(input).unwrap();
            serde_json::to_vec(&before.extend(&prefix(&full, before.features + 1).to_json())?)
                .map_err(|e| e.to_string())
        };
        assert!(chain.rebuild_with(&wrong, &cancel, liar).is_err());
        assert!((chain.accepted().volume_mm3 - direct).abs() <= 1e-9);
        // Every reference published so far keeps its handle from step to step.
        let bore = Patch::Bore.reference(
            full.features
                .iter()
                .find(|f| f.kind == FeatureKind::Hole)
                .unwrap()
                .id,
        );
        assert!(chain.accepted().faces.contains_key(&bore.to_string()));
    }

    #[test]
    fn resize_preserves_the_bore_and_pocket_splits_the_top() {
        let first = Build::first(BRACKET).unwrap();
        let wide = first.apply(b"width=100").unwrap();
        assert_eq!(wide.solid.sketch.width, 100.);
        let bore = trace(
            first.id(Patch::Bore),
            std::slice::from_ref(&wide.history.map),
        );
        assert_eq!(bore, Match::Exact(wide.id(Patch::Bore)));
        let pocket = wide.apply(b"shell=2").unwrap();
        let top = trace(
            first.id(Patch::Top),
            &[wide.history.map, pocket.history.map.clone()],
        );
        let rim = pocket.id(Patch::Top);
        assert_eq!(top, Match::Split([rim, pocket.id(Patch::Ledge)].into()));
        assert_eq!(top.repair(pocket.id(Patch::Wall)), None);
        assert_eq!(top.repair(rim), Some(rim));
        assert_eq!(
            pocket.history.generated,
            BTreeSet::from([pocket.id(Patch::Wall)])
        );
        let plain = pocket.apply(b"shell=0").unwrap();
        for patch in [Patch::Wall, Patch::Ledge] {
            assert!(plain.history.deleted.contains(&pocket.id(patch)));
        }
    }

    #[test]
    fn interrupted_feature_chain_never_publishes_pending_checkpoints() {
        let mut original = Rebuild::new(BRACKET).unwrap();
        let mut ops = features();
        let run = |r: &mut Rebuild, features: &[Vec<u8>]| {
            r.rebuild_with(features, &Cancel::new().unwrap(), method)
                .unwrap()
        };
        assert_eq!(run(&mut original, &ops), 10);
        let stats = original.stats();
        assert_eq!((stats.0, stats.1), (3, 4));
        let accepted = serde_json::to_vec(original.accepted()).unwrap();
        // A new prefix would publish checkpoints at 3 and 6 if the
        // seventh operation failed after publishing its predecessors.
        ops[0] = b"width=92".to_vec();
        for failure in ["cancel", "crash", "corrupt"] {
            let mut r = original.clone();
            let cancel = Cancel::new().unwrap();
            let mut calls = 0;
            let error = r
                .rebuild_with(&ops, &cancel, |input, op| {
                    calls += 1;
                    if calls == 7 {
                        match failure {
                            "cancel" => cancel.cancel(),
                            "crash" => return Err("worker exited without answering".into()),
                            _ => return Ok(b"truncated answer".to_vec()),
                        }
                    }
                    method(input, op)
                })
                .unwrap_err();
            assert_eq!(calls, 7, "{error}");
            assert_eq!(r.stats(), stats);
            assert_eq!(serde_json::to_vec(r.accepted()).unwrap(), accepted);
            assert_eq!(run(&mut r, &ops), 10, "partial cache hit after {failure}");
        }
        assert_eq!(original.stats(), stats);
        ops[0] = b"width=90".to_vec();
        ops[9] = b"bore=16".to_vec();
        assert_eq!(run(&mut original, &ops), 1);
        assert_eq!(original.stats().1, 5);
        assert_eq!(original.accepted().solid.sketch.bore, 16.);
    }
}
