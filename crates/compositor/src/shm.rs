//! `wl_shm`, served here rather than by Smithay so that the pool's file descriptor can be handed
//! to the Stage (Smithay keeps it private).
//!
//! The compositor never maps a pool. The Stage either maps it itself for a zero-copy upload — safe
//! when the client sealed the file against shrinking, see [`crate::ShmDesc::pool_sealed`] — or
//! copies through [`crate::ShmDesc::copy_rect`], which reads with `pread` and therefore cannot
//! fault however the client truncates its file (no SIGBUS handler is needed anywhere).

use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use smithay::reexports::wayland_server::backend::ClientId as WlClientId;
use smithay::reexports::wayland_server::protocol::wl_buffer::{self, WlBuffer};
use smithay::reexports::wayland_server::protocol::wl_shm::{self, WlShm};
use smithay::reexports::wayland_server::protocol::wl_shm_pool::{self, WlShmPool};
use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::state::State;

/// The `wl_shm` global's data: the formats offered, as DRM fourcc codes.
pub(crate) struct ShmGlobalData {
    pub formats: Vec<u32>,
}

/// A client's pool.
pub(crate) struct Pool {
    pub fd: Arc<OwnedFd>,
    pub size: AtomicI64,
    pub formats: Arc<Vec<u32>>,
}

/// User data of a shared-memory `wl_buffer`.
pub(crate) struct ShmBufferData {
    pub pool_fd: Arc<OwnedFd>,
    pub pool_size: i64,
    pub offset: i32,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub fourcc: u32,
}

const FOURCC_AR24: u32 = u32::from_le_bytes(*b"AR24");
const FOURCC_XR24: u32 = u32::from_le_bytes(*b"XR24");

/// DRM fourcc of a `wl_shm` format code (the two legacy codes 0 and 1 are ARGB/XRGB8888).
pub(crate) fn fourcc_of_wl(code: u32) -> u32 {
    match code {
        0 => FOURCC_AR24,
        1 => FOURCC_XR24,
        c => c,
    }
}

/// `wl_shm` format code of a DRM fourcc.
pub(crate) fn wl_of_fourcc(fourcc: u32) -> u32 {
    match fourcc {
        FOURCC_AR24 => 0,
        FOURCC_XR24 => 1,
        c => c,
    }
}

/// Bytes per pixel of the single-plane formats this compositor can describe.
pub fn bytes_per_pixel(fourcc: u32) -> Option<u32> {
    let code = fourcc.to_le_bytes();
    Some(match &code {
        b"AR24" | b"XR24" | b"AB24" | b"XB24" | b"RA24" | b"RX24" | b"BA24" | b"BX24" => 4,
        b"AR30" | b"XR30" | b"AB30" | b"XB30" | b"RA30" | b"RX30" | b"BA30" | b"BX30" => 4,
        b"AB4H" | b"XB4H" | b"AR4H" | b"XR4H" | b"AB48" | b"XB48" | b"AR48" | b"XR48" => 8,
        b"RG24" | b"BG24" => 3,
        b"RG16" | b"BG16" | b"GR88" | b"AR15" | b"XR15" | b"AR12" | b"XR12" => 2,
        b"R8  " | b"C8  " => 1,
        _ => return None,
    })
}

impl GlobalDispatch<WlShm, ShmGlobalData> for State {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<WlShm>,
        data: &ShmGlobalData,
        init: &mut DataInit<'_, Self>,
    ) {
        let shm = init.init(resource, Arc::new(data.formats.clone()));
        for &f in &data.formats {
            if let Ok(format) = wl_shm::Format::try_from(wl_of_fourcc(f)) {
                shm.format(format);
            }
        }
    }
}

impl Dispatch<WlShm, Arc<Vec<u32>>> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        shm: &WlShm,
        request: wl_shm::Request,
        formats: &Arc<Vec<u32>>,
        _dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_shm::Request::CreatePool { id, fd, size } => {
                if size <= 0 {
                    shm.post_error(wl_shm::Error::InvalidStride, "pool size must be positive");
                    return;
                }
                match rustix::fs::fstat(fd.as_fd()) {
                    Ok(st)
                        if rustix::fs::FileType::from_raw_mode(st.st_mode)
                            == rustix::fs::FileType::RegularFile =>
                    {
                        if st.st_size < i64::from(size) {
                            shm.post_error(
                                wl_shm::Error::InvalidFd,
                                "the file is smaller than the pool",
                            );
                            return;
                        }
                    }
                    _ => {
                        shm.post_error(wl_shm::Error::InvalidFd, "the pool must be a regular file");
                        return;
                    }
                }
                init.init(
                    id,
                    Pool {
                        fd: Arc::new(fd),
                        size: AtomicI64::new(i64::from(size)),
                        formats: formats.clone(),
                    },
                );
            }
            wl_shm::Request::Release => {}
            _ => {}
        }
    }
}

impl Dispatch<WlShmPool, Pool> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        pool_res: &WlShmPool,
        request: wl_shm_pool::Request,
        pool: &Pool,
        _dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_shm_pool::Request::CreateBuffer {
                id,
                offset,
                width,
                height,
                stride,
                format,
            } => {
                let code = match format {
                    WEnum::Value(f) => f as u32,
                    WEnum::Unknown(c) => c,
                };
                let fourcc = fourcc_of_wl(code);
                if !pool.formats.contains(&fourcc) {
                    pool_res.post_error(
                        wl_shm::Error::InvalidFormat,
                        format!("format {code:#x} is not offered"),
                    );
                    return;
                }
                let Some(bpp) = bytes_per_pixel(fourcc) else {
                    pool_res.post_error(
                        wl_shm::Error::InvalidFormat,
                        "format has no fixed pixel size",
                    );
                    return;
                };
                let size = pool.size.load(Ordering::Acquire);
                let fits = offset >= 0
                    && width > 0
                    && height > 0
                    && i64::from(stride) >= i64::from(width) * i64::from(bpp)
                    && i64::from(offset) + i64::from(stride) * i64::from(height) <= size;
                if !fits {
                    pool_res
                        .post_error(wl_shm::Error::InvalidStride, "buffer does not fit its pool");
                    return;
                }
                init.init(
                    id,
                    ShmBufferData {
                        pool_fd: pool.fd.clone(),
                        pool_size: size,
                        offset,
                        width,
                        height,
                        stride,
                        fourcc,
                    },
                );
            }
            wl_shm_pool::Request::Resize { size } => {
                let old = pool.size.load(Ordering::Acquire);
                if i64::from(size) < old {
                    pool_res.post_error(wl_shm::Error::InvalidStride, "a pool can only grow");
                    return;
                }
                pool.size.store(i64::from(size), Ordering::Release);
            }
            wl_shm_pool::Request::Destroy => {}
            _ => {}
        }
    }
}

impl Dispatch<WlBuffer, ShmBufferData> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _buffer: &WlBuffer,
        _request: wl_buffer::Request,
        _data: &ShmBufferData,
        _dh: &DisplayHandle,
        _init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _client: WlClientId, buffer: &WlBuffer, _data: &ShmBufferData) {
        smithay::wayland::buffer::BufferHandler::buffer_destroyed(state, buffer);
    }
}
