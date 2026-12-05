//! A bounded candidate uses glTF in ordinary loader axes. Editing sources keep their own files.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{io::Write, path::Path};
#[derive(Default)]
pub(crate) struct Surface {
    pub vertices: Vec<[f32; 3]>,
    pub colours: Vec<[u8; 3]>,
    pub faces: Vec<[u32; 3]>,
}
pub(crate) fn encode(mesh: &Surface, extras: Value) -> Result<Vec<u8>, String> {
    if mesh.vertices.is_empty()
        || mesh.faces.is_empty()
        || mesh.vertices.len() > 500_000
        || mesh.faces.len() > 500_000
        || mesh.vertices.len() != mesh.colours.len()
    {
        return Err("Empty or oversized candidate mesh".into());
    }
    let mut binary = Vec::new();
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for &[x, y, z] in &mesh.vertices {
        for (k, c) in [x, z, y].into_iter().enumerate() {
            if !c.is_finite() {
                return Err("Nonfinite vertex".into());
            }
            min[k] = min[k].min(c);
            max[k] = max[k].max(c);
            binary.extend(c.to_le_bytes())
        }
    }
    let colour_offset = binary.len();
    for rgb in &mesh.colours {
        for &c in rgb {
            let s = f32::from(c) / 255.;
            let lin = if s < 0.04045 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            };
            binary.extend(lin.to_le_bytes())
        }
    }
    let index_offset = binary.len();
    for &[a, b, c] in &mesh.faces {
        for i in [a, c, b] {
            if i as usize >= mesh.vertices.len() {
                return Err("Mesh references missing vertex".into());
            }
            binary.extend(i.to_le_bytes())
        }
    }
    let len = binary.len();
    let uri = format!(
        "data:application/octet-stream;base64,{}",
        STANDARD.encode(binary)
    );
    let n = mesh.vertices.len();
    let result = json!({"asset":{"version":"2.0","generator":"Lince place geometry"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"buffers":[{"uri":uri,"byteLength":len}],"bufferViews":[{"buffer":0,"byteLength":colour_offset},{"buffer":0,"byteOffset":colour_offset,"byteLength":index_offset-colour_offset},{"buffer":0,"byteOffset":index_offset,"byteLength":len-index_offset}],"accessors":[{"bufferView":0,"componentType":5126,"count":n,"type":"VEC3","min":min,"max":max},{"bufferView":1,"componentType":5126,"count":n,"type":"VEC3"},{"bufferView":2,"componentType":5125,"count":mesh.faces.len()*3,"type":"SCALAR"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0,"COLOR_0":1},"indices":2}]}],"extras":extras});
    serde_json::to_vec(&result).map_err(|e| e.to_string())
}
pub(crate) fn publish(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(path).map_err(|e| e.to_string())?;
    Ok(())
}
