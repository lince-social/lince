//! The gate of GPU paths that have never passed validation (render's DR-89).
//!
//! GPU code that has never run under the validation layers can hang the machine it runs on. The
//! paths listed in [`PATHS`] were written on 28 November under the owner's order to write code
//! only, with nothing compiled or run. Those in [`VALIDATED`] have since passed (the same night:
//! `crates/stage/tests/gated_gpu.rs` and the effect tests, on lavapipe with validation and
//! GPU-assisted validation, then on the Intel Iris Xe under the hang watcher) and are always on;
//! every other one is off unless the process was started with `LINCE_UNVALIDATED_GPU=1`. With
//! its gate off a feature shows its plain fallback: what was drawn before the path existed.
//!
//! The gate is read once, the first time anything asks, and never changes afterwards: every
//! thread sees the same answer for the whole run. It lives in this crate because both sides of a
//! gated feature ask it — the Stage, which would run the GPU code, and Content, which would
//! otherwise encode prims the Stage cannot draw.
//!
//! **Before a path leaves the gate** it is run on lavapipe with validation and GPU-assisted
//! validation, then on the real GPU under the hang watcher (`crates/stage/HANDOFF.md`, "Gated GPU
//! paths"). Then its name is added to [`VALIDATED`].

use std::sync::OnceLock;

/// The environment variable that opens the gate: exactly `1`.
pub const ENV: &str = "LINCE_UNVALIDATED_GPU";

/// The names of the gated paths, as the code and the hand-off use them.
pub mod path {
    /// `Kind::Gradient` drawn by the ubershader (`crates/stage/src/gpu/gradient.rs`).
    pub const GRADIENT: &str = "gradient";
    /// A store miniature's borders drawn at least 0.6 device px, as the old store's scaled copy
    /// drew them (`PREVIEW_LINES` in `crates/stage/shaders/prim.wgsl`).
    pub const PREVIEW_LINES: &str = "preview-lines";
    /// A store miniature's text drawn down to 1 device px per em, as the old store's scaled copy
    /// drew it (`PREVIEW_TEXT` in `crates/stage/shaders/prim.wgsl`; elsewhere text under 3.5 px is
    /// not drawn).
    pub const PREVIEW_TEXT: &str = "preview-text";
    /// A placement's opacity animated when it appears and when it takes the focus
    /// (`crates/stage/src/stage/appearance.rs`).
    pub const APPEARANCE_FADE: &str = "appearance-fade";
    /// An item's own chunks drawn over its effect's image (`crates/stage/src/scene/drawlist.rs`).
    pub const OVER_EFFECT: &str = "over-effect";
    /// A volume effect's march program and its slices (`crates/world/src/effect/volume.rs`,
    /// `crates/stage/src/stage/spatial/effect.rs`).
    pub const VOLUME_EFFECT: &str = "volume-effect";
    /// An effect drawn into a surface slot Content names, for a preview inside an item
    /// (`crates/stage/src/stage/spatial/embedded.rs`).
    pub const EMBEDDED_EFFECT: &str = "embedded-effect";
    /// The overlay streams of a workspace: a relation's names on its arrows and Inspection's marks
    /// (`crates/stage/src/stage/overlay.rs`, render's DR-101).
    pub const OVERLAY: &str = "overlay";
    /// The shadow under every item and window, from the user's shadow radius
    /// (`crates/stage/src/stage/overlay.rs`, render's DR-103).
    pub const SHADOW: &str = "shadow";
    /// The nested host's window unmapped under its live swapchain when it closes to the tray, and
    /// mapped again when it is shown (`crates/stage/src/host/nested.rs`, shell's DS-124).
    pub const WINDOW_UNMAP: &str = "window-unmap";
    /// A mesh effect's geometry: its shape, generated triangles and deformation made on the CPU,
    /// drawn as a picture in an item and as the item's body in a 3D view
    /// (`crates/world/src/effect/mesh.rs`, `Stage::set_effect_mesh` in
    /// `crates/stage/src/stage/spatial/install.rs`, render's DR-104).
    pub const MESH_EFFECT: &str = "mesh-effect";
    /// A placement cut by the box of the Sand it is inside: a clip record of the Stage's own named
    /// in the placement's root (`crates/stage/src/shell/containers.rs`, shell's DS-134).
    pub const PLACEMENT_CLIP: &str = "placement-clip";
    /// Backdrop blur: an output's canvas views drawn small into an image of the Stage's own before
    /// the output pass, and that image drawn under each blurred row of a screen layer
    /// (`crates/stage/src/gpu/backdrop.rs`, `crates/stage/src/stage/compose/backdrop.rs`, render's
    /// DR-111 and DR-112).
    pub const BACKDROP_BLUR: &str = "backdrop-blur";
    /// The eight numeric readings of an effect and their presence flags as data: a tile program
    /// whose immediates are 80 bytes instead of 16, for a `shade` that takes them
    /// (`crates/world/src/effect/inputs.rs`, `crates/stage/src/gpu/world/effect.rs`, render's
    /// DR-113).
    pub const EFFECT_INPUTS: &str = "effect-inputs";
    /// An effect drawn small for a projector and copied out: an effect view no frame shows, and
    /// a slice that copies its finished image into a buffer the CPU reads
    /// (`crates/stage/src/stage/spatial/effect/readback.rs`, render's DR-114).
    pub const EFFECT_READBACK: &str = "effect-readback";
    /// Glyph coverage weighted as blending in linear light would draw it, the old interface's
    /// text weight (`glyph_weight` in `crates/stage/shaders/prim.wgsl`).
    pub const GLYPH_WEIGHT: &str = "glyph-weight";
    /// A clip cut by the clips around it (`ClipGpu::parent`): a box that clips inside a scroll
    /// area cut by the area's viewport too (`CLIP_CHAIN` in `crates/stage/shaders/prim.wgsl`).
    pub const CLIP_CHAIN: &str = "clip-chain";
    /// A mesh effect that moves with the time drawn again by the GPU, its stages one program whose
    /// only immediate is the time: its picture on a flat canvas as an effect image, its body in
    /// 3D by a compute pass into the World's arena (`crates/world/src/effect/mesh/gpu.rs`,
    /// `crates/stage/src/gpu/world/effect/mesh.rs`, `crates/stage/src/stage/spatial/motion.rs`,
    /// render's DR-117).
    pub const MESH_MOTION: &str = "mesh-motion";
    /// A material's texture from a local picture (`Texture::Asset`): decoded on the imports
    /// worker, written whole into an image of its own through the driver's host image copy, and
    /// named by one of its World's texture slots (`land_texture` in
    /// `crates/stage/src/stage/spatial/install.rs`, `WorldSync::texture_ready` in
    /// `crates/world/src/records.rs`).
    pub const MATERIAL_TEXTURE: &str = "material-texture";
}

/// Every gated path: its name and what runs on the GPU when the gate is on.
pub const PATHS: &[(&str, &str)] = &[
    (
        path::GRADIENT,
        "prim.wgsl with the gradient kind and fragment mode spliced in: other SPIR-V for every flat and spatial pipeline",
    ),
    (
        path::PREVIEW_LINES,
        "prim.wgsl's rect vertex path with its border widths raised to 0.6 device px in views flagged as store miniatures: other SPIR-V for every flat and spatial pipeline",
    ),
    (
        path::APPEARANCE_FADE,
        "placement roots written with an opacity below 1 while an item fades in",
    ),
    (
        path::OVER_EFFECT,
        "an item's chunks drawn after its effect's Surface prim in the same list",
    ),
    (
        path::VOLUME_EFFECT,
        "the volume tile program (a march loop around the user's function) in effect slices",
    ),
    (
        path::EMBEDDED_EFFECT,
        "effect rings whose front image a Content image slot names",
    ),
    (
        path::OVERLAY,
        "two more streams of Stage-encoded prims per workspace (lines and screen-sized glyphs on roots of the Stage's own, past the placement rows), drawn by the general pipeline",
    ),
    (
        path::SHADOW,
        "one root-direct Shadow prim per placement in a stream of the Stage's own, drawn by one more command for each row shown at Summary or Live and each window; the Stage's styles 3 to 34",
    ),
    (
        path::WINDOW_UNMAP,
        "a swapchain whose window has no buffer attached while it is hidden: no frame is presented until the parent configured the window again",
    ),
    (
        path::MESH_EFFECT,
        "meshes of up to 4,096 vertices made on the CPU from a user's functions, added to a World's mesh arena and drawn as item bodies by the World's passes; mesh pictures decoded as images",
    ),
    (
        path::PLACEMENT_CLIP,
        "placement roots that name a clip record (the root-level clip of prim.wgsl, which no frame has drawn with): every prim of a Sand's member is cut by the Sand's box in the vertex and fragment stages",
    ),
    (
        path::BACKDROP_BLUR,
        "one more pass per frame into a small image of the Stage's own (an output's canvas views at a quarter, an eighth or a sixteenth of its size, with the frame's own pipelines and commands), that image an element of the scene's texture array, and one blit of it under each blurred row of a screen layer in the output pass; the World step's pipelines made for the blit",
    ),
    (
        path::EFFECT_INPUTS,
        "effect tile programs whose immediates are 80 bytes (the image's size, the time, eight numeric readings and their presence flags) and whose entry point passes them to the user's function; their pipelines' one push-constant range of that size",
    ),
    (
        path::EFFECT_READBACK,
        "effect views of at most 256 px a side that no frame shows, and a slice of their own that copies a finished image into a host-readable buffer (two layout transitions and one copy), read by the CPU once the slice has completed",
    ),
    (
        path::GLYPH_WEIGHT,
        "prim.wgsl's glyph fragment paths (atlas and curve) with their coverage passed through an sRGB decode and encode (two pow calls per fragment): other SPIR-V for every flat and spatial pipeline",
    ),
    (
        path::PREVIEW_TEXT,
        "prim.wgsl's glyph vertex path drawing glyphs of 1 to 3.5 device px per em (the curve path, or a ladder raster scaled down) in views flagged as store miniatures, where it culled them: other SPIR-V for every flat and spatial pipeline",
    ),
    (
        path::CLIP_CHAIN,
        "prim.wgsl's vertex paths walking a prim's clip records outward (at most eight, `ClipGpu::parent`) into a third clip of the fragment stage: other SPIR-V for every flat and spatial pipeline",
    ),
    (
        path::MATERIAL_TEXTURE,
        "a picture of at most 1,024 px a side with its mips written from the host into an sRGB image (vkTransitionImageLayoutEXT, vkCopyMemoryToImageEXT) on the imports worker, named by a World's texture slot (binding 7 of the world set, made again over the same buffers) and sampled by the world pass as a material's base colour",
    ),
    (
        path::MESH_MOTION,
        "a mesh effect's stages (no loop, a bounded cost) as one program with the time its only immediate: a pipeline drawing its triangles with a depth image into an effect image (a picture on a flat canvas), and a compute pipeline writing its vertices into a buffer copied into the World's arena before each 3D frame that shows it",
    ),
];

/// The paths of [`PATHS`] that passed validation and run in every process, gate or not.
pub const VALIDATED: &[&str] = &[
    path::GRADIENT,
    path::APPEARANCE_FADE,
    path::OVER_EFFECT,
    path::VOLUME_EFFECT,
    path::EMBEDDED_EFFECT,
    path::OVERLAY,
    path::MESH_EFFECT,
    path::PLACEMENT_CLIP,
    path::BACKDROP_BLUR,
    path::EFFECT_INPUTS,
    path::EFFECT_READBACK,
    path::GLYPH_WEIGHT,
    path::PREVIEW_LINES,
    path::PREVIEW_TEXT,
    path::CLIP_CHAIN,
    path::MESH_MOTION,
];

/// Whether the gate is open: `LINCE_UNVALIDATED_GPU=1` when the process first asked.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os(ENV).is_some_and(|v| v == "1"))
}

/// Whether gated path `name` may run: the path is one of [`PATHS`], and it is [`VALIDATED`] or the
/// gate is open.
pub fn allows(name: &str) -> bool {
    PATHS.iter().any(|(p, _)| *p == name) && (VALIDATED.contains(&name) || on())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_named_path_is_listed_once() {
        for name in [
            path::GRADIENT,
            path::APPEARANCE_FADE,
            path::OVER_EFFECT,
            path::VOLUME_EFFECT,
            path::EMBEDDED_EFFECT,
            path::OVERLAY,
            path::SHADOW,
            path::WINDOW_UNMAP,
            path::MESH_EFFECT,
            path::PLACEMENT_CLIP,
            path::BACKDROP_BLUR,
            path::EFFECT_INPUTS,
            path::EFFECT_READBACK,
            path::GLYPH_WEIGHT,
            path::PREVIEW_LINES,
            path::PREVIEW_TEXT,
            path::CLIP_CHAIN,
            path::MESH_MOTION,
            path::MATERIAL_TEXTURE,
        ] {
            assert_eq!(
                PATHS.iter().filter(|(p, _)| *p == name).count(),
                1,
                "{name}"
            );
        }
        assert_eq!(PATHS.len(), 19);
        for name in VALIDATED {
            assert_eq!(PATHS.iter().filter(|(p, _)| p == name).count(), 1, "{name}");
            assert!(allows(name), "{name} runs without the gate");
        }
        assert_eq!(VALIDATED.len(), 16);
        assert_eq!(
            allows(path::WINDOW_UNMAP),
            on(),
            "window-unmap waits for the gate"
        );
        assert_eq!(
            allows(path::MATERIAL_TEXTURE),
            on(),
            "material-texture waits for the gate"
        );
    }
}
