// The opaque pass of a spatial view (C9.1–C9.2): one pipeline for all world geometry — slab
// bodies, room proxies, models, terrain tiles, shader meshes — with materials from a table, at
// most four lights per object and shadow taps by tier; then the ground, depth-tested.
// Prefixed by common.wgsl.

@group(0) @binding(0) var<uniform> view: WorldViewGpu;
@group(0) @binding(1) var<storage, read> objects: array<ObjectGpu>;
@group(0) @binding(2) var<storage, read> materials: array<MaterialGpu>;
@group(0) @binding(3) var<storage, read> vertices: array<u32>;
@group(0) @binding(4) var shadow_maps: texture_depth_2d_array;
@group(0) @binding(5) var shadow_sampler: sampler_comparison;
@group(0) @binding(6) var<storage, read> holes: array<u32>;
@group(0) @binding(7) var world_textures: binding_array<texture_2d<f32>, 64>;
@group(0) @binding(8) var texture_sampler: sampler;
// The instance list: object rows of the occurrences this view draws (Workspace stage 019).
@group(0) @binding(9) var<storage, read> instance_rows: array<u32>;

// `first_instance` at or above this marks an instance draw (crate::gpu::INSTANCED).
const INSTANCED: u32 = 268435456u;

// The object row an instance index names: itself, or for an instance draw its entry in the list.
fn drawn_row(ii: u32) -> u32 {
    if ii >= INSTANCED {
        return instance_rows[ii - INSTANCED];
    }
    return ii;
}

struct WorldOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) rel: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) colour: vec4<f32>,
    @location(4) @interpolate(flat) object: u32,
};

// The packed path uses the same descriptor as ordinary meshes. A tile is a
// stream of 12-byte vertices and two optional 32² block-compressed images.
fn tile_bits(base: u32, start: u32, width: u32) -> u32 {
    let i = base + start / 32u;
    let shift = start % 32u;
    var n = vertices[i] >> shift;
    if shift + width > 32u { n |= vertices[i + 1u] << (32u - shift); }
    return n & ((1u << width) - 1u);
}

fn tile_bc7(base: u32, i: u32) -> vec3<f32> {
    let weights = array<u32, 16>(0u,4u,9u,13u,17u,21u,26u,30u,34u,38u,43u,47u,51u,55u,60u,64u);
    let p = tile_bits(base, 63u, 2u);
    let k = tile_bits(base, 64u + 4u*i + select(0u,1u,i == 0u), select(4u,3u,i == 0u));
    let w = weights[k];
    var c = vec3<f32>(0.0);
    for (var j = 0u; j < 3u; j++) {
        let a = 2u * tile_bits(base, 7u + 14u*j, 7u) + (p & 1u);
        let b = 2u * tile_bits(base, 14u + 14u*j, 7u) + (p >> 1u);
        c[j] = f32(((64u - w)*a + w*b + 32u) >> 6u) / 255.0;
    }
    return srgb_to_linear(c);
}

fn tile_bc4(base: u32, i: u32) -> f32 {
    let a = f32(tile_bits(base, 0u, 8u));
    let b = f32(tile_bits(base, 8u, 8u));
    let k = tile_bits(base, 16u + 3u*i, 3u);
    if k < 2u { return select(a, b, k == 1u) / 255.0; }
    if a <= b && k >= 6u { return select(0.0, 1.0, k == 7u); }
    return mix(a, b, f32(k - 1u) / select(5.0, 7.0, a > b)) / 255.0;
}

fn tile_vertex(vi: u32, row: u32, o: ObjectGpu) -> WorldOut {
    let word = vi * 3u;
    let xy = unpack2x16unorm(vertices[word]);
    let zn = vertices[word + 1u];
    let q = vec3<f32>(xy, f32(zn & 65535u) / 65535.0);
    let extent = vec3<f32>(o.model[0], o.model[5], o.model[10]);
    let origin = vec3<f32>(o.model[3], o.model[7], o.model[11]);
    let rel = cell_rel(o.cell, view.cell, origin + q * extent, view.off);
    let uv = unpack2x16unorm(vertices[word + 2u]);
    var normal = oct_decode(pack2x16snorm(unpack4x8snorm(zn).zw));
    var colour = unpack_srgb8(o.tint);
    if o.model[1] >= 0.0 {
        let pixel = min(vec2<u32>(uv * 32.0), vec2<u32>(31u));
        let block = (pixel.y / 4u) * 8u + pixel.x / 4u;
        let i = (pixel.y % 4u) * 4u + pixel.x % 4u;
        let bc = u32(o.model[1]) + 4u * block;
        colour = vec4<f32>(tile_bc7(bc, i), 1.0);
        let n = 2.0 * vec2<f32>(tile_bc4(bc + 256u, i), tile_bc4(bc + 258u, i)) - vec2<f32>(1.0);
        normal = normalize(vec3<f32>(n, sqrt(max(0.0, 1.0 - dot(n, n)))));
    }
    return WorldOut(view.rel_to_clip * vec4<f32>(rel, 1.0), rel, normal, uv, colour, row);
}

// The index prefix repeats one quad per site. When the rows form disjoint
// screen bands, visit one column across the bands per instance. This keeps
// coincident fragments out of adjacent lanes without changing any pixel's
// depth order. The tail and overlapping bands stay in source order.
const ATOMS_PER_INSTANCE: u32 = 64u;

struct AtomOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) tint_depth: vec4<f32>,
};

@vertex
fn vs_atom(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> AtomOut {
    let atom = objects[0];
    let group = ii - 536870912u;
    let lane = vi >> 2u;
    var index = group * ATOMS_PER_INSTANCE + lane;
    if index < u32(atom.model[6]) {
        let width = u32(atom.model[4]);
        let column = group % width;
        index = (group - column) * ATOMS_PER_INSTANCE + lane * width + column;
    }
    let xy = unpack2x16unorm(vertices[index * 2u]);
    let data = vertices[index * 2u + 1u];
    let species = (data >> 16u) & 255u;
    let q = vec3<f32>(xy, f32(data & 65535u) / 65535.0);
    let extent = vec3<f32>(atom.model[0], atom.model[5], atom.model[10]);
    let origin = vec3<f32>(atom.model[3], atom.model[7], atom.model[11]);
    let rel = cell_rel(atom.cell, view.cell, origin + q * extent, view.off);
    let m = view.rel_to_clip;
    let scale = sqrt(m[0]*m[0] + m[1]*m[1] + m[2]*m[2]);
    let corners = array<vec2<f32>, 4>(vec2<f32>(-1,-1), vec2<f32>(1,-1), vec2<f32>(1,1), vec2<f32>(-1,1));
    let uv = corners[vi & 3u];
    var radius = 0.48;
    var tint = vec3<f32>(0.76,0.47,0.12);
    switch species {
        case 1u: { radius = 0.24; tint = vec3<f32>(0.84); }
        case 6u: { radius = 0.42; tint = vec3<f32>(0.27,0.32,0.38); }
        case 7u: { radius = 0.40; tint = vec3<f32>(0.10,0.36,0.95); }
        case 8u: { radius = 0.38; tint = vec3<f32>(0.94,0.13,0.08); }
        default: {}
    }
    if index >= u32(atom.model[1]) && index < u32(atom.model[2]) { tint = vec3<f32>(1.0,0.70,0.07); }
    var clip = m * vec4<f32>(rel, 1.0) + vec4<f32>(uv * scale.xy * radius, 0.0, 0.0);
    if (data & 0x80000000u) != 0u { clip.z = 2.0; }
    return AtomOut(clip, uv, vec4<f32>(tint, radius * scale.z));
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> WorldOut {
    let row = drawn_row(ii);
    let o = objects[row];
    if (o.material_flags & 4194304u) != 0u { return tile_vertex(vi, row, o); }
    let j = vi * 7u;
    let v = Vertex(
        array<f32, 3>(bitcast<f32>(vertices[j]), bitcast<f32>(vertices[j+1u]), bitcast<f32>(vertices[j+2u])),
        vertices[j+3u],
        array<f32, 2>(bitcast<f32>(vertices[j+4u]), bitcast<f32>(vertices[j+5u])),
        vertices[j+6u]);
    var out: WorldOut;
    let rel = cell_rel(o.cell, view.cell, object_local(o, vec3<f32>(v.pos[0], v.pos[1], v.pos[2])), view.off);
    out.rel = rel;
    out.clip = view.rel_to_clip * vec4<f32>(rel, 1.0);
    if (o.material_flags & (OF_HIDDEN | OF_SPLATS)) != 0u {
        out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0); // outside the depth range: clipped
    }
    out.normal = object_normal(o, oct_decode(v.normal));
    out.uv = vec2<f32>(v.uv[0], v.uv[1]);
    let tint = select(unpack_srgb8(o.tint), vec4<f32>(1.0), o.tint == 0xFFFFFFFFu);
    out.colour = unpack_srgb8(v.colour) * tint;
    out.object = row;
    return out;
}

// ── shading ─────────────────────────────────────────────────────────────────────────────────

fn shadow_visibility(index: u32, rel: vec3<f32>, n: vec3<f32>) -> f32 {
    let s = view.shadows[index];
    let p = rel + n * s.normal_offset;
    let c = s.rel_to_clip * vec4<f32>(p, 1.0);
    if c.w <= 0.0 {
        return 1.0;
    }
    let ndc = c.xyz / c.w;
    if abs(ndc.x) >= 1.0 || abs(ndc.y) >= 1.0 || ndc.z <= 0.0 || ndc.z > 1.0 {
        return 1.0; // outside the map: lit
    }
    let uv = ndc.xy * 0.5 + 0.5;
    // Reversed Z: lit where this point is at least as near to the light as the stored occluder.
    let reference = ndc.z + s.bias;
    if view.params.y >= 4u {
        let t = 0.5 * s.texel;
        var sum = 0.0;
        sum += textureSampleCompareLevel(shadow_maps, shadow_sampler, uv + vec2<f32>(-t, -t), s.layer, reference);
        sum += textureSampleCompareLevel(shadow_maps, shadow_sampler, uv + vec2<f32>(t, -t), s.layer, reference);
        sum += textureSampleCompareLevel(shadow_maps, shadow_sampler, uv + vec2<f32>(-t, t), s.layer, reference);
        sum += textureSampleCompareLevel(shadow_maps, shadow_sampler, uv + vec2<f32>(t, t), s.layer, reference);
        return sum * 0.25;
    }
    return textureSampleCompareLevel(shadow_maps, shadow_sampler, uv, s.layer, reference);
}

// Lambert + GGX for up to `params.x` of the object's lights, with a hemispheric ambient.
fn shade(rel: vec3<f32>, n_in: vec3<f32>, base: vec3<f32>, m: MaterialGpu, lights_word: u32, receive: bool) -> vec3<f32> {
    let n = normalize(n_in);
    let v = normalize(-rel);
    var c = base * view.ambient.rgb * (0.75 + 0.25 * n.z);
    let rough = clamp(m.roughness, 0.089, 1.0);
    let a2 = rough * rough * rough * rough;
    let f0 = mix(vec3<f32>(0.04), base, m.metallic);
    let diffuse = base * (1.0 - m.metallic) / PI;
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let ndv = max(dot(n, v), 1e-4);
    let gv = ndv / (ndv * (1.0 - k) + k);
    let shadows = receive && view.params.y > 0u && (view.flags & VF_NO_SHADOWS) == 0u;
    let count = min(view.params.x, 4u);
    for (var i = 0u; i < count; i += 1u) {
        let li = (lights_word >> (8u * i)) & 0xFFu;
        if li == NO_LIGHT {
            break;
        }
        let lt = view.lights[li];
        var l = -lt.dir;
        var att = 1.0;
        if lt.kind != LK_DIRECTIONAL {
            let d = lt.pos - rel;
            let dist = max(length(d), 1e-3);
            l = d / dist;
            let x = dist / lt.range;
            let window = clamp(1.0 - x * x * x * x, 0.0, 1.0);
            let metres = max(dist * 0.01, 0.01);
            att = window * window / (metres * metres);
            if lt.kind == LK_SPOT {
                att *= smoothstep(lt.cos_outer, lt.cos_inner, dot(-l, lt.dir));
            }
        }
        let ndl = dot(n, l);
        if ndl <= 0.0 || att <= 0.0 {
            continue;
        }
        var vis = 1.0;
        if shadows && lt.shadow >= 0 {
            vis = shadow_visibility(u32(lt.shadow), rel, n);
        }
        let h = normalize(l + v);
        let ndh = max(dot(n, h), 0.0);
        let vdh = max(dot(v, h), 0.0);
        let dd = ndh * ndh * (a2 - 1.0) + 1.0;
        let d_ggx = a2 / (PI * dd * dd);
        let g = gv * (ndl / (ndl * (1.0 - k) + k));
        let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vdh, 5.0);
        let spec = d_ggx * g * f / (4.0 * ndv * ndl + 1e-4);
        c += ((vec3<f32>(1.0) - f) * diffuse + spec) * lt.colour * (att * ndl * vis);
    }
    return c + m.emissive;
}

fn hash12(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q += dot(q, q.yx + 33.33);
    return fract((q.x + q.y) * q.x);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash12(i);
    let b = hash12(i + vec2<f32>(1.0, 0.0));
    let c = hash12(i + vec2<f32>(0.0, 1.0));
    let d = hash12(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// The canvas grid on the ground (`05t` §12): marks at the crossings whose four arms reach
// `reach` of the way to the next crossing; lines at least a pixel wide; faded where the grid
// would be finer than the pixels. `q`: world xy (any multiple of `spacing` off), `upp`: units per
// pixel at this fragment. Returns coverage.
fn grid_units_per_pixel(q: vec2<f32>) -> vec2<f32> {
    let dx = dpdx(q);
    let dy = dpdy(q);
    return max(sqrt(dx * dx + dy * dy), vec2<f32>(1e-6));
}

fn ground_pattern(q: vec2<f32>, upp: vec2<f32>, spacing: f32, thickness_px: f32, reach: f32) -> f32 {
    if reach <= 0.0 || spacing <= 0.0 {
        return 0.0;
    }
    let step_px = vec2<f32>(spacing) / upp;
    let d = abs(fract(q / spacing + 0.5) - 0.5) * step_px;
    let width = max(thickness_px, 1.0) * view.ground.w;
    let arm = 0.5 * min(reach, 1.0) * step_px;
    let line = saturate(0.5 * (max(width, 1.0) + 1.0) - d) * min(width, 1.0);
    let along = saturate(arm + 1.0 - d).yx;
    let cov = max(line.x * along.x, line.y * along.y);
    let fade = smoothstep(3.0, 9.0, min(step_px.x, step_px.y));
    return cov * fade;
}

// Base colour of material `m` at a fragment: vertex colour and tint, texture, pattern.
fn base_colour(m: MaterialGpu, colour: vec4<f32>, uv: vec2<f32>, duvdx: vec2<f32>, duvdy: vec2<f32>, world_q: vec2<f32>, upp: vec2<f32>) -> vec4<f32> {
    var base = m.base * colour;
    if (m.flags & MF_TEXTURED) != 0u && m.tex < 64u {
        let r = m.repeat;
        base *= textureSampleGrad(world_textures[m.tex], texture_sampler, uv * r, duvdx * r, duvdy * r);
    }
    let pattern = (m.flags >> PATTERN_SHIFT) & 0xFu;
    let pc = unpack_srgb8(m.pattern_colour);
    if pattern == PATTERN_GROUND {
        let cov = ground_pattern(world_q, upp, m.repeat.x, m.pattern_a, m.pattern_b);
        base = vec4<f32>(mix(base.rgb, pc.rgb, cov * pc.a), base.a);
    } else if pattern == PATTERN_GRAIN {
        let g = value_noise(uv * m.repeat * 64.0) * 0.6 + value_noise(uv * m.repeat * 211.0) * 0.4;
        base = vec4<f32>(mix(base.rgb, pc.rgb, g * pc.a), base.a);
    } else if pattern == PATTERN_TILES {
        let t = fract(uv * m.repeat);
        let e = min(t, vec2<f32>(1.0) - t);
        let grout = 1.0 - step(m.pattern_a * 0.5, min(e.x, e.y));
        base = vec4<f32>(mix(base.rgb, pc.rgb, grout * pc.a), base.a);
    } else if pattern == PATTERN_BRUSHED {
        let s = value_noise(vec2<f32>(uv.x * m.repeat.x * 4.0, uv.y * m.repeat.y * 400.0));
        base = vec4<f32>(base.rgb * (0.9 + 0.2 * s), base.a);
    }
    return base;
}

struct Surface {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// Reconstruct the hemisphere at the sample before testing reversed depth.
@fragment
fn fs_atom(in: AtomOut) -> Surface {
    let r2 = dot(in.uv, in.uv);
    if r2 > 1.0 { discard; }
    let z = sqrt(1.0 - r2);
    let normal = vec3<f32>(in.uv, z);
    let intensity = 0.22 + 0.78 * max(0.0, dot(normal, normalize(vec3<f32>(-0.4,-0.55,0.78))));
    return Surface(vec4<f32>(in.tint_depth.rgb * intensity, 1.0), min(1.0, in.clip.z + z * in.tint_depth.w));
}

fn map_bilinear(start: u32, size: vec2<u32>, uv: vec2<f32>) -> vec4<f32> {
    let p = clamp(uv * vec2<f32>(size) - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(size) - vec2<f32>(1.0));
    let a = vec2<u32>(p);
    let b = min(a + vec2<u32>(1u), size - vec2<u32>(1u));
    let r = start + a.y * size.x;
    let s = start + b.y * size.x;
    let f = fract(p);
    let lo = mix(unpack4x8unorm(vertices[r+a.x]), unpack4x8unorm(vertices[r+b.x]), f.x);
    let hi = mix(unpack4x8unorm(vertices[s+a.x]), unpack4x8unorm(vertices[s+b.x]), f.x);
    return mix(lo,hi,f.y);
}

fn map_indexed(base: u32, offset: u32) -> vec3<f32> {
    let word = vertices[base + 256u + (offset >> 2u)];
    let code = (word >> ((offset & 3u)*8u)) & 255u;
    return unpack4x8unorm(vertices[base + code]).rgb;
}

fn photo_sample(base: u32, n:u32, i:u32) -> vec3<f32> {
    let light = vertices[base+(i>>2u)];
    let y = f32((light>>((i&3u)*8u)) & 255u);
    let pair = (i/n>>1u)*(n>>1u) + ((i%n)>>1u);
    let word = vertices[base+n*n/4u+(pair>>1u)] >> ((pair&1u)*16u);
    let co = f32(word & 255u)-128.0;
    let cg = f32((word>>8u) & 255u)-128.0;
    return clamp(vec3<f32>(y+co-cg,y+cg,y-co-cg)/255.0,vec3<f32>(0.0),vec3<f32>(1.0));
}

fn map_mip(start: u32, side: u32, level: u32, uv: vec2<f32>, indexed: bool) -> vec3<f32> {
    let n = max(1u, side >> level);
    let offset = (side*side - n*n)*4u/3u;
    if !indexed && n==1u { return unpack4x8unorm(vertices[start+side*side/2u]).rgb; }
    let p = clamp(uv * f32(n) - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(f32(n-1u)));
    let a = vec2<u32>(p);
    let b = min(a + vec2<u32>(1u), vec2<u32>(n-1u));
    let r = offset + a.y * n;
    let s = offset + b.y * n;
    let f = fract(p);
    if !indexed {
        let base = start+(side*side-n*n)/2u;
        let u = a.y*n;
        let v = b.y*n;
        let top = mix(photo_sample(base,n,u+a.x),photo_sample(base,n,u+b.x),f.x);
        let bottom = mix(photo_sample(base,n,v+a.x),photo_sample(base,n,v+b.x),f.x);
        return mix(top,bottom,f.y);
    }
    let lo = mix(map_indexed(start,r+a.x),map_indexed(start,r+b.x),f.x);
    let hi = mix(map_indexed(start,s+a.x),map_indexed(start,s+b.x),f.x);
    return mix(lo,hi,f.y);
}

fn map_colour(in: WorldOut, start: u32, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
    let mode = start >> 29u;
    var rgb: vec3<f32>;
    if mode == 6u {
        let size = vec2<u32>(((start >> 22u) & 127u)*8u, 48u);
        let base = start & 0x3fffffu;
        let a = (dx+dy)*0.25;
        let b = (dx-dy)*0.25;
        let c = (map_bilinear(base,size,in.uv+a)+map_bilinear(base,size,in.uv-a)
               + map_bilinear(base,size,in.uv+b)+map_bilinear(base,size,in.uv-b))*0.25;
        return vec4<f32>(srgb_to_linear(c.rgb / max(c.a,0.001))*c.a,c.a);
    } else if mode == 5u || mode == 7u {
        if in.colour.a == 0.0 { return vec4<f32>(in.colour.rgb,1.0); }
        let power = (start >> 24u) & 15u;
        let side = 1u << power;
        let base = start & 0xffffffu;
        let major = select(dx,dy,dot(dx,dx)<dot(dy,dy));
        let longest = length(major);
        let minor = abs(dx.x*dy.y-dy.x*dx.y) / max(1e-8,longest);
        let footprint = max(1.0/f32(side),max(minor,longest*0.25));
        let lod = clamp(log2(footprint*f32(side)),0.0,f32(power));
        let count = clamp(u32(ceil(longest/footprint)),1u,4u);
        var total = vec3<f32>(0.0);
        for (var i=0u; i<count; i++) {
            let uv = in.uv + major*((f32(i)+0.5)/f32(count)-0.5);
            let low = map_mip(base,side,u32(lod),uv,mode==7u);
            if fract(lod) > 0.01 {
                total += mix(low,map_mip(base,side,u32(lod)+1u,uv,mode==7u),fract(lod));
            } else {
                total += low;
            }
        }
        rgb = srgb_to_linear(total/f32(count));
    } else if mode == 4u {
        let size = vec2<u32>((start >> 21u) & 255u);
        rgb = srgb_to_linear(map_bilinear(start & 0x1fffffu,size,in.uv).rgb);
    } else {
        let size = vec2<u32>(256u >> mode);
        rgb = srgb_to_linear(map_bilinear(start & 0x1fffffffu,size,in.uv).rgb);
    }
    let regional = mix(in.colour.rgb, rgb, in.colour.a);
    return vec4<f32>(select(regional, rgb * in.colour.rgb, mode == 4u), 1.0);
}

fn outside_exit(clip: vec4<f32>) -> bool {
    if view.door.w == 0.0 { return false; }
    let ray = vec3<f32>(2.0 * clip.xy / view.viewport.zw - vec2<f32>(1.0), 1.0);
    return clip.z > dot(view.door.xyz, ray) || clip.z < view.door.w;
}

@fragment
fn fs_main(in: WorldOut) -> Surface {
    // Derivatives first, in uniform control flow.
    let duvdx = dpdx(in.uv);
    let duvdy = dpdy(in.uv);
    let upp = grid_units_per_pixel(in.rel.xy);
    if outside_exit(in.clip) { discard; }
    let o = objects[in.object];
    if (o.material_flags & 16777216u) != 0u {
        return Surface(map_colour(in,o.lights,duvdx,duvdy),in.clip.z);
    }
    let m = materials[o.material_flags & 0xFFFFu];
    let world_q = view.ground.yz + in.rel.xy;
    let base = base_colour(m, in.colour, in.uv, duvdx, duvdy, world_q, upp);
    if (m.flags & MF_CUTOUT) != 0u && base.a < 0.5 {
        discard;
    }
    let alpha = select(1.0, base.a, (o.material_flags & OF_TRANSLUCENT) != 0u);
    if (m.flags & MF_LIT) == 0u {
        return Surface(vec4<f32>((base.rgb + m.emissive) * alpha, alpha), in.clip.z);
    }
    let receive = (m.flags & MF_RECEIVE) != 0u && (o.material_flags & OF_NO_RECEIVE) == 0u;
    return Surface(vec4<f32>(shade(in.rel, in.normal, base.rgb, m, o.lights, receive) * alpha, alpha), in.clip.z);
}

// Scale's opaque meshes and packed tiles share a single lit material with no
// texture, pattern or cutout. Tile colour and normals already come from vs_main.
// No atom impostors here, so keep raster depth and allow early depth rejection.
@fragment
fn fs_scale_opaque(in: WorldOut) -> @location(0) vec4<f32> {
    let o = objects[in.object];
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let sky = o.material_flags == 1u && all(in.uv < vec2<f32>(0.0));
    if !sky && outside_exit(in.clip) { discard; }
    if (o.material_flags & 16777216u) != 0u { return map_colour(in,o.lights,dx,dy); }
    if (o.material_flags & 65535u) == 1u { return in.colour; }
    let m = materials[0];
    let base = m.base * in.colour;
    return vec4<f32>(shade(in.rel, in.normal, base.rgb, m, 0xffffff00u, false), 1.0);
}

// ── the ground: the canvas plane z = 0, drawn after opaque geometry, depth-tested ───────────

struct GroundOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ray: vec3<f32>,
};

@vertex
fn vs_ground(@builtin(vertex_index) vi: u32) -> GroundOut {
    if (view.flags & VF_NO_GROUND) != 0u || view.ground.x >= 0.0 {
        return GroundOut(vec4<f32>(0.0, 0.0, 2.0, 1.0), vec3<f32>(0.0));
    }
    let xy = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u)) * 2.0 - 1.0;
    let rows = transpose(view.rel_to_clip);
    let right = rows[0].xyz;
    let down = rows[1].xyz;
    let ray = rows[3].xyz + right * (xy.x / dot(right, right)) + down * (xy.y / dot(down, down));
    let depth = view.rel_to_clip[3].z * ray.z / view.ground.x;
    return GroundOut(vec4<f32>(xy, depth, 1.0), ray);
}

// The window of terrain tiles around the camera: its side in tiles, and the words of one window
// (HOLE_WINDOW, HOLE_WORDS: each spatial view of a world has its own window in the buffer, DW-24).
const HOLE_SIDE: i32 = 64;
const HOLE_WORDS: u32 = 128u;

// Whether the ground point at camera-relative `rel` lies on a terrain tile (one bit per tile in the
// view's window around its camera, `view.holes.z` its slot): there the tile's mesh is the ground.
fn in_hole(rel: vec2<f32>) -> bool {
    let t = vec2<i32>(floor((view.holes.xy + rel) / view.holes.w));
    if t.x < 0 || t.y < 0 || t.x >= HOLE_SIDE || t.y >= HOLE_SIDE {
        return false;
    }
    let bit = u32(t.y * HOLE_SIDE + t.x);
    return ((holes[u32(view.holes.z) * HOLE_WORDS + (bit >> 5u)] >> (bit & 31u)) & 1u) != 0u;
}

@fragment
fn fs_ground(in: GroundOut) -> @location(0) vec4<f32> {
    let rel = in.ray * (view.ground.x / min(in.ray.z, -1e-6));
    let upp = grid_units_per_pixel(rel.xy);
    if outside_exit(in.clip) || in_hole(rel.xy) {
        discard;
    }
    let m = materials[view.params.z];
    let world_q = view.ground.yz + rel.xy;
    let base = base_colour(m, vec4<f32>(1.0), rel.xy, vec2<f32>(0.0), vec2<f32>(0.0), world_q, upp);
    if (m.flags & MF_LIT) == 0u {
        return vec4<f32>(base.rgb + m.emissive, 1.0);
    }
    return vec4<f32>(shade(rel, vec3<f32>(0.0, 0.0, 1.0), base.rgb, m, view.params.w, (m.flags & MF_RECEIVE) != 0u), 1.0);
}
