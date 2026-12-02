//! Immutable mesh, skeleton and clips shared by every animated portrait.
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use gltf::animation::{Interpolation, util::ReadOutputs};
use std::collections::HashMap;

const GLB: &[u8] = include_bytes!("../../../../../institute/assets/characters/fiote/fiote.glb");

#[derive(Clone, Copy, Default)]
pub(super) struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}
impl Pose {
    pub fn mix(self, other: Self, t: f32) -> Self {
        Self {
            position: self.position.lerp(other.position, t),
            rotation: self.rotation.slerp(other.rotation, t),
            scale: self.scale.lerp(other.scale, t),
        }
    }
    pub fn matrix(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.position)
    }
}
enum Keys {
    Position(Vec<Vec3>),
    Rotation(Vec<Quat>),
    Scale(Vec<Vec3>),
}
struct Channel {
    node: usize,
    times: Vec<f32>,
    smooth: bool,
    keys: Keys,
}
struct Clip {
    duration: f32,
    channels: Vec<Channel>,
}

pub(super) struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}
pub(super) enum Role {
    Fur,
    Light,
    Detail,
    Motion(usize),
}
pub(super) struct Part {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub role: Role,
    pub textured: bool,
    pub double_sided: bool,
}

pub(super) struct Model {
    bind: Vec<Pose>,
    order: Vec<(usize, Option<usize>)>,
    joints: Vec<(usize, Mat4)>,
    clips: HashMap<String, Clip>,
    pub parts: Vec<Part>,
    pub texture: image::RgbaImage,
}
impl Model {
    pub fn load() -> Result<Self, String> {
        let asset = gltf::Gltf::from_slice(GLB).map_err(|e| e.to_string())?;
        let bin = asset.blob.as_deref().ok_or("Missing Fiote mesh buffer")?;
        let buffer = |b: gltf::Buffer<'_>| (b.index() == 0).then_some(bin);
        let mut bind = Vec::new();
        let mut names = HashMap::new();
        for node in asset.nodes() {
            let (translation, rotation, scale) = node.transform().decomposed();
            bind.push(Pose {
                position: translation.into(),
                rotation: Quat::from_array(rotation),
                scale: scale.into(),
            });
            names.insert(node.name().unwrap_or(""), node.index());
        }
        let scene = asset
            .default_scene()
            .or_else(|| asset.scenes().next())
            .ok_or("Missing Fiote scene")?;
        let mut pending: Vec<_> = scene.nodes().map(|node| (node, None)).collect();
        let mut order = Vec::new();
        while let Some((node, parent)) = pending.pop() {
            order.push((node.index(), parent));
            pending.extend(node.children().map(|c| (c, Some(node.index()))));
        }
        let skin = asset.skins().next().ok_or("Missing Fiote skeleton")?;
        let inverse = skin
            .reader(buffer)
            .read_inverse_bind_matrices()
            .ok_or("Missing Fiote bind pose")?;
        let joints = skin
            .joints()
            .zip(inverse)
            .map(|(j, m)| (j.index(), Mat4::from_cols_array_2d(&m)))
            .collect();
        let mut parts = Vec::new();
        for primitive in asset.meshes().flat_map(|m| m.primitives()) {
            let r = primitive.reader(buffer);
            let positions = r.read_positions().ok_or("Missing Fiote vertices")?;
            let normals = r.read_normals().ok_or("Missing Fiote normals")?;
            let uvs = r
                .read_tex_coords(0)
                .ok_or("Missing Fiote UV coordinates")?
                .into_f32();
            let bones = r
                .read_joints(0)
                .ok_or("Missing Fiote vertex joints")?
                .into_u16();
            let weights = r
                .read_weights(0)
                .ok_or("Missing Fiote vertex weights")?
                .into_f32();
            let indices = r
                .read_indices()
                .ok_or("Missing Fiote triangle indices")?
                .into_u32()
                .collect();
            let vertices = positions
                .zip(normals)
                .zip(uvs)
                .zip(bones)
                .zip(weights)
                .map(|((((p, n), uv), joints), weights)| Vertex {
                    position: p.into(),
                    normal: n.into(),
                    uv: uv.into(),
                    joints,
                    weights,
                })
                .collect();
            let mat = primitive.material();
            let role = match mat.name().unwrap_or("") {
                "Silver grey coat" => Role::Fur,
                "Black ear tufts and tail tip" => Role::Detail,
                name if name.starts_with("Motion:") => {
                    Role::Motion(*names.get(&name[7..]).ok_or("Unknown Fiote marking joint")?)
                }
                _ => Role::Light,
            };
            parts.push(Part {
                vertices,
                indices,
                role,
                textured: mat.pbr_metallic_roughness().base_color_texture().is_some(),
                double_sided: mat.double_sided(),
            });
        }
        let picture = asset.images().next().ok_or("Missing Fiote coat texture")?;
        let gltf::image::Source::View { view, .. } = picture.source() else {
            return Err("Expected embedded Fiote coat texture".into());
        };
        let texture = image::load_from_memory(
            bin.get(view.offset()..view.offset() + view.length())
                .ok_or("Invalid Fiote texture bounds")?,
        )
        .map_err(|e| e.to_string())?
        .into_rgba8();
        let mut clips = HashMap::new();
        for animation in asset.animations() {
            let mut channels = Vec::new();
            let mut duration = 0f32;
            for ch in animation.channels() {
                let r = ch.reader(buffer);
                let times: Vec<_> = r.read_inputs().ok_or("Missing Fiote key times")?.collect();
                duration = duration.max(*times.last().ok_or("Empty Fiote channel")?);
                let keys = match r.read_outputs().ok_or("Missing Fiote key values")? {
                    ReadOutputs::Translations(v) => Keys::Position(v.map(Vec3::from).collect()),
                    ReadOutputs::Scales(v) => Keys::Scale(v.map(Vec3::from).collect()),
                    ReadOutputs::Rotations(v) => {
                        Keys::Rotation(v.into_f32().map(Quat::from_array).collect())
                    }
                    _ => continue,
                };
                let smooth = match ch.sampler().interpolation() {
                    Interpolation::Step => false,
                    Interpolation::Linear => true,
                    _ => return Err("Unsupported Fiote animation interpolation".into()),
                };
                channels.push(Channel {
                    node: ch.target().node().index(),
                    times,
                    smooth,
                    keys,
                });
            }
            clips.insert(
                animation.name().unwrap_or("").to_owned(),
                Clip { duration, channels },
            );
        }
        for a in lince_fiote_castle::character::behavior::Activity::ALL {
            if !clips.contains_key(a.clip()) {
                return Err(format!("Missing Fiote clip {}", a.clip()));
            }
        }
        Ok(Self {
            bind,
            order,
            joints,
            clips,
            parts,
            texture,
        })
    }
    pub fn duration(&self, name: &str) -> f32 {
        self.clips[name].duration
    }
    pub fn sample(&self, name: &str, time: f32, out: &mut Vec<Pose>) {
        out.clone_from(&self.bind);
        for c in &self.clips[name].channels {
            let high = c.times.partition_point(|t| *t <= time);
            let a = high.saturating_sub(1);
            let b = high.min(c.times.len() - 1);
            let t = if c.smooth && a != b {
                ((time - c.times[a]) / (c.times[b] - c.times[a])).clamp(0., 1.)
            } else {
                0.
            };
            let pose = &mut out[c.node];
            match &c.keys {
                Keys::Position(v) => pose.position = v[a].lerp(v[b], t),
                Keys::Scale(v) => pose.scale = v[a].lerp(v[b], t),
                Keys::Rotation(v) => pose.rotation = v[a].slerp(v[b], t),
            }
        }
    }
    pub fn matrices(
        &self,
        poses: &[Pose],
        root: Mat4,
        world: &mut Vec<Mat4>,
        skin: &mut Vec<Mat4>,
    ) {
        world.resize(poses.len(), Mat4::IDENTITY);
        for &(i, p) in &self.order {
            world[i] = p.map_or(root, |idx| world[idx]) * poses[i].matrix();
        }
        skin.clear();
        skin.extend(
            self.joints
                .iter()
                .map(|(joint, inverse)| world[*joint] * *inverse),
        );
    }
}
pub(super) fn color(bytes: [u8; 4]) -> Vec4 {
    Vec4::from_array(bytes.map(|v| v as f32 / 255.))
}
