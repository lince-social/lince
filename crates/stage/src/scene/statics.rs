//! Static colliders of a spatial world for Dynamics (Dynamics' D-31 and D-35; render's queue):
//! the World model's slabs and room proxies as oriented boxes, its model meshes as triangles under
//! a pose, its terrain tiles as height grids. Cards collide with them; they never move.
//!
//! One [`StaticSet`] per pair of a Dynamics world (a workspace a spatial view shows) and a World.
//! It sends everything once when the pair is made, then, when the World's owner replaces its
//! colliders (a new `Colliders.version`), only what changed, never per frame: what appears or
//! changes goes with its shape, what goes, hides or can no longer be built with `None`.
//!
//! - **Ids are stable:** a World object's slot; a terrain tile's key in a range of its own (the high
//!   bit set), so a tile rebuilt under a new slot keeps its id.
//! - **A mesh's triangles are built once** per World mesh and shared by every instance of it (the
//!   same `Arc`s in each shape), and a shape that did not change is not sent again.
//! - **World units, the cards' frame:** the World's own coordinates, as the faces of the cards.

use lince_wire::dynamics::{DynCmd, Pose, StaticId, StaticShape, WorldId};
use lince_world::mesh::{MeshId, Meshes};
use lince_world::terrain::{GRID, STEP, tile_origin};
use lince_world::world::{Object, ObjectId, ObjectKind, World};
use std::collections::HashMap;
use std::sync::Arc;

/// Ids of terrain tiles: the high bit set, the tile's key below it.
pub const TILE_IDS: StaticId = 1 << 63;

/// The id of terrain tile `key` (keys within ±2³⁰ tiles are distinct).
pub fn tile_id(key: (i32, i32)) -> StaticId {
    TILE_IDS | (u64::from(key.0 as u32 & 0x7FFF_FFFF) << 32) | u64::from(key.1 as u32)
}

/// The id of World object `id`.
pub fn object_id(id: ObjectId) -> StaticId {
    u64::from(id.0)
}

/// What a mesh's arcs were built from: its id and its ranges in the arena (an id the arena reuses
/// for another mesh is told apart by them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct MeshKey {
    id: MeshId,
    vertices: (u32, u32),
    indices: (u32, u32),
}

/// Model-space vertices and triangles of one World mesh, shared by every instance.
type MeshArcs = (Arc<[[f32; 3]]>, Arc<[[u32; 3]]>);

/// Terrain tiles given for Dynamics (DW-16): each tile's key and its `GRID × GRID` heights.
pub type GivenTiles = Vec<((i32, i32), Arc<[f32]>)>;

/// What one sync did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncCounts {
    /// Shapes sent (new or changed).
    pub set: u32,
    /// `None` sent (gone, hidden, no longer buildable).
    pub removed: u32,
    /// Meshes and grids built (the rest were reused).
    pub built: u32,
}

/// The statics one Dynamics world holds from one World, and the shared arcs behind them.
#[derive(Debug, Default)]
pub struct StaticSet {
    sent: HashMap<StaticId, Arc<StaticShape>>,
    meshes: HashMap<MeshKey, MeshArcs>,
    heights: HashMap<MeshKey, Arc<[f32]>>,
    /// The colliders' version this set was last brought to; `None` before its first sync.
    pub version: Option<u64>,
    /// Terrain tiles for Dynamics apart from the World's drawn tiles (the 3D workstream's DW-16):
    /// `Some`, sent instead of the World's terrain objects.
    tiles: Option<GivenTiles>,
}

impl StaticSet {
    /// How many statics Dynamics holds from this set.
    pub fn len(&self) -> usize {
        self.sent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sent.is_empty()
    }

    /// Gives the arcs of World mesh `id` before a sync — model-space vertices and triangles, as
    /// [`StaticSet::sync`] would build them from the finest level, or a coarser level within its
    /// owner's error for physics (DW-16) — made on a worker by the mesh's owner (the 3D workstream's
    /// DW-15), so the sync builds none on the Stage thread. Ignored for a mesh `meshes` does not
    /// hold or a terrain tile; kept only while a shape uses it. A later seed with other arcs
    /// replaces them (the owner's physics level follows its instances' scale), so the next sync
    /// sends the shapes that use them again; the same arcs, or equal ones, keep what was sent
    /// (render's round 12: the first arcs seeded were kept for good).
    pub fn seed_mesh(
        &mut self,
        meshes: &Meshes,
        id: MeshId,
        vertices: Arc<[[f32; 3]]>,
        triangles: Arc<[[u32; 3]]>,
    ) {
        if let Some((key, m)) = mesh_key(meshes, id)
            && !m.terrain
            && !self
                .meshes
                .get(&key)
                .is_some_and(|(v, t)| same_arcs(v, &vertices) && same_arcs(t, &triangles))
        {
            self.meshes.insert(key, (vertices, triangles));
        }
    }

    /// As [`StaticSet::seed_mesh`], for terrain tile mesh `id`: its `GRID × GRID` heights (its
    /// vertices' z, row by row).
    pub fn seed_heights(&mut self, meshes: &Meshes, id: MeshId, heights: Arc<[f32]>) {
        if let Some((key, m)) = mesh_key(meshes, id)
            && m.terrain
            && heights.len() == GRID * GRID
            && !self
                .heights
                .get(&key)
                .is_some_and(|h| same_arcs(h, &heights))
        {
            self.heights.insert(key, heights);
        }
    }

    /// Gives Dynamics these terrain tiles (each tile's key and its `GRID × GRID` heights, its
    /// vertices' z row by row) from the next sync on, instead of the World's drawn tiles, which come
    /// and go with the views (the 3D workstream's DW-16: physics keeps the ground under its cards
    /// whatever the camera looks at). `None` sends the drawn tiles again.
    pub fn use_tiles(&mut self, tiles: Option<GivenTiles>) {
        self.tiles = tiles;
    }

    /// Brings Dynamics world `world` to the statics of `w`: sends what appeared or changed and
    /// `None` for what went. O(objects), plus the triangles of meshes not seen before. Call it once
    /// when the pair is made and at each new colliders' version, never per frame.
    pub fn sync(
        &mut self,
        world: WorldId,
        w: &World,
        meshes: &Meshes,
        send: &mut impl FnMut(DynCmd),
    ) -> SyncCounts {
        let mut counts = SyncCounts::default();
        let mut seen: HashMap<StaticId, ()> = HashMap::with_capacity(self.sent.len());
        let mut used_meshes: Vec<MeshKey> = Vec::new();
        let tiles = self.tiles.take();
        for (id, o) in w.objects() {
            if tiles.is_some() && matches!(o.kind, ObjectKind::Terrain { .. }) {
                continue;
            }
            let Some((sid, shape)) = self.shape_of(id, o, meshes, &mut used_meshes, &mut counts)
            else {
                continue;
            };
            self.offer(world, sid, shape, &mut seen, &mut counts, send);
        }
        for (key, heights) in tiles.iter().flatten() {
            let o = tile_origin(*key);
            let shape = StaticShape::Heights {
                origin: [o.x, o.y, o.z],
                step: STEP,
                columns: GRID as u32,
                rows: GRID as u32,
                heights: heights.clone(),
            };
            self.offer(world, tile_id(*key), shape, &mut seen, &mut counts, send);
        }
        self.tiles = tiles;
        let mut gone: Vec<StaticId> = self
            .sent
            .keys()
            .filter(|k| !seen.contains_key(k))
            .copied()
            .collect();
        gone.sort_unstable();
        for sid in gone {
            self.sent.remove(&sid);
            send(DynCmd::SetStatic {
                world,
                id: sid,
                shape: None,
            });
            counts.removed += 1;
        }
        self.meshes.retain(|k, _| used_meshes.contains(k));
        self.heights.retain(|k, _| used_meshes.contains(k));
        counts
    }

    /// Sends `shape` under `sid` unless it is the one already sent; marks `sid` seen. Only a new or
    /// changed shape is validated (an unchanged one is the very shape validated when it was sent:
    /// `same_shape` compares every scalar, a NaN never equal, and the arcs by pointer); an invalid
    /// one, or a second shape under one id, is skipped, and a skipped id the set held goes.
    fn offer(
        &mut self,
        world: WorldId,
        sid: StaticId,
        shape: StaticShape,
        seen: &mut HashMap<StaticId, ()>,
        counts: &mut SyncCounts,
        send: &mut impl FnMut(DynCmd),
    ) {
        let unchanged = self
            .sent
            .get(&sid)
            .is_some_and(|old| same_shape(old, &shape));
        if !(unchanged || shape.is_valid()) || seen.insert(sid, ()).is_some() {
            return;
        }
        if unchanged {
            return;
        }
        let shape = Arc::new(shape);
        self.sent.insert(sid, shape.clone());
        send(DynCmd::SetStatic {
            world,
            id: sid,
            shape: Some(shape),
        });
        counts.set += 1;
    }

    /// The static of one World object, if it has one: its id and shape.
    fn shape_of(
        &mut self,
        id: ObjectId,
        o: &Object,
        meshes: &Meshes,
        used: &mut Vec<MeshKey>,
        counts: &mut SyncCounts,
    ) -> Option<(StaticId, StaticShape)> {
        if o.hidden {
            return None;
        }
        let rot = [o.pose.rot.x, o.pose.rot.y, o.pose.rot.z, o.pose.rot.w];
        match o.kind {
            ObjectKind::Slab | ObjectKind::RoomProxy => {
                let centre = meshes
                    .get(o.mesh)
                    .map_or(lince_world::math::Vec3::ZERO, |m| m.bounds.centre);
                let c = o.pose.apply(centre);
                let half = o.pose.scale.abs() * 0.5;
                Some((
                    object_id(id),
                    StaticShape::Box {
                        centre: [c.x, c.y, c.z],
                        rot,
                        half: [half.x, half.y, half.z],
                    },
                ))
            }
            ObjectKind::Model => {
                let (key, mesh) = mesh_key(meshes, o.mesh)?;
                if mesh.terrain {
                    return None;
                }
                if !used.contains(&key) {
                    used.push(key);
                }
                let (vertices, triangles) = match self.meshes.get(&key) {
                    Some(arcs) => arcs.clone(),
                    None => {
                        let arcs = mesh_triangles(meshes, mesh)?;
                        counts.built += 1;
                        self.meshes.insert(key, arcs.clone());
                        arcs
                    }
                };
                let scale = o.pose.scale.abs().max_element();
                Some((
                    object_id(id),
                    StaticShape::Mesh {
                        pose: Pose {
                            pos: [o.pose.pos.x, o.pose.pos.y, o.pose.pos.z],
                            rot,
                            scale,
                        },
                        vertices,
                        triangles,
                    },
                ))
            }
            ObjectKind::Terrain { key: tile } => {
                let unit = |v: f32| (v - 1.0).abs() <= 1e-6;
                if !(unit(o.pose.scale.x)
                    && unit(o.pose.scale.y)
                    && unit(o.pose.scale.z)
                    && rot[3].abs() >= 1.0 - 1e-6)
                {
                    return None;
                }
                let (key, mesh) = mesh_key(meshes, o.mesh)?;
                if !mesh.terrain {
                    return None;
                }
                if !used.contains(&key) {
                    used.push(key);
                }
                let heights = match self.heights.get(&key) {
                    Some(h) => h.clone(),
                    None => {
                        let h = tile_heights(meshes, mesh)?;
                        counts.built += 1;
                        self.heights.insert(key, h.clone());
                        h
                    }
                };
                let p = o.pose.pos;
                Some((
                    tile_id(tile),
                    StaticShape::Heights {
                        origin: [p.x, p.y, p.z],
                        step: STEP,
                        columns: GRID as u32,
                        rows: GRID as u32,
                        heights,
                    },
                ))
            }
            ObjectKind::ShaderMesh | ObjectKind::Splats => None,
        }
    }
}

fn mesh_key(meshes: &Meshes, id: MeshId) -> Option<(MeshKey, &lince_world::mesh::Mesh)> {
    let m = meshes.get(id)?;
    let l = m.level(0);
    Some((
        MeshKey {
            id,
            vertices: (m.vertices.start, m.vertices.end),
            indices: (l.first_index, l.index_count),
        },
        m,
    ))
}

/// A mesh's finest level as model-space vertices and triangles indexing them (checked: an index
/// outside the mesh's vertices drops its triangle).
fn mesh_triangles(meshes: &Meshes, m: &lince_world::mesh::Mesh) -> Option<MeshArcs> {
    let verts = meshes
        .vertices
        .get(m.vertices.start as usize..m.vertices.end as usize)?;
    let l = m.level(0);
    let first = l.first_index as usize;
    let idx = meshes
        .indices
        .get(first..first.checked_add(l.index_count as usize)?)?;
    let base = i64::from(m.vertices.start);
    let n = verts.len() as i64;
    let local = |i: u32| -> Option<u32> {
        let v = i64::from(i) + i64::from(l.vertex_offset) - base;
        (0..n).contains(&v).then_some(v as u32)
    };
    let triangles: Vec<[u32; 3]> = idx
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|t| Some([local(t[0])?, local(t[1])?, local(t[2])?]))
        .collect();
    if triangles.is_empty() {
        return None;
    }
    let vertices: Vec<[f32; 3]> = verts.iter().map(|v| v.pos).collect();
    Some((Arc::from(vertices), Arc::from(triangles)))
}

/// A terrain tile's heights, row by row along +y, from its mesh's `GRID × GRID` vertices.
fn tile_heights(meshes: &Meshes, m: &lince_world::mesh::Mesh) -> Option<Arc<[f32]>> {
    let verts = meshes
        .vertices
        .get(m.vertices.start as usize..m.vertices.end as usize)?;
    (verts.len() == GRID * GRID)
        .then(|| verts.iter().map(|v| v.pos[2]).collect::<Vec<f32>>().into())
}

/// Whether two seeded arcs hold the same values: the same allocation, or equal element for element
/// (a NaN never equal). O(their length), once per seed, never per frame.
fn same_arcs<T: PartialEq>(a: &Arc<[T]>, b: &Arc<[T]>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

/// Whether two shapes are the same for Dynamics: equal values, the shared arcs the same ones.
fn same_shape(a: &StaticShape, b: &StaticShape) -> bool {
    match (a, b) {
        (StaticShape::Box { .. }, StaticShape::Box { .. }) => a == b,
        (
            StaticShape::Mesh {
                pose: pa,
                vertices: va,
                triangles: ta,
            },
            StaticShape::Mesh {
                pose: pb,
                vertices: vb,
                triangles: tb,
            },
        ) => pa == pb && Arc::ptr_eq(va, vb) && Arc::ptr_eq(ta, tb),
        (
            StaticShape::Heights {
                origin: oa,
                step: sa,
                columns: ca,
                rows: ra,
                heights: ha,
            },
            StaticShape::Heights {
                origin: ob,
                step: sb,
                columns: cb,
                rows: rb,
                heights: hb,
            },
        ) => oa == ob && sa == sb && ca == cb && ra == rb && Arc::ptr_eq(ha, hb),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::math::{DVec3, Quat, Vec3};
    use lince_world::mesh::MeshData;
    use lince_world::terrain::{Field, build_tile};
    use lince_world::world::Pose as WPose;

    fn object(kind: ObjectKind, pose: WPose, mesh: MeshId) -> Object {
        Object {
            kind,
            pose,
            mesh,
            material: 0,
            tint: u32::MAX,
            flags: 0,
            hidden: false,
        }
    }

    /// A slab, a room proxy, a model placed twice and a terrain tile.
    fn fixture() -> (World, Meshes, [ObjectId; 5]) {
        let mut meshes = Meshes::default();
        let mut world = World::new();
        let cube = meshes.add_unit_box();
        let tri = |p: [f32; 3]| {
            lince_world::mesh::vertex(
                Vec3::new(p[0], p[1], p[2]),
                Vec3::new(0.0, 0.0, 1.0),
                [0.0; 2],
                [1.0; 4],
            )
        };
        let model = meshes.add(&MeshData::single(
            vec![
                tri([0.0, 0.0, 0.0]),
                tri([1.0, 0.0, 0.0]),
                tri([0.0, 1.0, 0.0]),
                tri([1.0, 1.0, 1.0]),
            ],
            vec![0, 1, 2, 1, 3, 2],
        ));
        let slab = world.add(
            object(
                ObjectKind::Slab,
                WPose {
                    pos: DVec3::new(10.0, 0.0, 0.0),
                    rot: Quat::IDENTITY,
                    scale: Vec3::new(280.0, 112.0, 8.0),
                },
                cube,
            ),
            &meshes,
        );
        let proxy = world.add(
            object(
                ObjectKind::RoomProxy,
                WPose {
                    pos: DVec3::new(0.0, 0.0, -1.0),
                    rot: Quat::IDENTITY,
                    scale: Vec3::new(1000.0, 1000.0, 2.0),
                },
                cube,
            ),
            &meshes,
        );
        let a = world.add(
            object(
                ObjectKind::Model,
                WPose {
                    pos: DVec3::new(100.0, 0.0, 0.0),
                    rot: Quat::IDENTITY,
                    scale: Vec3::new(2.0, 3.0, 1.0),
                },
                model,
            ),
            &meshes,
        );
        let b = world.add(
            object(
                ObjectKind::Model,
                WPose {
                    pos: DVec3::new(-100.0, 0.0, 0.0),
                    rot: Quat::IDENTITY,
                    scale: Vec3::new(1.0, 1.0, 1.0),
                },
                model,
            ),
            &meshes,
        );
        let mut terrain = lince_world::terrain::Terrain::new(Field::default(), 0);
        let tile = terrain.insert(
            build_tile(&Field::default(), (2, -3)),
            &mut world,
            &mut meshes,
            0.0,
        );
        (world, meshes, [slab, proxy, a, b, tile])
    }

    /// What a sync sent: (id, shape or `None`) in order.
    type Sent = Vec<(StaticId, Option<Arc<StaticShape>>)>;

    fn sync(set: &mut StaticSet, w: &World, m: &Meshes) -> (SyncCounts, Sent) {
        let mut cmds = Vec::new();
        let counts = set.sync(7, w, m, &mut |c| {
            if let DynCmd::SetStatic { world, id, shape } = c {
                assert_eq!(world, 7);
                cmds.push((id, shape));
            }
        });
        (counts, cmds)
    }

    #[test]
    fn every_static_goes_once_then_only_what_changed() {
        let (mut world, meshes, [slab, proxy, a, b, tile]) = fixture();
        let mut set = StaticSet::default();
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!((counts.set, counts.removed), (5, 0), "{cmds:?}");
        assert_eq!(counts.built, 2);
        let get = |id: StaticId| {
            cmds.iter()
                .find(|(i, _)| *i == id)
                .and_then(|(_, s)| s.clone())
                .expect("sent")
        };
        let StaticShape::Box { centre, half, .. } = *get(object_id(slab)) else {
            panic!("a box")
        };
        assert_eq!((centre, half), ([10.0, 0.0, 0.0], [140.0, 56.0, 4.0]));
        assert!(matches!(*get(object_id(proxy)), StaticShape::Box { .. }));
        let (
            StaticShape::Mesh {
                pose: pa,
                vertices: va,
                triangles: ta,
            },
            StaticShape::Mesh {
                vertices: vb,
                triangles: tb,
                ..
            },
        ) = (&*get(object_id(a)), &*get(object_id(b)))
        else {
            panic!("meshes")
        };
        assert!(
            Arc::ptr_eq(va, vb) && Arc::ptr_eq(ta, tb),
            "each mesh built and sent once"
        );
        assert_eq!(
            (pa.scale, ta.len(), va.len()),
            (3.0, 2, 4),
            "uniform scale: the pose's largest"
        );
        let StaticShape::Heights {
            origin,
            step,
            columns,
            rows,
            ref heights,
        } = *get(tile_id((2, -3)))
        else {
            panic!("a grid")
        };
        assert_eq!(
            (origin, step, columns, rows, heights.len()),
            ([1024.0, -1536.0, 0.0], STEP, 65, 65, 65 * 65)
        );
        assert!(
            !cmds.iter().any(|(id, _)| *id == object_id(tile)),
            "a tile's id is its key's, not its slot's"
        );
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.set, counts.removed, counts.built),
            (0, 0, 0),
            "{cmds:?}"
        );
        world.set_pose(
            b,
            WPose {
                pos: DVec3::new(-50.0, 0.0, 0.0),
                rot: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
            &meshes,
        );
        let mut hidden = *world.get(slab).unwrap();
        hidden.hidden = true;
        world.update(slab, hidden, &meshes);
        world.remove(proxy, 1);
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.set, counts.removed, counts.built),
            (1, 2, 0),
            "{cmds:?}"
        );
        assert!(
            cmds.contains(&(object_id(slab), None)) && cmds.contains(&(object_id(proxy), None))
        );
        let moved = cmds
            .iter()
            .find(|(id, _)| *id == object_id(b))
            .and_then(|(_, s)| s.clone())
            .expect("the moved model");
        let StaticShape::Mesh {
            pose, ref vertices, ..
        } = *moved
        else {
            panic!("a mesh")
        };
        assert_eq!(pose.pos, [-50.0, 0.0, 0.0]);
        assert!(
            Arc::ptr_eq(vertices, va),
            "the same triangles, not built again"
        );
        assert_eq!(set.len(), 3);
    }

    /// DW-15 (the 3D workstream's, agreed with render): arcs made on a worker and seeded before the
    /// sync give the same shapes as the sync's own build, shape for shape — vertices, triangles with
    /// their local indices (one naming a vertex past the mesh dropped by both), heights — and are
    /// the ones sent: the sync builds nothing.
    #[test]
    fn seeded_arcs_give_the_same_shapes_and_are_the_ones_sent() {
        use lince_world::mesh::LevelData;
        use lince_world::terrain::{Effect, Preset};
        let mut meshes = Meshes::default();
        let mut world = World::new();
        meshes.add_unit_box();
        let v = |p: [f32; 3]| {
            lince_world::mesh::vertex(
                Vec3::new(p[0], p[1], p[2]),
                Vec3::new(0.0, 0.0, 1.0),
                [0.0; 2],
                [1.0; 4],
            )
        };
        let data = MeshData {
            vertices: vec![
                v([0.0, 0.0, 0.0]),
                v([1.0, 0.0, 0.0]),
                v([0.0, 1.0, 0.0]),
                v([1.0, 1.0, 1.0]),
            ],
            indices: vec![0, 1, 2, 1, 3, 2, 2, 3, 9, 0, 1, 3],
            levels: vec![
                LevelData {
                    indices: (0, 9),
                    first_vertex: 0,
                    error: 0.0,
                },
                LevelData {
                    indices: (9, 3),
                    first_vertex: 0,
                    error: 1.0,
                },
            ],
        };
        let mesh = meshes.add(&data);
        world.add(
            object(
                ObjectKind::Model,
                WPose {
                    pos: DVec3::new(5.0, 0.0, 0.0),
                    rot: Quat::IDENTITY,
                    scale: Vec3::new(2.0, 2.0, 2.0),
                },
                mesh,
            ),
            &meshes,
        );
        let field = Field {
            effects: vec![Effect::preset(
                Preset::Hill,
                [1100.0, -1300.0],
                120.0,
                [400.0, 400.0],
            )],
        };
        let tile = build_tile(&field, (2, -3));
        let heights = tile.heights.clone();
        let mut terrain = lince_world::terrain::Terrain::new(field, 0);
        let tile_obj = terrain.insert(tile, &mut world, &mut meshes, 0.0);
        let tile_mesh = world.get(tile_obj).expect("tile").mesh;
        let (plain_counts, plain) = sync(&mut StaticSet::default(), &world, &meshes);
        assert_eq!(plain_counts.built, 2);
        let (vertices, triangles) = data
            .collision_arcs(lince_world::mesh::PHYSICS_ERROR_M)
            .expect("triangles");
        let mut set = StaticSet::default();
        set.seed_mesh(&meshes, tile_mesh, vertices.clone(), triangles.clone());
        set.seed_heights(&meshes, mesh, heights.clone());
        set.seed_heights(&meshes, tile_mesh, Arc::from(vec![0.0f32; 10]));
        set.seed_mesh(&meshes, mesh, vertices.clone(), triangles.clone());
        set.seed_heights(&meshes, tile_mesh, heights.clone());
        let (counts, seeded) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.built, counts.set),
            (0, plain_counts.set),
            "nothing built on the Stage thread"
        );
        assert_eq!(seeded.len(), plain.len());
        for ((ia, sa), (ib, sb)) in seeded.iter().zip(&plain) {
            let (Some(sa), Some(sb)) = (sa, sb) else {
                panic!("shapes: {sa:?} {sb:?}")
            };
            assert_eq!((ia, &**sa), (ib, &**sb), "the same shape, value for value");
            match &**sa {
                StaticShape::Mesh {
                    vertices: va,
                    triangles: ta,
                    ..
                } => {
                    assert!(
                        Arc::ptr_eq(va, &vertices) && Arc::ptr_eq(ta, &triangles),
                        "the seeded arcs are sent"
                    );
                    assert_eq!(
                        &ta[..],
                        &[[0, 1, 2], [1, 3, 2]],
                        "the triangle past the mesh dropped, as the sync drops it"
                    );
                }
                StaticShape::Heights { heights: h, .. } => {
                    assert!(Arc::ptr_eq(h, &heights), "the seeded heights are sent")
                }
                other => panic!("{other:?}"),
            }
        }
        let (counts, again) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.set, counts.removed, counts.built),
            (0, 0, 0),
            "{again:?}"
        );
        let mut moved = *world
            .objects()
            .find(|(_, o)| o.kind == ObjectKind::Model)
            .map(|(_, o)| o)
            .expect("model");
        let id = world
            .objects()
            .find(|(_, o)| o.kind == ObjectKind::Model)
            .map(|(i, _)| i)
            .expect("model");
        moved.pose.pos.x = f64::NAN;
        world.update(id, moved, &meshes);
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!((counts.set, counts.removed), (0, 1), "{cmds:?}");
        assert!(cmds.contains(&(object_id(id), None)));
    }

    /// A mesh seeded again with other arcs (its owner's physics level moved with its instances'
    /// scale) sends its instances' shapes again with them; equal arcs in a new allocation send
    /// nothing (render's round 12: the first arcs seeded were kept for good).
    #[test]
    fn a_mesh_seeded_again_with_other_arcs_sends_them_and_equal_arcs_send_nothing() {
        let (world, meshes, [_, _, a, b, _]) = fixture();
        let mesh = world.get(a).expect("model").mesh;
        let fine: MeshArcs = (
            Arc::from(vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 1.0],
            ]),
            Arc::from(vec![[0, 1, 2], [1, 3, 2]]),
        );
        let coarse: MeshArcs = (
            Arc::from(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 1.0]]),
            Arc::from(vec![[0, 1, 2]]),
        );
        let mut set = StaticSet::default();
        set.seed_mesh(&meshes, mesh, fine.0.clone(), fine.1.clone());
        let (counts, _) = sync(&mut set, &world, &meshes);
        assert_eq!(
            counts.built, 1,
            "only the tile's grid built: the mesh was seeded"
        );
        set.seed_mesh(&meshes, mesh, coarse.0.clone(), coarse.1.clone());
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.set, counts.removed, counts.built),
            (2, 0, 0),
            "{cmds:?}"
        );
        for id in [a, b] {
            let shape = cmds
                .iter()
                .find(|(i, _)| *i == object_id(id))
                .and_then(|(_, s)| s.clone())
                .expect("sent again");
            let StaticShape::Mesh {
                ref vertices,
                ref triangles,
                ..
            } = *shape
            else {
                panic!("a mesh")
            };
            assert!(
                Arc::ptr_eq(vertices, &coarse.0) && Arc::ptr_eq(triangles, &coarse.1),
                "the new arcs"
            );
        }
        set.seed_mesh(
            &meshes,
            mesh,
            Arc::from(coarse.0.to_vec()),
            Arc::from(coarse.1.to_vec()),
        );
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.set, counts.removed, counts.built),
            (0, 0, 0),
            "{cmds:?}"
        );
    }

    /// DW-16 (the 3D workstream's, agreed with render): tiles given to the set stand for the
    /// World's drawn tiles — at the drawn tile's origin, sent again when their heights change, gone
    /// when dropped from the list — and `None` brings the drawn tiles back.
    #[test]
    fn given_tiles_stand_for_the_drawn_ones() {
        let (world, meshes, [.., tile]) = fixture();
        let drawn = world.get(tile).expect("drawn tile").pose.pos;
        let flat = |h: f32| -> Arc<[f32]> { Arc::from(vec![h; GRID * GRID]) };
        let mut set = StaticSet::default();
        let (_, first) = sync(&mut set, &world, &meshes);
        assert!(first.iter().any(|(id, _)| *id == tile_id((2, -3))));
        let (a, b) = (flat(3.0), flat(7.0));
        set.use_tiles(Some(vec![((2, -3), a.clone()), ((5, 5), b.clone())]));
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!((counts.set, counts.removed), (2, 0), "{cmds:?}");
        let get = |id: StaticId| {
            cmds.iter()
                .find(|(i, _)| *i == id)
                .and_then(|(_, s)| s.clone())
                .expect("sent")
        };
        let StaticShape::Heights {
            origin,
            ref heights,
            ..
        } = *get(tile_id((2, -3)))
        else {
            panic!("a grid")
        };
        assert_eq!(
            origin,
            [drawn.x, drawn.y, drawn.z],
            "the given tile lies where the drawn tile lies"
        );
        assert!(Arc::ptr_eq(heights, &a));
        assert_eq!(sync(&mut set, &world, &meshes).0.set, 0);
        set.use_tiles(Some(vec![((2, -3), flat(4.0)), ((5, 5), b.clone())]));
        assert_eq!(sync(&mut set, &world, &meshes).0.set, 1);
        set.use_tiles(Some(vec![((2, -3), flat(4.0))]));
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!(
            (counts.set, counts.removed),
            (1, 1),
            "a new Arc, and (5, 5) gone: {cmds:?}"
        );
        assert!(cmds.contains(&(tile_id((5, 5)), None)));
        set.use_tiles(Some(vec![((2, -3), Arc::from(vec![0.0f32; 10]))]));
        assert_eq!(sync(&mut set, &world, &meshes).0.removed, 1);
        set.use_tiles(None);
        let (counts, cmds) = sync(&mut set, &world, &meshes);
        assert_eq!(counts.set, 1, "{cmds:?}");
        let StaticShape::Heights { origin, .. } = *cmds
            .iter()
            .find(|(i, _)| *i == tile_id((2, -3)))
            .and_then(|(_, s)| s.clone())
            .expect("drawn tile")
        else {
            panic!("a grid")
        };
        assert_eq!(origin, [drawn.x, drawn.y, drawn.z]);
    }

    #[test]
    fn tile_ids_are_distinct_and_apart_from_object_ids() {
        let keys = [
            (0, 0),
            (1, 0),
            (0, 1),
            (-1, 0),
            (0, -1),
            (-1, -1),
            (1 << 29, -(1 << 29)),
        ];
        let ids: Vec<StaticId> = keys.iter().map(|&k| tile_id(k)).collect();
        for (i, a) in ids.iter().enumerate() {
            assert!(a & TILE_IDS != 0 && object_id(ObjectId(u32::MAX)) & TILE_IDS == 0);
            assert!(ids[i + 1..].iter().all(|b| b != a), "{keys:?} → {ids:?}");
        }
    }
}
