//! An immutable scaled glTF variant, shared by captured model placements.
use super::*;
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};
const SOURCE: &str = "mesh.variant.source";
const SCALE: &str = "mesh.variant.permille";
const LIMIT: usize = 128 << 20;
pub(super) fn source(s: &Scene, p: &Placement) -> Option<Text> {
    let Content::Model { source } = &p.content else {
        return None;
    };
    if let Some(Value::Text(source)) = s.settings.get(&(p.pid, SOURCE.into())) {
        return Some(source.clone());
    }
    Some(source.clone())
}
/// The package a model placement shows now (its variant once resized) and its size in thousandths
/// of its source.
pub(super) fn shown(s: &Scene, p: &Placement) -> Option<(Text, u32)> {
    let Content::Model { source } = &p.content else {
        return None;
    };
    let permille = match s.settings.get(&(p.pid, SCALE.into())) {
        Some(Value::Int(k)) => u32::try_from(*k).unwrap_or(1000),
        _ => 1000,
    };
    Some((source.clone(), permille))
}
fn scaled_json(bytes: &[u8], scale: u32) -> Result<Vec<u8>, String> {
    let mut g: Json = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    for list in ["buffers", "images"] {
        if g[list]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["uri"].as_str())
            .any(|u| !u.starts_with("data:"))
        {
            return Err("A model variant needs self-contained source content.".into());
        }
    }
    let mut n = g["nodes"]
        .as_array()
        .ok_or("Model has no node array.")?
        .len();
    let mut roots = Vec::new();
    for scene in g["scenes"].as_array_mut().ok_or("Model has no scenes.")? {
        let Some(nodes) = scene.get_mut("nodes").and_then(Json::as_array_mut) else {
            continue;
        };
        if nodes.is_empty() {
            continue;
        }
        let children = std::mem::take(nodes);
        let factor = f64::from(scale) / 1000.;
        roots.push(json!({"children":children,"scale":[factor,factor,factor]}));
        nodes.push(json!(n));
        n += 1;
    }
    if roots.is_empty() {
        return Err("Model has no placed nodes.".into());
    }
    g["nodes"]
        .as_array_mut()
        .ok_or("Model has no nodes.")?
        .extend(roots);
    serde_json::to_vec(&g).map_err(|e| e.to_string())
}
fn scaled(bytes: &[u8], glb: bool, k: u32) -> Result<Vec<u8>, String> {
    if !glb {
        return scaled_json(bytes, k);
    }
    let head = bytes.get(..20).ok_or("Incomplete GLB header")?;
    let number = |s: &[u8]| u32::from_le_bytes(s.try_into().unwrap()) as usize;
    if &head[..4] != b"glTF"
        || number(&head[4..8]) != 2
        || number(&head[8..12]) != bytes.len()
        || &head[16..20] != b"JSON"
    {
        return Err("Expected a binary glTF 2.0 package.".into());
    }
    let end = 20usize
        .checked_add(number(&head[12..16]))
        .ok_or("Invalid GLB chunk")?;
    let mut json = scaled_json(bytes.get(20..end).ok_or("Invalid GLB chunk")?, k)?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let len = 20 + json.len() + bytes.len() - end;
    if len > LIMIT {
        return Err("Variant exceeds 128 MiB.".into());
    }
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(&head[..8]);
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend(json);
    out.extend_from_slice(&bytes[end..]);
    Ok(out)
}
fn package(assets: &Path, id: &str, k: u32) -> Result<Text, String> {
    if !is_asset_id(id) {
        return Err("Invalid source asset id".into());
    }
    let path = lince_world::records::asset_source(
        &assets.join(id),
        lince_world::records::AssetKind::Model,
    )
    .ok_or("The source package is missing.")?;
    let mut bytes = Vec::new();
    File::open(&path)
        .and_then(|f| f.take(LIMIT as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > LIMIT {
        return Err("Model exceeds 128 MiB.".into());
    }
    let out = lince_world::mesh_variants::scaled_asset_id(&bytes, k);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or("Missing model extension")?;
    let dir = assets.join(&out);
    let dest = dir.join(format!("source.{ext}"));
    let data = scaled(&bytes, ext == "glb", k)?;
    if data.len() > LIMIT {
        return Err("Variant exceeds 128 MiB.".into());
    }
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let part = dir.join(format!("{}.part", Pid::generate()));
    let mut f = File::create_new(&part).map_err(|e| e.to_string())?;
    let wrote = f
        .write_all(&data)
        .and_then(|_| f.sync_all())
        .and_then(|_| fs::hard_link(&part, &dest));
    drop(f);
    let _ = fs::remove_file(part);
    match wrote {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if fs::metadata(&dest).map_err(|e| e.to_string())?.len() != data.len() as u64
                || fs::read(&dest).map_err(|e| e.to_string())? != data
            {
                return Err("Conflicting variant package".into());
            }
        }
        Err(e) => return Err(e.to_string()),
    }
    Ok(out.into())
}
pub(super) fn edit(
    s: &Scene,
    ws: Pid,
    ids: &[Pid],
    k: u32,
    assets: &Path,
) -> Result<Vec<SceneOp>, String> {
    if ids.is_empty() || ids.len() > 4096 || !(1..=100000).contains(&k) {
        return Err("Choose 1–4096 models and a scale between 1 and 100000 thousandths.".into());
    }
    let mut targets = BTreeMap::new();
    for &pid in ids {
        let p = s
            .placements
            .get(&pid)
            .filter(|p| p.workspace == ws && setting(s, pid, crate::practice::KEY).is_none())
            .ok_or("A captured model is unavailable.")?;
        targets.insert(
            pid,
            source(s, p).ok_or("A captured placement is not a model.")?,
        );
    }
    let mut variants = BTreeMap::<Text, Text>::new();
    let mut ops = Vec::new();
    for (pid, from) in targets {
        let to = if k == 1000 {
            from.clone()
        } else if let Some(to) = variants.get(&from) {
            to.clone()
        } else {
            let to = package(assets, &from, k)?;
            variants.insert(from.clone(), to.clone());
            to
        };
        ops.push(SceneOp::SetPlacement {
            pid,
            value: P::Content(Content::Model { source: to }),
        });
        for (key, value) in [
            (SOURCE, Value::Text(from)),
            (SCALE, Value::Int(i64::from(k))),
        ] {
            ops.push(SceneOp::Setting {
                pid,
                key: key.into(),
                value: (k != 1000).then_some(value),
            });
        }
    }
    Ok(ops)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scaled_roots_preserve_original_nodes_and_distinct_scenes() {
        let data=br#"{"asset":{"version":"2.0"},"nodes":[{"mesh":0},{"mesh":1}],"scenes":[{"nodes":[0]},{"nodes":[1]}]}"#;
        let g: Json = serde_json::from_slice(&scaled(data, false, 1500).unwrap()).unwrap();
        assert_eq!(g["nodes"][2]["children"], json!([0]));
        assert_eq!(g["scenes"][1]["nodes"], json!([3]));
        assert_eq!(g["nodes"][3]["scale"], json!([1.5, 1.5, 1.5]));
    }
}
