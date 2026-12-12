//! A bounded GLB 2.0 mesh importer. The guest reads the container and
//! reconstructs local-space triangles. The confined host decodes a bounded
//! JSON directory and admits only accessors wholly contained in the BIN view.
mod program;

use lince_worker::guest::{GuestLimits, GuestOutcome, GuestRuntime, PAGE, runtime};
use serde::{Deserialize, Serialize};
pub const METHOD: &str = "import.glb-wasm/1";

#[derive(Serialize, Deserialize)]
pub struct Geometry {
    pub primitives: Vec<Primitive>,
    pub fuel_used: u64,
    pub mapped: usize,
}
#[derive(Serialize, Deserialize)]
pub struct Primitive {
    pub mesh: usize,
    pub primitive: usize,
    pub positions: Vec<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Directory {
    asset: Asset,
    buffers: Vec<Buffer>,
    buffer_views: Vec<View>,
    accessors: Vec<Accessor>,
    meshes: Vec<Mesh>,
    #[serde(default)]
    extensions_required: Vec<String>,
}
#[derive(Deserialize)]
struct Asset {
    version: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Buffer {
    byte_length: u32,
    uri: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: u32,
    #[serde(default)]
    byte_offset: u32,
    byte_length: u32,
    byte_stride: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: u32,
    component_type: u32,
    count: u32,
    #[serde(rename = "type")]
    kind: String,
    sparse: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    normalized: bool,
}
#[derive(Deserialize)]
struct Mesh {
    primitives: Vec<Part>,
}
#[derive(Deserialize)]
struct Part {
    attributes: Attributes,
    indices: Option<usize>,
    mode: Option<u32>,
}
#[derive(Deserialize)]
struct Attributes {
    #[serde(rename = "POSITION")]
    position: usize,
}

impl Directory {
    fn range(&self, id: usize, positions: bool) -> Result<(u32, u32, u32), String> {
        let a = self.accessors.get(id).ok_or("missing accessor")?;
        let v = self
            .buffer_views
            .get(a.buffer_view)
            .ok_or("missing buffer view")?;
        let width = match (positions, a.kind.as_str(), a.component_type) {
            (true, "VEC3", 5126) => 12u32,
            (false, "SCALAR", 5121) => 1,
            (false, "SCALAR", 5123) => 2,
            (false, "SCALAR", 5125) => 4,
            _ => return Err("unsupported GLB accessor".into()),
        };
        let stride = v.byte_stride.unwrap_or(width);
        let align = width.min(4);
        if v.buffer != 0
            || a.count == 0
            || a.sparse.is_some()
            || a.normalized
            || stride < width
            || stride > 252
            || stride % align != 0
            || v.byte_offset % align != 0
            || a.byte_offset % align != 0
            || (!positions && v.byte_stride.is_some())
            || u64::from(v.byte_offset) + u64::from(v.byte_length)
                > u64::from(self.buffers[0].byte_length)
            || u64::from(a.byte_offset)
                + u64::from(a.count - 1) * u64::from(stride)
                + u64::from(width)
                > u64::from(v.byte_length)
        {
            return Err("invalid or unsupported GLB accessor span".into());
        }
        Ok((v.byte_offset + a.byte_offset, stride, a.count))
    }
}

struct Guest<'a> {
    vm: &'a dyn GuestRuntime,
    input: &'a [u8],
    scratch: Vec<u8>,
    limits: GuestLimits,
}
impl Guest<'_> {
    fn invoke(&mut self, module: &[u8], args: &[u32]) -> Result<u32, String> {
        for (word, n) in self.scratch.chunks_exact_mut(4).zip(args) {
            word.copy_from_slice(&n.to_le_bytes());
        }
        let outcome =
            self.vm
                .run_mapped(module, "main", self.limits, self.input, &mut self.scratch);
        match outcome {
            GuestOutcome::Finished {
                value: Some(n),
                fuel_used,
                ..
            } if n >= 0 => {
                self.limits.fuel = self
                    .limits
                    .fuel
                    .checked_sub(fuel_used)
                    .ok_or("guest exceeded fuel")?;
                Ok(n as u32)
            }
            other => Err(format!("GLB guest {}", other.words())),
        }
    }
}

pub fn import(input: &[u8], limits: GuestLimits) -> Result<Geometry, String> {
    if input.len() > 128 * 1024 * 1024
        || limits.memory > GuestLimits::IMPORTER.memory
        || limits.fuel > GuestLimits::IMPORTER.fuel
        || (1 + (input.len() as u64).div_ceil(PAGE)) * PAGE > limits.memory
    {
        return Err("GLB import exceeds guest budget".into());
    }
    let mut guest = Guest {
        vm: runtime(),
        input,
        scratch: vec![0; PAGE as usize],
        limits,
    };
    let bin = guest.invoke(&program::container(input.len()), &[input.len() as u32])?;
    let json = input
        .get(20..(bin as usize).checked_sub(8).ok_or("bad GLB header")?)
        .ok_or("missing JSON")?;
    let dir: Directory = serde_json::from_slice(json).map_err(|e| format!("GLB directory: {e}"))?;
    if dir.asset.version != "2.0"
        || dir.buffers.len() != 1
        || dir.buffers[0].uri.is_some()
        || !dir.extensions_required.is_empty()
        || dir.meshes.is_empty()
        || dir.meshes.len() > 128
        || (input.len() as u32)
            .checked_sub(bin)
            .and_then(|n| n.checked_sub(dir.buffers[0].byte_length))
            .is_none_or(|n| n > 3)
    {
        return Err("expected GLB 2.0 with one embedded buffer and plain mesh accessors".into());
    }
    let end = bin as usize + dir.buffers[0].byte_length as usize;
    if input[end..].iter().any(|&byte| byte != 0) {
        return Err("expected zero padding in GLB binary chunk".into());
    }
    let data = PAGE as u32 + bin;
    let mut primitives = vec![];
    let mut total = 0u64;
    for (mesh, m) in dir.meshes.iter().enumerate() {
        if m.primitives.is_empty() {
            return Err("empty mesh".into());
        }
        for (primitive, p) in m.primitives.iter().enumerate() {
            let (start, stride, n) = dir.range(p.attributes.position, true)?;
            let (indices, width, count) = match p.indices {
                Some(i) => dir.range(i, false)?,
                None => (0, 0, n),
            };
            total += u64::from(count);
            if p.mode.unwrap_or(4) != 4
                || count % 3 != 0
                || total > 8190
                || count > 4095
                || primitives.len() >= 128
            {
                return Err(
                    "expected bounded triangle lists (4095 corners each, 8190 total)".into(),
                );
            }
            let corners = guest.invoke(
                &program::triangles(input.len(), width),
                &[data + indices, data + start, stride, n, count],
            )?;
            if corners != count {
                return Err("incomplete guest geometry".into());
            }
            let positions = guest.scratch[program::OUTPUT..program::OUTPUT + count as usize * 12]
                .chunks_exact(12)
                .map(|corner| {
                    std::array::from_fn(|i| {
                        f32::from_le_bytes(
                            corner[i * 4..i * 4 + 4]
                                .try_into()
                                .expect("three complete floats"),
                        )
                    })
                })
                .collect();
            primitives.push(Primitive {
                mesh,
                primitive,
                positions,
            });
        }
    }
    Ok(Geometry {
        primitives,
        fuel_used: limits.fuel - guest.limits.fuel,
        mapped: input.len(),
    })
}

pub fn method(input: &[u8], parameters: &[u8]) -> Result<Vec<u8>, String> {
    if !parameters.is_empty() {
        return Err("unexpected importer parameters".into());
    }
    let geometry = import(input, GuestLimits::IMPORTER)?;
    serde_json::to_vec(&geometry).map_err(|e| e.to_string())
}
