//! Local operator's native scene and site journal. Branches and candidates
//! use the same canonical identities as the Cell. The model is a full
//! editable Scene document, so nested placements and exact shape histories
//! survive reopening. A Workspace import is a fork of its saved scene.
mod edits;
mod experiment;
mod native;
pub(super) use native::WorkspacePreview;
mod occupied;
mod simulation;
mod workspace;
pub(crate) use occupied::occupied_args;
use occupied::Publication;
use engine::{
    Engine,
    geist::{Intent, Lease, Owner},
};
use lince_content::jobs::Poster;
use lince_journal::model::ModelStore;
use lince_laboratory::geist::{
    Digest,
    adoption::{Branch, Product},
    control::{Binding, Command, Deployment, Feature, model::Model, store::Snapshot},
    site::project::{
        self, Candidate, NativeReview, Operation, Reply, Request, Selection, Verified,
    },
};
use lince_scene::{Pid, doc::Document};
use lince_worker::{Cancel, Launcher};
use nucleus::geist::Call;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

// The packaged desktop also registers the element-preserving model importer.
fn launcher(scratch: &Path) -> Result<Launcher, String> {
    #[cfg(test)]
    if let Some(worker) = std::env::var_os("LINCE_MCP_TEST_BIN")
        .or_else(||std::env::var_os("LINCE_GEIST_TEST_WORKER")) {
        return Ok(Launcher::new(worker, vec![lince_worker::CHILD_COMMAND.into()], scratch));
    }
    Launcher::this_program(scratch).map_err(error)
}

fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn digest(t: &impl Serialize) -> Result<Digest, String> {
    nucleus::json::sha256(t).map_err(error)
}
fn name(t: &impl Serialize) -> Result<String, String> {
    nucleus::json::sha256_hex(t).map_err(error)
}
fn now() -> i64 {
    nucleus::execution::now().timestamp_millis()
}

const MEMBERS: &[&str] = &[
    "project",
    "scene",
    "imported",
    "desk",
    "capture",
    "channels",
    "experiment",
    "survey",
    "writeback",
    "preview",
    "keep",
    "undo",
];
const LIMIT: u64 = 64 << 20;

pub(crate) fn attach(engine: &Arc<Engine>, data: &Path, poster: Poster) -> Result<Lease, String> {
    let root = utils::config::lince_data_dir()
        .unwrap_or_else(|| data.to_owned())
        .join("geist")
        .join("v1")
        .join(name(&Option::<String>::None)?);
    engine.behaviors.attach(
        "design".into(),
        Arc::new(Design {
            root,
            engine: Arc::downgrade(engine),
            poster,
            simulations: simulation::Registry::default(),
            capacity: Arc::new(tokio::sync::Semaphore::new(4)),
        }),
    )
}

struct Design {
    root: PathBuf,
    engine: std::sync::Weak<Engine>,
    poster: Poster,
    simulations: simulation::Registry,
    capacity: Arc<tokio::sync::Semaphore>,
}

struct Stop(Arc<Cancel>);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

#[async_trait::async_trait]
impl Owner for Design {
    async fn handle(&self, actor: Option<&str>, intent: Intent) -> Result<Value, String> {
        if actor.is_some() {
            return Err("Design belongs to the local operator".into());
        }
        match intent {
            Intent::Describe(ref member) => return describe(member.as_deref()),
            Intent::Release(ref binding) => return self.simulations.release(binding).await,
            _ => {}
        }
        let permit = self
            .capacity
            .clone()
            .try_acquire_owned()
            .map_err(|_| "Native scene owner busy")?;
        let engine = self.engine.upgrade().ok_or("The local Cell closed")?;
        let permission = if matches!(&intent, Intent::Check(_) | Intent::Apply { .. }) {
            "record:update"
        } else {
            "record:read"
        };
        engine
            .require_permission(None, permission)
            .await
            .map_err(error)?;
        if simulation::handles(&intent) {
            return Box::pin(simulation::dispatch(&self.simulations, intent)).await;
        }
        let cell = store::cells::local(&engine.store.pool)
            .await
            .map_err(error)?
            .ok_or("Local Cell unavailable")?;
        let root = self.root.clone();
        let poster = self.poster.clone();
        let cancel = Arc::new(Cancel::new().map_err(error)?);
        let _cancel = Stop(cancel.clone());
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if let Intent::Discover(args) = &intent {
                return discover(&root, args);
            }
            let (call, decision) = match intent {
                Intent::Read(call) => (call, Decision::Read),
                Intent::Check(call) => (call, Decision::Check),
                Intent::Apply {
                    call,
                    guard,
                    ticket,
                    expires_at_ms,
                    ..
                } => (
                    call,
                    Decision::Apply {
                        guard,
                        ticket,
                        expires_at_ms,
                    },
                ),
                _ => return Err("Unavailable design intent".into()),
            };
            call.validate()?;
            if call.owner != "design"
                || call.version != 1
                || (!call.part.is_empty() && call.member != "imported" && !call.member.starts_with("imported/"))
                || call.subject.trim().is_empty()
                || call.subject.len() > 512
                || (!MEMBERS.contains(&call.member.as_str()) && !edits::known(&call.member))
            {
                return Err("Use a version 1 design member with a site branch as subject".into());
            }
            if matches!(decision, Decision::Read)
                == (matches!(call.member.as_str(), "keep" | "undo" | "writeback") || edits::known(&call.member))
            {
                return Err("Use a reviewed action for design changes".into());
            }
            if call.member == "desk" || call.member.starts_with("desk/") {
                return edits::invoke(&poster, call, decision, cancel);
            }
            let actor = digest(&(&cell.uid, Option::<String>::None, &call.subject))?;
            let key = name(&call.subject)?;
            let args = if call.args.is_null() {
                json!({})
            } else {
                call.args.clone()
            };
            if call.member == "experiment" {
                let task: experiment::Course = serde_json::from_value(args).map_err(error)?;
                return task.run(&root, &cancel);
            }
            let mut args = args;
            if call.member == "survey"
                && args["observation"]["pin"].is_object()
                && args["observation"]["pin"]["digest"].is_null()
            {
                let source: project::Source =
                    serde_json::from_value(args["observation"]["source"].clone()).map_err(error)?;
                args["observation"]["pin"]["digest"] = json!(source.fingerprint()?);
            }
            let args: Arguments = if call.member.starts_with("imported/") {
                Arguments::default()
            } else {
                serde_json::from_value(args).map_err(error)?
            };
            let operation = Work {
                engine,
                dir: root.join("designs").join(&key),
                site: root.join("sites").join(&key),
                root,
                actor,
                poster,
                cancel,
                call,
                decision,
                args,
            };
            operation.perform()
        })
        .await
        .map_err(error)?
    }
}

fn describe(member: Option<&str>) -> Result<Value, String> {
    if member.is_some_and(|m| !MEMBERS.contains(&m) && !simulation::known(m) && !edits::known(m)) {
        return Err("Unknown design member".into());
    }
    Ok(json!({
        "owner":"design","version":1,"members":MEMBERS,
        "simulation":simulation::describe(),
        "desk":edits::desk_schema(),
        "imported":edits::imported_schema(),
        "desk_subject":"Use the UID of a local Geist grant opened in the live desk. Positions are in metres. The grant and operation are checked again on confirmation.",
        "imported_subject":"Use a design branch and a part path of copy UID, optional node and optional primitive. Place with a local model asset ID and a new copy UID to import. Read imported with this UID to browse elements.",
        "subject":"Name of the local Laboratory site branch or private simulation",
        "reads":{
            "project":{"offset":0,"limit":64},
            "scene":{"offset":0,"limit":64},
            "capture":{"workspace":true,"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1.0,1.0,1.0]},
            "native_templates":[{"Joint":{"part":1,"name":"Shoulder","value":0.25}},{"Mount":{"part":1,"offset_m":0.1,"turn_degrees":0}},{"Pose":{"part":1,"local":[0,0,0],"rotation_xyzw":[0,0,0,1]}},{"Shape":{"part":1,"features":[{"Block":{"size":[0.4,0.05,0.03]}},{"Fillet":{"radius":0.005}}]}},{"Constrain":{"part":1,"parent":2,"name":"Shoulder","motion":"revolute","port":[0,0,0],"base":[0,0,0.1],"limits":[-1,1],"value":0}},{"Unconstrain":{"part":1,"name":"Shoulder"}}],
            "channels":{"fields":[{"name":"east","quantity":{"Centre":{"part":1,"axis":0}},"write":[-10,10]}]},
            "survey":{"observation":"Supply a registered source, time, coverage and grant. Omit the digest to pin the supplied source."},
            "experiment":{"cases":["One or more editable templates"],"role":"Optional actor","variant":"Teacher name","collect":false,"model":"Optional candidate model artifact"},
            "preview":{"candidate":"Full candidate ID from the site preview"}
        },
        "occupied":{"preview_or_keep":occupied_args(),
            "read_project":{"visit":["comparison","resume","viewer","package"],"offset":0,"limit":32},
            "scope":"Use a fresh branch. The study and optional registered observation pin the site. Extents are display proxies in metres keyed by imported lot. Only viewer returns a restricted summary."},
        "actions":{"keep":{"candidate":"The same site candidate ID"},"undo":{"head":"Current design head"},
            "writeback":{"part":1,"bounds":[[-10,-10,-10],[10,10,10]],"proxy_m":[1,1,1],"description":"Copy the selected pivot to the original open Workspace as a separate, undoable scene operation."}},
        "input":"Preview and keep accept a candidate, an inline input, or operations over the current project. With no payload they promote the current site. Use workspace on first adoption to fork the open saved scene. Use bounds and proxy_m to project existing occurrences.",
        "driving":"Reuse the fields from channels with either commands, a rule, or a local model artifact ID in model. A binding, ticks and a period_ns are optional. Commands map port indices to values.",
        "example":Request::example(),
        "operations":project::operations(),
        "templates":lince_laboratory::geist::scenarios::portable::drawings()?,
        "review":true,
    }))
}

fn private(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(path).map_err(error)
}

fn record(dir: &Path, filename: &str, subject: &str) -> Result<(), String> {
    let path = dir.join(filename);
    if path.is_file() {
        if load::<String>(&path)? != subject {
            return Err("Design name conflict".into());
        }
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(error)?;
    file.write_all(&serde_json::to_vec(subject).map_err(error)?)
        .map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    file.persist(&path).map_err(error)?;
    File::open(dir).and_then(|f| f.sync_all()).map_err(error)
}

fn discover(root: &Path, args: &Value) -> Result<Value, String> {
    if args.get("subject").is_some() {
        return describe(None);
    }
    let dir = root.join("designs");
    let mut names = Vec::new();
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(64).clamp(1, 256) as usize;
    if dir.is_dir() {
        for entry in fs::read_dir(&dir).map_err(error)? {
            let entry = entry.map_err(error)?;
            if !entry.file_type().map_err(error)?.is_dir() {
                continue;
            }
            let path = entry.path().join("name.json");
            if !path.is_file() {
                continue;
            }
            let key = load::<String>(&path)?;
            if name(&key)? == entry.file_name().to_string_lossy() {
                names.push(key);
            }
            if names.len() > 8192 {
                return Err("Design catalog exceeds the local index limit".into());
            }
        }
    }
    names.sort();
    let end = offset.saturating_add(limit).min(names.len());
    let designs = &names[offset.min(end)..end];
    Ok(
        json!({"owner":"design","members":MEMBERS,"branches":designs,"next":(end<names.len()).then_some(end)}),
    )
}

fn load<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "Missing local artifact")?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("Invalid local artifact".into());
    }
    let f = File::open(path).map_err(|_| "Cannot open local artifact")?;
    serde_json::from_reader(std::io::BufReader::new(f.take(LIMIT + 1))).map_err(error)
}

enum Decision {
    Read,
    Check,
    Apply {
        guard: Value,
        ticket: String,
        expires_at_ms: i64,
    },
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Arguments {
    occupied: Option<Box<occupied::Draft>>,
    visit: Option<occupied::Visit>,
    candidate: Option<String>,
    input: Option<Box<Request>>,
    operations: Option<Vec<Operation>>,
    native: Option<Vec<project::DesignCommand>>,
    head: Option<Digest>,
    fields: Vec<project::Field>,
    commands: Option<Vec<Command>>,
    model: Option<String>,
    rule: Option<String>,
    binding: Option<Binding>,
    period_ns: Option<u64>,
    ticks: Option<u32>,
    workspace: bool,
    bounds: Option<[[f64; 3]; 2]>,
    proxy_m: Option<[f64; 3]>,
    offset: usize,
    limit: Option<usize>,
    revision: Option<Digest>,
    part: Option<u64>,
    receipt: Option<u64>,
    observation: Option<Box<project::Observation>>,
    lot: Option<u64>,
    camera: Option<String>,
}

struct Work {
    engine: Arc<Engine>,
    root: PathBuf,
    dir: PathBuf,
    site: PathBuf,
    actor: Digest,
    poster: Poster,
    cancel: Arc<Cancel>,
    call: Call,
    decision: Decision,
    args: Arguments,
}

fn inventory(world: Option<&project::World>) -> Result<Value, String> {
    let Some(world) = world else {
        return Ok(Value::Null);
    };
    let stock = world.ledger.as_ref();
    let balances = stock.map(|l| l.balances()).transpose()?;
    Ok(
        json!({"revision":world.revision,"editable_parts":world.parts.len(),
        "terrain":world.terrain.as_ref().map(|t|t.size),
        "branch":stock.map(|l|l.branch()),"material_revision":stock.map(|l|l.revision()),
        "postings":stock.map(|l|l.postings().len()),"balances":balances,
        "holds":world.reservations.keys().collect::<Vec<_>>() }),
    )
}

fn open_model(root: &Path, id: &str) -> Result<Model, String> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid model identity".into());
    }
    let policy: Model = load(&root.join("artifacts").join(id))?;
    if name(&policy)? != id {
        return Err("The saved model changed".into());
    }
    Ok(policy)
}

impl Work {
    fn drive(&self, world: &project::World) -> Result<Operation, String> {
        let mut feature = world.feature(&self.args.fields)?;
        if let Some(commands) = &self.args.commands {
            feature.apply(commands)?;
            feature.release()?;
            return Ok(feature
                .review(world)?
                .map_or(Operation::Audit, Operation::Edit));
        }
        let schema = feature.schema()?;
        let binding = self.args.binding.clone().unwrap_or_else(|| {
            Binding::direct(&schema, self.args.period_ns.unwrap_or(1_000_000_000))
        });
        if self.args.period_ns.is_some_and(|p| p != binding.period_ns) {
            return Err("Binding and design period disagree".into());
        }
        binding.validate(&schema)?;
        let model = if let Some(id) = &self.args.model {
            open_model(&self.root, id)?
        } else {
            let rule = self
                .args
                .rule
                .as_deref()
                .ok_or("Supply commands, a rule or model for these fields")?;
            Model::rule(rule, binding.senses.len(), binding.outputs)?
        };
        Ok(Operation::Drive(Box::new(project::Drive {
            deployment: Deployment {
                schema,
                binding,
                model,
            },
            fields: self.args.fields.clone(),
            ticks: self.args.ticks.unwrap_or(1),
        })))
    }

    fn cancelled(&self) -> Result<(), String> {
        if self.cancel.is_cancelled()
            || matches!(&self.decision,Decision::Apply{expires_at_ms,..} if now()>=*expires_at_ms)
        {
            Err("Design request cancelled or expired".into())
        } else {
            Ok(())
        }
    }

    fn project(&self, branch: &Branch<'_>, head: Option<Digest>) -> Result<Option<Reply>, String> {
        let Some(root) = head else { return Ok(None) };
        let m = branch.manifest(root)?;
        if m.actor != self.actor {
            return Err("Design belongs to another operator".into());
        }
        if m.products.contains_key(&Product::Empty) {
            return Ok(None);
        }
        Reply::load(branch, root).map(Some)
    }

    fn read_project(&self, branch: &Branch<'_>, head: Option<Digest>) -> Result<Value, String> {
        let Some(project) = self.project(branch, head)? else {
            return Ok(json!({"head":head,"empty":true}));
        };
        if self.call.member == "channels" {
            let snapshot = Snapshot::capture(&project.world.feature(&self.args.fields)?)?;
            return Ok(json!({"head":head,"snapshot":snapshot}));
        }
        if let Some(id) = self.args.lot {
            let stock = project.world.ledger.as_ref().ok_or("No inventory")?;
            return Ok(
                json!({"head":head,"lot":stock.lot(id),"origins":stock.origins(id),
                "destinations":stock.destinations(id),"measurements":project.world.trace_mass(id)?}),
            );
        }
        if let Some(camera) = &self.args.camera {
            let layer = project
                .world
                .observations
                .get(camera)
                .ok_or("Unknown camera")?;
            let tracks = layer
                .tracks
                .iter()
                .skip(self.args.offset)
                .take(self.args.limit.unwrap_or(64).clamp(1, 256))
                .map(|(&id, t)| json!({"subject":id,"track":t,"masked":t.promoted && t.visible}))
                .collect::<Vec<_>>();
            return Ok(json!({"head":head,"pin":layer.pin,"tracks":tracks}));
        }
        if let Some(id) = self.args.part {
            return Ok(
                json!({"head":head,"part":project.world.parts.get(&id).ok_or("Missing part")?}),
            );
        }
        if let Some(step) = self.args.receipt {
            return serde_json::to_value(
                project
                    .receipts
                    .iter()
                    .find(|r| r.step == step)
                    .ok_or("Missing step receipt")?,
            )
            .map_err(error);
        }
        let world = &project.world;
        let offset = self.args.offset;
        let limit = self.args.limit.unwrap_or(64).clamp(1, 256);
        let parts = world
            .parts
            .values()
            .skip(offset)
            .take(limit)
            .collect::<Vec<_>>();
        let next = offset.saturating_add(parts.len());
        let receipts = project
            .receipts
            .iter()
            .map(|r| json!({"step":r.step,"revision":r.revision,"operation":r.operation}))
            .collect::<Vec<_>>();
        Ok(
            json!({"head":head,"name":world.owner,"revision":world.revision,"frame":world.frame,
            "parts":parts,"next":(next<world.parts.len()).then_some(next),"receipts":receipts,
            "material_revision":world.ledger.as_ref().map(|l|l.revision()),"reservations":world.reservations.keys().collect::<Vec<_>>() }),
        )
    }

    fn verified(
        &mut self,
        launcher: &Launcher,
        branch: &Branch<'_>,
        head: Option<Digest>,
        selection: Option<&Selection>,
    ) -> Result<Verified, String> {
        let drivers = usize::from(self.args.commands.is_some())
            + usize::from(self.args.model.is_some())
            + usize::from(self.args.rule.is_some());
        if drivers
            + usize::from(self.args.input.is_some())
            + usize::from(self.args.operations.is_some())
            + usize::from(self.args.candidate.is_some())
            > 1
        {
            return Err("Choose exactly one source for this design".into());
        }
        if drivers == 0
            && (!self.args.fields.is_empty()
                || self.args.binding.is_some()
                || self.args.period_ns.is_some()
                || self.args.ticks.is_some())
        {
            return Err("Supply commands, a rule or a model to drive the selected fields".into());
        }
        let subject = self.call.subject.clone();
        if let Some(id) = &self.args.candidate {
            if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("Invalid candidate identity".into());
            }
            let trial: Candidate = load(&self.root.join("artifacts").join(id))?;
            if trial.branch != subject || name(&trial)? != *id {
                return Err("Wrong branch or damaged candidate".into());
            }
            if trial.parent != head {
                return Err(
                    "Candidate is stale. To promote a site you already kept, omit candidate".into(),
                );
            }
            return trial.verify(launcher, &self.cancel);
        }
        let input = if let Some(input) = self.args.input.take() {
            *input
        } else {
            let world = match self.project(branch, head)? {
                Some(prior) => prior.world,
                None => selection
                    .ok_or("Choose a site candidate, input or saved scene capture")?
                    .world
                    .clone(),
            };
            let ops = if drivers == 1 {
                vec![self.drive(&world)?]
            } else {
                self.args
                    .operations
                    .take()
                    .unwrap_or_else(|| vec![Operation::Audit])
            };
            Request::new(world, ops)
        };
        Verified::preview(launcher, &self.cancel, subject, head, input)
    }

    fn perform(mut self) -> Result<Value, String> {
        self.cancelled()?;
        self.scope_occupied()?;
        let apply = matches!(self.decision, Decision::Apply { .. });
        let scratch = tempfile::tempdir().map_err(error)?;
        let model_dir = self.dir.join("model");
        let established = model_dir.join("chunks").is_dir();
        let mut saved = if self.args.workspace && !established {
            Some(native::Saved::open(&self.poster)?)
        } else {
            None
        };
        let mut model = if established {
            ModelStore::open_dir(&model_dir).map_err(error)?.0
        } else {
            let initial = native::initial(self.actor, saved.as_ref());
            ModelStore::create_dir(&scratch.path().join("model"), initial).map_err(error)?
        };
        let scratch_site = scratch.path().join("site");
        let site = if self.site.is_dir() || apply {
            if apply {
                private(&self.site)?;
            }
            self.site.clone()
        } else {
            scratch_site
        };
        let mut branch = Branch::open_model(&site, &model)?;
        let head = branch.head()?;
        let manifest = head.map(|h| branch.manifest(h)).transpose()?;
        if manifest.as_ref().is_some_and(|m| m.actor != self.actor) {
            return Err("Design belongs to another operator".into());
        }
        if !established
            && manifest
                .as_ref()
                .is_some_and(|m| m.products.contains_key(&Product::Journal))
        {
            return Err("Reopen the original design journal".into());
        }
        let tx = match &self.decision {
            Decision::Apply { ticket, guard, .. } => {
                let transaction = digest(&("design/1", self.actor, ticket))?;
                if let Some(root) = branch.published(self.actor, transaction)? {
                    let ops = branch.product(root, Product::Journal)?;
                    if guard["edit"] != json!(blake3::hash(&ops).to_string())
                        || guard["call"] != json!(name(&self.call)?)
                    {
                        return Err("Design ticket changed".into());
                    }
                    return Ok(json!({"head":root,"replayed":true}));
                }
                transaction
            }
            _ => digest(&("preview/1", self.actor, &self.call))?,
        };
        if self.args.workspace && established {
            if manifest
                .as_ref()
                .is_some_and(|m| m.products.contains_key(&Product::Journal))
                || model.seen() != 0
            {
                return Err(
                    "The design already has its own scene. Use a new branch to fork a Workspace"
                        .into(),
                );
            }
            let source = native::Saved::open(&self.poster)?;
            if native::initial(self.actor, Some(&source)) != *model.document() {
                return Err("Workspace copy differs from its source".into());
            }
            saved = Some(source);
        }
        if self.args.head.is_some_and(|r| Some(r) != head)
            || self.args.revision.is_some_and(|r| r != model.revision().0)
        {
            return Err("Design has changed. Refresh the scene and branch".into());
        }
        if let Some(view) = self.args.visit {
            return self.visit(&branch, head, view, scratch.path());
        }
        match self.call.member.as_str() {
            "scene" => return native::scene(&model, head, &self.args),
            "imported" => return self.inspect_copy(&model, head, scratch.path()),
            "project" | "channels" => return self.read_project(&branch, head),
            "survey" => {
                let obs = self
                    .args
                    .observation
                    .take()
                    .ok_or("Supply an observation")?;
                let camera = obs.pin.camera.clone();
                let world = self
                    .project(&branch, head)?
                    .map(|p| p.world)
                    .unwrap_or_else(|| {
                        project::World::empty(
                            &self.call.subject,
                            "east north up metres",
                            obs.pin.grant,
                        )
                    });
                let input = Request::new(world, vec![Operation::Observe(obs)]);
                let launcher = launcher(scratch.path())?;
                let reply = project::run(&launcher, &input, &self.cancel)?;
                let layer = reply.world.observations.get(&camera);
                return Ok(
                    json!({"head":head,"input":input,"source":reply.source,"layer":layer,"receipts":reply.receipts}),
                );
            }
            _ => {}
        }
        let mut selection = None;
        if self.call.member == "capture" || self.args.bounds.is_some() {
            let picked = native::capture(&model, self.actor, &self.args)?;
            if self.call.member == "capture" {
                let author = native::author(&model, &picked, &self.args)?;
                return Ok(
                    json!({"head":head,"revision":model.revision().0,"world":picked.world,"author":author}),
                );
            }
            selection = Some(picked);
        }
        if self.call.member == "writeback" {
            let project = self
                .project(&branch, head)?
                .ok_or("Keep the Workspace design first")?;
            let s = selection
                .as_ref()
                .ok_or("Include the selection bounds and proxy dimensions")?;
            return self.writeback(&model, head.ok_or("Missing head")?, s, &project.world);
        }
        let (review, source, impact) = if self.call.member.starts_with("imported/") {
            self.copy_edit(&model, &branch, head, tx, scratch.path())?
        } else if let Some(draft) = self.args.occupied.take() {
            let launcher = launcher(scratch.path())?;
            self.occupied(*draft, &launcher, &branch, &model, head, tx)?
        } else if self.call.member == "undo" {
            let expected = self.args.head.ok_or("Choose the current head to undo")?;
            let prior = manifest.as_ref().and_then(|m| m.parent);
            let impact = if apply {
                Value::Null
            } else {
                json!({"before":inventory(self.project(&branch,head)?.as_ref().map(|p|&p.world))?,
                       "after":inventory(self.project(&branch,prior)?.as_ref().map(|p|&p.world))?})
            };
            (
                Publication::Native(NativeReview::undo(&branch, &model, expected, self.actor, tx)?),
                None,
                impact,
            )
        } else if let Some(actions) = self.args.native.take() {
            if self.args.input.is_some()
                || self.args.candidate.is_some()
                || self.args.operations.is_some()
                || self.args.rule.is_some()
                || self.args.model.is_some()
                || self.args.commands.is_some()
                || !self.args.fields.is_empty()
            {
                return Err("Review native commands separately from a private site trial".into());
            }
            let picked = selection
                .as_ref()
                .ok_or("Select the native scene bounds and proxy size")?;
            let prior = self.project(&branch, head)?;
            let world = prior.as_ref().map_or(&picked.world, |p| &p.world);
            let launcher = launcher(scratch.path())?;
            let (result, review) = picked.revise(
                &launcher,
                &self.cancel,
                &model,
                &branch,
                self.call.subject.clone(),
                head,
                self.actor,
                tx,
                world,
                &actions,
            )?;
            let c = result.candidate();
            let impact = if apply {
                Value::Null
            } else {
                let edits=c.reply.world.parts.iter().filter(|(id,p)|world.parts.get(*id).is_some_and(|old|old.revision!=p.revision))
                    .map(|(_,p)|json!({"part":p.id,"name":p.name,"centre_m":p.centre_m,"bounds_m":p.extent_m})).collect::<Vec<_>>();
                json!({"affected":edits})
            };
            (Publication::Native(review), Some(name(c)?), impact)
        } else {
            let launcher = launcher(scratch.path())?;
            let result = self.verified(&launcher, &branch, head, selection.as_ref())?;
            let candidate = result.candidate();
            if candidate
                .input
                .world
                .parts
                .values()
                .any(|p| matches!(p.origin, project::Origin::Document { .. }))
                && selection.is_none()
            {
                return Err(
                    "Include the selected native occurrence bounds and proxy dimensions".into(),
                );
            }
            let review = result.review(&branch, &model, selection.as_ref(), self.actor, tx)?;
            let impact = if apply {
                Value::Null
            } else {
                json!({"before":inventory(Some(&candidate.input.world))?,"after":inventory(Some(&candidate.reply.world))?})
            };
            (Publication::Native(review), Some(name(candidate)?), impact)
        };
        self.cancelled()?;
        let operations = review.operations();
        let doc = model.document().id.pid().ulid();
        let guard = json!({"head":head,"document":doc,"revision":model.revision().0,"seen":model.seen(),
            "edit":blake3::Hash::from_bytes(review.operations_digest()).to_string(),
            "source":source,"call":name(&self.call)?,
            "workspace":saved.as_ref().map(|s|s.revision()),
        });
        match &self.decision {
            Decision::Read | Decision::Check => {
                let offset = self.args.offset;
                let limit = self.args.limit.unwrap_or(64).clamp(1, 256);
                let rows = operations
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(native::operation)
                    .collect::<Vec<_>>();
                let next = offset.saturating_add(rows.len());
                return Ok(
                    json!({"guard":guard,"review":true,"impact":impact,"operations":rows,"count":operations.len(),"next":(next<operations.len()).then_some(next)}),
                );
            }
            Decision::Apply {
                guard: expected, ..
            } if expected != &guard => return Err("Native design review changed".into()),
            _ => {}
        }
        if let Some(fork) = &saved {
            fork.current(&self.poster)?;
        }
        self.cancelled()?;
        private(&self.dir)?;
        if !established {
            let initial = model.document().clone();
            drop(model);
            model = ModelStore::create_dir(&model_dir, initial).map_err(error)?;
        }
        record(&self.dir, "name.json", &self.call.subject)?;
        if let Some(fork) = &saved {
            record(&self.dir, "workspace.json", &fork.source())?;
        }
        let next = review.keep(&mut branch, &mut model, |m, _| {
            if m.actor != self.actor || m.parent != head {
                return Err("Native owner changed".into());
            }
            if let Some(fork) = &saved {
                fork.current(&self.poster)?;
            }
            tokio::runtime::Handle::current()
                .block_on(self.engine.require_permission(None, "record:update"))
                .map_err(error)?;
            self.cancelled()
        })?;
        Ok(
            json!({"owner":"design","head":next,"parent":head,"document":doc,
            "revision":model.revision().0,"sequence":model.seen(),"operations":operations.len(),"replayed":false}),
        )
    }
}
