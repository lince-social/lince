//! Solver selection is by assembly key. A grouped electrical model uses
//! the compiler's physical node IDs. No terminal is inferred from a label.
use super::{Config, Inputs, Session};
use lince_ailuros::{bench::KeptSample, firmware::stepping::Firmware, project::counter};
use lince_ailuros_project::coupled::{
    Compiled, Graph, Launched, NodeSpec, Trace, compile, replay::refusals,
};
use lince_ailuros_project::session::sha256_hex;
use lince_dynamics::{WorldCmd, stepping::DynamicsDomain};
use lince_kernel::{
    Stepping,
    master::FrameClock,
    ports::{DeviceId, Direction, End, Kind},
};
use lince_network_solver::{
    domains::Domain,
    stepping::{IdealLoad, Thermal, electrical},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

type Solver = Box<dyn Stepping + Send>;
#[derive(Debug)]
pub(super) enum Model {
    Loop,
    Slab([f64; 5]),
    Firmware(Vec<u8>, u64),
    Pad,
    Body([f64; 2]),
    Frames(Vec<(u64, i64)>),
    Branch(electrical::Kind, [String; 2], f64),
}

impl Model {
    /// A placement's definition alone does not identify its numerical
    /// model. In particular equal interfaces may have different constants,
    /// programs, time records or replacement schedules.
    fn revision(&self, ohms: f64, choice: Option<&super::choices::Choice>) -> String {
        let settings = match self {
            Self::Firmware(bytes, limit) => format!("firmware/{limit}/{}", sha256_hex(bytes)),
            Self::Loop => format!("loop/{ohms:?}/{choice:?}"),
            _ => format!("{self:?}"),
        };
        sha256_hex(settings.as_bytes())
    }
}

pub(super) struct Plan {
    pub graph: Graph,
    pub models: BTreeMap<DeviceId, Model>,
    pub names: BTreeMap<End, String>,
    pub trace: Trace,
}

fn number(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("Enter a finite value for {s}."))
}

pub(super) fn instructions(text: &str) -> impl Iterator<Item = &str> {
    text.split([';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
pub(super) fn endpoint(graph: &Graph, key: &str) -> Result<End, String> {
    let mut hits = graph
        .nodes
        .iter()
        .flat_map(|node| node.interface.ports.iter().map(move |p| (node, p)))
        .filter(|(n, p)| format!("{}.{}", n.name, p.name) == key)
        .map(|(n, p)| End {
            device: n.device,
            port: p.id,
        });
    let end = hits
        .next()
        .ok_or_else(|| format!("No assembly port {key}."))?;
    if hits.next().is_some() {
        return Err(format!("Ambiguous assembly port {key}."));
    }
    Ok(end)
}

/// Read only the timing records into the numerical job. Payloads are
/// verified in place and stay with their media/evidence owners.
fn frames(
    s: &Session,
    inputs: &mut Inputs,
    placement: &str,
    session: &str,
) -> Result<Model, String> {
    let session = session
        .parse::<u32>()
        .map_err(|_| "Give the camera session number.")?;
    let folder = KeptSample::folder(placement, session);
    let prefix = format!("{folder}/");
    let mut stamps = Vec::new();
    let mut identity: Option<(String, Option<String>)> = None;
    for (path, member) in s
        .sources()
        .iter()
        .filter(|(p, _)| p.starts_with(&prefix) && p.ends_with(".json"))
    {
        let record = KeptSample::read(&member.bytes)?;
        if record.placement != placement
            || record.session != session
            || !record.content_type.starts_with("image/")
        {
            return Err(format!(
                "{path} is not a frame of this placement and session."
            ));
        }
        let origin = (&record.unit, &record.calibration);
        if let Some((unit, calibration)) = &identity
            && (&*unit, &*calibration) != origin
        {
            return Err("Select one unit and calibration per frame timeline.".into());
        }
        identity = Some((record.unit.clone(), record.calibration.clone()));
        let image = format!("{folder}/{}", record.file);
        record.check(
            s.bytes_of(&image)
                .ok_or_else(|| format!("Missing frame {image}."))?,
        )?;
        inputs.add(s, path)?;
        inputs.add(s, &image)?;
        stamps.push((record.captured_at_ms, record.sequence, record.age_ns));
        if stamps.len() > 8192 {
            return Err("Select at most 8192 retained timestamps.".into());
        }
    }
    stamps.sort_unstable();
    let origin = stamps
        .first()
        .ok_or_else(|| format!("No retained frames under {folder}."))?
        .0;
    let mut pairs = Vec::new();
    let mut prior = None;
    for (ms, sequence, age) in stamps {
        let stamp = ms
            .checked_sub(origin)
            .and_then(|n| n.checked_mul(1_000_000))
            .ok_or("Capture span exceeds the nanosecond clock.")?;
        let at = (stamp as u64)
            .checked_add(age)
            .ok_or("Frame arrival overflow.")?;
        if prior.is_some_and(|(t, q, r)| t >= stamp || q >= sequence || r > at) {
            return Err(
                "Duplicate, reordered or unresolved frame timing. Choose a continuous capture."
                    .into(),
            );
        }
        pairs.push((at, stamp));
        prior = Some((stamp, sequence, at));
    }
    Ok(Model::Frames(pairs))
}

fn selection(s: &Session, inputs: &mut Inputs, words: &[&str]) -> Result<Model, String> {
    Ok(match words {
        ["loop"] => Model::Loop,
        ["slab", initial, capacity, biot, film, ambient] => Model::Slab([
            number(initial)?,
            number(capacity)?,
            number(biot)?,
            number(film)?,
            number(ambient)?,
        ]),
        ["firmware", file, limit] => {
            let image = if *file == "laboratory" {
                counter::ELF.to_vec()
            } else {
                if !file.ends_with("/build/emulation.elf") {
                    return Err(
                        "Choose the controller's retained build/emulation.elf or laboratory."
                            .into(),
                    );
                }
                inputs.add(s, file)?;
                let member = s.sources().get(*file).ok_or("Missing Laboratory image.")?;
                for dependency in &member.inputs {
                    inputs.add(s, dependency)?;
                }
                if member.producer.is_none() || member.inputs.is_empty() {
                    return Err(
                        "This image has no retained emulation producer or source list.".into(),
                    );
                }
                use lince_ailuros::firmware::record;
                let folder = file
                    .strip_suffix("build/emulation.elf")
                    .ok_or("Missing controller folder.")?;
                let path = format!("{folder}{}", record::EMULATION_FILE);
                inputs.add(s, &path)?;
                let evidence =
                    record::Emulation::read(s.bytes_of(&path).ok_or("Missing emulation record.")?)?;
                if evidence.project != s.project().0
                    || format!("firmware/{}/", evidence.folder) != folder
                    || evidence.elf_sha384 != record::digest(&member.bytes)
                    || evidence.target != lince_ailuros::project::c3::emulation::TARGET
                    || evidence.sources.is_empty()
                {
                    return Err(
                        "This RV32I image belongs to a different controller, project or source."
                            .into(),
                    );
                }
                for (path, digest) in &evidence.sources {
                    inputs.add(s, path)?;
                    if s.sources()
                        .get(path)
                        .is_none_or(|member| member.digest != *digest)
                    {
                        return Err(format!(
                            "The saved firmware predates {path}. Select a current RV32I image."
                        ));
                    }
                }
                member.bytes.clone()
            };
            Model::Firmware(
                image,
                limit.parse().map_err(|_| "State an instruction budget.")?,
            )
        }
        ["pad"] => Model::Pad,
        ["body", width, height] => {
            let size = [number(width)?, number(height)?];
            if !size.iter().all(|d| (1e-6..=1e4).contains(d)) {
                return Err("Give positive, bounded body dimensions in m.".into());
            }
            Model::Body(size)
        }
        ["frames"] => Model::Frames(vec![]),
        ["frames", placement, session] => return frames(s, inputs, placement, session),
        [kind, a, b, value] if matches!(*kind, "resistor" | "voltage" | "current") => {
            let kind = match *kind {
                "voltage" => electrical::Kind::Voltage,
                "current" => electrical::Kind::Current,
                _ => electrical::Kind::Resistance,
            };
            Model::Branch(kind, [(*a).into(), (*b).into()], number(value)?)
        }
        _ => return Err(format!("Unknown model or arguments · {}", words.join(" "))),
    })
}

impl Plan {
    pub fn read(s: &Session, c: &Config, inputs: &mut Inputs) -> Result<Self, String> {
        use lince_ailuros_project::coupled::recipe::{self, Recipe};
        inputs.add(s, &recipe::path(&c.recipe)?)?;
        for p in [
            lince_ailuros_project::scene::PATH,
            lince_ailuros_project::connectors::PATH,
        ] {
            if s.bytes_of(p).is_some() {
                inputs.add(s, p)?;
            }
        }
        let recipe = Recipe::read(s, &c.recipe)?;
        if let Some(path) = &recipe.source.recording {
            inputs.add(s, path)?
        }
        let graph = recipe.graph(s)?;
        if graph.nodes.len() > 128 || graph.edges.len() > 1024 {
            return Err("Use at most 128 devices and 1024 bindings per clock study.".into());
        }
        let trace = recipe.source.input(s)?;
        let mut models = BTreeMap::new();
        for spec in instructions(&c.models) {
            let (key, model) = spec
                .split_once('=')
                .ok_or("Write each model as key=model parameters.")?;
            let n = graph
                .nodes
                .iter()
                .find(|n| n.name == key.trim())
                .ok_or_else(|| format!("No placement keyed {key}."))?;
            let model = selection(s, inputs, &model.split_whitespace().collect::<Vec<_>>())
                .map_err(|e| format!("{} · {e}", n.name))?;
            if models.insert(n.device, model).is_some() {
                return Err(format!("Choose one adapter for {}.", n.name));
            }
        }
        let mut names = BTreeMap::new();
        for pair in instructions(&c.ports) {
            let (key, local) = pair
                .split_once('=')
                .ok_or("Write a mapping as key.port=local name.")?;
            let end = endpoint(&graph, key.trim())?;
            if local.trim().is_empty() || names.insert(end, local.trim().into()).is_some() {
                return Err(format!("Choose one local port for {key}."));
            }
        }
        for n in &graph.nodes {
            if !models.contains_key(&n.device) {
                return Err(format!("Choose a model for {}.", n.name));
            }
        }
        Ok(Self {
            graph,
            trace,
            names,
            models,
        })
    }
    pub fn launch(
        &mut self,
        choice: Option<&super::choices::Choice>,
    ) -> Result<(Compiled, Launched), String> {
        let mut adapters = BTreeMap::<DeviceId, Solver>::new();
        let ohms = *self
            .trace
            .metadata
            .assumptions
            .get("loop_ohm")
            .ok_or("Missing resistance.")?;
        for n in &mut self.graph.nodes {
            let model = self
                .models
                .get(&n.device)
                .ok_or_else(|| format!("Missing model for {}.", n.name))?;
            n.model_hash = model.revision(ohms, choice.filter(|c| c.target == n.device));
            if matches!(model, Model::Branch(..)) {
                continue;
            }
            let incoming = n
                .interface
                .ports
                .iter()
                .filter(|p| matches!(p.kind, Kind::Terminal(_)))
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>();
            if !incoming.is_empty() {
                return Err(format!(
                    "{} has physical terminals {}. Select a two-terminal solver for this device.",
                    n.name,
                    incoming.join(", ")
                ));
            }
            let solver: Solver = match model {
                Model::Loop if choice.is_some_and(|c| c.target == n.device) => {
                    choice.ok_or("No choice.")?.adapter(ohms)?
                }
                Model::Loop => Box::new(IdealLoad::new(ohms).map_err(|e| format!("Loop · {e:?}"))?),
                Model::Slab([k, c, biot, film, ambient]) => {
                    Box::new(Thermal::new(&[*k; 3], *c, *biot, 0., *film, *ambient)?)
                }
                Model::Firmware(elf, limit) => Box::new(Firmware::new(elf, *limit)?),
                Model::Pad => Box::new(
                    lince_mixed_signal::firmware_pin::Pin::new(u64::from(n.device.0) + 1)?
                        .into_circuit(),
                ),
                Model::Body([width, height]) => {
                    let mut body = DynamicsDomain::new(
                        &n.name,
                        n.device.0,
                        lince_wire::WorldSettings::default(),
                    );
                    body.push(WorldCmd::AddBody {
                        row: 1,
                        spec: lince_wire::BodySpec::card(0., 0., *width, *height),
                    });
                    n.owns_inertia.insert(n.name.clone());
                    Box::new(body)
                }
                Model::Frames(_) => Box::new(FrameClock::default()),
                Model::Branch(..) => return Err("Branch must be in its physical network.".into()),
            };
            // Scene ports initially declare every dependency. Resolve the
            // selected model's exact dependency graph before checking cycles.
            let mut ports = BTreeMap::new();
            for p in &n.interface.ports {
                let e = End {
                    device: n.device,
                    port: p.id,
                };
                let name = self.names.get(&e).unwrap_or(&p.name);
                let Some(i) = solver.ports().iter().position(|port| port.name == *name) else {
                    let available = solver
                        .ports()
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>();
                    return Err(format!(
                        "{}.{} needs a local name. Choose from {}.",
                        n.name,
                        p.name,
                        available.join(", ")
                    ));
                };
                if ports.insert(i as u16, p.id).is_some() {
                    return Err(format!("{} uses {name} twice.", n.name));
                }
            }
            Arc::make_mut(&mut n.interface).feedthrough = solver
                .feedthrough()
                .into_iter()
                .filter_map(|(a, b)| Some((*ports.get(&a)?, *ports.get(&b)?)))
                .collect();
            adapters.insert(n.device, solver);
        }
        let compiled = compile(&self.graph).map_err(refusals)?;
        for group in &compiled.groups {
            let first = *group.first().ok_or("Empty physical group.")?;
            if group.len() == 1 && adapters.contains_key(&first) {
                continue;
            }
            let mut branches = Vec::new();
            for device in group {
                let n = self
                    .graph
                    .nodes
                    .iter()
                    .find(|n| n.device == *device)
                    .ok_or("Missing grouped device.")?;
                let Some(Model::Branch(kind, [a, b], value)) = self.models.get(device) else {
                    return Err(format!("{} must share the physical solver.", n.name));
                };
                if n.interface
                    .ports
                    .iter()
                    .filter(|p| p.direction == Direction::Terminal)
                    .count()
                    != 2
                {
                    return Err(format!(
                        "{} needs exactly two connected electrical terminals.",
                        n.name
                    ));
                }
                let node = |name: &str| -> Result<u64, String> {
                    let p = n
                        .interface
                        .ports
                        .iter()
                        .find(|p| p.name == name)
                        .ok_or_else(|| format!("{}.{} is missing.", n.name, name))?;
                    let e = End {
                        device: *device,
                        port: p.id,
                    };
                    if self.names.contains_key(&e) {
                        return Err(format!(
                            "Use the terminal name {}.{} in the model itself.",
                            n.name, name
                        ));
                    }
                    compiled
                        .nodes
                        .iter()
                        .position(|n| n.domain == Domain::Electrical && n.ends.contains(&e))
                        .map(|i| i as u64 + 1)
                        .ok_or_else(|| format!("Open terminal {}.{}.", n.name, name))
                };
                branches.push(electrical::Branch {
                    key: n.name.clone(),
                    a: node(a)?,
                    b: node(b)?,
                    kind: *kind,
                    value: *value,
                });
            }
            adapters.insert(first, Box::new(electrical::Circuit::new(branches)?));
        }
        let mut run = compiled
            .launch_named(&self.graph, adapters, &self.names)
            .map_err(refusals)?;
        // Initialise physical levels, including a constant supply and an
        // undriven GPIO. A timestamp has no initial frame to deliver.
        let mut levels = BTreeSet::new();
        for n in &self.graph.nodes {
            for p in n
                .interface
                .ports
                .iter()
                .filter(|p| p.direction == Direction::Out && matches!(p.kind, Kind::Signal(_)))
            {
                levels.insert(
                    run.ports[&End {
                        device: n.device,
                        port: p.id,
                    }],
                );
            }
        }
        run.authority
            .initialize_levels(&levels)
            .map_err(|e| e.to_string())?;
        Ok((compiled, run))
    }
    pub fn name(&self, node: &NodeSpec, port: u16) -> String {
        let key = End {
            device: node.device,
            port,
        };
        self.names
            .get(&key)
            .cloned()
            .or_else(|| node.interface.port(port).map(|p| p.name.clone()))
            .unwrap_or_default()
    }
}
