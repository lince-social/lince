//! Cargo's versioned, locked directory source. The editor builds in a
//! different staging tree on every request, so its registry has a separate
//! lifetime. Neither the registry nor permission to fetch enters a project.
use super::{Path, Result, regular_bytes};
use serde::Deserialize;
use std::{collections::BTreeMap, fs, path::PathBuf, sync::Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fetch {
    Never,
    /// Only the explicit vendor job gets a network. The build stays offline.
    Missing,
}

#[derive(Debug, Default)]
pub struct Cache(Mutex<Option<tempfile::TempDir>>);

impl Cache {
    fn directory(&self, lock: &[u8]) -> Result<PathBuf> {
        let mut held = self
            .0
            .lock()
            .map_err(|_| "Cannot open the session's package directory.")?;
        if held.is_none() {
            *held = Some(tempfile::tempdir().map_err(|e| e.to_string())?);
        }
        let root = held.as_ref().ok_or("Missing package folder.")?;
        Ok(root.path().join(crate::project::digest(lock)))
    }
}

#[derive(Deserialize)]
struct Graph {
    package: Vec<Package>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
}
#[derive(Deserialize)]
struct Checksum {
    package: String,
}

pub(super) struct Registry {
    pub directory: PathBuf,
    checksums: BTreeMap<String, String>,
}

impl Registry {
    pub fn read(root: &Path, lock: &[u8], cache: Option<&Cache>) -> Result<Self> {
        let graph: Graph =
            toml::from_str(std::str::from_utf8(lock).map_err(|_| "Invalid Cargo.lock")?)
                .map_err(|e| format!("Review Cargo.lock · {e}"))?;
        let mut checksums = BTreeMap::new();
        for dep in graph.package {
            let Some(source) = dep.source else { continue };
            let key = format!("{}-{}", dep.name, dep.version);
            if dep.name.is_empty()
                || dep.version.is_empty()
                || key.len() > 255
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
                || source != "registry+https://github.com/rust-lang/crates.io-index"
            {
                return Err(format!(
                    "Review package {key}. The C3 fetch only supports crates.io."
                ));
            }
            let checksum = dep
                .checksum
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| format!("Missing package checksum for {key} in Cargo.lock."))?;
            if checksums.insert(key.clone(), checksum).is_some() {
                return Err(format!("Duplicate package {key} in Cargo.lock."));
            }
        }
        if !checksums.contains_key(super::super::BOARD_LAYER) {
            return Err(format!(
                "Missing locked board package {}.",
                super::super::BOARD_LAYER
            ));
        }
        let directory = match cache {
            Some(local) => local.directory(lock)?,
            None => root
                .canonicalize()
                .map_err(|e| e.to_string())?
                .join(super::super::VENDOR),
        };
        Ok(Self {
            directory,
            checksums,
        })
    }

    /// A missing package in a retained tree is an error, never an automatic
    /// network retry. Cargo checks each unpacked file against its manifest.
    pub fn ready(&self, fetch: Fetch) -> Result<bool> {
        let root = &self.directory;
        match fs::symlink_metadata(root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && fetch == Fetch::Missing => {
                return Ok(false);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!(
                    "Missing local package {} and its locked dependencies. Choose Fetch and build C3 to download them. No network job ran.",
                    super::super::BOARD_LAYER,
                ));
            }
            Ok(m) if m.is_dir() => (),
            _ => return Err("Use a real directory for the locked Cargo packages.".into()),
        }
        for (key, expected) in &self.checksums {
            let package = root.join(key);
            if !fs::symlink_metadata(&package).is_ok_and(|m| m.is_dir())
                || !fs::symlink_metadata(package.join("Cargo.toml")).is_ok_and(|m| m.is_file())
            {
                return Err(format!(
                    "Missing local package {key}. Restore its locked version."
                ));
            }
            let bytes = regular_bytes(&package.join(".cargo-checksum.json"), 4 * 1024 * 1024)
                .map_err(|e| format!("Missing checksum for {key} · {e}"))?;
            let checksum: Checksum = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Invalid checksum for {key} · {e}"))?;
            if &checksum.package != expected {
                return Err(format!("Local package {key} differs from Cargo.lock."));
            }
        }
        for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry
                .file_name()
                .to_str()
                .is_some_and(|key| self.checksums.contains_key(key))
            {
                return Err("The Cargo registry contains entries outside the locked graph.".into());
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_keeps_only_the_reviewed_packages_across_scratch_builds() {
        let cache = Cache::default();
        let build = tempfile::tempdir().unwrap();
        let next = tempfile::tempdir().unwrap();
        let lock = |checksum: char| {
            format!(
                "[[package]]\nname = \"esp-hal\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"{}\"\n",
                checksum.to_string().repeat(64)
            )
        };
        let registry = Registry::read(build.path(), lock('a').as_bytes(), Some(&cache)).unwrap();
        assert!(
            registry
                .ready(Fetch::Never)
                .unwrap_err()
                .contains("esp-hal-1.0.0")
        );
        assert!(!registry.ready(Fetch::Missing).unwrap());
        let krate = registry.directory.join("esp-hal-1.0.0");
        fs::create_dir_all(&krate).unwrap();
        fs::write(krate.join("Cargo.toml"), b"").unwrap();
        let sums = krate.join(".cargo-checksum.json");
        let checksum =
            |d: char| serde_json::json!({"package":d.to_string().repeat(64)}).to_string();
        fs::write(&sums, checksum('b')).unwrap();
        assert!(
            registry
                .ready(Fetch::Missing)
                .unwrap_err()
                .contains("differs")
        );
        fs::write(sums, checksum('a')).unwrap();
        drop(build);
        let repeated = Registry::read(next.path(), lock('a').as_bytes(), Some(&cache)).unwrap();
        assert!(repeated.ready(Fetch::Never).unwrap());
        let changed = Registry::read(next.path(), lock('b').as_bytes(), Some(&cache)).unwrap();
        assert_ne!(changed.directory, repeated.directory);
        assert!(changed.ready(Fetch::Never).is_err());
        fs::write(registry.directory.join("unrelated"), b"private").unwrap();
        assert!(
            repeated
                .ready(Fetch::Never)
                .unwrap_err()
                .contains("outside")
        );
        drop(cache);
        assert!(!registry.directory.exists());
    }
}
