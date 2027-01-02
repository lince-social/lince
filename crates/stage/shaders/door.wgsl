fn door_edge(depth: f32, z: vec2<f32>, axis: vec3<f32>, ray: vec3<f32>, step: vec2<f32>) -> f32 {
    let projected = dot(axis, ray);
    let gradient = (z - select(-axis.xy, axis.xy, projected >= 0.0)) * step;
    let width = max(abs(gradient.x) + abs(gradient.y), 1e-12);
    return clamp(0.5 + (depth - abs(projected)) / width, 0.0, 1.0);
}

fn door_coverage(pixel: vec2<f32>, face: f32) -> f32 {
    if view.door[2].w == 0.0 { return 1.0; }
    let offset = pixel - view.viewport.xy;
    let step = vec2<f32>(2.0) / view.viewport.zw;
    let ray = vec3<f32>(step * offset - vec2<f32>(1.0), 1.0);
    var inner = 0.0;
    var coverage = 1.0;
    for (var i = 0u; i < 6u; i += 3u) {
        let z = view.door[i+2u];
        if z.w == 0.0 { break; }
        let depth = dot(z.xyz, ray);
        let x = view.door[i];
        let y = view.door[i+1u];
        if depth <= 0.0 { return 0.0; }
        if i == 0u && face > 0.0 && (face > depth || face < z.w) { return 0.0; }
        if i > 0u && (inner > depth || inner < z.w) { return 0.0; }
        coverage = min(coverage, door_edge(depth, z.xy, x.xyz, ray, step));
        coverage = min(coverage, door_edge(depth, z.xy, y.xyz, ray, step));
        if coverage <= 0.0 { return 0.0; }
        inner = depth;
        if y.w > 0.0 {
            let extent = max(floor(view.viewport.zw * y.w + vec2<f32>(0.5)), vec2<f32>(1.0));
            let point = vec2<i32>(offset * (extent / view.viewport.zw));
            let foreground = textureLoad(surface_tex[u32(x.w)], point, 0).r;
            if foreground > depth * 1.002 { return 0.0; }
        }
    }
    return coverage;
}
