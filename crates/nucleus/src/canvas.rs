use std::{collections::BTreeMap, ops::ControlFlow};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, from_str, to_string};

use crate::{
    component::{ComponentState, EventBinding, composition::Origin},
    terrain::SpatialBinding,
};

pub const MAX_BYTES: usize = 256 * 1024;
pub const MAX_PLACEMENTS: usize = 256;
pub const MAX_STATE_PLACEMENTS: usize = 16_384;

pub mod appearance;
pub mod authoring;
pub mod declaration;
pub mod room;
pub mod scene;
mod state;
pub mod style;
mod validation;

#[cfg(test)]
mod tests;

pub use state::{Head, KeptReceipt, State};
pub use validation::{bounded, placement_id, request_identifier, validate_registry};

use validation::workspace_name;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Setting {
    Boolean {
        default: bool,
    },
    Integer {
        default: i64,
        min: i64,
        max: i64,
    },
    Number {
        default: f64,
        min: f64,
        max: f64,
    },
    Text {
        default: String,
        max_bytes: usize,
    },
    Choice {
        default: String,
        values: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub kind: String,
    pub name: String,
    pub description: String,
    pub settings: BTreeMap<String, Setting>,
    pub max_bindings: usize,
    pub placeable: bool,
    pub configurable: bool,
    pub composable: bool,
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "source", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Component {
    Authored {
        base: Box<Component>,
        edits: authoring::Edits,
    },
    Builtin {
        state: ComponentState,
    },
    Native {
        kind: String,
        settings: BTreeMap<String, Value>,
        bindings: Vec<String>,
    },
    Composition {
        composition: Composition,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Composition {
    pub name: String,
    pub parts: Vec<Part>,
    pub origin: Option<Origin>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: String,
    pub geometry: Geometry,
    pub component: Component,
    pub events: Vec<EventBinding>,
}

impl Component {
    pub fn records(&self) -> Vec<&str> {
        let mut records = Vec::new();
        let _: ControlFlow<()> = self.visit_records(&mut |record| {
            records.push(record);
            ControlFlow::Continue(())
        });
        records
    }

    pub fn visit_records<'a, B>(
        &'a self,
        visit: &mut impl FnMut(&'a str) -> ControlFlow<B>,
    ) -> ControlFlow<B> {
        match self {
            Self::Authored { base, edits } => {
                base.visit_records(visit)?;
                for component in edits
                    .added
                    .values()
                    .filter_map(|part| part.component.as_ref())
                {
                    component.visit_records(visit)?;
                }
            }
            Self::Builtin { state } => state.visit_records(visit)?,
            Self::Native { bindings, .. } => {
                for record in bindings {
                    visit(record)?;
                }
            }
            Self::Composition { composition } => {
                for part in &composition.parts {
                    part.component.visit_records(visit)?;
                }
            }
        }
        ControlFlow::Continue(())
    }

    pub fn origin(&self) -> Option<&Origin> {
        match self {
            Self::Authored { base, .. } => base.origin(),
            Self::Builtin {
                state: ComponentState::Composition { composition },
            } => composition.origin.as_ref(),
            Self::Composition { composition } => composition.origin.as_ref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub format: String,
    pub name: String,
    pub component: Component,
}

impl Document {
    pub const FORMAT: &str = "lince.canvas_component";
    pub fn decode(body: &str) -> Result<Self, String> {
        if body.len() > MAX_BYTES {
            return Err("The canvas component definition exceeds 256 KiB.".into());
        }
        let document: Self = from_str(body).map_err(|error| error.to_string())?;
        if document.format != Self::FORMAT {
            return Err("Unknown canvas component definition format.".into());
        }
        workspace_name(&document.name)?;
        Ok(document)
    }
    pub fn encode(name: String, component: Component) -> Result<String, String> {
        workspace_name(&name)?;
        let document = Self {
            format: Self::FORMAT.into(),
            name,
            component,
        };
        bounded(&document)?;
        to_string(&document).map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Geometry {
    pub position: [f64; 2],
    pub size: [f64; 2],
}

impl Geometry {
    pub fn validate(&self) -> Result<(), String> {
        if self.position.iter().any(|n| !n.is_finite())
            || self
                .size
                .iter()
                .any(|n| !n.is_finite() || *n <= 0.0 || *n > 100_000.0)
        {
            return Err(
                "Use finite canvas positions and positive sizes of at most 100,000.".into(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub spatial: bool,
    pub position: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    pub plane: f64,
    pub selection_depth: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pinned {
    pub anchor: [f64; 2],
    #[serde(default)]
    pub offset: [f64; 2],
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub position: [f64; 3],
    pub rotation: [f64; 4],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Spatial {
    pub elevation: f64,
    pub rotation: [f64; 4],
    pub depth: Option<f64>,
    pub world_pinned: bool,
}

impl Default for Spatial {
    fn default() -> Self {
        Self {
            elevation: 0.0,
            rotation: [0.0, 0.0, 0.0, 1.0],
            depth: None,
            world_pinned: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutFlag {
    Floating,
    Minimised,
    Maximised,
    Fullscreen,
    WindowedFullscreen,
    Scratch,
    CameraBound,
    EventBoundary,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub layout_flags: std::collections::BTreeSet<LayoutFlag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<declaration::Visibility>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tokens: style::Tokens,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub paint: BTreeMap<String, style::Paint>,
    #[serde(default)]
    pub room: Option<room::Room>,
    #[serde(default)]
    pub room_member: Option<room::Member>,
    #[serde(default)]
    pub material: Option<appearance::Material>,
    #[serde(default)]
    pub light: Option<appearance::Light>,
    #[serde(default)]
    pub binding: Option<SpatialBinding>,
    #[serde(default)]
    pub follow_slope: bool,
    pub order: i32,
    pub pinned: Option<Pinned>,
    pub event_boundary: Vec<String>,
    pub spatial: Spatial,
    pub attachment: Option<Pose>,
    pub group_pose: Option<Pose>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiling: Option<declaration::tiling::Tiling>,
    #[serde(default)]
    pub dynamics: declaration::Dynamics,
    #[serde(default, skip_serializing_if = "declaration::Environment::is_empty")]
    pub environment: declaration::Environment,
    #[serde(default)]
    pub style: style::Style,
    pub id: u64,
    pub name: String,
    pub center: [f64; 2],
    pub zoom: f64,
    pub view: Option<View>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub id: String,
    pub workspace: u64,
    pub component: Component,
    pub geometry: Geometry,
    pub selected: bool,
    pub group: Option<String>,
    pub metadata: Metadata,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub revision: u64,
    pub active_workspace: u64,
    pub workspaces: Vec<Workspace>,
    pub placements: Vec<Placement>,
    pub next_offset: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Editor {
    Kanban,
    Topology,
    Material,
    Physical,
    Presentation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
#[expect(
    clippy::large_enum_variant,
    reason = "AddWithMetadata retains its public inline component and metadata"
)]
pub enum Mutation {
    #[schemars(description = "Only the registered local editor may submit the matching live proposal.")]
    OwnerEdit {
        workspace: u64,
        owner: Editor,
        digest: [u8; 32],
    },
    CreateFrom {
        source: String,
    },
    SetTiling {
        workspace: u64,
        layout: Option<declaration::tiling::Tiling>,
    },
    SetEnvironment {
        workspace: u64,
        value: declaration::Environment,
    },
    SetDynamics {
        workspace: u64,
        value: declaration::Dynamics,
    },
    SetTheme {
        workspace: u64,
        value: Option<String>,
    },
    DefineTheme {
        workspace: u64,
        name: String,
        theme: Option<style::Theme>,
    },
    SetPaint {
        workspace: u64,
        placement: String,
        token: String,
        binding: Option<style::Paint>,
    },
    SetToken {
        workspace: u64,
        #[serde(default)]
        placement: Option<String>,
        #[serde(default)]
        theme: Option<String>,
        token: String,
        value: Option<String>,
    },
    Batch {
        mutations: Vec<Mutation>,
    },
    SetSetting {
        placement: String,
        key: String,
        value: Value,
    },
    SetRoomMembers {
        members: BTreeMap<String, Option<room::Member>>,
    },
    SetMetadata {
        placement: String,
        metadata: Metadata,
    },
    Rebind {
        placement: String,
        records: BTreeMap<String, String>,
    },
    Patch {
        placement: String,
        changes: Vec<authoring::Change>,
    },
    Duplicate {
        placement: String,
        copy: String,
        workspace: u64,
        position: [f64; 2],
    },
    Group {
        placements: Vec<String>,
        group: Option<String>,
    },
    Add {
        placement: String,
        workspace: u64,
        component: Component,
        geometry: Geometry,
    },
    AddWithMetadata {
        placement: String,
        workspace: u64,
        component: Component,
        geometry: Geometry,
        metadata: Metadata,
    },
    Configure {
        placement: String,
        component: Component,
    },
    Stack {
        placement: String,
        above: Option<String>,
    },
    Move {
        placement: String,
        workspace: u64,
        position: [f64; 2],
    },
    Resize {
        placement: String,
        size: [f64; 2],
    },
    Remove {
        placement: String,
    },
    CreateWorkspace {
        name: String,
    },
    RenameWorkspace {
        workspace: u64,
        name: String,
    },
    SwitchWorkspace {
        workspace: u64,
    },
    RemoveWorkspace {
        workspace: u64,
    },
    Undo {
        receipt: String,
    },
    UndoChanges {
        receipt: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "kebab-case", deny_unknown_fields)]
#[expect(
    clippy::large_enum_variant,
    reason = "Mutate retains its public inline Mutation payload"
)]
pub enum Request {
    Scene {
        workspace: u64,
        query: scene::operation::Request,
    },
    InspectElement {
        placement: String,
        offset: usize,
        limit: usize,
    },
    Export {
        placement: String,
        name: String,
    },
    Inspect {
        workspace: Option<u64>,
        selected_only: bool,
        offset: usize,
        limit: usize,
    },
    Registry,
    Mutate {
        request_id: String,
        expected_revision: u64,
        mutation: Mutation,
    },
    Receipt {
        request_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Persistence {
    Applied,
    Saved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub request_id: String,
    pub revision: u64,
    pub persistence: Persistence,
    pub affected_placements: Vec<String>,
    pub affected_count: usize,
    pub workspace: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "result", rename_all = "kebab-case", deny_unknown_fields)]
#[expect(
    clippy::large_enum_variant,
    reason = "Element retains its public inline authoring payload"
)]
pub enum Response {
    Scene {
        inspection: scene::operation::Inspection,
    },
    SceneReceipt {
        receipt: scene::operation::Receipt,
    },
    Element {
        element: authoring::Element,
    },
    Export {
        document: Document,
        hash: String,
        revision: u64,
    },
    Snapshot {
        snapshot: Snapshot,
    },
    Registry {
        components: Vec<Descriptor>,
        #[serde(default)]
        contracts: BTreeMap<String, declaration::fields::Contract>,
    },
    Receipt {
        receipt: Receipt,
    },
}
