enable wgpu_binding_array;

// A world layer's image over a spatial view (design: 04c C9.2, WorldBlit and OverBlit): one
// full-view triangle sampling the sub-rectangle the layer's pass rendered at scale `s`, blended
// premultiplied (the colour layer is opaque, so it replaces what is under it).

struct BlitParams {
    // Texture index in the scene's array.
    tex: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    // Device rectangle of the view on the target: x, y, w, h.
    viewport: vec4<f32>,
    // Normalised texture coordinates of the view's far corner (the sub-rectangle at scale s).
    uv_max: vec2<f32>,
    pad3: vec2<f32>,
}

@group(0) @binding(11) var atlas_samp: sampler;
@group(0) @binding(16) var surface_tex: binding_array<texture_2d<f32>, 4096>;

struct DoorView {
    prefix: array<vec4<f32>, 6>,
    viewport: vec4<f32>,
    settings: array<vec4<f32>, 2>,
    door: array<vec4<f32>, 6>,
}
@group(0) @binding(12) var<uniform> view: DoorView;
var<immediate> blit: BlitParams;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let aperture = door_coverage(frag.xy, 0.0);
    if aperture <= 0.0 { discard; }
    let uv = (frag.xy - blit.viewport.xy) / blit.viewport.zw * blit.uv_max;
    return textureSampleLevel(surface_tex[blit.tex], atlas_samp, uv, 0.0) * aperture;
}
