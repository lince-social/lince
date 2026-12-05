//! The H2 workload on a Stage (`04d` §2, P4 of `04d` §7): the World workstream's H2 scene as the
//! world of a spatial view, its 30 slabs as faces (placements whose fronts are the slabs' fronts),
//! and its scripted fly-through.

use crate::host::Host;
use crate::scene::types::premul_rgba8;
use crate::shell::placements::{Authority, Pose};
use crate::stage::Stage;
use lince_world::camera::Camera;
use lince_world::fixture::{FlyPath, H2Options, h2};
use lince_world::math::{DVec3, Vec3};

/// What [`build`] made.
#[derive(Debug)]
pub struct H2Stage {
    pub view: u32,
    pub world: usize,
    pub faces: Vec<lince_wire::ItemId>,
    pub path: FlyPath,
    /// For each face: its centre and the direction it faces.
    pub fronts: Vec<(DVec3, Vec3)>,
    /// For each face: its colour (its slab's tint), sRGB.
    pub colours: Vec<[u8; 3]>,
}

/// Field of view of the H2 camera (vertical, radians).
pub const FOV_Y: f32 = 1.05;

/// Builds the H2 scene on output `output`: a workspace whose view is spatial, the world, the
/// faces. The camera starts at the fly path's first key; nothing moves until [`Stage::fly`].
pub fn build<H: Host>(stage: &mut Stage<H>, output: usize, opts: &H2Options) -> H2Stage {
    let scene = h2(opts);
    let ws = stage.add_workspace();
    let view = stage.add_view(output, ws);
    let desc = &stage.output_descs()[output];
    let aspect = desc.width as f32 / desc.height.max(1) as f32;
    let mut faces = Vec::new();
    let mut fronts = Vec::new();
    let mut colours = Vec::new();
    for &id in &scene.slabs {
        let Some(obj) = scene.world.get(id) else {
            continue;
        };
        let p = obj.pose;
        let out = p.rot.rotate(Vec3::Z);
        let c = DVec3::new(
            p.pos.x + (out.x * p.scale.z * 0.5) as f64,
            p.pos.y + (out.y * p.scale.z * 0.5) as f64,
            p.pos.z + (out.z * p.scale.z * 0.5) as f64,
        );
        let pose = Pose {
            pos: [c.x, c.y, c.z],
            rot: [p.rot.x, p.rot.y, p.rot.z, p.rot.w],
            scale: 1.0,
        };
        let rgb = [
            (obj.tint & 255) as u8,
            ((obj.tint >> 8) & 255) as u8,
            ((obj.tint >> 16) & 255) as u8,
        ];
        if let Some(item) = stage.add_item(
            ws,
            pose,
            [p.scale.x * 0.5, p.scale.y * 0.5, 0.0],
            premul_rgba8(rgb[0], rgb[1], rgb[2], 255),
            Authority::Authored,
        ) {
            faces.push(item);
            fronts.push((c, out));
            colours.push(rgb);
        }
    }
    let path = scene.path.clone();
    let camera = path.camera(0.0, FOV_Y, aspect);
    let mut statics = crate::scene::statics::StaticSet::default();
    for (asset, inst) in &scene.models {
        let scale = inst
            .objects
            .iter()
            .filter_map(|&o| scene.world.get(o))
            .map(|o| o.pose.scale.abs().max_element())
            .fold(0.0f32, f32::max);
        for (m, &id) in asset.meshes.iter().zip(&inst.meshes) {
            if let Some((vertices, triangles)) = m.collision_for(scale.max(f32::MIN_POSITIVE)) {
                statics.seed_mesh(&scene.meshes, id, vertices, triangles);
            }
        }
    }
    let world = stage.add_world(scene.world, scene.meshes);
    stage.add_splats(world, scene.cloud, scene.cloud_object);
    if let Some(w) = stage.spatial.worlds.get_mut(world) {
        w.statics.push((ws, statics));
    }
    stage.set_colliders(world, std::sync::Arc::new(scene.colliders));
    stage.set_spatial(view, world, camera);
    H2Stage {
        view,
        world,
        faces,
        path,
        fronts,
        colours,
    }
}

/// Adds `n` occurrences of Workspace stage 019's definition (`lince_world::population::rock`) to
/// world `world` as one instance table: the fixture's jittered grid, four times its size, centred
/// on the scene's origin, so the fly-through crosses it. Its draw product enters the arena once;
/// no placement, Stage row or object record is made per occurrence. The table, or none when the
/// world is missing.
pub fn add_population<H: Host>(
    stage: &mut Stage<H>,
    world: usize,
    n: usize,
) -> Option<lince_world::instances::TableId> {
    use lince_world::population::{occurrences, rock};
    let scene = stage.spatial.worlds.get_mut(world)?;
    let mesh = scene.meshes.add(&rock(1));
    let material = scene
        .world
        .add_material(lince_world::world::Material::lit([0.62, 0.58, 0.52], 0.8));
    let mut field = occurrences(n, 0x0019);
    let side = (n as f64).sqrt().ceil() * 12.0;
    for o in &mut field {
        o.pose.pos = DVec3::new(
            (o.pose.pos.x - side * 0.5) * 4.0,
            (o.pose.pos.y - side * 0.5) * 4.0,
            o.pose.pos.z * 4.0,
        );
        o.pose.scale *= 4.0;
    }
    Some(
        scene
            .world
            .add_instances(mesh, material, field, &scene.meshes),
    )
}

/// A camera `distance` units in front of a face, looking at it.
pub fn facing(front: (DVec3, Vec3), distance: f64, aspect: f32) -> Camera {
    let (c, out) = front;
    let pos = DVec3::new(
        c.x + out.x as f64 * distance,
        c.y + out.y as f64 * distance,
        c.z + out.z as f64 * distance,
    );
    let yaw = (-out.x).atan2(out.y);
    Camera::from_yaw_pitch(pos, yaw, 0.0, FOV_Y, 0.5, aspect)
}
