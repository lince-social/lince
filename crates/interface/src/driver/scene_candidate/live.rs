//! The model sees a generation Job only. Every preview is disposable. Accepted
//! neighbourhoods have independent, reopenable stores and immutable baselines.
use super::{
    Capabilities, Coordinate, Desk, Job, ModelStore, Operation, Request, Text, Worker,
    generation as gen_scene,
};
use crate::{
    driver::furnish_room::live::Setup,
    generated_review::{Review, merge},
    scene_doc::network::Backend,
};
use cell::fiote::{
    Host,
    physical_workspace::{SceneCapabilities, SceneSeed, WorkspaceModel},
};
use lince_content::{
    reactive::RtExt,
    rows::NodeIdx,
    style::{LayoutStyle, Sizing},
    world::World,
};
use lince_controls::look;
use lince_journal::model::delegation::room::Room;
use lince_scene::{
    Pid,
    doc::{Document, Placement, Pose},
    ids::{RevisionId, SlotId},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};
use tokio::runtime::Handle;

struct Fiote {
    handle: Handle,
    host: Arc<Host>,
    model: WorkspaceModel,
    person: String,
    support: SceneCapabilities,
    closed: tokio::sync::watch::Receiver<bool>,
}

fn describe(support: SceneCapabilities) -> String {
    let operations = support.operations.map_or_else(
        || "unknown".to_owned(),
        |ops| {
            if ops.is_empty() {
                "none".into()
            } else {
                ops.join(", ")
            }
        },
    );
    let seed = match support.seed {
        SceneSeed::Unknown => "unknown, no seed will be sent",
        SceneSeed::Unsupported => "unsupported by this adapter",
        SceneSeed::RequestOnly => "optional sampling parameter, determinism unconfirmed",
        SceneSeed::Reproducible => "repeatable recipes declared by adapter",
    };
    format!("Provider operations · {operations}\nSeed · {seed}")
}

fn generation_report(worker: &Fiote, candidate: &gen_scene::Candidate) -> String {
    let mut operations = BTreeMap::new();
    for op in candidate
        .recipe
        .lines()
        .filter_map(|line| line.split_whitespace().next())
    {
        if !op.starts_with('#') {
            *operations.entry(op).or_insert(0usize) += 1;
        }
    }
    let operations = operations
        .into_iter()
        .map(|(op, count)| format!("{op} × {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    let seed = match (candidate.method.seed, candidate.method.reproducible) {
        (None, _) => "none requested".into(),
        (Some(n), true) => format!("{n}, provider declares repeatability"),
        (Some(n), false) => format!("{n} requested, provider application unconfirmed"),
    };
    format!(
        "{}\nObserved · {operations} · {} repairs · seed {seed}",
        describe(worker.support),
        candidate.attempts.saturating_sub(1)
    )
}

impl Worker for Fiote {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            model: self.model.provider.as_str().into(),
            version: "recipe 1".into(),
            modalities: vec!["prompt".into()],
            // A text-only provider need not advertise recipe operations.
            // In that case the worker still validates its own grammar.
            operations: gen_scene::OPERATIONS
                .iter()
                .copied()
                .filter(|op| self.support.operations.is_none_or(|ops| ops.contains(op)))
                .map(Text::from)
                .collect(),
            relations: gen_scene::RELATIONS
                .iter()
                .copied()
                .map(Text::from)
                .collect(),
            max_objects: gen_scene::MAX_OBJECTS,
            seeded: self.support.seed == SceneSeed::Reproducible,
        }
    }
    fn generate(&mut self, job: &Job) -> Result<Text, Text> {
        if !(1..=1 + gen_scene::MAX_REPAIRS).contains(&job.attempt) || *self.closed.borrow() {
            return Err("Scene generation grant ended".into());
        }
        let input = json!({"prompt":job.prompt.as_ref(),"units":job.units,"target_box":job.size,
            "assets":job.assets.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
            "landmarks":job.landmarks.iter().map(|(key,p)|(key.as_ref(),p)).collect::<Vec<_>>(),
            "seed":job.seed,"errors":job.failures.iter().map(AsRef::as_ref).collect::<Vec<&str>>()});
        let prompt = format!(
            "Produce plain recipe lines only. At most 32 objects and 8192 bytes. Each line has the syntax place ASSET as KEY size WIDTH HEIGHT DEPTH RELATION. Use unique stable lowercase keys with hyphens, numbers and letters. RELATION is at X Z, against north|east|south|west, near EARLIER_KEY clearance METRES, or on EARLIER_KEY. Keep the supplied landmarks unchanged and allow at least 0.5 m clearance. Use only the listed assets. {input}"
        );
        let mut closed = self.closed.clone();
        self.handle.block_on(async {
            tokio::select! {
                biased;
                _ = closed.wait_for(|v| *v) => Err("Scene generation cancelled".to_owned()),
                reply = self.host.workspace_reply_checked(&self.model, &prompt, &[], job.seed, || async {
                    self.host.workspace_delegator(&self.person, &self.model).await?;
                    if *self.closed.borrow() {
                        return Err("Scene generation grant ended".into());
                    }
                    Ok(())
                }) => reply,
            }
        })
            .map(Text::from)
            .map_err(Text::from)
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Saved {
    frame: String,
    fountain: String,
    assets: Vec<String>,
    slots: BTreeMap<String, String>,
    prior: Option<String>,
    provider: String,
    #[serde(default)]
    generation: String,
    recipe: String,
    attempts: u32,
    lineage: BTreeMap<String, String>,
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}
fn id(key: &str) -> Result<Pid, String> {
    Pid::from_ulid(key).ok_or_else(|| "Invalid saved identity".into())
}
impl Saved {
    fn grant(&self) -> Result<Room, String> {
        Ok(Room {
            frame: SlotId(id(&self.frame)?),
            min: [0.; 3],
            max: [
                gen_scene::SQUARE_SIDE,
                gen_scene::SQUARE_HEIGHT,
                gen_scene::SQUARE_SIDE,
            ],
            assets: self
                .assets
                .iter()
                .map(|asset| id(asset).map(RevisionId))
                .collect::<Result<_, _>>()?,
        })
    }
}

struct Preview {
    head: String,
    candidate: gen_scene::Candidate,
    generator: Document,
    mappings: BTreeMap<String, String>,
    conflicts: Vec<String>,
    worker: Fiote,
}

struct Square {
    root: PathBuf,
    backend: Backend,
    preview: Option<Preview>,
    closed: tokio::sync::watch::Receiver<bool>,
}

enum Action {
    Capabilities(String),
    Generate {
        person: String,
        thread: String,
        prompt: String,
        seed: String,
    },
    Adopt(String),
    Move(String, f64),
    Undo,
    Open,
}

fn path(root: &Path, key: &str) -> Result<PathBuf, String> {
    if !nucleus::valid_uid(key, "square") {
        return Err("Invalid neighbourhood identity".into());
    }
    Ok(root.join(key))
}

impl Square {
    fn ensure_open(&self) -> Result<(), String> {
        if *self.closed.borrow() {
            Err("Scene generation grant ended".into())
        } else {
            Ok(())
        }
    }

    fn publish(&self, head: &str) -> Result<(), String> {
        self.ensure_open()?;
        path(&self.root, head)?;
        let mut temporary = tempfile::NamedTempFile::new_in(&self.root).map_err(err)?;
        temporary.write_all(head.as_bytes()).map_err(err)?;
        // Do not switch the accepted head if the review was closed during I/O.
        self.ensure_open()?;
        temporary.persist(self.root.join("current")).map_err(err)?;
        Ok(())
    }
    fn head(&self) -> Result<String, String> {
        let file = self.root.join("current");
        if file.exists() {
            return fs::read_to_string(file).map_err(err);
        }
        let uid = nucleus::new_uid("square");
        let dir = path(&self.root, &uid)?;
        let (doc, ids) = gen_scene::village_square();
        let grant = gen_scene::square_grant(&ids);
        ModelStore::create_dir(&dir.join("baseline"), doc.clone()).map_err(err)?;
        ModelStore::create_dir(&dir.join("scene"), doc).map_err(err)?;
        let meta = Saved {
            frame: ids.square.pid().ulid(),
            fountain: ids.fountain.pid().ulid(),
            assets: grant.assets.iter().map(|a| a.pid().ulid()).collect(),
            slots: BTreeMap::new(),
            prior: None,
            provider: String::new(),
            generation: String::new(),
            recipe: String::new(),
            attempts: 0,
            lineage: BTreeMap::new(),
        };
        fs::write(
            dir.join("review.json"),
            serde_json::to_vec(&meta).map_err(err)?,
        )
        .map_err(err)?;
        self.publish(&uid)?;
        Ok(uid)
    }

    fn apply(&mut self, action: Action) -> Result<String, String> {
        self.ensure_open()?;
        if let Action::Capabilities(thread) = &action {
            let (handle, host) = self.backend.provider()?;
            let model = handle.block_on(host.workspace_model(thread))?;
            let support = handle.block_on(host.workspace_scene_capabilities(&model))?;
            return Ok(format!("{}\n{}", model.provider, describe(support)));
        }
        let head = self.head()?;
        let dir = path(&self.root, &head)?;
        let mut meta: Saved =
            serde_json::from_slice(&fs::read(dir.join("review.json")).map_err(err)?)
                .map_err(err)?;
        let (mut store, _) = ModelStore::open_dir(&dir.join("scene")).map_err(err)?;
        if self.head()? != head {
            return Err("The neighbourhood changed. Reopen it.".into());
        }
        let room = meta.grant()?;
        let landmark = gen_scene::Landmark {
            slot: SlotId(id(&meta.fountain)?),
            size: gen_scene::FOUNTAIN,
        };
        match action {
            Action::Capabilities(_) => unreachable!(),
            Action::Generate {
                person,
                thread,
                prompt,
                seed,
            } => {
                self.preview = None;
                let (handle, host) = self.backend.provider()?;
                let model = handle.block_on(host.workspace_model(&thread))?;
                let support = handle.block_on(host.workspace_scene_capabilities(&model))?;
                let seed = match seed.trim() {
                    "" => None,
                    value
                        if matches!(
                            support.seed,
                            SceneSeed::RequestOnly | SceneSeed::Reproducible
                        ) =>
                    {
                        Some(u64::from(
                            value
                                .parse::<u32>()
                                .map_err(|_| "Enter a whole seed from 0 to 4294967295")?,
                        ))
                    }
                    _ => {
                        return Err(format!(
                            "{}\n{}\nClear the seed to continue.",
                            model.provider,
                            describe(support)
                        ));
                    }
                };
                let mut worker = Fiote {
                    handle,
                    host,
                    model,
                    person,
                    support,
                    closed: self.closed.clone(),
                };
                let request = Request {
                    prompt: &prompt,
                    room: &room,
                    landmarks: &[landmark],
                    seed,
                };
                let candidate =
                    gen_scene::generate(&store, Some(&mut worker), &request).map_err(|e| {
                        format!("{} · {e}\n{}", worker.model.provider, describe(support))
                    })?;
                self.ensure_open()?;
                let preview = candidate
                    .preview(&store)
                    .map_err(|e| format!("Invalid preview {e:?}"))?;
                if !candidate.landmarks_kept(preview.overlay.document()) {
                    return Err("Preview changed the Fountain".into());
                }
                let (base, _) = ModelStore::open_dir(&dir.join("baseline")).map_err(err)?;
                let mut generator = base.document().clone();
                for old in meta.slots.values() {
                    generator.placements.remove(&SlotId(id(old)?));
                }
                let mut mappings = BTreeMap::new();
                for object in &candidate.objects {
                    let slot = if let Some(old) = meta.slots.get(object.key.as_ref()) {
                        SlotId(id(old)?)
                    } else {
                        SlotId::generate()
                    };
                    mappings.insert(object.key.to_string(), slot.pid().ulid());
                    let mut placement = Placement::new(object.asset, Pose::at(object.at));
                    placement.parent = Some(candidate.frame);
                    generator.placements.insert(slot, placement);
                }
                let mut review = Review::default();
                merge(base.document(), &generator, store.document(), &mut review)?;
                let mut report = format!(
                    "Preview · {} · attempt {} · Fountain retained · conflicts {:?}\n{}",
                    worker.model.provider, candidate.attempts, review.conflicts, candidate.recipe
                );
                report.push_str(&format!("\n{}", generation_report(&worker, &candidate)));
                for object in &candidate.objects {
                    let slot = SlotId(id(&mappings[object.key.as_ref()])?);
                    if let Some(local) = store.document().placements.get(&slot) {
                        report.push_str(&format!(
                            "\n{} ({slot}) local {:?}, proposed {:?}",
                            object.key,
                            local.pose.metres(),
                            object.at.map(|v| v.metres)
                        ));
                    }
                }
                self.preview = Some(Preview {
                    head,
                    candidate,
                    generator,
                    mappings,
                    conflicts: review.conflicts,
                    worker,
                });
                return Ok(report);
            }
            Action::Adopt(choice) => {
                let preview = self.preview.as_ref().ok_or("Generate a preview first")?;
                if preview.head != head
                    || preview.candidate.target != store.revision()
                    || preview.candidate.seen != store.seen()
                {
                    return Err("The document changed. Generate a fresh preview.".into());
                }
                let worker = &preview.worker;
                worker
                    .handle
                    .block_on(worker.host.workspace_current(&worker.model))?;
                worker.handle.block_on(
                    worker
                        .host
                        .workspace_delegator(&worker.person, &worker.model),
                )?;
                let next = nucleus::new_uid("square");
                let target = path(&self.root, &next)?;
                let baseline = if meta.slots.is_empty() {
                    let mut scene =
                        ModelStore::create_dir(&target.join("scene"), store.document().clone())
                            .map_err(err)?;
                    let mut desk = Desk::default();
                    let grant = desk
                        .furnish(&scene, &worker.person, &worker.model.agent, room, 32)
                        .map_err(err)?;
                    let adopted = preview
                        .candidate
                        .adopt(&mut desk, &mut scene, &grant.id)
                        .map_err(err)?;
                    desk.save(&target.join("delegation")).map_err(err)?;
                    meta.slots = adopted
                        .slots
                        .into_iter()
                        .map(|(key, slot)| (key.to_string(), slot.pid().ulid()))
                        .collect();
                    scene.document().clone()
                } else {
                    let (base, _) = ModelStore::open_dir(&dir.join("baseline")).map_err(err)?;
                    let mut review = Review::default();
                    if choice == "local" || choice == "generated" {
                        for field in &preview.conflicts {
                            review.choices.insert(field.clone(), choice.clone());
                        }
                    } else {
                        review.choices = serde_json::from_str(&choice).map_err(err)?;
                    }
                    let accepted = merge(
                        base.document(),
                        &preview.generator,
                        store.document(),
                        &mut review,
                    )?;
                    if !review.conflicts.is_empty() {
                        return Err(format!("Choose each conflict once {:?}", review.conflicts));
                    }
                    if !preview.candidate.landmarks_kept(&accepted) {
                        return Err("Adoption would alter the Fountain".into());
                    }
                    ModelStore::create_dir(&target.join("scene"), accepted).map_err(err)?;
                    meta.lineage = review.lineage;
                    meta.slots = preview.mappings.clone();
                    preview.generator.clone()
                };
                ModelStore::create_dir(&target.join("baseline"), baseline).map_err(err)?;
                meta.provider = worker.model.provider.clone();
                meta.generation = generation_report(worker, &preview.candidate);
                meta.recipe = preview.candidate.recipe.to_string();
                meta.attempts = preview.candidate.attempts;
                meta.prior = Some(head.clone());
                fs::write(
                    target.join("review.json"),
                    serde_json::to_vec(&meta).map_err(err)?,
                )
                .map_err(err)?;
                if self.head()? != head {
                    return Err("Neighbourhood changed during review".into());
                }
                self.publish(&next)?;
                self.preview = None;
                drop(store);
                return self.apply(Action::Open);
            }
            Action::Move(key, delta) => {
                let slot = SlotId(id(meta
                    .slots
                    .get(&key)
                    .ok_or("Choose an adopted recipe key")?)?);
                let mut at = store
                    .document()
                    .placements
                    .get(&slot)
                    .ok_or("Unknown generated slot")?
                    .pose
                    .metres();
                at[0] += delta;
                let to = at.map(Coordinate::binary);
                if !room.contains(&to) {
                    return Err("Move outside the target box".into());
                }
                Desk::default()
                    .native(&mut store, &Operation::Move { target: slot, to })
                    .map_err(err)?;
            }
            Action::Undo => {
                let previous = meta.prior.as_deref().ok_or("No adoption to undo")?;
                let prior = path(&self.root, previous)?;
                ModelStore::open_dir(&prior.join("scene")).map_err(err)?;
                self.publish(previous)?;
                self.preview = None;
                drop(store);
                return self.apply(Action::Open);
            }
            Action::Open => {}
        }
        let mut report = format!(
            "Saved square · {} · {} · attempt {} · Fountain at {:?} m",
            store.revision().short(),
            meta.provider,
            meta.attempts,
            store
                .document()
                .placements
                .get(&landmark.slot)
                .ok_or("Missing Fountain")?
                .pose
                .metres()
        );
        if !meta.generation.is_empty() {
            report.push_str(&format!("\n{}", meta.generation));
        }
        for (key, slot) in &meta.slots {
            if let Some(p) = store.document().placements.get(&SlotId(id(slot)?)) {
                report.push_str(&format!("\n{key} · {slot} · {:?} m", p.pose.metres()));
            }
        }
        Ok(report)
    }
}

pub(crate) fn show(w: &mut World, page: NodeIdx) {
    let Some(setup) = w.ext::<Setup>() else {
        return;
    };
    let (stop, closed) = tokio::sync::watch::channel(false);
    w.on_cleanup(move |_| {
        stop.send_replace(true);
    });
    let busy = w.signal(false);
    let mut square = Square {
        root: setup.1.join("village"),
        backend: setup.0.clone(),
        preview: None,
        closed,
    };
    let status = w.signal(Arc::<str>::from(
        "A preview may send up to three model requests including repairs. Set your spending limit with the provider.",
    ));
    let poster = w.poster();
    let (tx, rx) = mpsc::sync_channel(1);
    let start = std::thread::Builder::new()
        .name("scene-recipes".into())
        .spawn(move || {
            while let Ok(action) = rx.recv() {
                let result = square.apply(action).unwrap_or_else(|e| e);
                poster.post(move |w| {
                    if w.peek(status).is_some() {
                        w.set(status, result.into());
                        w.set(busy, false);
                    }
                });
            }
        });
    if start.is_err() {
        look::label(
            w,
            page,
            look::BODY,
            look::INK,
            "The generation worker could not start.",
        );
        return;
    }
    let field = |w: &mut World, name: &str, default: &str| {
        look::input(
            w,
            page,
            LayoutStyle::default().w(Sizing::Fill(1.)),
            name,
            default,
            1024,
        )
    };
    look::paragraph(
        w,
        page,
        look::SMALL,
        look::MUTED,
        "Recipe grammar · place with at, near, against or on · 32 objects. Each preview authorizes one request and up to two repairs. Set a spending limit at the provider. Closing the panel cancels pending requests.",
    );
    let person = field(w, "Person UID", "");
    let thread = field(w, "Fiote conversation UID", "");
    let seed = field(w, "Optional sampling seed", "");
    let prompt = field(w, "Prompt", super::PROMPT);
    let key = field(w, "Object key", super::EDITED);
    let choice = field(
        w,
        "Conflict choices, local, generated or JSON by field",
        "{}",
    );
    let button = |w: &mut World, title: &str, action: Box<dyn Fn(&World) -> Action>| {
        let tx = tx.clone();
        look::button(w, page, title, move |w| {
            if w.peek(busy) != Some(false) {
                return;
            }
            let message = if tx.try_send(action(w)).is_ok() {
                w.set(busy, true);
                "Opening the requested scene operation…"
            } else {
                "Scene worker busy"
            };
            w.set(status, message.into());
        });
    };
    button(
        w,
        "Show provider capabilities",
        Box::new(move |w| Action::Capabilities(look::field_text(w, thread))),
    );
    button(
        w,
        "Preview or regenerate with Fiote",
        Box::new(move |w| Action::Generate {
            person: look::field_text(w, person),
            thread: look::field_text(w, thread),
            prompt: look::field_text(w, prompt),
            seed: look::field_text(w, seed),
        }),
    );
    button(
        w,
        "Adopt reviewed square",
        Box::new(move |w| Action::Adopt(look::field_text(w, choice))),
    );
    for (name, delta) in [("Move object +0.5 m", 0.5), ("Move object −0.5 m", -0.5)] {
        button(
            w,
            name,
            Box::new(move |w| Action::Move(look::field_text(w, key), delta)),
        );
    }
    button(
        w,
        "Open accepted square offline",
        Box::new(|_| Action::Open),
    );
    button(w, "Undo adoption", Box::new(|_| Action::Undo));
    look::value_label(
        w,
        page,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        "Scene review",
        move |w| w.get(status),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_the_review_rejects_queued_actions_and_publication_of_another_head() {
        let root = tempfile::tempdir().unwrap();
        let (stop, closed) = tokio::sync::watch::channel(false);
        let mut square = Square {
            root: root.path().into(),
            closed,
            preview: None,
            backend: Backend::default(),
        };
        let original = square.head().unwrap();
        let report = square.apply(Action::Open).unwrap();
        assert!(report.contains("Fountain at"));
        stop.send_replace(true);
        assert!(square.publish(&nucleus::new_uid("square")).is_err());
        for action in [
            Action::Adopt("generated".into()),
            Action::Move("bench".into(), 1.),
            Action::Undo,
        ] {
            assert_eq!(
                square.apply(action).unwrap_err(),
                "Scene generation grant ended"
            );
        }
        assert_eq!(square.head().unwrap(), original);
    }
}
