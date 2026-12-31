mod files;
mod revisit;
mod setup;
#[cfg(test)]
mod tests;

use super::*;
use crate::canvas_host::inspector;
use crate::workspace::lifecycle::canvas;
use crate::workspace::setup as journal;
use engine::file_grants::Scope;
use files::Source;
use lince_content::{
    reactive::Signal,
    vocab::{FileMode, FileScope, ItemId},
};
use lince_controls::look;
use lince_workspace::edit::{PresetAction, preset_row};
use nucleus::canvas::declaration::{Definition, Input, Template};
use std::collections::BTreeMap;

const PRESETS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/workspaces.rs"));

enum Origin {
    Picked(Source),
    Bundled(&'static str),
}

impl Origin {
    async fn read(&self, engine: &engine::Engine) -> Result<(Template, [u8; 32]), String> {
        match self {
            Self::Picked(source) => source.read(engine).await,
            Self::Bundled(raw) => files::read_file(raw.as_bytes()),
        }
    }

    fn check(&self, engine: &engine::Engine) -> Result<(), String> {
        if let Self::Picked(source) = self {
            source.check(engine)?;
        }
        Ok(())
    }
}

struct Selection {
    source: Origin,
    template: Template,
    digest: [u8; 32],
    canvas: String,
    active: u64,
}

struct Export {
    note: String,
    bytes: Arc<[u8]>,
}

struct Proposal {
    selection: Arc<Selection>,
    values: BTreeMap<String, String>,
    proof: [u8; 32],
    edit: Option<setup::Edit>,
    request: api::Request,
    summary: String,
    export: Result<Export, String>,
}

enum Step {
    Roots(Vec<(String, Source)>),
    Choose(Vec<(String, Source, [u8; 32])>),
    Revisit(Arc<revisit::Revisit>),
    Setup(Arc<Selection>),
    Review(Arc<Proposal>),
    Preview(Vec<SceneOp>),
    Done(&'static str),
}

fn local_canvas(engine: &engine::Engine) -> Result<String, String> {
    let canvases = engine.connected_canvases();
    let [target] = canvases.as_slice() else {
        return Err("Open one local canvas to copy a workspace.".into());
    };
    Ok(target.id.clone())
}

async fn inspect_source(
    engine: &engine::Engine,
    source: Source,
    active: u64,
    known: &[revisit::Known],
) -> Result<Step, String> {
    if let Some(existing) = revisit::inspect(engine, &source, active, known).await? {
        return Ok(Step::Revisit(Arc::new(existing)));
    }
    open(engine, source, active, None).await
}

async fn open(
    engine: &engine::Engine,
    source: Source,
    active: u64,
    expected: Option<[u8; 32]>,
) -> Result<Step, String> {
    review(engine, Origin::Picked(source), active, expected).await
}

async fn review(
    engine: &engine::Engine,
    source: Origin,
    active: u64,
    expected: Option<[u8; 32]>,
) -> Result<Step, String> {
    let target = local_canvas(engine)?;
    let (template, digest) = source.read(engine).await?;
    if expected.is_some_and(|hash| hash != digest) {
        return Err("The selected workspace changed. Review it again.".into());
    }
    let selection = Arc::new(Selection {
        source,
        template,
        digest,
        canvas: target,
        active,
    });
    if !selection.template.inputs().is_empty() {
        return Ok(Step::Setup(selection));
    }
    let proposal = setup::preview(engine, selection, BTreeMap::new(), Default::default()).await?;
    Ok(Step::Review(Arc::new(proposal)))
}

impl Proposal {
    fn refreshing(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|edit| edit.plan.before.is_some())
    }

    async fn check(&self, engine: &engine::Engine) -> Result<(), String> {
        let selection = &self.selection;
        let (template, digest) = selection.source.read(engine).await?;
        if digest != selection.digest {
            return Err("The file changed. Review it again.".into());
        }
        if local_canvas(engine)? != selection.canvas {
            return Err("The local canvas changed. Review again.".into());
        }
        let api::Request::Mutate {
            expected_revision, ..
        } = &self.request
        else {
            return Err("Missing workspace request.".into());
        };
        let placements = self
            .edit
            .as_ref()
            .map(setup::Edit::placements)
            .unwrap_or_default();
        let live = setup::inspect(engine, &selection.canvas, selection.active, &placements).await?;
        if *expected_revision != live.revision {
            return Err("The workspace changed. Review it again.".into());
        }
        if setup::resolve(engine, &template, &self.values, false)
            .await?
            .proof
            != self.proof
        {
            return Err("A Record or saved Protein changed. Review setup again.".into());
        }
        if let Some(edit) = &self.edit {
            edit.check(engine, &live).await?;
        }
        selection.source.check(engine)?;
        Ok(())
    }

    async fn create(&self, engine: &engine::Engine) -> Result<Step, String> {
        self.check(engine).await?;
        let _permit = self
            .edit
            .as_ref()
            .map(|edit| {
                let Origin::Picked(source) = &self.selection.source else {
                    return Err("Choose the template file to refresh its bindings.".to_string());
                };
                let token = source
                    .grant
                    .strip_prefix("file:")
                    .and_then(engine::file_grants::GrantToken::parse)
                    .ok_or("Choose the template file again.")?;
                edit.plan.approve(
                    &self.request,
                    &engine.file_grants,
                    token,
                    source.check(engine)?,
                )
            })
            .transpose()?;
        let api::Response::Receipt { receipt } = canvas(
            engine,
            Some(self.selection.canvas.clone()),
            self.request.clone(),
        )
        .await?
        else {
            return Err("Missing workspace receipt.".into());
        };
        if receipt.persistence != api::Persistence::Saved {
            return Err("Workspace changed. Journal confirmation is pending.".into());
        }
        Ok(Step::Done(if self.refreshing() {
            "Workspace bindings refreshed."
        } else {
            "Private workspace created."
        }))
    }

    async fn export(
        &self,
        engine: &engine::Engine,
        grant: String,
        managed: PathBuf,
    ) -> Result<Step, String> {
        let output = self.export.as_ref().map_err(Clone::clone)?;
        self.check(engine).await?;
        files::export(engine, &grant, output.bytes.clone(), &managed).await?;
        Ok(Step::Done("Saved the reviewed Lingua template."))
    }
}

#[derive(Clone, Copy)]
struct Panel {
    item: ItemId,
    working: Signal<bool>,
    prompt: Signal<Option<Arc<Step>>>,
}

impl Panel {
    fn active(self, w: &World) -> Option<u64> {
        let pid = crate::workspace::active(w)?;
        if w.gated()
            || w.cell_source(self.item).is_some()
            || crate::lesson::temporary_workspace(w, pid)
            || crate::workspace::temporary::is(w, pid)
        {
            return None;
        }
        crate::workspace::canvas_id(w, pid)
    }

    fn run<F>(
        self,
        w: &mut World,
        expected: Option<&Arc<Step>>,
        job: impl FnOnce(Arc<engine::Engine>, u64) -> F,
    ) where
        F: std::future::Future<Output = Result<Step, String>> + Send + 'static,
    {
        let Some(active) = self.active(w) else { return };
        if w.peek(self.working) != Some(false)
            || expected.is_some_and(|expected| {
                w.peek(self.prompt)
                    .flatten()
                    .is_none_or(|p| !Arc::ptr_eq(&p, expected))
            })
        {
            return;
        }
        let Some((runtime, engine)) = inspector::backend(w) else {
            return;
        };
        w.set_always(self.prompt, None);
        w.set(self.working, true);
        let poster = w.poster();
        let pending = job(engine, active);
        runtime.spawn(async move {
            let result = pending.await;
            poster.post(move |w: &mut World| {
                if !w.rt.signal_alive(self.working.id) {
                    return;
                }
                w.set(self.working, false);
                match result {
                    Ok(Step::Done(message)) => w.notices.push(message.into()),
                    _ if self.active(w) != Some(active) => (),
                    Ok(Step::Preview(ops)) => crate::workspace::temporary::preview(w, ops),
                    Ok(next) => w.set_always(self.prompt, Some(Arc::new(next))),
                    Err(error) => w.notices.push(error.into()),
                }
            });
        });
    }

    fn form(
        self,
        w: &mut World,
        parent: lince_sync::Node,
        step: Arc<Step>,
        selection: Arc<Selection>,
    ) {
        look::paragraph(
            w,
            parent,
            look::BODY,
            look::INK,
            &format!(
                "Set up “{}” or refresh its existing bindings. Enter local slugs or Record UIDs for data inputs. Preview reads up to 21 matching IDs per saved Protein.",
                selection.template.name()
            ),
        );
        let fields = selection
            .template
            .inputs()
            .iter()
            .filter_map(|(name, kind)| {
                if let Some(expression) = selection.template.selections().get(name) {
                    lince_sync::note(w, parent, &format!("Preview selects {name} from the first 21 authorized Record IDs with {expression}."));
                    return None;
                }
                let label = match kind {
                    Input::Record => "Record",
                    Input::Protein => "Saved Protein",
                    Input::Application => "Matching application ID",
                };
                let destinations = selection
                    .template
                    .destinations(name)
                    .collect::<Vec<_>>()
                    .join(", ");
                let field = lince_sync::field(
                    w,
                    parent,
                    &format!("{label} · {name} for {destinations}"),
                    "",
                    255,
                );
                Some((name.clone(), field))
            })
            .collect::<Vec<_>>();
        look::button(w, parent, "Preview setup", move |w| {
            if self.active(w) != Some(selection.active) {
                return;
            }
            let values = fields
                .iter()
                .map(|(name, n)| (name.clone(), lince_sync::value(w, *n)))
                .collect();
            let Some(shared) = w.ext::<Shared>() else {
                return;
            };
            let approvals = shared.adder.setup.clone();
            let selection = selection.clone();
            self.run(w, Some(&step), move |engine, _| async move {
                if selection.source.read(&engine).await?.1 != selection.digest {
                    return Err("The template changed. Review it again.".into());
                }
                let review = setup::preview(&engine, selection, values, approvals).await?;
                Ok(Step::Review(Arc::new(review)))
            });
        });
    }

    fn review(
        self,
        w: &mut World,
        parent: lince_sync::Node,
        step: Arc<Step>,
        proposal: Arc<Proposal>,
    ) {
        look::paragraph(w, parent, look::BODY, look::INK, &proposal.summary);
        let selected = step.clone();
        let copy = proposal.clone();
        let action = if copy.refreshing() {
            "Apply reviewed refresh"
        } else {
            "Create private copy"
        };
        look::button(w, parent, action, move |w| {
            if self.active(w) != Some(copy.selection.active) {
                return;
            }
            let proposal = copy.clone();
            self.run(w, Some(&selected), move |engine, _| async move {
                proposal.create(&engine).await
            });
        });
        if proposal.refreshing() {
            return;
        }
        match &proposal.export {
            Ok(export) => {
                lince_sync::note(
                    w,
                    parent,
                    &format!(
                        "{} Export includes note text, labels and the workspace description.",
                        export.note
                    ),
                );
                lince_sync::picker(
                    w,
                    parent,
                    "Export template",
                    self.item,
                    FileMode::Create,
                    FileScope::File,
                    move |w, grant, _| {
                        if self.active(w) != Some(proposal.selection.active) {
                            return;
                        }
                        let Some(managed) = w.ext::<Shared>().and_then(|s| {
                            s.feed
                                .borrow()
                                .config_files
                                .as_ref()
                                .map(|f| f.root.clone())
                        }) else {
                            return;
                        };
                        let grant = grant.to_owned();
                        let proposal = proposal.clone();
                        self.run(w, Some(&step), move |engine, _| async move {
                            proposal.export(&engine, grant, managed).await
                        });
                    },
                );
            }
            Err(error) => lince_sync::note(
                w,
                parent,
                &format!("Template export is unavailable. {error}"),
            ),
        }
    }
}

fn panel(w: &mut World, parent: lince_sync::Node) -> Panel {
    Panel {
        item: w.rows.item[parent as usize],
        working: w.signal(false),
        prompt: w.signal(None),
    }
}

async fn open_preset(
    engine: &engine::Engine,
    raw: &'static str,
    active: u64,
    action: PresetAction,
) -> Result<Step, String> {
    let next = review(engine, Origin::Bundled(raw), active, None).await?;
    let Step::Review(proposal) = next else {
        return Ok(next);
    };
    if action == PresetAction::Add {
        return proposal.create(engine).await;
    }
    proposal.check(engine).await?;
    let definition = proposal.selection.template.bind(&BTreeMap::new())?;
    let (ops, _) = tokio::task::spawn_blocking(move || {
        crate::canvas_host::checkpoint::fragment::workspace_plan(&mut Scene::new(), &definition)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Step::Preview(ops))
}

fn bundled(w: &mut World, parent: lince_sync::Node, panel: Panel, query: Option<&str>) -> bool {
    let mut found = false;
    for &(name, raw) in PRESETS {
        let description = raw.lines().nth(1).unwrap_or_default().trim();
        if let Some(query) = query
            && !format!("workspace {name}.sandbox {description}")
                .to_lowercase()
                .contains(query)
        {
            continue;
        }
        found = true;
        preset_row(w, parent, name, description, panel.working, move |w, action| {
            panel.run(w, None, move |engine, active| async move {
                open_preset(&engine, raw, active, action).await
            });
        });
    }
    found
}

pub(super) fn presets(w: &mut World, parent: lince_sync::Node, query: &str) {
    let panel = panel(w, parent);
    if panel.active(w).is_some()
        && inspector::backend(w).is_some()
        && bundled(w, parent, panel, Some(query))
    {
        prompt(w, parent, panel);
    }
}

pub(super) fn mount(w: &mut World, parent: lince_sync::Node) {
    let panel = panel(w, parent);
    bundled(w, parent, panel, None);
    for (label, kind, scope) in [
        ("Review a .lingua workspace", FileScope::File, Scope::File),
        (
            "Review a workspace folder",
            FileScope::Folder,
            Scope::Folder,
        ),
    ] {
        lince_sync::picker(
            w,
            parent,
            label,
            panel.item,
            FileMode::Read,
            kind,
            move |w, grant, _| {
                let source = Source {
                    grant: grant.to_owned(),
                    scope,
                    root: None,
                    archive: None,
                };
                let known = revisit::known(w);
                panel.run(w, None, move |engine, active| async move {
                    let source = if scope == Scope::Folder {
                        let mut choices = source.roots(&engine).await?;
                        if choices.len() != 1 {
                            return Ok(Step::Roots(choices));
                        }
                        choices.remove(0).1
                    } else {
                        source
                    };
                    inspect_source(&engine, source, active, &known).await
                });
            },
        );
    }
    let phrase = lince_sync::secret(w, parent, "Owner backup passphrase");
    lince_sync::picker(
        w,
        parent,
        "Review workspaces in an encrypted backup",
        panel.item,
        FileMode::Read,
        FileScope::File,
        move |w, grant, _| {
            let passphrase = cell::owner_backup::Passphrase::new(lince_sync::value(w, phrase));
            w.set_field_text(phrase, "");
            let grant = grant.to_owned();
            panel.run(w, None, move |engine, _| async move {
                let choices =
                    files::archive(&engine, grant, passphrase.map_err(|e| e.to_string())?).await?;
                Ok(Step::Choose(choices))
            });
        },
    );
    prompt(w, parent, panel);
}

fn prompt(w: &mut World, parent: lince_sync::Node, panel: Panel) {
    w.effect(move |w| {
        if w.get(panel.working) {
            look::label(w, parent, look::SMALL, look::MUTED, "Checking workspace…");
            return;
        }
        let Some(step) = w.get(panel.prompt) else { return };
        match &*step {
            Step::Roots(choices) => {
                lince_sync::note(w, parent, "Select the workspace definition to review with its referenced parts.");
                for (name, source) in choices {
                    let source = source.clone();
                    let step = step.clone();
                    look::button(w, parent, name, move |w| {
                        let source = source.clone();
                        let known = revisit::known(w);
                        panel.run(w, Some(&step), move |engine, active| async move {
                            inspect_source(&engine, source, active, &known).await
                        });
                    });
                }
            }
            Step::Choose(choices) => {
                lince_sync::note(w, parent, "Choose a saved workspace to review. The database, keys and access grants stay out of the copy.");
                for (name, source, digest) in choices {
                    let source = source.clone();
                    let digest = *digest;
                    let step = step.clone();
                    look::button(w, parent, name, move |w| {
                        let source = source.clone();
                        panel.run(w, Some(&step), move |engine, active| async move { open(&engine, source, active, Some(digest)).await });
                    });
                }
            }
            Step::Revisit(existing) => existing.controls(panel, w, parent, step.clone()),
            Step::Setup(selection) => panel.form(w, parent, step.clone(), selection.clone()),
            Step::Review(proposal) => panel.review(w, parent, step.clone(), proposal.clone()),
            Step::Preview(_) | Step::Done(_) => (),
        }
        look::button(w, parent, "Cancel", move |w| w.set_always(panel.prompt, None));
    });
}
