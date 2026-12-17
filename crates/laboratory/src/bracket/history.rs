//! Feature products for the bounded bracket adapter. Record each patch at
//! the instant its facets are generated. Neither facet labels nor proximity
//! participate in reference resolution.
//!
//! The reusable parts are no longer here: the per-operation face correspondence is
//! [`lince_world::cad_history::Correspondence`] (re-exported as [`History`], the same name, fields
//! and encoding as before), and the ordered features with their united parameters and persistent
//! references are [`lince_world::cad::history`]. This module is a client of both: it keeps only
//! what is specific to the bounded bracket — its patches, their facet ranges and the fixture
//! [`BRACKET`] — and [`carrier`] expresses one bracket sketch as a native feature history.
use super::{Sketch, Solid, TOL_MM};
use lince_worker::{Cancel, Launcher};
use lince_world::cad::history::{
    self as part, FeatureKind, Parameter, Placement, Reference as PartReference,
};
use lince_world::cad_history::{Cache, Error, Face, Key, Product};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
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

/// One bracket sketch as a native ordered feature history: a plane, a rectangular sketch whose
/// width is the named dimension `width_mm`, an extrusion, the central through bore and, where the
/// sketch asks for them, the four edge rounds or the top pocket. The left face is the assembly
/// datum, held at x = 0.
///
/// A lofted bracket (`top_scale` ≠ 1) and a bracket that is both rounded and shelled have no
/// native features yet: the inner round of a shelled section is not in the part evaluator, so both
/// are refused by name rather than rebuilt into a wrong volume. The analytic bracket in
/// [`super::Sketch`] stays the independent reference either way.
pub fn carrier(sketch: Sketch) -> Result<part::History, String> {
    sketch.validate()?;
    if sketch.top_scale != 1. {
        return Err("top_scale: a lofted section has no native feature yet".into());
    }
    if sketch.fillet > 0. && sketch.shell > 0. {
        return Err("fillet with shell: the inner round of a pocket has no native feature yet".into());
    }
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
    let body = history
        .push(
            FeatureKind::Extrude,
            vec![PartReference::new(profile, "face", "profile")],
            BTreeMap::from([("height_mm".into(), mm(sketch.height)?)]),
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
#[derive(Clone)]
pub struct Rebuild {
    cache: Cache<Build>,
    base: Arc<Product<Build>>,
    accepted: Arc<Product<Build>>,
}
impl Rebuild {
    pub fn new(base: Sketch) -> Result<Self, String> {
        let base = Arc::new(Build::first(base)?.product());
        let limit = lince_worker::Limits::CAD_KERNEL.memory as usize / 4;
        Ok(Self {
            cache: Cache::new(limit, 3),
            accepted: base.clone(),
            base,
        })
    }
    pub fn accepted(&self) -> &Build {
        &self.accepted.shape
    }
    pub fn stats(&self) -> (usize, usize, usize) {
        (
            self.cache.stride(),
            self.cache.checkpoints(),
            self.cache.bytes(),
        )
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
        let source = source_key(self.base.shape.solid.sketch);
        let (product, count) = self
            .cache
            .rebuild(
                source,
                self.base.clone(),
                ops,
                || cancel.is_cancelled(),
                |before, op| {
                    let input = serde_json::to_vec(before).map_err(|e| e.to_string())?;
                    let answer = dispatch(&input, op)?;
                    let after: Build =
                        serde_json::from_slice(&answer).map_err(|e| e.to_string())?;
                    after.check()?;
                    if after.solid.sketch != before.update(op)?
                        || after.revision != before.revision + 1
                        || after.history.map.keys().copied().collect::<BTreeSet<_>>()
                            != before.faces.values().map(|f| f.handle).collect()
                        || after
                            .history
                            .map
                            .values()
                            .flatten()
                            .chain(after.history.generated.iter())
                            .copied()
                            .collect::<BTreeSet<_>>()
                            != after.faces.values().map(|f| f.handle).collect()
                    {
                        return Err("feature worker returned an unrelated product".to_owned());
                    }
                    Ok(after.product())
                },
            )
            .map_err(|e| match e {
                Error::Cancelled => "cancelled, retained accepted geometry".to_owned(),
                Error::Adapter(reason) => reason,
                Error::TooManyFeatures => "feature limit".to_owned(),
            })?;
        self.accepted = product;
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::cad_history::{Match, trace};

    /// The native feature history of a bracket sketch rebuilds to the very volume the analytic
    /// bracket states. The analytic evaluator stays the independent reference: nothing here
    /// replaces it.
    #[test]
    fn the_native_feature_history_reproduces_the_analytic_bracket() {
        for (label, sketch) in [
            ("plain", BRACKET),
            ("rounded", Sketch { fillet: 4., ..BRACKET }),
            ("shelled", Sketch { shell: 2., ..BRACKET }),
        ] {
            let history = carrier(sketch).expect("a native feature history");
            let built = part::rebuild(&history).expect("the rebuilt part");
            let analytic = Build::first(sketch)
                .expect("the analytic bracket")
                .solid
                .exact_mm3;
            assert!(
                (built.solid.volume_mm3 - analytic).abs() <= 0.01,
                "{label}: {} mm³ against the analytic {analytic} mm³",
                built.solid.volume_mm3
            );
        }
        // A lofted section, and a section that is both rounded and shelled, have no native
        // feature yet: both are refused by name rather than rebuilt into a wrong volume.
        assert!(carrier(Sketch { top_scale: 1.1, ..BRACKET }).is_err());
        assert!(
            carrier(Sketch {
                fillet: 4.,
                shell: 2.,
                ..BRACKET
            })
            .is_err()
        );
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
