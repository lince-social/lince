use crate::dynamics::{
    AreaId, AreaSpec, Force, GraphLayout, Immunity, Reach, RecordSet, Shape, Sort,
};
use crate::event::ItemId;
use crate::gpu::StyleId;
use std::sync::Arc;

pub const NO_GROUP: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRow {
    pub key: u64,
    pub record: u64,
    pub order: u32,
    pub group: [u32; 2],
    pub size: [f32; 2],
    pub title: Arc<str>,
    pub colour: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OrbitPage {
    pub root: Option<u64>,
    pub enter: Vec<SpawnRow>,
    pub leave: Vec<u64>,
    pub links: Vec<(u64, u64, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpawnMode {
    AtSource,
    InAreas { areas: Vec<AreaId> },
    AfterPhysics { ticks: u32 },
}

impl SpawnMode {
    pub const DEFAULT_TICKS: u32 = 120;
    pub const MAX_TICKS: u32 = 600;
}

pub mod groups {
    pub const ROW_TITLES: f32 = 180.0;
    pub const COLUMN_TITLES: f32 = 48.0;
    pub const BAND_GAP: f32 = 24.0;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Arrangement {
    Container(crate::container::LayoutRules),
    Plane {
        rules: crate::container::LayoutRules,
        card_width: Option<f32>,
    },
    Grid {
        columns: u16,
        card_width: f32,
        gap: f32,
        inset: f32,
        min_height: f32,
        max_height: f32,
    },
    Groups {
        columns: u16,
        card_width: f32,
        gap: f32,
        inset: f32,
        x: Vec<Arc<str>>,
        y: Vec<Arc<str>>,
        x_rightward: bool,
        y_downward: bool,
    },
    Graph(GraphLayout),
    Anchored(AnchoredLayout),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredLayout {
    pub node: u32,
    pub centre: [f32; 2],
    pub radius: f32,
    pub clearance: f32,
    pub reach: f32,
    pub gap: f32,
    pub slide: bool,
    pub string: Option<StyleId>,
}

impl Default for AnchoredLayout {
    fn default() -> Self {
        AnchoredLayout {
            node: 0,
            centre: [0.0, 0.0],
            radius: 0.0,
            clearance: 18.0,
            reach: 30.0,
            gap: 8.0,
            slide: true,
            string: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardPoint {
    pub key: u64,
    pub node: Option<u32>,
    pub at: [f32; 2],
    pub colour: u32,
}

impl Arrangement {
    pub fn grid(columns: u16, card_width: f32, gap: f32) -> Arrangement {
        Arrangement::Grid {
            columns: columns.clamp(1, 32),
            card_width,
            gap,
            inset: 12.0,
            min_height: 48.0,
            max_height: f32::INFINITY,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AreaDef {
    pub key: u32,
    pub rect: [f32; 4],
    pub sort: Option<Sort>,
    pub attract: bool,
    pub immunity: Immunity,
    pub drawn: Option<Box<DrawnArea>>,
}

impl Default for AreaDef {
    fn default() -> Self {
        AreaDef {
            key: 0,
            rect: [0.0; 4],
            sort: None,
            attract: false,
            immunity: Immunity::None,
            drawn: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HostedArrival {
    pub organ: Arc<str>,
    pub target: Arc<str>,
    pub position: [f64; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub enum AreaDestination {
    Hosted(Arc<HostedArrival>),
    Workspace(Arc<str>, [f64; 3]),
    Position([f64; 3]),
    Offset([f64; 3]),
    Area(Arc<str>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaVelocity {
    Add([f64; 3]),
    Subtract([f64; 3]),
    Multiply([f64; 3]),
    Divide([f64; 3]),
}

impl AreaVelocity {
    pub fn apply(self, velocity: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|axis| match self {
            Self::Add(v) => velocity[axis] + v[axis],
            Self::Subtract(v) => velocity[axis] - v[axis],
            Self::Multiply(v) => velocity[axis] * v[axis],
            Self::Divide(v) if v[axis] != 0.0 => velocity[axis] / v[axis],
            Self::Divide(_) => velocity[axis],
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AreaNavigation {
    pub destination: Option<AreaDestination>,
    pub linear: Option<AreaVelocity>,
    pub angular: Option<AreaVelocity>,
    pub rotation: Option<[f64; 3]>,
}

impl AreaNavigation {
    pub fn is_empty(&self) -> bool {
        self.destination.is_none()
            && self.linear.is_none()
            && self.angular.is_none()
            && self.rotation.is_none()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawnArea {
    pub navigation: Option<(Arc<str>, AreaNavigation)>,
    pub shape: Shape,
    pub reach: Reach,
    pub forces: Vec<Force>,
    pub scale: f64,
    pub depth: f64,
    pub selector: Option<Arc<RecordSet>>,
    pub active: bool,
    pub graph: Option<GraphLayout>,
    pub binding: Option<TargetBinding>,
    pub members: Arc<[ItemId]>,
    pub immune: Arc<[ItemId]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TargetAnchor {
    Cursor,
    Camera,
    Item(ItemId),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetBinding {
    pub anchor: TargetAnchor,
    pub offset: [f64; 2],
}

impl DrawnArea {
    pub fn apply(&self, spec: &mut AreaSpec, scale: f64) {
        let by = |p: [f64; 2]| [p[0] * scale, p[1] * scale];
        spec.shape = match &self.shape {
            Shape::Rect { half } => Shape::Rect { half: by(*half) },
            Shape::Ellipse { half } => Shape::Ellipse { half: by(*half) },
            Shape::Polygon(points) => Shape::Polygon(points.iter().map(|p| by(*p)).collect()),
        };
        spec.reach = match self.reach {
            Reach::Unlimited => Reach::Unlimited,
            Reach::Square { radius } => Reach::Square {
                radius: radius * scale,
            },
            Reach::Shape { radius } => Reach::Shape {
                radius: radius * scale,
            },
        };
        spec.forces = self
            .forces
            .iter()
            .map(|f| Force {
                target: f.target.map(by),
                ..*f
            })
            .collect();
        spec.scale = self.scale;
        spec.depth = self.depth;
        spec.selector = self.selector.clone();
        spec.active = self.active;
        if self.graph.is_some() {
            spec.graph = self.graph;
        }
        spec.exclude_right_edge = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_constructor_clamps_columns_and_keeps_the_defaults() {
        let Arrangement::Grid {
            columns,
            inset,
            min_height,
            max_height,
            ..
        } = Arrangement::grid(40, 220.0, 16.0)
        else {
            panic!("a grid");
        };
        assert_eq!((columns, inset, min_height), (32, 12.0, 48.0));
        assert!(max_height.is_infinite());
        assert!(matches!(
            Arrangement::grid(0, 220.0, 16.0),
            Arrangement::Grid { columns: 1, .. }
        ));
    }
}
