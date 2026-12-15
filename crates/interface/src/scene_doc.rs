//! A workspace's scene document (the workspace components' Scene document inspector, parity
//! EM57–EM66): the Program's part, installed as `lince_workspace::scene::Host`.
//!
//! A document is the backend's model scene (`nucleus::canvas::scene`): parts, their placements
//! in exact metres, the definitions they pin; published to a folder by `store::workspace_scene`
//! and edited there through accepted edits with receipts. The folder is a model document's store
//! on the one store (task 02.T13): a save writes the edits that changed something, an accepted
//! edit records its receipt in the same log record. A folder of the first format is opened as an
//! import, and saved only to another folder. Each saved workspace has one
//! [`Session`]: the draft, its folder, its 16 undo steps, what is selected, the accepted edits
//! ([`accepted`]) and the Definition library ([`library`]). It lasts until Lince closes and is
//! written only by Save.
//!
//! **How a command runs.** The components send a `Command` for the workspace the canvas shows.
//! - A command that names a folder (Open, a first Save, Save to a new directory, the library's
//!   Browse) first asks for it through the interface's file picker, in the name of the element
//!   that asked; the folder granted is read from the Cell's grants. No path is typed (`05u` #40).
//! - A command that reads the canvas (Link, Open, anything on a document linked to a canvas
//!   item) first gets what is selected and the journal's copy of the saved scene from the Stage
//!   thread ([`bridge::StageFacts`]).
//! - The command then runs on a worker (`World::job`): the session leaves Content with it, so
//!   every file read and write, and the wait for the journal's copy, happen off the Content
//!   thread. A command that arrives meanwhile waits its turn and runs when the last one ends
//!   (D02.7: commands queue and coalesce, none is refused because another runs); a selection
//!   queued after a selection replaces it. Only a full queue ([`MAX_QUEUED`]) is told the last
//!   one is still working.
//! - What comes back is the session, the status line, the view the inspector shows, and the
//!   moves of the linked canvas item, which the Stage carries out and saves (`Adder::carry`).
//!
//! **The Showoff** (the workspace named [`crate::driver::showoff::NAME`]): its controls show
//! ([`ui::View::showcase`]): the bracket example links the second placement of a new Bracket
//! part to the bracket of the model workbench's Room, and the example parts library is written
//! into the Program's data directory and browsed from there. Its "One store" section keeps a
//! model document of 10,000 placements on the one store ([`one_store`], stage 005b), in a folder
//! chosen through the file picker, so a new process finds it again. The bracket example also
//! opens the bracket assembly on the one store ([`assembly`], stage 005c): an assembly that is a
//! definition, placed twice, whose placement links to a Room member so that selecting either
//! selects the other. Its "Second writer" section ([`second_writer`], stage 005d) has two
//! writers' drafts publish moves of that assembly through the one store's field-level
//! acceptance, and keeps conflicts. Its "Selectable behavior" section ([`behavior`], stage 006)
//! keeps the sensor device of fixture B42 on the one store, placed twice, each occurrence
//! choosing one of two inert behavior models through the same edit path. Its "Invite someone"
//! section ([`invite`], stage 010) hosts the bracket assembly for an identified editor and a
//! restricted visitor, with local exercises and authenticated Cell sessions ([`network`]). Its "Share pointers" section
//! ([`presence`], stage 015) hosts another one for an editor and a visitor who show each other
//! a pointer or an avatar as datagrams beside that stream, each from its own view. Its "Authorized
//! query" section ([`authorized`], stage 016) keeps a room of three overlapping sources on the
//! one store, in the Program's data directory, and answers the host, an editor and a visitor
//! from what each one's grant lets it see. Its "Delegated edit" section ([`delegation`], stage
//! 012) delegates one placement of the bracket assembly to Fiote (a scripted Actor) on the one
//! store: Fiote sees and submits the native operations under the delegation, and the operator
//! continues by hand. Its "Distant frames" section ([`frames`], stage 007) keeps fixture B13 on
//! the one store: two close-ups 8,000 km apart under a moving parent, every frame declaring its
//! unit, read from two cameras. Its "Fiote context" section ([`fiote_context`], stage 017) keeps
//! the Authorized query's room on another store and gives the context of a selection of it, as
//! the host or the visitor: bounded, revisioned, continued by handles, answered with deltas, and
//! carried by a delegated request for Fiote. Its "Flat and spatial views" section ([`views`],
//! stage 008) keeps a microscopic specimen on the one store, seen in an orthographic and a
//! perspective view rooted at its nanometre frame; a pick in either selects the same
//! occurrence, and lengths show in any unit by exact conversion. Its "Second presentation"
//! section ([`presentations`], stage 009) keeps a parts board on the one store, presented on a
//! surface anchored in the model and on a HUD pinned to the view, each with its own anchor,
//! layout and focus, both leasing one draw product of the accepted revision.
//! Its "Named selection" section ([`named_selection`], stage 013) keeps two panels on the one
//! store, each with a source of faces with stable ids: a picked face is named by its id, outlasts
//! a reorder of the source, stays unresolved after an ambiguous split and is repaired from its
//! last pose.
//! Its "Surface mount" section ([`mount`], stage 022) keeps a wall and a Sand mounted on its
//! face on the one store, in the Program's data directory beside the assembly.
//!
//! **No copy of the desktop scene** bridges a document and the canvas (stage 005c): what a
//! command reads of the canvas is the few rows the journal takes for it where it keeps the scene
//! ([`bridge::ask_rows`]).
//!
//! **Not here:** an agent's requests on the open document (inspect, receipts, submit: the canvas
//! host's).

mod accepted;
mod assembly;
mod authorized;
mod behavior;
pub mod bridge;
pub(crate) mod canvas;
mod delegation;
mod fiote_context;
mod frames;
mod invite;
mod library;
mod mount;
mod named_selection;
pub(crate) mod network;
mod one_store;
mod presence;
mod presentations;
mod second_writer;
mod views;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use engine::file_grants::{FileGrants, GrantToken};
use lince_content::reactive::{RtExt, Signal};
use lince_content::vocab::{FileMode, FileScope, ItemId, Placed};
use lince_content::world::{ShellEvent, World};
use lince_scene::{Pid, PlacementValue, SceneOp};
use lince_workspace::scene::{self as ui, Command};
use nucleus::canvas::scene::{Handle, PART_ORIGIN, Scene};
use nucleus::karma::{CanonicalHash, DecimalValue};
use store::workspace_scene;

use crate::adding::Adder;
use crate::carry::GrantsSlot;

/// Said when a command that needs a folder got none.
pub const NO_FOLDER: &str = "Choose the scene's folder first.";
/// Said when the folder chosen cannot be read from the Cell's grants.
pub const NO_GRANT: &str = "The folder chosen is not available. Choose it again in a moment.";
/// How long a command waits for the journal's copy of the saved scene.
const JOURNAL_WAIT: Duration = Duration::from_secs(5);
/// The most commands that wait while one runs.
pub const MAX_QUEUED: usize = 16;

/// A folder the user chose: where it is, and its own name to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Folder {
    path: PathBuf,
    name: Arc<str>,
}

/// One workspace's document and everything kept with it.
#[derive(Default)]
pub(crate) struct Session {
    accepted: accepted::State,
    library: library::State,
    /// The Showoff's model document on the one store: it outlasts New and Open.
    one_store: one_store::State,
    /// The Showoff's bracket assembly on the one store: it outlasts New and Open.
    assembly: assembly::State,
    /// The Showoff's surface mount on the one store: it outlasts New and Open.
    mount: mount::State,
    /// The Showoff's room queried under grants: it outlasts New and Open.
    authorized: authorized::State,
    /// The Showoff's panels and their named selections: they outlast New and Open.
    named_selection: named_selection::State,
    /// The Showoff's two writers of the bracket assembly: they outlast New and Open.
    second_writer: second_writer::State,
    /// The Showoff's sensor devices and their behavior models: they outlast New and Open.
    behavior: behavior::State,
    /// The Showoff's hosted bracket assembly and its two peers: they outlast New and Open.
    invite: invite::State,
    /// The Showoff's shared pointers on a hosted bracket assembly: they outlast New and Open.
    presence: presence::State,
    /// The Showoff's delegated edit: it outlasts New and Open.
    delegation: delegation::State,
    /// The Showoff's distant close-ups: they outlast New and Open.
    frames: frames::State,
    /// The Showoff's context of a selection for Fiote: it outlasts New and Open.
    fiote_context: fiote_context::State,
    /// The Showoff's specimen in its two views: it outlasts New and Open.
    views: views::State,
    /// The Showoff's parts board in two presentations: it outlasts New and Open.
    presentations: presentations::State,
    directory: Option<Folder>,
    scene: Option<Scene>,
    /// The revision the folder holds of it, once saved or opened.
    revision: Option<CanonicalHash>,
    selected: Option<Handle>,
    undo: Vec<Scene>,
    redo: Vec<Scene>,
    dirty: bool,
}

/// What a session is asked.
enum Ask {
    Ui(Command),
    /// The linked canvas item was moved on the canvas.
    Dragged,
}

/// A command with the folder chosen for it.
struct Input {
    ask: Ask,
    folder: Option<Folder>,
    /// The workspace is the Showoff.
    showcase: Option<Showcase>,
}

/// What the Showoff's controls need: where its example parts library and its bracket assembly
/// are kept.
#[derive(Clone, Debug)]
struct Showcase {
    parts: PathBuf,
    assembly: PathBuf,
    authorized: PathBuf,
    named_selection: PathBuf,
    second_writer: PathBuf,
    behavior: PathBuf,
    delegation: PathBuf,
    frames: PathBuf,
    fiote_context: PathBuf,
    views: PathBuf,
    presentations: PathBuf,
}

impl Showcase {
    /// The store of the Showoff's hosted bracket assembly, beside the others in the Program's
    /// data directory.
    fn invite(&self) -> PathBuf {
        self.behavior.with_file_name(INVITE)
    }

    /// The store of the Showoff's shared pointers, beside the others.
    fn presence(&self) -> PathBuf {
        self.behavior.with_file_name(PRESENCE)
    }
}

impl Showcase {
    /// The surface mount's store: beside the bracket assembly's, in the same directory.
    fn mount_dir(&self) -> PathBuf {
        self.assembly.with_file_name(MOUNT)
    }
}

/// The bracket the Showoff's example links: the item titled "Bracket" in the Room of the model
/// workbench, in the workspace the canvas shows.
fn showoff_bracket(canvas: &bridge::Canvas) -> Option<Pid> {
    let scene = canvas.scene.as_ref()?;
    let ws = canvas.active?;
    let room = scene
        .rooms
        .values()
        .find(|r| r.workspace == ws && &*r.name == crate::driver::showoff::ROOM)?
        .pid;
    scene
        .placements
        .values()
        .find(|p| {
            p.workspace == ws
                && p.room.is_some_and(|m| m.room == room)
                && &*p.summary.title == crate::driver::showoff::BRACKET_TITLE
        })
        .map(|p| p.pid)
}

/// What a command leaves beside the session: the status line (`None`: unchanged), the moves
/// of the linked canvas item, and what the canvas is asked besides (a selection, a canvas
/// placement given an occurrence's identity).
struct Outcome {
    said: Option<Result<String, String>>,
    moves: Vec<bridge::Move>,
    fx: assembly::Effects,
}

/// What Content gathered of the canvas for a command; the journal's copy is waited for on the
/// worker.
struct Gathered {
    active: Option<Pid>,
    selected: Vec<Option<Pid>>,
    scene: Option<mpsc::Receiver<bridge::Rows>>,
    attached: Vec<(Pid, Arc<str>)>,
    copies: Option<u64>,
}

/// Three coordinates as typed, as exact decimals.
fn coordinates(text: &[String; 3]) -> Result<[DecimalValue; 3], String> {
    let mut out = [DecimalValue::from_integer(0); 3];
    for (value, text) in out.iter_mut().zip(text) {
        *value = DecimalValue::parse_inferred(text.trim()).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

impl Session {
    /// The draft changed: `previous` becomes an undo step, and what was measured or awaited of
    /// the published revision no longer stands.
    fn remember(&mut self, previous: Scene) {
        if self.undo.len() == ui::UNDO_STEPS {
            self.undo.remove(0);
        }
        self.accepted.invalidate();
        self.undo.push(previous);
        self.redo.clear();
        self.dirty = true;
    }

    /// Whether `command` needs a folder chosen first, and how it is opened; `Err` when the
    /// command cannot run at all (the picker is not opened in vain).
    fn folder_for(&self, command: &Command) -> Result<Option<FileMode>, &'static str> {
        match command {
            Command::Open => Ok(Some(FileMode::ReadWrite)),
            Command::Save | Command::SaveCopy if self.scene.is_none() => Err(ui::NO_SCENE),
            Command::Save if self.directory.is_none() => Ok(Some(FileMode::ReadWrite)),
            Command::SaveCopy => Ok(Some(FileMode::ReadWrite)),
            Command::Library(ui::library::Action::Browse) if self.scene.is_none() => {
                Err(ui::library::NO_DESTINATION)
            }
            Command::Library(ui::library::Action::Browse) => Ok(Some(FileMode::Read)),
            Command::OneStore(ui::one_store::Action::Fill | ui::one_store::Action::Reopen) => {
                Ok(Some(FileMode::ReadWrite))
            }
            _ => Ok(None),
        }
    }

    /// Whether a command reads the canvas.
    fn reads_canvas(&self, ask: &Ask) -> bool {
        matches!(
            ask,
            Ask::Dragged
                | Ask::Ui(
                    Command::Link
                        | Command::Open
                        | Command::Example
                        | Command::Assembly(ui::assembly::Action::Link)
                )
        ) || self.scene.as_ref().is_some_and(|s| s.canvas.is_some())
            || assembly::linked(&self.assembly).is_some()
    }

    /// The canvas placement a document of the session is linked to: the assembly's, else the
    /// draft's.
    fn linked(&self) -> Option<Pid> {
        assembly::linked(&self.assembly).or_else(|| self.scene.as_ref().and_then(bridge::linked))
    }

    /// Selects the placements the canvas links name; whether a selection changed.
    fn select_linked(&mut self) -> bool {
        let assembly = assembly::select_linked(&mut self.assembly);
        self.select_draft_linked() || assembly
    }

    /// Selects the draft's placement the canvas binding names; whether the selection changed.
    fn select_draft_linked(&mut self) -> bool {
        let Some(handle) = self
            .scene
            .as_ref()
            .and_then(|s| s.canvas.as_ref())
            .map(|b| b.handle.clone())
        else {
            return false;
        };
        if self.selected.as_ref() == Some(&handle) {
            return false;
        }
        self.accepted.invalidate();
        self.selected = Some(handle);
        true
    }

    /// Carries `input` out (on a worker: files are read and written here).
    fn run(&mut self, input: Input, canvas: Option<&bridge::Canvas>) -> Outcome {
        let mut moves = Vec::new();
        let mut fx = assembly::Effects::default();
        let said = match input.ask {
            Ask::Dragged => {
                let draft = self.dragged(canvas);
                let model = match canvas {
                    Some(canvas) => assembly::dragged(&mut self.assembly, canvas),
                    None => Ok(false),
                };
                match (draft, model) {
                    (Ok(Some(said)), _) => Some(Ok(said)),
                    (Err(e), _) => Some(Err(e)),
                    (Ok(None), Ok(true)) => Some(Ok(ui::bridge::MOVED.into())),
                    (Ok(None), Err(e)) => Some(Err(e)),
                    (Ok(None), Ok(false)) => None,
                }
            }
            Ask::Ui(command) => Some(self.command(
                &command,
                input.folder,
                input.showcase.as_ref(),
                canvas,
                &mut moves,
                &mut fx,
            )),
        };
        Outcome { said, moves, fx }
    }

    /// The linked item was moved on the canvas: its placement takes its new place, as one scene
    /// edit.
    fn dragged(&mut self, canvas: Option<&bridge::Canvas>) -> Result<Option<String>, String> {
        let (Some(scene), Some(canvas)) = (self.scene.as_ref(), canvas) else {
            return Ok(None);
        };
        if scene.canvas.is_none() {
            return Ok(None);
        }
        let Some(next) =
            bridge::dragged(canvas, scene).map_err(|_| ui::bridge::SUPERSEDED.to_string())?
        else {
            return Ok(None);
        };
        let handle = next.canvas.as_ref().map(|b| b.handle.clone());
        if let Some(previous) = self.scene.replace(next) {
            self.remember(previous);
        }
        self.selected = handle;
        Ok(Some(ui::bridge::MOVED.into()))
    }

    fn command(
        &mut self,
        command: &Command,
        folder: Option<Folder>,
        showcase: Option<&Showcase>,
        canvas: Option<&bridge::Canvas>,
        moves: &mut Vec<bridge::Move>,
        fx: &mut assembly::Effects,
    ) -> Result<String, String> {
        match command {
            Command::Accepted(action) => accepted::run(self, action, canvas, moves),
            Command::Assembly(action) => {
                let showcase = showcase.ok_or(ui::assembly::SHOWOFF_ONLY)?;
                assembly::run(
                    &mut self.assembly,
                    action,
                    &showcase.assembly,
                    canvas,
                    moves,
                    fx,
                )
            }
            Command::Mount(action) => {
                let showcase = showcase.ok_or(ui::mount::SHOWOFF_ONLY)?;
                mount::run(&mut self.mount, action, &showcase.mount_dir())
            }
            Command::Library(action) => {
                library::run(self, action, folder, showcase.map(|s| s.parts.as_path()))
            }
            Command::Authorized(action) => {
                let showcase = showcase.ok_or(ui::authorized::SHOWOFF_ONLY)?;
                authorized::run(&mut self.authorized, action, &showcase.authorized)
            }
            Command::NamedSelection(action) => {
                let showcase = showcase.ok_or(ui::named_selection::SHOWOFF_ONLY)?;
                named_selection::run(&mut self.named_selection, action, &showcase.named_selection)
            }
            Command::FioteContext(action) => {
                let showcase = showcase.ok_or(ui::fiote_context::SHOWOFF_ONLY)?;
                fiote_context::run(&mut self.fiote_context, action, &showcase.fiote_context)
            }
            Command::OneStore(action) => {
                showcase.ok_or(ui::one_store::SHOWOFF_ONLY)?;
                let dir = folder.as_ref().map(|f| f.path.as_path());
                one_store::run(&mut self.one_store, action, dir)
            }
            Command::SecondWriter(action) => {
                let showcase = showcase.ok_or(ui::second_writer::SHOWOFF_ONLY)?;
                second_writer::run(&mut self.second_writer, action, &showcase.second_writer)
            }
            Command::Behavior(action) => {
                let showcase = showcase.ok_or(ui::behavior::SHOWOFF_ONLY)?;
                behavior::run(&mut self.behavior, action, &showcase.behavior)
            }
            Command::Invite(action) => {
                let showcase = showcase.ok_or(ui::invite::SHOWOFF_ONLY)?;
                invite::run(&mut self.invite, action, &showcase.invite())
            }
            Command::Presence(action) => {
                let showcase = showcase.ok_or(ui::presence::SHOWOFF_ONLY)?;
                presence::run(&mut self.presence, action, &showcase.presence())
            }
            Command::Delegation(action) => {
                let showcase = showcase.ok_or(ui::delegation::SHOWOFF_ONLY)?;
                delegation::run(&mut self.delegation, action, &showcase.delegation)
            }
            Command::Frames(action) => {
                let showcase = showcase.ok_or(ui::frames::SHOWOFF_ONLY)?;
                frames::run(&mut self.frames, action, &showcase.frames)
            }
            Command::Views(action) => {
                let showcase = showcase.ok_or(ui::views::SHOWOFF_ONLY)?;
                views::run(&mut self.views, action, &showcase.views)
            }
            Command::Presentations(action) => {
                let showcase = showcase.ok_or(ui::presentations::SHOWOFF_ONLY)?;
                presentations::run(&mut self.presentations, action, &showcase.presentations)
            }
            Command::Example => {
                let assembly_dir = showcase.ok_or(ui::NO_EXAMPLE)?.assembly.clone();
                let canvas = canvas.ok_or(ui::bridge::NO_CANVAS)?;
                let bracket = showoff_bracket(canvas).ok_or(ui::NO_EXAMPLE)?;
                let mut scene = Scene::default();
                let first = scene.add_part("Bracket")?;
                let second = scene.place_again(&first)?;
                // The bracket is linked as if selected alone, with the Record attached to it (the
                // setting its placement keeps), as a link made by hand would take it.
                let mut chosen = bridge::Canvas {
                    selected: vec![Some(bracket)],
                    ..canvas.clone()
                };
                if let Some(lince_scene::Value::Text(uid)) = canvas.scene.as_ref().and_then(|s| {
                    s.settings.get(&(
                        bracket,
                        lince_scene::Text::from(crate::item_properties::KEY),
                    ))
                }) {
                    chosen.attached.retain(|(pid, _)| *pid != bracket);
                    chosen.attached.push((bracket, Arc::from(&**uid)));
                }
                bridge::bind(&chosen, &mut scene, &second)?;
                *self = Session {
                    one_store: std::mem::take(&mut self.one_store),
                    assembly: std::mem::take(&mut self.assembly),
                    mount: std::mem::take(&mut self.mount),
                    authorized: std::mem::take(&mut self.authorized),
                    named_selection: std::mem::take(&mut self.named_selection),
                    second_writer: std::mem::take(&mut self.second_writer),
                    behavior: std::mem::take(&mut self.behavior),
                    invite: std::mem::take(&mut self.invite),
                    presence: std::mem::take(&mut self.presence),
                    delegation: std::mem::take(&mut self.delegation),
                    frames: std::mem::take(&mut self.frames),
                    fiote_context: std::mem::take(&mut self.fiote_context),
                    views: std::mem::take(&mut self.views),
                    presentations: std::mem::take(&mut self.presentations),
                    selected: Some(second),
                    scene: Some(scene),
                    dirty: true,
                    ..Session::default()
                };
                // Beside the draft, the bracket assembly on the one store; why it could not be
                // opened is shown in its own section, and the draft stands either way.
                let _ = assembly::open_example(&mut self.assembly, &assembly_dir);
                Ok(ui::EXAMPLE_READY.into())
            }
            Command::New => {
                *self = Session {
                    one_store: std::mem::take(&mut self.one_store),
                    assembly: std::mem::take(&mut self.assembly),
                    mount: std::mem::take(&mut self.mount),
                    authorized: std::mem::take(&mut self.authorized),
                    named_selection: std::mem::take(&mut self.named_selection),
                    second_writer: std::mem::take(&mut self.second_writer),
                    behavior: std::mem::take(&mut self.behavior),
                    invite: std::mem::take(&mut self.invite),
                    presence: std::mem::take(&mut self.presence),
                    delegation: std::mem::take(&mut self.delegation),
                    frames: std::mem::take(&mut self.frames),
                    fiote_context: std::mem::take(&mut self.fiote_context),
                    views: std::mem::take(&mut self.views),
                    presentations: std::mem::take(&mut self.presentations),
                    scene: Some(Scene::default()),
                    dirty: true,
                    ..Session::default()
                };
                Ok(ui::NEW_SCENE.into())
            }
            Command::Open => {
                let folder = folder.ok_or(NO_FOLDER)?;
                let opened = workspace_scene::open(&folder.path).map_err(|e| e.to_string())?;
                // A folder of the first format is read and imported, never written: the draft
                // has no folder yet, and Save asks for one.
                let imported = opened.imported;
                let (scene, revision) = (opened.scene, opened.revision);
                let projection = bridge::projection(canvas, &scene);
                let selected = scene
                    .canvas
                    .as_ref()
                    .map(|b| b.handle.clone())
                    .or_else(|| scene.slots.first().map(|s| scene.handle(s)));
                let mut accepted = accepted::State::opened(opened.last_receipt);
                let recovered = match &selected {
                    Some(handle) if !imported => {
                        accepted.recover_measurement(&folder.path, &scene, &revision, handle)
                    }
                    _ => Ok(()),
                };
                *self = Session {
                    one_store: std::mem::take(&mut self.one_store),
                    assembly: std::mem::take(&mut self.assembly),
                    mount: std::mem::take(&mut self.mount),
                    authorized: std::mem::take(&mut self.authorized),
                    named_selection: std::mem::take(&mut self.named_selection),
                    second_writer: std::mem::take(&mut self.second_writer),
                    behavior: std::mem::take(&mut self.behavior),
                    invite: std::mem::take(&mut self.invite),
                    presence: std::mem::take(&mut self.presence),
                    delegation: std::mem::take(&mut self.delegation),
                    frames: std::mem::take(&mut self.frames),
                    fiote_context: std::mem::take(&mut self.fiote_context),
                    views: std::mem::take(&mut self.views),
                    presentations: std::mem::take(&mut self.presentations),
                    accepted,
                    directory: (!imported).then_some(folder),
                    scene: Some(scene),
                    revision: (!imported).then_some(revision),
                    selected,
                    dirty: imported,
                    ..Session::default()
                };
                match projection {
                    Err(reason) => return Ok(ui::opened_without_binding(&reason)),
                    Ok(Some(mv)) => moves.push(mv),
                    Ok(None) => {}
                }
                if let Err(reason) = recovered {
                    return Ok(ui::opened_without_measurement(&reason));
                }
                Ok(if imported {
                    ui::OPENED_FIRST_FORMAT
                } else {
                    ui::OPENED
                }
                .into())
            }
            Command::Save | Command::SaveCopy => {
                let copy = matches!(command, Command::SaveCopy);
                let scene = self.scene.as_ref().ok_or(ui::NO_SCENE)?;
                let (target, expected) = match (&self.directory, copy) {
                    (Some(directory), false) => (directory.clone(), self.revision.as_ref()),
                    _ => (folder.ok_or(NO_FOLDER)?, None),
                };
                let revision = workspace_scene::save(&target.path, scene, expected)
                    .map_err(|e| e.to_string())?;
                if self.directory.as_ref() != Some(&target)
                    || self.revision.as_ref() != Some(&revision)
                {
                    self.accepted.invalidate();
                }
                if copy {
                    self.accepted = accepted::State::default();
                }
                self.revision = Some(revision);
                self.directory = Some(target);
                self.dirty = false;
                Ok(ui::SAVED.into())
            }
            Command::Select { slot } => {
                let scene = self.scene.as_ref().ok_or(ui::NO_PLACEMENT)?;
                let handle = scene
                    .slots
                    .iter()
                    .find(|s| s.id.as_str() == &**slot)
                    .map(|s| scene.handle(s))
                    .ok_or(ui::NO_PLACEMENT)?;
                if self.selected.as_ref() != Some(&handle) {
                    self.accepted.invalidate();
                }
                if scene.canvas.as_ref().is_some_and(|b| b.handle == handle) {
                    fx.select = bridge::linked(scene);
                }
                self.selected = Some(handle);
                Ok(ui::EDITING.into())
            }
            Command::Undo | Command::Redo => {
                let (from, to) = if matches!(command, Command::Undo) {
                    (&mut self.undo, &mut self.redo)
                } else {
                    (&mut self.redo, &mut self.undo)
                };
                let next = from.last().ok_or(ui::NOTHING_TO_RESTORE)?;
                if let Some(binding) = &next.canvas
                    && self.scene.as_ref().is_none_or(|s| {
                        s.canvas != next.canvas
                            || s.slot(&binding.handle) != next.slot(&binding.handle)
                    })
                    && let Some(mv) = bridge::projection(canvas, next)?
                {
                    moves.push(mv);
                }
                let next = from.pop().ok_or(ui::NOTHING_TO_RESTORE)?;
                let scene = self.scene.as_mut().ok_or("Scene is unavailable.")?;
                to.push(std::mem::replace(scene, next));
                if self
                    .selected
                    .as_ref()
                    .is_none_or(|h| scene.slot(h).is_none())
                {
                    self.selected = scene.slots.first().map(|s| scene.handle(s));
                }
                self.accepted.invalidate();
                self.dirty = true;
                Ok(ui::RESTORED.into())
            }
            Command::Add { .. } | Command::Place | Command::Apply { .. } | Command::Link => {
                let scene = self.scene.as_mut().ok_or(ui::NO_SCENE)?;
                let previous = scene.clone();
                match command {
                    Command::Add { name } => self.selected = Some(scene.add_part(name.trim())?),
                    Command::Place => {
                        self.selected = Some(
                            scene.place_again(self.selected.as_ref().ok_or(ui::SELECT_FIRST)?)?,
                        )
                    }
                    Command::Link => bridge::bind(
                        canvas.ok_or(ui::bridge::NO_CANVAS)?,
                        scene,
                        self.selected.as_ref().ok_or(ui::SELECT_FIRST)?,
                    )?,
                    Command::Apply { metres, record } => {
                        let metres = coordinates(metres)?;
                        let record = record.trim();
                        let handle = self.selected.as_ref().ok_or(ui::SELECT_FIRST)?;
                        let mut next = scene.clone();
                        next.edit(
                            handle,
                            metres,
                            (!record.is_empty()).then(|| record.to_owned()),
                        )?;
                        if next.canvas.as_ref().is_some_and(|b| &b.handle == handle)
                            && let Some(mv) = bridge::projection(canvas, &next)?
                        {
                            moves.push(mv);
                        }
                        *scene = next;
                    }
                    _ => {}
                }
                self.remember(previous);
                Ok(ui::UNSAVED.into())
            }
        }
    }

    /// The document as the inspector shows it.
    fn view(&self) -> ui::View {
        let one_store = one_store::view(&self.one_store);
        let assembly = assembly::view(&self.assembly);
        let mount = mount::view(&self.mount);
        let authorized = authorized::view(&self.authorized);
        let named_selection = named_selection::view(&self.named_selection);
        let second_writer = second_writer::view(&self.second_writer);
        let behavior = behavior::view(&self.behavior);
        let invite = invite::view(&self.invite);
        let presence = presence::view(&self.presence);
        let delegation = delegation::view(&self.delegation);
        let frames = frames::view(&self.frames);
        let fiote_context = fiote_context::view(&self.fiote_context);
        let views = views::view(&self.views);
        let presentations = presentations::view(&self.presentations);
        let Some(scene) = &self.scene else {
            return ui::View {
                one_store,
                assembly,
                mount,
                authorized,
                named_selection,
                second_writer,
                behavior,
                invite,
                presence,
                delegation,
                frames,
                fiote_context,
                views,
                presentations,
                ..ui::View::default()
            };
        };
        let parts = scene
            .parts
            .iter()
            .map(|part| {
                let pin = part.pin(&scene.document).ok();
                let placements = scene
                    .slots
                    .iter()
                    .filter(|s| Some(s.pin(&scene.document)) == pin)
                    .map(|s| ui::Placement {
                        slot: s.id.as_str().into(),
                        selected: self
                            .selected
                            .as_ref()
                            .is_some_and(|h| *h == scene.handle(s)),
                    })
                    .collect();
                ui::Part {
                    name: part.name.as_str().into(),
                    placements,
                }
            })
            .collect();
        let selected = self
            .selected
            .as_ref()
            .and_then(|h| scene.slot(h))
            .map(|slot| {
                let handle = scene.handle(slot);
                let link = match &scene.canvas {
                    Some(b) if b.handle == handle => ui::bridge::Link::Linked {
                        placement: b.placement.as_str().into(),
                        room: b.room.as_str().into(),
                    },
                    Some(_) => ui::bridge::Link::Elsewhere,
                    None => ui::bridge::Link::Free,
                };
                ui::Selected {
                    root: scene.root.as_str().into(),
                    slot: slot.id.as_str().into(),
                    definition: slot.part.as_str().into(),
                    source: slot
                        .source
                        .as_ref()
                        .unwrap_or(&scene.document)
                        .as_str()
                        .into(),
                    revision: slot.revision.as_str().into(),
                    origin: PART_ORIGIN.0,
                    metres: slot.metres.map(|d| Arc::from(d.to_string())),
                    record: slot.record.as_deref().unwrap_or_default().into(),
                    link,
                }
            });
        ui::View {
            open: true,
            directory: self.directory.as_ref().map(|d| d.name.clone()),
            dirty: self.dirty,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            parts,
            selected,
            accepted: accepted::view(self),
            library: library::view(self),
            one_store,
            assembly,
            mount,
            authorized,
            named_selection,
            second_writer,
            behavior,
            invite,
            presence,
            delegation,
            frames,
            fiote_context,
            views,
            presentations,
            showcase: false,
        }
    }
}

/// A command waiting for the one that runs to end, with the folder chosen for it, if any.
struct Queued {
    /// The element that asked: a folder is asked for in its name.
    item: Option<ItemId>,
    command: Command,
    folder: Option<Folder>,
}

/// Whether `command` only selects: a later selection makes a queued one moot.
fn selects(command: &Command) -> bool {
    matches!(
        command,
        Command::Select { .. }
            | Command::Assembly(ui::assembly::Action::Select { .. })
            | Command::Behavior(ui::behavior::Action::Select { .. })
            | Command::Frames(ui::frames::Action::Select { .. })
            | Command::Views(ui::views::Action::Pick { .. })
            | Command::Presentations(ui::presentations::Action::Select { .. })
            | Command::NamedSelection(ui::named_selection::Action::Select { .. })
    )
}

/// Queues `next` behind the command that runs: a selection queued last is replaced by a newer
/// selection (coalesced). False, and nothing queued, when [`MAX_QUEUED`] commands wait already.
fn queue(waiting: &mut VecDeque<Queued>, next: Queued) -> bool {
    if next.folder.is_none()
        && selects(&next.command)
        && waiting
            .back()
            .is_some_and(|last| last.folder.is_none() && selects(&last.command))
    {
        waiting.pop_back();
    }
    if waiting.len() >= MAX_QUEUED {
        return false;
    }
    waiting.push_back(next);
    true
}

/// A workspace's document on the Content thread.
struct Slot {
    /// `None` while a command runs on a worker with it.
    session: Option<Box<Session>>,
    /// A command waits for the Stage thread's facts.
    waiting: bool,
    view: Arc<ui::View>,
    status: Arc<str>,
    /// The linked canvas placement, and its element once the Stage named it.
    linked: Option<(Pid, Option<ItemId>)>,
    /// The elements the Stage named last, by placement.
    elements: Vec<(Pid, ItemId)>,
    /// The linked item was moved while a command ran: looked at when it ends.
    dragged: bool,
    /// Commands that arrived while one ran, in order.
    queued: VecDeque<Queued>,
}

impl Default for Slot {
    fn default() -> Self {
        Slot {
            session: Some(Box::default()),
            waiting: false,
            view: Arc::default(),
            status: Arc::from(""),
            linked: None,
            elements: Vec::new(),
            dragged: false,
            queued: VecDeque::new(),
        }
    }
}

/// A command waiting for the folder the picker was asked for.
struct Asking {
    item: ItemId,
    workspace: Pid,
    command: Command,
    /// Requests of the same element this one replaced: each is refused as cancelled, which is
    /// not this request's answer.
    stale: u32,
}

/// The documents of the saved workspaces, as a World extension.
pub struct Docs {
    grants: GrantsSlot,
    /// The Program's data directory: the Showoff's example parts library is kept there.
    data: PathBuf,
    adder: Option<Adder>,
    slots: RefCell<HashMap<Pid, Slot>>,
    /// Counts the changes of any document's view or status: what the inspector follows.
    tick: Signal<u64>,
    asking: RefCell<Option<Asking>>,
}

/// The path behind a grant's source (`file:<32 hexadecimal digits>`, nothing after it).
fn granted_path(grants: &FileGrants, source: &str) -> Option<PathBuf> {
    let token = GrantToken::parse(source.strip_prefix("file:")?)?;
    Some(grants.grant(token)?.path)
}

fn bump(w: &mut World, d: &Docs) {
    let n = w.peek(d.tick).unwrap_or(0);
    w.set(d.tick, n.wrapping_add(1));
}

/// Says `text` in the status line of `workspace`'s document.
fn say(w: &mut World, d: &Docs, workspace: Pid, text: &str) {
    d.slots.borrow_mut().entry(workspace).or_default().status = Arc::from(text);
    bump(w, d);
}

/// The Showoff's facts when `ws` is the Showoff workspace.
fn showcase(w: &World, d: &Docs, ws: Pid) -> Option<Showcase> {
    crate::workspace::named(w)
        .iter()
        .any(|(pid, name)| *pid == ws && &**name == crate::driver::showoff::NAME)
        .then(|| Showcase {
            parts: d.data.join(PARTS_LIBRARY),
            assembly: d.data.join(ASSEMBLY),
            authorized: d.data.join(AUTHORIZED),
            named_selection: d.data.join(NAMED_SELECTION),
            second_writer: d.data.join(SECOND_WRITER),
            behavior: d.data.join(BEHAVIOR),
            delegation: d.data.join(DELEGATION),
            frames: d.data.join(FRAMES),
            fiote_context: d.data.join(FIOTE_CONTEXT),
            views: d.data.join(VIEWS),
            presentations: d.data.join(PRESENTATIONS),
        })
}

/// The Showoff's example parts library's folder, in the Program's data directory.
const PARTS_LIBRARY: &str = "showoff-parts.workspace";
/// The Showoff's bracket assembly's store, in the Program's data directory.
const ASSEMBLY: &str = "showoff-assembly";
/// The Showoff's surface mount's store, beside it.
const MOUNT: &str = "showoff-mount";
/// The Showoff's room queried under grants: its store, in the Program's data directory.
const AUTHORIZED: &str = "showoff-authorized";
/// The Showoff's two panels and their named selections: their store, in the Program's data
/// directory.
const NAMED_SELECTION: &str = "showoff-panels";
/// The Showoff's two writers' store and drafts, in the Program's data directory.
const SECOND_WRITER: &str = "showoff-second-writer";
/// The Showoff's sensor devices' store, in the Program's data directory.
const BEHAVIOR: &str = "showoff-behavior";
/// The Showoff's hosted bracket assembly's store, in the Program's data directory.
const INVITE: &str = "showoff-invite";
/// The Showoff's shared pointers' store, in the Program's data directory.
const PRESENCE: &str = "showoff-presence";
/// The Showoff's delegated edit's store and delegations, in the Program's data directory.
const DELEGATION: &str = "showoff-delegation";
/// The Showoff's distant close-ups' store, in the Program's data directory.
const FRAMES: &str = "showoff-frames";
/// The Showoff's room for Fiote's context: its store, in the Program's data directory.
const FIOTE_CONTEXT: &str = "showoff-fiote-context";
/// The Showoff's specimen's store, in the Program's data directory; its views' selection and
/// display unit are kept beside it, apart from the model.
const VIEWS: &str = "showoff-specimen";
/// The Showoff's parts board's store, in the Program's data directory; what its presentations
/// chose is kept beside it, apart from the content.
const PRESENTATIONS: &str = "showoff-board";

/// Installs the documents and the inspector's host; `grants` is set when the backend is open,
/// `adder` is the way to the Stage thread (without it no command reads or moves the canvas),
/// `data` the Program's data directory.
pub fn install(w: &mut World, grants: GrantsSlot, adder: Option<Adder>, data: &std::path::Path) {
    let root = w.rt.root();
    let tick = w.within(root, |w| w.signal(0u64));
    crate::driver::anatomy_reference::local::install(w,data);
    let docs = Rc::new(Docs {
        grants,
        data: data.to_path_buf(),
        adder,
        slots: RefCell::default(),
        tick,
        asking: RefCell::default(),
    });
    w.set_ext(docs.clone());
    let (shown, said, run_for) = (docs.clone(), docs.clone(), docs.clone());
    w.set_ext(Rc::new(ui::Host {
        view: Rc::new(move |w: &mut World| -> Arc<ui::View> {
            w.with(shown.tick, |_| ());
            let Some(ws) = crate::workspace::active(w) else {
                return Arc::default();
            };
            let view = shown
                .slots
                .borrow()
                .get(&ws)
                .map(|s| s.view.clone())
                .unwrap_or_default();
            if showcase(w, &shown, ws).is_some() && !view.showcase {
                return Arc::new(ui::View {
                    showcase: true,
                    ..(*view).clone()
                });
            }
            view
        }),
        status: Rc::new(move |w: &mut World| -> Arc<str> {
            w.with(said.tick, |_| ());
            crate::workspace::active(w)
                .and_then(|ws| said.slots.borrow().get(&ws).map(|s| s.status.clone()))
                .unwrap_or_else(|| Arc::from(""))
        }),
        run: Rc::new(move |w: &mut World, item: ItemId, command: Command| {
            run(w, &run_for, item, command)
        }),
    }));
    w.within(root, |w| {
        let d = docs.clone();
        w.on_shell(Rc::new(move |w: &mut World, ev: &ShellEvent| match ev {
            ShellEvent::FileGranted { item, grants } => {
                let asking = {
                    let mut a = d.asking.borrow_mut();
                    if a.as_ref().is_some_and(|a| a.item == *item) {
                        a.take()
                    } else {
                        None
                    }
                };
                let Some(asking) = asking else { return };
                let folder = grants
                    .iter()
                    .find(|g| g.scope == FileScope::Folder)
                    .and_then(|g| {
                        let path = granted_path(d.grants.get()?, &g.source)?;
                        Some(Folder {
                            path,
                            name: Arc::from(&*g.name),
                        })
                    });
                match folder {
                    Some(folder) => start(
                        w,
                        &d,
                        asking.workspace,
                        Ask::Ui(asking.command),
                        Some(folder),
                    ),
                    None => say(w, &d, asking.workspace, NO_GRANT),
                }
            }
            ShellEvent::FileRefused { item, reason } => {
                let cancelled = &**reason == lince_content::files::CANCELLED;
                let workspace = {
                    let mut asking = d.asking.borrow_mut();
                    let Some(a) = asking.as_mut().filter(|a| a.item == *item) else {
                        return;
                    };
                    if cancelled && a.stale > 0 {
                        a.stale -= 1;
                        return;
                    }
                    let workspace = a.workspace;
                    *asking = None;
                    workspace
                };
                if !cancelled {
                    say(w, &d, workspace, reason);
                }
            }
            ShellEvent::Selection { items, .. } => selected(w, &d, items),
            _ => {}
        }));
    });
}

/// A command of the components, for the document of the workspace the canvas shows.
/// Reviewed operations cannot sit in the ordinary UI queue behind an edit
/// that changes the current selection. Reserve that queue for manual input.
/// The revision advances even if a later undo restores an identical view.
pub(crate) fn review(w:&World, command:&Command)->Result<u64,String>{
    let docs=w.ext::<Docs>().ok_or("No document editor")?;
    let ws=crate::workspace::active(w).ok_or(ui::NOT_OPEN)?;
    if docs.asking.borrow().is_some(){return Err("Finish choosing the document folder".into());}
    let slots=docs.slots.borrow();
    if let Some(slot)=slots.get(&ws) {
        if slot.waiting || !slot.queued.is_empty() {return Err(ui::WORKING.into());}
        let s=slot.session.as_ref().ok_or(ui::WORKING)?;
        s.folder_for(command)?;
        match command {
            Command::Apply{metres,..}=>{ coordinates(metres)?; }
            Command::Select{slot} if !s.scene.as_ref().is_some_and(|scene|scene.slots.iter().any(|p|p.id.as_str()==slot.as_ref()))=>return Err(ui::NO_PLACEMENT.into()),
            Command::Undo if !slot.view.can_undo=>return Err("No document edit to undo".into()),
            Command::Redo if !slot.view.can_redo=>return Err("No document edit to redo".into()),
            _=>()
        }
    } else {
        Session::default().folder_for(command)?;
    }
    if matches!(command,Command::Example|Command::Assembly(_)|Command::Mount(_)|Command::OneStore(_)
        |Command::Authorized(_)|Command::NamedSelection(_)|Command::SecondWriter(_)
        |Command::Behavior(_)|Command::Invite(_)|Command::Presence(_)|Command::Delegation(_)
        |Command::Frames(_)|Command::FioteContext(_)|Command::Views(_)|Command::Presentations(_))
        && showcase(w,&docs,ws).is_none() {return Err(ui::NO_EXAMPLE.into());}
    Ok(w.peek(docs.tick).unwrap_or(0))
}

fn run(w: &mut World, d: &Rc<Docs>, item: ItemId, command: Command) {
    let Some(ws) = crate::workspace::active(w) else {
        return w.notices.push(Arc::from(ui::NOT_OPEN));
    };
    let needs = {
        let mut slots = d.slots.borrow_mut();
        let slot = slots.entry(ws).or_default();
        if slot.waiting || slot.session.is_none() {
            // Another command runs: this one waits its turn.
            Err(queue(
                &mut slot.queued,
                Queued {
                    item: Some(item),
                    command: command.clone(),
                    folder: None,
                },
            ))
        } else {
            Ok(slot
                .session
                .as_ref()
                .map_or(Err(ui::WORKING), |session| session.folder_for(&command)))
        }
    };
    let needs = match needs {
        Err(true) => return bump(w, d),
        Err(false) => Err(ui::WORKING),
        Ok(needs) => needs,
    };
    match needs {
        Err(why) => say(w, d, ws, why),
        Ok(None) => start(w, d, ws, Ask::Ui(command), None),
        Ok(Some(mode)) => {
            #[cfg(test)]
            if let Some(folder)=private_inputs::chosen(w) {
                return start(w,d,ws,Ask::Ui(command),Some(folder));
            }
            if w.pick_file(item, mode, FileScope::Folder, false).is_none() {
                return say(w, d, ws, lince_content::files::NO_PICKER);
            }
            let mut asking = d.asking.borrow_mut();
            let stale = asking
                .as_ref()
                .filter(|a| a.item == item)
                .map_or(0, |a| a.stale + 1);
            *asking = Some(Asking {
                item,
                workspace: ws,
                command,
                stale,
            });
        }
    }
}

/// Starts `ask` for `ws`'s document: through the Stage thread when it reads the canvas, then on
/// a worker.
fn start(w: &mut World, d: &Rc<Docs>, ws: Pid, ask: Ask, folder: Option<Folder>) {
    let (reads_canvas, bound) = {
        let mut slots = d.slots.borrow_mut();
        let slot = slots.entry(ws).or_default();
        match slot.session.as_ref().filter(|_| !slot.waiting) {
            Some(session) => (session.reads_canvas(&ask), session.linked()),
            None => {
                match ask {
                    Ask::Dragged => slot.dragged = true,
                    Ask::Ui(command) => {
                        let waits = Queued {
                            item: None,
                            command,
                            folder,
                        };
                        if !queue(&mut slot.queued, waits) {
                            slot.status = Arc::from(ui::WORKING);
                        }
                    }
                }
                drop(slots);
                return bump(w, d);
            }
        }
    };
    let input = Input {
        ask,
        folder,
        showcase: showcase(w, d, ws),
    };
    #[cfg(test)]
    if reads_canvas && let Some(facts)=private_inputs::canvas(w,ws) {
        return work(w,d,ws,input,Some(facts));
    }
    let showoff = input.showcase.is_some().then_some(ws);
    let adder = match &d.adder {
        Some(adder) if reads_canvas => adder,
        _ => return work(w, d, ws, input, None),
    };
    if let Some(slot) = d.slots.borrow_mut().get_mut(&ws) {
        slot.waiting = true;
    }
    let held = Arc::new(Mutex::new(Some(input)));
    let (theirs, poster) = (Arc::clone(&held), w.poster());
    let sent = adder.scene_facts(
        bound,
        showoff,
        Box::new(move |facts: bridge::StageFacts| {
            if let Some(input) = theirs.lock().ok().and_then(|mut held| held.take()) {
                poster.post(move |w: &mut World| with_facts(w, ws, input, facts));
            }
        }),
    );
    if !sent {
        if let Some(input) = held.lock().ok().and_then(|mut held| held.take()) {
            work(w, d, ws, input, None);
        }
    }
}

/// The Stage thread's facts arrived: the Records attached to the elements it named are read
/// here, and the command goes to a worker.
fn with_facts(w: &mut World, ws: Pid, input: Input, facts: bridge::StageFacts) {
    let Some(d) = w.ext::<Docs>() else { return };
    let bridge::StageFacts {
        selected,
        linked,
        scene,
        copies,
    } = facts;
    let bound = d
        .slots
        .borrow()
        .get(&ws)
        .and_then(|s| s.session.as_ref())
        .and_then(|s| s.linked());
    let mut elements: Vec<(Pid, ItemId)> = selected
        .iter()
        .filter_map(|(item, pid)| pid.map(|pid| (pid, *item)))
        .collect();
    if let (Some(pid), Some(item)) = (bound, linked) {
        elements.push((pid, item));
    }
    let mut attached = Vec::new();
    if let Some(host) = w.ext::<lince_component_hosts::ItemRecords>() {
        for (pid, item) in &elements {
            if let Some(uid) = w.untrack(|w| (host.attached)(w, Placed::Item(*item))) {
                attached.push((*pid, uid));
            }
        }
    }
    if let Some(slot) = d.slots.borrow_mut().get_mut(&ws) {
        slot.elements = elements;
    }
    let gathered = Gathered {
        active: Some(ws),
        selected: selected.iter().map(|(_, pid)| *pid).collect(),
        scene,
        attached,
        copies,
    };
    work(w, &d, ws, input, Some(gathered));
}

/// Runs the command on a worker with the session, and takes both back when it ends.
fn work(w: &mut World, d: &Rc<Docs>, ws: Pid, input: Input, gathered: Option<Gathered>) {
    let session = d.slots.borrow_mut().get_mut(&ws).and_then(|slot| {
        slot.waiting = false;
        slot.session.take()
    });
    let Some(mut session) = session else { return };
    let _ = w.job(
        move || {
            let canvas = gathered.map(|g| bridge::Canvas {
                active: g.active,
                selected: g.selected,
                scene: g
                    .scene
                    .and_then(|rows| rows.recv_timeout(JOURNAL_WAIT).ok()),
                attached: g.attached,
                copies: g.copies,
            });
            let outcome = session.run(input, canvas.as_ref());
            let view = session.view();
            (session, outcome, view)
        },
        move |w: &mut World, (session, outcome, view): (Box<Session>, Outcome, ui::View)| {
            finish(w, ws, session, outcome, view)
        },
    );
}

/// A command ended: the session is back, the inspector follows, the linked item moves.
fn finish(w: &mut World, ws: Pid, session: Box<Session>, outcome: Outcome, view: ui::View) {
    let Some(d) = w.ext::<Docs>() else { return };
    #[cfg(test)]
    private_inputs::finished(w,&outcome);
    let bound = session.linked();
    let Outcome { said, moves, fx } = outcome;
    let (dragged, select, next) = {
        let mut slots = d.slots.borrow_mut();
        let slot = slots.entry(ws).or_default();
        let next = slot.queued.pop_front();
        slot.session = Some(session);
        slot.view = Arc::new(view);
        if let Some(Ok(said) | Err(said)) = said {
            slot.status = Arc::from(said);
        }
        slot.linked =
            bound.map(|pid| (pid, slot.elements.iter().find(|e| e.0 == pid).map(|e| e.1)));
        let select = fx
            .select
            .and_then(|pid| slot.elements.iter().find(|e| e.0 == pid).map(|e| e.1));
        (std::mem::take(&mut slot.dragged), select, next)
    };
    let watched: Vec<Pid> = d
        .slots
        .borrow()
        .values()
        .filter_map(|s| s.linked.map(|l| l.0))
        .collect();
    bridge::watch(w.poster(), &watched);
    if let Some(adder) = &d.adder {
        for mv in moves {
            bridge::expect(mv.placement, mv.pos);
            adder.carry(vec![SceneOp::SetPlacement {
                pid: mv.placement,
                value: PlacementValue::Pos(mv.pos),
            }]);
        }
        // The canvas placement holds the identity of the occurrence it shows.
        if let Some((pid, value)) = fx.mark {
            adder.save(vec![SceneOp::Setting {
                pid,
                key: lince_scene::Text::from(bridge::OCCURRENCE_KEY),
                value: Some(value),
            }]);
        }
    }
    // Selecting a linked placement in the inspector selects its canvas item.
    if let Some(item) = select {
        w.select(vec![item]);
    }
    bump(w, &d);
    // The next command that waited runs now; a drag seen meanwhile follows it.
    if let Some(next) = next {
        match (next.item, next.folder) {
            (Some(item), None) => run(w, &d, item, next.command),
            (_, folder) => start(w, &d, ws, Ask::Ui(next.command), folder),
        }
    }
    if dragged {
        start(w, &d, ws, Ask::Dragged, None);
    }
}

/// The linked canvas item of a document was moved on the canvas (`bridge::saw`).
pub(crate) fn moved(w: &mut World, placement: Pid) {
    let Some(d) = w.ext::<Docs>() else { return };
    let ws = d
        .slots
        .borrow()
        .iter()
        .find(|(_, s)| s.linked.is_some_and(|l| l.0 == placement))
        .map(|(ws, _)| *ws);
    if let Some(ws) = ws {
        start(w, &d, ws, Ask::Dragged, None);
    }
}

/// The canvas selection changed to `items`: when it is the linked item of the shown
/// workspace's document alone, its placement is selected; the assembly's section says whether
/// its linked item is selected on the canvas.
fn selected(w: &mut World, d: &Docs, items: &[ItemId]) {
    let Some(ws) = crate::workspace::active(w) else {
        return;
    };
    {
        let mut slots = d.slots.borrow_mut();
        let Some(slot) = slots.get_mut(&ws) else {
            return;
        };
        let linked = slot.linked.and_then(|l| l.1);
        let alone = matches!(items, [item] if Some(*item) == linked);
        if slot.waiting {
            return;
        }
        let Some(session) = slot.session.as_mut() else {
            return;
        };
        let mut changed = std::mem::replace(&mut session.assembly.canvas_selected, alone) != alone;
        if alone {
            changed |= session.select_linked();
        }
        if !changed {
            return;
        }
        slot.view = Arc::new(session.view());
    }
    bump(w, d);
}

#[cfg(test)]
pub(crate) mod private_inputs;

#[cfg(test)]
pub(crate) fn mount_saved_for_test(w:&mut World, ws:Pid, dir:&std::path::Path) {
    let session=tests::saved(dir);
    let docs=w.ext::<Docs>().expect("installed document host");
    let mut slots=docs.slots.borrow_mut();
    let slot=slots.entry(ws).or_default();
    slot.view=Arc::new(session.view());
    slot.session=Some(Box::new(session));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui_run(s: &mut Session, command: Command) -> Result<String, String> {
        s.run(
            Input {
                ask: Ask::Ui(command),
                folder: None,
                showcase: None,
            },
            None,
        )
        .said
        .expect("a command says something")
    }

    #[test]
    fn a_new_scene_takes_parts_placements_and_coordinates() {
        let mut s = Session::default();
        assert_eq!(
            ui_run(
                &mut s,
                Command::Add {
                    name: "Bracket".into()
                }
            ),
            Err(ui::NO_SCENE.to_string())
        );
        assert_eq!(ui_run(&mut s, Command::New), Ok(ui::NEW_SCENE.to_string()));
        assert_eq!(
            ui_run(
                &mut s,
                Command::Add {
                    name: " Bracket ".into()
                }
            ),
            Ok(ui::UNSAVED.to_string())
        );
        assert_eq!(ui_run(&mut s, Command::Place), Ok(ui::UNSAVED.to_string()));
        let v = s.view();
        assert!(
            v.open
                && v.dirty
                && v.can_undo
                && !v.can_redo
                && v.directory.is_none()
                && v.accepted.is_none()
        );
        assert_eq!(
            (
                v.parts.len(),
                &*v.parts[0].name,
                v.parts[0].placements.len()
            ),
            (1, "Bracket", 2)
        );
        assert!(
            v.parts[0].placements[1].selected,
            "the new copy is the selected one"
        );
        let apply = Command::Apply {
            metres: ["1.50".into(), "-2".into(), "0".into()],
            record: String::new(),
        };
        assert_eq!(ui_run(&mut s, apply), Ok(ui::UNSAVED.to_string()));
        let selected = s.view().selected.expect("a selected placement");
        assert_eq!(
            selected.metres.map(|m| m.to_string()),
            ["1.5".to_string(), "-2".to_string(), "0".to_string()]
        );
        assert_eq!(selected.link, ui::bridge::Link::Free);
        let bad = Command::Apply {
            metres: ["one".into(), "0".into(), "0".into()],
            record: String::new(),
        };
        assert!(ui_run(&mut s, bad).is_err());
        assert_eq!(
            s.view().selected.map(|p| p.metres[0].to_string()),
            Some("1.5".to_string())
        );
    }

    #[test]
    fn undo_and_redo_walk_the_drafts_steps() {
        let mut s = Session::default();
        assert_eq!(
            ui_run(&mut s, Command::Undo),
            Err(ui::NOTHING_TO_RESTORE.to_string())
        );
        ui_run(&mut s, Command::New).unwrap();
        ui_run(
            &mut s,
            Command::Add {
                name: "Bracket".into(),
            },
        )
        .unwrap();
        ui_run(
            &mut s,
            Command::Add {
                name: "Bolt".into(),
            },
        )
        .unwrap();
        assert_eq!(ui_run(&mut s, Command::Undo), Ok(ui::RESTORED.to_string()));
        assert_eq!(s.view().parts.len(), 1);
        assert!(s.view().can_redo);
        assert_eq!(ui_run(&mut s, Command::Redo), Ok(ui::RESTORED.to_string()));
        assert_eq!(s.view().parts.len(), 2);
    }

    #[test]
    fn a_folder_is_asked_for_only_where_one_is_needed() {
        let mut s = Session::default();
        assert_eq!(s.folder_for(&Command::Open), Ok(Some(FileMode::ReadWrite)));
        assert_eq!(s.folder_for(&Command::Save), Err(ui::NO_SCENE));
        assert_eq!(
            s.folder_for(&Command::Library(ui::library::Action::Browse)),
            Err(ui::library::NO_DESTINATION)
        );
        ui_run(&mut s, Command::New).unwrap();
        assert_eq!(
            s.folder_for(&Command::Save),
            Ok(Some(FileMode::ReadWrite)),
            "a first save chooses the folder"
        );
        assert_eq!(
            s.folder_for(&Command::SaveCopy),
            Ok(Some(FileMode::ReadWrite))
        );
        assert_eq!(
            s.folder_for(&Command::Library(ui::library::Action::Browse)),
            Ok(Some(FileMode::Read))
        );
        assert_eq!(s.folder_for(&Command::Undo), Ok(None));
        s.directory = Some(Folder {
            path: PathBuf::from("/nonexistent/scene"),
            name: "scene".into(),
        });
        assert_eq!(
            s.folder_for(&Command::Save),
            Ok(None),
            "a later save writes where it was opened"
        );
        assert_eq!(
            ui_run(&mut s, Command::SaveCopy),
            Err(NO_FOLDER.to_string())
        );
    }

    /// A new scene with a Bracket placed once, saved into a new folder under `dir`.
    pub(super) fn saved(dir: &std::path::Path) -> Session {
        let mut s = Session::default();
        ui_run(&mut s, Command::New).unwrap();
        ui_run(
            &mut s,
            Command::Add {
                name: "Bracket".into(),
            },
        )
        .unwrap();
        let folder = Folder {
            path: dir.join("bracket.workspace"),
            name: "bracket.workspace".into(),
        };
        let said = s
            .run(
                Input {
                    ask: Ask::Ui(Command::Save),
                    folder: Some(folder),
                    showcase: None,
                },
                None,
            )
            .said;
        assert_eq!(said, Some(Ok(ui::SAVED.to_string())));
        s
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-scene-doc-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn accepted(s: &mut Session, action: ui::accepted::Action) -> Result<String, String> {
        ui_run(s, Command::Accepted(action))
    }

    #[test]
    fn an_interrupted_reply_is_recovered_by_retrying_the_same_request() {
        let dir = scratch("retry");
        let mut s = saved(&dir);
        let said = accepted(&mut s, ui::accepted::Action::Interrupt).unwrap();
        assert!(
            said.starts_with("Reply interrupted after publication."),
            "{said}"
        );
        let v = s.view().accepted.expect("a published document");
        assert!(
            v.pending && !v.can_copy,
            "nothing else is published meanwhile"
        );
        assert_eq!(
            s.view().parts[0].placements.len(),
            1,
            "the session did not hear the reply"
        );
        assert_eq!(
            accepted(&mut s, ui::accepted::Action::Retry),
            Ok(ui::accepted::RECOVERED_ORIGINAL.to_string())
        );
        let v = s.view();
        assert_eq!(
            v.parts[0].placements.len(),
            2,
            "the copy was published once"
        );
        assert!(!v.accepted.unwrap().pending);
        assert_eq!(
            accepted(&mut s, ui::accepted::Action::Retry),
            Err(ui::accepted::NO_PENDING.to_string())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_held_measurement_is_discarded_once_a_newer_one_ran() {
        let dir = scratch("hold");
        let mut s = saved(&dir);
        assert_eq!(
            accepted(&mut s, ui::accepted::Action::Hold),
            Ok(ui::accepted::HELD.to_string())
        );
        assert!(s.view().accepted.unwrap().held);
        let measured = accepted(&mut s, ui::accepted::Action::Measure).unwrap();
        assert_eq!(measured, ui::accepted::measured(0.0));
        assert_eq!(
            accepted(&mut s, ui::accepted::Action::Deliver),
            Ok(ui::accepted::DISCARDED.to_string())
        );
        assert!(!s.view().accepted.unwrap().held);
        accepted(&mut s, ui::accepted::Action::Hold).unwrap();
        assert_eq!(
            accepted(&mut s, ui::accepted::Action::Cancel),
            Ok(ui::accepted::CANCELLED.to_string())
        );
        assert_eq!(
            accepted(&mut s, ui::accepted::Action::Deliver),
            Err(ui::accepted::NO_HELD.to_string())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_example_parts_library_is_written_once_and_browsed_in_the_showoff() {
        let dir = scratch("parts");
        let mut s = Session::default();
        ui_run(&mut s, Command::New).unwrap();
        let example = Command::Library(ui::library::Action::Example);
        assert_eq!(
            ui_run(&mut s, example.clone()),
            Err(ui::library::NO_EXAMPLE.to_string()),
            "only in the Showoff"
        );
        let showcase = Showcase {
            parts: dir.join(PARTS_LIBRARY),
            assembly: dir.join(ASSEMBLY),
            authorized: dir.join(AUTHORIZED),
            second_writer: dir.join(SECOND_WRITER),
            behavior: dir.join(BEHAVIOR),
            delegation: dir.join(DELEGATION),
            frames: dir.join(FRAMES),
            fiote_context: dir.join(FIOTE_CONTEXT),
            views: dir.join(VIEWS),
            presentations: dir.join(PRESENTATIONS),
            named_selection: dir.join(NAMED_SELECTION),
        };
        let browse = |s: &mut Session| {
            s.run(
                Input {
                    ask: Ask::Ui(example.clone()),
                    folder: None,
                    showcase: Some(showcase.clone()),
                },
                None,
            )
            .said
            .expect("a command says something")
        };
        let first = browse(&mut s).unwrap();
        assert!(first.starts_with("Choose a definition"), "{first}");
        let listed = s
            .view()
            .library
            .source
            .expect("the library browsed")
            .available
            .len();
        assert!(listed > 0);
        assert_eq!(browse(&mut s), Ok(first), "written once, browsed again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_bracket_example_needs_the_showoff_and_its_canvas() {
        let mut s = Session::default();
        assert_eq!(
            ui_run(&mut s, Command::Example),
            Err(ui::NO_EXAMPLE.to_string())
        );
        let input = Input {
            ask: Ask::Ui(Command::Example),
            folder: None,
            showcase: Some(Showcase {
                parts: PathBuf::from("/nonexistent/parts"),
                assembly: PathBuf::from("/nonexistent/assembly"),
                authorized: PathBuf::from("/nonexistent/authorized"),
                named_selection: PathBuf::from("/nonexistent/named-selection"),
                second_writer: PathBuf::from("/nonexistent/second-writer"),
                behavior: PathBuf::from("/nonexistent/behavior"),
                delegation: PathBuf::from("/nonexistent/delegation"),
                frames: PathBuf::from("/nonexistent/frames"),
                fiote_context: PathBuf::from("/nonexistent/fiote-context"),
                views: PathBuf::from("/nonexistent/views"),
                presentations: PathBuf::from("/nonexistent/presentations"),
            }),
        };
        assert_eq!(
            s.run(input, None).said,
            Some(Err(ui::bridge::NO_CANVAS.to_string()))
        );
        let empty = bridge::Canvas::default();
        let input = Input {
            ask: Ask::Ui(Command::Example),
            folder: None,
            showcase: Some(Showcase {
                parts: PathBuf::from("/nonexistent/parts"),
                assembly: PathBuf::from("/nonexistent/assembly"),
                authorized: PathBuf::from("/nonexistent/authorized"),
                named_selection: PathBuf::from("/nonexistent/named-selection"),
                second_writer: PathBuf::from("/nonexistent/second-writer"),
                behavior: PathBuf::from("/nonexistent/behavior"),
                delegation: PathBuf::from("/nonexistent/delegation"),
                frames: PathBuf::from("/nonexistent/frames"),
                fiote_context: PathBuf::from("/nonexistent/fiote-context"),
                views: PathBuf::from("/nonexistent/views"),
                presentations: PathBuf::from("/nonexistent/presentations"),
            }),
        };
        assert_eq!(
            s.run(input, Some(&empty)).said,
            Some(Err(ui::NO_EXAMPLE.to_string())),
            "no bracket in the workbench's Room"
        );
        assert!(!s.view().open, "nothing changed");
    }

    #[test]
    fn linking_needs_the_canvas() {
        let mut s = Session::default();
        ui_run(&mut s, Command::New).unwrap();
        ui_run(
            &mut s,
            Command::Add {
                name: "Bracket".into(),
            },
        )
        .unwrap();
        assert_eq!(
            ui_run(&mut s, Command::Link),
            Err(ui::bridge::NO_CANVAS.to_string())
        );
        assert!(!s.select_linked(), "nothing is linked");
    }

    #[test]
    fn the_one_store_fills_moves_interrupts_and_reopens_in_the_showoff() {
        let dir = scratch("one-store");
        let mut s = Session::default();
        let fill = Command::OneStore(ui::one_store::Action::Fill);
        assert_eq!(
            ui_run(&mut s, fill.clone()),
            Err(ui::one_store::SHOWOFF_ONLY.to_string())
        );
        let showcase = Showcase {
            parts: dir.join(PARTS_LIBRARY),
            assembly: dir.join(ASSEMBLY),
            authorized: dir.join(AUTHORIZED),
            second_writer: dir.join(SECOND_WRITER),
            behavior: dir.join(BEHAVIOR),
            delegation: dir.join(DELEGATION),
            frames: dir.join(FRAMES),
            fiote_context: dir.join(FIOTE_CONTEXT),
            views: dir.join(VIEWS),
            presentations: dir.join(PRESENTATIONS),
            named_selection: dir.join(NAMED_SELECTION),
        };
        let chosen = Folder {
            path: dir.join("one-store"),
            name: "one-store".into(),
        };
        std::fs::create_dir_all(&chosen.path).unwrap();
        let run = |s: &mut Session, action: ui::one_store::Action| {
            s.run(
                Input {
                    ask: Ask::Ui(Command::OneStore(action)),
                    folder: Some(chosen.clone()),
                    showcase: Some(showcase.clone()),
                },
                None,
            )
            .said
            .expect("a command says something")
        };
        use ui::one_store::Action;
        assert_eq!(
            run(&mut s, Action::Reopen),
            Err(ui::one_store::NOTHING_TO_REOPEN.to_string())
        );
        let filled = run(&mut s, Action::Fill).unwrap();
        assert!(
            filled.starts_with("Filled a grid of 10,000 placements."),
            "{filled}"
        );
        assert_eq!(
            run(&mut s, Action::Move),
            Ok(ui::one_store::MOVED.to_string())
        );
        let v = s.view().one_store;
        assert_eq!(v.store.as_ref().map(|s| s.placements), Some(10_000));
        let write = v.last_write.expect("the last write");
        assert!(write.bytes > 0 && write.bytes < 300, "{write:?}");
        assert_eq!(
            run(&mut s, Action::Interrupt),
            Ok(ui::one_store::ARMED.to_string())
        );
        let interrupted = run(&mut s, Action::Move).unwrap();
        assert!(
            interrupted.starts_with("The save stopped after "),
            "{interrupted}"
        );
        assert!(s.view().one_store.store.is_none());
        let reopened = run(&mut s, Action::Reopen).unwrap();
        assert!(
            reopened.starts_with("Reopened the one store: 10,000 placements, 1 edit recovered, "),
            "{reopened}"
        );
        assert!(
            !reopened.contains(" 0 bytes"),
            "the unfinished save was dropped: {reopened}"
        );
        assert_eq!(
            run(&mut s, Action::Fill),
            Err(ui::one_store::NOT_EMPTY.to_string()),
            "a folder with a store in it is not filled over"
        );
        assert!(s.view().one_store.store.is_some(), "the open store stays");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_authorized_query_answers_each_participant_in_the_showoff() {
        use ui::authorized::{Action, Who};
        let dir = scratch("authorized");
        let mut s = Session::default();
        assert_eq!(
            ui_run(&mut s, Command::Authorized(Action::Load)),
            Err(ui::authorized::SHOWOFF_ONLY.to_string())
        );
        let showcase = Showcase {
            parts: dir.join(PARTS_LIBRARY),
            assembly: dir.join(ASSEMBLY),
            authorized: dir.join(AUTHORIZED),
            second_writer: dir.join(SECOND_WRITER),
            behavior: dir.join(BEHAVIOR),
            delegation: dir.join(DELEGATION),
            frames: dir.join(FRAMES),
            fiote_context: dir.join(FIOTE_CONTEXT),
            views: dir.join(VIEWS),
            presentations: dir.join(PRESENTATIONS),
            named_selection: dir.join(NAMED_SELECTION),
        };
        let run = |s: &mut Session, action: Action| {
            s.run(
                Input {
                    ask: Ask::Ui(Command::Authorized(action)),
                    folder: None,
                    showcase: Some(showcase.clone()),
                },
                None,
            )
            .said
            .expect("a command says something")
        };
        assert_eq!(
            run(&mut s, Action::Query),
            Err(ui::authorized::NO_ROOM.to_string())
        );
        assert_eq!(
            run(&mut s, Action::Load),
            Ok(ui::authorized::LOADED.to_string())
        );
        let reply = |s: &Session| s.view().authorized.reply.expect("a reply");

        // The visitor: the public closure, with poses and names.
        assert_eq!(
            run(&mut s, Action::Query),
            Ok("Answered the visitor: 8 of 52 occurrences.".to_string())
        );
        let first = reply(&s);
        assert_eq!((first.first, first.last, first.total), (1, 8, 52));
        assert_eq!(&*first.fields, "pose, name");
        assert!(first.more && !first.regranted);
        assert!(run(&mut s, Action::Next).is_ok());
        assert_eq!(reply(&s).first, 9);

        // The editor pages, loses the interior between two pages, and its first page can no
        // longer attach.
        assert_eq!(
            run(&mut s, Action::AskAs(Who::Editor)),
            Ok("Asking as editor.".to_string())
        );
        assert!(s.view().authorized.reply.is_none());
        assert_eq!(
            run(&mut s, Action::Query),
            Ok("Answered the editor: 8 of 88 occurrences.".to_string())
        );
        assert_eq!(
            run(&mut s, Action::Late),
            Ok(ui::authorized::ATTACHED.to_string())
        );
        assert_eq!(
            run(&mut s, Action::Narrow),
            Ok(ui::authorized::NARROWED_EDITOR.to_string())
        );
        assert_eq!(
            run(&mut s, Action::Next),
            Ok("Answered the editor: 8 of 52 occurrences.".to_string())
        );
        assert!(reply(&s).regranted);
        assert_eq!(s.view().authorized.grant.map(|g| g.epoch), Some(2));
        assert_eq!(
            run(&mut s, Action::Late),
            Ok(ui::authorized::LATE_REFUSED.to_string())
        );

        // 10,000 hidden objects: the visitor's page is the same bytes as before.
        run(&mut s, Action::AskAs(Who::Visitor)).unwrap();
        run(&mut s, Action::Query).unwrap();
        let before = reply(&s);
        assert_eq!(
            run(&mut s, Action::Hide),
            Ok(ui::authorized::hidden(10_000, 10_104))
        );
        assert_eq!(s.view().authorized.room.map(|r| r.placements), Some(10_100));
        run(&mut s, Action::Query).unwrap();
        assert_eq!(s.view().authorized.same_bytes, Some(true));
        assert_eq!(reply(&s), before);

        // A captured page stays current until a member changes.
        assert_eq!(
            run(&mut s, Action::Capture),
            Ok(ui::authorized::captured(8))
        );
        let checked = run(&mut s, Action::Check).unwrap();
        assert_eq!(
            checked,
            "Captured selection: 8 members · 8 current, 0 changed, 0 unavailable"
        );
        assert_eq!(
            run(&mut s, Action::AskAs(Who::Host)),
            Ok("Asking as host.".to_string())
        );
        assert_eq!(
            run(&mut s, Action::Narrow),
            Err(ui::authorized::NOT_NARROWED.to_string())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// D02.7: a command that arrives while another runs waits its turn, in order; a selection
    /// queued after a selection replaces it; only a full queue refuses.
    #[test]
    fn commands_wait_their_turn_and_selections_coalesce() {
        let waits = |command: Command| Queued {
            item: Some(7),
            command,
            folder: None,
        };
        let select = |slot: &str| Command::Select {
            slot: Arc::from(slot),
        };
        let mut waiting = VecDeque::new();
        assert!(queue(&mut waiting, waits(Command::Undo)));
        assert!(queue(&mut waiting, waits(select("slot_1"))));
        assert!(queue(&mut waiting, waits(select("slot_2"))));
        assert!(queue(&mut waiting, waits(Command::Undo)));
        let order: Vec<Command> = waiting.iter().map(|q| q.command.clone()).collect();
        assert_eq!(
            order,
            vec![Command::Undo, select("slot_2"), Command::Undo],
            "the newer selection replaced the older; two undos both wait"
        );
        while waiting.len() < MAX_QUEUED {
            assert!(queue(&mut waiting, waits(Command::Redo)));
        }
        assert!(
            !queue(&mut waiting, waits(Command::Redo)),
            "a full queue refuses"
        );
    }

    /// Stage 017's showcase: the display corner's context for the host and the visitor, a
    /// continuation expired by a move by hand, deltas, Fiote asked with the context, and 10,000
    /// selected items under the cap.
    #[test]
    fn the_fiote_context_is_given_in_the_showoff() {
        use ui::fiote_context::{self as fc, Action, Chosen, Reader};
        let dir = scratch("fiote-context");
        let mut s = Session::default();
        assert_eq!(
            ui_run(&mut s, Command::FioteContext(Action::Load)),
            Err(fc::SHOWOFF_ONLY.to_string())
        );
        let showcase = Showcase {
            parts: dir.join(PARTS_LIBRARY),
            assembly: dir.join(ASSEMBLY),
            authorized: dir.join(AUTHORIZED),
            second_writer: dir.join(SECOND_WRITER),
            behavior: dir.join(BEHAVIOR),
            delegation: dir.join(DELEGATION),
            frames: dir.join(FRAMES),
            fiote_context: dir.join(FIOTE_CONTEXT),
            views: dir.join(VIEWS),
            presentations: dir.join(PRESENTATIONS),
            named_selection: dir.join(NAMED_SELECTION),
        };
        let run = |s: &mut Session, action: Action| {
            s.run(
                Input {
                    ask: Ask::Ui(Command::FioteContext(action)),
                    folder: None,
                    showcase: Some(showcase.clone()),
                },
                None,
            )
            .said
            .expect("a command says something")
        };
        assert_eq!(run(&mut s, Action::Whole), Err(fc::NO_ROOM.to_string()));
        assert_eq!(run(&mut s, Action::Load), Ok(fc::LOADED.to_string()));
        assert_eq!(s.view().fiote_context.room, Some(100));
        assert_eq!(
            run(&mut s, Action::Whole),
            Err(fc::NO_SELECTION.to_string())
        );
        assert_eq!(
            run(&mut s, Action::Select(Chosen::Corner)),
            Ok(fc::SELECTED_CORNER.to_string())
        );
        let shown = |s: &Session| s.view().fiote_context.shown.expect("a context");

        // The host: 16 members, nothing withheld, more than one page under the cap.
        assert_eq!(
            run(&mut s, Action::Whole),
            Ok("Gave the host the whole context: 16 members.".to_string())
        );
        let h = shown(&s);
        assert_eq!(h.total, 16);
        assert_eq!(&*h.omitted.fields, "none");
        assert_eq!(h.omitted.unavailable, 0);
        assert!(h.more && h.bytes <= h.cap);
        assert_eq!(h.frame.as_deref(), Some("root"));
        assert_eq!(run(&mut s, Action::Next), Ok(fc::PAGED.to_string()));
        assert_eq!(shown(&s).first, h.last + 1);

        // A new first page; a selected shelf moved by hand expires its continuation.
        run(&mut s, Action::Whole).unwrap();
        assert_eq!(run(&mut s, Action::Move), Ok(fc::moved("Public shelf")));
        assert_eq!(run(&mut s, Action::Next), Ok(fc::EXPIRED.to_string()));
        assert_eq!(
            run(&mut s, Action::Since),
            Ok("Gave the host a delta: 1 changed, 0 removed.".to_string())
        );

        // The visitor: 8 members, poses and names only, 8 unavailable.
        assert_eq!(
            run(&mut s, Action::ReadAs(Reader::Visitor)),
            Ok("Reading as visitor.".to_string())
        );
        assert_eq!(run(&mut s, Action::Since), Err(fc::NO_SINCE.to_string()));
        assert_eq!(
            run(&mut s, Action::Whole),
            Ok("Gave the visitor the whole context: 8 members.".to_string())
        );
        let v = shown(&s);
        assert_eq!(&*v.omitted.fields, "definition, source, record, overridden");
        assert_eq!(v.omitted.unavailable, 8);
        assert!(!v.more && v.bytes <= v.cap);

        // Fiote is asked with the context, then with a delta after a move by hand.
        assert_eq!(
            run(&mut s, Action::Hand),
            Ok("Asked Fiote with the whole context: 8 members.".to_string())
        );
        assert_eq!(
            s.view().fiote_context.handed.map(|h| h.unavailable),
            Some(8)
        );
        run(&mut s, Action::Move).unwrap();
        assert_eq!(
            run(&mut s, Action::Hand),
            Ok("Asked Fiote with a delta: 1 changed, 0 removed.".to_string())
        );

        // 10,000 selected as the host: under the cap; one edit, then a delta.
        run(&mut s, Action::ReadAs(Reader::Host)).unwrap();
        assert_eq!(
            run(&mut s, Action::Select(Chosen::Many)),
            Ok(fc::SELECTED_MANY.to_string())
        );
        assert_eq!(run(&mut s, Action::Hand), Err(fc::TOO_WIDE.to_string()));
        assert_eq!(
            run(&mut s, Action::Whole),
            Ok("Gave the host the whole context: 10,000 members.".to_string())
        );
        let many = shown(&s);
        assert!(many.more && many.bytes <= many.cap);
        assert_eq!(many.cap, lince_journal::model::context::CAP);
        assert_eq!(run(&mut s, Action::Move), Ok(fc::moved("Host annotation")));
        assert_eq!(
            run(&mut s, Action::Since),
            Ok("Gave the host a delta: 1 changed, 0 removed.".to_string())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
