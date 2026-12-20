//! Portable projection of a reviewed cargo.metadata job. The opaque IDs are join keys only.
//! A replacement staging directory must not change the identity of a path dependency.

use crate::session::{Session, sha256_hex};
use lince_ailuros_package::Role;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub const PREFIX: &str = "evidence/dependencies/cargo-";
const SCHEMA: &str = "ailuros.cargo-graph/1";
const MAX_CRATES: usize = 4096;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    schema: String,
    pub target: String,
    pub cargo: String,
    pub toolchain: String,
    pub fetched: bool,
    pub inputs: String,
    pub roots: BTreeSet<String>,
    pub crates: BTreeMap<String, Package>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// Digest of the source identity, never a registry URL or a host file name.
    pub origin: String,
    pub local: bool,
    pub features: BTreeSet<String>,
    pub requires: BTreeSet<String>,
    pub license_hint: Option<String>,
}

#[derive(Deserialize)]
struct Metadata {
    version: u32,
    workspace_root: String,
    workspace_members: Vec<String>,
    packages: Vec<Description>,
    resolve: Resolution,
}
#[derive(Deserialize)]
struct Description {
    id: String,
    name: String,
    version: String,
    source: Option<String>,
    manifest_path: String,
    license: Option<String>,
}
#[derive(Deserialize)]
struct Resolution {
    nodes: Vec<Node>,
}
#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<Edge>,
    features: Vec<String>,
}
#[derive(Deserialize)]
struct Edge {
    pkg: String,
}

fn word(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
}
fn digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn license(text: &str) -> bool {
    text.len() <= 192
        && !text.trim().is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" .-+()".contains(&b))
}
fn identity(manifest: &str, target: &str, p: &Package) -> String {
    let key = format!(
        "{manifest}\0{target}\0{}\0{}\0{}",
        p.name, p.version, p.origin
    );
    format!("crate-{}", &sha256_hex(key.as_bytes())[..24])
}

pub fn report_path(manifest: &str, target: &str) -> String {
    let key = sha256_hex(format!("{manifest}\0{target}").as_bytes());
    format!("{PREFIX}{}.json", &key[..24])
}

pub fn manifests(s: &Session) -> Vec<String> {
    s.sources()
        .iter()
        .filter(|(p, v)| {
            v.role != Role::Derived
                && p.starts_with("firmware/")
                && p.ends_with("/Cargo.toml")
                && !p.contains("/vendor/")
                && !p.contains("/target/")
        })
        .map(|(p, _)| p.clone())
        .collect()
}

/// The worker sees the manifest, lock, and Rust target sources. Vendor directories are
/// a separate grant and never implicitly selected for the network operation.
pub fn inputs(
    s: &Session,
    manifest: &str,
    fetched: bool,
) -> Result<BTreeMap<String, String>, String> {
    let prefix = manifest
        .strip_suffix("Cargo.toml")
        .filter(|p| p.starts_with("firmware/") && p.ends_with('/'))
        .ok_or("Choose a staged firmware manifest.")?;
    let mut inputs = BTreeMap::new();
    for (path, member) in s.sources().range(prefix.to_owned()..) {
        let Some(relative) = path.strip_prefix(prefix) else {
            break;
        };
        if member.role == Role::Derived
            || relative
                .split('/')
                .any(|p| matches!(p, "target" | ".git" | ".lince" | ".cargo"))
        {
            continue;
        }
        let vendor = relative.starts_with("vendor/");
        let leaf = relative.rsplit('/').next().unwrap_or_default();
        if (vendor && !fetched)
            || (!vendor
                && (relative.ends_with(".rs") || matches!(leaf, "Cargo.toml" | "Cargo.lock")))
        {
            inputs.insert(path.clone(), member.digest.clone());
        }
    }
    if !inputs.contains_key(manifest) || !inputs.contains_key(&format!("{prefix}Cargo.lock")) {
        return Err("Stage the selected Cargo.toml and its Cargo.lock before resolving.".into());
    }
    if inputs.len() > 16384 {
        return Err("Limit this Cargo project and vendor directory to 16384 inputs.".into());
    }
    Ok(inputs)
}

pub fn fingerprint(inputs: &BTreeMap<String, String>) -> Result<String, String> {
    serde_json::to_vec(inputs)
        .map(|b| sha256_hex(&b))
        .map_err(|e| e.to_string())
}

impl Graph {
    /// Read a complete format-version 1 result. Ignore packages Cargo lists outside the
    /// selected graph. Missing endpoints are explicit unresolved edges in the catalog.
    pub fn project(
        bytes: &[u8],
        manifest: &str,
        target: &str,
        cargo: &str,
        toolchain: &str,
        fetched: bool,
        inputs: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("Cargo graph exceeds 16 MiB.".into());
        }
        let raw: Metadata = serde_json::from_slice(bytes)
            .map_err(|_| "Cargo returned no complete resolved package graph.")?;
        if raw.version != 1
            || raw.packages.len() > MAX_CRATES
            || raw.resolve.nodes.len() > MAX_CRATES
            || raw.workspace_members.is_empty()
        {
            return Err(
                "Expected a version 1 graph with a workspace and at most 4096 crates.".into(),
            );
        }
        let mut descriptions = BTreeMap::new();
        for p in raw.packages {
            let local = p.source.is_none();
            let source = match p.source {
                Some(url) => format!("remote\0{url}"),
                None => {
                    let path = Path::new(&p.manifest_path)
                        .strip_prefix(&raw.workspace_root)
                        .map_err(|_| "A path crate escaped the selected workspace.")?;
                    if path
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_)))
                    {
                        return Err("A path crate escaped the selected workspace.".into());
                    }
                    format!("local\0{}", path.display())
                }
            };
            let package = Package {
                name: p.name,
                version: p.version,
                origin: sha256_hex(source.as_bytes()),
                local,
                license_hint: p.license.filter(|s| license(s)),
                features: BTreeSet::new(),
                requires: BTreeSet::new(),
            };
            let id = identity(manifest, target, &package);
            if descriptions.insert(p.id, (id, package)).is_some() {
                return Err("Repeated Cargo package ID.".into());
            }
        }
        let roots = raw
            .workspace_members
            .iter()
            .map(|member| {
                descriptions
                    .get(member)
                    .map(|(id, _)| id.clone())
                    .ok_or("Cargo omitted a workspace member.")
            })
            .collect::<Result<BTreeSet<_>, _>>()?;
        let mut crates = BTreeMap::new();
        for n in raw.resolve.nodes {
            let (key, p) = descriptions
                .get(&n.id)
                .ok_or("Cargo omitted a node's package.")?;
            let mut p = p.clone();
            p.features = n.features.into_iter().collect();
            p.requires = n
                .deps
                .into_iter()
                .map(|edge| {
                    descriptions
                        .get(&edge.pkg)
                        .map(|(id, _)| id.clone())
                        .unwrap_or_else(|| {
                            format!("missing-{}", &sha256_hex(edge.pkg.as_bytes())[..24])
                        })
                })
                .collect();
            if crates.insert(key.clone(), p).is_some() {
                return Err("Repeated or ambiguous resolved package.".into());
            }
        }
        let graph = Self {
            schema: SCHEMA.into(),
            target: target.into(),
            cargo: cargo.into(),
            toolchain: toolchain.into(),
            fetched,
            inputs: fingerprint(inputs)?,
            roots,
            crates,
        };
        graph.validate(manifest)?;
        Ok(graph)
    }
    fn validate(&self, manifest: &str) -> Result<(), String> {
        if self.schema != SCHEMA
            || !word(&self.target)
            || !word(&self.cargo)
            || !digest(&self.toolchain)
            || !digest(&self.inputs)
            || self.roots.is_empty()
            || self.crates.len() > MAX_CRATES
            || !self.roots.iter().all(|id| self.crates.contains_key(id))
        {
            return Err("Missing, oversized or invalid Cargo workspace resolution.".into());
        }
        for (id, p) in &self.crates {
            if !word(&p.name)
                || !word(&p.version)
                || !digest(&p.origin)
                || id != &identity(manifest, &self.target, p)
                || p.license_hint.as_deref().is_some_and(|t| !license(t))
                || p.features.len() > 4096
                || p.requires.len() > MAX_CRATES
                || !p.features.iter().all(|x| word(x))
                || !p.requires.iter().all(|x| word(x))
            {
                return Err(
                    "Cargo graph contains an invalid package identity, feature or reference."
                        .into(),
                );
            }
        }
        Ok(())
    }
    pub fn producer(&self) -> String {
        format!(
            "cargo.metadata {} {} {}",
            self.cargo, self.target, self.toolchain
        )
    }
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_BYTES {
            return Err("Projected graph exceeds 16 MiB.".into());
        }
        Ok(bytes)
    }
    pub fn read(s: &Session, path: &str) -> Result<(String, Self), String> {
        let file = s.sources().get(path).ok_or("No saved Cargo graph.")?;
        if file.role != Role::Derived || file.bytes.len() > MAX_BYTES {
            return Err("Expected a derived Cargo graph of at most 16 MiB.".into());
        }
        let graph: Self =
            serde_json::from_slice(&file.bytes).map_err(|_| "Invalid saved Cargo resolution.")?;
        let manifest = file
            .inputs
            .iter()
            .find(|p| p.ends_with("/Cargo.toml") && report_path(p, &graph.target) == path)
            .ok_or("Missing root manifest for this graph.")?;
        graph.validate(manifest)?;
        let expected = inputs(s, manifest, graph.fetched)?;
        if file.producer.as_deref() != Some(graph.producer().as_str())
            || fingerprint(&expected)? != graph.inputs
            || !expected
                .keys()
                .eq(file.inputs.iter().collect::<BTreeSet<_>>())
        {
            return Err(format!(
                "Stale Cargo graph for {manifest}. Resolve for {} again.",
                graph.target
            ));
        }
        Ok((manifest.clone(), graph))
    }
}
