// The ubershader: one pipeline for every instanced-quad primitive (design: 04c C5, C6.3; 02d §8.2).
//
// A draw carries no parameters. A primitive names its whole transform chain by absolute slots:
//     prim -> inner -> root          (invariant G2)
// and the arena block is in the instance index:
//     prim = blocks[instance >> 17].prims[instance & 0x1FFFF]
//
// Every struct mirrors a `#[repr(C)]` struct in `src/scene/types.rs`. `src/gpu/shaders.rs`
// asserts at start-up that both sides agree on the sizes.
//
// All geometry is resolved to device pixels in the vertex stage; the fragment stage works in
// device pixels only, reads no table and takes no screen derivative.

enable wgpu_binding_array;

// ── layouts ────────────────────────────────────────────────────────────────────────────────────

struct Prim {
    a: vec4<f32>,
    colour: u32,
    style: u32,
    node: u32,
    clip: u32,
}
struct PrimBlock {
    prims: array<Prim>,
}
struct RootGpu {
    cell: vec3<i32>,
    flags: u32,
    off: vec3<f32>,
    opacity: f32,
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
}
struct InnerGpu {
    c0: vec2<f32>,
    c1: vec2<f32>,
    t: vec2<f32>,
    opacity: f32,
    flags: u32,
    root: u32,
    pad: u32,
}
struct ClipGpu {
    rect: vec4<f32>,
    radii: vec4<f32>,
    node: u32,
    parent: u32,
    kind: u32,
    mask: u32,
}
struct Style {
    radii: vec4<f32>,
    border: vec4<f32>,
    colour2: u32,
    tex: u32,
    params: vec2<f32>,
    uv_xf: vec4<f32>,
}
struct SurfaceGpu {
    tex: u32,
    alpha: f32,
    size: u32,
    levels: u32,
    uv0: vec2<f32>,
    uv1: vec2<f32>,
    uv2: vec2<f32>,
    pad: vec2<u32>,
}
struct FontInstGpu {
    size: f32,
    inv_upem: f32,
    face: u32,
    flags: u32,
}
struct GlyphInfo {
    curves_at: u32,
    bands_at: u32,
    bbox_lo: u32,
    bbox_hi: u32,
    g_local: u32,
}
struct RasterEntry {
    page_xy: u32,
    wh: u32,
    bearing: u32,
    valid: u32,
}
struct ViewGpu {
    cell: vec3<i32>,
    flags: u32,
    off: vec3<f32>,
    time: f32,
    rel_to_clip: mat4x4<f32>,
    viewport: vec4<f32>,
    px_per_unit: f32,
    px_per_logical: f32,
    exact_ctx: u32,
    depth_tex: u32,
    root_base: u32,
    label_ctx: u32,
    text_mode: u32,
    // Spatial views: device px of the view → texels of its world layer (the layer's scale `s`).
    world_scale: f32,
    door: array<vec4<f32>, 6>,
    openings: array<vec4<f32>, 9>,
}

// ── bindings (set 0; numbers shared with src/gpu/bindings.rs) ──────────────────────────────────

@group(0) @binding(0) var<storage, read> blocks: binding_array<PrimBlock, 64>;
@group(0) @binding(1) var<storage, read> roots: array<RootGpu>;
@group(0) @binding(2) var<storage, read> inners: array<InnerGpu>;
@group(0) @binding(3) var<storage, read> clips: array<ClipGpu>;
@group(0) @binding(4) var<storage, read> styles: array<Style>;
@group(0) @binding(5) var<storage, read> font_insts: array<FontInstGpu>;
@group(0) @binding(6) var<storage, read> glyph_info: array<GlyphInfo>;
@group(0) @binding(7) var<storage, read> exact_base: array<u32>;
@group(0) @binding(8) var<storage, read> raster_entries: array<RasterEntry>;
@group(0) @binding(9) var<storage, read> ladder_base: array<u32>;
@group(0) @binding(10) var atlas: texture_2d_array<f32>;
@group(0) @binding(11) var atlas_samp: sampler;
@group(0) @binding(12) var<uniform> view: ViewGpu;
@group(0) @binding(13) var<storage, read> surfaces: array<SurfaceGpu>;
@group(0) @binding(14) var<storage, read> curve_base: array<u32>;
@group(0) @binding(15) var<storage, read> curves: array<u32>;
// Program buffers, shared-memory windows, Content's images; element 0 is empty (C7).
@group(0) @binding(16) var surface_tex: binding_array<texture_2d<f32>, 4096>;
// Trilinear over every level, clamped to the edge.
@group(0) @binding(17) var tex_samp: sampler;

// ── constants (shared with src/scene/types.rs) ─────────────────────────────────────────────────

const KIND_RECT: u32 = 0u;
const KIND_SHADOW: u32 = 1u;
const KIND_GLYPH: u32 = 2u;
const KIND_IMAGE: u32 = 3u;
const KIND_SURFACE: u32 = 4u;
const KIND_LINE: u32 = 5u;
const KIND_EDGE: u32 = 6u;
const KIND_PICKER_HSV: u32 = 8u;
const KIND_PICKER_HUE: u32 = 9u;
const KIND_SCRIM: u32 = 10u;

// Classes of prims a pipeline may be specialised to (`PRIM_CLASS`, set by the Stage when it
// translates this file; DR-30): every prim, the edge stream's arrows, the proxy stream's boxes. A
// command of a class names it by its first vertex (`CLASS_FIRST_*`; `EDGE_STRIP_FIRST` for arrows).
const CLASS_ALL: u32 = 0u;
const CLASS_EDGES: u32 = 1u;
const CLASS_RECTS: u32 = 2u;
const CLASS_FIRST_RECTS: u32 = 32u;
// A `Rect` drawn from this first vertex takes the ring form (`DrawCmd::rings`, the marks stream,
// DR-56): its border alone, ten vertices of a strip around the box.
const RING_STRIP_FIRST: u32 = 48u;

const PF_ROOT_DIRECT: u32 = 1u;
const PF_ARROW_A: u32 = 8u;
const PF_ARROW_B: u32 = 16u;
// A Stage-encoded glyph at a constant device size: with ROOT_DIRECT only, as under a SCREEN_SIZED
// inner node (`scene::types::stage_prim_flags`; the Stage's summaries of dormant cards, DR-63).
const PF_SCREEN_SIZED: u32 = 32u;
const PF_ROOT_SCREEN: u32 = 33u;
const PF_ALPHA_MASK: u32 = 64u;

const RF_VIEW_FRACTION: u32 = 1u;
const RF_HIDDEN: u32 = 2u;
const RF_CAPTURE_OK: u32 = 4u;
const RF_SCALED: u32 = 8u;
const RF_ROTATED: u32 = 16u;
const RF_PROJECTIVE: u32 = 32u;
const RF_GLIDE: u32 = 64u;
const RF_SCALING: u32 = 128u;
const IF_SCREEN_SIZED: u32 = 256u;

const VF_AXIS_ALIGNED: u32 = 1u;
const VF_SPATIAL: u32 = 2u;
const VF_CAPTURE: u32 = 4u;
const VF_SCALING: u32 = 8u;
const VF_MOVING: u32 = 16u;
const VF_NO_SHADOW: u32 = 32u;
// A store miniature (a preview that builds its part): every border at least `PREVIEW_MIN_LINE`
// device px, as the old store's scaled copy drew them; a box with a border colour and no border
// width too (the Square's frame at "Sand border thickness" 0). `PREVIEW_LINES` is set where the source is
// translated, off while its gate is closed (render's DR-89).
const VF_PREVIEW_LINES: u32 = 64u;
const PREVIEW_MIN_LINE: f32 = 0.6;
const PREVIEW_LINES: bool = false;
// A store miniature's text drawn down to `PREVIEW_MIN_PPEM` device px per em (the old store copy
// drew its ~3 px text): `PREVIEW_TEXT` is set where the source is translated, off while its gate is
// closed (render's DR-89). Elsewhere glyphs under 3.5 px per em are culled.
const VF_PREVIEW_TEXT: u32 = 128u;
const PREVIEW_MIN_PPEM: f32 = 1.0;
const PREVIEW_TEXT: bool = false;
// A prim's clip cut by the clips around it (`ClipGpu.parent`: a box that clips inside a scroll
// area, cut by the area's viewport too), at most `CLIP_CHAIN_MAX` of them: `CLIP_CHAIN` is set
// where the source is translated, off while its gate is closed (render's DR-89).
const CLIP_CHAIN: bool = false;
const CLIP_CHAIN_MAX: u32 = 8u;

// Surface record flags (SurfaceGpu.tex >> 16).
const SURF_SRGB: u32 = 1u;
const SURF_OPAQUE: u32 = 2u;

const NONE: u32 = 0xFFFFFFFFu;
const MAX_FONT_INST: u32 = 256u;
const ATLAS_INV: f32 = 0.00048828125; // 1 / 2048

// Fragment modes (VsOut.info.y).
const MODE_SOLID: u32 = 0u;        // rect, scrim
const MODE_SHADOW: u32 = 1u;
const MODE_GLYPH_ATLAS: u32 = 2u;  // EXACT and LADDER: one atlas sample
const MODE_SEGMENT: u32 = 3u;      // line, edge
const MODE_GLYPH_CURVE: u32 = 4u;  // CURVE: analytic coverage from the glyph's curves
const MODE_TEXTURE: u32 = 5u;      // image, program surface: one texture sample
const MODE_ALPHA_MASK: u32 = 8u;
const MODE_PICKER: u32 = 6u;       // colour pickers: the colour computed per fragment (05k)

// Text path forcing (view.text_mode; `stage::TextMode`): measurements only.
const TM_AUTO: u32 = 0u;
const TM_EXACT: u32 = 1u;
const TM_LADDER: u32 = 2u;
const TM_CURVE: u32 = 3u;
const TM_NONE: u32 = 4u;

// Device px per em of the eight ladder buckets: 64 · 2^(−(7 − j)/2) (C6.2).
const LADDER_PPEM = array<f32, 8>(5.656854, 8.0, 11.313708, 16.0, 22.627417, 32.0, 45.254834, 64.0);

// ── stage interface ────────────────────────────────────────────────────────────────────────────

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    // xy: device px from the shape centre, in the shape's own axes. Glyph: atlas texel position.
    @location(0) local: vec2<f32>,
    // xy: px from the centre of the item-level clip; zw: px from the centre of the placement clip.
    @location(1) clip_pos: vec4<f32>,
    // Half size in px (xy); z, w by mode. Segment: x = length, y = half width, z = arrow A, w = arrow B.
    @location(2) @interpolate(flat) shape: vec4<f32>,
    @location(3) @interpolate(flat) radii: vec4<f32>,
    // Rect: border widths in px. Shadow: offset.xy, sigma, spread in px.
    @location(4) @interpolate(flat) border: vec4<f32>,
    @location(5) @interpolate(flat) colour: vec4<f32>,
    @location(6) @interpolate(flat) colour2: vec4<f32>,
    // Half size in px (xy), corner radius in px (z), enabled (w).
    @location(7) @interpolate(flat) clip_a: vec4<f32>,
    @location(8) @interpolate(flat) clip_b: vec4<f32>,
    // x: kind, y: mode, z: atlas page, w: spare.
    @location(9) @interpolate(flat) info: vec4<u32>,
    // The clips around the item-level one (`CLIP_CHAIN`): px from their centre, and as `clip_a`.
    @location(10) clip_pos_c: vec2<f32>,
    @location(11) @interpolate(flat) clip_c: vec4<f32>,
}

// Device frame of a node: where its origin lands and what one local unit is, in device px
// relative to the view's viewport.
struct Frame {
    o: vec2<f32>,
    bx: vec2<f32>,
    by: vec2<f32>,
}

fn unpack_colour(c: u32) -> vec4<f32> {
    return vec4<f32>(f32(c & 255u), f32((c >> 8u) & 255u), f32((c >> 16u) & 255u), f32(c >> 24u)) * (1.0 / 255.0);
}

fn round_half_up(v: vec2<f32>) -> vec2<f32> {
    return floor(v + vec2<f32>(0.5, 0.5));
}

// Device position of a root's origin. Exact small difference first, then the view (C5).
fn root_origin(root: RootGpu) -> vec2<f32> {
    if (root.flags & RF_VIEW_FRACTION) != 0u {
        return root.off.xy * view.viewport.zw;
    }
    let rel = vec3<f32>(root.cell - view.cell) * 64.0 + (root.off - view.off);
    let c = view.rel_to_clip * vec4<f32>(rel, 1.0);
    return (c.xy / c.w * 0.5 + vec2<f32>(0.5, 0.5)) * view.viewport.zw;
}

// Device px per item-local unit along the root's two axes.
fn root_axes(root: RootGpu) -> mat2x2<f32> {
    if (root.flags & RF_VIEW_FRACTION) != 0u {
        return mat2x2<f32>(root.m0.xy * view.px_per_logical, root.m1.xy * view.px_per_logical);
    }
    let jx = view.rel_to_clip[0].xy * 0.5 * view.viewport.zw;
    let jy = view.rel_to_clip[1].xy * 0.5 * view.viewport.zw;
    return mat2x2<f32>(jx * root.m0.x + jy * root.m0.y, jx * root.m1.x + jy * root.m1.y);
}

// Whole-pixel rule for a root: depends on view and root only, so every prim of an item agrees.
fn snaps_root(root_flags: u32) -> bool {
    return (view.flags & VF_AXIS_ALIGNED) != 0u && (view.flags & VF_SCALING) == 0u
        && (root_flags & (RF_SCALED | RF_ROTATED | RF_PROJECTIVE | RF_SCALING | RF_GLIDE)) == 0u;
}

fn to_clip(dev: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(dev / view.viewport.zw * 2.0 - vec2<f32>(1.0, 1.0), 0.0, 1.0);
}

// Position of device point `dev` in the px frame centred on `rect` of the node whose frame is `f`.
fn clip_coords(dev: vec2<f32>, f: Frame, rect: vec4<f32>) -> vec2<f32> {
    let det = f.bx.x * f.by.y - f.bx.y * f.by.x;
    let inv = 1.0 / det;
    let d = dev - f.o;
    let l = vec2<f32>((d.x * f.by.y - d.y * f.by.x) * inv, (d.y * f.bx.x - d.x * f.bx.y) * inv);
    let c = rect.xy + rect.zw * 0.5;
    return (l - c) * vec2<f32>(length(f.bx), length(f.by));
}

fn clip_params(f: Frame, clip: ClipGpu) -> vec4<f32> {
    let s = vec2<f32>(length(f.bx), length(f.by));
    return vec4<f32>(clip.rect.zw * 0.5 * s, clip.radii.x * min(s.x, s.y), 1.0);
}

// The clips around a prim's own (`CLIP_CHAIN`), from clip slot `first` (its own clip's parent)
// outward: `first` with its rectangle cut by every clip further out, each taken as its bounding box
// in `first`'s node space (exact for nodes that are not turned against each other, as a card's
// are), its corner radius kept while nothing further out cuts it. Empty: a negative size, so
// nothing passes.
fn clip_chain(first: u32) -> ClipGpu {
    var c = clips[first];
    let fi = inners[c.node];
    let lo0 = c.rect.xy;
    let hi0 = c.rect.xy + c.rect.zw;
    var lo = lo0;
    var hi = hi0;
    var next = c.parent;
    for (var i = 1u; i < CLIP_CHAIN_MAX && next != 0u; i++) {
        let a = clips[next];
        let ai = inners[a.node];
        var blo = vec2<f32>(3.0e38, 3.0e38);
        var bhi = vec2<f32>(-3.0e38, -3.0e38);
        for (var k = 0u; k < 4u; k++) {
            let l = a.rect.xy + a.rect.zw * vec2<f32>(f32(k & 1u), f32(k >> 1u));
            let b = affine_inverse(fi.c0, fi.c1, fi.t, ai.t + ai.c0 * l.x + ai.c1 * l.y);
            blo = min(blo, b);
            bhi = max(bhi, b);
        }
        lo = max(lo, blo);
        hi = min(hi, bhi);
        next = a.parent;
    }
    let eps = vec2<f32>(0.001, 0.001);
    if any(lo > lo0 + eps) || any(hi < hi0 - eps) {
        c.rect = select(vec4<f32>(lo, hi - lo), vec4<f32>(lo, -1.0e6, -1.0e6), any(hi <= lo));
        c.radii = vec4<f32>(0.0);
    }
    return c;
}

fn culled() -> VsOut {
    var out: VsOut;
    out.pos = vec4<f32>(-2.0, -2.0, 0.0, 1.0);
    return out;
}

// ── oriented segments: Line and Edge ───────────────────────────────────────────────────────────

// Parts of an oriented segment (`segment_vertex`): the one rectangle wide enough for the arrow
// heads, or, for a ten-vertex edge, its shaft and its head as two rectangles (DR-28).
const SEG_WHOLE: u32 = 0u;
const SEG_SHAFT: u32 = 1u;
const SEG_HEAD: u32 = 2u;

// Emits the oriented rectangle pa -> pb (or one `part` of it). `width` is the line width in device
// px before the 1 px floor; thinner lines keep one pixel of width and lose alpha instead, so they
// never vanish. The fragment stage evaluates the whole arrow (stroke and heads) in the segment's
// frame, so the parts only bound where it is evaluated; they do not overlap.
fn segment_vertex(pa: vec2<f32>, pb: vec2<f32>, width: f32, arrow_a: bool, arrow_b: bool, colour: vec4<f32>, corner: vec2<f32>, kind: u32, part: u32) -> VsOut {
    var out: VsOut;
    let d = pb - pa;
    let len = length(d);
    let dir = d / max(len, 1e-6);
    let nrm = vec2<f32>(-dir.y, dir.x);
    let w = max(width, 1.0);
    let alpha = clamp(width, 0.35, 1.0);
    let hw = w * 0.5;
    // Arrow head: length and half base grow with the line width, with a floor in device px.
    let head = max(4.0 * w, 7.0);
    let head_half = head * 0.45;
    let la = select(0.0, min(head, len * 0.5), arrow_a);
    let lb = select(0.0, min(head, len * 0.5), arrow_b);
    // Coverage reaches half a device px past the stroke (`coverage`): the shaft's rectangle reaches
    // exactly that far (DR-28). Near a head's base the slanted edges' distance reaches a little
    // further across, so the heads keep a whole pixel.
    let side = select(hw + 0.5, max(hw, head_half) + 1.0, arrow_a || arrow_b);
    // The span along the segment and the half width across it, by part. A head is drawn by the
    // head part only when exactly one end has one; with two, the shaft is the whole rectangle.
    var x0 = -hw - 0.5;
    var x1 = len + hw + 0.5;
    var half = side;
    let one_head = arrow_a != arrow_b;
    // The head's part starts half a pixel before its base, so the base's anti-aliased edge is in it.
    let split_b = len - lb - 0.5;
    let split_a = la + 0.5;
    if part == SEG_SHAFT && one_head {
        half = hw + 0.5;
        if arrow_b {
            x1 = split_b;
        } else {
            x0 = split_a;
        }
    } else if part == SEG_HEAD {
        if !one_head {
            return culled();
        }
        if arrow_b {
            x0 = split_b;
        } else {
            x1 = split_a;
        }
    }
    let along = mix(x0, x1, corner.x);
    let across = mix(-half, half, corner.y);
    let dev = pa + dir * along + nrm * across;
    out.pos = to_clip(dev);
    out.local = vec2<f32>(along, across);
    out.shape = vec4<f32>(len, hw, la, lb);
    out.radii = vec4<f32>(head_half, 0.0, 0.0, 0.0);
    out.colour = colour * alpha;
    out.info = vec4<u32>(kind, MODE_SEGMENT, 0u, 0u);
    return out;
}

// Exit point of the ray centre -> towards from the box (centre, axes, half extents).
fn box_exit(centre: vec2<f32>, towards: vec2<f32>, axes: mat2x2<f32>, half: vec2<f32>) -> vec2<f32> {
    let d = towards - centre;
    let sx = max(length(axes[0]), 1e-12);
    let sy = max(length(axes[1]), 1e-12);
    let dl = vec2<f32>(abs(dot(d, axes[0] / sx)), abs(dot(d, axes[1] / sy)));
    let h = half * vec2<f32>(sx, sy);
    let tx = h.x / max(dl.x, 1e-6);
    let ty = h.y / max(dl.y, 1e-6);
    return centre + d * min(min(tx, ty), 1.0);
}

// An Edge of the Stage's edge stream comes as a strip of ten vertices from `EDGE_STRIP_FIRST`
// (`DrawCmd::edges`, DR-28): the shaft (0–3), two degenerate links (4, 5), the head (6–9); so the
// wide head's rectangle does not run the arrow's whole length. Any other draw of an Edge prim has
// four vertices from 0 and gets the one wide rectangle.
const EDGE_STRIP_FIRST: u32 = 16u;

fn edge_vertex(prim: Prim, style: Style, pflags: u32, vi: u32) -> VsOut {
    var part = SEG_WHOLE;
    var k = vi;
    if vi >= EDGE_STRIP_FIRST {
        let s = vi - EDGE_STRIP_FIRST;
        if s < 4u {
            part = SEG_SHAFT;
            k = s;
        } else if s == 4u {
            part = SEG_SHAFT;
            k = 3u;
        } else {
            part = SEG_HEAD;
            k = max(s, 6u) - 6u;
        }
    }
    let corner = vec2<f32>(f32(k & 1u), f32(min(k, 3u) >> 1u));
    let ra = roots[view.root_base + prim.node];
    let rb = roots[view.root_base + prim.clip];
    if ((ra.flags | rb.flags) & RF_HIDDEN) != 0u {
        return culled();
    }
    if (view.flags & VF_CAPTURE) != 0u && ((ra.flags & rb.flags) & RF_CAPTURE_OK) == 0u {
        return culled();
    }
    if SPATIAL {
        return spatial_edge(prim, style, pflags, ra, rb, corner, part);
    }
    var oa = root_origin(ra);
    var ob = root_origin(rb);
    if snaps_root(ra.flags) {
        oa = round_half_up(oa);
    }
    if snaps_root(rb.flags) {
        ob = round_half_up(ob);
    }
    let xa = root_axes(ra);
    let xb = root_axes(rb);
    let ca = oa + xa[0] * prim.a.x + xa[1] * prim.a.y;
    let cb = ob + xb[0] * prim.a.z + xb[1] * prim.a.w;
    let pa = box_exit(ca, cb, xa, prim.a.xy);
    let pb = box_exit(cb, ca, xb, prim.a.zw);
    // Boxes that touch or overlap along the centre line leave nothing to draw.
    let run = dot(pb - pa, cb - ca);
    if run <= 0.0 || distance(pa, pb) < 4.0 {
        return culled();
    }
    let width = style.params.x * view.px_per_unit;
    let colour = unpack_colour(prim.colour) * min(ra.opacity, rb.opacity);
    return segment_vertex(pa, pb, width, (pflags & PF_ARROW_A) != 0u, (pflags & PF_ARROW_B) != 0u, colour, corner, KIND_EDGE, part);
}

// ── glyphs (C6.3) ──────────────────────────────────────────────────────────────────────────────

struct GlyphQuad {
    ok: bool,
    mode: u32,
    page: u32,
    // EXACT: a quad in device px, snapped, and its atlas texels.
    origin: vec2<f32>,
    size: vec2<f32>,
    uv0: vec2<f32>,
    uv_size: vec2<f32>,
    // LADDER and CURVE: a rectangle in font units (y up) laid in the node's frame, and the varying
    // at its two corners: atlas texels (LADDER) or font units (CURVE).
    em0: vec2<f32>,
    em1: vec2<f32>,
    var0: vec2<f32>,
    var1: vec2<f32>,
    curve: u32,
}

fn bearing_of(e: RasterEntry) -> vec2<f32> {
    return vec2<f32>(f32(bitcast<i32>(e.bearing << 16u) >> 16u), f32(bitcast<i32>(e.bearing) >> 16u));
}

fn raster_quad(e: RasterEntry, pen: vec2<f32>, pad: f32) -> GlyphQuad {
    var g: GlyphQuad;
    let w = f32(e.wh & 0xFFFFu);
    let h = f32(e.wh >> 16u);
    let b = bearing_of(e);
    let ax = f32((e.page_xy >> 13u) & 0x1FFFu);
    let ay = f32(e.page_xy & 0x1FFFu);
    g.ok = (e.valid & 0xFFFFu) != 0u && w > 0.0 && h > 0.0;
    g.origin = pen + vec2<f32>(b.x - pad, -b.y - pad);
    g.size = vec2<f32>(w + 2.0 * pad, h + 2.0 * pad);
    g.uv0 = vec2<f32>(ax - pad, ay - pad);
    g.uv_size = g.size;
    g.page = e.page_xy >> 26u;
    g.mode = MODE_GLYPH_ATLAS;
    return g;
}

// A ladder raster of bucket ppem `bucket` drawn at `ppem`: the image, with its one-texel border,
// as a rectangle in font units, so the node's frame scales and rotates it like the outline.
fn ladder_quad(e: RasterEntry, bucket: f32, upem: f32) -> GlyphQuad {
    var g: GlyphQuad;
    let w = f32(e.wh & 0xFFFFu);
    let h = f32(e.wh >> 16u);
    let b = bearing_of(e);
    let ax = f32((e.page_xy >> 13u) & 0x1FFFu);
    let ay = f32(e.page_xy & 0x1FFFu);
    g.ok = (e.valid & 0xFFFFu) != 0u && w > 0.0 && h > 0.0;
    let u = upem / bucket;                                       // font units per bucket texel
    g.em0 = vec2<f32>((b.x - 1.0) * u, (b.y - h - 1.0) * u);    // bottom-left
    g.em1 = vec2<f32>((b.x + w + 1.0) * u, (b.y + 1.0) * u);    // top-right
    g.var0 = vec2<f32>(ax - 1.0, ay + h + 1.0);                  // texels at the bottom-left
    g.var1 = vec2<f32>(ax + w + 1.0, ay - 1.0);
    g.page = e.page_xy >> 26u;
    g.mode = MODE_GLYPH_ATLAS;
    return g;
}

// Selection per glyph. `pen` is the unrounded device position of the glyph origin, `s` the device
// px per local unit there, `snap` whether the glyph may sit on whole pixels (exactable, or a
// SCREEN_SIZED label whose root does not glide).
fn glyph_select(prim: Prim, pen: vec2<f32>, s: f32, snap: bool, exactable: bool, screen_sized: bool, in_motion: bool) -> GlyphQuad {
    var g: GlyphQuad;
    g.ok = false;
    let tm = view.text_mode;
    if tm == TM_NONE {
        return g;
    }
    let slot = bitcast<u32>(prim.a.z);
    let font_inst = bitcast<u32>(prim.a.w);
    let fi = font_insts[font_inst];
    let gi = glyph_info[slot];
    let ppem = fi.size * s;
    let preview_text = PREVIEW_TEXT && (view.flags & VF_PREVIEW_TEXT) != 0u;
    if ppem < 3.5 && !(preview_text && ppem >= PREVIEW_MIN_PPEM) {
        return g;
    }
    // A store miniature's text under 3.5 px per em: the smallest ladder raster drawn smaller
    // (soft, as the old copy's), never the curves (their coverage needs a pixel per feature).
    let small = ppem < 3.5;
    let ctx = select(view.exact_ctx, view.label_ctx, screen_sized);
    var base = NONE;
    if ppem <= 64.0 && ctx != NONE && !small {
        base = exact_base[ctx * MAX_FONT_INST + font_inst];
    }

    // EXACT: hinted raster at the exact device size, four horizontal sub-pixel bins, snapped.
    if (snap && tm == TM_AUTO) || tm == TM_EXACT {
        if base != NONE {
            let fx = fract(pen.x) * 4.0 + 0.5;
            var bin = u32(floor(fx));
            var px = floor(pen.x);
            if bin >= 4u {
                bin = 0u;
                px = px + 1.0;
            }
            let e = raster_entries[base + gi.g_local * 4u + bin];
            let q = raster_quad(e, vec2<f32>(px, floor(pen.y + 0.5)), 0.0);
            if q.ok {
                return q;
            }
        }
        if tm == TM_EXACT {
            return g;
        }
    }

    // LADDER: unhinted raster at the nearest of eight size buckets, bilinear, not snapped.
    let upem = 1.0 / fi.inv_upem;
    if (tm == TM_AUTO && (small || in_motion || (exactable && ppem <= 64.0))) || tm == TM_LADDER {
        let j = u32(clamp(round(2.0 * log2(ppem / 5.656854)), 0.0, 7.0));
        let lb = ladder_base[fi.face * 8u + j];
        if lb != NONE {
            var q = ladder_quad(raster_entries[lb + gi.g_local], LADDER_PPEM[j], upem);
            if q.ok {
                if small {
                    // Drawn smaller than its raster: the fragment averages the raster over each
                    // pixel's footprint (`curve` marks it, `uv_size.x` the raster texels a px).
                    q.curve = 1u;
                    q.uv_size = vec2<f32>(LADDER_PPEM[j] / ppem, 0.0);
                }
                return q;
            }
        }
        if tm == TM_LADDER {
            return g;
        }
    }

    if small {
        return g;
    }

    // CURVE: band-accelerated analytic coverage from the glyph's own curves.
    let cb = curve_base[slot];
    if cb != NONE {
        let pad = upem / max(ppem, 1.0);                         // one device px, in font units
        let lo = vec2<f32>(f32(bitcast<i32>(gi.bbox_lo << 16u) >> 16u), f32(bitcast<i32>(gi.bbox_lo) >> 16u));
        let hi = vec2<f32>(f32(bitcast<i32>(gi.bbox_hi << 16u) >> 16u), f32(bitcast<i32>(gi.bbox_hi) >> 16u));
        g.em0 = lo - vec2<f32>(pad, pad);
        g.em1 = hi + vec2<f32>(pad, pad);
        g.var0 = g.em0;
        g.var1 = g.em1;
        g.curve = cb;
        g.mode = MODE_GLYPH_CURVE;
        g.ok = hi.x > lo.x && hi.y > lo.y;
        return g;
    }

    // Last resort, until the glyph's curves have landed: the exact raster of bin 0, unsnapped
    // and bilinear (DECISIONS.md D-12): soft rather than missing.
    if tm == TM_AUTO && base != NONE {
        let q = raster_quad(raster_entries[base + gi.g_local * 4u], pen, 1.0);
        if q.ok {
            return q;
        }
    }
    return g;
}

// Whether a glyph at device pen `pen`, in node frame `f`, lies wholly outside its item-level clip:
// its outline's box in font units, grown by two device px for hinting, bins and the ladder's border,
// against the clip's rectangle. Only for an axis-aligned clip frame (labels and flat views);
// elsewhere it answers false and the exact test after selection decides.
fn glyph_outside_clip(prim: Prim, pen: vec2<f32>, f: Frame, rf: Frame, pflags: u32) -> bool {
    let c = clips[prim.clip];
    var cf = f;
    if (pflags & PF_ROOT_DIRECT) != 0u {
        cf = rf;
    } else if c.node != prim.node {
        let ci = inners[c.node];
        cf.o = rf.o + rf.bx * ci.t.x + rf.by * ci.t.y;
        cf.bx = rf.bx * ci.c0.x + rf.by * ci.c0.y;
        cf.by = rf.bx * ci.c1.x + rf.by * ci.c1.y;
    }
    if !(cf.bx.y == 0.0 && cf.by.x == 0.0 && cf.bx.x > 0.0 && cf.by.y > 0.0) {
        return false;
    }
    let fi = font_insts[bitcast<u32>(prim.a.w)];
    let gi = glyph_info[bitcast<u32>(prim.a.z)];
    let u = fi.size * fi.inv_upem;
    let lo = vec2<f32>(f32(bitcast<i32>(gi.bbox_lo << 16u) >> 16u), f32(bitcast<i32>(gi.bbox_lo) >> 16u)) * u;
    let hi = vec2<f32>(f32(bitcast<i32>(gi.bbox_hi << 16u) >> 16u), f32(bitcast<i32>(gi.bbox_hi) >> 16u)) * u;
    // Font units are y up: the outline spans [lo, hi] along the node's x and [-hi.y, -lo.y] along y.
    let c00 = pen + f.bx * lo.x - f.by * hi.y;
    let c11 = pen + f.bx * hi.x - f.by * lo.y;
    let c10 = pen + f.bx * hi.x - f.by * hi.y;
    let c01 = pen + f.bx * lo.x - f.by * lo.y;
    let qmin = min(min(c00, c11), min(c10, c01)) - vec2<f32>(2.0, 2.0);
    let qmax = max(max(c00, c11), max(c10, c01)) + vec2<f32>(2.0, 2.0);
    let l = clip_coords(qmin, cf, c.rect);
    let h = clip_coords(qmax, cf, c.rect);
    let half = c.rect.zw * 0.5 * vec2<f32>(cf.bx.x, cf.by.y) + vec2<f32>(0.5, 0.5);
    return h.x < -half.x || l.x > half.x || h.y < -half.y || l.y > half.y;
}

// ── colour pickers (05k: single primitives computed on the GPU) ─────────────────────────────────
//
// Both are rectangles with the Rect's corners, clips and anti-aliasing. `colour` is not a colour:
// its alpha byte is the tint's alpha (it fades the picker); for PickerHsv its low 16 bits are the
// hue in turns × 65535 (bytes R and G; B is 0). PickerHsv: saturation from 0 at the left to 1 at
// the right, value from 1 at the top to 0 at the bottom. PickerHue: the hue from 0 to 1 along the
// longer side (left to right, or top to bottom), at full saturation and value. HSV is taken on
// the encoded values, as the colours it yields are picked.

fn picker_varyings(out: ptr<function, VsOut>, prim: Prim, opacity: f32) {
    let alpha = f32(prim.colour >> 24u) / 255.0 * opacity;
    (*out).colour = vec4<f32>(alpha, alpha, alpha, alpha);
    let hue = f32(prim.colour & 0xFFFFu) / 65535.0;
    (*out).colour2 = vec4<f32>(hue, 0.0, 0.0, 0.0);
    (*out).border = vec4<f32>(0.0);
    (*out).info.y = MODE_PICKER;
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> vec3<f32> {
    let k = vec3<f32>(5.0, 3.0, 1.0);
    let p = (k + vec3<f32>(fract(h) * 6.0)) % vec3<f32>(6.0);
    let t = clamp(min(p, vec3<f32>(4.0) - p), vec3<f32>(0.0), vec3<f32>(1.0));
    return v - v * s * t;
}

// ── spatial views (C9.2, C5): every vertex projected through the view's camera ──────────────────
//
// The pipeline built with `SPATIAL` (a constant the Stage sets when it translates this file)
// draws faces in 3D: positions are projected per vertex (perspective-correct), shapes are
// evaluated in node units and anti-aliased with screen derivatives, and every fragment behind the
// world layer's depth is discarded. The flat pipeline never takes this path.

// A node's frame in view-relative world units.
struct Frame3 {
    o: vec3<f32>,
    bx: vec3<f32>,
    by: vec3<f32>,
}

fn rel_of(root: RootGpu) -> vec3<f32> {
    return vec3<f32>(root.cell - view.cell) * 64.0 + (root.off - view.off);
}

fn project(rel: vec3<f32>) -> vec4<f32> {
    return view.rel_to_clip * vec4<f32>(rel, 1.0);
}

// Whether every component is a finite number (NaN fails every comparison).
fn finite4(v: vec4<f32>) -> bool {
    return all(abs(v) < vec4<f32>(1e30));
}

// Device px of a clip position; for decisions (sizes, levels), not for positions.
fn device_of(c: vec4<f32>) -> vec2<f32> {
    return (c.xy / max(c.w, 1e-6) * 0.5 + vec2<f32>(0.5, 0.5)) * view.viewport.zw;
}

// Inverse of the 2 × 3 affine (c0, c1, t), applied to `q`.
fn affine_inverse(c0: vec2<f32>, c1: vec2<f32>, t: vec2<f32>, q: vec2<f32>) -> vec2<f32> {
    let det = c0.x * c1.y - c0.y * c1.x;
    let d = q - t;
    return vec2<f32>(d.x * c1.y - d.y * c1.x, d.y * c0.x - d.x * c0.y) / det;
}

fn texture_sampling(out: ptr<function, VsOut>, kind: u32, flags: u32, surf: SurfaceGpu, extent: vec2<f32>) {
    let tex = surf.tex & 0xFFFFu;
    let tsize = vec2<f32>(f32(surf.size & 0xFFFFu), f32(surf.size >> 16u));
    let px = max(extent, vec2<f32>(1e-6));
    let ratio = max(length(surf.uv0 * tsize) / px.x, length(surf.uv1 * tsize) / px.y);
    let top = f32(max(surf.levels, 1u) - 1u);
    let lod = log2(max(ratio, 1e-6));
    if kind == KIND_IMAGE && (flags & PF_ALPHA_MASK) != 0u {
        (*out).shape = vec4<f32>(clamp(lod - 2.0, 0.0, top), vec2<f32>(0.25) / px, ratio);
        (*out).info = vec4<u32>(kind, MODE_ALPHA_MASK, tex, 0u);
    } else {
        (*out).shape = vec4<f32>(clamp(lod, 0.0, top), 0.0, 0.0, 0.0);
        (*out).info = vec4<u32>(kind, MODE_TEXTURE, tex, surf.tex >> 16u);
    }
}

fn plane_depth(ndc: vec2<f32>, z: f32) -> f32 {
    let rows = transpose(view.rel_to_clip);
    let right = rows[0].xyz;
    let down = rows[1].xyz;
    let ray_z = rows[3].z + right.z * ndc.x / dot(right, right) + down.z * ndc.y / dot(down, down);
    return view.rel_to_clip[3].z * ray_z / z;
}

fn exit_fraction(d: vec3<f32>, x: vec3<f32>, y: vec3<f32>) -> f32 {
    let dx = abs(dot(d, x)) / max(dot(x, x), 1e-8);
    let dy = abs(dot(d, y)) / max(dot(y, y), 1e-8);
    return 1.0 / max(max(dx, dy), 1.0);
}

fn spatial_edge(prim: Prim, style: Style, flags: u32, a: RootGpu, b: RootGpu, corner: vec2<f32>, part: u32) -> VsOut {
    let ax = a.m0.xyz * prim.a.x;
    let ay = a.m1.xyz * prim.a.y;
    let bx = b.m0.xyz * prim.a.z;
    let by = b.m1.xyz * prim.a.w;
    let ca = rel_of(a) + ax + ay;
    let cb = rel_of(b) + bx + by;
    let d = cb - ca;
    let ta = exit_fraction(d, ax, ay);
    let tb = exit_fraction(d, bx, by);
    if ta + tb >= 1.0 {
        return culled();
    }
    let qa = project(ca + ta * d);
    let qb = project(cb - tb * d);
    if !finite4(qa) || !finite4(qb) || qa.w < qa.z || qb.w < qb.z {
        return culled();
    }
    let pa = device_of(qa);
    let pb = device_of(qb);
    let len = distance(pa, pb);
    if len < 4.0 {
        return culled();
    }
    let focal = 0.5 * length(transpose(view.rel_to_clip)[1].xyz) * view.viewport.w;
    let width = style.params.x * focal / (0.5 * (qa.w + qb.w));
    let colour = unpack_colour(prim.colour) * min(a.opacity, b.opacity);
    var out = segment_vertex(pa, pb, width, (flags & PF_ARROW_A) != 0u, (flags & PF_ARROW_B) != 0u, colour, corner, KIND_EDGE, part);
    if ca.z == cb.z && abs(ca.z) > 1e-5 {
        out.pos.z = plane_depth(out.pos.xy, ca.z);
    } else {
        out.pos.z = mix(qa.z / qa.w, qb.z / qb.w, out.local.x / len);
    }
    return out;
}

fn vs_spatial(prim: Prim, kind: u32, pflags: u32, style: Style, corner: vec2<f32>) -> VsOut {
    if kind == KIND_SHADOW && (view.flags & VF_NO_SHADOW) != 0u {
        return culled();
    }
    var inner = InnerGpu(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, 0.0), 1.0, 0u, 0u, 0u);
    var root_slot = prim.node;
    if (pflags & PF_ROOT_DIRECT) == 0u {
        inner = inners[prim.node];
        root_slot = inner.root;
    }
    let root = roots[view.root_base + root_slot];
    if ((root.flags | inner.flags) & RF_HIDDEN) != 0u {
        return culled();
    }
    if (view.flags & VF_CAPTURE) != 0u && (root.flags & RF_CAPTURE_OK) == 0u {
        return culled();
    }
    let screen_sized = (inner.flags & IF_SCREEN_SIZED) != 0u || (pflags & PF_ROOT_SCREEN) == PF_ROOT_SCREEN;
    let in_motion = (view.flags & (VF_SCALING | VF_MOVING)) != 0u || (root.flags & (RF_GLIDE | RF_SCALING)) != 0u || (inner.flags & RF_SCALING) != 0u;
    let o_root = rel_of(root);
    var f: Frame3;
    f.o = o_root + root.m0.xyz * inner.t.x + root.m1.xyz * inner.t.y;
    f.bx = root.m0.xyz * inner.c0.x + root.m1.xyz * inner.c0.y;
    f.by = root.m0.xyz * inner.c1.x + root.m1.xyz * inner.c1.y;
    let c0 = project(f.o);
    if !finite4(c0) {
        return culled(); // a root whose position is not a number draws nothing (DR-22)
    }
    let d0 = device_of(c0);
    // Device px per node unit at the node's origin: levels, line widths, the AA margin. Clamped:
    // at the camera plane the projection says nothing useful, and nothing may grow without
    // bound (DR-22).
    let sx = clamp(length(device_of(project(f.o + f.bx)) - d0), 1e-4, 1e4);
    let sy = clamp(length(device_of(project(f.o + f.by)) - d0), 1e-4, 1e4);
    let px_unit = 1.0 / min(sx, sy);
    let opacity = root.opacity * inner.opacity;
    let colour = unpack_colour(prim.colour) * opacity;
    var out: VsOut;
    out.colour = colour;
    out.colour2 = unpack_colour(style.colour2) * opacity;
    out.clip_a = vec4<f32>(0.0);
    out.clip_b = vec4<f32>(0.0);
    // The vertex, in node units.
    var p = vec2<f32>(0.0, 0.0);

    if kind == KIND_GLYPH && screen_sized {
        // A label at a constant device size where the root's origin lands, at that depth.
        let co = project(o_root);
        let anchor = device_of(co);
        let s = view.px_per_logical;
        let pen = anchor + (inner.t + inner.c0 * prim.a.x + inner.c1 * prim.a.y) * s;
        let g = glyph_select(prim, pen, s, false, false, true, in_motion);
        if !g.ok {
            return culled();
        }
        let fi = font_insts[bitcast<u32>(prim.a.w)];
        let u = fi.size * fi.inv_upem * s;
        let t = vec2<f32>(corner.x, 1.0 - corner.y);
        var dev: vec2<f32>;
        if g.mode == MODE_GLYPH_ATLAS && g.size.x > 0.0 {
            dev = g.origin + g.size * corner;
            out.local = g.uv0 + g.uv_size * corner;
        } else {
            let em = mix(g.em0, g.em1, t);
            dev = pen + vec2<f32>(em.x * u, -em.y * u);
            out.local = mix(g.var0, g.var1, t);
        }
        out.shape = vec4<f32>(u, u, 0.0, 0.0);
        out.info = vec4<u32>(kind, g.mode, g.page, g.curve);
        let ndc = dev / view.viewport.zw * 2.0 - vec2<f32>(1.0, 1.0);
        out.pos = vec4<f32>(ndc * co.w, co.z, co.w);
        if (pflags & PF_ROOT_SCREEN) == PF_ROOT_SCREEN && abs(o_root.z) > 1e-5 {
            out.pos.z = plane_depth(ndc, o_root.z) * co.w;
        }
        out.clip_pos = vec4<f32>(0.0);
        return out;
    } else if kind == KIND_GLYPH {
        let g = glyph_select(prim, d0, sx, false, false, false, in_motion);
        if !g.ok {
            return culled();
        }
        let fi = font_insts[bitcast<u32>(prim.a.w)];
        let u = fi.size * fi.inv_upem;
        let t = vec2<f32>(corner.x, 1.0 - corner.y);
        let em = mix(g.em0, g.em1, t);
        p = prim.a.xy + vec2<f32>(em.x * u, -em.y * u);
        out.local = mix(g.var0, g.var1, t);
        out.shape = vec4<f32>(sx * u, sy * u, 0.0, 0.0);
        out.info = vec4<u32>(kind, g.mode, g.page, g.curve);
    } else if kind == KIND_LINE {
        let pa = prim.a.xy;
        let pb = prim.a.zw;
        let d = pb - pa;
        let len = length(d);
        let dir = d / max(len, 1e-6);
        let nrm = vec2<f32>(-dir.y, dir.x);
        // Width in node units, with a floor of one device px at the node's origin.
        let w = max(style.params.x, px_unit);
        let hw = w * 0.5;
        let head = max(4.0 * w, 7.0 * px_unit);
        let head_half = head * 0.45;
        let arrow_a = (pflags & PF_ARROW_A) != 0u;
        let arrow_b = (pflags & PF_ARROW_B) != 0u;
        let la = select(0.0, min(head, len * 0.5), arrow_a);
        let lb = select(0.0, min(head, len * 0.5), arrow_b);
        let side = select(hw, max(hw, head_half), arrow_a || arrow_b) + px_unit;
        let along = mix(-hw - px_unit, len + hw + px_unit, corner.x);
        let across = mix(-side, side, corner.y);
        p = pa + dir * along + nrm * across;
        out.local = vec2<f32>(along, across);
        out.shape = vec4<f32>(len, hw, la, lb);
        out.radii = vec4<f32>(head_half, 0.0, 0.0, 0.0);
        out.info = vec4<u32>(kind, MODE_SEGMENT, 0u, 0u);
    } else if kind == KIND_RECT || kind == KIND_SHADOW || kind == KIND_SCRIM || kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {
        let half = prim.a.zw * 0.5;
        let centre = prim.a.xy + half;
        var grow = vec2<f32>(px_unit, px_unit) * 2.0;
        var mode = MODE_SOLID;
        if kind == KIND_SHADOW {
            let sh = style.border;
            grow = abs(sh.xy) + vec2<f32>(3.0 * sh.z + sh.w, 3.0 * sh.z + sh.w) + grow;
            out.border = sh;
            mode = MODE_SHADOW;
        } else {
            out.border = style.border;
        }
        let l = (corner * 2.0 - vec2<f32>(1.0, 1.0)) * (half + grow);
        p = centre + l;
        out.local = l;
        out.shape = vec4<f32>(half, 0.0, 0.0);
        out.radii = min(style.radii, vec4<f32>(min(half.x, half.y)));
        out.info = vec4<u32>(kind, mode, 0u, 0u);
        if kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {
            picker_varyings(&out, prim, opacity);
        }
    } else if kind == KIND_IMAGE || kind == KIND_SURFACE {
        let slot = prim.style >> 12u;
        if slot >= arrayLength(&surfaces) {
            return culled();
        }
        let surf = surfaces[slot];
        let tex = surf.tex & 0xFFFFu;
        if tex == 0u {
            return culled();
        }
        p = prim.a.xy + prim.a.zw * corner;
        out.local = surf.uv0 * corner.x + surf.uv1 * corner.y + surf.uv2;
        out.colour = colour * surf.alpha;
        texture_sampling(&out, kind, pflags, surf, abs(prim.a.zw) * vec2<f32>(sx, sy));
    } else {
        return culled();
    }
    out.pos = project(f.o + f.bx * p.x + f.by * p.y);

    // Clips, in the units of the node each is defined in, from the centre of its rectangle.
    var cp = vec4<f32>(0.0);
    let q = inner.t + inner.c0 * p.x + inner.c1 * p.y; // the vertex in the item's own space
    if prim.clip != 0u {
        let c = clips[prim.clip];
        var cq = q;
        if (pflags & PF_ROOT_DIRECT) == 0u && c.node != 0u {
            let ci = inners[c.node];
            cq = affine_inverse(ci.c0, ci.c1, ci.t, q);
        }
        cp = vec4<f32>(cq - (c.rect.xy + c.rect.zw * 0.5), cp.zw);
        out.clip_a = vec4<f32>(c.rect.zw * 0.5, c.radii.x, 1.0);
        if CLIP_CHAIN && c.parent != 0u && (pflags & PF_ROOT_DIRECT) == 0u {
            let pc = clip_chain(c.parent);
            var pq = q;
            if pc.node != 0u {
                let pi = inners[pc.node];
                pq = affine_inverse(pi.c0, pi.c1, pi.t, q);
            }
            out.clip_pos_c = pq - (pc.rect.xy + pc.rect.zw * 0.5);
            out.clip_c = vec4<f32>(pc.rect.zw * 0.5, pc.radii.x, 1.0);
        }
    }
    let root_clip = bitcast<u32>(root.m0.w);
    if root_clip != 0u {
        let c = clips[root_clip];
        cp = vec4<f32>(cp.xy, q - (c.rect.xy + c.rect.zw * 0.5));
        out.clip_b = vec4<f32>(c.rect.zw * 0.5, c.radii.x, 1.0);
    }
    out.clip_pos = cp;
    return out;
}

// ── vertex stage ───────────────────────────────────────────────────────────────────────────────

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    let prim = blocks[ii >> 17u].prims[ii & 0x1FFFFu];
    let real_kind = prim.style & 31u;
    // A pipeline specialised to one class of prims (`PRIM_CLASS`, DR-30) knows the kind of every
    // prim it draws, so the other paths are compiled away; a prim of another kind draws nothing.
    if (PRIM_CLASS == CLASS_EDGES && real_kind != KIND_EDGE) || (PRIM_CLASS == CLASS_RECTS && real_kind != KIND_RECT) {
        return culled();
    }
    let kind = select(select(real_kind, KIND_RECT, PRIM_CLASS == CLASS_RECTS), KIND_EDGE, PRIM_CLASS == CLASS_EDGES);
    let pflags = (prim.style >> 5u) & 127u;
    let style = styles[prim.style >> 12u];
    // Triangle strip: (0,0) (1,0) (0,1) (1,1), from the command's first vertex (0, or the class's:
    // `CLASS_FIRST_*`), so any of the classes' commands draws right in the general pipeline.
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));

    if kind == KIND_EDGE {
        return edge_vertex(prim, style, pflags, vi);
    }
    if SPATIAL {
        if vi >= RING_STRIP_FIRST {
            return culled(); // selection outlines in a spatial view: not drawn yet (DR-56)
        }
        return vs_spatial(prim, kind, pflags, style, corner);
    }
    if kind == KIND_SHADOW && (view.flags & VF_NO_SHADOW) != 0u {
        return culled();
    }

    // prim -> inner -> root.
    var inner = InnerGpu(vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, 0.0), 1.0, 0u, 0u, 0u);
    var root_slot = prim.node;
    if (pflags & PF_ROOT_DIRECT) == 0u {
        inner = inners[prim.node];
        root_slot = inner.root;
    }
    let root = roots[view.root_base + root_slot];
    if ((root.flags | inner.flags) & RF_HIDDEN) != 0u {
        return culled();
    }
    if (view.flags & VF_CAPTURE) != 0u && (root.flags & RF_CAPTURE_OK) == 0u {
        return culled(); // private unless allowed (R5)
    }

    let aligned = (view.flags & VF_AXIS_ALIGNED) != 0u;
    let snap_root = snaps_root(root.flags);
    let snap_label = aligned && (root.flags & RF_GLIDE) == 0u;
    // A label: under a SCREEN_SIZED inner node, or a Stage prim on its root with the flag (DR-63).
    let screen_sized = (inner.flags & IF_SCREEN_SIZED) != 0u || (pflags & PF_ROOT_SCREEN) == PF_ROOT_SCREEN;
    let exactable = snap_root && (inner.flags & (RF_SCALED | RF_ROTATED | RF_SCALING)) == 0u;
    let in_motion = (view.flags & (VF_SCALING | VF_MOVING)) != 0u
        || (root.flags & (RF_GLIDE | RF_SCALING)) != 0u
        || (inner.flags & RF_SCALING) != 0u;

    // Root frame: the whole item sits on whole device pixels when it qualifies, so rects,
    // borders and text move as one.
    let o_raw = root_origin(root);
    let axes = root_axes(root);
    var rf: Frame;
    rf.o = select(o_raw, round_half_up(o_raw), snap_root);
    rf.bx = axes[0];
    rf.by = axes[1];

    // Frame of the prim's node.
    var f: Frame;
    if screen_sized {
        // A label: device-size, unscaled, unrotated, anchored at the root origin.
        let o = select(o_raw, round_half_up(o_raw), snap_label);
        let s = view.px_per_logical;
        f.o = o + inner.t * s;
        f.bx = inner.c0 * s;
        f.by = inner.c1 * s;
    } else {
        f.o = rf.o + rf.bx * inner.t.x + rf.by * inner.t.y;
        f.bx = rf.bx * inner.c0.x + rf.by * inner.c0.y;
        f.by = rf.bx * inner.c1.x + rf.by * inner.c1.y;
    }
    let sx = max(length(f.bx), 1e-12);
    let sy = max(length(f.by), 1e-12);
    let opacity = root.opacity * inner.opacity;
    let colour = unpack_colour(prim.colour) * opacity;

    var out: VsOut;
    var dev: vec2<f32>;
    // Device box of a glyph quad, for culling against its clip.
    out.colour = colour;

    if kind == KIND_GLYPH {
        let pen = f.o + f.bx * prim.a.x + f.by * prim.a.y;
        // A glyph wholly outside its clip (the tail of a title its box truncates: most of a
        // label's glyphs at the overview) is culled before its path is chosen (D-17, DR-28).
        if prim.clip != 0u && glyph_outside_clip(prim, pen, f, rf, pflags) {
            return culled();
        }
        let snap = (exactable && !screen_sized) || (screen_sized && snap_label);
        let g = glyph_select(prim, pen, sx, snap, exactable, screen_sized, in_motion);
        if !g.ok {
            return culled();
        }
        let fi = font_insts[bitcast<u32>(prim.a.w)];
        let u = fi.size * fi.inv_upem;                          // node units per font unit
        let exact_quad = g.mode == MODE_GLYPH_ATLAS && g.size.x > 0.0;
        if exact_quad {
            dev = g.origin + g.size * corner;
            out.local = g.uv0 + g.uv_size * corner;
        } else {
            // A rectangle in font units, y up: corner (0, 0) is its top-left.
            let t = vec2<f32>(corner.x, 1.0 - corner.y);
            let em = mix(g.em0, g.em1, t);
            dev = pen + f.bx * (em.x * u) - f.by * (em.y * u);
            out.local = mix(g.var0, g.var1, t);
        }
        // Curve mode: device px per font unit along the glyph's two axes.
        out.shape = vec4<f32>(length(f.bx) * u, length(f.by) * u, 0.0, 0.0);
        out.info = vec4<u32>(kind, g.mode, g.page, g.curve);
        if PREVIEW_TEXT && g.mode == MODE_GLYPH_ATLAS && g.curve == 1u {
            // A store miniature's glyph smaller than its raster: texels a px, and its texels.
            out.shape.z = g.uv_size.x;
            out.radii = vec4<f32>(min(g.var0, g.var1), max(g.var0, g.var1));
        }
    } else if kind == KIND_LINE {
        let pa = f.o + f.bx * prim.a.x + f.by * prim.a.y;
        let pb = f.o + f.bx * prim.a.z + f.by * prim.a.w;
        let seg = segment_vertex(pa, pb, style.params.x * sx, (pflags & PF_ARROW_A) != 0u, (pflags & PF_ARROW_B) != 0u, colour, corner, kind, SEG_WHOLE);
        out = seg;
        // Recover the device position for the clip coordinates below.
        dev = (seg.pos.xy * 0.5 + vec2<f32>(0.5, 0.5)) * view.viewport.zw;
    } else if kind == KIND_RECT || kind == KIND_SHADOW || kind == KIND_SCRIM || kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {
        let ux = f.bx / sx;
        let uy = f.by / sy;
        var half = prim.a.zw * 0.5 * vec2<f32>(sx, sy);
        var centre = f.o + f.bx * (prim.a.x + prim.a.z * 0.5) + f.by * (prim.a.y + prim.a.w * 0.5);
        let ring = vi >= RING_STRIP_FIRST;
        if ring && snap_root {
            // A hairline sits on whole device px, as its box does at rest (DR-56).
            let tl = round_half_up(centre - half);
            let br = round_half_up(centre + half);
            half = max((br - tl) * 0.5, vec2<f32>(0.5, 0.5));
            centre = tl + half;
        }
        let smin = min(sx, sy);
        out.colour2 = unpack_colour(style.colour2) * opacity;
        var grow = vec2<f32>(1.0, 1.0);
        var mode = MODE_SOLID;
        if kind == KIND_SHADOW {
            // border = offset.x, offset.y, sigma, spread (node units).
            let sh = style.border * smin;
            grow = abs(sh.xy) + vec2<f32>(3.0 * sh.z + sh.w + 1.0, 3.0 * sh.z + sh.w + 1.0);
            out.border = sh;
            mode = MODE_SHADOW;
        } else {
            out.border = style.border * smin;
            if PREVIEW_LINES && (view.flags & VF_PREVIEW_LINES) != 0u {
                // A box with no border width but a border colour (a Square at "Sand border
                // thickness" 0) gets the minimum on its four sides, in that colour, as the old copy
                // drew its frame; a box with no border colour keeps its edge.
                let bare = kind == KIND_RECT && all(style.border == vec4<f32>(0.0)) && (style.colour2 >> 24u) != 0u;
                out.border = select(out.border, max(out.border, vec4<f32>(PREVIEW_MIN_LINE)), style.border > vec4<f32>(0.0) | vec4<bool>(bare));
            }
        }
        var l = (corner * 2.0 - vec2<f32>(1.0, 1.0)) * (half + grow);
        if ring {
            // The ring form: the border alone, its widths logical px of the output whatever the zoom
            // (the old interface's 1 logical px outline; never under one device px), as a strip
            // of outer and inner corners in turn, (0,0) (1,0) (1,1) (0,1) and back to the first, so
            // nothing inside the border is drawn. The inner corners lie a coverage pixel inside the
            // border, never past the centre.
            out.border = style.border * max(view.px_per_logical, 1.0);
            let s = min(vi - RING_STRIP_FIRST, 9u);
            let c = (s >> 1u) & 3u;
            let sgn = vec2<f32>(select(-1.0, 1.0, c == 1u || c == 2u), select(-1.0, 1.0, c >= 2u));
            let b = out.border;
            let inner = max(vec2<f32>(select(half.x - b.x, half.x - b.z, sgn.x > 0.0), select(half.y - b.y, half.y - b.w, sgn.y > 0.0)) - grow, vec2<f32>(0.0, 0.0));
            l = sgn * select(inner, half + grow, (s & 1u) == 0u);
        }
        dev = centre + ux * l.x + uy * l.y;
        out.local = l;
        out.shape = vec4<f32>(half, 0.0, 0.0);
        out.radii = min(style.radii * smin, vec4<f32>(min(half.x, half.y)));
        out.info = vec4<u32>(kind, mode, 0u, 0u);
        if kind == KIND_PICKER_HSV || kind == KIND_PICKER_HUE {
            picker_varyings(&out, prim, opacity);
        }
    } else if kind == KIND_IMAGE || kind == KIND_SURFACE {
        // A texture over the rectangle a = (x, y, w, h) of the node; the surface record says
        // which texture is shown now and how the rectangle maps onto it (C7 point 1).
        let slot = prim.style >> 12u;
        if slot >= arrayLength(&surfaces) {
            return culled(); // a slot no record covers yet: draws nothing (never another's)
        }
        let surf = surfaces[slot];
        let tex = surf.tex & 0xFFFFu;
        if tex == 0u {
            return culled(); // nothing latched or landed yet: draws nothing
        }
        let p = prim.a.xy + prim.a.zw * corner;
        dev = f.o + f.bx * p.x + f.by * p.y;
        let extent = abs(prim.a.zw) * vec2<f32>(sx, sy);
        if kind == KIND_IMAGE && (pflags & PF_ALPHA_MASK) != 0u && exactable && !in_motion
            && all(extent >= vec2<f32>(1.0)) && all(abs(extent - round_half_up(extent)) < vec2<f32>(1e-4)) {
            dev = round_half_up(dev);
        }
        out.local = surf.uv0 * corner.x + surf.uv1 * corner.y + surf.uv2;
        out.colour = colour * surf.alpha;
        // Level of detail from texels per device px along the rectangle's two axes, here and not
        // from derivatives in the fragment stage (D-16): the frame is affine, so it is exact.
        texture_sampling(&out, kind, pflags, surf, extent);
    } else {
        // Gradient, PickerHsv, PickerHue: later packages.
        return culled();
    }
    out.pos = to_clip(dev);

    // Clips. Item-level: `prim.clip`, in the space of an inner node. Placement-level: the slot
    // in root.m0.w, in the root's own space.
    out.clip_a = vec4<f32>(0.0);
    out.clip_b = vec4<f32>(0.0);
    var cp = vec4<f32>(0.0);
    if prim.clip != 0u {
        let c = clips[prim.clip];
        var cf = f;
        if (pflags & PF_ROOT_DIRECT) != 0u {
            cf = rf;
        } else if c.node != prim.node {
            let ci = inners[c.node];
            cf.o = rf.o + rf.bx * ci.t.x + rf.by * ci.t.y;
            cf.bx = rf.bx * ci.c0.x + rf.by * ci.c0.y;
            cf.by = rf.bx * ci.c1.x + rf.by * ci.c1.y;
        }
        let xy = clip_coords(dev, cf, c.rect);
        cp = vec4<f32>(xy, cp.zw);
        out.clip_a = clip_params(cf, c);
        if CLIP_CHAIN && c.parent != 0u && (pflags & PF_ROOT_DIRECT) == 0u {
            let pc = clip_chain(c.parent);
            var pf = f;
            if pc.node != prim.node {
                let pi = inners[pc.node];
                pf.o = rf.o + rf.bx * pi.t.x + rf.by * pi.t.y;
                pf.bx = rf.bx * pi.c0.x + rf.by * pi.c0.y;
                pf.by = rf.bx * pi.c1.x + rf.by * pi.c1.y;
            }
            out.clip_pos_c = clip_coords(dev, pf, pc.rect);
            out.clip_c = clip_params(pf, pc);
        }
        // A glyph wholly outside its clip was culled before its path was chosen
        // (`glyph_outside_clip`, D-17, DR-28).
    }
    let root_clip = bitcast<u32>(root.m0.w);
    if root_clip != 0u {
        let c = clips[root_clip];
        let xy = clip_coords(dev, rf, c.rect);
        cp = vec4<f32>(cp.xy, xy);
        out.clip_b = clip_params(rf, c);
    }
    out.clip_pos = cp;
    return out;
}

// ── fragment stage ─────────────────────────────────────────────────────────────────────────────

// Signed distance to a rounded rectangle with four radii (tl, tr, br, bl), in px.
fn sd_rrect(p: vec2<f32>, half: vec2<f32>, radii: vec4<f32>) -> f32 {
    let right = p.x > 0.0;
    let bottom = p.y > 0.0;
    let r_top = select(radii.x, radii.y, right);
    let r_bot = select(radii.w, radii.z, right);
    let r = select(r_top, r_bot, bottom);
    let q = abs(p) - half + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0, 0.0))) - r;
}

// Linear light → sRGB encoding, per channel.
fn srgb_encode(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0031308)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

fn coverage(d: f32) -> f32 {
    return clamp(0.5 - d, 0.0, 1.0);
}

// sRGB encoding → linear light, one channel.
fn srgb_decode1(c: f32) -> f32 {
    return select(pow((c + 0.055) / 1.055, 2.4), c / 12.92, c <= 0.04045);
}

// Linear light → sRGB encoding, one channel.
fn srgb_encode1(c: f32) -> f32 {
    return select(1.055 * pow(max(c, 0.0031308), 1.0 / 2.4) - 0.055, c * 12.92, c <= 0.0031308);
}

// A glyph's coverage `c` as blending in linear light would draw it — the old interface's text
// weight (light text heavier on dark, dark text lighter on light) — though everything blends in
// encoded space: worked out against the opposite extreme of the text's own lightness (black
// behind light text, white behind dark), as the fraction of the way from that background to
// the text that linear light reaches. `colour` is premultiplied. `GLYPH_WEIGHT` (set where the
// source is translated) is off while its gate is closed: the coverage as it is.
fn glyph_weight(c: f32, colour: vec4<f32>) -> f32 {
    if !GLYPH_WEIGHT {
        return c;
    }
    let f = dot(colour.rgb / max(colour.a, 1e-6), vec3<f32>(0.2126, 0.7152, 0.0722));
    let b = select(1.0, 0.0, f >= 0.5);
    if abs(f - b) < 0.001 {
        return c;
    }
    let o = srgb_encode1(mix(srgb_decode1(b), srgb_decode1(f), c));
    return clamp((o - b) / (f - b), 0.0, 1.0);
}

// `k`: device px per unit of `p` (1 in a flat view, where everything is in px already).
fn clip_coverage(p: vec2<f32>, c: vec4<f32>, k: f32) -> f32 {
    if c.w == 0.0 {
        return 1.0;
    }
    return coverage(sd_rrect(p, c.xy, vec4<f32>(c.z, c.z, c.z, c.z)) * k);
}

// Device px per unit of a varying, from its screen derivatives (spatial views only; called in
// uniform control flow, before anything is discarded).
fn px_per_unit_of(v: vec2<f32>) -> f32 {
    let lx = length(vec2<f32>(dpdx(v.x), dpdy(v.x)));
    let ly = length(vec2<f32>(dpdx(v.y), dpdy(v.y)));
    return 1.0 / max(0.5 * (lx + ly), 1e-6);
}

// Closed-form Gaussian shadow of a rounded rectangle: exact along x, four taps along y.
fn erf2(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    let t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    let t2 = t * t;
    return s - s / (t2 * t2);
}

fn shadow_x(x: f32, y: f32, sigma: f32, corner: f32, half: vec2<f32>) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = vec2<f32>(0.5, 0.5) + 0.5 * erf2((vec2<f32>(x, x) + vec2<f32>(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

fn shadow(p: vec2<f32>, half: vec2<f32>, sigma: f32, corner: f32) -> f32 {
    let low = p.y - half.y;
    let high = p.y + half.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let dy = (end - start) / 4.0;
    var y = start + dy * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        let g = exp(-(y * y) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
        value += shadow_x(p.x, p.y - y, sigma, corner, half) * g * dy;
        y += dy;
    }
    return value;
}

// ── the curve path (C6.1 CURVE; layout of `src/text/curves.rs`, whose `coverage` is this code) ──

fn unpack_pt(w: u32) -> vec2<f32> {
    return vec2<f32>(f32(bitcast<i32>(w << 16u) >> 16u), f32(bitcast<i32>(w) >> 16u)) * 0.5;
}

fn unpack_box(w: u32) -> vec2<f32> {
    return vec2<f32>(f32(bitcast<i32>(w << 16u) >> 16u), f32(bitcast<i32>(w) >> 16u));
}

// Which crossings of a curve count, from the signs of its control points' heights: bit 0 the
// first root (+), bit 1 the second (−).
fn root_code(y1: f32, y2: f32, y3: f32) -> u32 {
    let i = select(0u, 2u, y1 > 0.0) + select(0u, 4u, y2 > 0.0) + select(0u, 8u, y3 > 0.0);
    return (0x2E74u >> i) & 3u;
}

// The x of the two crossings of the ray along +x through the origin with a quadratic curve: the
// roots (b − d)/a and (b + d)/a in the cancellation-free form c/q, q/a (q = b ± d), exact for the
// straight segments whose `a` is not exactly zero after rounding (DECISIONS.md D-63).
fn solve_quad(p1: vec2<f32>, p2: vec2<f32>, p3: vec2<f32>) -> vec2<f32> {
    let a = p1 - 2.0 * p2 + p3;
    let b = p1 - p2;
    let d = sqrt(max(b.y * b.y - a.y * p1.y, 0.0));
    var q = select(b.y - d, b.y + d, b.y >= 0.0);
    if abs(q) < 1e-30 {
        q = select(-1e-30, 1e-30, q >= 0.0);
    }
    var t1: f32;
    var t2: f32;
    if b.y >= 0.0 {
        t1 = p1.y / q;
        t2 = q / a.y;
    } else {
        t1 = q / a.y;
        t2 = p1.y / q;
    }
    return vec2<f32>((a.x * t1 - b.x * 2.0) * t1 + p1.x, (a.x * t2 - b.x * 2.0) * t2 + p1.x);
}

fn band_of(v: f32, lo: f32, hi: f32, n: u32) -> u32 {
    let size = max((hi - lo) / f32(n), 0.001);
    return min(u32(max(floor((v - lo) / size), 0.0)), n - 1u);
}

// Most curves a band may hold; the curve builder makes far fewer.
const MAX_BAND_CURVES: u32 = 256u;

// Coverage of the pixel centred at `q` (font units), `ppu` device px per font unit along x, y.
fn curve_coverage(base: u32, q: vec2<f32>, ppu: vec2<f32>) -> f32 {
    let w0 = curves[base];
    let at = base + curves[base + 1u];
    let n_h = (w0 >> 16u) & 0xFFu;
    let n_v = w0 >> 24u;
    let lo = unpack_box(curves[base + 2u]);
    let hi = unpack_box(curves[base + 3u]);

    var xcov = 0.0;
    var xwgt = 0.0;
    let hb = curves[base + 4u + band_of(q.y, lo.y, hi.y, n_h)];
    // Bounded whatever the data says (DR-22): a band holds a few curves, never thousands.
    for (var i = 0u; i < min(hb >> 16u, MAX_BAND_CURVES); i++) {
        let c = at + 3u * curves[base + (hb & 0xFFFFu) + i];
        let p1 = unpack_pt(curves[c]) - q;
        let p2 = unpack_pt(curves[c + 1u]) - q;
        let p3 = unpack_pt(curves[c + 2u]) - q;
        if max(max(p1.x, p2.x), p3.x) * ppu.x < -0.5 {
            break;
        }
        let code = root_code(p1.y, p2.y, p3.y);
        if code != 0u {
            let r = solve_quad(p1, p2, p3) * ppu.x;
            if (code & 1u) != 0u {
                xcov += clamp(r.x + 0.5, 0.0, 1.0);
                xwgt = max(xwgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
            }
            if code > 1u {
                xcov -= clamp(r.y + 0.5, 0.0, 1.0);
                xwgt = max(xwgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
            }
        }
    }

    var ycov = 0.0;
    var ywgt = 0.0;
    let vb = curves[base + 4u + n_h + band_of(q.x, lo.x, hi.x, n_v)];
    for (var i = 0u; i < min(vb >> 16u, MAX_BAND_CURVES); i++) {
        let c = at + 3u * curves[base + (vb & 0xFFFFu) + i];
        let p1 = (unpack_pt(curves[c]) - q).yx;
        let p2 = (unpack_pt(curves[c + 1u]) - q).yx;
        let p3 = (unpack_pt(curves[c + 2u]) - q).yx;
        if max(max(p1.x, p2.x), p3.x) * ppu.y < -0.5 {
            break;
        }
        let code = root_code(p1.y, p2.y, p3.y);
        if code != 0u {
            let r = solve_quad(p1, p2, p3) * ppu.y;
            if (code & 1u) != 0u {
                ycov -= clamp(r.x + 0.5, 0.0, 1.0);
                ywgt = max(ywgt, clamp(1.0 - abs(r.x) * 2.0, 0.0, 1.0));
            }
            if code > 1u {
                ycov += clamp(r.y + 0.5, 0.0, 1.0);
                ywgt = max(ywgt, clamp(1.0 - abs(r.y) * 2.0, 0.0, 1.0));
            }
        }
    }
    let weighted = abs(xcov * xwgt + ycov * ywgt) / max(xwgt + ywgt, 1.0 / 65536.0);
    return clamp(max(weighted, min(abs(xcov), abs(ycov))), 0.0, 1.0);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // A specialised pipeline (DR-30) knows its one mode: the others are compiled away.
    let mode = select(select(in.info.y, MODE_SOLID, PRIM_CLASS == CLASS_RECTS), MODE_SEGMENT, PRIM_CLASS == CLASS_EDGES);
    var colour = in.colour;
    var cov = 0.0;
    // Device px per unit of the shape and of the two clips: 1 in a flat view; from derivatives in
    // a spatial one, where shapes are evaluated in node units.
    var k = 1.0;
    var ka = 1.0;
    var kb = 1.0;
    var kc = 1.0;
    var ppu = in.shape.xy;
    var aperture = 1.0;
    if SPATIAL {
        k = px_per_unit_of(in.local);
        ka = px_per_unit_of(in.clip_pos.xy);
        kb = px_per_unit_of(in.clip_pos.zw);
        if CLIP_CHAIN {
            kc = px_per_unit_of(in.clip_pos_c);
        }
        let lx = length(vec2<f32>(dpdx(in.local.x), dpdy(in.local.x)));
        let ly = length(vec2<f32>(dpdx(in.local.y), dpdy(in.local.y)));
        ppu = vec2<f32>(1.0 / max(lx, 1e-6), 1.0 / max(ly, 1e-6));
        // Behind the world (C5): reversed Z, so nearer is larger; a relative tolerance for faces
        // coplanar with their slab's front (World DECISIONS.md W-20).
        let pixel = in.pos.xy - view.viewport.xy;
        let extent = max(floor(view.viewport.zw * view.world_scale + vec2<f32>(0.5)), vec2<f32>(1.0));
        let scale = extent / view.viewport.zw;
        let t = vec2<i32>(pixel * scale);
        let centre = (vec2<f32>(t) + vec2<f32>(0.5)) / scale;
        let slope = vec2<f32>(dpdx(in.pos.z), dpdy(in.pos.z));
        let face_depth = in.pos.z + dot(slope, centre - pixel);
        let wd = textureLoad(surface_tex[view.depth_tex], t, 0).r;
        aperture = door_coverage(in.pos.xy, in.pos.z);
        if view.openings[2].w != 0.0 {
            let step = vec2<f32>(2.0) / view.viewport.zw;
            let ray = vec3<f32>(pixel * step - vec2<f32>(1.0), 1.0);
            let parent = view.door[2];
            for (var i = 0u; i < 9u; i += 3u) {
                let z = view.openings[i+2u];
                if z.w == 0.0 { break; }
                let depth = dot(z.xyz, ray);
                if depth <= in.pos.z { continue; }
                if parent.w > 0.0 && (depth > dot(parent.xyz, ray) || depth < parent.w) { continue; }
                let cx = door_edge(depth, z.xy, view.openings[i].xyz, ray, step);
                let cy = door_edge(depth, z.xy, view.openings[i+1u].xyz, ray, step);
                aperture *= 1.0 - min(cx, cy);
            }
        }
        if face_depth < wd - wd * 0.00006103515625 || aperture <= 0.0 {
            discard;
        }
    }

    if mode == MODE_SOLID {
        let d = sd_rrect(in.local, in.shape.xy, in.radii);
        cov = coverage(d * k);
        let b = in.border;
        if b.x + b.y + b.z + b.w > 0.0 {
            // Inner outline: the box inset by the four border widths.
            let inner_half = in.shape.xy - vec2<f32>(b.x + b.z, b.y + b.w) * 0.5;
            let inner_centre = vec2<f32>(b.x - b.z, b.y - b.w) * 0.5;
            let shrink = max(max(b.x, b.y), max(b.z, b.w));
            let inner_radii = max(in.radii - vec4<f32>(shrink, shrink, shrink, shrink), vec4<f32>(0.0, 0.0, 0.0, 0.0));
            let di = sd_rrect(in.local - inner_centre, inner_half, inner_radii);
            colour = mix(in.colour2, in.colour, coverage(di * k));
        }
    } else if mode == MODE_GLYPH_ATLAS {
        var c: f32;
        if PREVIEW_TEXT && in.info.w == 1u {
            // A store miniature's glyph smaller than its raster: the raster's coverage over the
            // pixel's footprint (4 × 4 taps inside the glyph's texels), as a raster at that size
            // would have it, faint where the old copy's text was faint.
            let step = in.shape.z * 0.25;
            c = 0.0;
            for (var i = 0; i < 4; i++) {
                for (var j = 0; j < 4; j++) {
                    let at = clamp(in.local + (vec2<f32>(f32(i), f32(j)) - vec2<f32>(1.5, 1.5)) * step, in.radii.xy, in.radii.zw);
                    c += textureSampleLevel(atlas, atlas_samp, at * ATLAS_INV, in.info.z, 0.0).r;
                }
            }
            c *= 0.0625;
        } else {
            c = textureSampleLevel(atlas, atlas_samp, in.local * ATLAS_INV, in.info.z, 0.0).r;
        }
        cov = glyph_weight(c, colour);
    } else if mode == MODE_GLYPH_CURVE {
        cov = glyph_weight(curve_coverage(in.info.w, in.local, ppu), colour);
    } else if mode == MODE_PICKER {
        let d = sd_rrect(in.local, in.shape.xy, in.radii);
        cov = coverage(d * k);
        let uv = clamp(in.local / max(2.0 * in.shape.xy, vec2<f32>(1e-6)) + vec2<f32>(0.5, 0.5), vec2<f32>(0.0), vec2<f32>(1.0));
        var rgb: vec3<f32>;
        if in.info.x == KIND_PICKER_HSV {
            rgb = hsv_to_rgb(in.colour2.x, uv.x, 1.0 - uv.y);
        } else {
            rgb = hsv_to_rgb(select(uv.y, uv.x, in.shape.x >= in.shape.y), 1.0, 1.0);
        }
        colour = vec4<f32>(rgb, 1.0) * in.colour.a;
    } else if mode == MODE_ALPHA_MASK {
        if in.shape.w <= 1.0 {
            cov = textureSampleLevel(surface_tex[in.info.z], tex_samp, in.local, 0.0).a;
        } else {
            for (var i = 0; i < 4; i++) {
                for (var j = 0; j < 4; j++) {
                    let at = in.local + (vec2<f32>(f32(i), f32(j)) - vec2<f32>(1.5)) * in.shape.yz;
                    cov += textureSampleLevel(surface_tex[in.info.z], tex_samp, at, in.shape.x).a;
                }
            }
            cov *= 0.0625;
        }
    } else if mode == MODE_TEXTURE {
        // Premultiplied texels times the premultiplied tint. An sRGB picture was decoded and
        // filtered in linear light; it is encoded again, as everything blends in encoded space.
        var t = textureSampleLevel(surface_tex[in.info.z], tex_samp, in.local, in.shape.x);
        if (in.info.w & SURF_SRGB) != 0u {
            t = vec4<f32>(srgb_encode(t.rgb), t.a);
        }
        // An opaque program surface in a format with alpha shows its colour as stored, whatever
        // its alpha holds: as a display plane shows it with blend mode None (render's DR-84).
        if (in.info.w & SURF_OPAQUE) != 0u {
            t.a = 1.0;
        }
        colour = t * in.colour;
        cov = 1.0;
    } else if mode == MODE_SEGMENT {
        let len = in.shape.x;
        let hw = in.shape.y;
        let la = in.shape.z;
        let lb = in.shape.w;
        let hh = in.radii.x;
        let x = in.local.x;
        let y = abs(in.local.y);
        // The stroke runs between the bases of the arrow heads, with round caps.
        let cx = clamp(x, la, len - lb);
        var d = length(vec2<f32>(x - cx, y)) - hw;
        if lb > 0.0 {
            // Triangle with its tip at x = len and its base at x = len - lb.
            let slope = (y * lb - hh * (len - x)) / sqrt(lb * lb + hh * hh);
            d = min(d, max(max(len - lb - x, x - len), slope));
        }
        if la > 0.0 {
            let slope = (y * la - hh * x) / sqrt(la * la + hh * hh);
            d = min(d, max(max(x - la, -x), slope));
        }
        cov = coverage(d * k);
    } else if mode == MODE_SHADOW {
        let half = in.shape.xy;
        let r = max(max(in.radii.x, in.radii.y), max(in.radii.z, in.radii.w));
        // The item covers this part anyway: skip the fill under its own opaque box (C5).
        let inset = half - vec2<f32>(r, r);
        if abs(in.local.x) < inset.x && abs(in.local.y) < inset.y {
            discard;
        }
        let sigma = max(in.border.z, 0.25);
        let grown = half + vec2<f32>(in.border.w, in.border.w);
        cov = clamp(shadow(in.local - in.border.xy, grown, sigma, min(r + in.border.w, min(grown.x, grown.y))), 0.0, 1.0);
        colour = in.colour2;
    }

    cov = cov * clip_coverage(in.clip_pos.xy, in.clip_a, ka) * clip_coverage(in.clip_pos.zw, in.clip_b, kb);
    if CLIP_CHAIN {
        cov = cov * clip_coverage(in.clip_pos_c, in.clip_c, kc);
    }
    return colour * (cov * aperture);
}
