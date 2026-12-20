//! Dependency candidates are evidence for a human inventory decision.
//! Scanning is deterministic over the opened project and never invokes a tool.
mod orders;
mod reports;
mod sources;

use super::cargo;
use crate::session::{Session, sha256_hex};
use lince_ailuros_package::{Inventory, Item};
use std::collections::{BTreeMap, BTreeSet};

const MAX: usize = 16384;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// A proposed declaration. Terms always start unknown.
    pub item: Item,
    /// Local context for review. Never reused as free text in a declaration.
    pub label: String,
    pub paths: BTreeSet<String>,
    pub requires: BTreeSet<String>,
    pub features: BTreeSet<String>,
    pub hint: Option<String>,
}
impl Candidate {
    fn new(
        kind: &str,
        path: &str,
        key: &str,
        label: &str,
        revision: &str,
        operation: &str,
    ) -> Self {
        let id = sha256_hex(format!("{kind}\0{path}\0{key}").as_bytes());
        let revision = sha256_hex(revision.as_bytes());
        Self {
            item: Item {
                id: format!("{kind}-{}", &id[..24]),
                kind: kind.into(),
                revision,
                origin: "project dependency scan".into(),
                source: format!("project reference {}", &sha256_hex(path.as_bytes())[..24]),
                license: "unknown".into(),
                redistribution: "unverified".into(),
                included: false,
                reason: None,
                alternative: None,
                sha256: None,
                digest_scope: None,
                affects: vec![operation.into()],
            },
            paths: BTreeSet::from([path.into()]),
            label: label
                .chars()
                .take(256)
                .filter(|c| !c.is_control())
                .collect(),
            hint: None,
            requires: BTreeSet::new(),
            features: BTreeSet::new(),
        }
    }
    fn payload(mut self, digest: &str) -> Self {
        self.item.sha256 = Some(digest.into());
        self.item.included = true;
        self.item.digest_scope = Some("project member".into());
        self
    }
    pub fn matches(&self, item: &Item) -> bool {
        let expected = &self.item;
        expected.id == item.id
            && expected.kind == item.kind
            && expected.revision == item.revision
            && expected.sha256 == item.sha256
            && expected.included == item.included
            && expected.affects.iter().all(|op| item.affects.contains(op))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub candidates: BTreeMap<String, Candidate>,
    pub gaps: BTreeSet<String>,
    pub uncovered: BTreeSet<String>,
    /// Missing, unreviewed or changed declarations and their transitive consumers.
    pub unresolved: BTreeSet<String>,
    pub changed: BTreeSet<String>,
    pub inventory: BTreeMap<String, Item>,
}

impl Catalog {
    pub fn scan(s: &Session) -> Self {
        let mut scan = Self::default();
        if let Some((_, v)) = s
            .sources()
            .iter()
            .find(|(p, _)| p.starts_with("requirements/") && p.ends_with("dependencies.json"))
        {
            match Inventory::from_json(&v.bytes) {
                Ok(inv) => {
                    scan.inventory = inv.items.into_iter().map(|i| (i.id.clone(), i)).collect()
                }
                Err(_) => scan.gap("Cannot read the current dependency inventory."),
            }
        }
        let mut resolved = BTreeSet::new();
        for (path, member) in s.sources() {
            if scan.candidates.len() >= MAX {
                scan.gap("Candidate limit reached. Review this project in smaller sets.");
                break;
            }
            if path.starts_with(cargo::PREFIX) {
                match cargo::Graph::read(s, path) {
                    Ok((manifest, g)) => {
                        resolved.insert(manifest.clone());
                        scan.packages(&manifest, path, &g)
                    }
                    Err(e) => scan.gap(&e),
                }
            }
            scan.sources(s, path, member);
            scan.reports(s, path, member);
            for missing in member
                .inputs
                .iter()
                .filter(|p| !s.sources().contains_key(*p))
            {
                scan.gap(&format!("Missing input {missing} for {path}"))
            }
        }
        for manifest in cargo::manifests(s) {
            if !resolved.contains(&manifest) {
                scan.gap(&format!(
                    "Uncovered firmware inputs · resolve {manifest} for its target."
                ))
            }
        }
        scan.jobs(s);
        scan.assess(s);
        scan
    }

    fn gap(&mut self, text: &str) {
        if self.gaps.len() < MAX {
            self.gaps.insert(text.chars().take(512).collect());
        }
    }
    fn add(&mut self, c: Candidate) -> String {
        let id = c.item.id.clone();
        if self.candidates.len() >= MAX {
            self.gap("Candidate limit reached.");
            return id;
        }
        if let Some(prior) = self.candidates.get_mut(&id) {
            if prior.item != c.item {
                self.gap(&format!("Conflicting references for {id}."));
            } else {
                prior.paths.extend(c.paths);
                prior.requires.extend(c.requires);
            }
        } else {
            self.candidates.insert(id.clone(), c);
        }
        id
    }
    fn packages(&mut self, manifest: &str, path: &str, g: &cargo::Graph) {
        for (id, p) in &g.crates {
            let label = format!(
                "{} {} · {} · {}",
                p.name,
                p.version,
                g.target,
                if g.roots.contains(id) {
                    "workspace"
                } else if p.local {
                    "path"
                } else {
                    "registry or repository"
                }
            );
            let version = serde_json::to_string(p).expect("plain Cargo fields");
            let mut c = Candidate::new(
                "cargo-package",
                manifest,
                id,
                &label,
                &version,
                "build firmware",
            );
            c.item.revision = format!("{}-{}", p.version, c.item.revision);
            c.item.id = id.clone();
            c.paths.insert(path.into());
            c.requires.clone_from(&p.requires);
            c.features.clone_from(&p.features);
            c.hint.clone_from(&p.license_hint);
            c.item.source = if p.local {
                "firmware workspace".into()
            } else {
                format!("Cargo.lock source {}", p.origin)
            };
            self.add(c);
        }
    }
    fn assess(&mut self, s: &Session) {
        let mut reverse = BTreeMap::<String, BTreeSet<String>>::new();
        for (id, c) in &self.candidates {
            match self.inventory.get(id) {
                Some(i) if c.matches(i) => {
                    if i.is_unresolved() || !s.review().decision(id).is_some_and(|d| d.accepted) {
                        self.unresolved.insert(id.clone());
                    }
                }
                Some(_) => {
                    self.changed.insert(id.clone());
                    self.unresolved.insert(id.clone());
                }
                None => {
                    self.uncovered.insert(id.clone());
                    self.unresolved.insert(id.clone());
                }
            }
            for dep in &c.requires {
                reverse.entry(dep.clone()).or_default().insert(id.clone());
                if !self.candidates.contains_key(dep) {
                    self.unresolved.insert(dep.clone());
                    self.gaps
                        .insert(format!("Unresolved requirement · {id} needs {dep}"));
                }
            }
        }
        let mut pending: Vec<String> = self.unresolved.iter().cloned().collect();
        while let Some(next) = pending.pop() {
            if let Some(consumers) = reverse.remove(&next) {
                for dependent in consumers {
                    if self.unresolved.insert(dependent.clone()) {
                        pending.push(dependent)
                    }
                }
            }
        }
    }
    pub fn status(&self, id: &str) -> &'static str {
        if self.changed.contains(id) {
            "changed"
        } else if self.uncovered.contains(id) {
            "uncovered"
        } else if self.unresolved.contains(id) {
            "review required"
        } else {
            "declared and reviewed"
        }
    }
}
