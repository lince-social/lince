//! `#[repr(C)]` layouts shared with the world shaders (`04c` C9.1, C2.1).
//!
//! Every struct here has a WGSL twin in `shaders/common.wgsl` (or `splat.wgsl`); the test
//! `tests/shaders.rs` reflects the WGSL with naga and checks every size and member offset against
//! these definitions. Storage-buffer structs use scalar arrays rather than `vec3`/`vec4` where a
//! WGSL vector would add alignment padding the design's sizes do not have.
//!
//! What the Stage does with them:
//!
//! | Layout | Lives in | Written |
//! | --- | --- | --- |
//! | [`ObjectGpu`] | the object [`crate::world::Table`], a storage buffer | by staged copies at the head of a frame (G3) |
//! | [`MaterialGpu`] | the material table, a storage buffer | the same |
//! | [`Vertex`], `u32` indices | the shared vertex and index arena | uploads under the budget of C7 |
//! | [`DrawIndexed`] | the frame's staging slice, read by `vkCmdDrawIndexedIndirect` | per world list |
//! | `u32` object rows | the instance list (binding 9, [`INSTANCE_LIST_CAPACITY`]) | per view, when its layer is drawn |
//! | [`WorldViewGpu`] | the frame's staging slice, a uniform | per spatial frame |
//! | [`ShadowViewGpu`] | a uniform per shadow pass | per shadow pass |
//! | [`SplatGpu`] | the splat arena, a storage buffer | uploads of resident chunks |
//! | [`SplatChunkGpu`] | the chunk-slot table, a storage buffer | when a chunk becomes resident |
//! | [`SplatViewGpu`] | a uniform per splat pass | per `over` pass or flat tile |

use bytemuck::{Pod, Zeroable};

/// One world object: an item's slab, a room proxy, a model mesh instance, a terrain tile, a shader
/// mesh, or a splat cloud's frame. 72 bytes, as C9.1 states.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ObjectGpu {
    /// The three rows of the 3 × 4 affine taking object-local coordinates to units from the origin
    /// of `cell`.
    pub model: [f32; 12],
    pub cell: [i32; 3],
    /// Material slot in the low 16 bits, [`object_flags`] in the high 16.
    pub material_flags: u32,
    /// Up to four light slots, one byte each, strongest first; `0xFF` ends the list.
    pub lights: u32,
    /// sRGB8 RGBA multiplied into the material's base colour (an item's summary colour on its
    /// slab); `0xFFFF_FFFF` leaves it unchanged.
    pub tint: u32,
}

/// Bits of [`ObjectGpu::material_flags`] above the material slot.
pub mod object_flags {
    /// Not drawn (also culled on the CPU; kept so a stale command draws nothing).
    pub const HIDDEN: u32 = 1 << 16;
    /// Casts no shadow, whatever its material says.
    pub const NO_CAST: u32 = 1 << 17;
    /// Receives no shadow, whatever its material says.
    pub const NO_RECEIVE: u32 = 1 << 18;
    /// A splat cloud's frame: read by the splat pass, never drawn by the opaque pass.
    pub const SPLATS: u32 = 1 << 19;
    /// A terrain tile: its material is the ground's, its pattern follows world coordinates.
    pub const TERRAIN: u32 = 1 << 20;
}

/// A material: one row of the material table (C9.1). 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct MaterialGpu {
    /// Linear RGB and alpha.
    pub base: [f32; 4],
    /// Linear RGB radiance added after lighting, already multiplied by the view's exposure scale.
    pub emissive: [f32; 3],
    pub roughness: f32,
    /// Texture and pattern repeats per unit of the mesh's uv. Ground: x is the grid spacing in
    /// world units.
    pub repeat: [f32; 2],
    pub metallic: f32,
    /// [`material_flags`].
    pub flags: u32,
    /// Index into the world texture array, `NO_TEXTURE` for none.
    pub tex: u32,
    /// sRGB8 RGBA of the pattern's marks (grid lines, grout, grain).
    pub pattern_colour: u32,
    /// Ground: line thickness in pixels. Tiles: grout width as a fraction of a tile.
    pub pattern_a: f32,
    /// Ground: how far a mark's arms reach toward the next crossing, 0–1.
    pub pattern_b: f32,
}

/// Bits of [`MaterialGpu::flags`].
pub mod material_flags {
    /// Lit by the lights (Lambert + GGX); otherwise base colour plus emissive.
    pub const LIT: u32 = 1;
    pub const CAST: u32 = 2;
    pub const RECEIVE: u32 = 4;
    /// Samples `texture` as base colour.
    pub const TEXTURED: u32 = 8;
    /// Fragments with base alpha below one half are discarded.
    pub const CUTOUT: u32 = 16;
    /// Procedural pattern, bits 8–11: one of the `PATTERN_*` values shifted by `PATTERN_SHIFT`.
    pub const PATTERN_SHIFT: u32 = 8;
    pub const PATTERN_MASK: u32 = 0xF << PATTERN_SHIFT;
    pub const PATTERN_NONE: u32 = 0;
    pub const PATTERN_GRAIN: u32 = 1;
    pub const PATTERN_TILES: u32 = 2;
    pub const PATTERN_BRUSHED: u32 = 3;
    /// The canvas grid on the ground (`05t` §12), in world coordinates.
    pub const PATTERN_GROUND: u32 = 4;
}

/// No texture.
pub const NO_TEXTURE: u32 = u32::MAX;
/// Size of the world texture array the opaque pipeline declares.
pub const MAX_WORLD_TEXTURES: u32 = 64;
/// Lights in one view (`02e` §11.1: ≤ 8).
pub const MAX_LIGHTS: usize = 8;
/// Shadowed lights in one view (`02e` §11.1: ≤ 2).
pub const MAX_SHADOWS: usize = 2;
/// Lights per object (C9.1).
pub const LIGHTS_PER_OBJECT: usize = 4;
/// The end marker in [`ObjectGpu::lights`].
pub const NO_LIGHT: u8 = 0xFF;

/// One light as a view sees it, relative to the camera. 64 bytes. (C2.1 sketches 16 bytes per
/// light; a light with a position, a direction, a colour, a range and a shadow does not fit:
/// DECISIONS.md W-12.)
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct LightGpu {
    /// Camera-relative position (point and spot lights).
    pub pos: [f32; 3],
    /// [`light_kind`].
    pub kind: u32,
    /// Linear colour × intensity × the view's exposure scale.
    pub colour: [f32; 3],
    /// Distance at which the light's reach ends, units.
    pub range: f32,
    /// The direction the light shines (directional and spot lights).
    pub dir: [f32; 3],
    /// Cosine of the cone's outer half-angle (spot lights and shadowed point lights).
    pub cos_outer: f32,
    /// Layer of its shadow map, or −1.
    pub shadow: i32,
    /// Cosine of the cone's inner half-angle.
    pub cos_inner: f32,
    pub _pad: [u32; 2],
}

pub mod light_kind {
    pub const OFF: u32 = 0;
    pub const DIRECTIONAL: u32 = 1;
    pub const POINT: u32 = 2;
    pub const SPOT: u32 = 3;
}

/// A shadow map as the opaque pass reads it. 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ShadowGpu {
    /// Camera-relative world → the light's clip space (its projection composed with the exact
    /// camera-to-light translation, in double precision, then rounded).
    pub rel_to_clip: [[f32; 4]; 4],
    /// One texel of the map, in its uv.
    pub texel: f32,
    /// Depth bias, in the map's (reversed) depth units.
    pub bias: f32,
    /// Offset along the surface normal before the lookup, units per texel of the map.
    pub normal_offset: f32,
    /// Layer in the shadow map array.
    pub layer: u32,
}

/// The uniform of the opaque pass and of the ground (C9.2). 848 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct WorldViewGpu {
    /// The camera's cell and offset: the view origin of `rel`.
    pub cell: [i32; 3],
    /// [`world_view_flags`].
    pub flags: u32,
    pub off: [f32; 3],
    /// Seconds, wrapping hourly (patterns that move).
    pub time: f32,
    /// Camera-relative world → clip; see [`crate::camera::Camera::rel_to_clip`].
    pub rel_to_clip: [[f32; 4]; 4],
    /// The sub-rectangle of the target this pass renders: x, y, w, h in pixels (scale `s`).
    pub viewport: [f32; 4],
    /// Linear ambient light × exposure scale in xyz (the room's or the workspace's); w unused.
    pub ambient: [f32; 4],
    /// Ground: x the camera-relative z of the canvas plane (−camera z); y and z the camera's x and
    /// y modulo the grid spacing; w the focal length in target pixels.
    pub ground: [f32; 4],
    /// x lights per object (tier), y shadow taps (tier: 0, 1 or 4), z the ground's material slot,
    /// w the ground's light word (as [`ObjectGpu::lights`]).
    pub params: [u32; 4],
    /// Ground holes: x, y the camera's position relative to the first corner of the window of
    /// tiles ([`HOLE_WINDOW`] on a side), units; z the window's slot in the buffer (each spatial
    /// view of a world has its own, [`HOLE_SLOTS`]); w the tile size, units.
    pub holes: [f32; 4],
    pub lights: [LightGpu; MAX_LIGHTS],
    pub shadows: [ShadowGpu; MAX_SHADOWS],
}

pub mod world_view_flags {
    /// Shadows off for this frame whatever the tier says.
    pub const NO_SHADOWS: u32 = 1;
    /// Draw no ground (the workspace has none).
    pub const NO_GROUND: u32 = 2;
}

/// Side of the window of terrain tiles around the camera inside which the ground plane gives way
/// to terrain meshes; one bit per tile in the `holes` storage buffer (DECISIONS.md W-31).
pub const HOLE_WINDOW: i32 = 64;
/// Words of one window of the `holes` buffer.
pub const HOLE_WORDS: usize = (HOLE_WINDOW * HOLE_WINDOW / 32) as usize;
/// Windows the `holes` buffer holds: one per spatial view of a world (the Stage's DW-24; a fifth
/// view shares the last).
pub const HOLE_SLOTS: usize = 4;

/// The uniform of one shadow pass: the light's view. 96 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ShadowViewGpu {
    /// The light's view origin as cell and offset.
    pub cell: [i32; 3],
    pub flags: u32,
    pub off: [f32; 3],
    pub _pad: f32,
    /// Light-relative world → the map's clip space.
    pub rel_to_clip: [[f32; 4]; 4],
}

/// One vertex of the shared arena, pulled by `vertex_index`. 28 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    /// Octahedral unit normal ([`crate::math::oct_encode`]).
    pub normal: u32,
    pub uv: [f32; 2],
    /// sRGB8 RGBA vertex colour.
    pub colour: u32,
}

/// `VkDrawIndexedIndirectCommand`. 20 bytes. `first_instance` is the object slot (C9.1);
/// `vertex_offset` is added to every index before the vertex is pulled.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct DrawIndexed {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

/// `first_instance` at or above this marks an instance draw (Workspace stage 019, D05.3): the
/// vertex stage reads its object row from the instance list (binding 9) at
/// `instance_index - INSTANCED`, so one draw covers every visible occurrence of a mesh at one
/// level. Below it, `first_instance` is the object slot as before.
pub const INSTANCED: u32 = 1 << 28;
/// Entries of the instance list (binding 9): object rows of the occurrences one view draws. A
/// fixed capacity (D05.5), 512 KiB; a view's occurrences past it are not drawn that frame.
pub const INSTANCE_LIST_CAPACITY: u32 = 131_072;

/// One splat. 16 bytes (`02e` §11.1). Quantised against the bounds of its block of 256 splats
/// (DECISIONS.md W-41):
///
/// | Word | Bits |
/// | --- | --- |
/// | 0 | position x:11 · y:10 · z:11 |
/// | 1 | rotation: three smallest components at 10 bits, index of the largest in the top 2 |
/// | 2 | log₂ scale x:11 · y:10 · z:11 |
/// | 3 | colour R · G · B · opacity, 8 bits each (colour as trained: display-referred) |
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct SplatGpu {
    pub w: [u32; 4],
}

/// Splats per block: the unit of quantisation.
pub const SPLAT_BLOCK: usize = 256;
/// Records of 16 bytes a block header takes in the splat arena.
pub const BLOCK_HEADER_RECORDS: usize = 3;

/// One resident chunk's slot. 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct SplatChunkGpu {
    /// First 16-byte record of the chunk in the splat arena: its block headers, then its splats.
    pub base: u32,
    /// Number of blocks (the splats start at `base + 3 · blocks`).
    pub blocks: u32,
    /// Number of splats.
    pub count: u32,
    /// Object slot of the cloud: its frame and cell.
    pub object: u32,
    /// First record of the chunk's view-dependent colour in the SH arena, [`NO_SH`] while it is
    /// not resident (tier 0 and rest refinement upload it: DECISIONS.md W-41).
    pub sh_base: u32,
    /// Spherical-harmonic degree of those records, 0–3.
    pub sh_degree: u32,
    pub _pad: [u32; 2],
}

/// No view-dependent colour resident for a chunk.
pub const NO_SH: u32 = u32::MAX;

/// The uniform of a splat pass: the `over` pass of a spatial view, or one flat-view tile. 176 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct SplatViewGpu {
    pub cell: [i32; 3],
    /// [`splat_view_flags`].
    pub flags: u32,
    pub off: [f32; 3],
    pub near: f32,
    pub rel_to_clip: [[f32; 4]; 4],
    /// Rows of the world → camera rotation (w unused).
    pub right: [f32; 4],
    pub down: [f32; 4],
    pub forward: [f32; 4],
    /// Perspective: focal length in target pixels (x, y). Orthographic: target pixels per unit.
    pub focal: [f32; 2],
    /// The target's size in pixels.
    pub target_px: [f32; 2],
    /// World-depth texels per target pixel (`1 / over_scale`).
    pub depth_scale: [f32; 2],
    /// Fragments below this opacity are discarded.
    pub alpha_min: f32,
    /// Largest quad half-extent, pixels.
    pub max_radius: f32,
}

pub mod splat_view_flags {
    /// Orthographic, looking straight down (C9.5).
    pub const FLAT: u32 = 1;
    /// Add view-dependent colour where a chunk has it resident (tier 0 and rest refinement).
    pub const SH: u32 = 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_the_designs() {
        assert_eq!(size_of::<ObjectGpu>(), 72, "C9.1");
        assert_eq!(size_of::<MaterialGpu>(), 64);
        assert_eq!(size_of::<LightGpu>(), 64);
        assert_eq!(size_of::<ShadowGpu>(), 80);
        assert_eq!(size_of::<WorldViewGpu>(), 848);
        assert_eq!(size_of::<ShadowViewGpu>(), 96);
        assert_eq!(size_of::<Vertex>(), 28);
        assert_eq!(size_of::<DrawIndexed>(), 20, "VkDrawIndexedIndirectCommand");
        assert_eq!(size_of::<SplatGpu>(), 16, "02e §11.1");
        assert_eq!(size_of::<SplatChunkGpu>(), 32);
        assert_eq!(size_of::<SplatViewGpu>(), 176);
        assert_eq!(HOLE_WORDS, 128);
    }
}
