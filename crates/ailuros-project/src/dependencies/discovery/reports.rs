use super::{Candidate, Catalog, Session, sha256_hex};
use crate::{
    fmi,
    release::kit::Variant,
    scene,
    session::Staged,
    silicon::{KIT_ROOT, process::Process},
};
use lince_ecad::{kicad::project::ProjectFile, rules::process};
use serde::Deserialize;

#[derive(Deserialize)]
struct Recipe<T> {
    schema: String,
    data: T,
}
#[derive(Deserialize)]
struct External {
    runs: Vec<Archive>,
}
#[derive(Deserialize)]
struct Archive {
    model: String,
    revision: String,
    sha256: String,
    terms: String,
}
#[derive(Deserialize)]
struct Firmware {
    #[serde(default)]
    steps: Vec<Step>,
    step: Option<Step>,
}
#[derive(Deserialize)]
struct Step {
    capability: String,
    version: Option<String>,
    skipped: Option<String>,
}

fn recipe<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    if bytes.len() > 8 << 20 {
        return None;
    }
    let r: Recipe<T> = serde_json::from_slice(bytes).ok()?;
    (r.schema == "ailuros.study/1").then_some(r.data)
}

impl Catalog {
    fn worker(&mut self, path: &str, capability: &str, version: &str) {
        let mut c = Candidate::new(
            "external-tool",
            "worker",
            &format!("{capability}\0{version}"),
            capability,
            version,
            "repeat worker operation",
        );
        c.paths.clear();
        c.paths.insert(path.to_owned());
        c.item.source = "worker report".into();
        if version.is_empty() {
            self.gap(&format!("No version for {capability} · {path}"))
        } else {
            c.label = format!(
                "{} · {}",
                c.label,
                version.chars().take(100).collect::<String>()
            )
        }
        self.add(c);
    }
    pub(super) fn jobs(&mut self, s: &Session) {
        for target in s.tracked_results() {
            let Some(e) = s.ledger().current(target).and_then(|r| s.evidence(r)) else {
                continue;
            };
            if let Some(provider) = e.settings.get("_provider").and_then(|v| v.as_str()) {
                // An installation identifier may include its absolute path.
                let key = sha256_hex(provider.as_bytes());
                for path in e.read.keys() {
                    self.worker(path, e.kind.id(), &key)
                }
            }
        }
    }
    pub(super) fn reports(&mut self, s: &Session, path: &str, file: &Staged) {
        let bytes = &file.bytes;
        if let Some(producer) = &file.producer {
            let name = producer.split_whitespace().next().unwrap_or("worker");
            self.worker(path, name, producer);
        }
        if path.starts_with("firmware/")
            && [
                "/build/build.json",
                "/build/emulation.json",
                "/build/host-tests.json",
            ]
            .iter()
            .any(|p| path.ends_with(p))
        {
            if let Ok(record) = serde_json::from_slice::<Firmware>(bytes) {
                for step in record
                    .steps
                    .into_iter()
                    .chain(record.step)
                    .filter(|x| x.skipped.is_none())
                {
                    self.worker(
                        path,
                        &step.capability,
                        step.version.as_deref().unwrap_or_default(),
                    )
                }
            } else {
                self.gap(&format!("Unreadable firmware report · {path}"))
            }
        } else if path.ends_with(".kicad_pro") {
            match ProjectFile::parse(path.trim_start_matches("electronics/"), bytes)
                .and_then(|p| process::selected(&p))
            {
                Ok(Some(profile)) => {
                    let revision = serde_json::to_string(&profile).expect("process fields");
                    self.add(Candidate::new(
                        "board-process",
                        path,
                        "profile",
                        &profile.name,
                        &revision,
                        "fabricate board",
                    ));
                }
                Ok(None) => {}
                Err(_) => self.gap(&format!("Unreadable fabrication profile · {path}")),
            }
        } else if path.starts_with("experiments/kit.") && path.ends_with(".study.json") {
            let Some(kit) = recipe::<Variant>(bytes) else {
                return self.gap(&format!("Unreadable workshop variant · {path}"));
            };
            for (part, options) in kit.choices {
                let Ok((route, offer)) = options.selected() else {
                    self.gap(&format!("No approved supply option for {part} · {path}"));
                    continue;
                };
                let revision = serde_json::to_string(&(route, offer, &options.decision))
                    .expect("selected kit offer");
                self.add(Candidate::new(
                    "manufacturing-profile",
                    path,
                    &part,
                    &format!(
                        "{} · {} · {} · {}",
                        part,
                        route,
                        offer.origin.name(),
                        offer.process
                    ),
                    &revision,
                    "source and manufacture variant",
                ));
            }
        } else if path.starts_with("experiments/process.") && path.ends_with(".study.json") {
            self.add(Candidate::new(
                "workshop",
                path,
                "trial",
                "workshop process trial",
                &file.digest,
                "repeat production and inspection",
            ));
        } else if let Some(id) = path
            .strip_prefix(KIT_ROOT)
            .and_then(|x| x.strip_suffix("/library.process.json"))
        {
            let Ok(kit) = Process::read(s, id) else {
                return self.gap(&format!("Unreadable process kit · {path}"));
            };
            let mut profile = Candidate::new(
                "process-kit",
                path,
                id,
                id,
                &file.digest,
                "fabricate silicon",
            );
            for (name, asset) in kit.assets {
                let mut c = Candidate::new(
                    "process-file",
                    &asset.member,
                    &name,
                    &name,
                    &asset.revision,
                    "fabricate silicon",
                )
                .payload(&asset.sha256);
                c.item.id = asset.dependency;
                c.item.revision = asset.revision;
                c.hint = Some(asset.license);
                if s.sources()
                    .get(&asset.member)
                    .is_none_or(|f| f.digest != asset.sha256)
                {
                    self.gap(&format!(
                        "Missing or changed process input · {}",
                        asset.member
                    ))
                }
                if let Some(prior) = self.inventory.get(&c.item.id) {
                    c.item.kind = prior.kind.clone();
                    c.item.affects = prior.affects.clone();
                    c.item.included = prior.included;
                }
                profile.requires.insert(self.add(c));
            }
            self.add(profile);
        } else if path == scene::PATH {
            let Ok(doc) = scene::read(bytes) else {
                return self.gap("Unreadable component definitions.");
            };
            let component = |id: &str, name: &str| {
                Candidate::new(
                    "component",
                    path,
                    id,
                    name,
                    id,
                    "assemble and replace component",
                )
            };
            for (key, d) in doc.definitions {
                let mut c = component(&key.to_string(), &d.name);
                for dep in d
                    .requires
                    .iter()
                    .chain(d.slots.values().map(|slot| &slot.definition))
                {
                    c.requires.insert(component(&dep.to_string(), "").item.id);
                }
                self.add(c);
            }
        } else if let Some(id) = path
            .strip_prefix("experiments/fmi.")
            .and_then(|p| p.strip_suffix(".study.json"))
        {
            let Some(plan) = recipe::<External>(bytes) else {
                return self.gap(&format!("Unreadable FMU binding · {path}"));
            };
            let Some(model) = plan.runs.first() else {
                return self.gap("Empty external model binding.");
            };
            if model.sha256.len() != 64
                || !model
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return self.gap("Malformed FMU identity.");
            }
            let mut c = Candidate::new(
                "fmi3-co-simulation",
                path,
                &model.sha256,
                &model.model,
                &model.revision,
                &format!("repeat FMI comparison {id}"),
            );
            c.item.id = fmi::package::id(&model.sha256);
            c.item.revision = model.revision.clone();
            c.item.sha256 = Some(model.sha256.clone());
            c.item.included = s.sources().contains_key(&fmi::package::path(&model.sha256));
            c.hint = Some(model.terms.clone());
            if let Some(prior) = self.candidates.get_mut(&c.item.id) {
                prior.paths.insert(path.to_owned());
                prior.item.affects.extend(c.item.affects);
            } else {
                self.add(c);
            }
        }
    }
}
