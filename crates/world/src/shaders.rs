//! The world's WGSL and what the Stage needs to make a pipeline from each entry point (C9.1).
//!
//! The Stage owns translation (naga, on its Prep thread, G6) and every Vulkan object. This module
//! gives it the sources and, per pass, the fixed-function state and the bindings, so a world pass
//! on the Stage is: create the pipeline from a [`PassDesc`], bind the listed resources, record the
//! draws. All passes use set 0; binding numbers are the Vulkan ones.

/// The opaque pass and the ground: common.wgsl + world.wgsl.
pub const WORLD_WGSL: &str = concat!(
    "enable wgpu_binding_array;\n",
    include_str!("../shaders/common.wgsl"),
    include_str!("../shaders/world.wgsl")
);
/// The depth-only shadow pass: common.wgsl + shadow.wgsl.
pub const SHADOW_WGSL: &str = concat!(
    include_str!("../shaders/common.wgsl"),
    include_str!("../shaders/shadow.wgsl")
);
/// The splat pass and the flat view's splat tiles: common.wgsl + splat.wgsl.
pub const SPLAT_WGSL: &str = concat!(
    include_str!("../shaders/common.wgsl"),
    include_str!("../shaders/splat.wgsl")
);

/// Formats of the world layer's images (C9.1).
pub mod formats {
    /// `WorldLayer.colour`: lit output in linear light, stored as sRGB (the hardware encodes).
    pub const COLOUR: &str = "R8G8B8A8_SRGB";
    /// `WorldLayer.depth` and the shadow maps: reversed Z.
    pub const DEPTH: &str = "D32_SFLOAT";
    /// `WorldLayer.over` and the flat view's splat image: premultiplied and display-referred, as
    /// splats were trained to blend (DECISIONS.md W-44). UNORM, not sRGB.
    pub const OVER: &str = "R8G8B8A8_UNORM";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topology {
    TriangleList,
    TriangleStrip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    None,
    Back,
}

/// Depth comparison; reversed Z, so "nearer passes" is `Greater`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Greater,
    GreaterOrEqual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// Replace.
    Opaque,
    /// `ONE, ONE_MINUS_SRC_ALPHA` for colour and alpha.
    PremultipliedOver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKind {
    Uniform,
    StorageRead,
    /// A sampled depth texture (`texture_depth_2d`, `texture_depth_2d_array`).
    DepthTexture,
    /// A comparison sampler: `GREATER_OR_EQUAL`, linear filtering, clamp to edge.
    ComparisonSampler,
    /// An array of sampled colour textures of length [`crate::gpu::MAX_WORLD_TEXTURES`]
    /// (the Stage's bindless image table may stand behind it).
    TextureArray,
    /// A filtering sampler: repeat, trilinear.
    Sampler,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub binding: u32,
    pub kind: BindingKind,
    pub vertex: bool,
    pub fragment: bool,
    /// What the Stage binds there.
    pub what: &'static str,
}

/// Everything a pipeline needs besides the target formats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassDesc {
    pub name: &'static str,
    pub source: &'static str,
    pub vertex: &'static str,
    pub fragment: Option<&'static str>,
    pub topology: Topology,
    pub cull: Cull,
    /// Front faces wind clockwise in framebuffer coordinates under the world's conventions
    /// (DECISIONS.md W-04; checked by `cull::tests::front_faces_are_clockwise_on_screen`).
    pub front_face_clockwise: bool,
    pub depth_test: Option<Compare>,
    pub depth_write: bool,
    /// Constant and slope depth bias (signed for reversed Z).
    pub depth_bias: Option<(f32, f32)>,
    pub blend: Blend,
    /// Has a colour attachment.
    pub colour: bool,
    pub bindings: &'static [Binding],
}

const fn b(
    binding: u32,
    kind: BindingKind,
    vertex: bool,
    fragment: bool,
    what: &'static str,
) -> Binding {
    Binding {
        binding,
        kind,
        vertex,
        fragment,
        what,
    }
}

const W_VIEW: Binding = b(
    0,
    BindingKind::Uniform,
    true,
    true,
    "WorldViewGpu of this view and frame",
);
const W_OBJECTS: Binding = b(
    1,
    BindingKind::StorageRead,
    true,
    true,
    "the object table, [ObjectGpu]",
);
const W_MATERIALS: Binding = b(
    2,
    BindingKind::StorageRead,
    false,
    true,
    "the material table, [MaterialGpu]",
);
const W_VERTICES: Binding = b(
    3,
    BindingKind::StorageRead,
    true,
    false,
    "the vertex arena, [Vertex]",
);
const W_SHADOWS: Binding = b(
    4,
    BindingKind::DepthTexture,
    false,
    true,
    "the shadow maps, a 2-layer D32F array",
);
const W_SHADOW_SAMPLER: Binding = b(
    5,
    BindingKind::ComparisonSampler,
    false,
    true,
    "shadow sampler",
);
const W_HOLES: Binding = b(
    6,
    BindingKind::StorageRead,
    false,
    true,
    "ground holes, HOLE_SLOTS windows of HOLE_WORDS u32 (crate::terrain::Terrain::holes)",
);
const W_TEXTURES: Binding = b(7, BindingKind::TextureArray, false, true, "world textures");
const W_SAMPLER: Binding = b(8, BindingKind::Sampler, false, true, "texture sampler");
const W_INSTANCES: Binding = b(
    9,
    BindingKind::StorageRead,
    true,
    false,
    "the instance list, INSTANCE_LIST_CAPACITY u32 object rows (crate::instances)",
);

/// One descriptor set layout serves the opaque draws and the ground in the same render pass:
/// the union of their bindings.
pub const WORLD_SET: &[Binding] = &[
    W_VIEW,
    W_OBJECTS,
    W_MATERIALS,
    W_VERTICES,
    W_SHADOWS,
    W_SHADOW_SAMPLER,
    W_HOLES,
    W_TEXTURES,
    W_SAMPLER,
    W_INSTANCES,
];
const OPAQUE_BINDINGS: &[Binding] = &[
    W_VIEW,
    W_OBJECTS,
    W_MATERIALS,
    W_VERTICES,
    W_SHADOWS,
    W_SHADOW_SAMPLER,
    W_TEXTURES,
    W_SAMPLER,
    W_INSTANCES,
];
const GROUND_BINDINGS: &[Binding] = &[
    W_VIEW,
    W_MATERIALS,
    W_SHADOWS,
    W_SHADOW_SAMPLER,
    W_HOLES,
    W_TEXTURES,
    W_SAMPLER,
];

/// Everything opaque in the world layer: one indexed indirect multi-draw of the world list,
/// index buffer = the index arena (u32), no vertex buffers (vertices are pulled). A draw whose
/// `first_instance` is at least [`crate::gpu::INSTANCED`] draws occurrences of a population: its
/// object rows come from the instance list (binding 9).
pub const OPAQUE: PassDesc = PassDesc {
    name: "world-opaque",
    source: WORLD_WGSL,
    vertex: "vs_main",
    fragment: Some("fs_main"),
    topology: Topology::TriangleList,
    cull: Cull::Back,
    front_face_clockwise: true,
    depth_test: Some(Compare::Greater),
    depth_write: true,
    depth_bias: None,
    blend: Blend::Opaque,
    colour: true,
    bindings: OPAQUE_BINDINGS,
};

/// The same geometry, clipping and reversed depth test for fully opaque scale layers.
pub const SCALE_OPAQUE: PassDesc = PassDesc {
    name: "scale-opaque",
    fragment: Some("fs_scale_opaque"),
    bindings: &[
        W_VIEW,
        W_OBJECTS,
        W_MATERIALS,
        W_VERTICES,
        W_SHADOWS,
        W_SHADOW_SAMPLER,
        W_INSTANCES,
    ],
    ..OPAQUE
};

/// Ordered atom quads per instance of the shared index prefix in `vs_atom`.
pub const ATOMS_PER_INSTANCE: u32 = 64;

/// Orthographic sphere impostors use per-fragment depth and a packed site buffer.
pub const ATOMS: PassDesc = PassDesc {
    name: "scale-atoms",
    vertex: "vs_atom",
    fragment: Some("fs_atom"),
    bindings: &[W_VIEW, W_OBJECTS, W_VERTICES],
    ..OPAQUE
};

/// The ground, after the opaque draws in the same render pass: `vkCmdDraw(6, 1, 0, 0)`.
/// It loses ties: a constant and slope bias pushes it away (reversed Z: negative), so a floor or a
/// slab whose face lies in the canvas plane wins over it everywhere (W-66).
pub const GROUND: PassDesc = PassDesc {
    name: "world-ground",
    vertex: "vs_ground",
    fragment: Some("fs_ground"),
    bindings: GROUND_BINDINGS,
    depth_bias: Some((-1.0, -1.0)),
    ..OPAQUE
};

/// One shadow map: the light's world list as an indexed indirect multi-draw into one layer.
pub const SHADOW: PassDesc = PassDesc {
    name: "world-shadow",
    source: SHADOW_WGSL,
    vertex: "vs_shadow",
    fragment: None,
    topology: Topology::TriangleList,
    cull: Cull::Back,
    front_face_clockwise: true,
    depth_test: Some(Compare::Greater),
    depth_write: true,
    depth_bias: Some((-2.0, -2.5)),
    blend: Blend::Opaque,
    colour: false,
    bindings: &[
        b(
            0,
            BindingKind::Uniform,
            true,
            false,
            "ShadowViewGpu of this light",
        ),
        b(1, BindingKind::StorageRead, true, false, "the object table"),
        b(3, BindingKind::StorageRead, true, false, "the vertex arena"),
    ],
};

const SPLAT_UNIFORM: Binding = b(0, BindingKind::Uniform, true, true, "SplatViewGpu");
const SPLAT_OBJECTS: Binding = b(1, BindingKind::StorageRead, true, false, "the object table");
const SPLAT_CHUNKS: Binding = b(
    2,
    BindingKind::StorageRead,
    true,
    false,
    "the chunk-slot table, [SplatChunkGpu]",
);
const SPLAT_ARENA: Binding = b(
    3,
    BindingKind::StorageRead,
    true,
    false,
    "the splat arena, [SplatGpu] (block headers and splats)",
);
const SPLAT_ORDER: Binding = b(
    4,
    BindingKind::StorageRead,
    true,
    false,
    "the order of the latest SplatFrame or flat tile, [u32]",
);
const SPLAT_BINDINGS: &[Binding] = &[
    SPLAT_UNIFORM,
    SPLAT_OBJECTS,
    SPLAT_CHUNKS,
    SPLAT_ARENA,
    SPLAT_ORDER,
    b(
        5,
        BindingKind::DepthTexture,
        false,
        true,
        "the world layer's depth (D32F)",
    ),
    b(
        6,
        BindingKind::StorageRead,
        true,
        false,
        "the SH arena: view-dependent colour, [u32] (any valid buffer when no chunk has it)",
    ),
];
const FLAT_SPLAT_BINDINGS: &[Binding] = &[
    SPLAT_UNIFORM,
    SPLAT_OBJECTS,
    SPLAT_CHUNKS,
    SPLAT_ARENA,
    SPLAT_ORDER,
];

/// The `over` pass: `vkCmdDraw(4, n, 0, 0)` with `n` = the order's length, into `over` cleared to
/// transparent; no depth attachment (each fragment tests the world depth itself).
pub const SPLATS: PassDesc = PassDesc {
    name: "world-splats",
    source: SPLAT_WGSL,
    vertex: "vs_splat",
    fragment: Some("fs_splat"),
    topology: Topology::TriangleStrip,
    cull: Cull::None,
    front_face_clockwise: true,
    depth_test: None,
    depth_write: false,
    depth_bias: None,
    blend: Blend::PremultipliedOver,
    colour: true,
    bindings: SPLAT_BINDINGS,
};

/// One tile of the flat view's splat image (C9.5): orthographic, no world depth.
pub const FLAT_SPLATS: PassDesc = PassDesc {
    name: "flat-splats",
    vertex: "vs_flat",
    fragment: Some("fs_flat"),
    bindings: FLAT_SPLAT_BINDINGS,
    ..SPLATS
};

/// Every pass, for the Stage's Prep thread.
pub const PASSES: [PassDesc; 7] = [
    OPAQUE,
    SCALE_OPAQUE,
    ATOMS,
    GROUND,
    SHADOW,
    SPLATS,
    FLAT_SPLATS,
];
