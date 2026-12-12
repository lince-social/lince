//! Feature products for the bounded bracket adapter. Record each patch at
//! the instant its facets are generated. Neither facet labels nor proximity
//! participate in reference resolution.
use super::{Sketch, Solid, TOL_MM};
use lince_worker::{Cancel, Launcher};
use lince_world::cad_history::{Cache, Error, Face, Key, Product};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    sync::Arc,
};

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
}
#[derive(Serialize, Deserialize)]
pub struct Surface {
    pub handle: Face,
    pub facets: Range<usize>,
}
#[derive(Default, Serialize, Deserialize)]
pub struct History {
    pub generated: BTreeSet<Face>,
    pub modified: BTreeMap<Face, BTreeSet<Face>>,
    pub deleted: BTreeSet<Face>,
    pub map: BTreeMap<Face, BTreeSet<Face>>,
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
        for (&source, targets) in &history.map {
            if targets.is_empty() {
                history.deleted.insert(source);
            } else {
                history.modified.insert(source, targets.clone());
            }
        }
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
                    let answer = super::kernels::dispatch(launcher, METHOD, &input, op, cancel)?;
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
