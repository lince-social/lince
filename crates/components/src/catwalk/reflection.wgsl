fn shade(uv: vec2<f32>, t: f32) -> vec4<f32> {
    let position = dot(uv, vec2<f32>(0.72, 0.28));
    let angle = (position - 0.21) * 5.0 - t * 0.09;
    let band = 0.5 + 0.5 * cos(angle);
    let sheen = pow(band, 7.0);
    let glint = smoothstep(0.97, 1.0, cos(angle - 0.36));
    return vec4<f32>(1.0, 1.0, 1.0, 0.16 * sheen + 0.05 * glint);
}
