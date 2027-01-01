use lince_content::bus::RecordId;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

pub struct SaveCastle(pub fn(&mut World, NodeIdx));
pub struct WorkspacePresets(pub fn(&mut World, NodeIdx, &str));
pub struct TemporaryWorkspaceControls(pub fn(&mut World, NodeIdx));

pub type ForRecord = dyn Fn(&mut World, NodeIdx, RecordId);

pub type CommandEditor = dyn Fn(&mut World, NodeIdx, RecordId, f32, Rc<ForPage>);
pub struct CommandSource(pub Rc<CommandEditor>);

pub type ForRecordWith = dyn Fn(&mut World, NodeIdx, RecordId, bool);

pub type ForDraft = dyn Fn(&mut World, NodeIdx) -> Rc<dyn AssertionDraftHandle>;

pub type DayNow = dyn Fn(&mut World) -> Option<i32>;

pub type DayChosen = dyn Fn(&mut World, i32);

pub type ForDateChoice = dyn Fn(&mut World, NodeIdx, &str, Rc<DayNow>, Rc<DayChosen>);

pub type ForPage = dyn Fn(&mut World, NodeIdx);

pub type ForCanvas = dyn Fn(&mut World, NodeIdx, u8);

#[derive(Clone)]
pub struct AssertionEditor(pub Rc<ForRecordWith>);

#[derive(Clone)]
pub struct AssertionDraft(pub Rc<ForDraft>);

pub trait AssertionDraftHandle {
    fn take_json(&self, w: &mut World) -> Result<Vec<String>, Arc<str>>;
    fn set_disabled(&self, w: &mut World, on: bool);
    fn clear(&self, w: &mut World);
    fn entries(&self, w: &mut World) -> Vec<String>;
}

#[derive(Clone)]
pub struct DatePicker(pub Rc<ForRecordWith>);

#[derive(Clone)]
pub struct DateChoice(pub Rc<ForDateChoice>);

impl std::fmt::Debug for DateChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DateChoice")
    }
}

#[derive(Clone)]
pub struct Threads(pub Rc<ForRecord>);

impl std::fmt::Debug for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Threads")
    }
}

impl std::fmt::Debug for DatePicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DatePicker")
    }
}

impl std::fmt::Debug for AssertionEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AssertionEditor")
    }
}

impl std::fmt::Debug for AssertionDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AssertionDraft")
    }
}

#[derive(Clone)]
pub struct WorkTimer(pub Rc<ForRecord>);

#[derive(Clone)]
pub struct WorkLogs(pub Rc<ForRecord>);

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub samples: Arc<[f32]>,
    pub rate: u32,
    pub gain: f32,
}

pub type ForCue = dyn Fn(&mut World, &Cue) -> Result<(), Arc<str>>;

#[derive(Clone)]
pub struct SoundCue(pub Rc<ForCue>);

impl SoundCue {
    pub fn play(w: &mut World, cue: &Cue) -> Result<(), Arc<str>> {
        match w.ext::<SoundCue>() {
            Some(output) => (output.0)(w, cue),
            None => Ok(()),
        }
    }
}

impl std::fmt::Debug for SoundCue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SoundCue")
    }
}

pub type ForAreaRow = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId);

#[derive(Clone)]
pub struct ProjectionPreview(pub Rc<ForAreaRow>);

impl std::fmt::Debug for ProjectionPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProjectionPreview")
    }
}

pub type ForResource = dyn Fn(&mut World, NodeIdx, &str);

#[derive(Clone)]
pub struct SourcePreview(pub Rc<ForResource>);

impl std::fmt::Debug for SourcePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SourcePreview")
    }
}

pub const SOURCE_MOVED: &str = "source-moved";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceMoved {
    pub from: Arc<str>,
    pub to: Arc<str>,
}

#[derive(Clone)]
pub struct InformationPage(pub Rc<ForPage>);

impl std::fmt::Debug for InformationPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InformationPage")
    }
}

#[derive(Clone)]
pub struct ParkAutomation {
    pub status: lince_content::reactive::Signal<std::sync::Arc<str>>,
    pub revoke: Rc<dyn Fn()>,
}

impl std::fmt::Debug for ParkAutomation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ParkAutomation")
    }
}

#[derive(Clone)]
pub struct InspectionToggles(pub Rc<ForCanvas>);

#[derive(Clone)]
pub struct InfluenceReport(pub Rc<ForCanvas>);

#[derive(Clone)]
pub struct RecordSourceCard(pub Rc<ForRecord>);

#[derive(Clone)]
pub struct SyncActivity {
    pub activity: Rc<ForPage>,
    pub settings: Rc<ForPage>,
}

#[derive(Clone)]
pub struct SyncSources(pub Rc<ForPage>);

impl std::fmt::Debug for SyncSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncSources")
    }
}

impl std::fmt::Debug for RecordSourceCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecordSourceCard")
    }
}

impl std::fmt::Debug for SyncActivity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncActivity")
    }
}

impl std::fmt::Debug for InspectionToggles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InspectionToggles")
    }
}

impl std::fmt::Debug for InfluenceReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InfluenceReport")
    }
}

impl std::fmt::Debug for WorkTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkTimer")
    }
}

impl std::fmt::Debug for WorkLogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkLogs")
    }
}

pub struct VisibilityControls(pub Rc<ForRecord>);
pub struct FioteControls(pub Rc<ForRecord>);
pub struct FioteLoginTerminal(pub Rc<dyn Fn(&mut World, NodeIdx, &str, &str)>);
pub struct FioteAppearance(pub Rc<ForPage>);
pub struct RestingLynx(pub Rc<ForPage>);

pub struct MapSettings(pub Rc<ForPage>);
pub type ForRemoteProtein = dyn Fn(&mut World, NodeIdx, &serde_json::Value);
pub struct RemoteProtein(pub Rc<ForRemoteProtein>);
pub struct LocationControls(pub Rc<ForRecord>);
pub struct OwnerBackup(pub Rc<ForPage>);
pub struct SyncControls(pub Rc<ForPage>);

pub type ForArea = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId);

pub type ForAreaWith = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId, bool);

#[derive(Clone)]
pub struct AreaControls(pub Rc<ForAreaWith>);

pub type ForColumn = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId, RecordId, &str);

#[derive(Clone)]
pub struct ExtensionColumn(pub Rc<ForColumn>);

impl std::fmt::Debug for ExtensionColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExtensionColumn")
    }
}

#[derive(Clone)]
pub struct FioteCastle(pub Rc<ForRecord>);

impl std::fmt::Debug for FioteCastle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FioteCastle")
    }
}

#[derive(Clone)]
pub struct RelationRules(pub Rc<ForArea>);

#[derive(Clone)]
pub struct ProteinControls(pub Rc<ForArea>);

impl std::fmt::Debug for ProteinControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProteinControls")
    }
}

pub type SelectorChosen = dyn Fn(&mut World, &serde_json::Value);

pub type ForProteinSelector = dyn Fn(
    &mut World,
    Option<lince_content::vocab::ItemId>,
    &str,
    &serde_json::Value,
    &str,
    Rc<SelectorChosen>,
);

pub struct ProteinSelector(pub Rc<ForProteinSelector>);

impl std::fmt::Debug for AreaControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AreaControls")
    }
}

impl std::fmt::Debug for RelationRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelationRules")
    }
}

pub struct FioteBalloon(pub Rc<dyn Fn(&mut World, NodeIdx) -> NodeIdx>);

pub type ThreadSelected = Rc<dyn Fn(&mut World, RecordId)>;
pub type ThreadSection = dyn Fn(&mut World, NodeIdx, RecordId, Option<RecordId>, ThreadSelected);
pub struct ThreadsAt(pub Rc<ThreadSection>);

pub type ForDropped = dyn Fn(&mut World, NodeIdx, &str, &str);

#[derive(Clone)]
pub struct DroppedSands(pub Rc<ForDropped>);

impl std::fmt::Debug for DroppedSands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DroppedSands")
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DroppedModels;

pub type ForItem = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId);

#[derive(Clone)]
pub struct SandSettings(pub Rc<ForItem>);

#[derive(Clone)]
pub struct SandText(pub Rc<ForItem>);

pub type AttachedRecord = dyn Fn(&mut World, lince_content::vocab::Placed) -> Option<Arc<str>>;
pub type AttachRecord =
    dyn Fn(&mut World, lince_content::vocab::Placed, &str) -> Result<(), Arc<str>>;
pub type ForPlaced = dyn Fn(&mut World, lince_content::vocab::Placed);
pub type ForPlacedIn = dyn Fn(&mut World, NodeIdx, lince_content::vocab::Placed);

#[derive(Clone)]
pub struct ItemRecords {
    pub attached: Rc<AttachedRecord>,
    pub attach: Rc<AttachRecord>,
    pub detach: Rc<ForPlaced>,
    pub open: Rc<ForPlaced>,
    pub properties: Rc<ForPlacedIn>,
}

#[derive(Clone)]
pub struct DesktopSettings(pub Rc<ForPage>);

impl std::fmt::Debug for DesktopSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DesktopSettings")
    }
}

#[derive(Default, Clone)]
pub struct MapTarget {
    pub records: Vec<String>,
    pub person: String,
    pub authority: Option<String>,
    pub invitation: Option<String>,
}
#[derive(Clone)]
pub struct Journey {
    pub stops: Vec<String>,
    pub tracking: Option<String>,
}
pub struct JourneyMap(pub Rc<dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId, String, Vec<Journey>)>);
pub struct OpenMap(pub Rc<dyn Fn(&mut World, MapTarget)>);

pub type ForMediaPreview = dyn Fn(&mut World, lince_content::vocab::ItemId, NodeIdx, &str);
pub struct MediaPreview(pub Rc<ForMediaPreview>);

pub type InsertTranscript = Rc<dyn Fn(&mut World, &str) -> Result<(), Arc<str>>>;
pub type ForDictation = dyn Fn(&mut World, lince_content::vocab::ItemId, NodeIdx, InsertTranscript);
pub struct Dictation(pub Rc<ForDictation>);

pub struct EmbeddedResource(pub Rc<dyn Fn(&mut World, NodeIdx, &str)>);

pub struct PublicMap(pub Rc<dyn Fn(&mut World, [(f64, f64, u32); 2], i64)>);
pub struct DrawingDescription(
    pub Rc<dyn Fn(&mut World, NodeIdx, NodeIdx, lince_content::bus::RecordId)>,
);
pub struct DrawingAsset(pub Rc<dyn Fn(&mut World, NodeIdx, &str, &str)>);
pub struct OpenSimulation(pub Rc<dyn Fn(&mut World, String)>);
pub struct SimulationDiscussion(pub Rc<dyn Fn(&mut World, String, String)>);
pub struct TransferSimulation(pub Rc<dyn Fn(&mut World, TransferSimulationRequest)>);

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
pub enum TransferSimulationRequest {
    Promise {
        transfer: serde_json::Value,
        promise_uid: String,
        person: String,
        shared: Option<String>,
        assumption: usize,
        loan: bool,
    },
    Balance(serde_json::Value),
    Group {
        rows: Vec<serde_json::Value>,
        root: String,
        person: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationTab {
    pub thread: RecordId,
    pub task: Option<RecordId>,
    pub title: String,
    pub working: bool,
}
pub type ThreadCatalog = Rc<dyn Fn(&mut World) -> Vec<ConversationTab>>;
pub type CatalogThreadSection =
    dyn Fn(&mut World, NodeIdx, RecordId, Option<RecordId>, ThreadSelected, ThreadCatalog);
pub struct ThreadsWithCatalog(pub Rc<CatalogThreadSection>);

pub struct CapturePage(pub Rc<ForPage>);
pub struct AreaSounds(pub Rc<ForArea>);

pub struct RenderingPage(pub Rc<ForPage>);

pub struct RepresentationPage(pub Rc<ForPage>);

pub struct SharedGeometryPage(pub Rc<ForPage>);

pub struct ScaleRoutePage(pub Rc<ForPage>);

pub struct OfflinePackagePage(pub Rc<ForPage>);

pub struct AreaInfluencePage(pub Rc<ForPage>);

pub struct CharacterAppearancePage(pub Rc<ForPage>);

pub struct OrbitFlyWalkPage(pub Rc<ForPage>);

pub struct RoomContentPage(pub Rc<ForPage>);

pub struct RoomWallPage(pub Rc<ForPage>);

pub struct ObserveFollowPage(pub Rc<ForPage>);

pub type ForCreation =
    dyn Fn(&mut World, lince_content::vocab::ItemId, &str) -> Result<Vec<String>, Arc<str>>;

#[derive(Clone)]
pub struct CreationDefaults(pub Rc<ForCreation>);

#[derive(Clone, Debug, PartialEq)]
pub struct ItemFacts {
    pub item: lince_content::vocab::ItemId,
    pub depth: f64,
    pub material: Option<MaterialFacts>,
    pub light: Option<LightFacts>,
    pub room: Option<RoomFacts>,
    pub room_choices: Vec<RoomChoice>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomChoice {
    pub caption: Arc<str>,
    pub room: u128,
    pub anchor: Option<u128>,
}

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub enum RoomFacts {
    Room { name: Arc<str>, ambient: bool },
    Member {
        name: Arc<str>,
        role: Arc<str>,
        local: [f64; 3],
        turn: [f64; 3],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[schemars(
    description = "The anchors a Room makes in front of its home (the old \"Add floor proxy\", \"Add wall proxy\",\n\"Add desk anchor\", \"Add computer anchor\")."
)]
#[serde(rename_all = "kebab-case")]
pub enum RoomAnchor {
    Floor,
    Wall,
    Desk,
    Computer,
}

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct MaterialFacts {
    pub lit: bool,
    pub texture: Arc<str>,
    pub texture_status: Option<Arc<str>>,
    pub colour: [f32; 4],
    pub repeat: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: f32,
    pub cast_shadows: bool,
    pub receive_shadows: bool,
}

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct LightFacts {
    pub enabled: bool,
    pub offset: [f64; 3],
    pub colour: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    pub shadow: Option<u32>,
    pub drive: Arc<str>,
}

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[schemars(
    description = "The fields of the old \"Apply material and light fields\": each applied to what the element has\n(its material, its attached light), all or nothing."
)]
#[serde(deny_unknown_fields)]
pub struct AppearanceFields {
    pub colour: [f32; 4],
    pub repeat: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: f32,
    pub light_offset: [f64; 3],
    pub light_colour: [f32; 3],
    pub light_intensity: f32,
    pub light_range: f32,
}

#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[schemars(
    description = "A change to an element's placement in 3D or its look there, saved as one undo step."
)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PlacementEdit {
    #[schemars(
        description = "The slab's depth set (1–100,000), stepped by this many units, or back to the default."
    )]
    Depth(f64),
    DepthStep(f64),
    DepthReset,
    #[schemars(description = "The element and its group moved by x, y and height, in units.")]
    Move([f64; 3]),
    #[schemars(
        description = "The element and its group turned about axis 0 (x), 1 (y) or 2 (the vertical) by radians,\naround their middle."
    )]
    Rotate(usize, f64),
    EnableMaterial,
    DisableMaterial,
    ResetMaterial,
    ToggleLit,
    NextTexture,
    ToggleCast,
    ToggleReceive,
    #[schemars(
        description = "A light made beside the element in its group, or the one there enabled."
    )]
    EnableLight,
    DisableLight,
    ResetLight,
    NextShadow,
    #[schemars(
        description = "The attached light's next driver (the old \"Next light driver\"): Constant, Pending,\nCompleted, Progress."
    )]
    NextLightDrive,
    #[schemars(
        description = "The picture granted as `source` (a picker's grant, never a path; `name` its file name)\nmade the element's material's texture (the old \"Import texture\"): checked, kept in the\nasset store at most 1,024 px a side, then [`PlacementEdit::Texture`]."
    )]
    ImportTexture {
        source: Arc<str>,
        name: Arc<str>,
    },
    #[schemars(
        description = "The element's material shows asset texture `id` (32 hex digits), a material made when it\nhas none."
    )]
    Texture(Arc<str>),
    #[schemars(
        description = "The element's material's texture loaded again (the old \"Retry missing texture\")."
    )]
    RetryTexture,
    Fields(Box<AppearanceFields>),
    #[schemars(
        description = "The element becomes a Room, its home where it stands (the old \"Make this Sand a room\")."
    )]
    MakeRoom,
    #[schemars(description = "The element's Room renamed (the old \"Apply room name\").")]
    RoomName(Arc<str>),
    #[schemars(description = "The element's Room adds an anchor in front of its home.")]
    RoomAnchor(RoomAnchor),
    #[schemars(description = "The element's Room back at its home position and orientation.")]
    ResetRoom,
    #[schemars(description = "The element's Room's ambient light on or off.")]
    ToggleAmbient,
    #[schemars(
        description = "The element's anchor role in its Room, the next one: Content, Floor, Wall, Desk, Computer."
    )]
    NextRoomRole,
    #[schemars(
        description = "The element (and its group) at `local` from its Room's home, turned by `turn` degrees,\nin the Room's frame, as [`RoomFacts::Member`] has them (the old \"Apply placement\")."
    )]
    RoomLocal {
        local: [f64; 3],
        turn: [f64; 3],
    },
    #[schemars(
        description = "The element (and its group) at its Room's home (the old \"Reset local placement\")."
    )]
    ResetLocal,
    #[schemars(description = "The element leaves its Room (the old \"Detach from room\").")]
    DetachRoom,
    #[schemars(
        description = "The element joins Room `room` where it stands (the old \"Parent to\")."
    )]
    JoinRoom {
        #[serde(deserialize_with = "placement_key")]
        #[schemars(with = "String")]
        room: u128,
    },
    #[schemars(
        description = "The element (and its group) stands on anchor `anchor` of Room `room`, turned as it is, and\njoins the Room (the old \"Align with\": 12 units off a floor or wall, 80 above a desk or\ncomputer)."
    )]
    AlignWith {
        #[serde(deserialize_with = "placement_key")]
        #[schemars(with = "String")]
        room: u128,
        #[serde(deserialize_with = "placement_key")]
        #[schemars(with = "String")]
        anchor: u128,
    },
}

fn placement_key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u128, D::Error> {
    let key = <String as serde::Deserialize>::deserialize(d)?;
    key.parse().map_err(serde::de::Error::custom)
}

#[derive(Clone)]
pub struct ItemPlacement {
    pub read: Rc<dyn Fn(&mut World, lince_content::vocab::ItemId)>,
    pub edit: Rc<dyn Fn(&mut World, lince_content::vocab::ItemId, PlacementEdit)>,
    pub facts: lince_content::reactive::Signal<Option<Arc<ItemFacts>>>,
    pub status: lince_content::reactive::Signal<Arc<str>>,
}

#[derive(Clone)]
pub struct FloorEditor(pub Rc<dyn Fn(&mut World, u8)>);

#[derive(Clone, PartialEq)]
pub struct ThreadFile {
    pub name: Arc<str>,
    pub bytes: Arc<[u8]>,
}
#[derive(Clone)]
pub struct ThreadHandle {
    pub controls: NodeIdx,
    pub attach: Rc<dyn Fn(&mut World, Vec<ThreadFile>)>,
    pub thread: RecordId,
    pub delete: Rc<dyn Fn(&mut World)>,
    pub submit: Rc<dyn Fn(&mut World, &str)>,
    pub focus: Rc<dyn Fn(&mut World)>,
    pub open: Rc<dyn Fn(&mut World, RecordId)>,
    pub call: Rc<ForPage>,
    pub live_call: Rc<ForPage>,
    pub draft_bytes: Rc<dyn Fn(&mut World) -> usize>,
    pub draft: Rc<dyn Fn(&mut World, &str)>,
}

pub type ForThreadView =
    dyn Fn(&mut World, NodeIdx, RecordId, RecordId, Rc<dyn Fn(&mut World)>) -> ThreadHandle;
pub struct ThreadView(pub Rc<ForThreadView>);

#[derive(Clone, PartialEq)]
pub struct FioteGrant {
    pub key: String,
    pub who: String,
    pub thread: String,
    pub target: String,
    pub relation_only: bool,
    pub shares_view: bool,
    pub has_sketch: bool,
}
pub type ListFioteGrants = dyn Fn(&mut World, lince_content::vocab::ItemId) -> Vec<FioteGrant>;
pub type PendingFioteGrants =
    dyn Fn(&mut World, lince_content::vocab::ItemId) -> Vec<(String, String)>;
pub type RevokeFioteGrant = dyn Fn(&mut World, &str);
pub type ShowFioteSketch = dyn Fn(&mut World, lince_content::vocab::ItemId, &str);
pub type StopFioteGrants = dyn Fn(&mut World, Option<(&str, &str)>);
pub struct FioteGrants {
    pub list: Rc<ListFioteGrants>,
    pub pending: Rc<PendingFioteGrants>,
    pub show_sketch: Rc<ShowFioteSketch>,
    pub revoke: Rc<RevokeFioteGrant>,
    pub stop: Rc<StopFioteGrants>,
}

pub struct OpenFioteAppearance(pub Rc<dyn Fn(&mut World)>);
