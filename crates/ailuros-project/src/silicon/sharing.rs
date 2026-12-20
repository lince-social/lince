//! A process index travels as a list of expected hashes, even when the
//! recipient cannot receive all of the files. Propagate restrictions by
//! hash as well as by dependency so a rename or conversion cannot lift one.
use super::{process::Process, *};
use crate::{logic::INVENTORY, session::sha256_hex};
use lince_ailuros_package::Inventory;
use std::collections::VecDeque;

pub const RELEASE: &str = "release/silicon/";
#[derive(Default)]
pub struct Restrictions {
    /// Member -> dependency or reason. Include absent, expected assets so
    /// that their descendants are not orphaned in a shared package.
    pub paths: BTreeMap<String, String>,
    digests: BTreeMap<String, String>,
    pub operations: BTreeSet<String>,
}

impl Restrictions {
    pub fn of(s: &Session) -> Self {
        let mut r = Self::default();
        let mut authorized = BTreeSet::new();
        let inventory = Inventory::from_json(s.bytes_of(INVENTORY).unwrap_or_default()).ok();
        let review = s.verified_review();
        let mut indices = BTreeSet::new();
        for path in s.sources().keys() {
            let Some(id) = path
                .strip_prefix(KIT_ROOT)
                .and_then(|v| v.strip_suffix("/library.process.json"))
            else {
                continue;
            };
            let Ok(p) = Process::read(s, id) else {
                continue;
            };
            indices.insert(path.clone());
            for a in p.assets.values() {
                let permitted = s
                    .sources()
                    .get(&a.member)
                    .is_some_and(|m| m.digest == a.sha256 && m.role == Role::Source)
                    && inventory
                        .as_ref()
                        .is_some_and(|inv| a.authorize(inv, &review, true).is_ok());
                if permitted {
                    authorized.insert(a.member.clone());
                } else {
                    r.digests.insert(a.sha256.clone(), a.dependency.clone());
                    r.paths.insert(a.member.clone(), a.dependency.clone());
                    r.operations.extend(
                        a.view
                            .checks()
                            .iter()
                            .map(|check| format!("silicon.{id}.{check}")),
                    );
                }
            }
        }
        let mut by_hash: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut consumers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (path, m) in s.sources() {
            by_hash.entry(&m.digest).or_default().push(path);
            for input in &m.inputs {
                consumers.entry(input).or_default().push(path);
            }
            if path.starts_with(KIT_ROOT) && !indices.contains(path) && !authorized.contains(path) {
                r.paths
                    .entry(path.clone())
                    .or_insert_with(|| "missing process rights".into());
            }
            if (path.starts_with(PREFIX)
                || path.starts_with(RELEASE)
                || ([
                    "experiments/physical.",
                    "experiments/silicon-review.",
                    "experiments/package-study.",
                ]
                .iter()
                .any(|k| path.starts_with(k))
                    && path.ends_with(".field.json")))
                && (m.role != Role::Derived
                    || !m.inputs.iter().any(|p| indices.contains(p))
                    || !m.inputs.iter().any(|p| authorized.contains(p))
                    || m.inputs.iter().any(|p| !s.sources().contains_key(p)))
            {
                r.paths
                    .entry(path.clone())
                    .or_insert_with(|| "incomplete physical input list".into());
            }
        }
        for (hash, item) in &r.digests {
            if let Some(paths) = by_hash.get(hash.as_str()) {
                for path in paths {
                    r.paths.insert((*path).into(), item.clone());
                }
            }
        }
        let mut queue: VecDeque<_> = r.paths.keys().cloned().collect();
        while let Some(path) = queue.pop_front() {
            let item = r.paths[&path].clone();
            let copies = s.sources().get(&path).and_then(|member| {
                r.digests.insert(member.digest.clone(), item.clone());
                by_hash.get(member.digest.as_str())
            });
            for name in copies
                .into_iter()
                .chain(consumers.get(path.as_str()))
                .flatten()
            {
                if !r.paths.contains_key(*name) {
                    r.paths.insert((*name).into(), item.clone());
                    queue.push_back((*name).into())
                }
            }
        }
        r
    }
}

/// Invoked for every new release member, including non-silicon deliveries
/// that may have been given a process payload under another name.
pub(crate) fn allow(s: &Session, path: &str, data: &[u8], inputs: &[String]) -> Result<(), String> {
    if !path.starts_with(crate::release::DIRECTORY) {
        return Ok(());
    }
    let rights = Restrictions::of(s);
    let hash = sha256_hex(data);
    if let Some(item) = rights.digests.get(&hash) {
        return Err(format!(
            "Withhold {path}. Restricted process payload from {item}."
        ));
    }
    let review = s.verified_review();
    let shared = review.shareable();
    if let Some(item) = review.withheld_by(path, &hash, &shared).next() {
        return Err(format!("Withhold {path}. Review {item}."));
    }
    if path.starts_with(RELEASE) {
        submission::authorize(s, path, &hash, inputs)?;
    }
    let mut pending = inputs.iter().collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    while let Some(p) = pending.pop() {
        if !seen.insert(p) {
            continue;
        }
        if let Some(item) = rights.paths.get(p) {
            return Err(format!("Withhold {path}. Input {p} needs {item}."));
        }
        let member = s
            .sources()
            .get(p)
            .ok_or_else(|| format!("Missing release input {p}."))?;
        if let Some(item) = review.withheld_by(p, &member.digest, &shared).next() {
            return Err(format!("Withhold {path}. Input {p} needs {item}."));
        }
        pending.extend(&member.inputs)
    }
    Ok(())
}
