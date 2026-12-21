//! Project studies. Recipes are edits. A field retains its exact read set even
//! after saving, reopening, or deriving another study from its samples.
pub(crate) mod export;
pub(crate) mod forms;
pub(crate) mod jobs;
pub(crate) mod records;
pub(crate) mod portable;
pub(crate) mod origins;
pub(crate) mod measurement;
use lince_ailuros_project::study::portable::{Attempt, Calculation, Selection, supported};
use lince_ailuros_project::session::{Edit, Session};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet};

const RECIPE: &str = "ailuros.study/1";
const RESULT: &str = "ailuros.field/1";
const MAX_BYTES: usize = 32 * 1024 * 1024;

pub(crate) fn name(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(format!(
            "Give {id:?} a name of 1–96 letters, digits, hyphens or underscores"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Key {
    pub kind: String,
    pub id: String,
}

impl Key {
    pub fn new(kind: &str, id: &str) -> Result<Self, String> {
        name(kind)?;
        name(id)?;
        Ok(Self {
            kind: kind.into(),
            id: id.into(),
        })
    }
    pub fn path(&self) -> String {
        if self.kind == "coupled" {
            return format!("experiments/{}.coupled.json", self.id);
        }
        format!("experiments/{}.{}.study.json", self.kind, self.id)
    }
    pub fn output(&self) -> String {
        format!("experiments/{}.{}.field.json", self.kind, self.id)
    }
    pub fn edit<T: Serialize>(&self, data: &T) -> Result<Edit, String> {
        Ok(Edit::Source {
            path: self.path(),
            bytes: serde_json::to_vec_pretty(&Recipe {
                schema: RECIPE.into(),
                key: self.clone(),
                data,
            })
            .map_err(|e| e.to_string())?,
        })
    }
    pub fn read<T: DeserializeOwned>(&self, s: &Session) -> Result<T, String> {
        let path = self.path();
        let bytes = s
            .bytes_of(&path)
            .ok_or_else(|| format!("Save the {} study named ‘{}’ before continuing.", self.kind, self.id))?;
        let doc: Recipe<T> = decode(bytes)?;
        if doc.schema != RECIPE || doc.key != *self {
            return Err(format!("Review the recipe identity in {path}"));
        }
        Ok(doc.data)
    }
    pub fn result<T: DeserializeOwned>(&self, s: &Session) -> Result<Field<T>, String> {
        Attempt::check(s, &self.kind,&self.id)?;
        let field = self.historical(s)?;
        s.require_current(&self.output())?;
        field.inputs.ensure(s)?;
        Ok(field)
    }
    /// Historical results may be displayed or checked for a replay key match.
    /// They cannot supply loads to another study without checking the read set.
    pub fn historical<T: DeserializeOwned>(&self, s: &Session) -> Result<Field<T>, String> {
        let path = self.output();
        if s.bytes_of(&path).is_none()
            && let Ok(Some(saved)) = Selection::saved(s, &self.kind, &self.id)
            && saved.omitted(s)?
        {
            return Err(format!("Result omitted · {} bytes · repeat {} {} from its saved inputs.", saved.bytes, self.kind, self.id));
        }
        let source = s
            .sources()
            .get(&path)
            .ok_or_else(|| format!("Run the {} study named ‘{}’ to see its result.", self.kind, self.id))?;
        let field: Field<T> = decode(&source.bytes)?;
        if field.schema != RESULT
            || field.key != *self
            || source.inputs != field.inputs.paths()
            || source.producer.as_deref() != Some(field.producer.as_str())
            || !field.inputs.0.contains_key(&self.path())
        {
            return Err(format!("Review the producer and input list of {path}"));
        }
        if let Some(calculation) = &field.calculation {
            calculation.validate()?;
        }
        validate_points(&field.points)?;
        Ok(field)
    }
    pub fn inputs(
        &self,
        s: &Session,
        other: impl IntoIterator<Item = String>,
    ) -> Result<Inputs, String> {
        let mut read = Inputs::default();
        read.add(s, &self.path())?;
        for path in other {
            read.add(s, &path)?;
        }
        if read.0.contains_key(&self.output()) {
            return Err("A study cannot take its own output as input".into());
        }
        Ok(read)
    }
    pub fn produce<T: Serialize>(
        &self,
        inputs: Inputs,
        producer: &str,
        data: T,
        points: Vec<Point>,
    ) -> Result<Generated, String> {
        self.generate(inputs, producer, data, points, None)
    }

    pub fn computed<T: Serialize>(
        &self, inputs: Inputs, producer: &str, data: T, points: Vec<Point>, calculation: Calculation,
    ) -> Result<Generated, String> {
        calculation.validate()?;
        self.generate(inputs, producer, data, points, Some(calculation))
    }

    fn generate<T: Serialize>(
        &self, inputs: Inputs, producer: &str, data: T, points: Vec<Point>, calculation: Option<Calculation>,
    ) -> Result<Generated, String> {
        validate_points(&points)?;
        let field = Field {
            calculation,
            schema: RESULT.into(),
            key: self.clone(),
            producer: producer.into(),
            inputs: inputs.clone(),
            data,
            points,
        };
        let bytes = serde_json::to_vec(&field).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err(
                "Study field exceeds 32 MiB. Shorten the trace or reduce refinement".into(),
            );
        }
        Ok(Generated {
            files: vec![],
            path: self.output(),
            inputs,
            bytes,
            producer: producer.into(),
        })
    }
}

pub(crate) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > MAX_BYTES {
        return Err("Study exceeds the 32 MiB reader budget".into());
    }
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recipe<T> {
    schema: String,
    key: Key,
    data: T,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub(crate) struct Inputs(pub BTreeMap<String, String>);

impl Inputs {
    pub fn add(&mut self, s: &Session, path: &str) -> Result<(), String> {
        let source = s.require_current(path)?;
        if let Some(previous) = self.0.insert(path.into(), source.digest.clone())
            && previous != source.digest
        {
            return Err(format!("The input {path} has changed"));
        }
        Ok(())
    }
    pub fn paths(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
    pub fn ensure(&self, s: &Session) -> Result<(), String> {
        for (path, hash) in &self.0 {
            if s.require_current(path).map(|v| &v.digest).ok() != Some(hash) {
                return Err(format!(
                    "Stale result · {path} changed. Recompute its study."
                ));
            }
            if path.ends_with(".kicad_pcb") {
                let file = lince_ecad::kicad::board::BoardFile::parse(path, &s.sources()[path].bytes)?;
                lince_ecad::kicad::finished::current(&file)?;
            }
        }
        Ok(())
    }
    pub fn include(&mut self, other: &Self) -> Result<(), String> {
        for (path, digest) in &other.0 {
            if let Some(d) = self.0.insert(path.clone(), digest.clone())
                && d != *digest
            {
                return Err(format!("Inputs disagree about {path}"));
            }
        }
        Ok(())
    }
}

/// An instantaneous load at a site, in occurrence-local coordinates. Positions
/// include the part datum translation. Moment is about this point, not the world
/// origin. Loss is dissipated power alone. None means unobserved, never zero.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Point {
    pub site: String,
    pub occurrence: String,
    pub at_ns: u64,
    pub at_mm: [f64; 3],
    pub force_n: Option<[f64; 3]>,
    pub moment_nm: Option<[f64; 3]>,
    pub loss_w: Option<f64>,
}

fn validate_points(points: &[Point]) -> Result<(), String> {
    if points.len() > 100_000 {
        return Err("Keep at most 100000 location samples".into());
    }
    let mut seen = BTreeSet::new();
    for p in points {
        name(&p.site)?;
        if p.occurrence.trim().is_empty()
            || p.force_n.is_none() && p.loss_w.is_none()
            || p.moment_nm.is_some() && p.force_n.is_none()
            || p.at_mm
                .into_iter()
                .chain(p.force_n.into_iter().flatten())
                .chain(p.moment_nm.into_iter().flatten())
                .any(|v| !v.is_finite())
            || p.loss_w.is_some_and(|w| !w.is_finite() || w < 0.)
            || !seen.insert((&p.site, p.at_ns))
        {
            return Err(format!(
                "Invalid or duplicate sample at {} · {} ns",
                p.site, p.at_ns
            ));
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Field<T> {
    schema: String,
    pub key: Key,
    pub producer: String,
    pub inputs: Inputs,
    pub data: T,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calculation: Option<Calculation>,
    pub points: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pick {
    pub key: Key,
    pub site: String,
    pub at_ns: u64,
}
impl Pick {
    pub fn parse(text: &str) -> Result<Self, String> {
        let words: Vec<_> = text.split_whitespace().collect();
        let [kind, id, site, time] = words.as_slice() else {
            return Err("Use study-kind name site time-ns".into());
        };
        name(site)?;
        Ok(Self {
            key: Key::new(kind, id)?,
            site: (*site).into(),
            at_ns: time.parse().map_err(|_| "Give whole nanoseconds")?,
        })
    }
    pub fn text(&self) -> String {
        format!(
            "{} {} {} {}",
            self.key.kind, self.key.id, self.site, self.at_ns
        )
    }
    pub fn resolve(&self, s: &Session, read: &mut Inputs) -> Result<Point, String> {
        name(&self.key.kind)?;
        name(&self.key.id)?;
        let field = self.key.result::<serde::de::IgnoredAny>(s)?;
        read.include(&field.inputs)?;
        read.add(s, &self.key.output())?;
        field
            .points
            .into_iter()
            .find(|p| p.site == self.site && p.at_ns == self.at_ns)
            .ok_or_else(|| format!("No location sample at {}", self.text()))
    }
}

pub(crate) struct Generated {
    pub files: Vec<(String, Vec<u8>)>,
    pub path: String,
    pub inputs: Inputs,
    pub producer: String,
    pub bytes: Vec<u8>,
}

impl Generated {
    pub fn stage(self, s: &mut Session) -> Result<(), String> {
        self.inputs.ensure(s)?;
        if self.inputs.0.contains_key(&self.path) {
            return Err("Study would depend on itself".into());
        }
        if self.producer == "isolated-controller/1" {
            let id=self.path.strip_prefix("evidence/controller/").and_then(|p|p.strip_suffix(".json"))
                .ok_or("Choose a controller capture path.")?;
            name(id)?;
            if self.bytes.len()>MAX_BYTES || s.bytes_of(&self.path).is_some(){
                return Err("Keep captures under 32 MiB and use an unused name.".into())
            }
            return s.stage_source(&self.path,self.bytes,lince_ailuros_package::Role::Evidence)
                .map_err(|e|e.to_string());
        }
        let mut paths = std::collections::BTreeSet::new();
        for path in self.files.iter().map(|(p,_)|p).chain([&self.path]) {
            if !paths.insert(path) || self.inputs.0.contains_key(path)
                || s.sources().get(path).is_some_and(|v| v.role != lince_ailuros_package::Role::Derived)
            {
                return Err(format!("Choose a separate derived output for {path}."));
            }
        }
        for (path, bytes) in self.files {
            s.stage_derived(&path, bytes, self.inputs.paths(), self.producer.clone())
                .map_err(|e| e.to_string())?;
        }
        s.stage_derived(&self.path, self.bytes, self.inputs.paths(), self.producer)
            .map_err(|e| e.to_string())
    }
}
