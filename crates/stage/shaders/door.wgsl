fn through_door(pixel: vec2<f32>, face: f32) -> bool {
    if view.door[2].w == 0.0 { return true; }
    let offset = pixel - view.viewport.xy;
    let ray = vec3<f32>(2.0 * offset / view.viewport.zw - vec2<f32>(1.0), 1.0);
    var inner = 0.0;
    for (var i = 0u; i < 6u; i += 3u) {
        let z = view.door[i+2u];
        if z.w == 0.0 { break; }
        let depth = dot(z.xyz, ray);
        let x = view.door[i];
        let y = view.door[i+1u];
        if depth <= 0.0 || abs(dot(x.xyz, ray)) > depth || abs(dot(y.xyz, ray)) > depth { return false; }
        if i == 0u && face > 0.0 && (face > depth || face < z.w) { return false; }
        if i > 0u && (inner > depth || inner < z.w) { return false; }
        inner = depth;
        if y.w > 0.0 {
            let point = vec2<i32>(offset * y.w);
            let foreground = textureLoad(surface_tex[u32(x.w)], point, 0).r;
            if foreground > depth * 1.002 { return false; }
        }
    }
    return true;
}
