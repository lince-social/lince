// Linear blend skinning (stage 038, D11.1): one invocation per vertex.
//
// `rest`: each vertex's reference position (morphs already applied), w unused.
// `influences`: four joint indices packed in bytes, four weights as unorm16 pairs summing to one.
// `palette`: per joint, its posed frame after its inverse bind frame, column-major.
// `posed`: the skinned positions, w = 1.

struct Influence {
    joints: u32,
    w01: u32,
    w23: u32,
}

@group(0) @binding(0) var<storage, read> rest: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> influences: array<Influence>;
@group(0) @binding(2) var<storage, read> palette: array<mat4x4<f32>>;
@group(0) @binding(3) var<storage, read_write> posed: array<vec4<f32>>;

@compute @workgroup_size(64)
fn skin(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= arrayLength(&posed)) {
        return;
    }
    let inf = influences[i];
    var w = vec4<f32>(unpack2x16unorm(inf.w01), unpack2x16unorm(inf.w23));
    let p = vec4<f32>(rest[i].xyz, 1.0);
    var acc = vec3<f32>(0.0, 0.0, 0.0);
    for (var k = 0u; k < 4u; k = k + 1u) {
        let j = (inf.joints >> (8u * k)) & 0xffu;
        acc = acc + w[k] * (palette[j] * p).xyz;
    }
    posed[i] = vec4<f32>(acc, 1.0);
}
