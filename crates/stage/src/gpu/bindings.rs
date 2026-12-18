//! The one descriptor set of the scene and the GPU objects it names (design: `04c` C2).
//!
//! Binding numbers are shared with `shaders/prim.wgsl`.
//!
//! Descriptor sets are immutable once a frame has used them. When a binding changes — an arena
//! block is added, a table buffer is replaced by a larger one, the atlas grows — the next frame
//! gets a freshly written set and the old set, with the buffers and images only it names, is
//! retired until the last frame that used it has completed (invariant G5). This needs no
//! update-after-bind feature and never waits for the GPU. DECISIONS.md D-04.

use super::arena::{ArenaBlock, MappedTable};
use super::device::DeviceShared;
use super::memory::{Buffer, Image, MemoryKind};
use super::staging::StagingRing;
use super::textures::{MAX_TEXTURES, TextureSet};
use super::{Gpu, GpuError, GpuResult, VkCtx};
use crate::scene::types::{MAX_BLOCKS, ViewGpu};
use ash::vk;
use std::sync::Arc;

/// Binding numbers of set 0.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    Blocks = 0,
    Roots = 1,
    Inners = 2,
    Clips = 3,
    Styles = 4,
    FontInsts = 5,
    GlyphInfo = 6,
    ExactBase = 7,
    RasterEntries = 8,
    LadderBase = 9,
    Atlas = 10,
    AtlasSampler = 11,
    View = 12,
    Surfaces = 13,
    CurveBase = 14,
    Curves = 15,
    /// Program buffers, shared-memory windows and Content's images, by texture index
    /// (`textures::MAX_TEXTURES` elements; index 0 is empty).
    SurfaceTex = 16,
    /// The sampler of `SurfaceTex`: trilinear, clamped to the edge, every mip level.
    TexSampler = 17,
}

/// The mutable tables: one GPU copy each, changed only by staged copy commands (invariant G3).
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableId {
    Roots = 0,
    Inners = 1,
    Clips = 2,
    Surfaces = 3,
    ExactBase = 4,
    LadderBase = 5,
    RasterEntries = 6,
    CurveBase = 7,
    Curves = 8,
}

pub const TABLE_COUNT: usize = 9;

impl TableId {
    pub const ALL: [TableId; TABLE_COUNT] = [
        TableId::Roots,
        TableId::Inners,
        TableId::Clips,
        TableId::Surfaces,
        TableId::ExactBase,
        TableId::LadderBase,
        TableId::RasterEntries,
        TableId::CurveBase,
        TableId::Curves,
    ];

    /// The binding number of the table in the scene set.
    pub fn binding(self) -> Binding {
        match self {
            TableId::Roots => Binding::Roots,
            TableId::Inners => Binding::Inners,
            TableId::Clips => Binding::Clips,
            TableId::Surfaces => Binding::Surfaces,
            TableId::ExactBase => Binding::ExactBase,
            TableId::LadderBase => Binding::LadderBase,
            TableId::RasterEntries => Binding::RasterEntries,
            TableId::CurveBase => Binding::CurveBase,
            TableId::Curves => Binding::Curves,
        }
    }
}

/// Atlas page size in texels (R8, 4 MiB per page).
pub const ATLAS_SIZE: u32 = 2048;
/// Smallest table buffer, so that an empty table still has a valid binding.
const MIN_TABLE_BYTES: u64 = 1024;

/// A mutable table's buffer: device-local and mapped where the device has such memory (render's
/// DR-57), else device-only.
fn table_buffer(gpu: &Gpu, bytes: u64) -> GpuResult<Buffer> {
    let usage = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST;
    let owner = super::ledger::Owner::Tables;
    Buffer::with_owner(gpu, bytes, usage, MemoryKind::DeviceMapped, owner)
        .or_else(|_| Buffer::with_owner(gpu, bytes, usage, MemoryKind::DeviceOnly, owner))
}

/// Append-only tables bound by the scene set.
#[derive(Clone, Debug)]
pub struct MappedTables {
    pub styles: MappedTable,
    pub font_insts: MappedTable,
    pub glyph_info: MappedTable,
}

enum Retired {
    /// A set and the index of the pool it came from.
    Set(vk::DescriptorSet, usize),
    Buffer(
        #[allow(
            dead_code,
            reason = "held only to be dropped once its last frame completes"
        )]
        Buffer,
    ),
    Image(
        #[allow(
            dead_code,
            reason = "held only to be dropped once its last frame completes"
        )]
        Image,
    ),
}

/// The scene's descriptor set and the objects behind it.
pub struct SceneBindings {
    shared: Arc<DeviceShared>,
    pub(crate) layout: vk::DescriptorSetLayout,
    /// Pools of [`SETS_PER_POOL`] sets, made as needed and freed once idle (render's DR-72).
    pools: Vec<Option<SetPool>>,
    /// The pool of `current`.
    current_pool: usize,
    sampler: vk::Sampler,
    /// Trilinear, every level: pictures and program surfaces.
    tex_sampler: vk::Sampler,
    current: vk::DescriptorSet,
    /// A binding changed since `current` was written.
    stale: bool,
    /// Sets written so far: a command buffer recorded with the current set is reused only while
    /// this is unchanged (render's DR-58; a retired set's handle may come back).
    generation: u64,
    retired: Vec<(u64, Retired)>,
    blocks: Vec<ArenaBlock>,
    tables: [Buffer; TABLE_COUNT],
    /// A table's buffer made with these bindings that no frame has written yet: it holds whatever
    /// its memory held, so its first flush writes every byte of it ([`SceneBindings::unfilled`]).
    unfilled: [bool; TABLE_COUNT],
    mapped: MappedTables,
    atlas: Image,
    /// Sampled textures other than the atlas (C7).
    pub(crate) textures: TextureSet,
    /// Capture clients' dmabufs and the formats they may have (C7 point 5).
    pub(crate) captures: super::capture::CaptureTargets,
    /// The outputs' backdrop images, each an element of `textures` (render's DR-112; none while
    /// no blurred row is shown, and never with the gate of unvalidated GPU paths closed).
    pub(crate) backdrops: super::backdrop::Backdrops,
    /// The atlas image has not been cleared yet; the next frame does it.
    pub(crate) atlas_fresh: bool,
    /// Previous atlas whose layers the next frame copies into the new one.
    pub(crate) atlas_copy_from: Option<(vk::Image, u32)>,
    staging: vk::Buffer,
}

impl std::fmt::Debug for SceneBindings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SceneBindings")
            .field("blocks", &self.blocks.len())
            .field("atlas_layers", &self.atlas.layers)
            .finish_non_exhaustive()
    }
}

fn layout_bindings() -> Vec<vk::DescriptorSetLayoutBinding<'static>> {
    use vk::DescriptorType as T;
    use vk::ShaderStageFlags as S;
    let b = |binding: Binding, ty: T, count: u32, stages: S| {
        vk::DescriptorSetLayoutBinding::default()
            .binding(binding as u32)
            .descriptor_type(ty)
            .descriptor_count(count)
            .stage_flags(stages)
    };
    vec![
        b(Binding::Blocks, T::STORAGE_BUFFER, MAX_BLOCKS, S::VERTEX),
        b(Binding::Roots, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::Inners, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::Clips, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::Styles, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::FontInsts, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::GlyphInfo, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::ExactBase, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::RasterEntries, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::LadderBase, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::Atlas, T::SAMPLED_IMAGE, 1, S::FRAGMENT),
        b(Binding::AtlasSampler, T::SAMPLER, 1, S::FRAGMENT),
        b(
            Binding::View,
            T::UNIFORM_BUFFER_DYNAMIC,
            1,
            S::VERTEX | S::FRAGMENT,
        ),
        b(Binding::Surfaces, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::CurveBase, T::STORAGE_BUFFER, 1, S::VERTEX),
        b(Binding::Curves, T::STORAGE_BUFFER, 1, S::FRAGMENT),
        b(
            Binding::SurfaceTex,
            T::SAMPLED_IMAGE,
            MAX_TEXTURES,
            S::FRAGMENT,
        ),
        b(Binding::TexSampler, T::SAMPLER, 1, S::FRAGMENT),
    ]
}

/// Sets of one descriptor pool (render's DR-72; one pool of 16 before). A set names 4,097 sampled
/// images, so the driver keeps about a quarter of a MiB per set a pool can hold, whether or not
/// it is allocated; the current set and the few retiring behind it fit in one pool, and a burst
/// of binding changes (pictures arriving) makes another.
const SETS_PER_POOL: u32 = 4;
/// A pool with no set for this many completed frames is freed (one always stays).
const POOL_IDLE_FRAMES: u64 = 600;

struct SetPool {
    pool: vk::DescriptorPool,
    live: u32,
    /// The completed serial at which its last set was freed, while it has none.
    empty_since: Option<u64>,
}

/// A descriptor pool for [`SETS_PER_POOL`] scene sets.
fn create_pool(dev: &ash::Device) -> GpuResult<vk::DescriptorPool> {
    let storage_buffers = MAX_BLOCKS + 12;
    let sizes = [
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::STORAGE_BUFFER,
            descriptor_count: storage_buffers * SETS_PER_POOL,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLED_IMAGE,
            descriptor_count: SETS_PER_POOL * (1 + MAX_TEXTURES),
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLER,
            descriptor_count: 2 * SETS_PER_POOL,
        },
        vk::DescriptorPoolSize {
            ty: vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC,
            descriptor_count: SETS_PER_POOL,
        },
    ];
    let pool_info = vk::DescriptorPoolCreateInfo::default()
        .max_sets(SETS_PER_POOL)
        .pool_sizes(&sizes)
        .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET);
    // SAFETY: valid create info; destroyed when idle or with the bindings.
    unsafe { dev.create_descriptor_pool(&pool_info, None) }.ctx("vkCreateDescriptorPool")
}

impl SceneBindings {
    /// Creates the layout, the pool, the sampler, the mutable table buffers at their initial
    /// capacities (in bytes, indexed by `TableId`) and the first atlas page.
    pub fn new(
        gpu: &Gpu,
        staging: &StagingRing,
        first_block: ArenaBlock,
        mapped: MappedTables,
        table_bytes: [u64; TABLE_COUNT],
    ) -> GpuResult<SceneBindings> {
        let shared = gpu.shared.clone();
        let dev = &shared.device;
        let storage_buffers = MAX_BLOCKS + 12;
        if shared.info.max_per_stage_descriptor_storage_buffers < storage_buffers {
            return Err(GpuError::Missing(format!(
                "{storage_buffers} storage buffers per stage"
            )));
        }
        if !shared.info.sampled_image_non_uniform {
            return Err(GpuError::Missing(
                "non-uniform indexing of sampled image arrays".into(),
            ));
        }
        if shared.info.max_per_stage_descriptor_sampled_images < MAX_TEXTURES + 1 {
            return Err(GpuError::Missing(format!(
                "{} sampled images per stage",
                MAX_TEXTURES + 1
            )));
        }
        if shared.info.min_uniform_buffer_offset_alignment > size_of::<ViewGpu>() as u64 {
            return Err(GpuError::Missing(
                "uniform offset alignment of at most 256 bytes".into(),
            ));
        }

        let table = |bytes: u64| table_buffer(gpu, bytes.max(MIN_TABLE_BYTES));
        let tables = [
            table(table_bytes[0])?,
            table(table_bytes[1])?,
            table(table_bytes[2])?,
            table(table_bytes[3])?,
            table(table_bytes[4])?,
            table(table_bytes[5])?,
            table(table_bytes[6])?,
            table(table_bytes[7])?,
            table(table_bytes[8])?,
        ];
        let atlas = new_atlas(gpu, 1)?;
        let textures = TextureSet::new(gpu)?;
        let captures = super::capture::CaptureTargets::new(gpu);

        let bindings = layout_bindings();
        let layout_info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        // SAFETY: valid create info; destroyed in Drop or on the error paths below.
        let layout = unsafe { dev.create_descriptor_set_layout(&layout_info, None) }
            .ctx("vkCreateDescriptorSetLayout")?;
        let pool = match create_pool(dev) {
            Ok(p) => p,
            Err(e) => {
                // SAFETY: the layout is unused.
                unsafe { dev.destroy_descriptor_set_layout(layout, None) };
                return Err(e);
            }
        };
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        // SAFETY: valid create info.
        let sampler = match unsafe { dev.create_sampler(&sampler_info, None) } {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: both objects are unused.
                unsafe {
                    dev.destroy_descriptor_pool(pool, None);
                    dev.destroy_descriptor_set_layout(layout, None);
                }
                return Err(GpuError::Vk(e, "vkCreateSampler"));
            }
        };

        let tex_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
            .max_lod(vk::LOD_CLAMP_NONE)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        // SAFETY: valid create info.
        let tex_sampler = match unsafe { dev.create_sampler(&tex_info, None) } {
            Ok(s) => s,
            Err(e) => {
                // SAFETY: the three objects are unused.
                unsafe {
                    dev.destroy_sampler(sampler, None);
                    dev.destroy_descriptor_pool(pool, None);
                    dev.destroy_descriptor_set_layout(layout, None);
                }
                return Err(GpuError::Vk(e, "vkCreateSampler"));
            }
        };

        let mut this = SceneBindings {
            shared,
            layout,
            pools: vec![Some(SetPool {
                pool,
                live: 0,
                empty_since: None,
            })],
            current_pool: 0,
            sampler,
            tex_sampler,
            current: vk::DescriptorSet::null(),
            stale: true,
            generation: 0,
            retired: Vec::with_capacity(16),
            blocks: vec![first_block],
            tables,
            unfilled: [true; TABLE_COUNT],
            mapped,
            atlas,
            textures,
            captures,
            backdrops: super::backdrop::Backdrops::default(),
            atlas_fresh: true,
            atlas_copy_from: None,
            staging: staging.buffer.handle,
        };
        (this.current, this.current_pool) = this.write_set()?;
        this.stale = false;
        Ok(this)
    }

    /// Adds an arena block; returns its block number.
    pub fn add_block(&mut self, block: ArenaBlock) -> GpuResult<u16> {
        if self.blocks.len() >= MAX_BLOCKS as usize {
            return Err(GpuError::Exhausted("arena blocks"));
        }
        self.blocks.push(block);
        self.stale = true;
        Ok((self.blocks.len() - 1) as u16)
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Arena block number `index`.
    pub fn block(&self, index: u16) -> Option<&ArenaBlock> {
        self.blocks.get(index as usize)
    }

    pub(crate) fn table_buffer(&self, id: TableId) -> vk::Buffer {
        self.tables[id as usize].handle
    }

    /// The bytes of table `id`'s buffer, when it is mapped (render's DR-57).
    ///
    /// # Safety
    ///
    /// No submitted frame that has not completed may read this buffer: no frame is in flight, or
    /// the buffer was made since the last submission. The Stage thread is the only writer.
    pub(crate) unsafe fn table_mapping(&mut self, id: TableId) -> Option<&mut [u8]> {
        let b = &self.tables[id as usize];
        let base = b.mapped()?;
        // SAFETY: the mapping covers the whole buffer of `b.size()` bytes and lives as long as
        // `b`; the caller guarantees no GPU access is pending (above), and `&mut self` makes this
        // the only CPU access.
        Some(unsafe { std::slice::from_raw_parts_mut(base.as_ptr(), b.size() as usize) })
    }

    /// The staging ring was replaced (render's DR-70): the next frame's set names the new one.
    pub(crate) fn set_staging(&mut self, staging: vk::Buffer) {
        self.staging = staging;
        self.stale = true;
    }

    pub fn table_bytes(&self, id: TableId) -> u64 {
        self.tables[id as usize].size()
    }

    /// Whether table `id`'s buffer, made with these bindings or grown, has not been written whole
    /// yet: its next flush writes all of it, then [`SceneBindings::filled`].
    pub(crate) fn unfilled(&self, id: TableId) -> bool {
        self.unfilled[id as usize]
    }

    /// Table `id`'s buffer has been written whole.
    pub(crate) fn filled(&mut self, id: TableId) {
        self.unfilled[id as usize] = false;
    }

    /// Makes the GPU buffer of table `id` at least `bytes` large. Returns `true` when the buffer
    /// was replaced: the caller must then write all of it, the whole shadow and the fill value
    /// past it (C2.3: "A table that fills up is doubled: new buffer, one full copy from the
    /// shadow, one descriptor write"; the new memory is not cleared).
    /// `last_submitted` is the serial of the newest frame that may still read the old buffer.
    pub fn ensure_table_bytes(
        &mut self,
        gpu: &Gpu,
        id: TableId,
        bytes: u64,
        last_submitted: u64,
    ) -> GpuResult<bool> {
        let i = id as usize;
        if self.tables[i].size() >= bytes {
            return Ok(false);
        }
        let new_size = bytes.max(self.tables[i].size() * 2);
        let new = table_buffer(gpu, new_size)?;
        let old = std::mem::replace(&mut self.tables[i], new);
        // Until a flush has written it whole (a failed one leaves it so for the next frame).
        self.unfilled[i] = true;
        self.retired.push((last_submitted, Retired::Buffer(old)));
        self.stale = true;
        Ok(true)
    }

    pub fn atlas_layers(&self) -> u32 {
        self.atlas.layers
    }

    pub(crate) fn atlas_image(&self) -> vk::Image {
        self.atlas.handle
    }

    /// Replaces the atlas by one with `layers` pages. The next frame copies the existing pages
    /// across before anything samples the new image.
    pub fn grow_atlas(&mut self, gpu: &Gpu, layers: u32, last_submitted: u64) -> GpuResult<()> {
        if layers <= self.atlas.layers {
            return Ok(());
        }
        let new = new_atlas(gpu, layers)?;
        let old = std::mem::replace(&mut self.atlas, new);
        self.atlas_copy_from = Some((old.handle, old.layers));
        self.atlas_fresh = true;
        self.retired.push((last_submitted + 1, Retired::Image(old)));
        self.stale = true;
        Ok(())
    }

    /// The set to bind for the frame about to be recorded. Writes a new set if a binding changed.
    pub fn prepare(&mut self, last_submitted: u64) -> GpuResult<vk::DescriptorSet> {
        if self.textures.changed {
            self.stale = true;
            self.textures.changed = false;
        }
        if self.stale {
            let (new, pool) = self.write_set()?;
            let old = std::mem::replace(&mut self.current, new);
            let old_pool = std::mem::replace(&mut self.current_pool, pool);
            self.retired
                .push((last_submitted, Retired::Set(old, old_pool)));
            self.stale = false;
            self.generation += 1;
        }
        Ok(self.current)
    }

    /// Which set [`SceneBindings::prepare`] returns: it changes with every set written.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Every frame with a serial up to `completed` has finished on the GPU: free what only
    /// those frames could still reference.
    pub fn reclaim(&mut self, completed: u64) {
        self.textures.reclaim(completed);
        self.backdrops.reclaim(completed);
        if self.retired.is_empty() {
            return;
        }
        let dev = &self.shared.device;
        let pools = &mut self.pools;
        self.retired.retain_mut(|(serial, what)| {
            if *serial > completed {
                return true;
            }
            if let Retired::Set(set, p) = what
                && let Some(Some(pool)) = pools.get_mut(*p)
            {
                // SAFETY: no pending frame uses the set (its last user has completed), and the
                // pool was created with FREE_DESCRIPTOR_SET.
                let _ = unsafe { dev.free_descriptor_sets(pool.pool, &[*set]) };
                pool.live = pool.live.saturating_sub(1);
                if pool.live == 0 {
                    pool.empty_since = Some(completed);
                }
            }
            false
        });
        let current = self.current_pool;
        let mut kept = self.pools.iter().flatten().count();
        for (i, slot) in self.pools.iter_mut().enumerate() {
            if kept <= 1 || i == current {
                continue;
            }
            if let Some(pool) = slot
                && pool.live == 0
                && pool
                    .empty_since
                    .is_some_and(|since| completed.saturating_sub(since) > POOL_IDLE_FRAMES)
            {
                // SAFETY: the pool holds no set (every one was freed past its last frame).
                unsafe { dev.destroy_descriptor_pool(pool.pool, None) };
                *slot = None;
                kept -= 1;
            }
        }
    }

    /// A set from a pool with room, the newest first; a new pool when none has (DR-72). Returns the
    /// set and its pool's index.
    fn allocate_set(&mut self) -> GpuResult<(vk::DescriptorSet, usize)> {
        let dev = &self.shared.device;
        let layouts = [self.layout];
        for i in (0..self.pools.len()).rev() {
            let Some(pool) = self.pools[i].as_mut() else {
                continue;
            };
            if pool.live >= SETS_PER_POOL {
                continue;
            }
            let alloc = vk::DescriptorSetAllocateInfo::default()
                .descriptor_pool(pool.pool)
                .set_layouts(&layouts);
            // SAFETY: the pool and the layout are live; the pool has room for a set by its count.
            match unsafe { dev.allocate_descriptor_sets(&alloc) } {
                Ok(sets) => {
                    pool.live += 1;
                    pool.empty_since = None;
                    return Ok((sets[0], i));
                }
                Err(vk::Result::ERROR_OUT_OF_POOL_MEMORY | vk::Result::ERROR_FRAGMENTED_POOL) => {
                    pool.live = SETS_PER_POOL
                }
                Err(e) => return Err(GpuError::Vk(e, "vkAllocateDescriptorSets")),
            }
        }
        let pool = create_pool(dev)?;
        let alloc = vk::DescriptorSetAllocateInfo::default()
            .descriptor_pool(pool)
            .set_layouts(&layouts);
        // SAFETY: a fresh pool with room for SETS_PER_POOL sets of this layout.
        let set = match unsafe { dev.allocate_descriptor_sets(&alloc) } {
            Ok(sets) => sets[0],
            Err(e) => {
                // SAFETY: the pool is unused.
                unsafe { dev.destroy_descriptor_pool(pool, None) };
                return Err(GpuError::Vk(e, "vkAllocateDescriptorSets"));
            }
        };
        let entry = Some(SetPool {
            pool,
            live: 1,
            empty_since: None,
        });
        let i = match self.pools.iter().position(Option::is_none) {
            Some(i) => {
                self.pools[i] = entry;
                i
            }
            None => {
                self.pools.push(entry);
                self.pools.len() - 1
            }
        };
        Ok((set, i))
    }

    fn write_set(&mut self) -> GpuResult<(vk::DescriptorSet, usize)> {
        let (set, pool) = self.allocate_set()?;
        let dev = &self.shared.device;

        let whole = |b: vk::Buffer| vk::DescriptorBufferInfo {
            buffer: b,
            offset: 0,
            range: vk::WHOLE_SIZE,
        };
        let block_infos: Vec<vk::DescriptorBufferInfo> = (0..MAX_BLOCKS as usize)
            .map(|i| whole(self.blocks.get(i).unwrap_or(&self.blocks[0]).buffer.handle))
            .collect();
        let single: [(Binding, vk::DescriptorBufferInfo); 12] = [
            (
                Binding::Roots,
                whole(self.tables[TableId::Roots as usize].handle),
            ),
            (
                Binding::Inners,
                whole(self.tables[TableId::Inners as usize].handle),
            ),
            (
                Binding::Clips,
                whole(self.tables[TableId::Clips as usize].handle),
            ),
            (Binding::Styles, whole(self.mapped.styles.buffer.handle)),
            (
                Binding::FontInsts,
                whole(self.mapped.font_insts.buffer.handle),
            ),
            (
                Binding::GlyphInfo,
                whole(self.mapped.glyph_info.buffer.handle),
            ),
            (
                Binding::ExactBase,
                whole(self.tables[TableId::ExactBase as usize].handle),
            ),
            (
                Binding::RasterEntries,
                whole(self.tables[TableId::RasterEntries as usize].handle),
            ),
            (
                Binding::LadderBase,
                whole(self.tables[TableId::LadderBase as usize].handle),
            ),
            (
                Binding::Surfaces,
                whole(self.tables[TableId::Surfaces as usize].handle),
            ),
            (
                Binding::CurveBase,
                whole(self.tables[TableId::CurveBase as usize].handle),
            ),
            (
                Binding::Curves,
                whole(self.tables[TableId::Curves as usize].handle),
            ),
        ];
        let view_info = [vk::DescriptorBufferInfo {
            buffer: self.staging,
            offset: 0,
            range: size_of::<ViewGpu>() as u64,
        }];
        let atlas_info = [vk::DescriptorImageInfo {
            sampler: vk::Sampler::null(),
            image_view: self.atlas.view,
            image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        }];
        let sampler_info = [vk::DescriptorImageInfo {
            sampler: self.sampler,
            image_view: vk::ImageView::null(),
            image_layout: vk::ImageLayout::UNDEFINED,
        }];
        let tex_sampler_info = [vk::DescriptorImageInfo {
            sampler: self.tex_sampler,
            image_view: vk::ImageView::null(),
            image_layout: vk::ImageLayout::UNDEFINED,
        }];
        let tex_infos: Vec<vk::DescriptorImageInfo> = self
            .textures
            .views()
            .into_iter()
            .map(|view| vk::DescriptorImageInfo {
                sampler: vk::Sampler::null(),
                image_view: view,
                image_layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            })
            .collect();

        let mut writes: Vec<vk::WriteDescriptorSet> = Vec::with_capacity(16);
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(Binding::Blocks as u32)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .buffer_info(&block_infos),
        );
        for (binding, info) in &single {
            writes.push(
                vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(*binding as u32)
                    .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                    .buffer_info(std::slice::from_ref(info)),
            );
        }
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(Binding::View as u32)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER_DYNAMIC)
                .buffer_info(&view_info),
        );
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(Binding::Atlas as u32)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(&atlas_info),
        );
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(Binding::AtlasSampler as u32)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .image_info(&sampler_info),
        );
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(Binding::SurfaceTex as u32)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .image_info(&tex_infos),
        );
        writes.push(
            vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(Binding::TexSampler as u32)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .image_info(&tex_sampler_info),
        );
        // SAFETY: `set` is fresh and bound nowhere; every buffer, view and sampler named is
        // alive and stays alive at least as long as the set (they are retired together).
        unsafe { dev.update_descriptor_sets(&writes, &[]) };
        Ok((set, pool))
    }
}

fn new_atlas(gpu: &Gpu, layers: u32) -> GpuResult<Image> {
    Image::new(
        gpu,
        ATLAS_SIZE,
        ATLAS_SIZE,
        layers,
        true,
        vk::Format::R8_UNORM,
        vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_DST
            | vk::ImageUsageFlags::TRANSFER_SRC,
        super::ledger::Owner::Atlas,
    )
}

impl Drop for SceneBindings {
    fn drop(&mut self) {
        self.shared.wait_idle();
        // SAFETY: the queue is idle, so no frame uses these objects. Destroying the pool frees
        // its sets.
        unsafe {
            self.shared.device.destroy_sampler(self.sampler, None);
            self.shared.device.destroy_sampler(self.tex_sampler, None);
            for pool in self.pools.iter().flatten() {
                self.shared.device.destroy_descriptor_pool(pool.pool, None);
            }
            self.shared
                .device
                .destroy_descriptor_set_layout(self.layout, None);
        }
    }
}
