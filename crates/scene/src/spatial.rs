//! The typed records of a workspace's 3D world (J-24): what the 3D workstream's World is built from
//! (its field lists, `crates/world/HANDOFF.md` "For the Program: typed scene additions"; its types
//! `Material`, `Light`, `terrain::Effect`; W-11, W-13, W-14, W-33, W-51), with the product's
//! ranges. Pure data: the Stage builds the World from them.
//!
//! - A **material** belongs to a workspace (at most [`MAX_MATERIALS`] each, at most
//!   [`MAX_TEXTURE_ASSETS`] of them with an asset texture); [`SceneOp::SetMaterial`] adds or
//!   replaces one, [`SceneOp::RemoveMaterial`] removes it. Its id is its own.
//! - A placement's **3D record** ([`Spatial`]) is keyed by the placement's id like an Area's: a
//!   light's ([`Content::Light`], at most [`MAX_LIGHTS`] a workspace, [`MAX_SHADOWED`] with a
//!   shadow), a terrain effect's (a native placement of kind [`TERRAIN_KIND`]: its centre is the
//!   placement's position), a model's or splat cloud's ([`Content::Model`], [`Content::Splat`]:
//!   its asset is the content's source, its pose the placement's position and orientation).
//!   Replaced whole or cleared by [`SceneOp::SetSpatial`]; removed with its placement.
//! - A workspace's **lighting** beside its lights (ambient, exposure) is
//!   [`SceneOp::SetLighting`]; a workspace without one has [`Lighting::default`].
//!
//! [`SceneOp::SetMaterial`]: crate::SceneOp::SetMaterial
//! [`SceneOp::RemoveMaterial`]: crate::SceneOp::RemoveMaterial
//! [`SceneOp::SetSpatial`]: crate::SceneOp::SetSpatial
//! [`SceneOp::SetLighting`]: crate::SceneOp::SetLighting
//! [`Content::Light`]: crate::Content::Light
//! [`Content::Model`]: crate::Content::Model
//! [`Content::Splat`]: crate::Content::Splat

use crate::model::Text;
use crate::pid::Pid;

/// The setting by which a placement names the material its slab shows in 3D: one of its
/// workspace's materials, as a [`crate::Value::Pid`] (agreed with the 3D workstream; P-47). Any
/// other value is refused.
pub const MATERIAL_KEY: &str = "3d.material";

/// The setting by which a light placement's intensity follows the task state of the element it
/// is attached to (its group's other member: the old "Next light driver"), as a
/// [`crate::Value::Text`] naming a [`LightDrive`] other than the constant one; absent: constant.
/// Any other value is refused.
pub const LIGHT_DRIVE_KEY: &str = "3d.light-drive";

/// What drives an attached light's intensity (the old `LightDrive`): its own intensity always, or
/// its intensity times the element's Record's task reading, through the element's shader task
/// and progress mapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LightDrive {
    #[default]
    Constant,
    /// Lit while the task is pending.
    Pending,
    /// Lit once the task is completed.
    Completed,
    /// As bright as the task's progress (0–1).
    Progress,
}

/// A Record's task as a light driver reads it (the shader effect's resolved task and progress).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TaskReading {
    pub pending: bool,
    pub completed: bool,
    /// 0–1, when the mapping has one.
    pub progress: Option<f32>,
}

impl LightDrive {
    /// The old names, as the old status showed them.
    pub fn name(self) -> &'static str {
        match self {
            LightDrive::Constant => "Constant",
            LightDrive::Pending => "Pending",
            LightDrive::Completed => "Completed",
            LightDrive::Progress => "Progress",
        }
    }

    /// The old order: Constant, Pending, Completed, Progress, and round again.
    pub fn next(self) -> LightDrive {
        match self {
            LightDrive::Constant => LightDrive::Pending,
            LightDrive::Pending => LightDrive::Completed,
            LightDrive::Completed => LightDrive::Progress,
            LightDrive::Progress => LightDrive::Constant,
        }
    }

    /// The [`LIGHT_DRIVE_KEY`] setting's value: none for the constant driver.
    pub fn value(self) -> Option<crate::Value> {
        let word = match self {
            LightDrive::Constant => return None,
            LightDrive::Pending => "pending",
            LightDrive::Completed => "completed",
            LightDrive::Progress => "progress",
        };
        Some(crate::Value::Text(word.into()))
    }

    /// The driver a [`LIGHT_DRIVE_KEY`] setting names (`None`, or a value it does not name:
    /// constant).
    pub fn of(value: Option<&crate::Value>) -> LightDrive {
        match value {
            Some(crate::Value::Text(t)) => match &**t {
                "pending" => LightDrive::Pending,
                "completed" => LightDrive::Completed,
                "progress" => LightDrive::Progress,
                _ => LightDrive::Constant,
            },
            _ => LightDrive::Constant,
        }
    }

    /// The factor of the light's intensity (the old `strength`): 1 for the constant driver;
    /// otherwise from the element's task reading, and 0 while it has none (an element without a
    /// Record or a shader effect, or one whose effect is off).
    pub fn strength(self, reading: Option<TaskReading>) -> f32 {
        if self == LightDrive::Constant {
            return 1.0;
        }
        let Some(r) = reading else {
            return 0.0;
        };
        match self {
            LightDrive::Constant => 1.0,
            LightDrive::Pending => f32::from(u8::from(r.pending)),
            LightDrive::Completed => f32::from(u8::from(r.completed)),
            LightDrive::Progress => r
                .progress
                .filter(|p| p.is_finite())
                .unwrap_or(0.0)
                .clamp(0.0, 1.0),
        }
    }
}

/// The most materials a workspace keeps.
pub const MAX_MATERIALS: usize = 64;
/// The most materials of a workspace with an asset texture (each at most 1,024 px).
pub const MAX_TEXTURE_ASSETS: usize = 16;
/// The most lights a workspace keeps, and the most of them that cast a shadow.
pub const MAX_LIGHTS: usize = 8;
pub const MAX_SHADOWED: usize = 2;
/// The native kind of a terrain effect's placement.
pub const TERRAIN_KIND: &str = "terrain-effect";
/// The longest formula text a terrain effect keeps (the backend compiles it, W-34).
pub const MAX_FORMULA: usize = 4_096;

/// A surface's material (the World's `Material`, W-11).
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialSpec {
    pub pid: Pid,
    pub workspace: Pid,
    pub lit: bool,
    /// sRGB 0–1 with alpha.
    pub colour: [f32; 4],
    pub texture: Texture,
    /// sRGB 0–1 with alpha: the marks of grain and tiles.
    pub pattern_colour: [f32; 4],
    /// 0.25–64, both axes.
    pub repeat: f32,
    /// 0.089–1.
    pub roughness: f32,
    /// 0–1.
    pub metallic: f32,
    /// 0–32, times the colour.
    pub emissive: f32,
    pub cast_shadows: bool,
    pub receive_shadows: bool,
    /// Alpha below ½ discarded.
    pub cutout: bool,
}

impl MaterialSpec {
    /// The World's defaults.
    pub fn new(pid: Pid, workspace: Pid) -> MaterialSpec {
        MaterialSpec {
            pid,
            workspace,
            lit: false,
            colour: [0.4, 0.4, 0.45, 1.0],
            texture: Texture::Plain,
            pattern_colour: [0.0; 4],
            repeat: 1.0,
            roughness: 0.65,
            metallic: 0.0,
            emissive: 0.0,
            cast_shadows: true,
            receive_shadows: true,
            cutout: false,
        }
    }

    /// Why the values are outside the product's ranges, if they are.
    pub fn invalid(&self) -> Option<&'static str> {
        let unit = |c: &[f32]| c.iter().all(|v| (0.0..=1.0).contains(v));
        if !unit(&self.colour) || !unit(&self.pattern_colour) {
            return Some("a material's colours are 0–1");
        }
        if !(0.25..=64.0).contains(&self.repeat) {
            return Some("a material repeats 0.25–64 times");
        }
        if !(0.089..=1.0).contains(&self.roughness)
            || !(0.0..=1.0).contains(&self.metallic)
            || !(0.0..=32.0).contains(&self.emissive)
        {
            return Some("a material's roughness, metallic or emissive is out of range");
        }
        match &self.texture {
            Texture::Tiles { grout } if !(0.0..=0.5).contains(grout) => {
                Some("tiles' grout is 0–0.5")
            }
            Texture::Asset(id) if !is_asset_id(id) => {
                Some("a texture names an asset by its 32 hex digits")
            }
            _ => None,
        }
    }
}

/// A material's texture.
#[derive(Clone, Debug, PartialEq)]
pub enum Texture {
    Plain,
    Grain,
    /// Grout 0–0.5.
    Tiles {
        grout: f32,
    },
    Brushed,
    /// An asset (its 32-hex id), at most 1,024 px.
    Asset(Text),
}

/// A light's record (the World's `Light`, W-13); its position is its placement's.
#[derive(Clone, Debug, PartialEq)]
pub struct LightSpec {
    pub kind: LightKind,
    /// Directional and spot: where it shines (normalised when the World is built).
    pub dir: [f32; 3],
    /// sRGB 0–1.
    pub colour: [f32; 3],
    /// Lumens for a point or spot light, lux for a directional one.
    pub intensity: f32,
    /// Point and spot: units, 1–100,000.
    pub range: f32,
    /// Its shadow map's side (256, 512 or 1,024), if it casts one.
    pub shadow: Option<u32>,
    pub enabled: bool,
}

impl Default for LightSpec {
    fn default() -> Self {
        LightSpec {
            kind: LightKind::Point,
            dir: [0.0, 0.0, -1.0],
            colour: [1.0; 3],
            intensity: 8_000.0,
            range: 1_600.0,
            shadow: None,
            enabled: true,
        }
    }
}

impl LightSpec {
    pub fn invalid(&self) -> Option<&'static str> {
        if let LightKind::Spot { inner, outer } = self.kind
            && !(inner > 0.0 && inner <= outer && outer <= 1.5)
        {
            return Some("a spot's cone is 0 < inner ≤ outer ≤ 1.5 radians");
        }
        if !self.colour.iter().all(|v| (0.0..=1.0).contains(v))
            || !self.dir.iter().all(|v| v.is_finite())
        {
            return Some("a light's colour is 0–1 and its direction finite");
        }
        if matches!(self.kind, LightKind::Spot { .. } | LightKind::Directional)
            && self.dir == [0.0; 3]
        {
            return Some("a spot or directional light shines somewhere");
        }
        if !(self.intensity.is_finite() && self.intensity >= 0.0)
            || !(1.0..=100_000.0).contains(&self.range)
        {
            return Some("a light's intensity is at least 0 and its range 1–100,000");
        }
        if self.shadow.is_some_and(|s| !matches!(s, 256 | 512 | 1024)) {
            return Some("a shadow map's side is 256, 512 or 1,024");
        }
        None
    }
}

/// What kind of light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    Point,
    /// Radians, 0 < inner ≤ outer ≤ 1.5.
    Spot {
        inner: f32,
        outer: f32,
    },
    Directional,
}

/// A terrain effect's record (the World's `terrain::Effect`, W-33); its centre is its placement's
/// canvas position.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainEffectSpec {
    pub name: Text,
    pub enabled: bool,
    pub preset: TerrainPreset,
    /// |a| ≤ 100,000.
    pub amplitude: f64,
    /// 32–100,000 each.
    pub radii: [f64; 2],
    /// Radians.
    pub rotation: f64,
    /// 2–16.
    pub falloff: f64,
}

impl TerrainEffectSpec {
    pub fn invalid(&self) -> Option<&'static str> {
        if self.amplitude.abs() > 100_000.0 || !self.amplitude.is_finite() {
            return Some("a terrain effect's amplitude is at most 100,000 either way");
        }
        if !self.radii.iter().all(|r| (32.0..=100_000.0).contains(r))
            || !self.rotation.is_finite()
            || !(2.0..=16.0).contains(&self.falloff)
        {
            return Some("a terrain effect's radii are 32–100,000 and its falloff 2–16");
        }
        match &self.preset {
            TerrainPreset::Formula(f) if f.len() > MAX_FORMULA => {
                Some("a terrain formula is at most 4,096 bytes")
            }
            _ => None,
        }
    }
}

/// A terrain effect's shape.
#[derive(Clone, Debug, PartialEq)]
pub enum TerrainPreset {
    Hill,
    Valley,
    Slope,
    Ring,
    /// A formula the backend compiles (W-34).
    Formula(Text),
}

/// A model's or splat cloud's record (W-51); its asset is its content's source, its pose the
/// placement's position and orientation.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceSpec {
    /// Units per metre, (0, 100,000]; times an Area's scale.
    pub scale: f32,
    /// A splat cloud's drawn-splat budget, instead of the tier's (200,000 at tier 0, C9.4).
    pub budget: Option<u32>,
}

impl Default for InstanceSpec {
    fn default() -> Self {
        InstanceSpec {
            scale: 100.0,
            budget: None,
        }
    }
}

impl InstanceSpec {
    pub fn invalid(&self) -> Option<&'static str> {
        if !(self.scale > 0.0 && self.scale <= 100_000.0) {
            return Some("a model's scale is above 0 and at most 100,000 units a metre");
        }
        if self.budget == Some(0) {
            return Some("a splat budget draws at least one splat");
        }
        None
    }
}

/// A placement's 3D record.
#[derive(Clone, Debug, PartialEq)]
pub enum Spatial {
    Light(LightSpec),
    Terrain(TerrainEffectSpec),
    Instance(InstanceSpec),
}

impl Spatial {
    pub fn invalid(&self) -> Option<&'static str> {
        match self {
            Spatial::Light(l) => l.invalid(),
            Spatial::Terrain(t) => t.invalid(),
            Spatial::Instance(i) => i.invalid(),
        }
    }

    /// Bytes it holds, roughly, for undo accounting.
    pub fn weight(&self) -> usize {
        match self {
            Spatial::Terrain(t) => {
                96 + t.name.len()
                    + if let TerrainPreset::Formula(f) = &t.preset {
                        f.len()
                    } else {
                        0
                    }
            }
            _ => 64,
        }
    }
}

/// A workspace's lighting beside its lights (W-14).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighting {
    /// Linear RGB.
    pub ambient: [f32; 3],
    pub exposure_ev100: f32,
}

impl Default for Lighting {
    fn default() -> Self {
        Lighting {
            ambient: [0.14, 0.15, 0.17],
            exposure_ev100: 6.0,
        }
    }
}

impl Lighting {
    pub fn invalid(&self) -> Option<&'static str> {
        if !self.ambient.iter().all(|v| v.is_finite() && *v >= 0.0)
            || !self.exposure_ev100.is_finite()
        {
            return Some("a workspace's ambient light is at least 0 and its exposure finite");
        }
        None
    }
}

/// Whether `id` is an asset's id: 32 hexadecimal digits.
pub fn is_asset_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

use crate::model::{Content, Scene};
use crate::op::{ApplyError, Entity, Expect, Guarded, SceneOp};

type Inverse = Result<Vec<Guarded>, ApplyError>;

impl Spatial {
    /// Whether it fits a placement of content `c`: a light's a light, a model's a model or splat
    /// cloud, a terrain effect's a native placement of [`TERRAIN_KIND`].
    pub fn fits(&self, c: &Content) -> bool {
        match self {
            Spatial::Light(_) => *c == Content::Light,
            Spatial::Instance(_) => matches!(c, Content::Model { .. } | Content::Splat { .. }),
            Spatial::Terrain(_) => matches!(c, Content::Native { kind } if &**kind == TERRAIN_KIND),
        }
    }
}

impl Scene {
    /// The lights of workspace `ws`: each light placement's id and record.
    pub fn lights_of(&self, ws: Pid) -> impl Iterator<Item = (Pid, &LightSpec)> + '_ {
        self.spatial.iter().filter_map(move |(pid, s)| match s {
            Spatial::Light(l) if self.placements.get(pid).is_some_and(|p| p.workspace == ws) => {
                Some((*pid, l))
            }
            _ => None,
        })
    }

    /// The materials of workspace `ws`.
    pub fn materials_of(&self, ws: Pid) -> impl Iterator<Item = &MaterialSpec> + '_ {
        self.materials.values().filter(move |m| m.workspace == ws)
    }

    pub(crate) fn set_material(&mut self, m: &MaterialSpec) -> Inverse {
        if let Some(why) = m.invalid() {
            return Err(ApplyError::Invalid(why));
        }
        if !self.workspaces.contains_key(&m.workspace) {
            return Err(ApplyError::Missing(Entity::Workspace(m.workspace)));
        }
        let old = self.materials.get(&m.pid).cloned();
        if old.as_ref().is_some_and(|o| o.workspace != m.workspace) {
            return Err(ApplyError::Invalid("a material stays in its workspace"));
        }
        let others: Vec<&MaterialSpec> = self
            .materials_of(m.workspace)
            .filter(|x| x.pid != m.pid)
            .collect();
        if others.len() >= MAX_MATERIALS {
            return Err(ApplyError::Invalid(
                "a workspace keeps at most 64 materials",
            ));
        }
        if matches!(m.texture, Texture::Asset(_))
            && others
                .iter()
                .filter(|x| matches!(x.texture, Texture::Asset(_)))
                .count()
                >= MAX_TEXTURE_ASSETS
        {
            return Err(ApplyError::Invalid(
                "a workspace keeps at most 16 textures from assets",
            ));
        }
        self.materials.insert(m.pid, m.clone());
        let op = match old {
            Some(o) => SceneOp::SetMaterial(Box::new(o)),
            None => SceneOp::RemoveMaterial(m.pid),
        };
        Ok(vec![Guarded {
            op,
            expect: Expect::Material {
                pid: m.pid,
                material: Some(Box::new(m.clone())),
            },
        }])
    }

    pub(crate) fn remove_material(&mut self, pid: Pid) -> Inverse {
        let old = self
            .materials
            .remove(&pid)
            .ok_or(ApplyError::Invalid("no such material"))?;
        Ok(vec![Guarded {
            op: SceneOp::SetMaterial(Box::new(old)),
            expect: Expect::Material {
                pid,
                material: None,
            },
        }])
    }

    pub(crate) fn set_spatial(&mut self, pid: Pid, spatial: Option<&Spatial>) -> Inverse {
        let p = self
            .placements
            .get(&pid)
            .ok_or(ApplyError::Missing(Entity::Placement(pid)))?;
        if let Some(s) = spatial {
            if !s.fits(&p.content) {
                return Err(ApplyError::Invalid(
                    "a 3D record must match its placement's content",
                ));
            }
            if let Some(why) = s.invalid() {
                return Err(ApplyError::Invalid(why));
            }
            if let Spatial::Light(l) = s {
                let others: Vec<&LightSpec> = self
                    .lights_of(p.workspace)
                    .filter(|(q, _)| *q != pid)
                    .map(|(_, l)| l)
                    .collect();
                if others.len() >= MAX_LIGHTS {
                    return Err(ApplyError::Invalid("a workspace keeps at most 8 lights"));
                }
                if l.shadow.is_some()
                    && others.iter().filter(|o| o.shadow.is_some()).count() >= MAX_SHADOWED
                {
                    return Err(ApplyError::Invalid(
                        "at most 2 lights of a workspace cast a shadow",
                    ));
                }
            }
        }
        let old = match spatial {
            Some(s) => self.spatial.insert(pid, s.clone()),
            None => self.spatial.remove(&pid),
        };
        Ok(vec![Guarded {
            op: SceneOp::SetSpatial {
                pid,
                spatial: old.map(Box::new),
            },
            expect: Expect::Spatial {
                pid,
                spatial: spatial.cloned().map(Box::new),
            },
        }])
    }

    pub(crate) fn set_lighting(&mut self, ws: Pid, lighting: Option<Lighting>) -> Inverse {
        if !self.workspaces.contains_key(&ws) {
            return Err(ApplyError::Missing(Entity::Workspace(ws)));
        }
        if let Some(why) = lighting.as_ref().and_then(Lighting::invalid) {
            return Err(ApplyError::Invalid(why));
        }
        let old = match lighting {
            Some(l) => self.lighting.insert(ws, l),
            None => self.lighting.remove(&ws),
        };
        Ok(vec![Guarded {
            op: SceneOp::SetLighting {
                workspace: ws,
                lighting: old,
            },
            expect: Expect::Lighting {
                workspace: ws,
                lighting,
            },
        }])
    }

    /// Takes placement `pid`'s 3D record as the placement goes: the op that puts it back.
    pub(crate) fn take_spatial(&mut self, pid: Pid) -> Option<Guarded> {
        let s = self.spatial.remove(&pid)?;
        Some(Guarded {
            op: SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(s)),
            },
            expect: Expect::Spatial { pid, spatial: None },
        })
    }

    /// Takes workspace `ws`'s materials and lighting as it goes: the ops that put them back.
    pub(crate) fn take_world(&mut self, ws: Pid) -> Vec<Guarded> {
        let mut back: Vec<Guarded> = self
            .lighting
            .remove(&ws)
            .map(|l| Guarded {
                op: SceneOp::SetLighting {
                    workspace: ws,
                    lighting: Some(l),
                },
                expect: Expect::Lighting {
                    workspace: ws,
                    lighting: None,
                },
            })
            .into_iter()
            .collect();
        let gone: Vec<Pid> = self.materials_of(ws).map(|m| m.pid).collect();
        for pid in gone {
            if let Some(m) = self.materials.remove(&pid) {
                back.push(Guarded {
                    op: SceneOp::SetMaterial(Box::new(m)),
                    expect: Expect::Material {
                        pid,
                        material: None,
                    },
                });
            }
        }
        back
    }

    /// The 3D records' consistency: each material's and lighting's workspace exists, each record's
    /// placement exists and fits it, the limits hold.
    pub(crate) fn check_world(&self) -> Result<(), String> {
        for (pid, m) in &self.materials {
            if m.pid != *pid || !self.workspaces.contains_key(&m.workspace) {
                return Err(format!(
                    "material {pid} of missing workspace {}",
                    m.workspace
                ));
            }
        }
        for ws in self.lighting.keys() {
            if !self.workspaces.contains_key(ws) {
                return Err(format!("lighting of missing workspace {ws}"));
            }
        }
        for (pid, s) in &self.spatial {
            let Some(p) = self.placements.get(pid) else {
                return Err(format!("3D record of missing placement {pid}"));
            };
            if !s.fits(&p.content) {
                return Err(format!(
                    "3D record of placement {pid} does not fit its content"
                ));
            }
        }
        for ws in self.workspaces.keys() {
            let lights: Vec<&LightSpec> = self.lights_of(*ws).map(|(_, l)| l).collect();
            if lights.len() > MAX_LIGHTS
                || lights.iter().filter(|l| l.shadow.is_some()).count() > MAX_SHADOWED
                || self.materials_of(*ws).count() > MAX_MATERIALS
            {
                return Err(format!("workspace {ws} is over its 3D limits"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Placement, Workspace, WorldPos};
    use crate::op::{NewPlacement, NewWorkspace, ZAt};
    use crate::undo::UndoHistory;

    fn scene_with(contents: &[Content]) -> (Scene, Pid, Vec<Pid>) {
        let mut s = Scene::new();
        let ws = Pid::generate();
        s.apply(&SceneOp::AddWorkspace(Box::new(NewWorkspace {
            workspace: Workspace::new(ws, "Room", 0),
            settings: Vec::new(),
        })))
        .expect("a workspace");
        let pids = contents
            .iter()
            .map(|c| {
                let p = Placement::new(
                    Pid::generate(),
                    ws,
                    c.clone(),
                    WorldPos::from_units([0.0, 0.0, 120.0]),
                    [100.0, 100.0],
                );
                let pid = p.pid;
                s.apply(&SceneOp::AddPlacement(Box::new(NewPlacement {
                    placement: p,
                    at: ZAt::Top,
                    area: None,
                    settings: Vec::new(),
                })))
                .expect("a placement");
                pid
            })
            .collect();
        (s, ws, pids)
    }

    fn light(shadow: Option<u32>) -> Spatial {
        Spatial::Light(LightSpec {
            shadow,
            ..LightSpec::default()
        })
    }

    /// Records fit their placements, keep the product's ranges and limits, come back with an undo,
    /// and go with their placement or workspace (and come back with its undo).
    #[test]
    fn records_fit_keep_their_limits_and_undo() {
        let mut contents = vec![Content::Light; 9];
        contents.push(Content::Model {
            source: Text::from("0123456789abcdef0123456789abcdef"),
        });
        contents.push(Content::Native {
            kind: Text::from(TERRAIN_KIND),
        });
        let (mut s, ws, pids) = scene_with(&contents);
        let (model, terrain) = (pids[9], pids[10]);
        let set = |s: &mut Scene, pid: Pid, sp: Spatial| {
            s.apply(&SceneOp::SetSpatial {
                pid,
                spatial: Some(Box::new(sp)),
            })
        };
        assert!(set(&mut s, model, light(None)).is_err());
        assert!(set(&mut s, pids[0], Spatial::Instance(InstanceSpec::default())).is_err());
        assert!(
            set(
                &mut s,
                model,
                Spatial::Instance(InstanceSpec {
                    scale: 0.0,
                    budget: None
                })
            )
            .is_err(),
            "a scale above 0"
        );
        assert!(
            set(
                &mut s,
                model,
                Spatial::Instance(InstanceSpec {
                    scale: 100.0,
                    budget: Some(80_000)
                })
            )
            .is_ok()
        );
        let hill = TerrainEffectSpec {
            name: Text::from("Hill"),
            enabled: true,
            preset: TerrainPreset::Hill,
            amplitude: 300.0,
            radii: [400.0, 400.0],
            rotation: 0.0,
            falloff: 4.0,
        };
        assert!(
            set(
                &mut s,
                terrain,
                Spatial::Terrain(TerrainEffectSpec {
                    falloff: 1.0,
                    ..hill.clone()
                })
            )
            .is_err(),
            "falloff 2–16"
        );
        assert!(set(&mut s, terrain, Spatial::Terrain(hill.clone())).is_ok());
        for (i, &pid) in pids[..8].iter().enumerate() {
            assert!(
                set(&mut s, pid, light((i < 2).then_some(1024))).is_ok(),
                "light {i}"
            );
        }
        assert!(set(&mut s, pids[8], light(None)).is_err(), "a ninth light");
        assert!(
            set(&mut s, pids[2], light(Some(512))).is_err(),
            "a third shadow"
        );
        assert!(
            set(&mut s, pids[2], light(Some(300))).is_err(),
            "a shadow map's side"
        );
        assert_eq!(s.lights_of(ws).count(), 8);
        s.check().expect("consistent");
        assert!(
            s.apply(&SceneOp::SetPlacement {
                pid: model,
                value: crate::op::PlacementValue::Content(Content::Light)
            })
            .is_err()
        );

        let mut undo = UndoHistory::default();
        undo.apply(&mut s, 7, &SceneOp::RemovePlacement(pids[0]))
            .expect("removed");
        assert!(!s.spatial.contains_key(&pids[0]));
        s.check().expect("consistent after the removal");
        let undone = undo.undo(&mut s).expect("an undo");
        assert!(undone.conflicts.is_empty(), "{:?}", undone.conflicts);
        assert_eq!(
            s.spatial.get(&pids[0]),
            Some(&light(Some(1024))),
            "the record is back"
        );

        let m = MaterialSpec::new(Pid::generate(), ws);
        assert!(
            s.apply(&SceneOp::SetMaterial(Box::new(MaterialSpec {
                repeat: 100.0,
                ..m.clone()
            })))
            .is_err(),
            "repeat 0.25–64"
        );
        undo.apply(&mut s, 8, &SceneOp::SetMaterial(Box::new(m.clone())))
            .expect("a material");
        undo.apply(
            &mut s,
            9,
            &SceneOp::SetLighting {
                workspace: ws,
                lighting: Some(Lighting {
                    exposure_ev100: 9.0,
                    ..Lighting::default()
                }),
            },
        )
        .expect("lighting");
        assert_eq!(s.materials_of(ws).count(), 1);
        s.check().expect("consistent");
        let undone = undo.undo(&mut s).expect("lighting undone");
        assert!(undone.conflicts.is_empty() && !s.lighting.contains_key(&ws));
        for i in 0..MAX_MATERIALS - 1 {
            let mut more = MaterialSpec::new(Pid::generate(), ws);
            if i < MAX_TEXTURE_ASSETS {
                more.texture = Texture::Asset(Text::from("0123456789abcdef0123456789abcdef"));
            }
            s.apply(&SceneOp::SetMaterial(Box::new(more)))
                .unwrap_or_else(|e| panic!("material {i}: {e}"));
        }
        assert!(
            s.apply(&SceneOp::SetMaterial(Box::new(MaterialSpec::new(
                Pid::generate(),
                ws
            ))))
            .is_err(),
            "a 65th material"
        );
        let mut textured = MaterialSpec::new(m.pid, ws);
        textured.texture = Texture::Asset(Text::from("0123456789abcdef0123456789abcdef"));
        assert!(
            s.apply(&SceneOp::SetMaterial(Box::new(textured))).is_err(),
            "a 17th texture from an asset"
        );
        assert!(s.apply(&SceneOp::RemoveMaterial(m.pid)).is_ok());
        s.check().expect("consistent");
    }

    /// The old drivers in the old order, and the old strengths: none without a reading.
    #[test]
    fn a_light_driver_steps_in_the_old_order_and_reads_the_task() {
        let mut d = LightDrive::Constant;
        let mut names = Vec::new();
        for _ in 0..4 {
            names.push(d.name());
            d = d.next();
        }
        assert_eq!(names, ["Constant", "Pending", "Completed", "Progress"]);
        assert_eq!(d, LightDrive::Constant);
        let pending = TaskReading {
            pending: true,
            completed: false,
            progress: Some(0.25),
        };
        assert_eq!(LightDrive::Constant.strength(None), 1.0);
        assert_eq!(
            LightDrive::Pending.strength(None),
            0.0,
            "no Record or effect: dark"
        );
        assert_eq!(LightDrive::Pending.strength(Some(pending)), 1.0);
        assert_eq!(LightDrive::Completed.strength(Some(pending)), 0.0);
        assert_eq!(LightDrive::Progress.strength(Some(pending)), 0.25);
        assert_eq!(
            LightDrive::Progress.strength(Some(TaskReading {
                progress: Some(3.0),
                ..pending
            })),
            1.0
        );
        assert_eq!(
            LightDrive::Progress.strength(Some(TaskReading {
                progress: None,
                ..pending
            })),
            0.0
        );
        for d in [
            LightDrive::Constant,
            LightDrive::Pending,
            LightDrive::Completed,
            LightDrive::Progress,
        ] {
            assert_eq!(LightDrive::of(d.value().as_ref()), d);
        }
    }
}
