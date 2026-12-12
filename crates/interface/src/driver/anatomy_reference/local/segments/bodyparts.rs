//! BodyParts3D 4.0 left-arm subset. Only the bundled OBJ dialect is read.
//! See institute/assets/bodyparts3d/ATTRIBUTION.txt for source and rights.
use super::super::{Saved, Scene};
use super::{Arm, Segment, Vec3, anatomy, encode};
use lince_wire::scale::ScaleMesh;
use lince_world::{
    mesh::{smooth_normals, vertex},
    skin::{Pose, Rig},
};
use std::sync::Arc;

pub(in super::super) const SOURCE: &str =
    "https://dbarchive.biosciencedbc.jp/data/bodyparts3d/LATEST/isa_BP3D_4.0_obj_99.zip";
const RIGHTS: &str = "BodyParts3D, © The Database Center for Life Science licensed under CC Attribution 4.0 International https://creativecommons.org/licenses/by/4.0/";
const CREDIT: &str = "IS-A 4.0 · left arm subset · registered to the rig and reduced to capsules";
pub(in super::super) const DEFAULT: &str = "FMA37687";

macro_rules! obj {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/assets/bodyparts3d/",
            $name,
            ".obj"
        ))
    };
}

// Order is part of the source digest. Each OBJ supplies its FMA ID and name.
const FILES: [(&str, &str, &str); 10] = [
    ("upper-arm", "bone", obj!("FJ3262")),
    ("upper-arm", "muscle", obj!("FJ1478M")),
    ("upper-arm", "muscle", obj!("FJ1512M")),
    ("upper-arm", "muscle", obj!("FJ1486M")),
    ("upper-arm", "muscle", obj!("FJ1477M")),
    ("upper-arm", "muscle", obj!("FJ1479M")),
    ("upper-arm", "muscle", obj!("FJ1480M")),
    ("forearm", "bone", obj!("FJ3277")),
    ("forearm", "bone", obj!("FJ3286")),
    ("forearm", "muscle", obj!("FJ1503M")),
];

fn field<'a>(raw: &'a str, key: &str) -> Result<&'a str, String> {
    raw.lines()
        .take_while(|line| line.starts_with('#'))
        .find_map(|line| line.strip_prefix(key))
        .map(str::trim)
        .ok_or_else(|| format!("Missing BodyParts3D metadata {key}"))
}

pub(in super::super) fn names() -> Result<String, String> {
    let mut names = vec![RIGHTS.to_owned(), SOURCE.to_owned()];
    for (_, _, raw) in FILES {
        names.push(format!(
            "{} · {}",
            field(raw, "# Concept ID : ")?,
            field(raw, "# English name : ")?
        ));
    }
    Ok(names.join("\n"))
}

// A pinned v1 pack must keep its original frame and annotation coordinates.
const LEGACY: u32 = 1;
const BONE_ALIGNED: u32 = 2;
const MUSCLE_OVERHANG: f32 = 0.04;

fn registered(version: u32) -> Result<(Arm, String), String> {
    let mut hash = blake3::Hasher::new();
    let mut structures = Vec::new();
    for (region, kind, raw) in FILES {
        hash.update(&(raw.len() as u64).to_le_bytes());
        hash.update(raw.as_bytes());
        let mut points = Vec::new();
        for line in raw.lines().filter_map(|s| s.strip_prefix("v ")) {
            let mut coords = line.split_whitespace();
            let mut xyz = [0.; 3];
            for value in &mut xyz {
                *value = coords
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| v.is_finite())
                    .ok_or("Invalid atlas vertex.")?;
            }
            points.push(xyz);
        }
        let controls = if region == "upper-arm" {
            ["Shoulder", "Elbow"]
        } else {
            ["Elbow", "Wrist"]
        };
        structures.push(Segment {
            id: field(raw, "# Concept ID : ")?.into(),
            name: field(raw, "# English name : ")?.into(),
            kind: kind.into(),
            region: region.into(),
            controls: controls.into_iter().map(String::from).collect(),
            points,
        });
    }
    register(&mut structures, "upper-arm", 0.30, version)?;
    register(&mut structures, "forearm", 0.25, version)?;
    let arm = Arm {
        format: "lince-arm-segments 1".into(),
        id: "bodyparts3d-4-left-arm".into(),
        version,
        rights: RIGHTS.into(),
        units: "m".into(),
        structures,
    };
    Ok((arm, hash.finalize().to_hex().to_string()))
}

/// Atlas millimetres to one joint-local frame in metres. Bone end bands
/// approximate the axis. The same rigid alignment and uniform scale apply
/// to every point in a region, including muscles spanning the elbow.
fn register(parts: &mut [Segment], region: &str, length: f32, version: u32) -> Result<(), String> {
    let bones = parts
        .iter()
        .filter(|s| s.region == region && s.kind == "bone")
        .flat_map(|s| s.points.iter().copied().map(Vec3::from_array));
    let lo = bones.clone().map(|p| p.z).fold(f32::INFINITY, f32::min);
    let hi = bones.clone().map(|p| p.z).fold(f32::NEG_INFINITY, f32::max);
    let centre = |end: f32| {
        let mut sum = Vec3::ZERO;
        let mut count = 0;
        for p in bones
            .clone()
            .filter(|p| (p.z - end).abs() <= (hi - lo) * 0.1)
        {
            sum += p;
            count += 1;
        }
        sum / count.max(1) as f32
    };
    let origin = centre(hi);
    let x = (centre(lo) - origin).normalize_or_zero();
    let z = x.cross(-Vec3::Y).normalize_or_zero();
    let y = z.cross(x);
    if y.length_squared() < 0.99 {
        return Err(format!("No longitudinal axis for {region}."));
    }
    let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
    for part in parts.iter_mut().filter(|s| s.region == region) {
        for point in &mut part.points {
            let p = Vec3::from_array(*point) - origin;
            *point = [p.dot(x), p.dot(y), p.dot(z)];
            // The long head crosses the elbow. Including it in the span
            // puts the end of the humerus 33 mm short of the joint.
            if part.kind == "bone" || version == LEGACY {
                min = min.min(point[0]);
                max = max.max(point[0]);
            }
        }
    }
    if !min.is_finite() || !max.is_finite() || min >= max {
        return Err(format!("No bone span for {region}."));
    }
    let scale = length / (max - min);
    for part in parts.iter_mut().filter(|s| s.region == region) {
        for [x, y, z] in &mut part.points {
            *x = (*x - min) * scale;
            if part.kind == "bone" || version == LEGACY {
                *x = x.clamp(0., length);
            }
            *y *= scale;
            *z *= scale;
        }
    }
    Ok(())
}

pub(in super::super) fn pin() -> Result<Saved, String> {
    let (arm, source_blake3) = registered(BONE_ALIGNED)?;
    Ok(Saved {
        source: SOURCE.into(),
        pack: encode(&arm, CREDIT, &source_blake3, MUSCLE_OVERHANG)?,
        source_blake3,
        attribution: CREDIT.into(),
        notes: anatomy::annotations_text(&[]),
    })
}

/// Load triangles only for an explicit comparison. Refuse to overlay a
/// changed registration or source revision on an older set of annotations.
pub(in super::super) fn show(
    saved: &Saved,
    rig: &Rig,
    pose: &Pose,
    selected: Option<&str>,
    scene: &mut Scene,
) -> Result<usize, String> {
    if saved.source != SOURCE {
        return Err("Pin the BodyParts3D subset to compare its surfaces.".into());
    }
    let version = anatomy::Reference::open(&saved.pack)
        .map_err(|e| e.to_string())?
        .header
        .version;
    if !matches!(version, LEGACY | BONE_ALIGNED) {
        return Err("Unknown atlas registration.".into());
    }
    let (arm, digest) = registered(version)?;
    if digest != saved.source_blake3
        || encode(&arm, CREDIT, &digest, MUSCLE_OVERHANG)? != saved.pack
    {
        return Err("Bundled surfaces differ from this pinned revision.".into());
    }
    let world = rig.world(pose);
    let mut total = 0;
    for (s, (_, _, raw)) in arm.structures.into_iter().zip(FILES) {
        let positions: Vec<_> = s.points.into_iter().map(Vec3::from_array).collect();
        let mut indices = Vec::new();
        for face in raw.lines().filter_map(|s| s.strip_prefix("f ")) {
            let mut vertices = face.split_whitespace();
            for _ in 0..3 {
                let index = vertices
                    .next()
                    .and_then(|s| s.split('/').next())
                    .and_then(|s| s.parse::<u32>().ok())
                    .and_then(|i| i.checked_sub(1))
                    .filter(|i| (*i as usize) < positions.len())
                    .ok_or("Invalid BodyParts3D face.")?;
                indices.push(index);
            }
            if vertices.next().is_some() {
                return Err("Expected a triangulated BodyParts3D mesh.".into());
            }
        }
        total += indices.len();
        let normals = smooth_normals(&positions, &indices);
        let vertices = positions
            .into_iter()
            .zip(normals)
            .map(|(p, n)| vertex(p, n, [0.; 2], [1.; 4]))
            .collect::<Vec<_>>();
        let joint = rig.find(&s.controls[0]).ok_or("Missing reference joint.")?;
        let frame = world[usize::from(joint)];
        let tint = if selected == Some(s.id.as_str()) {
            0xff73c7fa
        } else if s.kind == "bone" {
            0xffede1c7
        } else {
            0xffbf685d
        };
        scene.place(
            Arc::new(ScaleMesh {
                vertices: vertices.into(),
                indices: indices.into(),
            }),
            lince_world::world::Pose {
                pos: frame.translation.as_dvec3(),
                rot: frame.rotation,
                scale: Vec3::splat(1.),
            },
            tint,
        );
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_world::skin::fixture;

    #[test]
    fn reopened_atlas_preserves_ten_surfaces_joint_mapping_capsules_and_credit() {
        let saved: Saved =
            serde_json::from_slice(&serde_json::to_vec(&pin().unwrap()).unwrap()).unwrap();
        let (arm, digest) = registered(BONE_ALIGNED).unwrap();
        assert_eq!(saved.source_blake3, digest);
        assert_eq!(saved.attribution, CREDIT);
        let mut reference = anatomy::Reference::open(&saved.pack).unwrap();
        assert_eq!(reference.header.rights, RIGHTS);
        assert_eq!(reference.header.names, CREDIT);
        assert!(
            reference
                .header
                .limits
                .contains(&format!("Source BLAKE3 {digest}"))
        );
        assert_eq!(reference.header.structures.len(), 10);
        reference.show().unwrap();
        let rig = fixture::rig();
        let mut pose = Pose::rest(rig.len());
        pose.set_bend(usize::from(fixture::ELBOW), fixture::BEND_AXIS, 45.);
        let mut scene = Scene::default();
        let indices = show(&saved, &rig, &pose, None, &mut scene).unwrap();
        let mesh = scene.view([600, 290], [0., 0., 1.], [0.25, 0., 0.], 0.7);
        assert_eq!(mesh.instances.len(), FILES.len());
        assert_eq!(
            indices,
            mesh.instances
                .iter()
                .map(|p| p.mesh.indices.len())
                .sum::<usize>()
        );
        let frames = rig.world(&pose);
        let capsules = reference.posed(&rig, &pose).unwrap();
        for (i, part) in arm.structures.iter().enumerate() {
            let shape = reference.find(&part.id).unwrap();
            assert_eq!(shape.controls, part.controls);
            let joint = rig.find(&part.controls[0]).unwrap();
            let frame = frames[usize::from(joint)];
            let submitted = mesh.instances.iter().find(|p| p.index == i as u32).unwrap();
            assert_eq!(submitted.mesh.vertices.len(), part.points.len());
            let (id, a, b, radius) = &capsules[i];
            assert_eq!(id, &part.id);
            let axis = *b - *a;
            for (v, xyz) in submitted.mesh.vertices.iter().zip(&part.points) {
                assert_eq!(v.pos, *xyz);
                let point = frame.apply(Vec3::from_array(*xyz));
                let t = ((point - *a).dot(axis) / axis.length_squared()).clamp(0., 1.);
                assert!((point - (*a + axis * t)).length() <= *radius + 1e-6);
            }
            for view in [anatomy::View::Side, anatomy::View::Top] {
                let located = reference.locate(&rig, &pose, view, id).unwrap();
                let hit = reference
                    .pick(&rig, &pose, view, located.middle)
                    .unwrap()
                    .unwrap();
                assert!(hit.front == *id || hit.behind.contains(id));
                assert_eq!(located.behind.as_ref().unwrap_or(id), &hit.front);
            }
        }
        for (region, parent, child) in [
            ("upper-arm", fixture::SHOULDER, fixture::ELBOW),
            ("forearm", fixture::ELBOW, fixture::WRIST),
        ] {
            let span = arm
                .structures
                .iter()
                .filter(|s| s.region == region && s.kind == "bone")
                .flat_map(|s| s.points.iter().map(|p| p[0]));
            let start = span.clone().fold(f32::INFINITY, f32::min);
            let end = span.fold(f32::NEG_INFINITY, f32::max);
            let frame = frames[usize::from(parent)];
            assert!(start.abs() < 1e-6);
            assert!(
                frame
                    .apply(Vec3::X * end)
                    .distance(frames[usize::from(child)].translation)
                    < 1e-6
            );
        }
        assert!(
            arm.structures
                .iter()
                .any(|s| s.kind == "muscle" && s.points.iter().any(|p| p[0] > 0.33))
        );
        let mut changed = saved;
        changed.source_blake3.clear();
        assert!(show(&changed, &rig, &pose, None, &mut Scene::default()).is_err());
    }

    #[test]
    fn a_previously_pinned_arm_keeps_its_original_registration() {
        let mut saved = pin().unwrap();
        let (legacy, digest) = registered(LEGACY).unwrap();
        saved.pack = encode(&legacy, CREDIT, &digest, 0.).unwrap();
        let rig = fixture::rig();
        let mut scene = Scene::default();
        show(&saved, &rig, &Pose::rest(rig.len()), None, &mut scene).unwrap();
        let view = scene.view([600, 290], [0., 0., 1.], [0.25, 0., 0.], 0.7);
        let bone = view.instances.iter().find(|p| p.index == 0).unwrap();
        let tip = bone
            .mesh
            .vertices
            .iter()
            .map(|v| v.pos[0])
            .fold(0., f32::max);
        assert!((tip - 0.26705).abs() < 0.0001);
    }
}
