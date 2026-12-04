//! Buffer descriptors handed to the Stage, and the registry that holds buffers until the Stage
//! gives them back.
//!
//! The descriptors are plain data in the shape of the Stage's import interface: no Smithay,
//! Wayland or Vulkan type crosses. A commit that attaches a buffer takes one *hold* on it; the
//! Stage gives every hold back with [`crate::Compositor::release_buffer`] once no frame in flight
//! reads the buffer, and the program gets `wl_buffer.release` when the last hold is gone. A buffer
//! attached twice before it was released stays busy until both holds are given back.

use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;

use smithay::backend::allocator::Buffer as _;
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::backend::ObjectId;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::wayland::{dmabuf, single_pixel_buffer};

use crate::shm::{ShmBufferData, bytes_per_pixel};
use crate::types::{BufferId, Rect};

/// A buffer attached by a commit.
#[derive(Clone, Debug)]
pub struct Buffer {
    pub id: BufferId,
    /// The first time this buffer is attached: import it now (later attaches reuse the import).
    pub first: bool,
    /// Size in buffer pixels.
    pub width: u32,
    pub height: u32,
    pub content: BufferContent,
}

/// Where a buffer's pixels are.
#[derive(Clone, Debug)]
pub enum BufferContent {
    /// GPU memory: import once per buffer and sample directly.
    Dmabuf(Arc<DmabufDesc>),
    /// Shared memory: upload the damaged rows (`02d` §9.2).
    Shm(ShmDesc),
    /// One colour (`wp_single_pixel_buffer_v1`): premultiplied RGBA, full range `u32::MAX`.
    SinglePixel([u32; 4]),
}

/// A client's GPU buffer.
#[derive(Debug)]
pub struct DmabufDesc {
    pub fourcc: u32,
    pub width: u32,
    pub height: u32,
    pub modifier: u64,
    /// The first row is the bottom row.
    pub y_inverted: bool,
    pub planes: Vec<DmabufPlane>,
}

/// One plane of a dmabuf. The descriptor owns its own duplicate of the file descriptor; an
/// importer that needs ownership (Vulkan does) duplicates it again.
#[derive(Debug)]
pub struct DmabufPlane {
    pub fd: OwnedFd,
    pub offset: u32,
    pub stride: u32,
}

/// A region of a client's shared-memory pool.
#[derive(Clone, Debug)]
pub struct ShmDesc {
    /// The pool's file (shared by every buffer of the pool).
    pub pool_fd: Arc<OwnedFd>,
    /// Size of the pool when the buffer was made; the buffer lies inside it.
    pub pool_size: u64,
    /// Offset of the first pixel in the pool.
    pub offset: u32,
    pub width: u32,
    pub height: u32,
    /// Bytes per row.
    pub stride: u32,
    pub fourcc: u32,
    pub bytes_per_pixel: u32,
}

/// Why a shared-memory read failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShmAccessError {
    /// The rectangle or the destination does not fit.
    OutOfBounds,
    /// The client truncated its pool under the buffer.
    Truncated,
    /// Reading the file failed.
    Io,
}

impl ShmDesc {
    /// A new descriptor for the pool's file, for an importer that takes ownership.
    pub fn dup_pool_fd(&self) -> io::Result<OwnedFd> {
        self.pool_fd.as_fd().try_clone_to_owned()
    }

    /// Whether the client sealed the pool against shrinking: then mapping it can never fault, and
    /// a zero-copy upload from the mapping is safe.
    pub fn pool_sealed(&self) -> bool {
        rustix::fs::fcntl_get_seals(self.pool_fd.as_fd())
            .map(|s| s.contains(rustix::fs::SealFlags::SHRINK))
            .unwrap_or(false)
    }

    /// [`ShmDesc::copy_rect`] in the shape of the Stage's import callback: `rect` is
    /// `[x, y, width, height]` in buffer pixels; `true` when every byte was copied.
    pub fn copy(&self, rect: [i32; 4], dst: &mut [u8], dst_stride: usize) -> bool {
        self.copy_rect(
            Rect::new(rect[0], rect[1], rect[2], rect[3]),
            dst,
            dst_stride,
        )
        .is_ok()
    }

    /// Copies `rect` (buffer pixels) into `dst`, packed: the rectangle's first row goes to
    /// `dst[0..]`, each following row `dst_stride` bytes further.
    ///
    /// Reads the pool with `pread`, from any thread: a client that truncates its file produces an
    /// error, never a fault. When `dst_stride` equals the buffer's stride the rows are read in one
    /// call; the bytes between the rectangle's rows are then copied too (they are the buffer's own
    /// pixels, valid content as the protocol requires of an attached buffer).
    pub fn copy_rect(
        &self,
        rect: Rect,
        dst: &mut [u8],
        dst_stride: usize,
    ) -> Result<(), ShmAccessError> {
        if rect.is_empty() {
            return Ok(());
        }
        let bpp = self.bytes_per_pixel as usize;
        if rect.x < 0
            || rect.y < 0
            || rect.x + rect.w > self.width as i32
            || rect.y + rect.h > self.height as i32
            || bpp == 0
        {
            return Err(ShmAccessError::OutOfBounds);
        }
        let row_bytes = rect.w as usize * bpp;
        let rows = rect.h as usize;
        if dst_stride < row_bytes || dst.len() < (rows - 1) * dst_stride + row_bytes {
            return Err(ShmAccessError::OutOfBounds);
        }
        let stride = self.stride as usize;
        let first = self.offset as u64 + rect.y as u64 * stride as u64 + rect.x as u64 * bpp as u64;
        if dst_stride == stride {
            let len = (rows - 1) * stride + row_bytes;
            return read_exact_at(&self.pool_fd, &mut dst[..len], first);
        }
        for row in 0..rows {
            let d = row * dst_stride;
            read_exact_at(
                &self.pool_fd,
                &mut dst[d..d + row_bytes],
                first + (row * stride) as u64,
            )?;
        }
        Ok(())
    }
}

impl ShmDesc {
    /// Writes a rectangle of pixels into the buffer (a capture target the Stage fills): `src`
    /// holds the rows `src_stride` bytes apart, in the buffer's format. Positioned writes, so a
    /// pool the client shrank is an error or grows its file, never a fault.
    pub fn write_rect(
        &self,
        rect: Rect,
        src: &[u8],
        src_stride: usize,
    ) -> Result<(), ShmAccessError> {
        if rect.is_empty() {
            return Ok(());
        }
        let bpp = self.bytes_per_pixel as usize;
        if rect.x < 0
            || rect.y < 0
            || rect.x + rect.w > self.width as i32
            || rect.y + rect.h > self.height as i32
            || bpp == 0
        {
            return Err(ShmAccessError::OutOfBounds);
        }
        let row_bytes = rect.w as usize * bpp;
        let rows = rect.h as usize;
        if src_stride < row_bytes || src.len() < (rows - 1) * src_stride + row_bytes {
            return Err(ShmAccessError::OutOfBounds);
        }
        let stride = self.stride as usize;
        let first = self.offset as u64 + rect.y as u64 * stride as u64 + rect.x as u64 * bpp as u64;
        if src_stride == stride && rect.x == 0 && rect.w as u32 == self.width {
            let len = (rows - 1) * stride + row_bytes;
            return write_all_at(&self.pool_fd, &src[..len], first);
        }
        for row in 0..rows {
            let s = row * src_stride;
            write_all_at(
                &self.pool_fd,
                &src[s..s + row_bytes],
                first + (row * stride) as u64,
            )?;
        }
        Ok(())
    }
}

fn write_all_at(fd: &OwnedFd, mut buf: &[u8], mut offset: u64) -> Result<(), ShmAccessError> {
    while !buf.is_empty() {
        match rustix::io::pwrite(fd.as_fd(), buf, offset) {
            Ok(0) => return Err(ShmAccessError::Truncated),
            Ok(n) => {
                buf = &buf[n..];
                offset += n as u64;
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return Err(ShmAccessError::Io),
        }
    }
    Ok(())
}

fn read_exact_at(fd: &OwnedFd, mut buf: &mut [u8], mut offset: u64) -> Result<(), ShmAccessError> {
    while !buf.is_empty() {
        match rustix::io::pread(fd.as_fd(), &mut *buf, offset) {
            Ok(0) => return Err(ShmAccessError::Truncated),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(rustix::io::Errno::INTR) => {}
            Err(_) => return Err(ShmAccessError::Io),
        }
    }
    Ok(())
}

#[repr(C)]
struct DmaBufExportSyncFile {
    flags: u32,
    fd: i32,
}

const DMA_BUF_SYNC_READ: u32 = 1;
const DMA_BUF_IOCTL_EXPORT_SYNC_FILE: rustix::ioctl::Opcode =
    rustix::ioctl::opcode::read_write::<DmaBufExportSyncFile>(b'b', 2);

impl DmabufDesc {
    /// A sync file that signals when the program's rendering into this buffer has finished
    /// (implicit synchronisation): the readiness fd the Stage waits on before sampling (`02d` K2).
    ///
    /// Fails on kernels before 5.20 or drivers without implicit fences; the caller then treats
    /// the buffer as ready.
    pub fn export_read_fence(&self) -> io::Result<OwnedFd> {
        let plane = self
            .planes
            .first()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut arg = DmaBufExportSyncFile {
            flags: DMA_BUF_SYNC_READ,
            fd: -1,
        };
        // SAFETY: DMA_BUF_IOCTL_EXPORT_SYNC_FILE is `_IOWR('b', 2, struct dma_buf_export_sync_file)`
        // and `DmaBufExportSyncFile` has that struct's layout (`__u32 flags; __s32 fd;`, repr(C)).
        let r = unsafe {
            rustix::ioctl::ioctl(
                plane.fd.as_fd(),
                rustix::ioctl::Updater::<{ DMA_BUF_IOCTL_EXPORT_SYNC_FILE }, DmaBufExportSyncFile>::new(&mut arg),
            )
        };
        r.map_err(io::Error::from)?;
        if arg.fd < 0 {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        // SAFETY: on success the kernel returned a new file descriptor that nothing else owns.
        Ok(unsafe { <OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(arg.fd) })
    }
}

/// Four-character name of a fourcc code, for logs.
pub fn fourcc_name(code: u32) -> String {
    code.to_le_bytes()
        .iter()
        .map(|&b| if b.is_ascii_graphic() { b as char } else { '?' })
        .collect()
}

struct BufferRec {
    buffer: WlBuffer,
    holds: u32,
    content: Option<(BufferContent, u32, u32)>,
}

/// Every buffer the compositor has seen attached, keyed by its object id.
#[derive(Default)]
pub(crate) struct BufferRegistry {
    by_object: HashMap<ObjectId, BufferId>,
    recs: HashMap<BufferId, BufferRec>,
}

impl BufferRegistry {
    /// Describes a newly attached buffer and takes one hold on it. `None` for a buffer kind the
    /// compositor cannot describe.
    pub(crate) fn attach(&mut self, buffer: &WlBuffer, candidate: BufferId) -> Option<Buffer> {
        let (id, first) = self.lookup(buffer, candidate)?;
        let rec = self.recs.get_mut(&id)?;
        rec.holds += 1;
        let (content, width, height) = rec.content.clone()?;
        Some(Buffer {
            id,
            first,
            width,
            height,
            content,
        })
    }

    /// Describes a buffer the compositor writes into (a capture target) without holding it: no
    /// `wl_buffer.release` follows. A known buffer keeps its id; `first` says it is new.
    pub(crate) fn peek(&mut self, buffer: &WlBuffer, candidate: BufferId) -> Option<Buffer> {
        let (id, first) = self.lookup(buffer, candidate)?;
        let (content, width, height) = self.recs.get(&id)?.content.clone()?;
        Some(Buffer {
            id,
            first,
            width,
            height,
            content,
        })
    }

    fn lookup(&mut self, buffer: &WlBuffer, candidate: BufferId) -> Option<(BufferId, bool)> {
        if let Some(id) = self.by_object.get(&buffer.id()) {
            return Some((*id, false));
        }
        let content = describe(buffer)?;
        self.by_object.insert(buffer.id(), candidate);
        self.recs.insert(
            candidate,
            BufferRec {
                buffer: buffer.clone(),
                holds: 0,
                content: Some(content),
            },
        );
        Some((candidate, true))
    }

    /// Gives one hold back; sends `wl_buffer.release` when it was the last.
    pub(crate) fn release(&mut self, id: BufferId) -> bool {
        let Some(rec) = self.recs.get_mut(&id) else {
            return false;
        };
        if rec.holds == 0 {
            return false;
        }
        rec.holds -= 1;
        if rec.holds == 0 && rec.buffer.is_alive() {
            rec.buffer.release();
        }
        true
    }

    /// Forgets a destroyed buffer; returns its id when it was known.
    pub(crate) fn destroyed(&mut self, buffer: &WlBuffer) -> Option<BufferId> {
        let id = self.by_object.remove(&buffer.id())?;
        self.recs.remove(&id);
        Some(id)
    }

    pub(crate) fn holds(&self, id: BufferId) -> u32 {
        self.recs.get(&id).map(|r| r.holds).unwrap_or(0)
    }
}

/// Reads what kind of buffer this is and how to reach its pixels.
fn describe(buffer: &WlBuffer) -> Option<(BufferContent, u32, u32)> {
    if let Some(d) = buffer.data::<ShmBufferData>() {
        let desc = ShmDesc {
            pool_fd: d.pool_fd.clone(),
            pool_size: d.pool_size as u64,
            offset: d.offset as u32,
            width: d.width as u32,
            height: d.height as u32,
            stride: d.stride as u32,
            fourcc: d.fourcc,
            bytes_per_pixel: bytes_per_pixel(d.fourcc).unwrap_or(0),
        };
        return Some((BufferContent::Shm(desc), d.width as u32, d.height as u32));
    }
    if let Ok(d) = dmabuf::get_dmabuf(buffer) {
        let size = d.size();
        let format = d.format();
        let mut planes = Vec::with_capacity(4);
        for ((fd, offset), stride) in d.handles().zip(d.offsets()).zip(d.strides()) {
            planes.push(DmabufPlane {
                fd: fd.try_clone_to_owned().ok()?,
                offset,
                stride,
            });
        }
        let (w, h) = (size.w.max(0) as u32, size.h.max(0) as u32);
        let desc = DmabufDesc {
            fourcc: format.code as u32,
            width: w,
            height: h,
            modifier: u64::from(format.modifier),
            y_inverted: d.y_inverted(),
            planes,
        };
        return Some((BufferContent::Dmabuf(Arc::new(desc)), w, h));
    }
    if let Ok(px) = single_pixel_buffer::get_single_pixel_buffer(buffer) {
        return Some((BufferContent::SinglePixel([px.r, px.g, px.b, px.a]), 1, 1));
    }
    None
}
