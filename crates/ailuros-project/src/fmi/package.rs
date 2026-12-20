//! A comparison names the full archive regardless of where the executable
//! bytes live. Inclusion requires a separate decision at this exact digest.
use super::{Fmu, FmuKind, ReadLimits, inventory_item, read_fmu};
use crate::{
    Error, ProjectId,
    dependencies::{Change, Use},
    objects::{ObjectKey, ObjectRef, Resolved},
    session::{Edit, Session, Staged, sha256_hex},
    sources::{Family, SourceHandler, Support},
};
use lince_ailuros_package::{Inventory, Role, dependencies::Item};
use std::collections::BTreeMap;

const INVENTORY: &str = "requirements/dependencies.json";

pub fn id(hash: &str) -> String {
    format!("fmu-{hash}")
}
pub fn path(hash: &str) -> String {
    format!("experiments/fmu/{hash}.fmu")
}

fn digest(model: &Fmu) -> Result<&str, String> {
    model
        .provenance
        .sha256
        .as_deref()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        .ok_or_else(|| "Read the complete FMU archive before connecting its ports".into())
}

fn inventory_path(s: &Session) -> &str {
    s.sources()
        .keys()
        .find(|p| p.starts_with("requirements/") && p.ends_with("dependencies.json"))
        .map_or(INVENTORY, String::as_str)
}

fn entry(bytes: Option<&[u8]>, hash: &str) -> Result<Option<Item>, String> {
    let Some(bytes) = bytes else { return Ok(None) };
    let inventory = Inventory::from_json(bytes).map_err(|e| e.to_string())?;
    let wanted = id(hash);
    let found = inventory.items.into_iter().find(|i| i.id == wanted);
    if let Some(i) = &found
        && (i.kind != FmuKind::CoSimulation.id() || i.sha256.as_deref() != Some(hash))
    {
        return Err(format!(
            "Inventory identity {wanted} is already used by a different dependency"
        ));
    }
    Ok(found)
}

fn current(s: &Session, hash: &str) -> Result<Option<Item>, String> {
    entry(s.bytes_of(inventory_path(s)), hash)
}

fn operation(experiment: &str) -> String {
    format!("repeat FMI comparison {experiment}")
}

/// Create the excluded model declaration with the port map. Reconnecting
/// another experiment to the same bytes preserves the review and its uses.
pub fn register(s: &Session, model: &Fmu, experiment: &str) -> Result<Option<Edit>, String> {
    let hash = digest(model)?;
    if model.kind != FmuKind::CoSimulation || !model.runnable() {
        return Err("Select a supported Co-Simulation interface".into());
    }
    let existing = current(s, hash)?;
    let mut item=existing.clone().unwrap_or_else(|| {
        let mut i=inventory_item(model);
        i.included=false;
        i.affects.clear();
        i.origin=format!("{} · modelDescription.xml · {}",model.id, model.provenance.model_identifier);
        i.reason=Some("External model identified by the SHA-256 of the original FMU. Review local use and inclusion separately.".into());
        i
    });
    if item.revision != model.revision {
        return Err(format!("Review the inventory revision of {}", item.id));
    }
    let op = operation(experiment);
    if !item.affects.contains(&op) {
        item.affects.push(op);
        item.affects.sort();
    }
    if existing.as_ref() == Some(&item) {
        return Ok(None);
    }
    Ok(Some(Edit::Dependency(Change::Add(Box::new(item)))))
}

/// This only checks identity and prior refusals. The operator still has
/// to authorize each worker launch, including after a reopen.
pub fn check_run(s: &Session, model: &Fmu, experiment: &str) -> Result<(), String> {
    let hash = digest(model)?;
    let item = current(s, hash)?.ok_or("Connect external ports to register this FMU")?;
    if item.revision != model.revision || !item.affects.contains(&operation(experiment)) {
        return Err("The current dependency inventory does not cover this run".into());
    }
    if let Some(d) = s.review().decision(&item.id)
        && (s.review().recorded_at(&item.id) != Some(hash) || !d.accepted || !d.covers(Use::Run))
    {
        return Err(format!(
            "Review the recorded refusal or changed terms of {}",
            item.id
        ));
    }
    Ok(())
}

fn accepted(s: &Session, hash: &str) -> Result<(), String> {
    let item = id(hash);
    let review = s.review();
    if review.recorded_at(&item) != Some(hash)
        || !review
            .decision(&item)
            .is_some_and(|d| d.accepted && d.covers(Use::Incorporate))
    {
        return Err(format!(
            "Review and accept incorporation of {item} in Project → Dependencies first"
        ));
    }
    Ok(())
}

/// Preserve the vendor ZIP verbatim. A different digest always has a
/// different path, so adding a model cannot replace an existing archive.
pub fn keep(s: &Session, model: &Fmu, bytes: &[u8]) -> Result<Edit, String> {
    let hash = digest(model)?;
    if sha256_hex(bytes) != hash {
        return Err("The archive changed after inspection".into());
    }
    accepted(s, hash)?;
    let mut item = current(s, hash)?.ok_or("Connect external ports first")?;
    let path = path(hash);
    if s.bytes_of(&path).is_some() {
        return Err(format!("This project already contains {path}"));
    }
    item.included = true;
    item.reason=Some("Original FMU kept intact for local use. Sharing requires a separate redistribution review.".into());
    Ok(Edit::Batch(vec![
        Edit::Dependency(Change::Add(Box::new(item))),
        Edit::Source {
            path,
            bytes: bytes.to_vec(),
        },
    ]))
}

pub fn kept<'a>(s: &'a Session, hash: &str) -> Result<&'a [u8], String> {
    let item = current(s, hash)?
        .filter(|i| i.included)
        .ok_or_else(|| format!("Add model SHA-256 {hash}"))?;
    let member = s
        .sources()
        .get(&path(hash))
        .filter(|f| f.role == Role::Source && f.digest == hash)
        .ok_or_else(|| format!("Restore the exact archive for {}", item.id))?;
    Ok(&member.bytes)
}

/// Apply the same guard to raw whole-source edits and direct staging.
/// An edit can declare inclusion, but cannot grant its own approval.
pub(crate) fn admit(
    s: &Session,
    member: &str,
    bytes: &[u8],
    role: Role,
    changes: Option<&BTreeMap<String, Staged>>,
) -> Result<(), Error> {
    if !is_fmu(member) {
        return Ok(());
    }
    let hash = sha256_hex(bytes);
    if role != Role::Source
        || member != path(&hash)
        || s.bytes_of(member).is_some_and(|old| old != bytes)
    {
        return Err(Error::Refused(
            "Keep the original FMU at its digest path under experiments/fmu/".into(),
        ));
    }
    accepted(s, &hash).map_err(Error::Refused)?;
    let inventory = inventory_path(s);
    let declared = changes
        .and_then(|m| m.get(inventory))
        .map(|m| m.bytes.as_slice())
        .or_else(|| s.bytes_of(inventory));
    if !entry(declared, &hash)
        .map_err(Error::Refused)?
        .is_some_and(|i| i.included)
    {
        return Err(Error::Refused(format!(
            "Record inclusion of {} first",
            id(&hash)
        )));
    }
    if changes.is_none() {
        Archive.validate(member, bytes)?;
    }
    Ok(())
}

pub(crate) fn is_fmu(member: &str) -> bool {
    member
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("fmu"))
}

/// Undeclared payloads are withheld even when a malformed inventory or
/// a removed dependency means the generic review has no matching item.
pub(crate) fn shareable(s: &Session, member: &str, file: &Staged) -> bool {
    member == path(&file.digest)
        && kept(s, &file.digest).is_ok()
        && current(s, &file.digest)
            .ok()
            .flatten()
            .is_some_and(|i| !i.is_unresolved() && i.redistribution == "permitted")
}

/// A recipient inventory describes that copy. The author's declaration
/// and the bytes pinned by their earlier results remain unchanged.
pub(crate) fn exclude_missing(
    s: &Session,
    members: &mut BTreeMap<String, Staged>,
) -> Result<(), Error> {
    let key = inventory_path(s);
    let Some(file) = members.get(key) else {
        return Ok(());
    };
    let mut inventory = Inventory::from_json(&file.bytes)?;
    let mut changed = false;
    for item in &mut inventory.items {
        if item.included
            && item.kind == FmuKind::CoSimulation.id()
            && item
                .sha256
                .as_deref()
                .is_none_or(|hash| !members.contains_key(&path(hash)))
        {
            item.included = false;
            item.reason=Some("Archive excluded from this copy. Restore the original digest for a reviewed repeat.".into());
            changed = true;
        }
    }
    if changed {
        members.insert(
            key.to_owned(),
            Staged::new(inventory.to_json()?.into_bytes(), Role::Source),
        );
    }
    Ok(())
}

pub(crate) struct Archive;
static FAMILY: Family = Family {
    id: "experiment-fmu",
    directory: "experiments/",
    extensions: &[".fmu"],
    role: Role::Source,
    operations: &["read", "keep-reviewed-fmu"],
};

impl SourceHandler for Archive {
    fn family(&self) -> &'static Family {
        &FAMILY
    }
    fn validate(&self, member: &str, bytes: &[u8]) -> Result<(), Error> {
        let model = read_fmu(bytes, ReadLimits::DEFAULT)
            .map_err(|why| Error::Refused(format!("{member}: {why}")))?;
        if member != path(digest(&model).map_err(|why| Error::Refused(format!("{member}: {why}")))?) {
            return Err(Error::Refused(
                format!("{member}: the FMU member does not match its original digest"),
            ));
        }
        Ok(())
    }
    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { path } = key else {
            return Err(Error::Refused("Select the intact FMU".into()));
        };
        self.validate(path, bytes)?;
        Ok(Resolved {
            object: ObjectRef::source(project, path)?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: vec![],
        })
    }
    fn support(&self, bytes: &[u8]) -> Support {
        match read_fmu(bytes, ReadLimits::DEFAULT) {
            Ok(_) => Support::Writable,
            Err(e) => Support::read_only(e.to_string()),
        }
    }
}
