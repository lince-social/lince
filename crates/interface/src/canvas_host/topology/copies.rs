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
const COLOUR: &str = "mesh.variant.rgb";
const MARK: &str = ".lince-mesh-variant";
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
pub(super) fn shown(s: &Scene, p: &Placement) -> Option<(Text, u32, Option<u32>)> {
    let Content::Model { source } = &p.content else {
        return None;
    };
    let permille = match s.settings.get(&(p.pid, SCALE.into())) {
        Some(Value::Int(k)) => u32::try_from(*k).unwrap_or(1000),
        _ => 1000,
    };
    let rgb = match s.settings.get(&(p.pid, COLOUR.into())) {
        Some(Value::Int(k)) => u32::try_from(*k).ok(),
        _ => None,
    };
    Some((source.clone(), permille, rgb))
}
fn scaled_json(bytes: &[u8], scale: u32, rgb: Option<u32>) -> Result<Vec<u8>, String> {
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
    if let Some(rgb) = rgb {
        recolour(&mut g, rgb, bytes.len())?;
    }
    serde_json::to_vec(&g).map_err(|e| e.to_string())
}
fn scaled(bytes: &[u8], glb: bool, k: u32) -> Result<Vec<u8>, String> {
    transform(bytes, glb, k, None)
}

fn transform(bytes: &[u8], glb: bool, k: u32, rgb: Option<u32>) -> Result<Vec<u8>, String> {
    if !glb {
        return scaled_json(bytes, k, rgb);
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
    let mut json = scaled_json(bytes.get(20..end).ok_or("Invalid GLB chunk")?, k, rgb)?;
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
fn package(assets: &Path, id: &str, k: u32, rgb: Option<u32>) -> Result<Text, String> {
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
    let out = if let Some(c) = rgb {
        let mut hash =
            blake3::Hasher::new_derive_key("Lince model uniform shape and vertex RGB variant v1");
        hash.update(&k.to_le_bytes())
            .update(&c.to_le_bytes())
            .update(&bytes);
        hash.finalize().to_hex()[..32].to_owned()
    } else {
        lince_world::mesh_variants::scaled_asset_id(&bytes, k)
    };
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .ok_or("Missing model extension")?;
    let dir = assets.join(&out);
    let dest = dir.join(format!("source.{ext}"));
    let data = if rgb.is_none() {
        scaled(&bytes, ext == "glb", k)?
    } else {
        transform(&bytes, ext == "glb", k, rgb)?
    };
    if data.len() > LIMIT {
        return Err("Variant exceeds 128 MiB.".into());
    }
    let created = match fs::create_dir(&dir) {
        Ok(()) => true,
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && dir.symlink_metadata().is_ok_and(|m| m.is_dir()) =>
        {
            false
        }
        Err(e) => return Err(e.to_string()),
    };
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
    if created {
        let mut marker = File::create_new(dir.join(MARK)).map_err(|e| e.to_string())?;
        write!(marker, "{out} {}", blake3::hash(&data))
            .and_then(|_| marker.sync_all())
            .map_err(|e| e.to_string())?;
    }
    Ok(out.into())
}
pub(super) fn edit(
    s: &Scene,
    ws: Pid,
    ids: &[Pid],
    k: u32,
    rgb: Option<u32>,
    assets: &Path,
) -> Result<Vec<SceneOp>, String> {
    let targets=checked_targets(s,ws,ids,k,rgb)?;
    edit_targets(targets,k,rgb,assets)
}

pub(super) fn checked_targets(
    s:&Scene,ws:Pid,ids:&[Pid],k:u32,rgb:Option<u32>,
)->Result<BTreeMap<Pid,Text>,String>{
    if rgb.is_some_and(|rgb|rgb>0x00ff_ffff) {
        return Err("Use a 24-bit RGB colour.".into());
    }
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
    Ok(targets)
}

pub(super) fn edit_targets(
    targets:BTreeMap<Pid,Text>,k:u32,rgb:Option<u32>,assets:&Path,
)->Result<Vec<SceneOp>,String>{
    let mut variants = BTreeMap::<Text, Text>::new();
    let mut ops = Vec::new();
    for (pid, from) in targets {
        let original = k == 1000 && rgb.is_none();
        let to = if original {
            from.clone()
        } else if let Some(to) = variants.get(&from) {
            to.clone()
        } else {
            let to = package(assets, &from, k, rgb)?;
            variants.insert(from.clone(), to.clone());
            to
        };
        ops.push(SceneOp::SetPlacement {
            pid,
            value: P::Content(Content::Model { source: to }),
        });
        for (key, value) in [
            (SOURCE, (!original).then_some(Value::Text(from))),
            (SCALE, (!original).then_some(Value::Int(i64::from(k)))),
            (COLOUR, rgb.map(|c| Value::Int(i64::from(c)))),
        ] {
            ops.push(SceneOp::Setting {
                pid,
                key: key.into(),
                value,
            });
        }
    }
    Ok(ops)
}
/// Supply one normalized RGBA accessor per distinct vertex count. A separate
/// data URI leaves BIN chunk offsets, images and original accessors intact.
fn recolour(g: &mut Json, rgb: u32, mut used: usize) -> Result<(), String> {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut by_count = BTreeMap::new();
    let mut targets = Vec::new();
    for (i, mesh) in g["meshes"]
        .as_array()
        .ok_or("Missing meshes")?
        .iter()
        .enumerate()
    {
        for (j, p) in mesh["primitives"]
            .as_array()
            .ok_or("Missing primitives")?
            .iter()
            .enumerate()
        {
            let pos = p["attributes"]["POSITION"]
                .as_u64()
                .ok_or("Missing vertex positions")? as usize;
            let n = g["accessors"][pos]["count"]
                .as_u64()
                .filter(|n| (1..=(LIMIT as u64 / 4)).contains(n))
                .ok_or("Invalid vertex count")? as usize;
            targets.push((i, j, n));
        }
    }
    if targets.is_empty() {
        return Err("No primitives to colour".into());
    }
    for (i, j, n) in targets {
        let a = if let Some(&a) = by_count.get(&n) {
            a
        } else {
            used = used.saturating_add((4 * n).div_ceil(3) * 4 + 512);
            if used > LIMIT {
                return Err("Coloured variant exceeds 128 MiB.".into());
            }
            let bytes = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255].repeat(n);
            let uri = format!(
                "data:application/octet-stream;base64,{}",
                STANDARD.encode(bytes)
            );
            let append = |g: &mut Json, k: &str, v: Json| -> Result<usize, String> {
                let list = g[k].as_array_mut().ok_or_else(|| format!("Missing {k}"))?;
                list.push(v);
                Ok(list.len() - 1)
            };
            let b = append(g, "buffers", json!({"byteLength":4*n,"uri":uri}))?;
            let v = append(
                g,
                "bufferViews",
                json!({"buffer":b,"byteLength":4*n,"target":34962}),
            )?;
            let a = append(
                g,
                "accessors",
                json!({"bufferView":v,"count":n,"type":"VEC4","componentType":5121,"normalized":true}),
            )?;
            by_count.insert(n, a);
            a
        };
        g["meshes"][i]["primitives"][j]["attributes"]["COLOR_0"] = json!(a);
    }
    Ok(())
}

/// Only directories created by this editor with exactly the expected source
/// and marker qualify. Never recursively remove an asset directory.
fn verified(dir: &Path, id: &str) -> Result<Option<(String, blake3::Hash)>, String> {
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Ok(None);
    }
    let marker = dir.join(MARK);
    if !marker
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == 97)
    {
        return Ok(None);
    }
    let Some(path) =
        lince_world::records::asset_source(dir, lince_world::records::AssetKind::Model)
    else {
        return Ok(None);
    };
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT as u64)
        || fs::read_dir(dir).map_err(|e| e.to_string())?.count() != 2
    {
        return Ok(None);
    }
    let mut h = blake3::Hasher::new();
    std::io::copy(&mut File::open(&path).map_err(|e| e.to_string())?, &mut h)
        .map_err(|e| e.to_string())?;
    let hash = h.finalize();
    if fs::read_to_string(marker).ok() != Some(format!("{id} {hash}")) {
        return Ok(None);
    }
    Ok(Some((
        path.file_name().unwrap().to_string_lossy().into_owned(),
        hash,
    )))
}

/// A timed-out receiver or a changed package must leave its contents intact.
/// Never overwrite a new occupant when returning the original name.
struct Detached {
    id: Text,
    original: std::path::PathBuf,
    dir: std::path::PathBuf,
    restore: bool,
}

fn move_new(from: &Path, to: &Path) -> Result<(), String> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(|e| e.to_string())
}

impl Drop for Detached {
    fn drop(&mut self) {
        if self.restore
            && let Err(e) = move_new(&self.dir, &self.original)
        {
            eprintln!(
                "Could not restore model {} from {}: {e}",
                self.id,
                self.dir.display()
            );
        }
    }
}

pub(super) fn collect(host: &mut Host) -> Result<(), String> {
    collect_unused(&host.assets, &mut host.writer)
}

fn collect_unused(assets: &Path, writer: &mut Sender) -> Result<(), String> {
    retire(assets,writer,inventory(assets)?,||true)
}

pub(super) type Packages=BTreeMap<Text,(String,blake3::Hash)>;
pub(super) fn inventory(assets:&Path)->Result<Packages,String>{
    let mut files = BTreeMap::<Text, _>::new();
    let list = fs::read_dir(assets).map_err(|e| e.to_string())?;
    for entry in list {
        let entry = entry.map_err(|e| e.to_string())?;
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if is_asset_id(&id)
            && let Some(file) = verified(&entry.path(), &id)?
        {
            files.insert(id.into(), file);
        }
    }
    Ok(files)
}

pub(super) fn retire(
    assets:&Path,writer:&mut Sender,files:Packages,live:impl Fn()->bool,
)->Result<(),String>{
    if files.is_empty() {
        return Ok(());
    }
    writer
        .flush_blocking(std::time::Duration::from_secs(5))
        .map_err(|_| "Save the scene before collecting models.")?;
    let ids: Vec<_> = files.keys().cloned().collect();
    for chunk in ids.chunks(16) {
        if !live() {
            return Err("The collection request expired.".into());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let root = assets.to_owned();
        writer.retire_models(chunk.iter().cloned().collect(), move |unused| {
            let moved = unused.map(|ids| {
                ids.into_iter()
                    .map(|id| {
                        let original = root.join(id.as_ref());
                        let dir = root.join(format!(".retired-{}", Pid::generate()));
                        move_new(&original, &dir)?;
                        Ok(Detached {
                            id,
                            original,
                            dir,
                            restore: true,
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()
            });
            let _ = tx.send(moved);
        });
        let batch = Host::wait_for_writer(writer, rx)?
            .ok_or("The scene changed. Save before collecting models again.")??;
        for mut moved in batch {
            let expected = &files[&moved.id];
            if verified(&moved.dir, &moved.id)?.as_ref() != Some(expected) || !live() {
                return Err("The model changed while collecting. Its files were kept.".into());
            }
            fs::remove_file(moved.dir.join(&expected.0)).map_err(|e| e.to_string())?;
            moved.restore = false;
            fs::remove_file(moved.dir.join(MARK))
                .and_then(|_| fs::remove_dir(&moved.dir))
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
