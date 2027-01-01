use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::vocab::{ItemId, Placed, WindowId};
use lince_content::world::{Location, World};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRow {
    pub id: u32,
    pub number: Option<u32>,
    pub name: Arc<str>,
    pub active: bool,
    pub stage: Option<u8>,
}

impl WorkspaceRow {
    pub fn current(&self, workspace: u8) -> bool {
        self.stage.map_or(self.active, |ws| ws == workspace)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrashRow {
    pub id: u32,
    pub name: Arc<str>,
    pub days_left: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreGroup {
    Sands,
    Castles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoreKind {
    pub kind: Arc<str>,
    pub name: Arc<str>,
    pub description: Arc<str>,
    pub size: [f32; 2],
    pub group: StoreGroup,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gallery {
    pub workspace: u8,
    pub parts: Vec<(Arc<str>, [f32; 4])>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlacedItem {
    pub item: ItemId,
    pub name: Arc<str>,
    pub size: [f32; 2],
    pub has_text: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Licence {
    pub name: Arc<str>,
    pub author: Arc<str>,
    pub text: Arc<str>,
}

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
#[schemars(description = "The inspection overlays the General tab switches (EM45).")]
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

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Settings {
    pub always_controls: bool,
    pub physics: bool,
    pub settings_path: Arc<str>,
    pub workspace_sync: Arc<str>,
    pub settings_error: Option<Arc<str>>,
    pub tiling: bool,
    pub inspect: [bool; 5],
    pub shader_effects: bool,
    pub reduced_motion: bool,
    pub shadow_radius: f32,
    pub blur_radius: f32,
    pub fade_ms: u32,
    pub confirm_items: bool,
    pub confirm_records: bool,
    pub saving_deletion: bool,
    pub deletion_error: Option<Arc<str>>,
    pub retention_days: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            always_controls: false,
            physics: true,
            settings_path: Arc::from("Workspace.lingua"),
            workspace_sync: Arc::from("Checking workspace files…"),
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

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "One setting's new value.")]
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
    pub fn valid(&self) -> bool {
        match self {
            Self::ShadowRadius(r) | Self::BlurRadius(r) => r.is_finite() && *r >= 0.,
            Self::FadeMs(ms) => *ms <= 10_000,
            Self::RetentionDays(days) => (1..=365).contains(days),
            _ => true,
        }
    }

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

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[schemars(description = "What the user asked of the workspace, for the Program to carry out.")]
#[serde(
    tag = "op",
    content = "args",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub enum Op {
    Set(Setting),
    SaveWorkspaceNow,
    CreateWorkspace,
    RenameWorkspace {
        id: u32,
        name: Arc<str>,
    },
    MoveWorkspace {
        id: u32,
        target: u32,
    },
    SwitchWorkspace(u32),
    TrashWorkspace(u32),
    RestoreWorkspace(u32),
    #[schemars(
        description = "Add an item of the store's kind at the centre of the view, in the open workspace."
    )]
    AddItem {
        kind: Arc<str>,
    },
    #[schemars(
        description = "The store was shown for the first time: the Program makes its gallery once and sets\n[`Model::gallery`]."
    )]
    OpenGallery,
    #[schemars(description = "Remove an item (through the deletion confirmation).")]
    RemoveItem(ItemId),
    #[schemars(
        description = "Remove these canvas items, as one undo step, if the workspace they were gathered in is\nstill the active one; Records are never touched (CF10–CF13)."
    )]
    DeleteItems(Vec<ItemId>),
    #[schemars(description = "Open the text page of an item.")]
    EditText(ItemId),
    EditComponent(ItemId),
    SurfaceEffect(ItemId),
    #[schemars(
        description = "Run a desktop command by its Operation path (\"/launch/terminal\"), as its shortcut would."
    )]
    RunCommand(Arc<str>),
    #[schemars(
        description = "Save these bindings to `interface.lingua`, replacing it atomically; the Stage then uses them\n(SK59)."
    )]
    SaveBindings(crate::keys::Bindings),
    #[schemars(description = "What the user chose on the tutorial's card.")]
    Tutorial(crate::tutorial::TutorialOp),
    #[schemars(
        description = "Open a workspace on this output, focusing an item of it (Overview, OV21)."
    )]
    OpenWorkspace {
        workspace: u32,
        item: Option<ItemId>,
    },
    #[schemars(
        description = "Show Stage workspace `workspace` in 3D (`spatial`) or flat (the toolbar's View control, the\nGeneral page's entry). The Program saves the workspace's mode (`Cameras::dim`), turns the\nStage's view (`set_workspace_spatial`), installs the workspace's World on its first turn to\n3D, and sets [`Model::spatial`] again; until then nothing changes on the screen."
    )]
    SetSpatial {
        workspace: u8,
        spatial: bool,
    },
    #[schemars(
        description = "A file picker's choice was confirmed in `folder` for the requester named `requester`\n(`PickerAsk::name`), a folder other than the one kept for it: the Program keeps it across\nrestarts (EL-49). The picker has already updated [`Model::last_folders`]."
    )]
    FolderChosen {
        requester: Arc<str>,
        folder: PathBuf,
    },
}

pub struct Model {
    scope: ScopeId,
    panels: RefCell<rustc_hash::FxHashMap<u8, Rc<crate::edit::PanelState>>>,
    pub editing_controls: Signal<Option<u8>>,
    pub controls: Signal<Vec<(ItemId, crate::Kind, u8)>>,
    pub(crate) toolbar_bells: RefCell<rustc_hash::FxHashSet<ItemId>>,
    pub workspaces: Signal<Vec<WorkspaceRow>>,
    pub trash: Signal<Vec<TrashRow>>,
    pub settings: Signal<Settings>,
    pub selection: Signal<Vec<ItemId>>,
    pub selection_windows: Signal<Vec<WindowId>>,
    pub selection_workspace: Signal<Option<u8>>,
    pub windows: Signal<Vec<(WindowId, Arc<str>)>>,
    pub not_responding: Signal<Vec<WindowId>>,
    pub shared_windows: Signal<Vec<(WindowId, u8)>>,
    pub refused: Signal<Option<Arc<str>>>,
    pub store: Signal<Vec<StoreKind>>,
    pub gallery: Signal<Option<Gallery>>,
    gallery_asked: std::cell::Cell<bool>,
    pub placed: Signal<std::collections::BTreeMap<u8, Vec<PlacedItem>>>,
    pub licences: Signal<Vec<Licence>>,
    pub views: Signal<rustc_hash::FxHashMap<u8, (f64, bool)>>,
    pub spatial: Signal<rustc_hash::FxHashMap<u8, bool>>,
    pub travel: Signal<rustc_hash::FxHashMap<u8, (lince_content::vocab::SpatialTravel, f64)>>,
    pub last_folders: Signal<rustc_hash::FxHashMap<Arc<str>, PathBuf>>,
    pub shown: Signal<rustc_hash::FxHashMap<u8, u8>>,
    pub workspace_names: Signal<rustc_hash::FxHashMap<u8, Arc<str>>>,
    pub commands: Signal<Vec<crate::palette::CommandRow>>,
    pub command_table: Signal<Vec<crate::keys::CommandDef>>,
    pub bindings: Signal<crate::keys::Bindings>,
    pub lesson: Signal<Option<crate::tutorial::Lesson>>,
    pub lesson_pages: Signal<Vec<crate::tutorial::LessonPage>>,
    pub overview_items: Signal<Vec<(u32, crate::overview::OverviewItem)>>,
    pub overview_spaces: Signal<Vec<crate::overview::OverviewSpace>>,
    ops: RefCell<Vec<(Op, Option<Location>)>>,
}

impl std::fmt::Debug for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Model")
            .field("ops", &self.ops.borrow().len())
            .finish_non_exhaustive()
    }
}

impl Model {
    pub fn new(w: &mut World, scope: ScopeId) -> Model {
        w.within(scope, |w| Model {
            scope,
            panels: RefCell::default(),
            editing_controls: w.signal(None),
            controls: w.signal(Vec::new()),
            toolbar_bells: RefCell::default(),
            workspaces: w.signal(Vec::new()),
            trash: w.signal(Vec::new()),
            settings: w.signal(Settings::default()),
            selection: w.signal(Vec::new()),
            selection_windows: w.signal(Vec::new()),
            selection_workspace: w.signal(None),
            windows: w.signal(Vec::new()),
            not_responding: w.signal(Vec::new()),
            shared_windows: w.signal(Vec::new()),
            refused: w.signal(None),
            store: w.signal(Vec::new()),
            gallery: w.signal(None),
            gallery_asked: std::cell::Cell::new(false),
            placed: w.signal(std::collections::BTreeMap::default()),
            licences: w.signal(Vec::new()),
            views: w.signal(rustc_hash::FxHashMap::default()),
            spatial: w.signal(rustc_hash::FxHashMap::default()),
            travel: w.signal(rustc_hash::FxHashMap::default()),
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

    pub fn push(&self, op: Op) {
        self.ops.borrow_mut().push((op, None));
    }

    pub(crate) fn push_on(&self, op: Op, origin: Location) {
        self.ops.borrow_mut().push((op, Some(origin)));
    }

    pub fn ask_gallery(&self) {
        if !self.gallery_asked.replace(true) {
            self.push(Op::OpenGallery);
        }
    }

    pub fn setting_pending(&self, target: &Setting) -> bool {
        self.ops.borrow().iter().any(|(op, _)| match op {
            Op::Set(other) => match (other, target) {
                (Setting::Inspect(a, _), Setting::Inspect(b, _)) => a == b,
                _ => std::mem::discriminant(other) == std::mem::discriminant(target),
            },
            Op::SwitchWorkspace(_) | Op::OpenWorkspace { .. } | Op::SaveWorkspaceNow => true,
            _ => false,
        })
    }

    pub fn take_ops(&self) -> Vec<Op> {
        self.take_routed_ops().into_iter().map(|(op, _)| op).collect()
    }

    pub fn take_routed_ops(&self) -> Vec<(Op, Option<Location>)> {
        std::mem::take(&mut *self.ops.borrow_mut())
    }

    pub fn settings_now(&self, w: &World) -> Settings {
        w.peek(self.settings).unwrap_or_default()
    }

    pub fn panel(&self, w: &mut World, workspace: u8) -> Rc<crate::edit::PanelState> {
        self.panels
            .borrow_mut()
            .entry(workspace)
            .or_insert_with(|| w.within(self.scope, |w| Rc::new(crate::edit::PanelState::new(w))))
            .clone()
    }

    pub fn selected_workspace(&self, w: &World) -> u8 {
        w.peek(self.selection_workspace)
            .flatten()
            .unwrap_or(w.location.workspace)
    }

    pub(crate) fn store_selection(&self, w: &mut World, items: &[ItemId]) -> bool {
        let mut sand = false;
        let areas = w.ext::<crate::areas::Areas>();
        for &item in items {
            if w.with(self.placed, |p| p.values().flatten().any(|p| p.item == item)) {
                sand = true;
            } else if !areas.as_ref().is_some_and(|a| a.entry(item).is_some()) {
                return false;
            }
        }
        sand
    }

    pub fn is_spatial(&self, w: &mut World, workspace: u8) -> bool {
        w.with(self.spatial, |s| {
            s.get(&workspace).copied().unwrap_or(false)
        })
    }

    pub fn is_tiled(&self, w: &mut World, workspace: u8) -> bool {
        w.with(self.views, |v| v.get(&workspace).map(|&(_, tiled)| tiled))
            .unwrap_or_else(|| w.with(self.settings, |s| s.tiling))
    }

    pub fn is_not_responding(&self, w: &mut World, window: WindowId) -> bool {
        w.with(self.not_responding, |s| s.contains(&window))
    }

    pub fn window_label(&self, w: &mut World, window: WindowId) -> Arc<str> {
        let title = self.window_title(w, window);
        if self.is_not_responding(w, window) {
            format!("{title} (not responding)").into()
        } else {
            title
        }
    }

    pub fn edit_controls(&self, w: &mut World, workspace: Option<u8>) {
        let unlocked = workspace.filter(|&ws| w.is_editing(ws));
        w.set(self.editing_controls, unlocked);
        w.edit_workspace_controls(unlocked);
    }

    pub fn control(&self, w: &mut World, item: ItemId) -> Option<(crate::Kind, u8)> {
        w.with(self.controls, |controls| {
            controls.iter().find(|c| c.0 == item).map(|c| (c.1, c.2))
        })
    }

    pub fn toolbar_has_bell(&self, item: ItemId) -> bool {
        self.toolbar_bells.borrow().contains(&item)
    }

    pub fn toolbar_split(&self, w: &mut World, workspace: u8) -> bool {
        w.with(self.controls, |controls| {
            controls.iter().any(|&(_, kind, ws)| {
                ws == workspace && matches!(kind, crate::Kind::ToolbarButton(_))
            })
        })
    }

    pub fn placed_name(&self, w: &mut World, target: Placed) -> Arc<str> {
        match target {
            Placed::Item(item) => w
                .with(self.placed, |p| {
                    p.values().flatten().find(|p| p.item == item).map(|p| p.name.clone())
                })
                .or_else(|| w.items.get(&item).map(|i| i.title.clone()))
                .unwrap_or_else(|| format!("Item {item}").into()),
            Placed::Window(window) => self.window_title(w, window),
        }
    }

    pub fn placed_in(&self, w: &mut World, workspace: u8) -> Vec<PlacedItem> {
        w.with(self.placed, |by_workspace| by_workspace.get(&workspace).cloned().unwrap_or_default())
    }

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
