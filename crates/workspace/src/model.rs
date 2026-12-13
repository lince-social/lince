//! The workspace's state as these components show it, and what they ask the Program to do.
//!
//! Workspaces, settings, the selection, the store's catalogue and the edit mode are not Records:
//! they belong to the saved scene, the backend's configuration and the Stage. The Program keeps
//! them and sets them here ([`Model`]); the components' rows read them as signals. What the user does
//! with them leaves as [`Op`]s that the Program takes ([`Model::take_ops`]) and turns into
//! scene operations, configuration writes and Stage requests (`05ac` §1: "each change is one scene
//! operation"). Nothing here keeps a copy of a Record.

use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::vocab::{ItemId, Placed, WindowId};
use lince_content::world::World;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

/// One workspace in the edit panel's list (EM51).
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRow {
    pub id: u32,
    /// Its number, if it has one ("·" otherwise).
    pub number: Option<u32>,
    pub name: Arc<str>,
    /// The open workspace.
    pub active: bool,
}

/// A workspace in the trash (EM56, CF27).
#[derive(Clone, Debug, PartialEq)]
pub struct TrashRow {
    pub id: u32,
    pub name: Arc<str>,
    /// Days left, rounded up.
    pub days_left: u32,
}

/// The store's groups (EM69).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreGroup {
    Sands,
    Castles,
}

/// An item kind the store offers (EM70).
#[derive(Clone, Debug, PartialEq)]
pub struct StoreKind {
    /// The kind's id, given back in [`Op::AddItem`].
    pub kind: Arc<str>,
    pub name: Arc<str>,
    pub description: Arc<str>,
    /// Logical px.
    pub size: [f32; 2],
    pub group: StoreGroup,
}

/// The store's gallery, as the Program made it ([`Op::OpenGallery`]): a Stage workspace no canvas
/// shows and nothing saves, holding one inert copy of each kind the store offers in its default
/// size and state (`World::set_inert`). Each store row shows its kind's part of it live in its
/// miniature (`World::preview_part`), as the old store showed a scaled copy of each component.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gallery {
    /// Its Stage workspace.
    pub workspace: u8,
    /// Each kind's place in it (x, y, w, h in world units), by the kind's id; a kind not listed
    /// has no copy there.
    pub parts: Vec<(Arc<str>, [f32; 4])>,
}

/// An item of the open workspace, as the store's "In this workspace" lists it (EM71).
#[derive(Clone, Debug, PartialEq)]
pub struct PlacedItem {
    pub item: ItemId,
    /// "{kind} {n}".
    pub name: Arc<str>,
    pub size: [f32; 2],
    /// It holds text areas the text page edits.
    pub has_text: bool,
}

/// A dependency's licence (EM82).
#[derive(Clone, Debug, PartialEq)]
pub struct Licence {
    pub name: Arc<str>,
    pub author: Arc<str>,
    pub text: Arc<str>,
}

/// The inspection overlays the General tab switches (EM45).
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Inspect {
    Click,
    Hover,
    Groups,
    Events,
    Hidden,
}

impl Inspect {
    pub const ALL: [Inspect; 5] = [
        Inspect::Click,
        Inspect::Hover,
        Inspect::Groups,
        Inspect::Events,
        Inspect::Hidden,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Inspect::Click => "Click",
            Inspect::Hover => "Hover",
            Inspect::Groups => "Groups",
            Inspect::Events => "Events",
            Inspect::Hidden => "Hidden",
        }
    }
}

/// The settings the edit panel shows and changes.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Settings {
    /// "Always show controls" (EM42, CC6).
    pub always_controls: bool,
    /// Physics in the open workspace (EM43).
    pub physics: bool,
    /// The workspace settings file, for "Reload workspace settings from {path}".
    pub settings_path: Arc<str>,
    /// "Settings error" and its reason (EM43).
    pub settings_error: Option<Arc<str>>,
    /// Tiling in the open workspace (EM44).
    pub tiling: bool,
    /// The inspection overlays, in [`Inspect::ALL`] order (EM45).
    pub inspect: [bool; 5],
    pub shader_effects: bool,
    pub reduced_motion: bool,
    /// Window and canvas appearance (EM46): logical units, logical units, milliseconds.
    pub shadow_radius: f32,
    pub blur_radius: f32,
    pub fade_ms: u32,
    /// Deletion confirmation (EM49, CF18–CF20).
    pub confirm_items: bool,
    pub confirm_records: bool,
    /// A deletion setting is being saved.
    pub saving_deletion: bool,
    pub deletion_error: Option<Arc<str>>,
    /// The trash's retention, 1–365 days (EM55).
    pub retention_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            always_controls: false,
            physics: true,
            settings_path: Arc::from("workspace.toml"),
            settings_error: None,
            tiling: false,
            inspect: [false; 5],
            shader_effects: true,
            reduced_motion: false,
            shadow_radius: 12.0,
            blur_radius: 0.0,
            fade_ms: 0,
            confirm_items: true,
            confirm_records: true,
            saving_deletion: false,
            deletion_error: None,
            retention_days: 10,
        }
    }
}

/// One setting's new value.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Setting {
    AlwaysControls(bool),
    Physics(bool),
    Tiling(bool),
    Inspect(Inspect, bool),
    ShaderEffects(bool),
    ReducedMotion(bool),
    ShadowRadius(f32),
    BlurRadius(f32),
    FadeMs(u32),
    ConfirmItems(bool),
    ConfirmRecords(bool),
    RetentionDays(u32),
}

impl Setting {
    /// The Program's accepted domain, shared by manual and delegated commands.
    pub fn valid(&self) -> bool {
        match self {
            Self::ShadowRadius(r) | Self::BlurRadius(r) => r.is_finite() && *r >= 0.,
            Self::FadeMs(ms) => *ms <= 10_000,
            Self::RetentionDays(days) => (1..=365).contains(days),
            _ => true,
        }
    }

    /// Read just this setting, including the chosen inspection overlay.
    pub fn current(&self, settings: &Settings) -> Self {
        use Setting::*;
        match self {
            AlwaysControls(_) => AlwaysControls(settings.always_controls),
            Physics(_) => Physics(settings.physics),
            Tiling(_) => Tiling(settings.tiling),
            Inspect(kind, _) => {
                let slot = crate::model::Inspect::ALL
                    .iter()
                    .position(|k| k == kind)
                    .expect("inspection overlay index");
                Inspect(*kind, settings.inspect[slot])
            }
            ShaderEffects(_) => ShaderEffects(settings.shader_effects),
            ReducedMotion(_) => ReducedMotion(settings.reduced_motion),
            ShadowRadius(_) => ShadowRadius(settings.shadow_radius),
            BlurRadius(_) => BlurRadius(settings.blur_radius),
            FadeMs(_) => FadeMs(settings.fade_ms),
            ConfirmItems(_) => ConfirmItems(settings.confirm_items),
            ConfirmRecords(_) => ConfirmRecords(settings.confirm_records),
            RetentionDays(_) => RetentionDays(settings.retention_days),
        }
    }
}

/// What the user asked of the workspace, for the Program to carry out.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Op {
    Set(Setting),
    ReloadWorkspaceSettings,
    CreateWorkspace,
    RenameWorkspace {
        id: u32,
        name: Arc<str>,
    },
    SwitchWorkspace(u32),
    TrashWorkspace(u32),
    RestoreWorkspace(u32),
    /// Add an item of the store's kind at the centre of the view, in the open workspace.
    AddItem {
        kind: Arc<str>,
    },
    /// The store was shown for the first time: the Program makes its gallery once and sets
    /// [`Model::gallery`].
    OpenGallery,
    /// Remove an item (through the deletion confirmation).
    RemoveItem(ItemId),
    /// Remove these canvas items, as one undo step, if the workspace they were gathered in is
    /// still the active one; Records are never touched (CF10–CF13).
    DeleteItems(Vec<ItemId>),
    /// Open the text page of an item.
    EditText(ItemId),
    EditComponent(ItemId),
    SurfaceEffect(ItemId),
    /// Run a desktop command by its Operation path ("/launch/terminal"), as its shortcut would.
    RunCommand(Arc<str>),
    /// Save these bindings to `interface.lingua`, replacing it atomically; the Stage then uses them
    /// (SK59).
    SaveBindings(crate::keys::Bindings),
    /// What the user chose on the tutorial's card.
    Tutorial(crate::tutorial::TutorialOp),
    /// Open a workspace on this output, focusing an item of it (Overview, OV21).
    OpenWorkspace {
        workspace: u32,
        item: Option<ItemId>,
    },
    /// Show Stage workspace `workspace` in 3D (`spatial`) or flat (the toolbar's View control, the
    /// General page's entry). The Program saves the workspace's mode (`Cameras::dim`), turns the
    /// Stage's view (`set_workspace_spatial`), installs the workspace's World on its first turn to
    /// 3D, and sets [`Model::spatial`] again; until then nothing changes on the screen.
    SetSpatial {
        workspace: u8,
        spatial: bool,
    },
    /// A file picker's choice was confirmed in `folder` for the requester named `requester`
    /// (`PickerAsk::name`), a folder other than the one kept for it: the Program keeps it across
    /// restarts (EL-49). The picker has already updated [`Model::last_folders`].
    FolderChosen {
        requester: Arc<str>,
        folder: PathBuf,
    },
}

/// The workspace's state, set by the Program, and its outbox.
pub struct Model {
    /// The Stage's edit mode for this output (from `UiEvent::Mode`, approved).
    pub edit: Signal<bool>,
    pub workspaces: Signal<Vec<WorkspaceRow>>,
    pub trash: Signal<Vec<TrashRow>>,
    pub settings: Signal<Settings>,
    /// The selection, in the order its items were selected (`ShellEvent::Selection`): what the
    /// edit panel lists and acts on.
    pub selection: Signal<Vec<ItemId>>,
    /// The program windows of the selection, in order (`ShellEvent::Selection`, stage DS-48).
    pub selection_windows: Signal<Vec<WindowId>>,
    /// Every program window and its title, as the Program keeps it from the window list (on map,
    /// unmap and a title change): what the panel and the deletion dialog call a window.
    pub windows: Signal<Vec<(WindowId, Arc<str>)>>,
    /// Program windows whose program has not answered a ping for 5 s (the Compositor's W-09), as
    /// sorted Stage window ids: set by the Program from the glue's window list
    /// (`WindowList::connect_not_responding`); empty while every program answers. Closing such a
    /// window (`World::close_windows`) ends its program.
    pub not_responding: Signal<Vec<WindowId>>,
    /// Program windows shared with a call's guests and how many guests may operate each (stage
    /// 026), as sorted Stage window ids: set by the Program from the glue's window list
    /// (`WindowList::connect_shared`); empty while no window is shared.
    pub shared_windows: Signal<Vec<(WindowId, u8)>>,
    /// Why the Stage refused the newest group command (`ShellEvent::CommandRefused`, DS-50), until
    /// the selection changes.
    pub refused: Signal<Option<Arc<str>>>,
    pub store: Signal<Vec<StoreKind>>,
    /// The store's gallery once the Program made it: what the store's miniatures show.
    pub gallery: Signal<Option<Gallery>>,
    /// Whether [`Op::OpenGallery`] was asked for.
    gallery_asked: std::cell::Cell<bool>,
    pub placed: Signal<Vec<PlacedItem>>,
    pub licences: Signal<Vec<Licence>>,
    /// The zoom of the canvas each Stage workspace shows (`ShellEvent::CanvasZoom`), for the
    /// corner controls' percentage (CC17).
    pub zooms: Signal<rustc_hash::FxHashMap<u8, f64>>,
    /// Which Stage workspaces show in 3D (absent: flat), as the Program keeps it from every path
    /// that changes a workspace's mode ([`Op::SetSpatial`], its commands `view.spatial` and
    /// `view.flat`, a workspace loaded spatial): the toolbar's View control and the General page's
    /// entry show it.
    pub spatial: Signal<rustc_hash::FxHashMap<u8, bool>>,
    /// The folder each file picker requester last chose in, by its name (`PickerAsk::name`, the
    /// requesting item's title): a picker opens there again. The Program sets it at start from
    /// what it keeps across restarts; a picker updates it at once when a choice is confirmed in
    /// another folder, and pushes [`Op::FolderChosen`] for the Program to keep (EL-49).
    pub last_folders: Signal<rustc_hash::FxHashMap<Arc<str>, PathBuf>>,
    /// The canvas workspace each output shows, by output (`ShellEvent::WorkspaceShown`, which the
    /// components hear themselves): where a notice is made, since an element pinned to the screen shows
    /// on the output that shows its workspace.
    pub shown: Signal<rustc_hash::FxHashMap<u8, u8>>,
    /// What each Stage workspace is called, by its Stage index (absent: not named here): set by
    /// the Program with `workspaces`, from every path that names, adds or removes one. The
    /// switcher's list says where each entry is with it (RS6).
    pub workspace_names: Signal<rustc_hash::FxHashMap<u8, Arc<str>>>,
    /// The desktop commands the palette lists after its own (OP14–OP16), from the shortcut table.
    pub commands: Signal<Vec<crate::palette::CommandRow>>,
    /// Every command that can be bound, in the editor's order (SK16).
    pub command_table: Signal<Vec<crate::keys::CommandDef>>,
    /// The active bindings (the accepted `interface.lingua`).
    pub bindings: Signal<crate::keys::Bindings>,
    /// The lesson the tutorial's card shows, while one runs.
    pub lesson: Signal<Option<crate::tutorial::Lesson>>,
    /// The handbook pages a lesson starts from, in the handbook's order (TU1, TU11): the card's
    /// "Start another page" and the palette's practice rows start them (`TutorialOp::Start`).
    pub lesson_pages: Signal<Vec<crate::tutorial::LessonPage>>,
    /// The items Overview shows, by workspace id, with their boxes in the preview (from the Stage).
    pub overview_items: Signal<Vec<(u32, crate::overview::OverviewItem)>>,
    /// What each workspace's live preview needs (its Stage workspace, the rectangle the Stage fits,
    /// the items' world boxes), as the Stage holds them when Overview opens: set by the Program
    /// with `overview_items`. A workspace without one shows no preview, and its buttons are placed
    /// from `overview_items`' fractions (EL-51).
    pub overview_spaces: Signal<Vec<crate::overview::OverviewSpace>>,
    ops: RefCell<Vec<Op>>,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model")
            .field("ops", &self.ops.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Model {
    /// The model, its signals owned by `scope` (outside every item's rows).
    pub fn new(w: &mut World, scope: ScopeId) -> Model {
        w.within(scope, |w| Model {
            edit: w.signal(false),
            workspaces: w.signal(Vec::new()),
            trash: w.signal(Vec::new()),
            settings: w.signal(Settings::default()),
            selection: w.signal(Vec::new()),
            selection_windows: w.signal(Vec::new()),
            windows: w.signal(Vec::new()),
            not_responding: w.signal(Vec::new()),
            shared_windows: w.signal(Vec::new()),
            refused: w.signal(None),
            store: w.signal(Vec::new()),
            gallery: w.signal(None),
            gallery_asked: std::cell::Cell::new(false),
            placed: w.signal(Vec::new()),
            licences: w.signal(Vec::new()),
            zooms: w.signal(rustc_hash::FxHashMap::default()),
            spatial: w.signal(rustc_hash::FxHashMap::default()),
            last_folders: w.signal(rustc_hash::FxHashMap::default()),
            shown: w.signal(rustc_hash::FxHashMap::default()),
            workspace_names: w.signal(rustc_hash::FxHashMap::default()),
            commands: w.signal(Vec::new()),
            command_table: w.signal(Vec::new()),
            bindings: w.signal(crate::keys::Bindings::default()),
            lesson: w.signal(None),
            lesson_pages: w.signal(Vec::new()),
            overview_items: w.signal(Vec::new()),
            overview_spaces: w.signal(Vec::new()),
            ops: RefCell::new(Vec::new()),
        })
    }

    /// Queues an operation for the Program.
    pub fn push(&self, op: Op) {
        self.ops.borrow_mut().push(op);
    }

    /// Asks the Program for the store's gallery ([`Op::OpenGallery`]), once.
    pub fn ask_gallery(&self) {
        if !self.gallery_asked.replace(true) {
            self.push(Op::OpenGallery);
        }
    }

    /// The queued value is not visible through the settings signals until the
    /// Program commits. Do not accept a second writer against the old value.
    pub fn setting_pending(&self, target: &Setting) -> bool {
        self.ops.borrow().iter().any(|op| match op {
            Op::Set(other) => match (other, target) {
                (Setting::Inspect(a, _), Setting::Inspect(b, _)) => a == b,
                _ => std::mem::discriminant(other) == std::mem::discriminant(target),
            },
            Op::SwitchWorkspace(_) | Op::OpenWorkspace { .. } | Op::ReloadWorkspaceSettings => true,
            _ => false,
        })
    }

    /// The operations queued since the last call, oldest first.
    pub fn take_ops(&self) -> Vec<Op> {
        std::mem::take(&mut *self.ops.borrow_mut())
    }

    /// The settings as they stand (untracked).
    pub fn settings_now(&self, w: &World) -> Settings {
        w.peek(self.settings).unwrap_or_default()
    }

    /// The Stage workspace a notice is made in (untracked): the one the first output shows, 0
    /// until the Stage says (EL-50).
    pub fn notice_workspace(&self, w: &World) -> u8 {
        w.peek(self.shown)
            .and_then(|s| s.iter().min_by_key(|(o, _)| **o).map(|(_, ws)| *ws))
            .unwrap_or(0)
    }

    /// Whether Stage workspace `workspace` shows in 3D (tracked; absent: flat).
    pub fn is_spatial(&self, w: &mut World, workspace: u8) -> bool {
        w.with(self.spatial, |s| {
            s.get(&workspace).copied().unwrap_or(false)
        })
    }

    /// Whether window `window`'s program is not responding (tracked).
    pub fn is_not_responding(&self, w: &mut World, window: WindowId) -> bool {
        w.with(self.not_responding, |s| s.contains(&window))
    }

    /// What a window is called where it is listed: its title, marked "(not responding)" while its
    /// program does not answer (tracked).
    pub fn window_label(&self, w: &mut World, window: WindowId) -> Arc<str> {
        let title = self.window_title(w, window);
        if self.is_not_responding(w, window) {
            format!("{title} (not responding)").into()
        } else {
            title
        }
    }

    /// What an element or a program window is called where the components list it (a tab of a compact
    /// group, a row of the switcher; tracked): an element by the Program's name for it
    /// ([`Model::placed`], the open workspace's) or, with none, by its title; a window by its
    /// title.
    pub fn placed_name(&self, w: &mut World, target: Placed) -> Arc<str> {
        match target {
            Placed::Item(item) => w
                .with(self.placed, |p| {
                    p.iter().find(|p| p.item == item).map(|p| p.name.clone())
                })
                .or_else(|| w.items.get(&item).map(|i| i.title.clone()))
                .unwrap_or_else(|| format!("Item {item}").into()),
            Placed::Window(window) => self.window_title(w, window),
        }
    }

    /// Where the entry of Stage workspace `workspace` is, as the switcher's list says it
    /// (untracked; RS6): the workspace's name, and the output that shows it when several outputs
    /// show workspaces. Empty while the Program has not named the workspace and one output shows
    /// everything.
    pub fn place_text(&self, w: &World, workspace: u8) -> String {
        let mut text = w
            .peek(self.workspace_names)
            .and_then(|n| n.get(&workspace).map(|n| n.to_string()))
            .unwrap_or_default();
        let shown = w.peek(self.shown).unwrap_or_default();
        if shown.len() > 1
            && let Some(output) = shown
                .iter()
                .filter(|(_, ws)| **ws == workspace)
                .map(|(o, _)| *o)
                .min()
        {
            if !text.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&format!("Monitor {}", u32::from(output) + 1));
        }
        text
    }

    /// What a program window is called (its title; tracked), or its number when unknown.
    pub fn window_title(&self, w: &mut World, window: WindowId) -> Arc<str> {
        w.with(self.windows, |ws| {
            ws.iter()
                .find(|(id, _)| *id == window)
                .map(|(_, t)| t.clone())
        })
        .unwrap_or_else(|| format!("Window {window}").into())
    }
}

#[cfg(test)]
mod geist_settings {
    use super::*;
    #[test]
    fn guard_tracks_one_setting_and_uses_the_native_domain() {
        let mut settings = Settings::default();
        let edit = Setting::Inspect(Inspect::Groups, true);
        let before = edit.current(&settings);
        settings.inspect[0] = true;
        settings.fade_ms = 250;
        assert_eq!(edit.current(&settings), before);
        settings.inspect[2] = true;
        assert_ne!(edit.current(&settings), before);
        assert!(!Setting::BlurRadius(f32::INFINITY).valid());
        assert!(!Setting::RetentionDays(366).valid());
        assert!(Setting::RetentionDays(365).valid());
    }
}
