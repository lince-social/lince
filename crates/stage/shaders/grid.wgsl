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
    reach: f32,             // each arm's length from a crossing, in cells: 0.5 and over is the full
                            // lines, less is the old themes' crosses (`CanvasPattern` ÷ 200)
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
    let local = frag.xy - grid.centre;
    let cell = floor(local / grid.spacing_px + grid.phase + 0.5);
    var crossing = (cell - grid.phase) * grid.spacing_px;
    let half_w = grid.thickness_px * 0.5;
    if grid.thickness_px >= 1.0 {
        let edge_offset = fract(grid.centre) - half_w;
        let subpixels_per_px = 256.0;
        let edge = round((crossing + edge_offset) * subpixels_per_px) / subpixels_per_px;
        crossing = floor(edge + 0.5) - edge_offset;
    }
    let d = abs(local - crossing);
    // The old canvas pattern: each line drawn only `reach` cells either side of a crossing, with
    // round ends. Past each arm's end, the distance along the line counts too; at a reach of half
    // a cell or more nothing is past an end and this is the distance to the nearest line.
    var dist = min(d.x, d.y);
    if grid.reach < 0.5 {
        let past = max(d - grid.reach * grid.spacing_px, vec2<f32>(0.0));
        dist = min(length(vec2<f32>(past.x, d.y)), length(vec2<f32>(d.x, past.y)));
    }
    let cov = clamp(half_w + 0.5 - dist, 0.0, 1.0) * grid.strength;
    return grid.bg * (1.0 - cov * grid.line.a) + grid.line * cov;
}
