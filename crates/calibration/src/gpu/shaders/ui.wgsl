// UI ubershader for the calibration program. One vertex and one fragment program for every primitive kind,
// as the design draws one ordered stream with one pipeline (04c C2, C4, C5, C6).
//
// Taken from the design: the 32-byte Prim, the 80-byte RootGpu, the 40-byte InnerGpu, the view uniform, the
// instance index that names (arena block, prim), absolute inner / clip / root slots, the transform chain
// prim → inner → root, the snapping rules, the Edge construction and the three text paths with their
// selection in the vertex stage.
// Constructed here because the files that define them (02c §7, 02d §8) were outside the clean-room reading
// list: the contents of Style, ClipGpu, SurfaceGpu, FontInstGpu, GlyphInfo and RasterEntry (sizes as stated in
// 04c), and the arithmetic of each fragment class (rounded box with border, analytic shadow, capsule edge).

enable wgpu_binding_array;

struct Prim { a: vec4<f32>, colour: u32, style: u32, node: u32, clip: u32 }
struct PrimBlock { prims: array<Prim> }
struct RootGpu { cell: vec3<i32>, flags: u32, off: vec3<f32>, opacity: f32, m0: vec4<f32>, m1: vec4<f32>, m2: vec4<f32> }
struct InnerGpu { xf0: vec2<f32>, xf1: vec2<f32>, xf2: vec2<f32>, opacity: f32, flags: u32, root: u32, pad: u32 }
struct ClipGpu { rect: vec4<f32>, radii: vec4<f32>, extra: vec4<f32> }
struct StyleGpu { radii: vec4<f32>, border_colour: u32, border_width: f32, shadow_sigma: f32, flags: u32, shadow_box: vec4<f32>, extra: vec4<f32> }
struct SurfaceGpu { tex: u32, flags: u32, pad0: u32, pad1: u32, uv: vec4<f32> }
struct FontInstGpu { size: f32, inv_upem: f32, face: u32, pad: u32 }
struct GlyphInfoGpu { bbox: vec4<f32>, band_base: u32, nbands: u32, g_local: u32, pad: u32 }
struct RasterEntryGpu { xy: u32, wh: u32, bearing: u32, page_valid: u32 }
struct ViewGpu {
    cell: vec3<i32>, flags: u32,
    off: vec3<f32>, time: f32,
    rel_to_clip: mat4x4<f32>,
    viewport: vec4<f32>,
    px_per_unit: f32, px_per_logical: f32, exact_ctx: u32, depth_tex: u32,
    root_base: u32,
}

@group(0) @binding(0) var<uniform> view: ViewGpu;
@group(0) @binding(1) var<storage, read> blocks: binding_array<PrimBlock, 16>;
@group(0) @binding(2) var<storage, read> roots: array<RootGpu>;
@group(0) @binding(3) var<storage, read> inners: array<InnerGpu>;
@group(0) @binding(4) var<storage, read> clips: array<ClipGpu>;
@group(0) @binding(5) var<storage, read> styles: array<StyleGpu>;
@group(0) @binding(6) var<storage, read> surfaces: array<SurfaceGpu>;
@group(0) @binding(7) var<storage, read> font_insts: array<FontInstGpu>;
@group(0) @binding(8) var<storage, read> glyph_info: array<GlyphInfoGpu>;
@group(0) @binding(9) var<storage, read> exact_base: array<u32>;
@group(0) @binding(10) var<storage, read> ladder_base: array<u32>;
@group(0) @binding(11) var<storage, read> raster_entries: array<RasterEntryGpu>;
@group(0) @binding(12) var<storage, read> curves: array<vec4<f32>>;
@group(0) @binding(13) var<storage, read> bands: array<u32>;
// The bindless texture table lives in its own set: it is updated after bind, which Vulkan does not allow in a
// set that also holds a dynamic uniform buffer.
@group(1) @binding(0) var textures: binding_array<texture_2d<f32>, 64>;
@group(1) @binding(1) var samp_linear: sampler;
@group(1) @binding(2) var samp_nearest: sampler;

const KIND_RECT: u32 = 0u;
const KIND_SHADOW: u32 = 1u;
const KIND_GLYPH: u32 = 2u;
const KIND_IMAGE: u32 = 3u;
const KIND_SURFACE: u32 = 4u;
const KIND_LINE: u32 = 5u;
const KIND_EDGE: u32 = 6u;

// Prim flags occupy bits 5..11 of `style`; the StyleId is `style >> 12`.
const PF_ROOT_DIRECT: u32 = 0x20u;
const PF_OPAQUE: u32 = 0x40u;
const PF_OVER_EFFECT: u32 = 0x80u;
const PF_ARROW_A: u32 = 0x100u;
const PF_ARROW_B: u32 = 0x200u;

const RF_SPACE_VIEW_FRACTION: u32 = 1u;
const RF_HIDDEN: u32 = 2u;
const RF_CAPTURE_OK: u32 = 4u;
const RF_SCALED: u32 = 8u;
const RF_ROTATED: u32 = 16u;
const RF_PROJECTIVE: u32 = 32u;
const RF_GLIDE: u32 = 64u;
const RF_SCALING: u32 = 128u;

const IF_HIDDEN: u32 = 1u;
const IF_SCALED: u32 = 2u;
const IF_ROTATED: u32 = 4u;
const IF_SCALING: u32 = 8u;
const IF_SCREEN_SIZED: u32 = 16u;

const VF_AXIS_ALIGNED: u32 = 1u;
const VF_SPATIAL: u32 = 2u;
const VF_CAPTURE: u32 = 4u;
const VF_SCALING: u32 = 8u;
const VF_MOVING: u32 = 16u;

const SF_BORDER: u32 = 1u;

const MODE_EXACT: u32 = 0u;
const MODE_LADDER: u32 = 1u;
const MODE_CURVE: u32 = 2u;

const NONE: u32 = 0xFFFFFFFFu;
const MAX_FONT_INST: u32 = 64u;
const INV_ATLAS: f32 = 1.0 / 2048.0;

// Replaced by the program before compilation (three fragment variants).
const SHADOW_DISCARD: bool = /*SHADOW_DISCARD*/true;
const DISCARD_EMPTY: bool = /*DISCARD_EMPTY*/false;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    // Kind-specific interpolated coordinate: device px from the box centre (Rect, Shadow), atlas texels
    // (Glyph exact / ladder), em units (Glyph curve), uv (Surface, Image), along / across in px (Edge).
    @location(0) local: vec2<f32>,
    // Device px from the centre of the prim's clip (xy) and of the placement-level clip (zw).
    @location(1) clip_pos: vec4<f32>,
    @location(2) @interpolate(flat) colour: vec4<f32>,
    @location(3) @interpolate(flat) p0: vec4<f32>,
    @location(4) @interpolate(flat) p1: vec4<f32>,
    @location(5) @interpolate(flat) p2: vec4<f32>,
    // x: kind | mode << 8 | style flags << 16.  y, z: texture index, band base, band counts.
    @location(6) @interpolate(flat) ia: vec4<u32>,
    @location(7) @interpolate(flat) clip0: vec4<f32>,
    @location(8) @interpolate(flat) clip1: vec4<f32>,
}

fn i16_lo(v: u32) -> f32 { return f32(i32(v << 16u) >> 16u); }
fn i16_hi(v: u32) -> f32 { return f32(i32(v) >> 16u); }

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    var out: VsOut;
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));

    // Table load 1: the prim, addressed by (arena block, index in block).
    let prim = blocks[ii >> 17u].prims[ii & 0x1FFFFu];
    let kind = prim.style & 31u;
    let style_id = prim.style >> 12u;

    // Table load 2: the inner node, unless the prim names its root directly.
    var xf0 = vec2<f32>(1.0, 0.0);
    var xf1 = vec2<f32>(0.0, 1.0);
    var xf2 = vec2<f32>(0.0, 0.0);
    var opacity = 1.0;
    var iflags = 0u;
    var root_slot = prim.node;
    if ((prim.style & PF_ROOT_DIRECT) == 0u) {
        let inner = inners[prim.node];
        xf0 = inner.xf0;
        xf1 = inner.xf1;
        xf2 = inner.xf2;
        opacity = inner.opacity;
        iflags = inner.flags;
        root_slot = inner.root;
    }

    // Table load 3: the root.
    let root = roots[view.root_base + root_slot];
    let hidden = ((root.flags & RF_HIDDEN) != 0u) || ((iflags & IF_HIDDEN) != 0u)
        || (((view.flags & VF_CAPTURE) != 0u) && ((root.flags & RF_CAPTURE_OK) == 0u));
    if (hidden) {
        out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    opacity = opacity * root.opacity;

    // Origin: exact small difference of cells, then the offsets inside the cells.
    let rel = vec3<f32>(root.cell - view.cell) * 64.0 + (root.off - view.off);
    let centre = view.viewport.xy + 0.5 * view.viewport.zw;
    var o_dev = centre + rel.xy * view.px_per_unit;
    if ((root.flags & RF_SPACE_VIEW_FRACTION) != 0u) {
        o_dev = view.viewport.xy + root.off.xy * view.viewport.zw;
    }

    let axis_aligned = (view.flags & VF_AXIS_ALIGNED) != 0u;
    let snap_root = axis_aligned && ((view.flags & VF_SCALING) == 0u)
        && ((root.flags & (RF_SCALED | RF_ROTATED | RF_PROJECTIVE | RF_SCALING | RF_GLIDE)) == 0u);
    let snap_label = axis_aligned && ((root.flags & RF_GLIDE) == 0u);
    let exactable = snap_root && ((iflags & (IF_SCALED | IF_ROTATED | IF_SCALING)) == 0u);
    let in_motion = ((view.flags & (VF_SCALING | VF_MOVING)) != 0u)
        || ((root.flags & (RF_GLIDE | RF_SCALING)) != 0u) || ((iflags & IF_SCALING) != 0u);
    let screen_sized = (iflags & IF_SCREEN_SIZED) != 0u;
    if (snap_root || (screen_sized && snap_label)) {
        o_dev = round(o_dev);
    }

    // Device px per item-local unit along the item's two axes, and the scalar scale used for sizes.
    var lin0 = root.m0.xy * view.px_per_unit;
    var lin1 = root.m1.xy * view.px_per_unit;
    let s_root = view.px_per_unit * root.m1.w;
    var s = s_root;
    if ((iflags & IF_SCALED) != 0u) {
        s = s * length(xf0);
    }
    if (screen_sized) {
        lin0 = vec2<f32>(view.px_per_logical, 0.0);
        lin1 = vec2<f32>(0.0, view.px_per_logical);
        s = view.px_per_logical;
    }

    var dev = vec2<f32>(0.0, 0.0);
    var local = vec2<f32>(0.0, 0.0);
    var p0 = vec4<f32>(0.0);
    var p1 = vec4<f32>(0.0);
    var p2 = vec4<f32>(0.0);
    var ia = vec4<u32>(kind, 0u, 0u, 0u);
    let colour = unpack4x8unorm(prim.colour) * opacity;

    switch kind {
        case 2u {
            // ── Glyph: path selection per glyph (04c C6.3) ──────────────────────────────────────────────
            let slot = bitcast<u32>(prim.a.z);
            let fi_index = bitcast<u32>(prim.a.w);
            let fi = font_insts[fi_index];
            let gi = glyph_info[slot];
            let ppem = fi.size * s;
            if (ppem < 3.5) {
                out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
                return out;
            }
            let gq = xf0 * prim.a.x + xf1 * prim.a.y + xf2;
            let g_dev = o_dev + lin0 * gq.x + lin1 * gq.y;
            var done = false;

            if ((exactable || (screen_sized && snap_label)) && ppem <= 64.0) {
                let base = exact_base[view.exact_ctx * MAX_FONT_INST + fi_index];
                if (base != NONE) {
                    var bin = u32(floor(fract(g_dev.x) * 4.0 + 0.5));
                    var px = floor(g_dev.x);
                    if (bin > 3u) {
                        bin = 0u;
                        px = px + 1.0;
                    }
                    let gy = round(g_dev.y);
                    let e = raster_entries[base + gi.g_local * 4u + bin];
                    if ((e.page_valid & 0x10000u) != 0u) {
                        let wh = vec2<f32>(f32(e.wh & 0xFFFFu), f32(e.wh >> 16u));
                        let tl = vec2<f32>(px + i16_lo(e.bearing), gy - i16_hi(e.bearing));
                        dev = tl + corner * wh;
                        local = vec2<f32>(f32(e.xy & 0xFFFFu), f32(e.xy >> 16u)) + corner * wh;
                        ia = vec4<u32>(kind | (MODE_EXACT << 8u), e.page_valid & 0xFFFFu, 0u, 0u);
                        done = true;
                    }
                }
            }
            if (!done && (in_motion || (exactable && ppem <= 64.0))) {
                let j = u32(clamp(round(2.0 * log2(ppem / 5.656854)), 0.0, 7.0));
                let base = ladder_base[fi.face * 8u + j];
                if (base != NONE) {
                    let e = raster_entries[base + gi.g_local];
                    if ((e.page_valid & 0x10000u) != 0u) {
                        let bucket = 5.656854 * exp2(f32(j) * 0.5);
                        // Quad: the glyph's box at this size plus one device pixel; uv: the bucket raster scaled.
                        let pad = 1.0 / ppem;
                        let em = mix(gi.bbox.xy, gi.bbox.zw, corner) + (corner * 2.0 - vec2<f32>(1.0)) * pad;
                        let off = em * (fi.size * fi.inv_upem);
                        let offq = xf0 * off.x + xf1 * off.y;
                        dev = g_dev + lin0 * offq.x + lin1 * offq.y;
                        let origin_texel = vec2<f32>(f32(e.xy & 0xFFFFu), f32(e.xy >> 16u)) - vec2<f32>(i16_lo(e.bearing), -i16_hi(e.bearing));
                        local = origin_texel + em * bucket;
                        ia = vec4<u32>(kind | (MODE_LADDER << 8u), e.page_valid & 0xFFFFu, 0u, 0u);
                        done = true;
                    }
                }
            }
            if (!done) {
                // Curves: the glyph's box plus one device pixel; the varying is in em units.
                let pad = 1.0 / ppem;
                let em = mix(gi.bbox.xy, gi.bbox.zw, corner) + (corner * 2.0 - vec2<f32>(1.0)) * pad;
                let off = em * (fi.size * fi.inv_upem);
                let offq = xf0 * off.x + xf1 * off.y;
                dev = g_dev + lin0 * offq.x + lin1 * offq.y;
                local = em;
                let nh = f32(gi.nbands & 0xFFFFu);
                let nv = f32(gi.nbands >> 16u);
                p0 = vec4<f32>(gi.bbox.xy, nv / max(gi.bbox.z - gi.bbox.x, 1e-6), nh / max(gi.bbox.w - gi.bbox.y, 1e-6));
                ia = vec4<u32>(kind | (MODE_CURVE << 8u), gi.band_base, gi.nbands, 0u);
            }
        }
        case 6u {
            // ── Edge: both ends computed from two roots (04c C5) ───────────────────────────────────────
            let rb = roots[view.root_base + prim.clip];
            if ((rb.flags & RF_HIDDEN) != 0u) {
                out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
                return out;
            }
            let relb = vec3<f32>(rb.cell - view.cell) * 64.0 + (rb.off - view.off);
            let ob_dev = centre + relb.xy * view.px_per_unit;
            let mb0 = rb.m0.xy * view.px_per_unit;
            let mb1 = rb.m1.xy * view.px_per_unit;
            let ca = o_dev + lin0 * prim.a.x + lin1 * prim.a.y;
            let cb = ob_dev + mb0 * prim.a.z + mb1 * prim.a.w;
            let dir = cb - ca;
            let dist = length(dir);
            let u = dir / max(dist, 1e-6);
            // Exit of the ray from each box, in that box's own axes.
            let la = vec2<f32>(length(lin0), length(lin1));
            let lb = vec2<f32>(length(mb0), length(mb1));
            let ta = min(prim.a.x * la.x / max(abs(dot(u, lin0)) / la.x, 1e-6), prim.a.y * la.y / max(abs(dot(u, lin1)) / la.y, 1e-6));
            let tb = min(prim.a.z * lb.x / max(abs(dot(u, mb0)) / lb.x, 1e-6), prim.a.w * lb.y / max(abs(dot(u, mb1)) / lb.y, 1e-6));
            let seg = dist - ta - tb;
            if (seg < 4.0) {
                out.pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
                return out;
            }
            let pa = ca + u * ta;
            let style = styles[style_id];
            let hw = max(style.border_width * view.px_per_unit, 1.0) * 0.5;
            let arrow = vec2<f32>(style.extra.x, style.extra.y) * view.px_per_unit;
            // The rectangle exactly as specified: half-width = max(width, 1 px) / 2 + 1 px.
            let quad_hw = hw + 1.0;
            let n = vec2<f32>(-u.y, u.x);
            let along = mix(-hw - 1.0, seg + hw + 1.0, corner.x);
            let across = (corner.y * 2.0 - 1.0) * quad_hw;
            dev = pa + u * along + n * across;
            local = vec2<f32>(along, across);
            p0 = vec4<f32>(seg, hw, arrow.x, arrow.y);
            ia = vec4<u32>(kind | ((prim.style & (PF_ARROW_A | PF_ARROW_B)) << 8u), 0u, 0u, 0u);
        }
        default {
            // ── Rect, Shadow, Image, Surface: x, y, w, h in the space of `node` ────────────────────────
            let c = prim.a.xy + corner * prim.a.zw;
            let q = xf0 * c.x + xf1 * c.y + xf2;
            dev = o_dev + lin0 * q.x + lin1 * q.y;
            if (kind == KIND_SURFACE || kind == KIND_IMAGE) {
                let surf = surfaces[style_id];
                local = mix(surf.uv.xy, surf.uv.zw, corner);
                ia = vec4<u32>(kind, surf.tex, 0u, 0u);
            } else {
                // Table load 4: the style.
                let style = styles[style_id];
                if (kind == KIND_SHADOW) {
                    // `local` is measured from the centre of the shadow, which is the item's box moved by the
                    // shadow offset (style.extra.xy); p1.xy carries the offset for the discard test.
                    let bc = style.shadow_box.xy + 0.5 * style.shadow_box.zw + style.extra.xy;
                    local = (c - bc) * s;
                    p0 = vec4<f32>(0.5 * style.shadow_box.zw * s, style.shadow_sigma * s, style.radii.x * s);
                    p1 = vec4<f32>(style.extra.xy * s, 0.0, 0.0);
                } else {
                    local = (corner - vec2<f32>(0.5)) * prim.a.zw * s;
                    p0 = vec4<f32>(0.5 * prim.a.zw * s, style.border_width * s, 0.0);
                    p1 = style.radii * s;
                    p2 = unpack4x8unorm(style.border_colour) * opacity;
                    ia = vec4<u32>(kind | (style.flags << 16u), 0u, 0u, 0u);
                }
            }
        }
    }

    // Clips: the prim's own and the placement-level one. Rectangles are in item-local units.
    var clip_pos = vec4<f32>(0.0);
    var clip0 = vec4<f32>(0.0);
    var clip1 = vec4<f32>(0.0);
    if (prim.clip != 0u && kind != KIND_EDGE) {
        let c = clips[prim.clip];
        let cc = c.rect.xy + 0.5 * c.rect.zw;
        let c_dev = o_dev + lin0 * cc.x + lin1 * cc.y;
        clip_pos = vec4<f32>(dev - c_dev, clip_pos.zw);
        clip0 = vec4<f32>(0.5 * c.rect.zw * s_root, c.radii.x * s_root, 1.0);
    }
    let root_clip = bitcast<u32>(root.m0.w);
    if (root_clip != 0u && kind != KIND_EDGE) {
        let c = clips[root_clip];
        let cc = c.rect.xy + 0.5 * c.rect.zw;
        let c_dev = o_dev + lin0 * cc.x + lin1 * cc.y;
        clip_pos = vec4<f32>(clip_pos.xy, dev - c_dev);
        clip1 = vec4<f32>(0.5 * c.rect.zw * s_root, c.radii.x * s_root, 1.0);
    }

    let ndc = (dev - view.viewport.xy) / view.viewport.zw * 2.0 - vec2<f32>(1.0);
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.local = local;
    out.clip_pos = clip_pos;
    out.colour = colour;
    out.p0 = p0;
    out.p1 = p1;
    out.p2 = p2;
    out.ia = ia;
    out.clip0 = clip0;
    out.clip1 = clip1;
    return out;
}

// ── fragment stage ──────────────────────────────────────────────────────────────────────────────────────────

fn sd_round_box(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - half + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn erf2(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    var y = vec2<f32>(1.0) + (vec2<f32>(0.278393) + (vec2<f32>(0.230389) + 0.078108 * (a * a)) * a) * a;
    y = y * y;
    return s - s / (y * y);
}

// Gaussian-blurred rounded box: closed form along x, four Gaussian-weighted samples along y.
fn shadow_x(x: f32, y: f32, sigma: f32, corner: f32, half: vec2<f32>) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = vec2<f32>(0.5) + 0.5 * erf2((vec2<f32>(x) + vec2<f32>(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

fn gauss(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.50662827 * sigma);
}

fn shadow_cov(p: vec2<f32>, half: vec2<f32>, sigma: f32, corner: f32) -> f32 {
    let low = p.y - half.y;
    let high = p.y + half.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let step = (end - start) / 4.0;
    let y0 = start + step * 0.5;
    let y1 = y0 + step;
    let y2 = y1 + step;
    let y3 = y2 + step;
    var value = shadow_x(p.x, p.y - y0, sigma, corner, half) * gauss(y0, sigma);
    value += shadow_x(p.x, p.y - y1, sigma, corner, half) * gauss(y1, sigma);
    value += shadow_x(p.x, p.y - y2, sigma, corner, half) * gauss(y2, sigma);
    value += shadow_x(p.x, p.y - y3, sigma, corner, half) * gauss(y3, sigma);
    return value * step;
}

// Analytic coverage of a glyph from its quadratic outline curves, with band lookup: one ray along +x through
// the horizontal band of the sample, one ray along +y through its vertical band (the published Slug method).
fn curve_cov(em: vec2<f32>, ppe: vec2<f32>, band_base: u32, nb: u32, bmin: vec2<f32>, bscale: vec2<f32>) -> f32 {
    let nh = nb & 0xFFFFu;
    let nv = nb >> 16u;
    let bi = vec2<u32>(clamp((em - bmin) * bscale, vec2<f32>(0.0), vec2<f32>(f32(nv) - 1.0, f32(nh) - 1.0)));

    var xcov = 0.0;
    var xwgt = 0.0;
    let hh = bands[band_base + bi.y];
    let hcount = hh >> 20u;
    let hoff = band_base + (hh & 0xFFFFFu);
    for (var k = 0u; k < hcount; k++) {
        let ci = bands[hoff + k];
        let p12 = curves[ci] - vec4<f32>(em, em);
        let p3 = curves[ci + 1u].xy - em;
        if (max(max(p12.x, p12.z), p3.x) * ppe.x < -0.5) {
            break;
        }
        let code = (0x2E74u >> (select(0u, 2u, p12.y > 0.0) + select(0u, 4u, p12.w > 0.0) + select(0u, 8u, p3.y > 0.0))) & 3u;
        if (code != 0u) {
            let ax = p12.x - p12.z * 2.0 + p3.x;
            let ay = p12.y - p12.w * 2.0 + p3.y;
            let bx = p12.x - p12.z;
            let by = p12.y - p12.w;
            let ra = 1.0 / ay;
            let d = sqrt(max(by * by - ay * p12.y, 0.0));
            var t1 = (by - d) * ra;
            var t2 = (by + d) * ra;
            if (abs(ay) < 1.0 / 65536.0) {
                t1 = p12.y * 0.5 / by;
                t2 = t1;
            }
            let x1 = ((ax * t1 - bx * 2.0) * t1 + p12.x) * ppe.x;
            let x2 = ((ax * t2 - bx * 2.0) * t2 + p12.x) * ppe.x;
            if ((code & 1u) != 0u) {
                xcov += saturate(x1 + 0.5);
                xwgt = max(xwgt, saturate(1.0 - abs(x1) * 2.0));
            }
            if (code > 1u) {
                xcov -= saturate(x2 + 0.5);
                xwgt = max(xwgt, saturate(1.0 - abs(x2) * 2.0));
            }
        }
    }

    var ycov = 0.0;
    var ywgt = 0.0;
    let vh = bands[band_base + nh + bi.x];
    let vcount = vh >> 20u;
    let voff = band_base + (vh & 0xFFFFFu);
    for (var k = 0u; k < vcount; k++) {
        let ci = bands[voff + k];
        let p12 = curves[ci] - vec4<f32>(em, em);
        let p3 = curves[ci + 1u].xy - em;
        if (max(max(p12.y, p12.w), p3.y) * ppe.y < -0.5) {
            break;
        }
        let code = (0x2E74u >> (select(0u, 2u, p12.x > 0.0) + select(0u, 4u, p12.z > 0.0) + select(0u, 8u, p3.x > 0.0))) & 3u;
        if (code != 0u) {
            let ax = p12.x - p12.z * 2.0 + p3.x;
            let ay = p12.y - p12.w * 2.0 + p3.y;
            let bx = p12.x - p12.z;
            let by = p12.y - p12.w;
            let ra = 1.0 / ax;
            let d = sqrt(max(bx * bx - ax * p12.x, 0.0));
            var t1 = (bx - d) * ra;
            var t2 = (bx + d) * ra;
            if (abs(ax) < 1.0 / 65536.0) {
                t1 = p12.x * 0.5 / bx;
                t2 = t1;
            }
            let y1 = ((ay * t1 - by * 2.0) * t1 + p12.y) * ppe.y;
            let y2 = ((ay * t2 - by * 2.0) * t2 + p12.y) * ppe.y;
            if ((code & 1u) != 0u) {
                ycov -= saturate(y1 + 0.5);
                ywgt = max(ywgt, saturate(1.0 - abs(y1) * 2.0));
            }
            if (code > 1u) {
                ycov += saturate(y2 + 0.5);
                ywgt = max(ywgt, saturate(1.0 - abs(y2) * 2.0));
            }
        }
    }

    let blended = abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0);
    return saturate(max(blended, min(abs(xcov), abs(ycov))));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let kind = in.ia.x & 31u;
    // Derivatives are taken once, outside the branches: curve text and rotated content need them.
    let fw = fwidth(in.local);
    var col = in.colour;
    var cov = 1.0;

    switch kind {
        case 0u {
            // Rect: rounded box with per-corner radii and an optional border.
            let radii = in.p1;
            let rx = select(radii.xw, radii.yz, in.local.x > 0.0);
            let r = select(rx.x, rx.y, in.local.y > 0.0);
            let d = sd_round_box(in.local, in.p0.xy, r);
            cov = saturate(0.5 - d);
            if (((in.ia.x >> 16u) & SF_BORDER) != 0u) {
                let inside = saturate(0.5 - (d + in.p0.z));
                col = mix(in.p2, in.colour, inside);
            }
        }
        case 1u {
            // Shadow: fragments under the item's own opaque box, inset by the corner radius, are discarded.
            if (SHADOW_DISCARD && all(abs(in.local + in.p1.xy) < in.p0.xy - vec2<f32>(in.p0.w))) {
                discard;
            }
            cov = shadow_cov(in.local, in.p0.xy, in.p0.z, in.p0.w);
        }
        case 2u {
            let mode = (in.ia.x >> 8u) & 3u;
            if (mode == MODE_CURVE) {
                let ppe = vec2<f32>(1.0) / max(fw, vec2<f32>(1e-7));
                cov = curve_cov(in.local, ppe, in.ia.y, in.ia.z, in.p0.xy, in.p0.zw);
            } else {
                cov = textureSampleLevel(textures[in.ia.y], samp_linear, in.local * INV_ATLAS, 0.0).r;
            }
        }
        case 3u, 4u {
            col = textureSampleLevel(textures[in.ia.y], samp_linear, in.local, 0.0) * in.colour;
        }
        case 6u {
            // Edge: capsule along the segment, united with a triangle at end B when it carries an arrow.
            let seg = in.p0.x;
            let hw = in.p0.y;
            let dx = in.local.x - clamp(in.local.x, 0.0, seg);
            var d = length(vec2<f32>(dx, in.local.y)) - hw;
            if (((in.ia.x >> 8u) & PF_ARROW_B) != 0u) {
                let al = in.p0.z;
                let ah = in.p0.w;
                let q = vec2<f32>(seg - in.local.x, abs(in.local.y));
                let slope = (q.y * al - q.x * ah) * inverseSqrt(al * al + ah * ah);
                let dt = max(max(slope, q.x - al), -q.x);
                d = min(d, dt);
            }
            cov = saturate(0.5 - d);
        }
        default {}
    }

    if (in.clip0.w > 0.0) {
        cov = cov * saturate(0.5 - sd_round_box(in.clip_pos.xy, in.clip0.xy, in.clip0.z));
    }
    if (in.clip1.w > 0.0) {
        cov = cov * saturate(0.5 - sd_round_box(in.clip_pos.zw, in.clip1.xy, in.clip1.z));
    }
    let result = col * cov;
    if (DISCARD_EMPTY && result.a <= 0.0) {
        discard;
    }
    return result;
}

// ── canvas background: a procedural full-view triangle ─────────────────────────────────────────────────────

struct GridOut {
    @builtin(position) pos: vec4<f32>,
}

@vertex
fn vs_grid(@builtin(vertex_index) vi: u32) -> GridOut {
    var out: GridOut;
    let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
    out.pos = vec4<f32>(p * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
    return out;
}

@fragment
fn fs_grid(in: GridOut) -> @location(0) vec4<f32> {
    // World position of the fragment: view-relative, plus the cell part folded into one major period so the
    // pattern stays exact far from the origin.
    let major = 320.0;
    let minor = 32.0;
    let ppu = view.px_per_unit;
    let rel = (in.pos.xy - view.viewport.xy - 0.5 * view.viewport.zw) / ppu + view.off.xy;
    let w = rel + vec2<f32>(view.cell.xy % vec2<i32>(5, 5)) * 64.0;
    let dm = abs(fract(w / minor + vec2<f32>(0.5)) - vec2<f32>(0.5)) * (minor * ppu);
    let dj = abs(fract(w / major + vec2<f32>(0.5)) - vec2<f32>(0.5)) * (major * ppu);
    let line_minor = 1.0 - saturate(min(dm.x, dm.y));
    let line_major = 1.0 - saturate(min(dj.x, dj.y) - 0.5);
    let fade = saturate((minor * ppu - 4.0) / 8.0);
    let a = max(line_minor * 0.22 * fade, line_major * 0.45);
    let bg = vec3<f32>(0.075, 0.078, 0.090);
    let ink = vec3<f32>(0.42, 0.45, 0.52);
    return vec4<f32>(mix(bg, ink, a), 1.0);
}

// Baseline: a constant colour through the same vertex stage, to show the write (and blend) cost alone.
@fragment
fn fs_flat(in: VsOut) -> @location(0) vec4<f32> {
    return in.colour;
}
