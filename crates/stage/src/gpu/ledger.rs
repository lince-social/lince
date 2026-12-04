//! Where the GPU memory of this process goes (render's memory audit, DR-66): every
//! `vkAllocateMemory` of the GPU layer is counted under the owner that asked for it, so a
//! measurement can split what the kernel accounts to the device (DRM fdinfo `drm-total-*`) into
//! the Stage's owners and the driver's own (its state pools, command batches, descriptor pools,
//! shader binaries, a nested host's swapchain: everything the driver allocates for itself).
//!
//! Counted when memory is allocated and freed, never per frame: an allocation is rare and already
//! costs a kernel call, so two relaxed atomic adds are nothing beside it. Process-wide: the proof's
//! synthetic programs have devices of their own and count under [`Owner::ProofPrograms`]. The 3D
//! world's layer images are allocated by its own code and are not counted (they appear in the
//! driver's share).

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};

/// Who asked for a piece of GPU memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    /// The staging ring of the frames in flight (`gpu::staging`).
    Staging,
    /// Arena blocks of prims (`gpu::arena`): the Stage's own and Content's.
    Arena,
    /// The append-only tables: styles, font instances, glyph info.
    AppendTables,
    /// The mutable tables: roots, inners, clips, surfaces and the text tables.
    Tables,
    /// The glyph atlas's pages.
    Atlas,
    /// Content's pictures, their mips included.
    Pictures,
    /// Upload buffers of pictures, freed once their copies have completed.
    PictureUploads,
    /// The Stage's copies of shared-memory windows.
    WindowCopies,
    /// Upload buffers of shared-memory windows.
    WindowUploads,
    /// The headless host's output images.
    Targets,
    /// Capture images and their read-back buffers.
    Capture,
    /// Scan-out images the KMS host shows.
    Scanout,
    /// Program buffers imported from dmabufs: the program's memory, which the kernel also counts
    /// to the device that imported it.
    Imported,
    /// The 3D world's buffers (meshes, objects, materials, splats).
    World,
    /// The empty texture, read-back buffers of tests, anything else.
    Other,
    /// The proof's synthetic programs (devices of their own).
    ProofPrograms,
    /// The free space of the shared blocks small buffers take their ranges from (DR-69).
    BlockFree,
    /// The same, of the blocks of small images.
    BlockFreeImages,
    /// The same, of the blocks of upload buffers.
    BlockFreeUploads,
}

impl Owner {
    pub const ALL: [Owner; 19] = [
        Owner::Staging,
        Owner::Arena,
        Owner::AppendTables,
        Owner::Tables,
        Owner::Atlas,
        Owner::Pictures,
        Owner::PictureUploads,
        Owner::WindowCopies,
        Owner::WindowUploads,
        Owner::Targets,
        Owner::Capture,
        Owner::Scanout,
        Owner::Imported,
        Owner::World,
        Owner::Other,
        Owner::ProofPrograms,
        Owner::BlockFree,
        Owner::BlockFreeImages,
        Owner::BlockFreeUploads,
    ];

    /// The name used in measurement records.
    pub fn name(self) -> &'static str {
        match self {
            Owner::Staging => "staging",
            Owner::Arena => "arena",
            Owner::AppendTables => "append_tables",
            Owner::Tables => "tables",
            Owner::Atlas => "atlas",
            Owner::Pictures => "pictures",
            Owner::PictureUploads => "picture_uploads",
            Owner::WindowCopies => "window_copies",
            Owner::WindowUploads => "window_uploads",
            Owner::Targets => "targets",
            Owner::Capture => "capture",
            Owner::Scanout => "scanout",
            Owner::Imported => "imported",
            Owner::World => "world",
            Owner::Other => "other",
            Owner::ProofPrograms => "proof_programs",
            Owner::BlockFree => "block_free",
            Owner::BlockFreeImages => "block_free_images",
            Owner::BlockFreeUploads => "block_free_uploads",
        }
    }

    /// Whether the memory belongs to the Stage's own device (the proof's programs have theirs).
    pub fn on_stage_device(self) -> bool {
        self != Owner::ProofPrograms
    }

    /// The owner of an allocation made through [`super::Buffer::new`] without one: the 3D
    /// world's code (`gpu/world*`) by where it was called from, anything else [`Owner::Other`].
    pub(crate) fn of_caller(at: &std::panic::Location<'_>) -> Owner {
        if at.file().contains("gpu/world") {
            Owner::World
        } else {
            Owner::Other
        }
    }
}

const N: usize = Owner::ALL.len();

/// The most the staging ring's frames in flight have held at once, bytes (`gpu::staging`).
#[cfg(feature = "measure")]
pub static STAGING_PEAK: AtomicU64 = AtomicU64::new(0);
/// The most one frame took from the staging ring, bytes.
#[cfg(feature = "measure")]
pub static STAGING_FRAME_PEAK: AtomicU64 = AtomicU64::new(0);
/// Times the staging ring was replaced by a larger or a smaller one (render's DR-70).
#[cfg(feature = "measure")]
pub static STAGING_RESIZES: AtomicU64 = AtomicU64::new(0);

struct Ledger {
    bytes: [AtomicU64; N],
    count: [AtomicU64; N],
    peak: [AtomicU64; N],
    allocations: [AtomicU64; N],
}

static LEDGER: Ledger = Ledger {
    bytes: [const { AtomicU64::new(0) }; N],
    count: [const { AtomicU64::new(0) }; N],
    peak: [const { AtomicU64::new(0) }; N],
    allocations: [const { AtomicU64::new(0) }; N],
};

/// One counted allocation, given back when dropped. Held beside the memory it counts.
#[derive(Debug)]
pub(crate) struct Counted {
    owner: Owner,
    bytes: u64,
}

impl Counted {
    /// Counts `bytes` (the allocation's size, padding included) under `owner`.
    pub(crate) fn new(owner: Owner, bytes: u64) -> Counted {
        let i = owner as usize;
        let now = LEDGER.bytes[i]
            .fetch_add(bytes, Ordering::Relaxed)
            .saturating_add(bytes);
        LEDGER.count[i].fetch_add(1, Ordering::Relaxed);
        LEDGER.allocations[i].fetch_add(1, Ordering::Relaxed);
        LEDGER.peak[i].fetch_max(now, Ordering::Relaxed);
        Counted { owner, bytes }
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        let i = self.owner as usize;
        LEDGER.bytes[i].fetch_sub(self.bytes, Ordering::Relaxed);
        LEDGER.count[i].fetch_sub(1, Ordering::Relaxed);
    }
}

/// What one owner holds now.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct OwnerUse {
    pub owner: Owner,
    /// Bytes held now.
    pub bytes: u64,
    /// Allocations held now.
    pub count: u64,
    /// The most this owner has held at once.
    pub peak_bytes: u64,
    /// Allocations made so far.
    pub allocations: u64,
}

/// Every owner that has ever allocated, with what it holds now.
pub fn snapshot() -> Vec<OwnerUse> {
    Owner::ALL
        .iter()
        .map(|&owner| {
            let i = owner as usize;
            OwnerUse {
                owner,
                bytes: LEDGER.bytes[i].load(Ordering::Relaxed),
                count: LEDGER.count[i].load(Ordering::Relaxed),
                peak_bytes: LEDGER.peak[i].load(Ordering::Relaxed),
                allocations: LEDGER.allocations[i].load(Ordering::Relaxed),
            }
        })
        .filter(|u| u.allocations > 0 || u.bytes > 0)
        .collect()
}

/// The shared blocks' free space of kind `kind` (one of the `BlockFree` owners) changed by `delta`
/// bytes (a block made or freed, a range taken or given back: `gpu::heap`).
pub(crate) fn block_free(kind: Owner, delta: i64) {
    let i = kind as usize;
    if delta >= 0 {
        let now = LEDGER.bytes[i]
            .fetch_add(delta as u64, Ordering::Relaxed)
            .saturating_add(delta as u64);
        LEDGER.peak[i].fetch_max(now, Ordering::Relaxed);
    } else {
        LEDGER.bytes[i].fetch_sub(delta.unsigned_abs(), Ordering::Relaxed);
    }
}

/// Bytes held now by the owners on the Stage's device (all but the proof's programs).
pub fn stage_device_bytes(uses: &[OwnerUse]) -> u64 {
    uses.iter()
        .filter(|u| u.owner.on_stage_device())
        .map(|u| u.bytes)
        .sum()
}

/// The allocator's heap (glibc's `mallinfo2`, every arena), KiB: what live allocations hold, what
/// it keeps free inside its arenas, and the large blocks it mapped on their own.
#[cfg(feature = "measure")]
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct HeapStat {
    pub in_use_kib: u64,
    pub free_kib: u64,
    pub mapped_blocks_kib: u64,
}

#[cfg(feature = "measure")]
#[repr(C)]
struct Mallinfo2 {
    arena: usize,
    ordblks: usize,
    smblks: usize,
    hblks: usize,
    hblkhd: usize,
    usmblks: usize,
    fsmblks: usize,
    uordblks: usize,
    fordblks: usize,
    keepcost: usize,
}

#[cfg(feature = "measure")]
unsafe extern "C" {
    fn mallinfo2() -> Mallinfo2;
}

/// Reads the allocator's heap (here because the GPU layer is the crate's one place with unsafe
/// code: a plain FFI call).
#[cfg(feature = "measure")]
pub fn heap() -> HeapStat {
    // SAFETY: glibc's `mallinfo2` (2.33 and later) takes no arguments, returns a plain struct by
    // value and only reads the allocator's own statistics under its locks.
    let m = unsafe { mallinfo2() };
    let _ = (
        m.ordblks, m.smblks, m.hblks, m.usmblks, m.fsmblks, m.keepcost, m.arena,
    );
    HeapStat {
        in_use_kib: (m.uordblks + m.hblkhd) as u64 / 1024,
        free_kib: m.fordblks as u64 / 1024,
        mapped_blocks_kib: m.hblkhd as u64 / 1024,
    }
}

/// With `LINCE_STAGE_MEMORY_REPORT=<file>` set, a thread of its own rewrites that file every two
/// seconds with the ledger, the heap, resident memory by mapping and the process's DRM clients:
/// how a session of any program embedding the Stage (lince-interface) is audited (DR-66). Without it,
/// nothing runs. Started once per process, by the first device.
#[cfg(feature = "measure")]
pub(crate) fn report_from_env() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let Some(path) = std::env::var_os("LINCE_STAGE_MEMORY_REPORT").filter(|v| !v.is_empty()) else {
        return;
    };
    ONCE.call_once(|| {
        let path = std::path::PathBuf::from(path);
        let _ = std::thread::Builder::new()
            .name("memory-report".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let report = serde_json::json!({
                        "t_ns": crate::time::now_ns(),
                        "gpu_by_owner": snapshot(),
                        "heap_kib": heap(),
                        "resident_kib": crate::proof::procfs::memory(),
                        "resident_by_mapping_kib": crate::proof::procfs::resident_by_group(),
                        "drm_clients": crate::proof::procfs::drm_clients(),
                    });
                    let tmp = path.with_extension("tmp");
                    if std::fs::write(&tmp, report.to_string()).is_ok() {
                        let _ = std::fs::rename(&tmp, &path);
                    }
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_gives_back() {
        let before = snapshot()
            .iter()
            .find(|u| u.owner == Owner::Scanout)
            .map_or(0, |u| u.bytes);
        let a = Counted::new(Owner::Scanout, 4096);
        let b = Counted::new(Owner::Scanout, 1 << 20);
        let mid = snapshot()
            .into_iter()
            .find(|u| u.owner == Owner::Scanout)
            .expect("counted");
        assert_eq!(mid.bytes, before + 4096 + (1 << 20));
        assert!(mid.peak_bytes >= mid.bytes);
        drop(a);
        drop(b);
        let after = snapshot()
            .into_iter()
            .find(|u| u.owner == Owner::Scanout)
            .expect("still listed");
        assert_eq!(after.bytes, before);
        assert!(after.allocations >= 2);
        assert_eq!(
            Owner::of_caller(std::panic::Location::caller()),
            Owner::Other
        );
        assert!(!Owner::ProofPrograms.on_stage_device() && Owner::Atlas.on_stage_device());
    }

    /// The driver's own memory by the Stage object that made it need it (DR-66): the kernel's
    /// count of the process's GPU memory (DRM fdinfo) around each step of the Stage's start, less
    /// what the ledger counted in that step. A measurement on the real GPU: run it alone
    /// (`--ignored --nocapture the_driver_s_memory_by_step`).
    #[test]
    #[cfg(feature = "measure")]
    #[ignore = "a measurement on the real GPU; build with --features measure"]
    fn the_driver_s_memory_by_step() {
        use crate::gpu::{DeviceConfig, FramePool, Gpu, MappedTables, PipelineSet, SceneBindings};
        use crate::scene::types::{FontInstGpu, GlyphInfo, Style};
        let kernel = || {
            crate::proof::procfs::drm_clients()
                .iter()
                .map(|c| c.total_kib * 1024)
                .sum::<u64>()
        };
        let ours = || stage_device_bytes(&snapshot());
        let mut last = (kernel(), ours());
        let mut step = |what: &str| {
            let now = (kernel(), ours());
            let (k, o) = (now.0 as f64 - last.0 as f64, now.1 as f64 - last.1 as f64);
            println!(
                "{what:44} kernel {:+8.2} MiB  ledger {:+8.2}  driver {:+8.2}",
                k / 1048576.0,
                o / 1048576.0,
                (k - o) / 1048576.0
            );
            last = now;
        };
        let gpu = Gpu::new(DeviceConfig::default()).expect("a device");
        step("instance and device");
        let frames = FramePool::new(&gpu).expect("frames");
        step("frame pool (staging, 24 command buffers)");
        let (styles, _w1) = gpu.create_mapped_table::<Style>(4096).expect("styles");
        step("styles table (256 KiB)");
        let (fonts, _w2) = gpu.create_mapped_table::<FontInstGpu>(256).expect("fonts");
        step("font instances table (4 KiB)");
        let (glyphs, _w3) = gpu
            .create_mapped_table::<GlyphInfo>(18_432)
            .expect("glyphs");
        step("glyph table (360 KiB)");
        let small: Vec<_> = (0..4)
            .map(|_| {
                crate::gpu::Buffer::with_owner(
                    &gpu,
                    1024,
                    ash::vk::BufferUsageFlags::STORAGE_BUFFER,
                    crate::gpu::memory::MemoryKind::DeviceMapped,
                    Owner::Other,
                )
                .expect("small")
            })
            .collect();
        step("four 1 KiB device-mapped buffers");
        drop(small);
        step("dropped");
        let (block, _g1) = gpu.create_arena_block().expect("block");
        step("an arena block");
        let (block2, _g2) = gpu.create_arena_block().expect("block");
        step("a second arena block");
        let mapped = MappedTables {
            styles,
            font_insts: fonts,
            glyph_info: glyphs,
        };
        let mut bindings = SceneBindings::new(
            &gpu,
            frames.staging_ring(),
            block,
            mapped,
            [0; super::super::bindings::TABLE_COUNT],
        )
        .expect("bindings");
        bindings.add_block(block2).expect("second block");
        step("scene bindings (tables, atlas, descriptor pool)");
        let shaders = crate::gpu::shaders::translate_first_frame().expect("shaders");
        let mut pipelines =
            PipelineSet::create(&gpu, &bindings, &shaders, &[crate::gpu::target::SDR_TARGET])
                .expect("pipelines");
        step("the first frame's pipelines");
        let t0 = std::time::Instant::now();
        while !pipelines.poll_late() && t0.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        step("the late pipelines");
        drop(pipelines);
        drop(bindings);
        drop(frames);
        step("all dropped but the device");
        for sets in [1u32, 4, 16] {
            let blocks = crate::scene::types::MAX_BLOCKS + 12;
            let sizes = [
                ash::vk::DescriptorPoolSize {
                    ty: ash::vk::DescriptorType::STORAGE_BUFFER,
                    descriptor_count: blocks * sets,
                },
                ash::vk::DescriptorPoolSize {
                    ty: ash::vk::DescriptorType::SAMPLED_IMAGE,
                    descriptor_count: sets * (1 + crate::gpu::MAX_TEXTURES),
                },
                ash::vk::DescriptorPoolSize {
                    ty: ash::vk::DescriptorType::SAMPLER,
                    descriptor_count: 2 * sets,
                },
                ash::vk::DescriptorPoolSize {
                    ty: ash::vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
                    descriptor_count: sets,
                },
            ];
            let info = ash::vk::DescriptorPoolCreateInfo::default()
                .max_sets(sets)
                .pool_sizes(&sizes)
                .flags(ash::vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET);
            // SAFETY: valid create info on a live device; destroyed right after.
            let pool =
                unsafe { gpu.shared.device.create_descriptor_pool(&info, None) }.expect("pool");
            step(&format!("a descriptor pool of {sets} scene sets"));
            // SAFETY: the pool is unused.
            unsafe { gpu.shared.device.destroy_descriptor_pool(pool, None) };
            step("  destroyed");
        }
        for kib in [
            4u64, 16, 64, 100, 256, 341, 512, 700, 1024, 1500, 2048, 3000, 4096,
        ] {
            let held: Vec<_> = (0..8)
                .map(|_| {
                    crate::gpu::Buffer::with_owner(
                        &gpu,
                        kib * 1024,
                        ash::vk::BufferUsageFlags::STORAGE_BUFFER,
                        crate::gpu::memory::MemoryKind::HostWrite,
                        Owner::Other,
                    )
                    .expect("buffer")
                })
                .collect();
            step(&format!("eight buffers of {kib} KiB"));
            drop(held);
            step("  dropped");
        }
    }

    /// How the driver lays out and backs a picture (render's round 11): a 256 px picture with its
    /// mips as the Stage makes it, and the variants that may leave out its compression (CCS) — the
    /// memory requirements (size, alignment) and the driver's own memory per picture (its private
    /// buffer object per image), over 64 pictures each. A measurement on the real GPU, with the
    /// hang watcher: `--ignored --nocapture pictures_by_creation`.
    #[test]
    #[cfg(feature = "measure")]
    #[ignore = "a measurement on the real GPU; build with --features measure"]
    fn pictures_by_creation() {
        use crate::gpu::{DeviceConfig, Gpu};
        use ash::vk;
        let gpu = Gpu::new(DeviceConfig::default()).expect("a device");
        let shared = gpu.shared.clone();
        // SAFETY: the physical device belongs to this instance.
        let exts = unsafe {
            shared
                .instance
                .enumerate_device_extension_properties(shared.pdev)
        }
        .unwrap_or_default();
        for want in [
            "VK_EXT_image_compression_control",
            "VK_EXT_host_image_copy",
            "VK_EXT_image_drm_format_modifier",
        ] {
            let has = exts.iter().any(|e| {
                e.extension_name_as_c_str()
                    .is_ok_and(|n| n.to_bytes() == want.as_bytes())
            });
            println!("{want}: {has}");
        }
        let kernel = || {
            crate::proof::procfs::drm_clients()
                .iter()
                .map(|c| c.total_kib * 1024)
                .sum::<u64>()
        };
        let levels = 9;
        let srgb_unorm = [vk::Format::R8G8B8A8_SRGB, vk::Format::R8G8B8A8_UNORM];
        let srgb_uint = [vk::Format::R8G8B8A8_SRGB, vk::Format::R32_UINT];
        let variants: [(
            &str,
            vk::ImageUsageFlags,
            vk::ImageCreateFlags,
            &[vk::Format],
        ); 4] = [
            (
                "as the Stage makes it",
                vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
                vk::ImageCreateFlags::empty(),
                &[],
            ),
            (
                "mutable, SRGB and UNORM views",
                vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
                vk::ImageCreateFlags::MUTABLE_FORMAT,
                &srgb_unorm,
            ),
            (
                "mutable, SRGB and R32_UINT views",
                vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
                vk::ImageCreateFlags::MUTABLE_FORMAT,
                &srgb_uint,
            ),
            (
                "with storage usage",
                vk::ImageUsageFlags::SAMPLED
                    | vk::ImageUsageFlags::TRANSFER_DST
                    | vk::ImageUsageFlags::STORAGE,
                vk::ImageCreateFlags::MUTABLE_FORMAT,
                &srgb_unorm,
            ),
        ];
        for (name, usage, flags, formats) in variants {
            let before = kernel();
            let mut images = Vec::new();
            let mut req = vk::MemoryRequirements::default();
            for _ in 0..64 {
                let mut list = vk::ImageFormatListCreateInfo::default().view_formats(formats);
                let mut info = vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(vk::Format::R8G8B8A8_SRGB)
                    .extent(vk::Extent3D {
                        width: 256,
                        height: 256,
                        depth: 1,
                    })
                    .mip_levels(levels)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(usage)
                    .flags(flags)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED);
                if !formats.is_empty() {
                    info = info.push_next(&mut list);
                }
                // SAFETY: valid create info on a live device; destroyed below.
                match unsafe { shared.device.create_image(&info, None) } {
                    Ok(image) => {
                        // SAFETY: a live image of this device.
                        req = unsafe { shared.device.get_image_memory_requirements(image) };
                        images.push(image);
                    }
                    Err(e) => {
                        println!("{name}: not made: {e:?}");
                        break;
                    }
                }
            }
            let after = kernel();
            println!(
                "{name:36} size {:7} B, alignment {:6} B; the driver's memory {:+.1} KiB a picture without memory bound",
                req.size,
                req.alignment,
                (after as f64 - before as f64) / 1024.0 / images.len().max(1) as f64
            );
            for image in images {
                // SAFETY: never bound nor used.
                unsafe { shared.device.destroy_image(image, None) };
            }
        }
    }
}
