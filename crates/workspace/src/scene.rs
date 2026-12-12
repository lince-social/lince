//! The Scene document inspector of the edit panel's Workspaces page (parity EM57–EM62; EL-64):
//! a workspace's model document — parts, their placements in exact metres, the definitions they
//! pin — opened from a folder, edited as a draft, saved, undone and redone.
//!
//! The components keep no document and know no backend: the document, its folder and every rule of
//! it are the Program's, reached through [`Host`] (a World extension). The Program gives the open
//! workspace's document as plain data ([`View`]) and its status line; what the user asks leaves
//! as a [`Command`] with what was typed. The inspector is rows over that view, built again when
//! the view changes and only then: a refused command changes the status line alone, so what is
//! typed in the fields stays.
//!
//! **No path is typed here** (`05u` #40): "Open directory", a first "Save scene" and "Save to a
//! new directory" ask for the folder through the interface's file picker, and the inspector
//! shows the folder by its own name.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`accepted`] | "Accepted edits and measurements": receipts and distance measurements |
//! | [`assembly`] | "Bracket assembly": an assembly that is a definition, placed twice, on the one store |
//! | [`authorized`] | "Authorized query": a room of three overlapping sources queried by three participants |
//! | [`behavior`] | "Selectable behavior": a device placed twice, each occurrence choosing its own inert behavior model |
//! | [`bridge`] | the link of a placement to a canvas item in a Room |
//! | [`invite`] | "Invite someone": the bracket assembly hosted for an identified editor and a restricted visitor |
//! | [`delegation`] | "Delegated edit": Fiote edits under a delegation through the native operations, and the operator continues |
//! | [`fiote_context`] | "Fiote context": the bounded, revisioned context of a selection Fiote is given under a grant |
//! | [`frames`] | "Distant frames": two distant close-ups whose frames each declare a unit, read from two cameras |
//! | [`library`] | the Definition library |
//! | [`mount`] | "Surface mount": a Sand mounted on a wall's face, on the one store |
//! | [`one_store`] | "One store": a model document of 10,000 placements on the one store |
//! | [`presence`] | "Share pointers": an editor's pointer and a visitor's avatar, each seen from the other's own view |
//! | [`second_writer`] | "Second writer": two writers' drafts, field-level acceptance, the conflict view |
//! | [`views`] | "Flat and spatial views": one microscopic specimen in an orthographic and a perspective view, picked in either |
//! | [`presentations`] | "Second presentation": one content on a surface and a HUD, each with its own anchor, layout and focus, sharing leased draw products |
//! | [`named_selection`] | "Named selection": a picked face kept by stable id through a reorder and a split of its source, repaired from its last pose |
//!
//! What is shown and what is collapsed is view state ([`Shown`]), kept apart from the rows; the
//! draft itself lasts with the Program until Lince closes and is written only by Save.
//!
//! **The Showoff's controls** (the old inspector's, word for word): in the Showoff workspace, whose
//! model workbench holds the bracket ([`View::showcase`]), the inspector also offers "Try the bracket
//! example", and its sections the example parts library, publishing a copy with an interrupted
//! reply and holding a measurement — with what only they lead to: "Retry the same request",
//! "Finish the held measurement" and "Cancel the held measurement". Its "One store" section
//! (stage 005b) fills a document of 10,000 placements on the one store, shows what the last save
//! wrote and how long it took to be acknowledged, and interrupts a save before its sync. Its
//! "Bracket assembly" section (stage 005c) holds the assembly the bracket example opens: its
//! occurrences by slot path, the selected one's turn, undo, reopening, and a link to a Room
//! member that selects in both directions. Under "Accepted edits and measurements", its "Second
//! writer" section (stage 005d) has two writers move the bracket assembly's placements from one
//! revision: moves that do not touch both land, and a conflict is kept in its draft. Its
//! "Selectable behavior" section (stage 006) places the sensor device of fixture B42 twice and
//! has each occurrence choose one of its two inert behavior models, with its parameters. Its
//! "Invite someone" section (stage 010) hosts the bracket assembly for an identified editor and,
//! once allowed, a restricted visitor, who sees the public projection and comes back to only
//! what changed. Its "Share pointers" section (stage 015) lets the editor and the visitor of
//! the hosted bracket assembly show each other a pointer or an avatar, each from its own view.
//! Its "Authorized query" section (stage 016) queries a room of three overlapping sources as the
//! host, an editor or a visitor, each answered from what its grant lets it see, through a
//! narrowed grant, a late reply, 10,000 hidden objects and a captured selection. Its "Delegated
//! edit" section (stage 012) delegates one placement of the bracket assembly to Fiote (a
//! scripted Actor), which edits through the same operations and receipts as the native
//! controls, while the operator undoes, edits, saves and reopens by hand. Its
//! "Distant frames" section (stage 007) holds fixture B13: two close-ups 8,000 km apart under a
//! moving parent, every frame in its own unit, measured from two cameras, with the canvas
//! calibration and a chain of sixteen nested frames. Its "Fiote context" section (stage 017)
//! asks for the context of a selection of the Authorized query's room as the host or the
//! visitor: bounded by a byte cap, continued by handles that expire when the selection changes,
//! answered with a delta after an edit, and carried by a delegated request for Fiote.
//! Its "Flat and spatial views" section (stage 008) holds a microscopic specimen seen in an
//! orthographic and a perspective view, each with its root frame's render unit: a pick in
//! either selects the same occurrence, and lengths are shown in any unit by exact conversion.
//! Its "Named selection" section (stage 013) names a picked face of a panel by its stable id,
//! shows the same selection after a reorder of the panel's source, keeps it unresolved after an
//! ambiguous split and repairs it from its last pose.
//! Its "Surface mount" section (stage 022) holds a Sand against the plane chart of a wall's
//! face: the wall turns, is triangulated again and removed, and the mount follows, keeps its
//! place on the face, or waits at its last pose for repair.

pub mod accepted;
pub mod assembly;
pub mod authorized;
pub mod behavior;
pub mod bridge;
pub mod delegation;
pub mod fiote_context;
pub mod frames;
pub mod invite;
pub mod library;
pub mod mount;
pub mod named_selection;
pub mod one_store;
pub mod presence;
pub mod presentations;
pub mod second_writer;
pub mod views;

use crate::model::Model;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const HEADING: &str = "Scene document";
pub const CLOSE: &str = "Close scene inspector";
pub const NEW: &str = "New scene";
/// The Showoff's example: the bracket of its model workbench, placed twice, its second placement
/// linked to the bracket on the canvas; beside it, the bracket assembly on the one store
/// ([`assembly`]).
pub const EXAMPLE: &str = "Try the bracket example";
pub const EXAMPLE_READY: &str = "Drag the Bracket and undo. Save the scene, then open Accepted edits and measurements to try recovering a lost reply.";
pub const NO_EXAMPLE: &str = "Open the model workbench in the showoff workspace.";
pub const OPEN: &str = "Open directory";
pub const DISCARD_AND_OPEN: &str = "Discard scene edits and open directory";
pub const SAVE: &str = "Save scene";
pub const SAVE_COPY: &str = "Save to a new directory";
pub const UNDO: &str = "Undo scene edit";
pub const REDO: &str = "Redo scene edit";
pub const PARTS: &str = "Parts and placements";
pub const PART_NAME: &str = "New part name";
pub const ADD: &str = "Create part and place it";
pub const SELECTED: &str = "Selected placement";
pub const PLACE: &str = "Place another copy of this part";
pub const AXES: [&str; 3] = ["X (m)", "Y (m)", "Z (m)"];
pub const RECORD: &str = "Record UID (optional)";
pub const APPLY: &str = "Apply to selected placement";
pub const NO_DIRECTORY: &str = "Scene directory: none yet. Save chooses it.";
/// Said without the Program's part.
pub const UNAVAILABLE: &str = "Scene documents are not available yet.";

pub const NEW_SCENE: &str = "New scene. Add a part, then save.";
pub const OPENED: &str = "Opened the published scene.";
/// Said when the folder opened holds the first scene format, which is read and never written.
pub const OPENED_FIRST_FORMAT: &str =
    "Opened a scene of the first format. Save it to a new directory to keep it on the one store.";
pub const OTHER_LOCATION: &str = "Use Save to a new directory for another location.";
pub const NO_SCENE: &str = "Create or open a scene first.";
pub const SAVED: &str = "Saved the scene.";
pub const EDITING: &str = "Editing this placement.";
pub const NO_PLACEMENT: &str = "Placement is unavailable.";
pub const UNSAVED: &str = "Unsaved scene edit.";
pub const SELECT_FIRST: &str = "Select a placement.";
pub const NO_NAME: &str = "Missing part name.";
pub const NOTHING_TO_RESTORE: &str = "No scene edit to restore.";
pub const RESTORED: &str = "Restored the scene edit.";
pub const WORKING: &str = "Still working on the last request.";
pub const NOT_OPEN: &str = "Open a workspace first.";
/// The longest text a coordinate, a Record UID or a part name takes in its field.
pub const MAX_FIELD: usize = 160;
/// The undo steps a draft keeps.
pub const UNDO_STEPS: usize = 16;

/// "Opened the scene. Canvas binding unavailable: {reason}".
pub fn opened_without_binding(reason: &str) -> String {
    format!("Opened the scene. Canvas binding unavailable: {reason}")
}

/// "Opened the scene. Saved measurement unavailable: {reason}".
pub fn opened_without_measurement(reason: &str) -> String {
    format!("Opened the scene. Saved measurement unavailable: {reason}")
}

/// A part of the document and its placements, as the list shows them.
#[derive(Clone, Debug, Default, PartialEq)]
#[derive(serde::Serialize)]
pub struct Part {
    pub name: Arc<str>,
    pub placements: Vec<Placement>,
}

/// One placement of a part: its slot's identity and whether it is the selected one.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Placement {
    pub slot: Arc<str>,
    pub selected: bool,
}

/// The selected placement's details and values.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct Selected {
    pub root: Arc<str>,
    pub slot: Arc<str>,
    pub definition: Arc<str>,
    pub source: Arc<str>,
    pub revision: Arc<str>,
    /// The local origin element of the pinned definition.
    pub origin: u32,
    /// Exact metres in the root frame, as text.
    pub metres: [Arc<str>; 3],
    /// The Record's UID, empty when none is bound.
    pub record: Arc<str>,
    pub link: bridge::Link,
}

/// The open workspace's scene document, as the inspector shows it.
#[derive(Clone, Debug, Default, PartialEq)]
#[derive(serde::Serialize)]
pub struct View {
    /// A document is open: a new draft or one read from a folder.
    pub open: bool,
    /// Its folder's own name, once it has one.
    pub directory: Option<Arc<str>>,
    /// It holds edits no Save wrote.
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub parts: Vec<Part>,
    pub selected: Option<Selected>,
    /// Accepted edits, once the document was saved or opened (it has a published revision).
    pub accepted: Option<accepted::View>,
    pub library: library::View,
    /// The Showoff's model document on the one store.
    pub one_store: one_store::View,
    /// The Showoff's bracket assembly on the one store.
    pub assembly: assembly::View,
    /// The Showoff's surface mount on the one store.
    pub mount: mount::View,
    /// The Showoff's room of three sources, queried under grants.
    pub authorized: authorized::View,
    /// The Showoff's two panels and the named selections on their sources.
    pub named_selection: named_selection::View,
    /// The Showoff's two writers of one model document.
    pub second_writer: second_writer::View,
    /// The Showoff's sensor devices and their behavior models.
    pub behavior: behavior::View,
    /// The Showoff's hosted bracket assembly, its editor and its visitor.
    pub invite: invite::View,
    /// The Showoff's shared pointers on the hosted bracket assembly.
    pub presence: presence::View,
    /// The Showoff's delegated edit: Fiote under a delegation, and the native continuation.
    pub delegation: delegation::View,
    /// The Showoff's distant close-ups and their frames.
    pub frames: frames::View,
    /// The Showoff's context of a selection for Fiote.
    pub fiote_context: fiote_context::View,
    /// The Showoff's specimen in an orthographic and a perspective view.
    pub views: views::View,
    /// The Showoff's parts board on a surface and a HUD.
    pub presentations: presentations::View,
    /// The workspace is the Showoff, whose model workbench holds the bracket: its controls show.
    pub showcase: bool,
}

/// What the user asked of the open workspace's document, with what was typed.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize,serde::Deserialize,schemars::JsonSchema)]
#[serde(tag="op",content="args",rename_all="kebab-case",deny_unknown_fields)]
pub enum Command {
    New,
    /// The Showoff's bracket example, as a new draft.
    Example,
    /// Ask for a folder and open the document published there, dropping the draft.
    Open,
    /// Write the draft to its folder; a draft with none asks for one.
    Save,
    /// Ask for another folder and publish the draft there.
    SaveCopy,
    /// A new part named `name`, placed once at the origin.
    Add {
        name: String,
    },
    /// Another placement of the selected one's part.
    Place,
    Select {
        slot: Arc<str>,
    },
    /// The selected placement's coordinates and Record.
    Apply {
        metres: [String; 3],
        record: String,
    },
    /// Link the one selected canvas item, a member of a Room, to the selected placement.
    Link,
    Undo,
    Redo,
    Accepted(accepted::Action),
    Library(library::Action),
    OneStore(one_store::Action),
    Assembly(assembly::Action),
    Mount(mount::Action),
    Authorized(authorized::Action),
    NamedSelection(named_selection::Action),
    SecondWriter(second_writer::Action),
    Behavior(behavior::Action),
    Invite(invite::Action),
    Presence(presence::Action),
    Delegation(delegation::Action),
    Frames(frames::Action),
    FioteContext(fiote_context::Action),
    Views(views::Action),
    Presentations(presentations::Action),
}

/// The document as shown, tracked: the inspector follows it.
pub type ViewOf = dyn Fn(&mut World) -> Arc<View>;
/// The document's status line, tracked.
pub type StatusOf = dyn Fn(&mut World) -> Arc<str>;
/// Carries out a command for the open workspace's document; the item is the element that asks
/// (a folder is asked for in its name).
pub type Run = dyn Fn(&mut World, ItemId, Command);

/// The Program's part: the open workspace's document and what carries its commands out. With
/// none installed the inspector says scene documents are not available.
#[derive(Clone)]
pub struct Host {
    pub view: Rc<ViewOf>,
    pub status: Rc<StatusOf>,
    pub run: Rc<Run>,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("scene::Host")
    }
}

/// What of the inspector is open, apart from its rows (a World extension, made at first use):
/// the inspector itself, its two sections, the library's full pins; and what the components say in
/// the status line themselves, until the next command.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub inspector: Signal<bool>,
    pub accepted: Signal<bool>,
    pub library: Signal<bool>,
    pub pins: Signal<bool>,
    pub one_store: Signal<bool>,
    pub assembly: Signal<bool>,
    pub mount: Signal<bool>,
    pub authorized: Signal<bool>,
    pub named_selection: Signal<bool>,
    pub second_writer: Signal<bool>,
    pub behavior: Signal<bool>,
    pub invite: Signal<bool>,
    pub presence: Signal<bool>,
    pub delegation: Signal<bool>,
    pub frames: Signal<bool>,
    pub fiote_context: Signal<bool>,
    pub views: Signal<bool>,
    pub presentations: Signal<bool>,
    pub said: Signal<Arc<str>>,
}

/// The inspector's view state, made under the root scope the first time it is asked for.
pub fn shown(w: &mut World) -> Shown {
    if let Some(s) = w.ext::<Shown>() {
        return *s;
    }
    let root = w.rt.root();
    let s = w.within(root, |w| Shown {
        inspector: w.signal(false),
        accepted: w.signal(false),
        library: w.signal(false),
        pins: w.signal(false),
        one_store: w.signal(false),
        assembly: w.signal(false),
        mount: w.signal(false),
        authorized: w.signal(false),
        named_selection: w.signal(false),
        second_writer: w.signal(false),
        behavior: w.signal(false),
        invite: w.signal(false),
        presence: w.signal(false),
        delegation: w.signal(false),
        frames: w.signal(false),
        fiote_context: w.signal(false),
        views: w.signal(false),
        presentations: w.signal(false),
        said: w.signal(Arc::from("")),
    });
    w.set_ext(Rc::new(s));
    s
}

/// What a control of the inspector needs to send a command.
#[derive(Clone)]
pub struct Cx {
    pub host: Rc<Host>,
    pub st: Shown,
    /// The element the inspector is in.
    pub item: ItemId,
    /// The list of workspaces: the status line follows the open one.
    pub workspaces: Signal<Vec<crate::model::WorkspaceRow>>,
    /// The coordinate fields of the selected placement, once built ("Publish placement
    /// coordinates" reads them too).
    pub location: Rc<Cell<Option<[NodeIdx; 3]>>>,
}

impl Cx {
    /// Sends `command`; what the components said themselves leaves the status line.
    pub fn send(&self, w: &mut World, command: Command) {
        w.set(self.st.said, Arc::from(""));
        (self.host.run)(w, self.item, command);
    }

    /// The components say `text` in the status line, until the next command.
    pub fn say(&self, w: &mut World, text: &str) {
        w.set(self.st.said, Arc::from(text));
    }

    /// A button that sends `command`.
    pub fn button(
        &self,
        w: &mut World,
        parent: NodeIdx,
        caption: &str,
        command: Command,
    ) -> NodeIdx {
        let cx = self.clone();
        look::button(w, parent, caption, move |w| cx.send(w, command.clone()))
    }

    /// What the coordinate fields hold now, trimmed (empty without them).
    pub fn coordinates(&self, w: &World) -> [String; 3] {
        match self.location.get() {
            Some(fields) => fields.map(|f| look::field_text(w, f)),
            None => Default::default(),
        }
    }
}

/// The line that names the document's folder.
pub fn directory_line(view: &View) -> String {
    match &view.directory {
        Some(name) => format!("Scene directory: {name}"),
        None => NO_DIRECTORY.to_string(),
    }
}

/// A placement's button: "Selected {slot}" or "Placement {slot}".
pub fn placement_caption(p: &Placement) -> String {
    format!(
        "{} {}",
        if p.selected { "Selected" } else { "Placement" },
        p.slot
    )
}

/// The selected placement's details (EM59).
pub fn details(s: &Selected) -> String {
    format!(
        "Root {}\nSlot {}\nDefinition {}\nSource document {}\nRevision {}\nLocal origin element {}",
        s.root, s.slot, s.definition, s.source, s.revision, s.origin
    )
}

/// Builds the inspector under `page` (the Workspaces page), for the element `item`: collapsed it
/// is one button, "Scene document". It shows the document of the open workspace, and follows
/// the list of workspaces to know when another one is opened.
pub fn section(w: &mut World, page: NodeIdx, model: &Rc<Model>, item: ItemId) {
    let st = shown(w);
    let holder = look::column(w, page, 6.0);
    let Some(host) = w.ext::<Host>() else {
        look::label(w, holder, BODY, INK, HEADING);
        look::paragraph(w, holder, SMALL, MUTED, UNAVAILABLE);
        return;
    };
    presentations::install(w, &host, model);
    let (h, m) = (host.clone(), model.clone());
    let view = w.memo(move |w| {
        w.with(m.workspaces, |_| ());
        (h.view)(w)
    });
    let workspaces = model.workspaces;
    w.effect(move |w| {
        if !w.get(st.inspector) {
            w.untrack(|w| {
                look::button(w, holder, HEADING, move |w| w.set(st.inspector, true));
            });
            return;
        }
        let v = w.read(view);
        let open = Sections {
            accepted: w.get(st.accepted),
            library: w.get(st.library),
            pins: w.get(st.pins),
            one_store: w.get(st.one_store),
            assembly: w.get(st.assembly),
            mount: w.get(st.mount),
            authorized: w.get(st.authorized),
            named_selection: w.get(st.named_selection),
            second_writer: w.get(st.second_writer),
            behavior: w.get(st.behavior),
            invite: w.get(st.invite),
            presence: w.get(st.presence),
            delegation: w.get(st.delegation),
            frames: w.get(st.frames),
            fiote_context: w.get(st.fiote_context),
            views: w.get(st.views),
            presentations: w.get(st.presentations),
        };
        let cx = Cx {
            host: host.clone(),
            st,
            item,
            workspaces,
            location: Rc::new(Cell::new(None)),
        };
        w.untrack(|w| draw(w, holder, &cx, &v, open));
    });
}

/// Which sections of the inspector are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sections {
    pub accepted: bool,
    pub library: bool,
    /// The library shows source documents and full revisions.
    pub pins: bool,
    pub one_store: bool,
    pub assembly: bool,
    pub mount: bool,
    pub authorized: bool,
    pub named_selection: bool,
    pub second_writer: bool,
    pub behavior: bool,
    pub invite: bool,
    pub presence: bool,
    pub delegation: bool,
    pub frames: bool,
    pub fiote_context: bool,
    pub views: bool,
    pub presentations: bool,
}

fn draw(w: &mut World, holder: NodeIdx, cx: &Cx, v: &View, open: Sections) {
    let st = cx.st;
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(st.inspector, false));
    look::label(w, holder, SMALL, MUTED, &directory_line(v));
    if !v.dirty {
        cx.button(w, holder, NEW, Command::New);
        if v.showcase {
            cx.button(w, holder, EXAMPLE, Command::Example);
        }
    }
    cx.button(
        w,
        holder,
        if v.dirty { DISCARD_AND_OPEN } else { OPEN },
        Command::Open,
    );
    let (host, workspaces) = (cx.host.clone(), cx.workspaces);
    look::status(w, holder, "Scene document status", move |w| {
        w.with(workspaces, |_| ());
        let said = w.get(st.said);
        if said.is_empty() {
            (host.status)(w)
        } else {
            said
        }
    });
    if v.showcase {
        one_store::controls(w, holder, cx, &v.one_store, open.one_store);
        assembly::controls(w, holder, cx, &v.assembly, open.assembly);
        mount::controls(w, holder, cx, &v.mount, open.mount);
        authorized::controls(w, holder, cx, &v.authorized, open.authorized);
        named_selection::controls(w, holder, cx, &v.named_selection, open.named_selection);
        behavior::controls(w, holder, cx, &v.behavior, open.behavior);
        invite::controls(w, holder, cx, &v.invite, open.invite);
        presence::controls(w, holder, cx, &v.presence, open.presence);
        delegation::controls(w, holder, cx, &v.delegation, open.delegation);
        frames::controls(w, holder, cx, &v.frames, open.frames);
        fiote_context::controls(w, holder, cx, &v.fiote_context, open.fiote_context);
        views::controls(w, holder, cx, &v.views, open.views);
        presentations::controls(w, holder, cx, &v.presentations, open.presentations);
    }
    if !v.open {
        return;
    }
    cx.button(w, holder, SAVE, Command::Save);
    cx.button(w, holder, SAVE_COPY, Command::SaveCopy);
    if let Some(a) = &v.accepted {
        accepted::controls(w, holder, cx, a, open.accepted, v.showcase);
        if v.showcase && open.accepted {
            second_writer::controls(w, holder, cx, &v.second_writer, open.second_writer);
        }
    }
    library::controls(w, holder, cx, &v.library, open, v.showcase);
    if v.can_undo {
        cx.button(w, holder, UNDO, Command::Undo);
    }
    if v.can_redo {
        cx.button(w, holder, REDO, Command::Redo);
    }
    look::label(w, holder, BODY, INK, PARTS);
    let name = look::input(
        w,
        holder,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        PART_NAME,
        "",
        MAX_FIELD,
    );
    let add = cx.clone();
    look::on_submit(w, name, {
        let add = add.clone();
        move |w| {
            let name = look::field_text(w, name);
            add.send(w, Command::Add { name });
        }
    });
    look::button(w, holder, ADD, move |w| {
        let name = look::field_text(w, name);
        add.send(w, Command::Add { name });
    });
    for part in &v.parts {
        look::label(w, holder, BODY, INK, &part.name);
        for p in &part.placements {
            cx.button(
                w,
                holder,
                &placement_caption(p),
                Command::Select {
                    slot: p.slot.clone(),
                },
            );
        }
    }
    let Some(s) = &v.selected else { return };
    look::label(w, holder, BODY, INK, SELECTED);
    look::paragraph(w, holder, SMALL, MUTED, &details(s));
    cx.button(w, holder, PLACE, Command::Place);
    bridge::controls(w, holder, cx, &s.link);
    let mut fields = [0 as NodeIdx; 3];
    for (i, axis) in AXES.iter().enumerate() {
        look::label(w, holder, SMALL, MUTED, axis);
        fields[i] = look::input(
            w,
            holder,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            axis,
            &s.metres[i],
            MAX_FIELD,
        );
    }
    cx.location.set(Some(fields));
    look::label(w, holder, SMALL, MUTED, RECORD);
    let record = look::input(
        w,
        holder,
        LayoutStyle::default().w(Sizing::Fill(1.0)),
        RECORD,
        &s.record,
        MAX_FIELD,
    );
    let apply = cx.clone();
    look::button(w, holder, APPLY, move |w| {
        let metres = apply.coordinates(w);
        let record = look::field_text(w, record);
        apply.send(w, Command::Apply { metres, record });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_named_or_said_missing() {
        let mut v = View::default();
        assert_eq!(directory_line(&v), NO_DIRECTORY);
        v.directory = Some(Arc::from("bracket.workspace"));
        assert_eq!(directory_line(&v), "Scene directory: bracket.workspace");
    }

    #[test]
    fn a_placement_reads_selected_or_placement() {
        let p = Placement {
            slot: Arc::from("slot_1"),
            selected: false,
        };
        assert_eq!(placement_caption(&p), "Placement slot_1");
        assert_eq!(
            placement_caption(&Placement {
                selected: true,
                ..p
            }),
            "Selected slot_1"
        );
    }

    #[test]
    fn the_details_name_every_identity() {
        let s = Selected {
            root: "root_1".into(),
            slot: "slot_1".into(),
            definition: "part_1".into(),
            source: "doc_1".into(),
            revision: "sha256:ab".into(),
            origin: 0,
            metres: ["0".into(), "0".into(), "0".into()],
            record: "".into(),
            link: bridge::Link::Free,
        };
        assert_eq!(
            details(&s),
            "Root root_1\nSlot slot_1\nDefinition part_1\nSource document doc_1\nRevision sha256:ab\nLocal origin element 0"
        );
    }
}
