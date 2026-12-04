//! Scan-out images for a KMS host (DECISIONS.md DR-18): the device is found by its DRM node, the
//! modifiers a plane offers are filtered to those that export as colour attachments, and an image
//! made with them describes itself as a dmabuf with one plane per memory plane.
//!
//! Needs a Vulkan device with dmabuf export; without one the test reports that and passes.

use lince_stage::gpu::{DeviceConfig, Gpu};
use lince_stage::surfaces::drm_format;

#[test]
fn scanout_images_on_the_device_of_a_drm_node_export_as_dmabufs() {
    let gpu = match Gpu::new(DeviceConfig::default()) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: no Vulkan device ({e})");
            return;
        }
    };
    let Some(node) = gpu.info().drm_render.or(gpu.info().drm_primary) else {
        eprintln!("skipped: the device reports no DRM node");
        return;
    };
    drop(gpu);
    let gpu =
        Gpu::new_on_node(DeviceConfig::default(), Some(node)).expect("the device of its own node");
    assert!(
        Gpu::new_on_node(DeviceConfig::default(), Some((9999, 9999))).is_err(),
        "no device has that node"
    );
    let candidates = [
        drm_format::MOD_LINEAR,
        0x0100_0000_0000_0001,
        0x0100_0000_0000_0002,
        0x0100_0000_0000_0006,
        0x0100_0000_0000_0009,
    ];
    let mods = gpu.scanout_modifiers(drm_format::XRGB8888, &candidates);
    if mods.is_empty() {
        eprintln!("skipped: no exportable colour-attachment modifier among {candidates:x?}");
        return;
    }
    assert!(mods.iter().all(|m| candidates.contains(&m.0) && m.1 >= 1));
    assert!(
        gpu.scanout_modifiers(drm_format::XRGB8888, &[]).is_empty(),
        "only what the plane offers"
    );
    let chosen: Vec<u64> = mods.iter().map(|m| m.0).collect();
    let img = gpu
        .create_scanout_image(256, 128, drm_format::XRGB8888, &chosen)
        .expect("a scan-out image");
    let desc = img.dmabuf().expect("its dmabuf");
    assert!(
        chosen.contains(&desc.modifier),
        "one of the offered modifiers: {:#x}",
        desc.modifier
    );
    let planes = mods
        .iter()
        .find(|m| m.0 == desc.modifier)
        .map(|m| m.1)
        .unwrap();
    assert_eq!(
        desc.planes.len() as u32,
        planes,
        "one plane per memory plane"
    );
    assert_eq!(
        (desc.width, desc.height, desc.fourcc),
        (256, 128, drm_format::XRGB8888)
    );
    assert!(desc.planes[0].stride >= 256 * 4);
    let t = img.target(3, 0);
    assert_eq!((t.width, t.height, t.index, t.age), (256, 128, 3, 0));
}
