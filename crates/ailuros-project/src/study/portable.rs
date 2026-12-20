//! Small study records that can travel without the generated field.
//! The recipient still gets the real study and every pinned input. The operator
//! must select a particular completed result, never a wildcard of future runs.
pub(crate) mod attempt;
pub use attempt::{Attempt, supported};

use crate::{
    dependencies::privacy::public_text,
    session::{Edit, Session, Staged},
};
use lince_ailuros_package::Role;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const CHOICE: &str = "ailuros.study-retention/1";
const RECORD: &str = "ailuros.calculation/1";
const LIMIT: usize = 512 * 1024;
const SUFFIX: &str = ".retention.json";
type Members = BTreeMap<String, Staged>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Calculation {
    schema: String,
    pub platform: String,
    pub method: String,
    pub finished: bool,
    pub settings: Value,
    pub mesh: Value,
    pub boundaries: Value,
    pub loads: Value,
    pub contact: Value,
    pub time: Value,
    pub errors: Value,
}

impl Calculation {
    pub fn new(method: &str, finished: bool, details: Details) -> Self {
        let Details {
            settings,
            mesh,
            boundaries,
            loads,
            contact,
            time,
            errors,
        } = details;
        Self {
            schema: RECORD.into(),
            platform: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
            method: method.into(),
            finished,
            settings,
            mesh,
            boundaries,
            loads,
            contact,
            time,
            errors,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.schema != RECORD
            || self.platform.trim().is_empty()
            || self.method.trim().is_empty()
            || [
                &self.settings,
                &self.mesh,
                &self.boundaries,
                &self.loads,
                &self.contact,
                &self.time,
                &self.errors,
            ]
            .iter()
            .any(|v| v.is_null())
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > LIMIT
        {
            return Err("Review the study method, mesh, boundary conditions, loads, time and error information.".into());
        }
        Ok(())
    }
}
pub struct Details {
    pub settings: Value,
    pub mesh: Value,
    pub boundaries: Value,
    pub loads: Value,
    pub contact: Value,
    pub time: Value,
    pub errors: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identity {
    kind: String,
    id: String,
}
impl Identity {
    fn new(kind: &str, id: &str) -> Result<Self, String> {
        if !matches!(kind, "elastic" | "heat" | "motion" | "native")
            || id.is_empty()
            || id.len() > 96
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(
                "Choose a saved heat, elastic, motion or native experiment and its name.".into(),
            );
        }
        Ok(Self {
            kind: kind.into(),
            id: id.into(),
        })
    }
    fn prefix(&self) -> String {
        format!("experiments/{}.{}", self.kind, self.id)
    }
    fn recipe(&self) -> String {
        format!("{}.study.json", self.prefix())
    }
    fn result(&self) -> String {
        format!("{}.field.json", self.prefix())
    }
    fn choice(&self) -> String {
        format!("{}{SUFFIX}", self.prefix())
    }
}

#[derive(Deserialize)]
struct Recipe {
    schema: String,
    key: Identity,
    #[serde(rename = "data")]
    _data: serde::de::IgnoredAny,
}
#[derive(Deserialize)]
struct Header {
    schema: String,
    key: Identity,
    producer: String,
    inputs: BTreeMap<String, String>,
    calculation: Calculation,
    #[serde(rename = "data")]
    _data: serde::de::IgnoredAny,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    schema: String,
    key: Identity,
    pub omit: bool,
    pub output_sha256: String,
    /// Covers the producing tool, dependency declarations, model choices
    /// and the derivation of any upstream field.
    pub basis: String,
    pub bytes: u64,
    pub inputs: BTreeMap<String, String>,
    pub producer: String,
    pub calculation: Calculation,
}

fn lightweight<T: serde::de::DeserializeOwned>(b: &[u8]) -> Result<T, String> {
    if b.len() > LIMIT {
        return Err("Study retention record exceeds 512 KiB.".into());
    }
    serde_json::from_slice(b).map_err(|e| e.to_string())
}

impl Selection {
    pub fn matches_file(&self, f: &Staged) -> bool {
        f.role == Role::Derived
            && self.output_sha256 == f.digest
            && f.basis.as_ref() == Some(&self.basis)
    }

    /// Pin the study independently of the numerical output. A repeat
    /// may have different sample bytes while using exactly the same inputs.
    pub fn input_basis(&self, s: &Session) -> Result<String, String> {
        let inputs = self.inputs.keys().cloned().collect::<Vec<_>>();
        Session::field_basis(s.sources(), &self.key.result(), "", &self.producer, &inputs)
    }

    fn from_field(members: &Members, key: &Identity, omit: bool) -> Result<Self, String> {
        let path = key.result();
        let file = members
            .get(&path)
            .ok_or_else(|| format!("Run the saved study first · {path}"))?;
        if file.role != Role::Derived || file.bytes.len() > 32 * 1024 * 1024 {
            return Err(format!("Expected a generated field up to 32 MiB · {path}"));
        }
        let field: Header = serde_json::from_slice(&file.bytes)
            .map_err(|e| format!("Cannot read calculation for {path} · {e}"))?;
        if field.schema != "ailuros.field/1"
            || field.key != *key
            || file.producer.as_deref() != Some(field.producer.as_str())
            || !field.inputs.keys().eq(file.inputs.iter())
            || field.inputs.contains_key(&path)
        {
            return Err(format!("Check the inputs and producer of {path}."));
        }
        field.calculation.validate()?;
        Ok(Self {
            schema: CHOICE.into(),
            key: key.clone(),
            omit,
            output_sha256: file.digest.clone(),
            basis: file.basis.clone().ok_or("Missing study derivation")?,
            bytes: file.bytes.len() as u64,
            inputs: field.inputs,
            producer: field.producer,
            calculation: field.calculation,
        })
    }
    /// A choice belongs to the author's draft. The file named by it stays there.
    pub fn edit(s: &Session, kind: &str, id: &str, omit: bool) -> Result<Edit, String> {
        let key = Identity::new(kind, id)?;
        let path = key.choice();
        if let Some(old) = s.sources().get(&path) {
            Self::read(&path, old)?;
        }
        let next = Self::from_field(s.sources(), &key, omit)?;
        if omit {
            Attempt::check(s, kind, id)?;
            s.require_current(&key.result())?;
            next.reproducible(s.sources())?;
            next.leaf(s, s.sources())?;
        }
        let bytes = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        if bytes.len() > LIMIT {
            return Err("Shorten the calculation record first.".into());
        }
        Ok(Edit::Source { path, bytes })
    }

    fn read(path: &str, f: &Staged) -> Result<Self, String> {
        if f.role != Role::Source {
            return Err(format!("The author must choose study retention · {path}"));
        }
        Self::decode(path, &f.bytes)
    }
    fn decode(path: &str, bytes: &[u8]) -> Result<Self, String> {
        let selection: Self = lightweight(bytes)?;
        let key = Identity::new(&selection.key.kind, &selection.key.id)?;
        if selection.schema != CHOICE
            || path != key.choice()
            || selection.bytes == 0
            || !lince_ailuros_package::manifest::is_digest(&selection.basis)
            || !lince_ailuros_package::manifest::is_digest(&selection.output_sha256)
            || selection.producer.trim().is_empty()
            || !public_text(&selection.producer)
            || !selection.inputs.contains_key(&key.recipe())
        {
            return Err(format!("Review study retention at {path}."));
        }
        selection.calculation.validate()?;
        Ok(selection)
    }
    pub fn saved(s: &Session, kind: &str, id: &str) -> Result<Option<Self>, String> {
        let path = Identity::new(kind, id)?.choice();
        s.sources()
            .get(&path)
            .map(|f| Self::read(&path, f))
            .transpose()
    }
    pub fn current(s: &Session, kind: &str, id: &str) -> Result<Self, String> {
        let key = Identity::new(kind, id)?;
        s.require_current(&key.result())?;
        let selected = Self::from_field(s.sources(), &key, false)?;
        selected.inputs_present(s.sources())?;
        Ok(selected)
    }
    fn inputs_present(&self, members: &Members) -> Result<(), String> {
        for (path, hash) in &self.inputs {
            if !public_text(path) || members.get(path).is_none_or(|m| m.digest != *hash) {
                return Err(format!(
                    "Restore or recompute the changed or missing study input {path}."
                ));
            }
        }
        let path = self.key.recipe();
        let input = members
            .get(&path)
            .ok_or_else(|| format!("Missing recipe {path}"))?;
        let recipe: Recipe = serde_json::from_slice(&input.bytes).map_err(|e| e.to_string())?;
        if recipe.key != self.key
            || recipe.schema != "ailuros.study/1"
            || input.role != Role::Source
        {
            return Err(format!("Review the identity of {path}."));
        }
        Ok(())
    }
    fn reproducible(&self, members: &Members) -> Result<(), String> {
        if !self.calculation.finished {
            return Err("Keep the original result of an incomplete or non-repeatable run.".into());
        }
        self.inputs_present(members)?;
        let inputs = self.inputs.keys().cloned().collect::<Vec<_>>();
        let basis = Session::field_basis(
            members,
            &self.key.result(),
            &self.output_sha256,
            &self.producer,
            &inputs,
        )?;
        if basis != self.basis {
            return Err(format!(
                "Review the inputs, model and producing tool of {} before repeating it.",
                self.key.result()
            ));
        }
        if members.contains_key(&self.key.result())
            && Self::from_field(members, &self.key, self.omit)? != *self
        {
            return Err(format!(
                "The result changed. Review retention for {} again.",
                self.key.result()
            ));
        }
        Ok(())
    }
    fn leaf(&self, s: &Session, members: &Members) -> Result<(), String> {
        let out = self.key.result();
        if let Some((p, _)) = members.iter().find(|(_, m)| m.inputs.contains(&out)) {
            return Err(format!("Keep {out}. The saved output {p} uses it."));
        }
        for item in s.review().items() {
            if s.review()
                .decision(item)
                .is_some_and(|d| d.evidence.iter().any(|r| r.path() == Some(out.as_str())))
            {
                return Err(format!("Keep {out}. It is cited in the review of {item}."));
            }
        }
        Ok(())
    }
    pub fn omitted(&self, s: &Session) -> Result<bool, String> {
        if !self.omit || s.bytes_of(&self.key.result()).is_some() {
            return Ok(false);
        }
        Attempt::check(s, &self.key.kind, &self.key.id)?;
        for path in self.inputs.keys() {
            s.require_current(path)?;
        }
        self.reproducible(s.sources())?;
        Ok(true)
    }
}

pub(crate) fn validate(path: &str, bytes: &[u8]) -> Result<(), String> {
    Selection::decode(path, bytes).map(|_| ())
}

/// Resolve all omissions against the final permitted input set before changing it.
pub(crate) fn thin(s: &Session, members: &mut Members) -> Result<BTreeSet<String>, String> {
    attempt::check_projection(s, members)?;
    let mut drop = BTreeSet::new();
    for (path, file) in members
        .iter()
        .filter(|(p, _)| p.starts_with("experiments/") && p.ends_with(SUFFIX))
    {
        let selected = Selection::read(path, file)?;
        if selected.omit {
            Attempt::check(s, &selected.key.kind, &selected.key.id)?;
            if s.sources().contains_key(&selected.key.result()) {
                s.require_current(&selected.key.result())?;
            }
            selected.reproducible(members)?;
            selected.leaf(s, members)?;
            drop.insert(selected.key.result());
        }
    }
    for output in &drop {
        members.remove(output);
    }
    Ok(drop)
}
