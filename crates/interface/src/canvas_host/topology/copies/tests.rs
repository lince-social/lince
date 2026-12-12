use super::*;
#[test]
fn scaled_roots_preserve_original_nodes_and_distinct_scenes() {
    let data=br#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0},{"mesh":1}],"scenes":[{"nodes":[0]},{"nodes":[1]}]}"#;
    let g: Json = serde_json::from_slice(&scaled(data, false, 1500).unwrap()).unwrap();
    assert_eq!(g["nodes"][2]["children"], json!([0]));
    assert_eq!(g["scenes"][1]["nodes"], json!([3]));
    assert_eq!(g["nodes"][3]["scale"], json!([1.5, 1.5, 1.5]));
}

use base64::{Engine as _, engine::general_purpose::STANDARD};
use lince_journal::{Journal, Options};
use lince_scene::{NewWorkspace, Workspace};

const MODEL: &str = "00000000000000000000000000000001";
const PLANE: &[u8] = include_bytes!("../../../depth_fixture/base.gltf");

fn binary_plane() -> Vec<u8> {
    let mut doc: Json = serde_json::from_slice(PLANE).unwrap();
    let uri = doc["buffers"][0]
        .as_object_mut()
        .unwrap()
        .remove("uri")
        .unwrap();
    let bin = STANDARD
        .decode(uri.as_str().unwrap().split_once(',').unwrap().1)
        .unwrap();
    assert_eq!(bin.len() % 4, 0);
    let mut text = serde_json::to_vec(&doc).unwrap();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((28 + text.len() + bin.len()) as u32).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

#[test]
fn colour_alone_changes_the_package_and_normalized_accessor_in_gltf_and_glb() {
    for (ext, original) in [("gltf", PLANE.to_vec()), ("glb", binary_plane())] {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path();
        fs::create_dir(assets.join(MODEL)).unwrap();
        let name = format!("source.{ext}");
        fs::write(assets.join(MODEL).join(&name), &original).unwrap();
        let colour = |rgb| {
            let id = package(assets, MODEL, 1000, Some(rgb)).unwrap();
            let path = assets.join(id.as_ref());
            assert!(verified(&path, &id).unwrap().is_some());
            let data = fs::read(path.join(&name)).unwrap();
            let json_bytes = if ext == "glb" {
                let end = |bytes: &[u8]| {
                    20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize
                };
                assert_eq!(&data[end(&data)..], &original[end(&original)..]);
                &data[20..end(&data)]
            } else {
                &data[..]
            };
            let g: Json = serde_json::from_slice(json_bytes).unwrap();
            let index = g["meshes"][0]["primitives"][0]["attributes"]["COLOR_0"]
                .as_u64()
                .unwrap() as usize;
            let access = &g["accessors"][index];
            assert_eq!(access["componentType"], 5121);
            assert_eq!(access["normalized"], true);
            assert_eq!(access["type"], "VEC4");
            assert_eq!(access["count"], 4);
            let view = &g["bufferViews"][access["bufferView"].as_u64().unwrap() as usize];
            let uri = g["buffers"][view["buffer"].as_u64().unwrap() as usize]["uri"]
                .as_str()
                .unwrap();
            let bytes = STANDARD.decode(uri.split_once(',').unwrap().1).unwrap();
            assert_eq!(
                bytes,
                [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255].repeat(4)
            );
            let model = lince_world::model::import(&data, None).unwrap();
            (id, model.meshes[0].data.clone())
        };
        let (a, red) = colour(0xff0000);
        let (b, blue) = colour(0x0000ff);
        assert_ne!(a, b);
        assert_eq!(a, colour(0xff0000).0);
        assert_eq!(red.indices, blue.indices);
        for (r, b) in red.vertices.iter().zip(&blue.vertices) {
            assert_eq!(r.pos, b.pos);
            assert_ne!(r.colour, b.colour);
        }
    }
}

#[test]
fn shared_packages_survive_reopen_delete_undo_and_redo_until_history_expires() {
    let dir = tempfile::tempdir().unwrap();
    let assets = dir.path().join("assets");
    fs::create_dir_all(assets.join(MODEL)).unwrap();
    fs::write(assets.join(MODEL).join("source.gltf"), PLANE).unwrap();
    let log = dir.path().join("scene");
    fs::create_dir(&log).unwrap();
    let (journal, _, mut senders) = Journal::open(&log, Options::default()).unwrap();
    let ws = Pid::generate();
    let ids: [_; 5] = std::array::from_fn(|_| Pid::generate());
    let mut ops = vec![SceneOp::AddWorkspace(Box::new(NewWorkspace {
        workspace: Workspace::new(ws, "Copies", 0),
        settings: vec![],
    }))];
    let pos = |i: usize| WorldPos::from_units([2. * i as f64, 1., 0.]);
    for (i, pid) in ids.into_iter().enumerate() {
        ops.push(SceneOp::AddPlacement(Box::new(NewPlacement {
            placement: Placement::new(
                pid,
                ws,
                Content::Model {
                    source: MODEL.into(),
                },
                pos(i),
                [3., 4.],
            ),
            area: None,
            at: ZAt::Top,
            settings: vec![],
        })));
    }
    let timeout = std::time::Duration::from_secs(10);
    let read = |w: &mut Sender| w.read_scene().recv_timeout(timeout).unwrap();
    let w = &mut senders[0];
    w.push(Batch { group: 0, ops });
    let original = read(w);
    let rgb = Some(0x167adc);
    w.push(Batch {
        group: 1,
        ops: edit(&original, ws, &ids[..2], 1500, rgb, &assets).unwrap(),
    });
    w.flush_blocking(timeout).unwrap();
    let saved = read(w);
    let variant = shown(&saved, &saved.placements[&ids[0]]).unwrap().0;
    assert_ne!(&*variant, MODEL);
    drop(senders);
    journal.close();

    let (journal, recovered, mut senders) = Journal::open(&log, Options::default()).unwrap();
    let w = &mut senders[0];
    let scene = recovered.scene;
    assert_eq!(scene, saved);
    for (i, pid) in ids.into_iter().enumerate() {
        let p = &scene.placements[&pid];
        assert_eq!(p.pos, pos(i));
        assert_eq!(source(&scene, p).as_deref(), Some(MODEL));
        let expected = if i < 2 {
            (variant.clone(), 1500, rgb)
        } else {
            (MODEL.into(), 1000, None)
        };
        assert_eq!(shown(&scene, p), Some(expected));
    }
    w.push(Batch {
        group: 2,
        ops: edit(&scene, ws, &ids[3..], 1500, rgb, &assets).unwrap(),
    });
    let both = read(w);
    let edited = [ids[0], ids[1], ids[3], ids[4]];
    for pid in edited {
        assert_eq!(
            shown(&both, &both.placements[&pid]),
            Some((variant.clone(), 1500, rgb))
        );
    }
    let path = assets.join(variant.as_ref());
    let keep = assets.join("00000000000000000000000000000002");
    fs::create_dir(&keep).unwrap();
    fs::write(keep.join("source.gltf"), PLANE).unwrap();
    fs::write(keep.join(MARK), "not a verified package").unwrap();
    collect_unused(&assets, w).unwrap();
    assert!(path.exists());
    w.push(Batch {
        group: 3,
        ops: edited.map(SceneOp::RemovePlacement).to_vec(),
    });
    collect_unused(&assets, w).unwrap();
    assert!(
        path.exists(),
        "the deletion receipt still refers to the variant"
    );
    assert_eq!(read(w).placements.len(), 1);
    assert!(w.undo(false).recv_timeout(timeout).unwrap().is_some());
    assert_eq!(read(w), both);
    assert!(lince_world::model::import_file(&path.join("source.gltf")).is_ok());
    assert!(w.undo(true).recv_timeout(timeout).unwrap().is_some());
    collect_unused(&assets, w).unwrap();
    assert!(path.exists());
    for n in 0..lince_scene::undo::MAX_RECEIPTS {
        w.push(Batch {
            group: n as u64 + 4,
            ops: vec![SceneOp::Setting {
                pid: ids[2],
                key: "history".into(),
                value: Some(Value::Int(n as i64)),
            }],
        });
    }
    collect_unused(&assets, w).unwrap();
    assert!(!path.exists());
    assert_eq!(fs::read_dir(&assets).unwrap().count(), 2);
    assert_eq!(
        fs::read(assets.join(MODEL).join("source.gltf")).unwrap(),
        PLANE
    );
    assert_eq!(fs::read(keep.join("source.gltf")).unwrap(), PLANE);
    drop(senders);
    journal.close();
}
