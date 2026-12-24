use std::sync::OnceLock;

pub const ENV: &str = "LINCE_UNVALIDATED_GPU";

pub mod path {
    pub const GRADIENT: &str = "gradient";
    pub const PREVIEW_LINES: &str = "preview-lines";
    pub const PREVIEW_TEXT: &str = "preview-text";
    pub const APPEARANCE_FADE: &str = "appearance-fade";
    pub const OVER_EFFECT: &str = "over-effect";
    pub const VOLUME_EFFECT: &str = "volume-effect";
    pub const EMBEDDED_EFFECT: &str = "embedded-effect";
    pub const OVERLAY: &str = "overlay";
    pub const SHADOW: &str = "shadow";
    pub const WINDOW_UNMAP: &str = "window-unmap";
    pub const MESH_EFFECT: &str = "mesh-effect";
    pub const PLACEMENT_CLIP: &str = "placement-clip";
    pub const BACKDROP_BLUR: &str = "backdrop-blur";
    pub const EFFECT_INPUTS: &str = "effect-inputs";
    pub const EFFECT_READBACK: &str = "effect-readback";
    pub const GLYPH_WEIGHT: &str = "glyph-weight";
    pub const CLIP_CHAIN: &str = "clip-chain";
    pub const MESH_MOTION: &str = "mesh-motion";
    pub const MATERIAL_TEXTURE: &str = "material-texture";
}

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

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os(ENV).is_some_and(|v| v == "1"))
}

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
