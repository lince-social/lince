use super::*;
use crate::camera::Camera;
use crate::gpu::INSTANCE_LIST_CAPACITY;
use crate::math::{Quat, Rng};
use crate::mesh::{LevelData, MeshData, unit_box};
use crate::world::{Material, Object, ObjectKind, Table};
use std::collections::BTreeSet;

/// The unit box with four levels (errors 0, 2, 8 and 32 units), uploaded.
fn lod_box(meshes: &mut Meshes) -> MeshId {
    let b = unit_box();
    let n = b.indices.len() as u32;
    let mut indices = Vec::new();
    let mut levels = Vec::new();
    for (count, error) in [(n, 0.0), (24, 2.0), (12, 8.0), (6, 32.0)] {
        levels.push(LevelData {
            indices: (indices.len() as u32, count),
            first_vertex: 0,
            error,
        });
        indices.extend_from_slice(&b.indices[..count as usize]);
    }
    let id = meshes.add(&MeshData {
        vertices: b.vertices,
        indices,
        levels,
    });
    let _ = meshes.take_uploads(usize::MAX);
    id
}

fn scattered(n: usize, seed: u64) -> Vec<Instance> {
    let mut rng = Rng::new(seed);
    (0..n)
        .map(|_| {
            Instance::at(Pose {
                pos: DVec3::new(
                    rng.range(-5000.0, 5000.0) as f64 + 1.0e6,
                    rng.range(-5000.0, 5000.0) as f64,
                    rng.range(0.0, 300.0) as f64,
                ),
                rot: rng.quat(),
                scale: Vec3::splat(rng.range(5.0, 30.0)),
            })
        })
        .collect()
}

fn camera() -> Camera {
    Camera::from_yaw_pitch(
        DVec3::new(1.0e6, 3000.0, 400.0),
        0.3,
        -0.12,
        1.0,
        0.5,
        16.0 / 9.0,
    )
}

fn setup(n: usize) -> (World, Meshes, MeshId, u16, TableId) {
    let mut meshes = Meshes::default();
    let mesh = lod_box(&mut meshes);
    let mut world = World::new();
    let material = world.add_material(Material::lit([0.6, 0.5, 0.4], 0.6));
    let table = world.add_instances(mesh, material, scattered(n, 7), &meshes);
    (world, meshes, mesh, material, table)
}

#[test]
fn culling_over_the_hierarchy_keeps_the_occurrences_a_sphere_test_keeps() {
    let (world, meshes, _, _, table) = setup(4000);
    let cam = camera();
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    let shown: BTreeSet<u32> = out.rows.iter().copied().collect();
    assert_eq!(shown.len(), out.rows.len(), "each occurrence once");
    let f = cam.frustum();
    let t = world.instances().get(table).unwrap();
    let mesh = meshes.get(t.mesh()).unwrap();
    let (mut exact, mut loose) = (0, 0);
    for i in 0..t.len() as u32 {
        let inst = t.instance(i).unwrap();
        let c = (inst.pose.apply(mesh.bounds.centre) - cam.pos).as_vec3();
        let r = mesh.bounds.radius * inst.pose.scale.abs().max_element();
        let row = world.instances().row_of(table, i).unwrap();
        if f.sphere(c, r) {
            exact += 1;
            assert!(shown.contains(&row), "occurrence {i} touches the frustum");
        }
        if f.sphere(c, r + 1.0) {
            loose += 1;
        } else {
            assert!(!shown.contains(&row), "occurrence {i} is outside");
        }
    }
    assert!(out.visible as usize >= exact && out.visible as usize <= loose);
    assert!(
        out.visible > 50 && (out.visible as usize) < t.len(),
        "{}",
        out.visible
    );
    // The hierarchy skipped most of the population without testing its spheres.
    assert!((out.tested as usize) < t.len(), "{} tested", out.tested);
}

#[test]
fn each_view_draws_one_indirect_draw_per_mesh_and_level() {
    let (world, meshes, mesh, _, _) = setup(4000);
    let cam = camera();
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    let (mut list, mut cmds) = (Vec::new(), Vec::new());
    for (tier, &expected) in out.triangles.iter().enumerate() {
        let done = out.commands(
            tier,
            &meshes,
            u32::MAX,
            INSTANCE_LIST_CAPACITY,
            &mut list,
            &mut cmds,
        );
        let m = meshes.get(mesh).unwrap();
        assert!(cmds.len() <= m.n_levels as usize, "{} draws", cmds.len());
        assert_eq!(done.draws as usize, cmds.len());
        assert_eq!(done.drawn, out.visible);
        assert_eq!(done.dropped, 0);
        assert_eq!(list.len(), out.visible as usize);
        let mut seen = BTreeSet::new();
        for c in &cmds {
            assert!(c.first_instance >= INSTANCED);
            let first = (c.first_instance - INSTANCED) as usize;
            let level = (0..m.n_levels as usize)
                .find(|&l| {
                    m.level(l).first_index == c.first_index
                        && m.level(l).index_count == c.index_count
                })
                .expect("a level of the mesh");
            assert!(seen.insert(level), "one draw per level");
            assert_eq!(
                cmds.iter().map(|c| c.instance_count).sum::<u32>(),
                out.visible
            );
            assert!(first + c.instance_count as usize <= list.len());
        }
        let in_list: BTreeSet<u32> = list.iter().copied().collect();
        let culled: BTreeSet<u32> = out.rows.iter().copied().collect();
        assert_eq!(in_list, culled);
        let tris: u64 = cmds
            .iter()
            .map(|c| c.index_count as u64 / 3 * c.instance_count as u64)
            .sum();
        assert_eq!(tris, expected);
    }
    assert!(
        out.triangles.windows(2).all(|t| t[0] >= t[1]),
        "{:?}",
        out.triangles
    );
}

#[test]
fn occurrences_have_no_object_record_slot_or_column() {
    let (mut world, meshes, mesh, material, table) = setup(10_000);
    assert_eq!(world.len(), 0, "no object record per occurrence");
    assert!(
        world.columns.cx.is_empty(),
        "no culling column per occurrence"
    );
    assert_eq!(world.instances().occurrences(), 10_000);
    let rows = world.instances().rows();
    assert_eq!(rows.end - rows.start, 10_000);
    assert!(world.objects.len() as u32 >= rows.end);
    let before = *world
        .objects
        .get(world.instances().row_of(table, 1234).unwrap())
        .unwrap();
    // Objects added afterwards take slots below the region; when they reach it, it moves above
    // them with its rows.
    let unit = Object {
        kind: ObjectKind::Model,
        pose: Pose::IDENTITY,
        mesh,
        material,
        tint: u32::MAX,
        flags: 0,
        hidden: false,
    };
    let first_base = rows.start;
    for _ in 0..first_base + 5 {
        world.add(unit, &meshes);
    }
    let moved = world.instances().rows();
    assert!(
        moved.start > world.len() as u32,
        "the region is above every slot"
    );
    assert_ne!(moved.start, first_base);
    let after = *world
        .objects
        .get(world.instances().row_of(table, 1234).unwrap())
        .unwrap();
    assert_eq!(before, after, "rows move with the region");
}

#[test]
fn editing_one_occurrence_dirties_one_row_and_a_new_product_none() {
    let (mut world, mut meshes, mesh, _, table) = setup(5000);
    let _ = world.objects.take_dirty();
    let cam = camera();
    // Move one occurrence in front of the camera.
    let ahead = cam.pos + (cam.forward() * 200.0).as_dvec3();
    let mut inst = *world.instances().get(table).unwrap().instance(42).unwrap();
    inst.pose.pos = ahead;
    assert!(world.set_instance(table, 42, inst));
    assert_eq!(world.objects.dirty().rows(), 1, "one row");
    let row = world.instances().row_of(table, 42).unwrap();
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    assert!(
        out.rows.contains(&row),
        "the moved occurrence is found where it went"
    );
    let _ = world.objects.take_dirty();
    // A new product of the same definition (same bounds): the draws change, no row does.
    let b = unit_box();
    let new_mesh = meshes.add(&MeshData::single(b.vertices, b.indices));
    let _ = meshes.take_uploads(usize::MAX);
    let serial = world.serials.world;
    assert!(world.set_instance_mesh(table, new_mesh, &meshes));
    assert_eq!(world.objects.dirty().rows(), 0, "no row is uploaded again");
    assert!(world.serials.world > serial);
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    assert!(out.shows_mesh(new_mesh) && !out.shows_mesh(mesh));
}

#[test]
fn tables_of_one_mesh_share_its_draws() {
    let mut meshes = Meshes::default();
    let mesh = lod_box(&mut meshes);
    let mut world = World::new();
    let a = world.add_material(Material::lit([0.8, 0.2, 0.2], 0.5));
    let b = world.add_material(Material::lit([0.2, 0.2, 0.8], 0.5));
    world.add_instances(mesh, a, scattered(2000, 1), &meshes);
    world.add_instances(mesh, b, scattered(2000, 2), &meshes);
    let cam = camera();
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    assert_eq!(out.tables, 2);
    let (mut list, mut cmds) = (Vec::new(), Vec::new());
    let done = out.commands(
        0,
        &meshes,
        u32::MAX,
        INSTANCE_LIST_CAPACITY,
        &mut list,
        &mut cmds,
    );
    assert!(done.draws <= 4, "{} draws for one mesh", done.draws);
    assert_eq!(done.drawn, out.visible);
    assert_eq!(out.meshes().count(), 1);
}

#[test]
fn the_list_capacity_and_the_object_buffer_bound_the_draws() {
    let (world, meshes, _, _, table) = setup(4000);
    let cam = camera();
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    let (mut list, mut cmds) = (Vec::new(), Vec::new());
    let done = out.commands(0, &meshes, u32::MAX, 10, &mut list, &mut cmds);
    assert!(list.len() <= 10);
    assert_eq!(
        done.dropped, out.visible,
        "a mesh's draws are all or nothing"
    );
    let rows = world.instances().rows_of(table).unwrap();
    let done = out.commands(
        0,
        &meshes,
        rows.end - 1,
        INSTANCE_LIST_CAPACITY,
        &mut list,
        &mut cmds,
    );
    assert_eq!(done.drawn, 0, "rows past the object buffer are never named");
    assert!(cmds.is_empty() && list.is_empty());
}

#[test]
fn removed_tables_free_their_rows_after_the_fence() {
    let (mut world, meshes, mesh, material, table) = setup(100);
    let first = world.instances().rows_of(table).unwrap();
    assert!(world.remove_instances(table, 10));
    assert!(world.instances().get(table).is_none());
    let cam = camera();
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    assert_eq!(out.visible, 0, "a removed table is drawn no more");
    // Before its frame completed its rows are not reused.
    let early = world.add_instances(mesh, material, scattered(100, 3), &meshes);
    assert_ne!(world.instances().rows_of(early).unwrap(), first);
    world.frames_completed(10);
    let late = world.add_instances(mesh, material, scattered(100, 4), &meshes);
    assert_eq!(world.instances().rows_of(late).unwrap(), first);
}

#[test]
fn far_occurrences_take_coarser_levels() {
    let mut meshes = Meshes::default();
    let mesh = lod_box(&mut meshes);
    let mut world = World::new();
    let material = world.add_material(Material::default());
    let instances = (0..200)
        .map(|k| {
            Instance::at(Pose {
                pos: DVec3::new(0.0, -50.0 - 100.0 * k as f64, 0.0),
                rot: Quat::IDENTITY,
                scale: Vec3::splat(5.0),
            })
        })
        .collect();
    world.add_instances(mesh, material, instances, &meshes);
    let cam = Camera::from_yaw_pitch(DVec3::ZERO, 0.0, 0.0, 1.0, 0.5, 1.0);
    let mut out = InstanceCulled::default();
    cull_view(
        &world,
        &meshes,
        &cam,
        1080.0,
        &mut Scratch::default(),
        &mut out,
    );
    assert!(out.visible > 100, "{}", out.visible);
    let (mut list, mut cmds) = (Vec::new(), Vec::new());
    out.commands(
        0,
        &meshes,
        u32::MAX,
        INSTANCE_LIST_CAPACITY,
        &mut list,
        &mut cmds,
    );
    assert!(
        cmds.len() >= 2,
        "near and far take different levels: {cmds:?}"
    );
    assert!(out.triangles[4] < out.triangles[0]);
}

/// Compare a span of odd length with testing each sphere and walking each tier in leaf order.
/// The table starts at the origin and its first (zero-scale) occurrence has radius 0.001.
fn check_line(errors: &[f32], view: ListView) -> InstanceCulled {
    let mut data = unit_box();
    data.levels = errors
        .iter()
        .enumerate()
        .map(|(level, &error)| LevelData {
            indices: (0, 36 - 6 * level as u32),
            first_vertex: 0,
            error,
        })
        .collect();
    let mut meshes = Meshes::default();
    let mesh = meshes.add(&data);
    let _ = meshes.take_uploads(usize::MAX);
    let mut world = World::new();
    let material = world.add_material(Material::default());
    let line = (0..257)
        .map(|i| {
            Instance::at(Pose {
                pos: DVec3::new(i as f64, 0.0, 0.0),
                rot: Quat::IDENTITY,
                scale: Vec3::splat(if i == 0 { 0.0 } else { 1.0 }),
            })
        })
        .collect();
    let table = world.add_instances(mesh, material, line, &meshes);
    let mut out = InstanceCulled::default();
    cull(&world, &meshes, &view, &mut Scratch::default(), &mut out);

    let b = world.instances().get(table).unwrap().bvh();
    let mut rows = Vec::new();
    let mut levels = Vec::new();
    let mut triangles = [0u64; TIERS];
    let mut counts = [[0u32; MAX_LEVELS]; TIERS];
    let mut covered = 0.0;
    let d = view.detail;
    for (j, &i) in b.index.iter().enumerate() {
        let centre = Vec3::new(b.x[j], b.y[j], b.z[j]) - view.origin.as_vec3();
        let radius = b.r[j];
        if !view.frustum.sphere(centre, radius) {
            continue;
        }
        rows.push(world.instances().row_of(table, i).unwrap());
        let dist = (centre.length() - radius).max(0.0).max(d.near);
        let px = (radius * d.focal_px / (dist + radius)).min(d.focal_px);
        covered += (std::f32::consts::PI * px * px) as f64;
        let base = TOLERANCE_PX * dist / (d.focal_px * b.s[j].max(1e-6));
        let mut level = 0;
        let mut packed = 0u16;
        for (tier, scale) in d.scales.into_iter().enumerate() {
            let limit = base * (1.0 / scale.max(1e-6));
            while level + 1 < errors.len() && errors[level + 1] <= limit {
                level += 1;
            }
            counts[tier][level] += 1;
            triangles[tier] += u64::from(data.levels[level].indices.1 / 3);
            packed |= (level as u16) << (tier * 2);
        }
        levels.push(packed);
    }
    assert_eq!(out.visible as usize, rows.len());
    assert_eq!(out.rows, rows);
    assert_eq!(out.levels, levels);
    assert_eq!(out.triangles, triangles);
    assert_eq!(out.covered_px, covered);
    if rows.is_empty() {
        assert!(out.groups.is_empty());
    } else {
        assert_eq!(out.groups[0].counts, counts);
    }
    out
}

#[test]
fn a_contained_subtree_keeps_order_and_detail_without_visiting_its_children() {
    let mut view = ListView::perspective(&camera(), 1080.0);
    view.origin = DVec3::ZERO;
    view.frustum.n = 0;
    view.detail.focal_px = 4.0;
    let errors = [0.0, 2.0, 8.0, 32.0];
    let mixed = check_line(&errors, view);
    assert_eq!((mixed.nodes, mixed.tested, mixed.visible), (1, 0, 257));
    assert!(mixed.groups[0].counts[0].iter().all(|&n| n > 0));

    view.origin.x = -1024.0;
    let far = check_line(&errors, view);
    assert_eq!(far.groups[0].counts, [[0, 0, 0, 257]; TIERS]);
    check_line(&[0.0], view);
    check_line(&[0.0, 2.0, 500.0, 32.0], view);
    check_line(&[0.0, f32::NAN, 32.0], view);
}

#[test]
fn a_straddling_subtree_tests_the_edge_and_keeps_a_tangent_sphere() {
    let mut view = ListView::perspective(&camera(), 1080.0);
    view.origin = DVec3::ZERO;
    view.frustum.n = 1;
    view.detail.focal_px = 4.0;
    let errors = [0.0, 2.0, 8.0, 32.0];
    view.frustum.planes[0] = [1.0, 0.0, 0.0, -37.5];
    let clipped = check_line(&errors, view);
    assert!(clipped.tested > 0 && clipped.tested < clipped.visible);
    view.frustum.planes[0] = [-1.0, 0.0, 0.0, -0.001];
    assert_eq!(check_line(&errors, view).visible, 1);
    view.frustum.planes[0][3] = -0.002;
    assert_eq!(check_line(&errors, view).visible, 0);
}

#[test]
fn a_flush_within_a_budget_leaves_the_rest_for_later() {
    let mut t: Table<ObjectGpu> = Table::new();
    let rows: Vec<ObjectGpu> = vec![bytemuck::Zeroable::zeroed(); 1000];
    t.set_range(0, &rows);
    let row = size_of::<ObjectGpu>();
    let first: u32 = t
        .take_dirty_budget(300 * row)
        .iter()
        .map(|(r, _)| r.end - r.start)
        .sum();
    assert_eq!(first, 300);
    assert_eq!(t.dirty().rows(), 700);
    let rest: u32 = t
        .take_dirty_budget(usize::MAX)
        .iter()
        .map(|(r, b)| {
            assert_eq!(b.len(), (r.end - r.start) as usize * row);
            r.end - r.start
        })
        .sum();
    assert_eq!(rest, 700);
    assert!(t.dirty().is_empty());
}

#[test]
fn lights_are_chosen_per_leaf() {
    let (mut world, _meshes, _, _, table) = setup(500);
    let row = world.instances().row_of(table, 0).unwrap();
    assert_eq!(
        world.objects.get(row).unwrap().lights,
        u32::MAX,
        "no light yet"
    );
    world.set_light(
        0,
        Some(crate::world::Light::directional(-Vec3::Z, [1.0; 3], 3.0)),
    );
    assert_eq!(
        world.objects.get(row).unwrap().lights & 0xFF,
        0,
        "light 0 first"
    );
}
