use lince_ecad::catalogue::{ArtifactKind, Fork, Package};

pub const DIRECTORY: &str = "electronics/parts/";
pub const CLOSURE: &str = "closure.json";
pub const FORK: &str = "fork.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Member {
    Closure,
    Fork,
    Model,
    Spice,
}

impl Member {
    pub fn artifact(self) -> Option<ArtifactKind> {
        match self {
            Member::Closure | Member::Fork => None,
            Member::Model => Some(ArtifactKind::Model3d),
            Member::Spice => Some(ArtifactKind::Simulation),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place<'a> {
    pub library: &'a str,
    pub key: &'a str,
    pub file: &'a str,
    pub member: Member,
}

impl Place<'_> {
    pub fn folder(&self) -> String {
        format!("{DIRECTORY}{}/{}/", self.library, self.key)
    }
}

pub fn place(path: &str) -> Result<Place<'_>, String> {
    let rest = path
        .strip_prefix(DIRECTORY)
        .ok_or_else(|| format!("{path} is not under {DIRECTORY}"))?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [library, key, file] = parts.as_slice() else {
        return Err(format!(
            "{path} is not {DIRECTORY}<library>/<key>/<file>: a kept part is one folder per \
             catalogue row"
        ));
    };
    let (library, key, file) = (*library, *key, *file);
    if library.is_empty() || key.is_empty() || file.is_empty() {
        return Err(format!("{path} names an empty library, key or file"));
    }
    let lower = file.to_ascii_lowercase();
    let member = if file == CLOSURE {
        Member::Closure
    } else if file == FORK {
        Member::Fork
    } else if lower.ends_with(".wrl") || lower.ends_with(".step") || lower.ends_with(".stp") {
        Member::Model
    } else if lower.ends_with(".lib") {
        Member::Spice
    } else {
        return Err(format!(
            "{path}: a kept part holds {CLOSURE}, {FORK}, a .wrl, .step or .stp 3D model and a \
             .lib SPICE model, nothing else"
        ));
    };
    Ok(Place {
        library,
        key,
        file,
        member,
    })
}

pub fn pinned(path: &str, bytes: &[u8]) -> Result<Package, String> {
    let at = place(path)?;
    let package = match at.member {
        Member::Closure => Package::reopen(bytes).map_err(|why| format!("{path}: {why}"))?,
        Member::Fork => Fork::reopen(bytes)
            .map_err(|why| format!("{path}: {why}"))?
            .pinned()
            .clone(),
        Member::Model | Member::Spice => {
            return Err(format!("{path} is an attached file, not a part's state"));
        }
    };
    if package.entry.library != at.library || package.entry.key != at.key {
        return Err(format!(
            "{path} holds {} {} from the catalogue, not the {} {} its folder names",
            package.entry.library, package.entry.key, at.library, at.key
        ));
    }
    Ok(package)
}

pub fn readable(path: &str, bytes: &[u8]) -> Result<(), String> {
    let at = place(path)?;
    let text = std::str::from_utf8(bytes);
    let vrml = at.file.to_ascii_lowercase().ends_with(".wrl");
    let ok = match at.member {
        Member::Closure | Member::Fork => return pinned(path, bytes).map(|_| ()),
        Member::Model if vrml => text.is_ok_and(|text| text.trim_start().starts_with("#VRML")),
        Member::Model => text.is_ok_and(|text| text.trim_start().starts_with("ISO-10303-21;")),
        Member::Spice => text.is_ok_and(|text| {
            text.lines().any(|line| {
                let line = line.trim_start().to_ascii_lowercase();
                line.starts_with(".model") || line.starts_with(".subckt")
            })
        }),
    };
    if ok {
        return Ok(());
    }
    Err(match at.member {
        Member::Model if vrml => format!("{path} is not VRML: it does not start with #VRML"),
        Member::Model => format!("{path} is not STEP: it does not start with ISO-10303-21;"),
        _ => format!("{path} is not a SPICE model: it holds no .model or .subckt line"),
    })
}

pub fn vouched(path: &str, digest: &str, pinned: &Package) -> Result<(), String> {
    let Some(kind) = place(path)?.member.artifact() else {
        return Ok(());
    };
    if pinned
        .files
        .iter()
        .any(|file| file.kind == kind && file.sha256 == digest)
    {
        return Ok(());
    }
    Err(format!(
        "{path} is not a {} its kept part packs: no such file in {} {} has SHA-256 {digest}",
        kind.name(),
        pinned.entry.library,
        pinned.entry.key
    ))
}

pub fn recognised(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let start = text.trim_start();
    start.starts_with("#VRML")
        || start.starts_with("ISO-10303-21;")
        || text.lines().any(|line| {
            let line = line.trim_start().to_ascii_lowercase();
            line.starts_with(".model") || line.starts_with(".subckt")
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Consequence {
    Fit,
    Routing,
    Predictions,
    InstallationEvidence,
}

impl Consequence {
    pub fn text(self) -> &'static str {
        match self {
            Consequence::Fit => "a fresh fit check",
            Consequence::Routing => "a fresh routing check",
            Consequence::Predictions => "fresh predictions for every study that reads its model",
            Consequence::InstallationEvidence => "new installation evidence",
        }
    }
}

pub fn artifact_digests(package: &Package) -> std::collections::BTreeMap<&'static str, String> {
    package
        .files
        .iter()
        .map(|f| (f.kind.name(), f.sha256.clone()))
        .collect()
}

pub fn consequences(
    before: &std::collections::BTreeMap<&'static str, String>,
    after: &std::collections::BTreeMap<&'static str, String>,
) -> Vec<(Consequence, &'static str)> {
    let changed = |kind: ArtifactKind| before.get(kind.name()) != after.get(kind.name());
    let mut out = Vec::new();
    if changed(ArtifactKind::Footprint) {
        out.push((Consequence::Fit, ArtifactKind::Footprint.name()));
        out.push((Consequence::Routing, ArtifactKind::Footprint.name()));
    }
    if changed(ArtifactKind::Model3d) {
        out.push((Consequence::Fit, ArtifactKind::Model3d.name()));
    }
    if changed(ArtifactKind::Simulation) {
        out.push((Consequence::Predictions, ArtifactKind::Simulation.name()));
    }
    out
}

pub fn replaced_units(
    before: &crate::bench_devices::Devices,
    after: &crate::bench_devices::Devices,
) -> Vec<(String, String, String)> {
    after
        .bindings
        .iter()
        .filter_map(|now| {
            let was = before.bindings.iter().find(|b| b.placement == now.placement)?;
            (was.unit != now.unit).then(|| (now.placement.clone(), was.unit.clone(), now.unit.clone()))
        })
        .collect()
}
