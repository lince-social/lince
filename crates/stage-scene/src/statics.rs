use lince_wire::dynamics::{DynCmd, Pose, StaticId, StaticShape, WorldId};
use lince_world::mesh::{MeshId, Meshes};
use lince_world::terrain::{GRID, STEP, tile_origin};
use lince_world::world::{Object, ObjectId, ObjectKind, World};
use std::collections::HashMap;
use std::sync::Arc;

pub const TILE_IDS: StaticId = 1 << 63;

pub fn tile_id(key: (i32, i32)) -> StaticId {
    TILE_IDS | (u64::from(key.0 as u32 & 0x7FFF_FFFF) << 32) | u64::from(key.1 as u32)
}

pub fn object_id(id: ObjectId) -> StaticId {
    u64::from(id.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct MeshKey {
    id: MeshId,
    vertices: (u32, u32),
    indices: (u32, u32),
}

type MeshArcs = (Arc<[[f32; 3]]>, Arc<[[u32; 3]]>);

pub type GivenTiles = Vec<((i32, i32), Arc<[f32]>)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncCounts {
    pub set: u32,
    pub removed: u32,
    pub built: u32,
}

#[derive(Debug, Default)]
pub struct StaticSet {
    sent: HashMap<StaticId, Arc<StaticShape>>,
    meshes: HashMap<MeshKey, MeshArcs>,
    heights: HashMap<MeshKey, Arc<[f32]>>,
    pub version: Option<u64>,
    tiles: Option<GivenTiles>,
}

impl StaticSet {
    pub fn len(&self) -> usize {
        self.sent.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sent.is_empty()
    }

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

    pub fn use_tiles(&mut self, tiles: Option<GivenTiles>) {
        self.tiles = tiles;
    }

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

fn tile_heights(meshes: &Meshes, m: &lince_world::mesh::Mesh) -> Option<Arc<[f32]>> {
    let verts = meshes
        .vertices
        .get(m.vertices.start as usize..m.vertices.end as usize)?;
    (verts.len() == GRID * GRID)
        .then(|| verts.iter().map(|v| v.pos[2]).collect::<Vec<f32>>().into())
}

fn same_arcs<T: PartialEq>(a: &Arc<[T]>, b: &Arc<[T]>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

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
