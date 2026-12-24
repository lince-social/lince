use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use lince_worker::tool::profile::{Pins, Profile};

pub(crate) const TOOLS: [(&str, &[&str]); 2] = [
    ("cargo", &["cargo.vendor", "cargo.build", "cargo.test", "cargo.metadata"]),
    ("espflash", &["espflash.save-image"]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Admitted {
    source: String,
    version: Option<String>,
    pins: Option<Pins>,
}

static ADMITTED: Mutex<BTreeMap<String, Admitted>> = Mutex::new(BTreeMap::new());

fn admitted() -> std::sync::MutexGuard<'static, BTreeMap<String, Admitted>> {
    ADMITTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn admit(tool: &str, source: &str, version: Option<&str>, pins: Option<Pins>) {
    if !TOOLS.iter().any(|(name, _)| *name == tool) {
        return;
    }
    admitted().insert(
        tool.to_owned(),
        Admitted {
            source: source.to_owned(),
            pins,
            version: version.map(str::to_owned),
        },
    );
}

pub(crate) fn withdraw(tool: &str) {
    admitted().remove(tool);
}

pub(crate) fn profile(
    resolve: impl Fn(&str) -> Result<PathBuf, String>,
) -> Result<Profile, String> {
    let chosen: Vec<(String, Admitted)> = admitted()
        .iter()
        .map(|(tool, admitted)| (tool.clone(), admitted.clone()))
        .collect();
    let mut profile = Profile::empty();
    for (tool, capabilities) in TOOLS {
        let Some((_, admitted)) = chosen.iter().find(|(name, _)| name == tool) else {
            continue;
        };
        let path = resolve(&admitted.source)
            .map_err(|why| format!("The {tool} selected in Tools cannot be reached: {why}"))?;
        for capability in capabilities {
            profile
                .select(*capability, path.clone())
                .map_err(|refused| format!("The {tool} selected in Tools: {}", refused.words()))?;
            profile.retest(capability, admitted.version.clone());
            if let Some(pins) = &admitted.pins {
                profile.pin(capability, pins.clone());
            }
        }
    }
    Ok(profile)
}

pub(crate) fn chain(
    root: &std::path::Path,
    tools: &Profile,
    shim: &std::path::Path,
    cancel: &lince_worker::Cancel,
    cache: Option<&lince_ailuros::project::c3::chain::Cache>,
    fetch: lince_ailuros::project::c3::chain::Fetch,
) -> Result<
    (
        lince_ailuros::project::Artifact,
        Vec<lince_ailuros::project::c3::chain::Ran>,
    ),
    String,
> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut store = lince_worker::ContentDir::new(scratch.path().join("store"))
        .map_err(|e| e.to_string())?;
    let jobs = scratch.path().join("jobs");
    std::fs::create_dir_all(&jobs).map_err(|e| e.to_string())?;
    let limits = lince_worker::Limits::FIRMWARE_BUILD;
    let budget = lince_worker::Budget::new(limits.memory, limits.cores);
    lince_ailuros::project::c3::chain::build(
        root,
        lince_ailuros::project::c3::chain::Jobs {
            tools,
            shim,
            scratch: &jobs,
            budget: &budget,
            cancel,
            store: &mut store,
        },
        cache,
        fetch,
    )
}

pub(crate) fn emulation(
    project: &BTreeMap<String, Vec<u8>>,
    tools: &Profile,
    shim: &std::path::Path,
    cancel: &lince_worker::Cancel,
) -> Result<(Vec<u8>, lince_ailuros::project::c3::chain::Ran, String), String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut store = lince_worker::ContentDir::new(scratch.path().join("store"))
        .map_err(|e| e.to_string())?;
    let jobs = scratch.path().join("jobs");
    std::fs::create_dir_all(&jobs).map_err(|e| e.to_string())?;
    let limits = lince_worker::Limits::FIRMWARE_BUILD;
    let budget = lince_worker::Budget::new(limits.memory, limits.cores);
    lince_ailuros::project::c3::emulation::build(
        project,
        lince_ailuros::project::c3::chain::Jobs {
            tools,
            shim,
            scratch: &jobs,
            budget: &budget,
            cancel,
            store: &mut store,
        },
    )
}

pub(crate) fn host_tests(
    project: &BTreeMap<String, Vec<u8>>,
    tools: &Profile,
    shim: &std::path::Path,
    cancel: &lince_worker::Cancel,
) -> Result<(Vec<(String, bool)>, lince_ailuros::project::c3::chain::Ran), String> {
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut store = lince_worker::ContentDir::new(scratch.path().join("store"))
        .map_err(|e| e.to_string())?;
    let jobs = scratch.path().join("jobs");
    std::fs::create_dir_all(&jobs).map_err(|e| e.to_string())?;
    let limits = lince_worker::Limits::FIRMWARE_BUILD;
    let budget = lince_worker::Budget::new(limits.memory, limits.cores);
    lince_ailuros::project::c3::host::run(
        project,
        lince_ailuros::project::c3::chain::Jobs {
            tools,
            shim,
            scratch: &jobs,
            budget: &budget,
            cancel,
            store: &mut store,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_holds_only_admitted_tools_at_their_stated_versions() {
        admit("cargo", "file:cargo-grant", Some("1.93.0"), None);
        admit("espflash", "file:espflash-grant", Some("0.0.1"), None);
        admit("kicad-cli", "file:other", None, None);
        let resolve = |source: &str| -> Result<PathBuf, String> {
            match source {
                "file:cargo-grant" => Ok(PathBuf::from("/opt/toolchain/bin/cargo")),
                "file:espflash-grant" => Ok(PathBuf::from("/opt/espflash/bin/espflash")),
                other => Err(format!("unknown {other}")),
            }
        };
        let built = profile(resolve).unwrap();
        for capability in ["cargo.vendor", "cargo.build", "cargo.test", "cargo.metadata"] {
            let provider = built.provider(capability).unwrap();
            assert_eq!(provider.version.as_deref(), Some("1.93.0"));
            assert!(provider.reviewed, "{capability}");
        }
        let espflash = built.provider("espflash.save-image").unwrap();
        assert!(!espflash.reviewed, "an unreviewed version is kept unreviewed");
        withdraw("espflash");
        let without = profile(resolve).unwrap();
        assert!(without.provider("espflash.save-image").is_none());
        assert!(without.provider("cargo.build").is_some());
        withdraw("cargo");
    }
}
