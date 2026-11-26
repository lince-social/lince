// The splat pass (C9.2 `over`, C9.4) and the flat view's splat tiles (C9.5). Prefixed by
// common.wgsl. One instanced quad per splat, drawn as a 4-vertex triangle strip in the order the
// worker sorted (far to near in 3D, low to high in the flat view), blended premultiplied
// (ONE, ONE_MINUS_SRC_ALPHA) into a target cleared to transparent. Covariance projection as in
// 3D Gaussian splatting; the quad is oriented along the ellipse's axes, so its area is the
// predicted fragment count (C9.3).

struct SplatGpu {
    w: vec4<u32>,
};

struct SplatChunkGpu {
    base: u32,
    blocks: u32,
    count: u32,
    object: u32,
    sh_base: u32,
    sh_degree: u32,
    pad0: vec2<u32>,
};

const SV_FLAT: u32 = 1u;
const SV_SH: u32 = 2u;
const NO_SH: u32 = 4294967295u;

struct SplatViewGpu {
    cell: vec3<i32>,
    flags: u32,
    off: vec3<f32>,
    near: f32,
    rel_to_clip: mat4x4<f32>,
    right: vec4<f32>,
    down: vec4<f32>,
    forward: vec4<f32>,
    focal: vec2<f32>,
    target_px: vec2<f32>,
    depth_scale: vec2<f32>,
    alpha_min: f32,
    max_radius: f32,
};

@group(0) @binding(0) var<uniform> sv: SplatViewGpu;
@group(0) @binding(1) var<storage, read> objects: array<ObjectGpu>;
@group(0) @binding(2) var<storage, read> chunks: array<SplatChunkGpu>;
@group(0) @binding(3) var<storage, read> splats: array<SplatGpu>;
@group(0) @binding(4) var<storage, read> order: array<u32>;
@group(0) @binding(5) var world_depth: texture_depth_2d;
@group(0) @binding(6) var<storage, read> sh_arena: array<u32>;

struct SplatOut {
    @builtin(position) clip: vec4<f32>,
    // Position in standard deviations along the ellipse's axes.
    @location(0) quad: vec2<f32>,
    // Colour as trained (display-referred) and opacity.
    @location(1) @interpolate(flat) colour: vec4<f32>,
    // Reversed-Z depth of the splat's centre.
    @location(2) @interpolate(flat) depth: f32,
};

struct Decoded {
    p: vec3<f32>,
    q: vec4<f32>,
    s: vec3<f32>,
    colour: vec4<f32>,
    object: u32,
};

fn header_f32(base: u32, i: u32) -> f32 {
    let r = splats[base + i / 4u].w;
    return bitcast<f32>(r[i % 4u]);
}

fn unpack_11_10_11(w: u32) -> vec3<f32> {
    return vec3<f32>(f32(w & 0x7FFu), f32((w >> 11u) & 0x3FFu), f32(w >> 21u));
}

fn decode_rotation(w: u32) -> vec4<f32> {
    let k = 0.70710678;
    let a = (f32(w & 0x3FFu) / 1023.0 * 2.0 - 1.0) * k;
    let b = (f32((w >> 10u) & 0x3FFu) / 1023.0 * 2.0 - 1.0) * k;
    let c = (f32((w >> 20u) & 0x3FFu) / 1023.0 * 2.0 - 1.0) * k;
    let d = sqrt(max(1.0 - a * a - b * b - c * c, 0.0));
    switch w >> 30u {
        case 0u: {
            return vec4<f32>(d, a, b, c);
        }
        case 1u: {
            return vec4<f32>(a, d, b, c);
        }
        case 2u: {
            return vec4<f32>(a, b, d, c);
        }
        default: {
            return vec4<f32>(a, b, c, d);
        }
    }
}

// `key` = chunk slot · 2¹⁶ + splat index in the chunk.
fn decode(key: u32) -> Decoded {
    let ch = chunks[key >> 16u];
    let i = key & 0xFFFFu;
    // The block's header: position low corner and step, log₂-scale low corner and step.
    let hb = ch.base + (i / 256u) * 3u;
    let lo = vec3<f32>(header_f32(hb, 0u), header_f32(hb, 1u), header_f32(hb, 2u));
    let step = vec3<f32>(header_f32(hb, 4u), header_f32(hb, 5u), header_f32(hb, 6u));
    let slo = vec3<f32>(header_f32(hb, 3u), header_f32(hb, 7u), header_f32(hb, 8u));
    let sstep = vec3<f32>(header_f32(hb, 9u), header_f32(hb, 10u), header_f32(hb, 11u));
    let s = splats[ch.base + ch.blocks * 3u + i].w;
    var d: Decoded;
    d.p = lo + unpack_11_10_11(s.x) * step;
    d.q = decode_rotation(s.y);
    d.s = exp2(slo + unpack_11_10_11(s.z) * sstep);
    d.colour = unpack4x8unorm(s.w);
    d.object = ch.object;
    return d;
}

fn rotation_matrix(q: vec4<f32>) -> mat3x3<f32> {
    let x = q.x;
    let y = q.y;
    let z = q.z;
    let w = q.w;
    return mat3x3<f32>(
        vec3<f32>(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
        vec3<f32>(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
        vec3<f32>(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)),
    );
}

fn culled() -> SplatOut {
    var out: SplatOut;
    out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    out.quad = vec2<f32>(0.0);
    out.colour = vec4<f32>(0.0);
    out.depth = 0.0;
    return out;
}

struct Projected {
    out: SplatOut,
    // Camera → splat, world, and the cloud's object slot: for view-dependent colour.
    rel: vec3<f32>,
    object: u32,
    visible: bool,
};

fn hidden() -> Projected {
    var p: Projected;
    p.out = culled();
    p.rel = vec3<f32>(0.0);
    p.object = 0u;
    p.visible = false;
    return p;
}

// Shared by both entry points: `flat` selects the orthographic Jacobian.
fn splat_vertex(vi: u32, ii: u32, flat: bool) -> Projected {
    let key = order[ii];
    // A key past its chunk's splats (a slot not written, or reused since the order was made)
    // draws nothing: unwritten rows are zero.
    if (key & 0xFFFFu) >= chunks[key >> 16u].count {
        return hidden();
    }
    let d = decode(key);
    if d.colour.a < sv.alpha_min {
        return hidden();
    }
    let o = objects[d.object];
    let rel = cell_rel(o.cell, sv.cell, object_local(o, d.p), sv.off);
    let t = vec3<f32>(dot(sv.right.xyz, rel), dot(sv.down.xyz, rel), dot(sv.forward.xyz, rel));
    if !flat && t.z < sv.near {
        return hidden();
    }
    // N = W · A · R · S: world → camera rotation, the object's frame, the splat's own axes.
    let a = transpose(mat3x3<f32>(object_row(o, 0u).xyz, object_row(o, 1u).xyz, object_row(o, 2u).xyz));
    let w = transpose(mat3x3<f32>(sv.right.xyz, sv.down.xyz, sv.forward.xyz));
    let r = rotation_matrix(d.q);
    let m = mat3x3<f32>(r[0] * d.s.x, r[1] * d.s.y, r[2] * d.s.z);
    let n = w * a * m;
    var j0 = vec3<f32>(sv.focal.x, 0.0, 0.0);
    var j1 = vec3<f32>(0.0, sv.focal.y, 0.0);
    if !flat {
        // Keep the Jacobian sane for splats far outside the view (as 3D Gaussian splatting does).
        let lim = 1.3 * 0.5 * sv.target_px / sv.focal;
        let tx = clamp(t.x / t.z, -lim.x, lim.x) * t.z;
        let ty = clamp(t.y / t.z, -lim.y, lim.y) * t.z;
        j0 = vec3<f32>(sv.focal.x / t.z, 0.0, -sv.focal.x * tx / (t.z * t.z));
        j1 = vec3<f32>(0.0, sv.focal.y / t.z, -sv.focal.y * ty / (t.z * t.z));
    }
    let nt = transpose(n);
    let k0 = nt * j0;
    let k1 = nt * j1;
    // 2D covariance in pixels, with the usual 0.3 px² low-pass.
    let cxx = dot(k0, k0) + 0.3;
    let cxy = dot(k0, k1);
    let cyy = dot(k1, k1) + 0.3;
    let mid = 0.5 * (cxx + cyy);
    let rad = sqrt(max(0.25 * (cxx - cyy) * (cxx - cyy) + cxy * cxy, 0.0));
    let l1 = mid + rad;
    let l2 = max(mid - rad, 0.1);
    var v1 = vec2<f32>(1.0, 0.0);
    if abs(cxy) > 1e-12 {
        v1 = normalize(vec2<f32>(cxy, l1 - cxx));
    } else if cyy > cxx {
        v1 = vec2<f32>(0.0, 1.0);
    }
    let v2 = vec2<f32>(-v1.y, v1.x);
    let e1 = min(3.0 * sqrt(l1), sv.max_radius);
    let e2 = min(3.0 * sqrt(l2), sv.max_radius);
    var clip = sv.rel_to_clip * vec4<f32>(rel, 1.0);
    // Quads entirely outside the view are dropped.
    let centre_px = (clip.xy / clip.w * 0.5 + 0.5) * sv.target_px;
    if centre_px.x + e1 < 0.0 || centre_px.y + e1 < 0.0 || centre_px.x - e1 > sv.target_px.x || centre_px.y - e1 > sv.target_px.y {
        return hidden();
    }
    let corner = vec2<f32>(f32(vi & 1u) * 2.0 - 1.0, f32(vi >> 1u) * 2.0 - 1.0);
    let offset = corner.x * e1 * v1 + corner.y * e2 * v2;
    clip = vec4<f32>(clip.xy + offset * 2.0 / sv.target_px * clip.w, clip.zw);
    var out: SplatOut;
    out.clip = clip;
    out.quad = corner * vec2<f32>(e1 / sqrt(l1), e2 / sqrt(l2));
    out.colour = d.colour;
    out.depth = select(sv.near / t.z, 0.0, flat);
    var p: Projected;
    p.out = out;
    p.rel = rel;
    p.object = d.object;
    p.visible = true;
    return p;
}

// Coefficient byte `j` of a splat's view-dependent colour, in −1…1.
fn sh_byte(first: u32, j: u32) -> f32 {
    let w = sh_arena[first + (j >> 2u)];
    let b = (w >> ((j & 3u) * 8u)) & 0xFFu;
    return max(f32(bitcast<i32>(b << 24u) >> 24u) / 127.0, -1.0);
}

// Degrees 1–3 of 3D Gaussian splatting, at unit direction `d` in the source file's axes.
fn sh_colour(ch: SplatChunkGpu, i: u32, d: vec3<f32>) -> vec3<f32> {
    let x = d.x;
    let y = d.y;
    let z = d.z;
    let xx = x * x;
    let yy = y * y;
    let zz = z * z;
    var basis = array<f32, 15>(
        -0.4886025 * y, 0.4886025 * z, -0.4886025 * x,
        1.0925484 * x * y, -1.0925484 * y * z, 0.31539157 * (2.0 * zz - xx - yy), -1.0925484 * x * z, 0.5462742 * (xx - yy),
        -0.5900436 * y * (3.0 * xx - yy), 2.8906114 * x * y * z, -0.4570458 * y * (4.0 * zz - xx - yy),
        0.37317633 * z * (2.0 * zz - 3.0 * xx - 3.0 * yy), -0.4570458 * x * (4.0 * zz - xx - yy),
        1.4453057 * z * (xx - yy), -0.5900436 * x * (xx - 3.0 * yy),
    );
    let n = min((ch.sh_degree + 1u) * (ch.sh_degree + 1u) - 1u, 15u);
    let per = (3u * n + 15u) / 16u;
    let scale = bitcast<f32>(sh_arena[(ch.sh_base + i / 256u) * 4u]);
    let first = (ch.sh_base + ch.blocks + i * per) * 4u;
    var c = vec3<f32>(0.0);
    for (var k = 0u; k < n; k += 1u) {
        let j = k * 3u;
        c += basis[k] * vec3<f32>(sh_byte(first, j), sh_byte(first, j + 1u), sh_byte(first, j + 2u));
    }
    return c * scale;
}

@vertex
fn vs_splat(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> SplatOut {
    let p = splat_vertex(vi, ii, false);
    var out = p.out;
    let key = order[ii];
    let ch = chunks[key >> 16u];
    if p.visible && (sv.flags & SV_SH) != 0u && ch.sh_base != NO_SH && ch.sh_degree > 0u {
        // The view direction in the cloud's own axes, then in its source file's (y and z swapped:
        // the import's reflection, W-42).
        let o = objects[p.object];
        let a = transpose(mat3x3<f32>(object_row(o, 0u).xyz, object_row(o, 1u).xyz, object_row(o, 2u).xyz));
        let dw = normalize(p.rel);
        let dl = normalize(vec3<f32>(dot(a[0], dw), dot(a[1], dw), dot(a[2], dw)));
        let extra = sh_colour(ch, key & 0xFFFFu, vec3<f32>(dl.x, dl.z, dl.y));
        out.colour = vec4<f32>(clamp(out.colour.rgb + extra, vec3<f32>(0.0), vec3<f32>(1.0)), out.colour.a);
    }
    return out;
}

@vertex
fn vs_flat(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> SplatOut {
    return splat_vertex(vi, ii, true).out;
}

fn splat_alpha(in: SplatOut) -> f32 {
    return in.colour.a * exp(-0.5 * dot(in.quad, in.quad));
}

// The `over` pass: each fragment is dropped where the opaque world is nearer (C9.2).
@fragment
fn fs_splat(in: SplatOut) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(in.clip.xy * sv.depth_scale);
    let world = textureLoad(world_depth, texel, 0);
    if in.depth < world {
        discard;
    }
    let a = splat_alpha(in);
    if a < sv.alpha_min {
        discard;
    }
    return vec4<f32>(in.colour.rgb * a, a);
}

// A flat-view tile: no world depth.
@fragment
fn fs_flat(in: SplatOut) -> @location(0) vec4<f32> {
    let a = splat_alpha(in);
    if a < sv.alpha_min {
        discard;
    }
    return vec4<f32>(in.colour.rgb * a, a);
}
