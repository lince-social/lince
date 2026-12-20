//! Optional physical studies. The library index records identities and
//! permitted uses. It cannot grant a licence, turn an estimate into an
//! extracted result or install a physical device.
pub mod clock;
pub mod gates;
pub mod geometry;
pub mod layout;
pub mod spef;
pub mod verification;
pub mod stream;
pub mod package;
pub mod submission;
pub mod process;
pub mod technology;
pub mod jobs;
pub mod library;
pub mod models;
pub mod sharing;
use crate::{acceptance::campaign, session::Session};
use lince_ailuros_package::Role;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const PREFIX: &str = "logic/physical/";
pub const KIT_ROOT: &str = "logic/process/";
pub const TOP: &str = "lince_top";
pub const STAGES: [&str; 4] = ["layout", "extraction", "verification", "exchange"];
pub fn product(study: &str, stage: &str, file: &str) -> Result<String, String> {
    campaign::name(study)?;
    if !STAGES.contains(&stage)
        || file.starts_with('.')
        || file.len() > 150
        || file.is_empty()
        || !file
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("Choose one physical product name and a defined stage.".into());
    }
    Ok(format!("{PREFIX}{study}/{stage}/{file}"))
}
pub fn text<'a>(s: &'a Session, path: &str) -> Result<&'a str, String> {
    let source = s
        .sources()
        .get(path)
        .ok_or_else(|| format!("Missing {path}."))?;
    if !path.starts_with("logic/") || source.role != Role::Source {
        return Err(format!("Select an editable logic source for {path}."));
    }
    std::str::from_utf8(&source.bytes).map_err(|_| format!("Use UTF-8 text for {path}."))
}
pub fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("Limit a physical study record to 32 MiB.".into());
    }
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub process: String,
    pub corners: Vec<String>,
    pub constraints: String,
    pub views: BTreeSet<String>,
    pub utilization_percent: u8,
    pub aspect: f64,
}
impl Selection {
    pub fn check(&self) -> Result<(), String> {
        campaign::name(&self.process)?;
        if self.corners.is_empty()
            || self.corners.len() > 16
            || self.corners.iter().collect::<BTreeSet<_>>().len() != self.corners.len()
        {
            return Err("Choose one to sixteen distinct process corners.".into());
        }
        for k in self.corners.iter().chain(&self.views) {
            campaign::name(k)?
        }
        if !(10..=85).contains(&self.utilization_percent) || !(0.2..=5.).contains(&self.aspect) {
            return Err("Use 10–85 percent cell utilization and an aspect ratio of 0.2–5.".into());
        }
        if !self.constraints.starts_with("logic/")
            || !self.constraints.ends_with(".sdc")
            || self.constraints.starts_with(PREFIX)
            || self.constraints.starts_with(KIT_ROOT)
        {
            return Err("Use a separate editable .sdc source under logic/.".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub struct Versions(pub BTreeMap<String, String>);
impl Versions {
    pub fn add(&mut self, s: &Session, path: &str) -> Result<(), String> {
        let member = s
            .sources()
            .get(path)
            .ok_or_else(|| format!("Missing {path}."))?;
        if self
            .0
            .insert(path.into(), member.digest.clone())
            .is_some_and(|old| old != member.digest)
        {
            return Err(format!("Two revisions of {path}."));
        }
        Ok(())
    }
    /// Compare saved bytes for historical inspection, without promoting them
    /// to evidence for a new job.
    fn intact(&self, s: &Session) -> Result<(), String> {
        if self.0.is_empty() {
            return Err("An empty study cannot support a design claim.".into());
        }
        for (p, hash) in &self.0 {
            let item = s.sources().get(p).ok_or_else(|| format!("Missing {p}."))?;
            if &item.digest != hash {
                return Err(format!("Changed {p}. Recompute dependent results."));
            }
        }
        Ok(())
    }
    pub fn current(&self, s: &Session) -> Result<(), String> {
        self.intact(s)?;
        let stale = s.stale_derivations();
        for path in self.0.keys() {
            if let Some(reason) = stale.get(path) {
                return Err(format!("Recompute {path} · {reason}"));
            }
        }
        Ok(())
    }
}
