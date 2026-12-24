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
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_controls::look::{self, BODY, INK, MUTED, SMALL};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

pub const HEADING: &str = "Scene document";
pub const CLOSE: &str = "Close scene inspector";
pub const NEW: &str = "New scene";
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
pub const UNAVAILABLE: &str = "Scene documents are not available yet.";

pub const NEW_SCENE: &str = "New scene. Add a part, then save.";
pub const OPENED: &str = "Opened the published scene.";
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
pub const MAX_FIELD: usize = 160;
pub const UNDO_STEPS: usize = 16;

pub fn opened_without_binding(reason: &str) -> String {
    format!("Opened the scene. Canvas binding unavailable: {reason}")
}

pub fn opened_without_measurement(reason: &str) -> String {
    format!("Opened the scene. Saved measurement unavailable: {reason}")
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Part {
    pub name: Arc<str>,
    pub placements: Vec<Placement>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Placement {
    pub slot: Arc<str>,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Selected {
    pub root: Arc<str>,
    pub slot: Arc<str>,
    pub definition: Arc<str>,
    pub source: Arc<str>,
    pub revision: Arc<str>,
    pub origin: u32,
    pub metres: [Arc<str>; 3],
    pub record: Arc<str>,
    pub link: bridge::Link,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct View {
    pub open: bool,
    pub directory: Option<Arc<str>>,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub parts: Vec<Part>,
    pub selected: Option<Selected>,
    pub accepted: Option<accepted::View>,
    pub library: library::View,
    pub one_store: one_store::View,
    pub assembly: assembly::View,
    pub mount: mount::View,
    pub authorized: authorized::View,
    pub named_selection: named_selection::View,
    pub second_writer: second_writer::View,
    pub behavior: behavior::View,
    pub invite: invite::View,
    pub presence: presence::View,
    pub delegation: delegation::View,
    pub frames: frames::View,
    pub fiote_context: fiote_context::View,
    pub views: views::View,
    pub presentations: presentations::View,
    pub showcase: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(
    description = "What the user asked of the open workspace's document, with what was typed."
)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Command {
    New,
    #[schemars(description = "The Showoff's bracket example, as a new draft.")]
    Example,
    #[schemars(
        description = "Ask for a folder and open the document published there, dropping the draft."
    )]
    Open,
    #[schemars(description = "Write the draft to its folder; a draft with none asks for one.")]
    Save,
    #[schemars(description = "Ask for another folder and publish the draft there.")]
    SaveCopy,
    #[schemars(description = "A new part named `name`, placed once at the origin.")]
    Add {
        name: String,
    },
    #[schemars(description = "Another placement of the selected one's part.")]
    Place,
    Select {
        slot: Arc<str>,
    },
    #[schemars(description = "The selected placement's coordinates and Record.")]
    Apply {
        metres: [String; 3],
        record: String,
    },
    #[schemars(
        description = "Link the one selected canvas item, a member of a Room, to the selected placement."
    )]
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

pub type ViewOf = dyn Fn(&mut World) -> Arc<View>;
pub type StatusOf = dyn Fn(&mut World) -> Arc<str>;
pub type Run = dyn Fn(&mut World, ItemId, Command);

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

#[derive(Clone)]
pub struct Cx {
    pub host: Rc<Host>,
    pub st: Shown,
    pub item: ItemId,
    pub workspaces: Signal<Vec<crate::model::WorkspaceRow>>,
    pub location: Rc<Cell<Option<[NodeIdx; 3]>>>,
}

impl Cx {
    pub fn send(&self, w: &mut World, command: Command) {
        w.set(self.st.said, Arc::from(""));
        (self.host.run)(w, self.item, command);
    }

    pub fn say(&self, w: &mut World, text: &str) {
        w.set(self.st.said, Arc::from(text));
    }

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

    pub fn coordinates(&self, w: &World) -> [String; 3] {
        match self.location.get() {
            Some(fields) => fields.map(|f| look::field_text(w, f)),
            None => Default::default(),
        }
    }
}

pub fn directory_line(view: &View) -> String {
    match &view.directory {
        Some(name) => format!("Scene directory: {name}"),
        None => NO_DIRECTORY.to_string(),
    }
}

pub fn placement_caption(p: &Placement) -> String {
    format!(
        "{} {}",
        if p.selected { "Selected" } else { "Placement" },
        p.slot
    )
}

pub fn details(s: &Selected) -> String {
    format!(
        "Root {}\nSlot {}\nDefinition {}\nSource document {}\nRevision {}\nLocal origin element {}",
        s.root, s.slot, s.definition, s.source, s.revision, s.origin
    )
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sections {
    pub accepted: bool,
    pub library: bool,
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
    let name = look::field(w, holder, PART_NAME, "", MAX_FIELD);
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
        fields[i] = look::sized_field(
            w,
            holder,
            axis,
            &s.metres[i],
            MAX_FIELD,
            look::FieldWidth::Columns(16),
        );
    }
    cx.location.set(Some(fields));
    let record = look::field(w, holder, RECORD, &s.record, MAX_FIELD);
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
