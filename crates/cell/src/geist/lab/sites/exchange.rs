//! Simple glTF 2.0 exchange. One shared unit box per proxy. Terrain cells
//! remain flat, preserving their measured cell-average elevations. Editable
//! history, masks and material accounting stay in the native site package.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Format {
    Native,
    Gltf,
}

pub(super) fn export(
    state: project::Reply, head: Digest, format: Format, cancel: &Cancel,
) -> Result<Value,String> {
    if matches!(format, Format::Native) {
        let package = project::SitePackage::export(head,state)?;
        return Ok(json!({"head":head,"format":"native","data":package}));
    }
    let scene = &state.world;
    let mut meshes = vec![];
    let mut nodes = vec![];
    let mut accessors = vec![];
    let mut views = vec![];
    let mut bytes = vec![];
    let mut add_mesh = |positions: Vec<[f32;3]>, triangles: Vec<u32>, material: u8| {
        let start = bytes.len();
        let mut lo = [f32::INFINITY;3];
        let mut hi = [f32::NEG_INFINITY;3];
        for pos in &positions {
            for i in 0..3 {
                lo[i] = lo[i].min(pos[i]);
                hi[i] = hi[i].max(pos[i]);
                bytes.extend_from_slice(&pos[i].to_le_bytes());
            }
        }
        let positions_end = bytes.len();
        for n in &triangles {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        let first = views.len();
        views.push(json!({"buffer":0,"byteOffset":start,"byteLength":positions_end-start,"target":34962}));
        views.push(json!({"buffer":0,"byteOffset":positions_end,"byteLength":bytes.len()-positions_end,"target":34963}));
        accessors.push(json!({"bufferView":first,"componentType":5126,"type":"VEC3",
            "count":positions.len(),"min":lo,"max":hi}));
        accessors.push(json!({"bufferView":first+1,"componentType":5125,"type":"SCALAR","count":triangles.len()}));
        let mesh = meshes.len();
        meshes.push(json!({"primitives":[{"attributes":{"POSITION":first},"indices":first+1,"material":material}]}));
        mesh
    };
    if !scene.parts.is_empty() {
        let vertices = (0..8).map(|i| [1,2,4].map(|bit| if i&bit == 0 { -0.5 } else { 0.5 })).collect();
        let triangles = vec![
            0,2,1, 1,2,3, 4,5,6, 5,7,6, 0,4,2, 2,4,6, 1,3,5, 3,7,5,
            0,1,4, 1,5,4, 2,6,3, 3,6,7,
        ];
        let mesh = add_mesh(vertices,triangles,0);
        for part in scene.parts.values() {
            if cancel.is_cancelled() { return Err("Site export cancelled".into()); }
            let [x,y,z] = part.centre_m;
            let [sx,sy,sz] = part.extent_m;
            // Right-handed, metres, positive Y up, negative Z north.
            nodes.push(json!({"name":part.name,"mesh":mesh,
                "translation":[x,z,-y],"scale":[sx,sz,sy],
                "extras":{"part":part.id.to_string(),"revision":part.revision.to_string(),
                    "parent":part.parent.map(|id|id.to_string()),"lot":part.stock.map(|p|p.lot.to_string())}}));
        }
    }
    if let Some(t) = scene.terrain.as_ref() {
        let n = t.heights_m.len();
        if n > 65536 {
            return Err("Export at most 65,536 terrain cells as a mesh or choose the native archive".into());
        }
        let mut vertices = Vec::with_capacity(4*n);
        let mut indices = Vec::with_capacity(6*n);
        for (i,&height) in t.heights_m.iter().enumerate() {
            if i % 256 == 0 && cancel.is_cancelled() { return Err("Site export cancelled".into()); }
            let east = t.origin_m[0] + (i % t.size[0]) as f64*t.cell_m;
            let north = t.origin_m[1] + (i / t.size[0]) as f64*t.cell_m;
            let next = vertices.len() as u32;
            for [de,dn] in [[0.,0.],[1.,0.],[1.,1.],[0.,1.]] {
                vertices.push([(east+de*t.cell_m) as f32,height as f32,-(north+dn*t.cell_m) as f32]);
            }
            indices.extend([0,1,2,0,2,3].map(|j|next+j));
        }
        let mesh = add_mesh(vertices,indices,1);
        nodes.push(json!({"name":"Terrain","mesh":mesh}));
    }
    if nodes.is_empty() {
        return Err("Promote a part or register terrain before exchanging geometry".into());
    }
    let doc = json!({
        "asset":{"version":"2.0","generator":"Lince","extras":{"source":head,"frame":scene.frame}},
        "scene":0,"scenes":[{"nodes":(0..nodes.len()).collect::<Vec<_>>()}],
        "nodes":nodes,"meshes":meshes,
        "materials":[
            {"name":"Proxy","pbrMetallicRoughness":{"baseColorFactor":[0.71,0.56,0.32,1.],"metallicFactor":0.}},
            {"name":"Terrain","pbrMetallicRoughness":{"baseColorFactor":[0.25,0.43,0.19,1.],"metallicFactor":0.}}
        ],
        "accessors":accessors,"bufferViews":views,
        "buffers":[{"byteLength":bytes.len(),"uri":format!("data:application/octet-stream;base64,{}",STANDARD.encode(bytes))}]
    });
    Ok(json!({"head":head,"format":"gltf","data":doc}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_has_one_shared_mesh_and_preserves_local_orientation_without_authority() {
        let mut world = project::World::empty("sample","local",1);
        for id in 1..=2 {
            let mut part = project::Part::proxy(id,"beam",[1.,2.,3.],[4.,5.,6.]);
            part.behavior = Some([7;32]);
            world.parts.insert(id,part);
        }
        let request = project::Request::new(world,vec![project::Operation::Audit]);
        let state = project::execute(request,||false).unwrap();
        let value = export(state,[2;32],Format::Gltf,&Cancel::new().unwrap()).unwrap();
        let data = &value["data"];
        assert_eq!(data["meshes"].as_array().unwrap().len(),1);
        assert_eq!(data["nodes"][0]["translation"],json!([1.,3.,-2.]));
        assert_eq!(data["nodes"][1]["scale"],json!([4.,6.,5.]));
        assert_eq!(data["buffers"][0]["byteLength"],8*12+36*4);
        assert!(!data.to_string().contains("behavior"));
    }
}
