//! Simulation jobs and their controls belong to the Cell which opened the Castle.
mod cycles;
mod evidence;
mod runner;
mod source;

use super::super::{Adapter, runs::RunCtx};
use crate::bus::{MutationId, Progress, Reply};
use engine::file_grants::{GrantToken, Mode, Scope};
use lince_spaces::simulation::{Answer, Command, Folder, Operation, PREFIX};
use runner::{Control, Job};
use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, watch};

struct CheckForm {
    set_name: String,
    saved: Option<nucleus::simulation::CheckSet>,
}
struct RecordForm {
    record: String,
}
struct SimulationCastle {
    scenario: source::Source,
    current_database: bool,
    source_directory: String,
    output_directory: String,
    run_directory: String,
    selected_cell: String,
    search_count: String,
    record_form: RecordForm,
    check_form: CheckForm,
    has_pending_transfers: bool,
}

type Sessions = Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<Control>>>>;
#[derive(Clone)]
pub(in crate::adapter) struct Service {
    directory: Option<PathBuf>,
    sessions: Sessions,
}
impl Service {
    pub(in crate::adapter) fn new(directory: Option<PathBuf>) -> Self {
        Self {
            directory: directory.map(|d| d.join("simulations")),
            sessions: Default::default(),
        }
    }
}
struct Active {
    id: u64,
    sessions: Sessions,
    watch: watch::Receiver<runner::Progress>,
}
impl Drop for Active {
    fn drop(&mut self) {
        if let Some(control) = &self.watch.borrow().execution {
            control.request_cancel();
        }
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

fn folder(
    cell: &cell::CellRuntime,
    choice: &Folder,
    private: &Path,
    output: Option<&Path>,
    write: bool,
) -> simulation::Result<PathBuf> {
    match choice {
        Folder::Private => {
            std::fs::create_dir_all(private)?;
            Ok(private.canonicalize()?)
        }
        Folder::Grant(source) => {
            let token = source
                .strip_prefix("file:")
                .and_then(GrantToken::parse)
                .ok_or("Choose a folder")?;
            let grant = cell
                .engine
                .file_grants
                .grant(token)
                .filter(|g| g.scope == Scope::Folder && (!write || g.mode == Mode::ReadWrite))
                .ok_or("The selected folder grant expired or does not permit writing")?;
            if grant.path.canonicalize()? != grant.path {
                return Err("The selected folder moved".into());
            }
            Ok(grant.path)
        }
        Folder::WithinOutput(relative) => {
            let root = output.ok_or("Choose an output folder")?;
            let relative = Path::new(relative);
            if relative.as_os_str().is_empty()
                || !relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
            {
                return Err("Invalid saved run".into());
            }
            let path = root.join(relative).canonicalize()?;
            if !path.starts_with(root) {
                return Err("This run belongs to another output folder".into());
            }
            Ok(path)
        }
    }
}

fn control(op: Operation, through: &str) -> simulation::Result<Control> {
    Ok(match op {
        Operation::Run => Control::Run,
        Operation::Pause => Control::Pause,
        Operation::Step => Control::Step,
        Operation::Through => Control::Through(runner::through(through)?),
        Operation::Stop => Control::Stop,
        _ => return Err("Choose a simulation control".into()),
    })
}

impl Adapter {
    pub(in crate::adapter) fn simulation_run(&mut self, id: MutationId, spec: &str) -> bool {
        let Some(body) = spec.strip_prefix(PREFIX) else {
            return false;
        };
        self.runs.start(id, false, self.simulations.clone().work(self.runtime.clone(), id, body));
        true
    }
}

#[cfg(test)]
pub(crate) struct Fixture(Service, cell::CellRuntime);

#[cfg(test)]
impl Fixture {
    pub(crate) fn new(root: PathBuf, cell: cell::CellRuntime) -> Self {
        Self(Service::new(Some(root)), cell)
    }

    pub(crate) fn work(&self, id: MutationId, spec: &str)
        -> impl FnOnce(RunCtx) -> super::Work + Send + 'static + use<>
    {
        self.0.clone().work(self.1.clone(), id, spec.strip_prefix(PREFIX).unwrap())
    }
}

impl Service {
    fn work(self, cell: cell::CellRuntime, id: MutationId, body: &str)
        -> impl FnOnce(RunCtx) -> super::Work + Send + 'static + use<>
    {
        let cmd = if body.len() <= 3 * 1024 * 1024 {
            serde_json::from_str(body).map_err(|e| e.to_string())
        } else {
            Err("Simulation setup is too large".into())
        };
        move |ctx| -> super::Work {
            Box::pin(async move {
                let answer = self
                    .request(cell, id, cmd?, ctx)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Some(Reply::new(Arc::new(answer))))
            })
        }
    }

    async fn request(
        self,
        cell: cell::CellRuntime,
        id: u64,
        cmd: Command,
        ctx: RunCtx,
    ) -> simulation::Result<Answer> {
        let (draft, op) = match cmd {
            Command::Start { draft, operation } => (draft, operation),
            Command::Observe { records } => {
                if records.is_empty()
                    || records.len() > 32
                    || records
                        .iter()
                        .any(|(uid, r)| !nucleus::valid_uid(uid, "r") || *r < 1)
                {
                    return Err("Invalid captured Records".into());
                }
                let mut changes = cell.engine.watch_general_query_changes();
                let mut facts = cell.engine.subscribe();
                let ids = records
                    .iter()
                    .map(|(uid, _)| uid.clone())
                    .collect::<Vec<_>>();
                let mut dirty = false;
                let mut previous = None;
                loop {
                    cell.engine.refuse_unreadable(None, &ids).await?;
                    let current =
                        store::record_revisions::live_match(&cell.store.pool, &records).await?;
                    if previous != Some((current, dirty)) {
                        let message = if !current {
                            "Captured Records changed · capture a fresh base to use their current values"
                        } else if dirty {
                            "Source database changed · selected Record revisions still match"
                        } else {
                            "Captured Record revisions match the current Cell"
                        };
                        ctx.progress(Progress {
                            note: Some(message.into()),
                            ..Default::default()
                        });
                        previous = Some((current, dirty));
                    }
                    tokio::select! {
                        result=changes.changed()=>if result.is_err(){return Err("Source observation closed".into());},
                        result=facts.recv()=>match result {
                            Err(tokio::sync::broadcast::error::RecvError::Closed)=>return Err("Source observation closed".into()),
                            _=>dirty=true,
                        }
                    }
                }
            }
            Command::Control {
                id,
                operation,
                through,
            } => {
                let tx = self
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&id)
                    .cloned()
                    .ok_or("The simulation finished")?;
                tx.send(control(operation, &through)?)
                    .map_err(|_| "The simulation finished")?;
                return Ok(Answer::default());
            }
        };
        let private = self
            .directory
            .as_deref()
            .ok_or("This Cell has no simulation directory")?;
        let output = folder(&cell, &draft.output, &private.join("runs"), None, true)?;
        let sources = folder(
            &cell,
            &draft.source,
            &private.join("seeds"),
            Some(&output),
            op == Operation::SaveCase,
        )?;
        let run = draft
            .run
            .as_ref()
            .map(|f| folder(&cell, f, &private.join("runs"), Some(&output), false))
            .transpose()?;
        let text = |p: &Path| -> simulation::Result<String> {
            Ok(p.to_str()
                .ok_or("The simulation folder name is not UTF-8")?
                .into())
        };
        if draft.scenario.len() > 1024 * 1024 || draft.assumptions.len() > 64 {
            return Err("Simulation draft is too large".into());
        }
        if matches!(
            op,
            Operation::Replay | Operation::Inspect | Operation::InspectOther | Operation::Reduce
        ) && run.is_none()
        {
            return Err("Choose a saved run first".into());
        }
        let model = SimulationCastle {
            scenario: draft.scenario.into(),
            current_database: draft.current_database,
            selected_cell: draft.selected_cell,
            source_directory: text(&sources)?,
            output_directory: text(&output)?,
            run_directory: run.as_deref().map(text).transpose()?.unwrap_or_default(),
            search_count: draft.count,
            record_form: RecordForm {
                record: draft.record,
            },
            check_form: CheckForm {
                set_name: draft.set_name,
                saved: draft.saved_set.map(serde_json::from_value).transpose()?,
            },
            has_pending_transfers: !draft.assumptions.is_empty(),
        };
        let job = match op {
            Operation::Validate | Operation::Lingua | Operation::SaveCase => {
                let mut scenario = model.scenario.draft()?;
                if op == Operation::Lingua {
                    let target = scenario
                        .cells
                        .iter_mut()
                        .find(|c| c.name == model.selected_cell)
                        .ok_or("Choose a Cell in this scenario")?;
                    target.lingua = simulation::lingua::package(&sources)?;
                    target.seed.clear();
                    target.database = None;
                }
                scenario.validate()?;
                if op == Operation::SaveCase {
                    if model.current_database {
                        return Err("Run this current database setup to retain its snapshot".into());
                    }
                    let filename = format!("{}.json", scenario.name);
                    if !matches!(
                        Path::new(&filename)
                            .components()
                            .collect::<Vec<_>>()
                            .as_slice(),
                        [Component::Normal(_)]
                    ) {
                        return Err("Use a plain case name".into());
                    }
                    let mut tmp = tempfile::NamedTempFile::new_in(&sources)?;
                    serde_json::to_writer_pretty(tmp.as_file_mut(), &scenario)?;
                    tmp.as_file().sync_all()?;
                    tmp.persist_noclobber(sources.join(filename))?;
                }
                return Ok(Answer {
                    status: match op {
                        Operation::SaveCase => "Case saved",
                        Operation::Lingua => "Lingua seed prepared",
                        _ => "Setup valid",
                    }
                    .into(),
                    scenario: (op == Operation::Lingua)
                        .then(|| serde_json::to_string_pretty(&scenario))
                        .transpose()?,
                    ..Default::default()
                });
            }
            Operation::Run | Operation::Through | Operation::Step => {
                Job::Scenario(control(op, &draft.through)?)
            }
            Operation::Pause | Operation::Stop => return Err("No simulation is running".into()),
            Operation::Inspect => Job::Inspect,
            Operation::InspectOther => Job::InspectOther,
            Operation::Replay => Job::Replay,
            Operation::Compare => Job::Compare,
            Operation::Search => Job::Search,
            Operation::SearchSelected => Job::SearchSelected,
            Operation::Cases => Job::Cases,
            Operation::Reduce => Job::Reduce,
            Operation::Capture => Job::CaptureRecord(false),
            Operation::Recapture => Job::CaptureRecord(true),
            Operation::LoadChecks => Job::LoadChecks,
            Operation::SaveChecks => Job::SaveChecks,
            Operation::ListChecks => Job::ListChecks,
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let (updates, mut latest) = watch::channel(runner::Progress::default());
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let _active = Active {
            id,
            sessions: self.sessions,
            watch: latest.clone(),
        };
        let work = runner::run(model, Some(cell), job, rx, updates);
        tokio::pin!(work);
        let mut watching = true;
        let result = loop {
            tokio::select! {
                completed=&mut work=>break completed?,
                changed=latest.changed(), if watching=>{
                    if changed.is_err(){watching=false;continue;}
                    let p=latest.borrow_and_update();
                    let partial=Answer{steps:p.steps,single_steps:p.single_steps,paused:p.paused,evidence:p.evidence.clone(),status:p.status.clone(),..Default::default()};
                    ctx.progress(Progress{done:p.steps,total:0,note:Some(p.status.as_str().into()),partial:Some(Reply::new(Arc::new(partial)))});
                }
            }
        };
        let relative = |p: &Path| -> simulation::Result<Folder> {
            let absolute = p.canonicalize()?;
            if let Ok(within) = absolute.strip_prefix(&output) {
                return Ok(Folder::WithinOutput(text(within)?));
            }
            if run.as_deref() == Some(absolute.as_path()) {
                return draft.run.clone().ok_or("No saved run selected".into());
            }
            Err("The generated simulation directory is outside the selected output".into())
        };
        let mut answer = Answer {
            status: result.status,
            evidence: result.evidence,
            single_steps: latest.borrow().single_steps,
            ..Default::default()
        };
        if let Some(p) = result.path {
            answer.selected_run = Some(relative(Path::new(&p))?);
        }
        if let Some(prepared) = result.prepared {
            answer.sources = Some(relative(Path::new(&prepared.sources))?);
            answer.scenario = Some(serde_json::to_string_pretty(&prepared.scenario)?);
        }
        if let Some(set) = result.check_set {
            answer.saved_set = Some(serde_json::to_value(set)?);
        }
        if let Some(bundle) = result.bundle {
            answer.steps = bundle.result.steps;
            answer.stopped = matches!(bundle.result.stop, nucleus::simulation::Stop::Cancelled {});
            answer.coverage = bundle
                .result
                .coverage
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?;
            answer.result = Some(
                serde_json::json!({"verdict":bundle.result.verdict,"finished":matches!(bundle.result.stop,nucleus::simulation::Stop::HorizonReached{}),"stopped_at_ms":bundle.result.stopped_at_ms}),
            );
            answer.completed_scenario = Some(serde_json::to_string(&bundle.scenario)?.into());
            answer.pages = Some(evidence::pages(bundle));
        }
        Ok(answer)
    }
}
