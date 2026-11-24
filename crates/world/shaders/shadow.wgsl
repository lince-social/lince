// The depth-only pass of one shadowed light (C9.1: one depth-only pipeline draws shadows).
// Prefixed by common.wgsl. No fragment stage.

@group(0) @binding(0) var<uniform> light_view: ShadowViewGpu;
@group(0) @binding(1) var<storage, read> objects: array<ObjectGpu>;
@group(0) @binding(3) var<storage, read> vertices: array<Vertex>;

@vertex
fn vs_shadow(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    let o = objects[ii];
    let v = vertices[vi];
    let rel = cell_rel(o.cell, light_view.cell, object_local(o, vec3<f32>(v.pos[0], v.pos[1], v.pos[2])), light_view.off);
    if (o.material_flags & (OF_HIDDEN | OF_SPLATS | OF_NO_CAST)) != 0u {
        return vec4<f32>(0.0, 0.0, 2.0, 1.0);
    }
    return light_view.rel_to_clip * vec4<f32>(rel, 1.0);
}
