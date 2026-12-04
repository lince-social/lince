//! The real KMS device: [`KmsDevice`] over the kernel's ioctls through `drm-ffi` (the raw,
//! safe wrappers Smithay's DRM backend is built on; DECISIONS.md H-02).
//!
//! The one `unsafe` here maps dumb buffers (the cursor image and `DumbScanout`'s frames).

use super::commit::{AtomicRequest, CommitFlags};
use super::device::{DumbBuffer, FbPlanes, FlipEvent, KmsDevice, Pixels, parse_events};
use super::formats::parse_in_formats;
use super::model::{
    Caps, Connection, Connector, Crtc, Encoder, KmsSnapshot, Mode, Plane, PlaneKind, Prop,
    PropKind, Props,
};
use drm_ffi as ffi;
use lince_stage::time::Ns;
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::collections::HashMap;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

const CLIENT_CAP_UNIVERSAL_PLANES: u64 = 2;
const CLIENT_CAP_ATOMIC: u64 = 3;

const CAP_PRIME: u64 = 0x5;
const CAP_TIMESTAMP_MONOTONIC: u64 = 0x6;
const CAP_ASYNC_PAGE_FLIP: u64 = 0x7;
const CAP_CURSOR_WIDTH: u64 = 0x8;
const CAP_CURSOR_HEIGHT: u64 = 0x9;
const CAP_ADDFB2_MODIFIERS: u64 = 0x10;
const CAP_CRTC_IN_VBLANK_EVENT: u64 = 0x12;
const CAP_ATOMIC_ASYNC_PAGE_FLIP: u64 = 0x15;

const OBJECT_CRTC: u32 = 0xcccc_cccc;
const OBJECT_CONNECTOR: u32 = 0xc0c0_c0c0;
const OBJECT_PLANE: u32 = 0xeeee_eeee;

const PROP_RANGE: u32 = 1 << 1;
const PROP_IMMUTABLE: u32 = 1 << 2;
const PROP_ENUM: u32 = 1 << 3;
const PROP_BLOB: u32 = 1 << 4;
const PROP_BITMASK: u32 = 1 << 5;
const PROP_EXTENDED_TYPE: u32 = 0x0000_ffc0;
const PROP_OBJECT: u32 = 1 << 6;
const PROP_SIGNED_RANGE: u32 = 2 << 6;
const PROP_ATOMIC: u32 = 0x8000_0000;

const FB_MODIFIERS: u32 = 1 << 1;

const VBLANK_RELATIVE: u32 = 0x1;
const VBLANK_SECONDARY: u32 = 0x2000_0000;
const VBLANK_HIGH_CRTC_SHIFT: u32 = 1;
const VBLANK_HIGH_CRTC_MASK: u32 = 0x0000_003e;

/// A KMS device opened through the session (or, for the probe, directly and without master).
#[derive(Debug)]
pub struct DrmDevice {
    fd: OwnedFd,
    path: PathBuf,
}

fn cstr(bytes: &[std::ffi::c_char]) -> String {
    let b: Vec<u8> = bytes
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    String::from_utf8_lossy(&b).into_owned()
}

fn mode_from_raw(m: &ffi::drm_mode_modeinfo) -> Mode {
    Mode {
        name: cstr(&m.name),
        clock: m.clock,
        hdisplay: m.hdisplay,
        hsync_start: m.hsync_start,
        hsync_end: m.hsync_end,
        htotal: m.htotal,
        hskew: m.hskew,
        vdisplay: m.vdisplay,
        vsync_start: m.vsync_start,
        vsync_end: m.vsync_end,
        vtotal: m.vtotal,
        vscan: m.vscan,
        vrefresh: m.vrefresh,
        flags: m.flags,
        kind: m.type_,
    }
}

/// The pipe bits of a vblank query for the CRTC at `index` (libdrm's rule).
pub fn vblank_pipe_bits(index: usize) -> u32 {
    match index {
        0 => 0,
        1 => VBLANK_SECONDARY,
        i => ((i as u32) << VBLANK_HIGH_CRTC_SHIFT) & VBLANK_HIGH_CRTC_MASK,
    }
}

impl DrmDevice {
    /// Wraps an fd the session opened: non-blocking reads, universal planes and atomic
    /// modesetting (required).
    pub fn new(fd: OwnedFd, path: PathBuf) -> io::Result<DrmDevice> {
        let flags = fcntl_getfl(&fd)?;
        fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?;
        ffi::set_capability(fd.as_fd(), CLIENT_CAP_UNIVERSAL_PLANES, true)?;
        ffi::set_capability(fd.as_fd(), CLIENT_CAP_ATOMIC, true).map_err(|e| {
            io::Error::new(e.kind(), format!("atomic modesetting is required: {e}"))
        })?;
        Ok(DrmDevice { fd, path })
    }

    /// Opens a card node for the read-only probe, inside a running session: never DRM master.
    /// The kernel makes the first opener master when nobody is; such a master is given back at
    /// once (a no-op when another client, the running compositor, holds master).
    pub fn open_for_probe(path: &Path) -> io::Result<DrmDevice> {
        let fd = rustix::fs::open(
            path,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
            rustix::fs::Mode::empty(),
        )?;
        let _ = ffi::auth::release_master(fd.as_fd());
        ffi::set_capability(fd.as_fd(), CLIENT_CAP_UNIVERSAL_PLANES, true)?;
        let _ = ffi::set_capability(fd.as_fd(), CLIENT_CAP_ATOMIC, true);
        Ok(DrmDevice {
            fd,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The device number (major, minor) of the node, for choosing the matching GPU.
    pub fn node(&self) -> io::Result<(u32, u32)> {
        let st = rustix::fs::fstat(&self.fd)?;
        Ok((rustix::fs::major(st.st_rdev), rustix::fs::minor(st.st_rdev)))
    }

    fn cap(&self, cap: u64) -> u64 {
        ffi::get_capability(self.fd.as_fd(), cap)
            .map(|c| c.value)
            .unwrap_or(0)
    }

    fn driver(&self) -> String {
        let mut name: Vec<std::ffi::c_char> = Vec::new();
        match ffi::get_version(self.fd.as_fd(), Some(&mut name), None, None) {
            Ok(_) => cstr(&name),
            Err(_) => String::new(),
        }
    }

    fn prop_meta(
        &self,
        id: u32,
        cache: &mut HashMap<u32, (String, PropKind, bool, bool)>,
    ) -> io::Result<(String, PropKind, bool, bool)> {
        if let Some(m) = cache.get(&id) {
            return Ok(m.clone());
        }
        let mut values: Vec<u64> = Vec::new();
        let mut enums: Vec<ffi::drm_mode_property_enum> = Vec::new();
        let info =
            ffi::mode::get_property(self.fd.as_fd(), id, Some(&mut values), Some(&mut enums))?;
        let flags = info.flags;
        let named = |e: &[ffi::drm_mode_property_enum]| {
            e.iter()
                .map(|x| (cstr(&x.name), x.value))
                .collect::<Vec<_>>()
        };
        let kind = if flags & PROP_RANGE != 0 {
            PropKind::Range {
                min: values.first().copied().unwrap_or(0),
                max: values.get(1).copied().unwrap_or(u64::MAX),
            }
        } else if flags & PROP_ENUM != 0 {
            PropKind::Enum(named(&enums))
        } else if flags & PROP_BITMASK != 0 {
            PropKind::Bitmask(named(&enums))
        } else if flags & PROP_BLOB != 0 {
            PropKind::Blob
        } else if flags & PROP_EXTENDED_TYPE == PROP_OBJECT {
            PropKind::Object
        } else if flags & PROP_EXTENDED_TYPE == PROP_SIGNED_RANGE {
            PropKind::SignedRange {
                min: values.first().copied().unwrap_or(0) as i64,
                max: values.get(1).copied().unwrap_or(0) as i64,
            }
        } else {
            PropKind::Unknown
        };
        let meta = (
            cstr(&info.name),
            kind,
            flags & PROP_IMMUTABLE != 0,
            flags & PROP_ATOMIC != 0,
        );
        cache.insert(id, meta.clone());
        Ok(meta)
    }

    fn props_of(
        &self,
        ids: &[u32],
        values: &[u64],
        cache: &mut HashMap<u32, (String, PropKind, bool, bool)>,
    ) -> io::Result<Props> {
        let mut v = Vec::with_capacity(ids.len());
        for (&id, &value) in ids.iter().zip(values) {
            let (name, kind, immutable, atomic) = self.prop_meta(id, cache)?;
            v.push(Prop {
                id,
                name,
                value,
                kind,
                immutable,
                atomic,
            });
        }
        Ok(Props(v))
    }

    fn object_props(
        &self,
        obj: u32,
        kind: u32,
        cache: &mut HashMap<u32, (String, PropKind, bool, bool)>,
    ) -> io::Result<Props> {
        let mut ids = Vec::new();
        let mut values = Vec::new();
        ffi::mode::get_properties(
            self.fd.as_fd(),
            obj,
            kind,
            Some(&mut ids),
            Some(&mut values),
        )?;
        self.props_of(&ids, &values, cache)
    }

    fn blob(&self, id: u32) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        ffi::mode::get_property_blob(self.fd.as_fd(), id, Some(&mut data))?;
        Ok(data)
    }
}

impl AsFd for DrmDevice {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl KmsDevice for DrmDevice {
    fn snapshot(&self, force_probe: bool) -> io::Result<KmsSnapshot> {
        let fd = self.fd.as_fd();
        let mut cache = HashMap::new();
        let caps = Caps {
            cursor_width: self.cap(CAP_CURSOR_WIDTH),
            cursor_height: self.cap(CAP_CURSOR_HEIGHT),
            addfb2_modifiers: self.cap(CAP_ADDFB2_MODIFIERS) != 0,
            timestamp_monotonic: self.cap(CAP_TIMESTAMP_MONOTONIC) != 0,
            async_page_flip: self.cap(CAP_ASYNC_PAGE_FLIP) != 0,
            atomic_async_page_flip: self.cap(CAP_ATOMIC_ASYNC_PAGE_FLIP) != 0,
            crtc_in_vblank_event: self.cap(CAP_CRTC_IN_VBLANK_EVENT) != 0,
            prime: self.cap(CAP_PRIME),
        };
        let (mut crtc_ids, mut conn_ids, mut enc_ids) = (Vec::new(), Vec::new(), Vec::new());
        ffi::mode::get_resources(
            fd,
            None,
            Some(&mut crtc_ids),
            Some(&mut conn_ids),
            Some(&mut enc_ids),
        )?;

        let mut crtcs = Vec::with_capacity(crtc_ids.len());
        for (index, &id) in crtc_ids.iter().enumerate() {
            let info = ffi::mode::get_crtc(fd, id)?;
            let props = self.object_props(id, OBJECT_CRTC, &mut cache)?;
            crtcs.push(Crtc {
                id,
                index,
                mode: (info.mode_valid != 0).then(|| mode_from_raw(&info.mode)),
                props,
            });
        }

        let mut encoders = Vec::with_capacity(enc_ids.len());
        for &id in &enc_ids {
            let e = ffi::mode::get_encoder(fd, id)?;
            encoders.push(Encoder {
                id,
                kind: e.encoder_type,
                crtc: e.crtc_id,
                possible_crtcs: e.possible_crtcs,
            });
        }

        let mut connectors = Vec::with_capacity(conn_ids.len());
        for &id in &conn_ids {
            let (mut pids, mut pvals, mut modes, mut encs) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let info = ffi::mode::get_connector(
                fd,
                id,
                Some(&mut pids),
                Some(&mut pvals),
                Some(&mut modes),
                Some(&mut encs),
                force_probe,
            )?;
            connectors.push(Connector {
                id,
                kind: info.connector_type,
                kind_id: info.connector_type_id,
                name: Connector::name_of(info.connector_type, info.connector_type_id),
                connection: Connection::from_raw(info.connection),
                mm: [info.mm_width, info.mm_height],
                modes: modes.iter().map(mode_from_raw).collect(),
                encoders: encs,
                encoder: info.encoder_id,
                props: self.props_of(&pids, &pvals, &mut cache)?,
            });
        }
        for c in &mut connectors {
            if let Ok(all) = self.object_props(c.id, OBJECT_CONNECTOR, &mut cache) {
                for p in all.0 {
                    if c.props.get(&p.name).is_none() {
                        c.props.0.push(p);
                    }
                }
            }
        }

        let mut plane_ids = Vec::new();
        ffi::mode::get_plane_resources(fd, Some(&mut plane_ids))?;
        let mut planes = Vec::with_capacity(plane_ids.len());
        for &id in &plane_ids {
            let mut formats = Vec::new();
            let info = ffi::mode::get_plane(fd, id, Some(&mut formats))?;
            let props = self.object_props(id, OBJECT_PLANE, &mut cache)?;
            let kind = PlaneKind::from_raw(props.value("type").unwrap_or(0));
            let in_formats = match props.value("IN_FORMATS") {
                Some(blob) if blob != 0 => self
                    .blob(blob as u32)
                    .ok()
                    .and_then(|b| parse_in_formats(&b).ok())
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            planes.push(Plane {
                id,
                kind,
                possible_crtcs: info.possible_crtcs,
                crtc: info.crtc_id,
                fb: info.fb_id,
                formats,
                in_formats,
                props,
            });
        }

        Ok(KmsSnapshot {
            driver: self.driver(),
            caps,
            crtcs,
            connectors,
            encoders,
            planes,
        })
    }

    fn create_blob(&self, data: &[u8]) -> io::Result<u32> {
        let mut copy = data.to_vec();
        Ok(ffi::mode::create_property_blob(self.fd.as_fd(), &mut copy)?.blob_id)
    }

    fn destroy_blob(&self, id: u32) {
        let _ = ffi::mode::destroy_property_blob(self.fd.as_fd(), id);
    }

    fn prime_import(&self, fd: BorrowedFd<'_>) -> io::Result<u32> {
        Ok(ffi::gem::fd_to_handle(self.fd.as_fd(), fd)?.handle)
    }

    fn gem_close(&self, handle: u32) {
        let _ = ffi::gem::close(self.fd.as_fd(), handle);
    }

    fn add_fb(&self, fb: &FbPlanes) -> io::Result<u32> {
        let (mods, flags) = match fb.modifier {
            Some(m) => {
                let mut mods = [0u64; 4];
                for (i, h) in fb.handles.iter().enumerate() {
                    if *h != 0 {
                        mods[i] = m;
                    }
                }
                (mods, FB_MODIFIERS)
            }
            None => ([0u64; 4], 0),
        };
        Ok(ffi::mode::add_fb2(
            self.fd.as_fd(),
            fb.width,
            fb.height,
            fb.fourcc,
            &fb.handles,
            &fb.pitches,
            &fb.offsets,
            &mods,
            flags,
        )?
        .fb_id)
    }

    fn remove_fb(&self, fb: u32) {
        let _ = ffi::mode::rm_fb(self.fd.as_fd(), fb);
    }

    fn commit(&self, req: &AtomicRequest, flags: CommitFlags) -> io::Result<()> {
        let mut a = req.arrays();
        ffi::mode::atomic_commit(
            self.fd.as_fd(),
            flags.bits(),
            &mut a.objects,
            &mut a.counts,
            &mut a.props,
            &mut a.values,
        )
    }

    fn read_events(&self, out: &mut Vec<FlipEvent>) -> io::Result<()> {
        let mut buf = [0u8; 4096];
        loop {
            match rustix::io::read(&self.fd, &mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => parse_events(&buf[..n], out),
                Err(rustix::io::Errno::AGAIN) => return Ok(()),
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn event_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }

    fn vblank_time(&self, crtc_index: usize) -> io::Result<(u32, Ns)> {
        let r = ffi::wait_vblank(
            self.fd.as_fd(),
            VBLANK_RELATIVE | vblank_pipe_bits(crtc_index),
            0,
            0,
        )?;
        Ok((
            r.sequence,
            r.tval_sec as u64 * 1_000_000_000 + r.tval_usec as u64 * 1000,
        ))
    }

    fn create_dumb(&self, width: u32, height: u32) -> io::Result<DumbBuffer> {
        let fd = self.fd.as_fd();
        let d = ffi::mode::dumbbuffer::create(fd, width, height, 32, 0)?;
        let mapped = ffi::mode::dumbbuffer::map(fd, d.handle, 0, 0)
            .and_then(|m| MmapRegion::new(fd, m.offset, d.size as usize));
        match mapped {
            Ok(region) => Ok(DumbBuffer {
                handle: d.handle,
                width,
                height,
                pitch: d.pitch,
                pixels: Pixels::Mapped(region),
            }),
            Err(e) => {
                let _ = ffi::mode::dumbbuffer::destroy(fd, d.handle);
                Err(e)
            }
        }
    }

    fn destroy_dumb(&self, buffer: DumbBuffer) {
        let handle = buffer.handle;
        drop(buffer);
        let _ = ffi::mode::dumbbuffer::destroy(self.fd.as_fd(), handle);
    }
}

/// A shared mapping of a dumb buffer, unmapped on drop.
pub struct MmapRegion {
    ptr: std::ptr::NonNull<u8>,
    len: usize,
}

impl MmapRegion {
    fn new(fd: BorrowedFd<'_>, offset: u64, len: usize) -> io::Result<MmapRegion> {
        use rustix::mm::{MapFlags, ProtFlags, mmap};
        // SAFETY: a new shared read-write mapping of `len` bytes of the dumb buffer at the fake
        // offset the kernel returned for it (MAP_DUMB). No other mapping or reference aliases it;
        // it lives until `Drop` unmaps it, and the slice handed out borrows `self`.
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                fd,
                offset,
            )
        }?;
        let ptr = std::ptr::NonNull::new(ptr.cast::<u8>())
            .ok_or_else(|| io::Error::other("mmap returned null"))?;
        Ok(MmapRegion { ptr, len })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: the mapping is `len` bytes, readable and writable, valid until drop; `&mut
        // self` makes this the only reference into it.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for MmapRegion {
    fn drop(&mut self) {
        // SAFETY: the region was mapped by `new` with this address and length and no slice into
        // it outlives `self`.
        unsafe {
            let _ = rustix::mm::munmap(self.ptr.as_ptr().cast(), self.len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vblank_queries_name_the_pipe_as_libdrm_does() {
        assert_eq!(vblank_pipe_bits(0), 0);
        assert_eq!(vblank_pipe_bits(1), VBLANK_SECONDARY);
        assert_eq!(vblank_pipe_bits(2), 2 << 1);
        assert_eq!(vblank_pipe_bits(3), 3 << 1);
    }
}
