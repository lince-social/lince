use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const KEY: &str = "workspace.space";
pub const LIMIT: usize = 120 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Space {
    #[serde(default, skip_serializing_if = "Globe::unchanged")]
    pub globe: Globe,
    pub nodes: Vec<Node>,
    pub destinations: Vec<Destination>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<View>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub records: Vec<Note>,
    #[serde(default)]
    pub grids: [bool; 4],
    #[serde(default)]
    pub markers: bool,
    pub sky: u32,
    pub light: [f64; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub uid: String,
    pub title: String,
    pub text: String,
    pub quantity: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub name: String,
    pub view: View,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct View {
    #[serde(default, skip_serializing_if = "Travel::orbit")]
    pub travel: Travel,
    pub node: usize,
    pub distance: f64,
    #[serde(default)]
    pub offset: [f64; 3],
    #[serde(default)]
    pub angles: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<usize>,
    #[serde(default = "fov")]
    pub fov: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Travel {
    #[default]
    Orbit,
    Walk,
    Fly,
}
impl Travel {
    fn orbit(&self) -> bool {
        *self == Self::Orbit
    }
}

fn fov() -> f64 {
    55.
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    #[default]
    Frame,
    Body,
    Box,
    Ring,
    Web,
    Spiral,
    Cloud,
    Panel,
    Plane,
    Terrain,
    Blocks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Mount {
    Ground,
    Fixed,
    Hinge,
    Ball,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Node {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mount: Option<Mount>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub uid: String,
    pub name: String,
    pub form: Form,
    pub parent: usize,
    pub position: [f64; 3],
    pub size: [f64; 3],
    pub angles: [f64; 3],
    pub colour: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secondary: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atmosphere: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub land: Vec<Vec<u16>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub heights: Vec<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emission: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Globe {
    pub floor_origin: [f64; 2],
    pub dioramas: Vec<usize>,
    pub city: bool,
    pub automatic: bool,
    pub relief: bool,
    pub labels: bool,
    pub buildings: bool,
    pub tagged_heights: bool,
    pub places: bool,
    pub symbols: bool,
    pub detail: u8,
    pub fog: bool,
    pub range: u32,
    pub surveys: Vec<Survey>,
    pub strokes: Vec<Brush>,
    pub entrances: Vec<Entrance>,
}

impl Default for Globe {
    fn default() -> Self {
        Self {
            floor_origin: [0., 0.],
            dioramas: vec![],
            city: true,
            automatic: false,
            relief: true,
            labels: true,
            buildings: true,
            tagged_heights: false,
            places: true,
            symbols: true,
            detail: 17,
            fog: false,
            range: 0,
            surveys: vec![],
            strokes: vec![],
            entrances: vec![],
        }
    }
}
impl Globe {
    fn unchanged(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Survey {
    pub source: String,
    pub licence: String,
    pub acquired: String,
    pub centre: [f64; 2],
    pub pitch_m: f64,
    pub size: [u16; 2],
    pub msl_m: std::sync::Arc<Vec<f32>>,
}

impl Survey {
    fn valid(&self) -> bool {
        let [width, height] = self.size;
        [width, height].into_iter().all(|n| (3..=257).contains(&n))
            && (0.05..=100.).contains(&self.pitch_m)
            && (-85.0..=85.).contains(&self.centre[0])
            && (-180.0..=180.).contains(&self.centre[1])
            && self.msl_m.len() == usize::from(width) * usize::from(height)
            && self.msl_m.iter().all(|&h| (-12000.0..=10000.).contains(&h))
            && [&self.source, &self.licence, &self.acquired]
                .iter()
                .all(|v| !v.trim().is_empty() && v.len() <= 256 && !v.chars().any(char::is_control))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BrushProfile {
    pub tunnel: bool,
    pub heading_deg: f64,
    pub aspect: f64,
    pub feather: f64,
}

impl Default for BrushProfile {
    fn default() -> Self {
        Self {
            tunnel: false,
            heading_deg: 0.,
            aspect: 1.,
            feather: 0.25,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Brush {
    #[serde(default)]
    pub profile: BrushProfile,
    pub latitude: f64,
    pub longitude: f64,
    pub radius: f64,
    pub height: f64,
    pub city: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Entrance {
    pub name: String,
    pub site: [f64; 2],
    pub heading: f64,
    pub width: f64,
    pub height: f64,
    pub target: String,
    #[serde(default)]
    pub organ: String,
    pub arrival: [f64; 3],
    #[serde(default)]
    pub exit_heading: f64,
    #[serde(default)]
    pub manual_only: bool,
    #[serde(default)]
    pub two_sided: bool,
    #[serde(default)]
    pub one_way: bool,
    pub reveal: f64,
    pub radius: f64,
    pub depth: u8,
}
impl Entrance {
    pub fn valid(&self) -> bool {
        let label =
            |s: &str| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        label(&self.name)
            && label(&self.target)
            && (self.organ.is_empty() || label(&self.organ))
            && self.site[0].abs() <= 90.
            && self.site[1].abs() <= 180.
            && self.heading.is_finite()
            && self.exit_heading.is_finite()
            && (0.5..=100.).contains(&self.width)
            && (0.5..=100.).contains(&self.height)
            && self.arrival.iter().all(|x| x.abs() <= 1e8)
            && (1.0..=5000.).contains(&self.radius)
            && (0.0..=5000.).contains(&self.reveal)
            && self.depth <= 2
    }
}
impl Space {
    pub fn diorama(&self, mut i: usize) -> bool {
        while let Some(node) = self.nodes.get(i) {
            if node.surface.is_some() {
                return self.globe.dioramas.contains(&i);
            }
            if node.parent >= i {
                break;
            }
            i = node.parent;
        }
        false
    }
    pub fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        let g = &self.globe;
        if g.entrances.len() > 32 || g.entrances.iter().any(|e| !e.valid()) {
            return Err("Invalid portal dimensions, target or preview budget.".into());
        }
        if g.dioramas.len() > 32
            || g.dioramas
                .iter()
                .any(|&i| self.nodes.get(i).is_none_or(|n| n.surface.is_none()))
            || !(-90.0..=90.).contains(&g.floor_origin[0])
            || !(-180.0..=180.).contains(&g.floor_origin[1])
            || !(6..=18).contains(&g.detail)
            || !(g.range == 0 || (500..=100000).contains(&g.range))
            || g.surveys.len() > 8
            || g.surveys.iter().any(|survey| !survey.valid())
            || g.strokes.len() > 256
            || g.strokes.iter().filter(|b| b.profile.tunnel).count() > 16
            || g.strokes.iter().any(|s| {
                !(-90.0..=90.).contains(&s.latitude)
                    || !(-180.0..=180.).contains(&s.longitude)
                    || !(0.5..=200000.).contains(&s.radius)
                    || (s.profile.tunnel
                        && (s.city.is_some()
                            || !(12.0..=48.).contains(&s.radius)
                            || !(-10.0..=-3.5).contains(&s.height)))
                    || !(0.05..=1.).contains(&s.profile.aspect)
                    || !(-360.0..=360.).contains(&s.profile.heading_deg)
                    || !(0.01..=1.).contains(&s.profile.feather)
                    || !(-1000.0..=1000.).contains(&s.height)
            })
        {
            return Err("Invalid Earth layers or brush dimensions.".into());
        }
        let mut samples = 0;
        let finite = |a: [f64; 3]| a.iter().all(|v| v.abs() <= 1e32);
        let label =
            |s: &str| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        if !(1..=512).contains(&self.nodes.len())
            || !(1..=96).contains(&self.destinations.len())
            || self.records.len() > 32
            || !finite(self.light)
            || self.sky > 0xffffff
        {
            return Err(
                "Check the size, light and destinations of the spatial environment.".into(),
            );
        }
        for record in &self.records {
            if !crate::valid_uid(&record.uid, "r")
                || !ids.insert(&record.uid)
                || !label(&record.title)
                || record.text.len() > 4096
            {
                return Err("Invalid local space Record.".into());
            }
        }
        for (i, n) in self.nodes.iter().enumerate() {
            if matches!(n.form, Form::Terrain | Form::Blocks) {
                let width = n.heights.first().map_or(0, Vec::len);
                samples += width * n.heights.len();
                if !(2..=128).contains(&n.heights.len())
                    || !(2..=128).contains(&width)
                    || n.heights.iter().any(|row| row.len() != width)
                    || samples > 8192
                {
                    return Err(format!(
                        "Check the rectangular height samples on object {i}."
                    ));
                }
            } else if !n.heights.is_empty() {
                return Err("Only terrain and block fields take height samples.".into());
            }
            if let Some(mount) = n.mount {
                let station = n.parent < i && self.nodes[n.parent].mount == Some(Mount::Ground);
                let valid = match mount {
                    Mount::Ground => n.surface.is_some() && n.form == Form::Frame,
                    Mount::Fixed => {
                        station && matches!(n.form, Form::Panel | Form::Box | Form::Body)
                    }
                    Mount::Hinge => station && n.form == Form::Box,
                    Mount::Ball => station && n.form == Form::Body && n.size == [n.size[0]; 3],
                };
                if !valid
                    || !matches!(mount, Mount::Ground)
                        && (n.size.iter().any(|&d| !(0.001..=10000.).contains(&d))
                            || n.position.iter().any(|v| v.abs() > 100000.))
                {
                    return Err(format!("Invalid Earth mount on object {i}."));
                }
            }
            if !label(&n.name)
                || (!n.uid.is_empty() && (!crate::valid_uid(&n.uid, "r") || !ids.insert(&n.uid)))
                || n.parent >= i.max(1)
                || !finite(n.position)
                || !finite(n.angles)
                || !finite(n.size)
                || n.size
                    .iter()
                    .any(|&v| v < 0. || (n.form != Form::Frame && v < 1e-12))
                || n.record.is_some_and(|r| r >= self.records.len())
                || n.colour > 0xffffff
                || n.secondary.is_some_and(|v| v > 0xffffff)
                || n.atmosphere.is_some_and(|v| v > 0xffffff)
                || n.emission.is_some_and(|x| !(0.0..=1.0).contains(&x))
                || n.land.len() > 1024
                || n.land
                    .iter()
                    .any(|row| row.len() % 2 != 0 || !row.is_sorted())
                || n.surface.is_some_and(|v| {
                    i == 0
                        || self.nodes[n.parent].form != Form::Body
                        || !finite(v)
                        || v[0].abs() > 90.
                        || v[1].abs() > 180.
                })
            {
                return Err(format!(
                    "Invalid spatial object {i}. Check its parent, shape and local coordinates."
                ));
            }
        }
        for view in self
            .destinations
            .iter()
            .map(|d| &d.view)
            .chain(self.camera.iter())
        {
            if view.node >= self.nodes.len()
                || view.selected.is_some_and(|s| s >= self.nodes.len())
                || !finite(view.offset)
                || !finite(view.angles)
                || !(1e-12..=1e32).contains(&view.distance)
                || !(5.0..=150.0).contains(&view.fov)
                || view.orientation.is_some_and(|q| {
                    (q.iter().map(|x| x * x).sum::<f64>() - 1.).abs() > 1e-6
                        || !q.iter().all(|x| x.is_finite())
                })
            {
                return Err("Invalid spatial destination or camera.".into());
            }
        }
        if self.destinations.iter().any(|d| !label(&d.name))
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > LIMIT
        {
            return Err("Check destination names and keep the space within 120 KiB.".into());
        }
        Ok(())
    }

    pub fn decode(raw: &str) -> Result<Self, String> {
        if raw.len() > LIMIT {
            return Err("Oversized spatial environment.".into());
        }
        let data: Self = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        data.validate()?;
        Ok(data)
    }
}
