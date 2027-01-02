// Shared by the world's shaders: the layouts of `src/gpu.rs` and small helpers.
// Every struct here is checked against its Rust twin by `tests/shaders.rs`.

const PI: f32 = 3.14159265358979;
const CELL: f32 = 64.0;

struct ObjectGpu {
    model: array<f32, 12>,
    cell: array<i32, 3>,
    material_flags: u32,
    lights: u32,
    tint: u32,
};

struct MaterialGpu {
    base: vec4<f32>,
    emissive: vec3<f32>,
    roughness: f32,
    repeat: vec2<f32>,
    metallic: f32,
    flags: u32,
    tex: u32,
    pattern_colour: u32,
    pattern_a: f32,
    pattern_b: f32,
};

struct LightGpu {
    pos: vec3<f32>,
    kind: u32,
    colour: vec3<f32>,
    range: f32,
    dir: vec3<f32>,
    cos_outer: f32,
    shadow: i32,
    cos_inner: f32,
    pad0: vec2<u32>,
};

struct ShadowGpu {
    rel_to_clip: mat4x4<f32>,
    texel: f32,
    bias: f32,
    normal_offset: f32,
    layer: u32,
};

struct WorldViewGpu {
    cell: vec3<i32>,
    flags: u32,
    off: vec3<f32>,
    time: f32,
    rel_to_clip: mat4x4<f32>,
    viewport: vec4<f32>,
    ambient: vec4<f32>,
    ground: vec4<f32>,
    params: vec4<u32>,
    holes: vec4<f32>,
    lights: array<LightGpu, 8>,
    shadows: array<ShadowGpu, 2>,
    door: vec4<f32>,
};

struct ShadowViewGpu {
    cell: vec3<i32>,
    flags: u32,
    off: vec3<f32>,
    pad0: f32,
    rel_to_clip: mat4x4<f32>,
};

struct Vertex {
    pos: array<f32, 3>,
    normal: u32,
    uv: array<f32, 2>,
    colour: u32,
};

// object flags (high half of material_flags)
const OF_HIDDEN: u32 = 65536u;
const OF_NO_CAST: u32 = 131072u;
const OF_NO_RECEIVE: u32 = 262144u;
const OF_SPLATS: u32 = 524288u;
const OF_TERRAIN: u32 = 1048576u;
const OF_TRANSLUCENT: u32 = 2097152u;

// material flags
const MF_LIT: u32 = 1u;
const MF_CAST: u32 = 2u;
const MF_RECEIVE: u32 = 4u;
const MF_TEXTURED: u32 = 8u;
const MF_CUTOUT: u32 = 16u;
const PATTERN_SHIFT: u32 = 8u;
const PATTERN_GRAIN: u32 = 1u;
const PATTERN_TILES: u32 = 2u;
const PATTERN_BRUSHED: u32 = 3u;
const PATTERN_GROUND: u32 = 4u;

// light kinds
const LK_DIRECTIONAL: u32 = 1u;
const LK_POINT: u32 = 2u;
const LK_SPOT: u32 = 3u;

const NO_LIGHT: u32 = 255u;

// world view flags
const VF_NO_SHADOWS: u32 = 1u;
const VF_NO_GROUND: u32 = 2u;

// Rows of the object's 3 × 4 affine.
fn object_row(o: ObjectGpu, r: u32) -> vec4<f32> {
    let b = r * 4u;
    return vec4<f32>(o.model[b], o.model[b + 1u], o.model[b + 2u], o.model[b + 3u]);
}

// Object-local → units from the object's cell origin.
fn object_local(o: ObjectGpu, p: vec3<f32>) -> vec3<f32> {
    let r0 = object_row(o, 0u);
    let r1 = object_row(o, 1u);
    let r2 = object_row(o, 2u);
    return vec3<f32>(dot(r0.xyz, p) + r0.w, dot(r1.xyz, p) + r1.w, dot(r2.xyz, p) + r2.w);
}

// `rel = vec3(cell_n − cell_v) · 64 + p − off_v`: the integer difference first, so it is exact
// near the view (`02e` §11.2); terrain tiles' shared edges round identically.
fn cell_rel(cell: array<i32, 3>, view_cell: vec3<i32>, local: vec3<f32>, view_off: vec3<f32>) -> vec3<f32> {
    let d = vec3<f32>(vec3<i32>(cell[0] - view_cell.x, cell[1] - view_cell.y, cell[2] - view_cell.z)) * CELL;
    return (d + local) - view_off;
}

// A local normal through the object's 3 × 3 part: the cofactor matrix, sign-corrected for a
// mirroring transform. Not normalised.
fn object_normal(o: ObjectGpu, n: vec3<f32>) -> vec3<f32> {
    let r0 = object_row(o, 0u).xyz;
    let r1 = object_row(o, 1u).xyz;
    let r2 = object_row(o, 2u).xyz;
    let c0 = vec3<f32>(r0.x, r1.x, r2.x);
    let c1 = vec3<f32>(r0.y, r1.y, r2.y);
    let c2 = vec3<f32>(r0.z, r1.z, r2.z);
    let x = cross(c1, c2);
    let det = dot(c0, x);
    let m = x * n.x + cross(c2, c0) * n.y + cross(c0, c1) * n.z;
    return select(m, -m, det < 0.0);
}

fn oct_decode(v: u32) -> vec3<f32> {
    let e = unpack2x16snorm(v);
    var n = vec3<f32>(e.x, e.y, 1.0 - abs(e.x) - abs(e.y));
    if n.z < 0.0 {
        let s = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>((1.0 - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn unpack_srgb8(v: u32) -> vec4<f32> {
    let c = unpack4x8unorm(v);
    return vec4<f32>(srgb_to_linear(c.rgb), c.a);
}
