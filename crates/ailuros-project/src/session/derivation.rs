//! A generated member belongs to one input graph, not just a list of names.
//! Compute a bottom-up identity once when the field lands (or when opening an
//! immutable snapshot), then compare that identity on edits. Never rebuild the
//! *saved* identity from an edited draft.
use super::{
    ContentHasher, Edit, Error, ObjectKey, ObjectRef, RevisionId, Role, Session, Staged, sha256_hex,
};
use lince_ailuros_package::{Inventory, PackagePath};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Members = BTreeMap<String, Staged>;
const DOMAIN: &str = "ailuros derived input graph/1";
pub(super) const TOOLS: &str = "experiments/producing-tools.json";
pub(crate) const SCHEMA: &str = "ailuros.producing-tools/1";
use crate::sources::MODEL_SELECTIONS_PATH as MODELS;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tools {
    schema: String,
    selected: BTreeMap<String, String>,
}
fn valid_tool(t: &str) -> bool {
    !t.trim().is_empty() && t.len() <= 512 && crate::dependencies::privacy::public_text(t)
}
fn tools(members: &Members) -> Result<Tools, String> {
    let Some(member) = members.get(TOOLS) else {
        return Ok(Tools {
            schema: SCHEMA.into(),
            selected: BTreeMap::new(),
        });
    };
    let set: Tools = serde_json::from_slice(&member.bytes).map_err(|e| e.to_string())?;
    if set.schema != SCHEMA
        || member.role != Role::Source
        || set
            .selected
            .iter()
            .any(|(path, tool)| PackagePath::read(path).is_err() || !valid_tool(tool))
    {
        return Err("Review the selected producers in experiments/producing-tools.json.".into());
    }
    Ok(set)
}

/// A digest owner matters to the files that read its payload. A model pin
/// matters to the selected file and the bindings that resolve it. Unrelated
/// changes (a plate cut-out in an ideal circuit study) are deliberately absent.
struct Context {
    dependencies: BTreeMap<String, Vec<String>>,
    tools: Result<Tools, String>,
    selections: BTreeMap<String, Vec<String>>,
    // A model plus one or more explicit terminal bindings is a study
    // of those occurrences. A model alone follows every use of the file.
    bound: BTreeMap<String, Vec<String>>,
}
impl Context {
    fn of(m: &Members) -> Self {
        let mut ctx = Self {
            dependencies: BTreeMap::new(),
            tools: tools(m),
            selections: BTreeMap::new(),
            bound: BTreeMap::new(),
        };
        for (path, file) in m {
            if path.starts_with("requirements/")
                && path.ends_with("dependencies.json")
                && let Ok(inv) = Inventory::from_json(&file.bytes)
            {
                for item in inv.items {
                    let identity = crate::dependencies::declaration_pin(&item);
                    if let Some(hash) = item.sha256 {
                        ctx.dependencies
                            .entry(hash)
                            .or_default()
                            .push(identity.clone());
                    }
                    if matches!(item.kind.as_str(), "external-tool" | "tool-binary") {
                        ctx.dependencies
                            .entry(format!("tool:{}", item.id))
                            .or_default()
                            .push(identity);
                    }
                }
            }
        }
        for pins in ctx.dependencies.values_mut() {
            pins.sort();
        }
        let mut pins = BTreeMap::new();
        let mut unreadable = None;
        if let Some(member) = m.get(MODELS) {
            match crate::sources::read_model_selections(&member.bytes) {
                Ok(all) => {
                    for selector in all {
                        let bytes = serde_json::to_vec(&selector).expect("typed model selection");
                        let pin = sha256_hex(&bytes);
                        pins.insert(selector.occurrence, pin.clone());
                        ctx.selections.entry(selector.file).or_default().push(pin);
                    }
                    for group in ctx.selections.values_mut() {
                        group.sort();
                    }
                }
                Err(_) => unreadable = Some(member.digest.clone()),
            }
        }
        for (path, file) in m.iter().filter(|(p, _)| {
            p.as_str() == crate::bindings::ONE_PATH || p.starts_with(crate::bindings::DIR_PATH)
        }) {
            if let Ok(binding) = crate::bindings::Binding::read(&file.bytes) {
                let pin = pins.get(&binding.occurrence).or(unreadable.as_ref());
                ctx.bound.insert(path.clone(), pin.cloned().into_iter().collect());
            }
        }
        ctx
    }
    fn basis(&self, members: &Members, path: &str, file: &Staged) -> Result<String, String> {
        let producer = file
            .producer
            .as_deref()
            .filter(|v| !v.trim().is_empty())
            .ok_or("missing producing tool")?;
        self.pin(members, path, &file.digest, producer, &file.inputs)
    }
    fn pin(
        &self,
        members: &Members,
        path: &str,
        digest: &str,
        producer: &str,
        inputs: &[String],
    ) -> Result<String, String> {
        let selected = &self.tools.as_ref().map_err(|e| e.to_owned())?.selected;
        if let Some(wanted) = selected.get(path)
            && wanted != producer
        {
            return Err(format!("producer changed from {producer} to {wanted}"));
        }
        let mut h = ContentHasher::new(DOMAIN);
        h.str(path)
            .str(digest)
            .str(producer)
            .u64(inputs.len() as u64);
        let tool = producer.split_whitespace().next().unwrap_or_default();
        let pins = self
            .dependencies
            .get(&format!("tool:{tool}"))
            .map(Vec::as_slice)
            .unwrap_or_default();
        h.u64(pins.len() as u64);
        for pin in pins {
            h.str(pin);
        }
        let mut seen = BTreeSet::new();
        if inputs.is_empty() {
            return Err("missing derivation inputs".into());
        }
        let scoped = inputs.iter().any(|path| self.bound.contains_key(path));
        for input in inputs {
            if input == path || !seen.insert(input) {
                return Err(format!("self-reference or duplicate input {input}"));
            }
            let src = members
                .get(input)
                .ok_or_else(|| format!("missing input {input}"))?;
            h.str(input).str(src.role.as_str()).str(&src.digest);
            if src.role == Role::Derived {
                h.str(
                    src.basis
                        .as_deref()
                        .ok_or_else(|| format!("unverified input {input}"))?,
                );
            }
            for pins in [
                self.dependencies.get(&src.digest),
                if scoped { self.bound.get(input) } else { self.selections.get(input) },
            ] {
                let pins = pins.map(Vec::as_slice).unwrap_or_default();
                h.u64(pins.len() as u64);
                for pin in pins {
                    h.str(pin);
                }
            }
        }
        Ok(h.finish().to_hex())
    }
}

#[derive(Deserialize)]
struct Field {
    schema: String,
    producer: String,
    inputs: BTreeMap<String, String>,
    #[serde(rename = "data")]
    _data: serde::de::IgnoredAny,
}
fn embedded(path: &str, file: &Staged, members: &Members) -> Result<(), String> {
    if !path.starts_with("experiments/") || !path.ends_with(".field.json") {
        return Ok(());
    }
    // Preserve unknown field versions for inspection, never reinterpret their contents.
    #[derive(Deserialize)]
    struct Version {
        schema: String,
    }
    let version: Version = serde_json::from_slice(&file.bytes).map_err(|e| e.to_string())?;
    if version.schema != "ailuros.field/1" {
        return Ok(());
    }
    let v: Field = serde_json::from_slice(&file.bytes).map_err(|e| e.to_string())?;
    if v.schema != version.schema
        || file.producer.as_deref() != Some(v.producer.as_str())
        || !file.inputs.iter().eq(v.inputs.keys())
    {
        return Err("embedded producer or input list differs from the manifest".into());
    }
    for (key, digest) in v.inputs {
        if members.get(&key).is_none_or(|m| m.digest != digest) {
            return Err(format!(
                "embedded digest disagrees with {key} in this revision"
            ));
        }
    }
    Ok(())
}

fn dependents(m: &Members) -> BTreeMap<String, Vec<String>> {
    let mut reverse = BTreeMap::<String, Vec<String>>::new();
    for (p, f) in m {
        for input in &f.inputs {
            reverse.entry(input.clone()).or_default().push(p.clone());
        }
    }
    reverse
}
/// Called only on a complete immutable snapshot. The manifest has already
/// been checked for unique names, cycles and member digests.
pub(super) fn restore(members: &mut Members) -> Result<(), Error> {
    let ctx = Context::of(members);
    let mut reverse = dependents(members);
    let mut waiting = BTreeMap::new();
    let mut ready = VecDeque::new();
    for (path, f) in members.iter() {
        if f.role == Role::Derived {
            waiting.insert(path.clone(), f.inputs.len());
        } else {
            ready.push_back(path.clone());
        }
    }
    while let Some(next) = ready.pop_front() {
        for out in reverse.remove(&next).into_iter().flatten() {
            let left = waiting
                .get_mut(&out)
                .ok_or_else(|| Error::Refused(format!("Unexpected input of {out}")))?;
            *left = left.saturating_sub(1);
            if *left != 0 {
                continue;
            }
            waiting.remove(&out);
            let f = &members[&out];
            let pin = embedded(&out, f, members)
                .and_then(|()| ctx.basis(members, &out, f))
                .map_err(|e| Error::Refused(format!("{out} · {e}")))?;
            members.get_mut(&out).expect("declared output").basis = Some(pin);
            ready.push_back(out);
        }
    }
    if let Some((path, _)) = waiting.first_key_value() {
        return Err(Error::Refused(format!("Missing or cyclic input of {path}")));
    }
    Ok(())
}

/// The value of every incoming edge includes its parent's producer and basis.
/// Propagate a mismatch even when the stale parent still has its old bytes.
pub(super) fn stale(members: &Members) -> BTreeMap<String, String> {
    let mut changed = BTreeMap::new();
    if !members.values().any(|m| m.role == Role::Derived) {
        return changed;
    }
    let ctx = Context::of(members);
    for (path, file) in members.iter().filter(|(_, f)| f.role == Role::Derived) {
        let reason = match ctx.basis(members, path, file) {
            Ok(pin) if file.basis.as_deref() == Some(pin.as_str()) => continue,
            Ok(_) => "input bytes, dependency or selected model changed".into(),
            Err(e) => e,
        };
        changed.insert(path.clone(), reason);
    }
    if !changed.is_empty() {
        let mut reverse = dependents(members);
        let mut work = changed.keys().cloned().collect::<Vec<_>>();
        while let Some(key) = work.pop() {
            for path in reverse.remove(&key).into_iter().flatten() {
                if !changed.contains_key(&path) {
                    changed.insert(path.clone(), format!("needs a current {key}"));
                    work.push(path);
                }
            }
        }
    }
    changed
}

impl Session {
    /// Verify a compact field receipt without manufacturing a result or
    /// requiring the optional large file in a recipient archive.
    pub(crate) fn field_basis(
        members: &Members,
        path: &str,
        digest: &str,
        producer: &str,
        inputs: &[String],
    ) -> Result<String, String> {
        Context::of(members).pin(members, path, digest, producer, inputs)
    }

    /// Paths that cannot travel in a new revision, and the first reason for each.
    pub fn stale_derivations(&self) -> BTreeMap<String, String> {
        stale(&self.staged)
    }

    /// Compare the exact bytes the model writer would stage, including
    /// transitive consumers. The review issues no reusable edit token.
    pub fn model_impact(
        &self,
        selection: &crate::sources::ModelSelection,
    ) -> Result<(Vec<String>, Vec<ObjectRef>), Error> {
        let edit = Edit::Model {
            occurrence: selection.occurrence.clone(),
            selection: selection.clone(),
        };
        let mut next = self.staged.clone();
        next.extend(self.compose(&edit)?);
        let before = self.stale_derivations();
        let generated = stale(&next)
            .into_keys()
            .filter(|p| !before.contains_key(p))
            .collect();
        let old = self.stale_results().into_iter().collect::<BTreeSet<_>>();
        let affected = self.stale_in(&next)
            .into_iter()
            .filter(|target| !old.contains(target))
            .collect();
        Ok((generated, affected))
    }

    /// Missing and stale inputs are not interchangeable with a genuine empty result.
    pub fn require_current(&self, path: &str) -> Result<&Staged, String> {
        let file = self
            .staged
            .get(path)
            .ok_or_else(|| format!("Missing input {path}"))?;
        if file.role == Role::Derived
            && let Some(why) = self.stale_derivations().get(path)
        {
            return Err(format!(
                "Stale result · {path} · {why}. Recompute its study."
            ));
        }
        Ok(file)
    }

    /// The selection changes the producer expected for subsequent revisions.
    /// Offering a different tool on a second installation is not such a change.
    pub fn choose_producer(&self, path: &str, producer: Option<&str>) -> Result<Edit, String> {
        let mut set = tools(&self.staged)?;
        if let Some(tool) = producer {
            self.require_derived_path(path)?;
            if !valid_tool(tool) || !crate::dependencies::privacy::public_text(path) {
                return Err(
                    "Give a public tool identifier and version, with no local settings.".into(),
                );
            }
            set.selected.insert(path.into(), tool.into());
        } else if set.selected.remove(path).is_none() {
            return Err(format!("No producer choice to clear for {path}."));
        }
        Ok(Edit::Source {
            path: TOOLS.into(),
            bytes: serde_json::to_vec_pretty(&set).map_err(|e| e.to_string())?,
        })
    }

    fn require_derived_path(&self, path: &str) -> Result<(), String> {
        if !self
            .staged
            .get(path)
            .is_some_and(|f| f.role == Role::Derived)
        {
            return Err(format!("Select a generated member · {path}"));
        }
        Ok(())
    }

    pub fn selected_producers(&self) -> Result<BTreeMap<String, String>, String> {
        Ok(tools(&self.staged)?.selected)
    }

    pub(super) fn pin_result(&self, path: &str, mut output: Staged) -> Result<Staged, Error> {
        let ctx = Context::of(&self.staged);
        let build = || -> Result<String, String> {
            let mut visited = BTreeSet::new();
            let mut todo: Vec<&str> = output.inputs.iter().map(String::as_str).collect();
            while let Some(input) = todo.pop() {
                if input == path {
                    return Err(format!("would form a cycle through {input}"));
                }
                if !visited.insert(input) {
                    continue;
                }
                let file = self
                    .staged
                    .get(input)
                    .ok_or_else(|| format!("missing input {input}"))?;
                if file.role == Role::Derived {
                    let now = ctx.basis(&self.staged, input, file)?;
                    if file.basis.as_deref() != Some(now.as_str()) {
                        return Err(format!("repeat stale input {input} before using it"));
                    }
                    todo.extend(file.inputs.iter().map(String::as_str));
                }
            }
            embedded(path, &output, &self.staged)?;
            ctx.basis(&self.staged, path, &output)
        };
        output.basis =
            Some(build().map_err(|e| Error::Refused(format!("Cannot stage {path} · {e}")))?);
        Ok(output)
    }

    pub(super) fn publishable_members(&self) -> Members {
        let ignore = self.stale_derivations();
        self.staged
            .iter()
            .filter(|(p, _)| !ignore.contains_key(*p))
            .map(|(p, f)| (p.clone(), f.clone()))
            .collect()
    }

    /// Used across a computation boundary. The read set still carries the
    /// actual SHA-256 bytes as required by the project format.
    pub fn derived_versions(&self) -> BTreeMap<String,String> {
        self.staged.iter().filter_map(|(p,f)|Some((p.clone(),f.basis.clone()?))).collect()
    }

    pub(super) fn frozen_versions(&self, read: &BTreeMap<String,String>) -> BTreeMap<String,String> {
        read.keys().filter_map(|p| Some((p.clone(),self.staged.get(p)?.basis.clone()?))).collect()
    }

    pub(super) fn stale_targets(&self, members: &Members) -> BTreeSet<ObjectRef> {
        let invalid = stale(members);
        self.tracked
            .iter()
            .filter(|(target, t)| {
                matches!(&target.key,ObjectKey::Experiment{id} if invalid.contains_key(id))
                    || t.read.keys().any(|p| invalid.contains_key(p) ||
                        t.derived.get(p) != members.get(p).and_then(|m|m.basis.as_ref()))
            })
            .map(|(id, _)| id.clone())
            .collect()
    }
    /// Identify this build's own content label, distinct from other version-one
    /// writers' named revisions. Original labels are preserved on a no-op save.
    pub(super) fn verify_revision(&self, revision: &RevisionId) -> Result<(), Error> {
        if revision.0.starts_with("rev1-")
            && &super::revision_of(self.project(), self.entry(), &self.staged) != revision
        {
            return Err(Error::Refused(format!(
                "Revision {revision} does not match its members, roles, inputs and producers."
            )));
        }
        Ok(())
    }
}
