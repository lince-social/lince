//! Accepted edits and measurements of a scene document (the workspace components' `scene::accepted`,
//! parity EM63 and EM64): the Program's part.
//!
//! An edit is published to the folder's saved scene through the engine's acceptance for a
//! locally opened model (`engine::canvas::scene_edits`), as the local operator, and returns a
//! durable receipt; a receipt is found again by its request; a distance is measured against the
//! published revision and kept beside it. All of it runs on the command's worker.
//!
//! The Showoff's controls: a copy published whose reply is lost (the folder holds the edit and
//! its receipt, the session does not know it until "Retry the same request" sends the same
//! request again and gets the original receipt back), and a measurement held while the
//! placement or a newer measurement moves on, then finished (discarded as late) or cancelled.

use std::path::Path;

use engine::canvas::scene_edits::{LocalScene, Outcome};
use lince_workspace::scene::{self as ui, accepted as view};
use nucleus::canvas::scene::operation::{Availability, Edit, Operation, Receipt};
use nucleus::canvas::scene::{Handle, Scene};
use nucleus::karma::CanonicalHash;
use store::workspace_scene::acceptance;
use store::workspace_scene::measurement::{self, DistanceJob};

use super::{Session, bridge, coordinates};

/// What a session keeps of accepted edits: the receipt shown, and the last measurement with the
/// generation that is still current.
#[derive(Default)]
pub(super) struct State {
    receipt: Option<Receipt>,
    generation: Option<String>,
    measured: Option<(DistanceJob, f64)>,
    /// A published request whose reply was lost.
    pending: Option<Edit>,
    /// A measurement begun and held.
    held: Option<DistanceJob>,
}

impl State {
    /// The state of a scene just opened, with the receipt of its newest accepted edit.
    pub(super) fn opened(receipt: Option<Receipt>) -> Self {
        Self {
            receipt,
            ..Self::default()
        }
    }

    /// Takes the measurement saved beside the scene, if it is of this revision and placement.
    pub(super) fn recover_measurement(
        &mut self,
        directory: &Path,
        scene: &Scene,
        revision: &CanonicalHash,
        handle: &Handle,
    ) -> Result<(), String> {
        self.measured = measurement::recover(directory, &scene.document, revision, handle)
            .map_err(|e| e.to_string())?;
        self.generation = self
            .measured
            .as_ref()
            .map(|(job, _)| job.generation.id.clone());
        Ok(())
    }

    /// The draft, the revision or the selection changed: what was measured no longer stands.
    pub(super) fn invalidate(&mut self) {
        self.generation = None;
        self.measured = None;
    }
}

fn receipt_view(r: &Receipt) -> view::Receipt {
    view::Receipt {
        actor: match &r.fiote {
            None => view::Actor::Local,
            Some(f) => view::Actor::Fiote {
                agent: f.agent.as_str().into(),
                thread: f.thread.as_str().into(),
            },
        },
        effect: format!("{:?}", r.effect).into(),
        request: r.edit.request_id.as_str().into(),
        slot: r.handle.slot.as_str().into(),
        revision: r.revision.as_str().into(),
    }
}

/// The section as shown: none until the document has a published revision.
pub(super) fn view(s: &Session) -> Option<view::View> {
    let revision = s.revision.as_ref()?;
    let scene = s.scene.as_ref()?;
    let clean = !s.dirty;
    let pending = s.accepted.pending.is_some();
    let available = Availability::for_scene(
        scene,
        revision,
        clean && !pending,
        s.accepted.receipt.as_ref(),
    );
    Some(view::View {
        receipt: s.accepted.receipt.as_ref().map(receipt_view),
        measurement: s
            .accepted
            .measured
            .as_ref()
            .map(|(job, metres)| view::Measurement {
                metres: *metres,
                generation: job.generation.id.as_str().into(),
                source: job.generation.revision.as_str().into(),
            }),
        clean,
        selected: s.selected.is_some(),
        can_copy: available.place_copy,
        can_undo: available.undo_request.is_some(),
        pending,
        held: s.accepted.held.is_some(),
    })
}

/// Begins a measurement of the selected placement against the published revision; it becomes
/// the current generation.
fn begin(s: &mut Session) -> Result<DistanceJob, String> {
    if s.dirty {
        return Err(view::SAVE_TO_MEASURE.into());
    }
    let handle = s.selected.clone().ok_or(ui::SELECT_FIRST)?;
    let scene = s.scene.as_ref().ok_or(ui::NO_SCENE)?;
    let revision = s.revision.as_ref().ok_or(view::SAVE_SCENE_FIRST)?;
    let directory = s.directory.as_ref().ok_or(view::SAVE_SCENE_FIRST)?;
    let job = measurement::begin(&directory.path, &scene.document, revision, &handle)
        .map_err(|e| e.to_string())?;
    s.accepted.generation = Some(job.generation.id.clone());
    Ok(job)
}

/// Finishes `job`: kept when its generation is still the current one for the clean published
/// revision and the selected placement, discarded as late otherwise.
fn finish(s: &mut Session, job: DistanceJob) -> Result<String, String> {
    let scene = s.scene.as_ref().ok_or(view::OPEN_SAVED)?;
    let revision = s.revision.as_ref().ok_or(view::SAVE_SCENE_FIRST)?;
    let directory = s.directory.as_ref().ok_or(view::SAVE_SCENE_FIRST)?;
    let eligible = !s.dirty
        && job.generation.current(
            s.accepted.generation.as_deref(),
            &scene.document,
            revision,
            s.selected.as_ref(),
        );
    let Some(distance) =
        measurement::finish(&directory.path, &job, eligible).map_err(|e| e.to_string())?
    else {
        return Ok(view::DISCARDED.into());
    };
    s.accepted.measured = Some((job, distance));
    Ok(view::measured(distance))
}

pub(super) fn run(
    s: &mut Session,
    action: &view::Action,
    canvas: Option<&bridge::Canvas>,
    moves: &mut Vec<bridge::Move>,
) -> Result<String, String> {
    match action {
        view::Action::Recover | view::Action::Find { .. } => {
            let scene = s.scene.as_ref().ok_or(view::OPEN_SAVED)?;
            let directory = s.directory.as_ref().ok_or(view::OPEN_SAVED)?;
            let id = match action {
                view::Action::Find { request } => Some(request.trim()),
                _ => None,
            };
            let receipt = acceptance::receipt(&directory.path, &scene.document, id)
                .map_err(|e| e.to_string())?;
            s.accepted.receipt = Some(receipt);
            Ok(view::RECOVERED.into())
        }
        view::Action::Measure => {
            let job = begin(s)?;
            finish(s, job)
        }
        view::Action::Hold => {
            let job = begin(s)?;
            s.accepted.held = Some(job);
            Ok(view::HELD.into())
        }
        view::Action::Deliver => {
            let job = s.accepted.held.take().ok_or(view::NO_HELD)?;
            finish(s, job)
        }
        view::Action::Cancel => {
            if let Some(job) = &s.accepted.held {
                let directory = s.directory.as_ref().ok_or(view::OPEN_SAVED)?;
                measurement::cancel(&directory.path, &job.generation).map_err(|e| e.to_string())?;
                if s.accepted.generation.as_ref() == Some(&job.generation.id) {
                    s.accepted.generation = None;
                }
            }
            s.accepted.held = None;
            Ok(view::CANCELLED.into())
        }
        view::Action::Retry => {
            let edit = s.accepted.pending.clone().ok_or(view::NO_PENDING)?;
            submit(s, &edit, canvas, moves, None, || false)?;
            s.accepted.pending = None;
            Ok(view::RECOVERED_ORIGINAL.into())
        }
        view::Action::Interrupt => {
            let source = s.selected.clone().ok_or(ui::SELECT_FIRST)?;
            let edit = Edit {
                request_id: nucleus::new_uid("request"),
                document: s.scene.as_ref().ok_or(ui::NO_SCENE)?.document.clone(),
                expected: s.revision.clone().ok_or(view::SAVE_SCENE_FIRST)?,
                operation: Operation::PlaceCopy { source },
            };
            publish_without_reply(s, &edit, canvas)?;
            let said = view::interrupted(edit.request_id.as_str());
            s.accepted.pending = Some(edit);
            Ok(said)
        }
        view::Action::Move { .. } | view::Action::Copy | view::Action::Undo => {
            let selected = s.selected.clone().ok_or(ui::SELECT_FIRST)?;
            let operation = match action {
                view::Action::Move { metres } => Operation::Move {
                    target: selected,
                    metres: coordinates(metres)?,
                },
                view::Action::Undo => Operation::Undo {
                    request_id: s
                        .accepted
                        .receipt
                        .as_ref()
                        .ok_or(view::RECOVER_FIRST)?
                        .edit
                        .request_id
                        .clone(),
                },
                _ => Operation::PlaceCopy { source: selected },
            };
            let edit = Edit {
                request_id: nucleus::new_uid("request"),
                document: s.scene.as_ref().ok_or(ui::NO_SCENE)?.document.clone(),
                expected: s.revision.clone().ok_or(view::SAVE_SCENE_FIRST)?,
                operation,
            };
            submit(s, &edit, canvas, moves, None, || false)?;
            Ok(view::PUBLISHED.into())
        }
    }
}

/// Whether the canvas binding, or the placement it names, differs between two scenes.
fn bound_changed(before: &Scene, after: &Scene) -> bool {
    before.canvas != after.canvas
        || after
            .canvas
            .as_ref()
            .is_some_and(|b| before.slot(&b.handle) != after.slot(&b.handle))
}

/// Publishes `edit` to the folder's scene and loses the reply: the folder holds the edit and its
/// receipt, the session goes on as it was (the Showoff's interrupted reply).
fn publish_without_reply(
    s: &Session,
    edit: &Edit,
    canvas: Option<&bridge::Canvas>,
) -> Result<(), String> {
    let scene = s.scene.as_ref().ok_or(view::OPEN_SAVED)?;
    let directory = s.directory.as_ref().ok_or(view::OPEN_SAVED)?;
    let local = LocalScene {
        directory: &directory.path,
        document: &scene.document,
        dirty: s.dirty,
    };
    local.submit(
        edit,
        None,
        || false,
        |next: &Scene| {
            if bound_changed(scene, next) {
                bridge::projection(canvas, next)?;
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// Publishes `edit` to the folder's scene and takes the published scene as the session's.
pub(super) fn submit(
    s: &mut Session,
    edit: &Edit,
    canvas: Option<&bridge::Canvas>,
    moves: &mut Vec<bridge::Move>,
    origin: Option<&nucleus::component::composition::Origin>,
    cancelled: impl Fn() -> bool,
) -> Result<Receipt, String> {
    let scene = s.scene.as_ref().ok_or(view::OPEN_SAVED)?;
    let directory = s.directory.as_ref().ok_or(view::OPEN_SAVED)?;
    let local = LocalScene {
        directory: &directory.path,
        document: &scene.document,
        dirty: s.dirty,
    };
    let outcome = local.submit(edit, origin, cancelled, |next: &Scene| {
        if bound_changed(scene, next) {
            bridge::projection(canvas, next)?;
        }
        Ok(())
    })?;
    let result = match outcome {
        Outcome::RecoveredWithDraft(receipt) => {
            s.accepted.receipt = Some(receipt.clone());
            return Ok(receipt);
        }
        Outcome::Published(result) => result,
    };
    let current = result.current;
    let advanced = s.revision.as_ref() != Some(&current.revision);
    if advanced {
        if bound_changed(scene, &current.scene)
            && let Some(mv) = bridge::projection(canvas, &current.scene)?
        {
            moves.push(mv);
        }
        if s.revision.as_ref() == Some(&edit.expected)
            && current.revision == result.receipt.revision
        {
            let previous = scene.clone();
            s.remember(previous);
        } else {
            s.undo.clear();
            s.redo.clear();
            s.accepted.invalidate();
        }
    }
    let handle = &result.receipt.handle;
    if advanced
        && current.revision == result.receipt.revision
        && current.scene.slot(handle).is_some()
    {
        s.selected = Some(handle.clone());
    } else if s
        .selected
        .as_ref()
        .is_none_or(|h| current.scene.slot(h).is_none())
    {
        s.selected = current
            .scene
            .slots
            .first()
            .map(|slot| current.scene.handle(slot));
    }
    s.scene = Some(current.scene);
    s.revision = Some(current.revision);
    s.dirty = false;
    s.accepted.receipt = Some(result.receipt.clone());
    Ok(result.receipt)
}
