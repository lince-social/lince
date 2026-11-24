// The canvas background: one full-view triangle whose fragment stage computes the grid pattern
// (design: 02d §8.2, kept by 04c C5). It writes every pixel inside the scissor opaquely, which is
// what lets a partial redraw start from a known state.
//
// The phase of the pattern is computed on the CPU in f64 from the view's cell and offset, so it
// is exact far from the origin; the shader only sees view-relative device pixels.

struct GridParams {
    bg: vec4<f32>,          // background colour, opaque
    line: vec4<f32>,        // line colour, premultiplied
    centre: vec2<f32>,      // device px of the view centre, relative to the target
    phase: vec2<f32>,       // pattern phase at the view centre, in [0, 1) cells
    spacing_px: f32,        // device px between lines
    thickness_px: f32,      // device px of line width
    strength: f32,          // 0 when the spacing is too small to resolve, else up to 1
    pad: f32,
}

var<immediate> grid: GridParams;

@vertex
fn vs_main(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    // (-1,-1) (3,-1) (-1,3): covers the viewport with one triangle.
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    return vec4<f32>(x * 2.0 - 1.0, y * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    if grid.strength <= 0.0 {
        return grid.bg;
    }
    // Position in cells, then distance in device px to the nearest line on each axis.
    let p = (frag.xy - grid.centre) / grid.spacing_px + grid.phase;
    let d = abs(fract(p + vec2<f32>(0.5, 0.5)) - vec2<f32>(0.5, 0.5)) * grid.spacing_px;
    let half_w = grid.thickness_px * 0.5;
    let c = clamp(vec2<f32>(half_w + 0.5, half_w + 0.5) - d, vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0));
    let cov = max(c.x, c.y) * grid.strength;
    return grid.bg * (1.0 - cov * grid.line.a) + grid.line * cov;
}
