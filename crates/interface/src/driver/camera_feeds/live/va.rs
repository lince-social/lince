//! FFI ownership is confined to the media worker. The descriptor returned by
//! the driver belongs to a lease, independently of the decoder context.
#![allow(
    unsafe_code,
    reason = "Calls the system FFmpeg and VA-API C interfaces through camera/vaapi.c"
)]
use lince_av::feed::{
    Encoding,
    decode::{DecodeError, DecodePath, Decoder, DmaBuf, Layout, Lease, Pool},
};
use std::{
    ffi::{c_char, c_void},
    os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd},
    ptr::NonNull,
    sync::Arc,
};

#[derive(Debug, Default)]
#[repr(C)]
struct Picture {
    fd: i32,
    width: u32,
    height: u32,
    pitch: u32,
    y: u32,
    uv: u32,
    length: u32,
}
unsafe extern "C" {
    fn lince_va_open(name: *mut c_char, capacity: usize) -> *mut c_void;
    fn lince_va_close(camera: *mut c_void);
    fn lince_va_decode(camera: *mut c_void, bytes: *const u8, len: usize, out: *mut Picture)
    -> i32;
    fn lince_va_sample(
        picture: *const Picture,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        out: *mut u8,
        cols: u32,
        rows: u32,
    ) -> i32;
}
#[derive(Debug)]
struct Export {
    params: Picture,
    fd: OwnedFd,
}
impl Export {
    fn read(&self, [x, y, w, h]: [u32; 4], [cols, rows]: [u32; 2]) -> Option<Vec<u8>> {
        let size = usize::try_from(u64::from(cols) * u64::from(rows)).ok()?;
        if size == 0 || size > 1920 * 1080 {
            return None;
        }
        let mut out = vec![0; size];
        // SAFETY: the mapped object is held by self.fd, the C helper checks
        // bounds before reading and the output slice is exactly cols * rows.
        let rc = unsafe { lince_va_sample(&self.params, x, y, w, h, out.as_mut_ptr(), cols, rows) };
        (rc == 0).then_some(out)
    }
}
impl DmaBuf for Export {
    fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
    fn offsets(&self) -> [u32; 2] {
        [self.params.y, self.params.uv]
    }
    fn length(&self) -> u64 {
        self.params.length.into()
    }
    fn sample(&self, size: [u32; 2]) -> Option<Vec<u8>> {
        self.read([0, 0, self.params.width, self.params.height], size)
    }
    fn luma(&self, x: u32, y: u32) -> Option<u8> {
        self.read([x, y, 1, 1], [1, 1])?.first().copied()
    }
}
#[derive(Debug)]
struct Va {
    camera: NonNull<c_void>,
    name: String,
}
// SAFETY: Va owns the only decoder handle. AVCodecContext and VADisplay
// move together. All frame operations require exclusive mutable access.
unsafe impl Send for Va {}
impl Drop for Va {
    fn drop(&mut self) {
        // SAFETY: this is the original pointer, destroyed exactly once.
        unsafe { lince_va_close(self.camera.as_ptr()) }
    }
}
pub(super) fn open() -> Result<Box<dyn Decoder>, String> {
    let mut name = [0u8; 256];
    // SAFETY: the driver description is bounded by the writable array.
    let camera = unsafe { lince_va_open(name.as_mut_ptr().cast(), name.len()) };
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    let name = String::from_utf8_lossy(&name[..end]).into_owned();
    let Some(camera) = NonNull::new(camera) else {
        return Err(if name.is_empty() {
            "VA-API JPEG decoder or video processor unavailable".into()
        } else {
            name
        });
    };
    Ok(Box::new(Va { camera, name }))
}
impl Decoder for Va {
    fn name(&self) -> &str {
        &self.name
    }
    fn path(&self) -> DecodePath {
        DecodePath::Hardware { modelled: false }
    }
    fn supports(&self, encoding: Encoding) -> bool {
        encoding == Encoding::Jpeg
    }
    fn decode(
        &mut self,
        bytes: &[u8],
        encoding: Encoding,
        pool: &Pool,
    ) -> Result<Lease, DecodeError> {
        if !self.supports(encoding) {
            return Err(DecodeError::Unsupported);
        }
        if pool.held() == pool.count() {
            return Err(DecodeError::Full);
        }
        let mut params = Picture::default();
        // SAFETY: input is valid for the synchronous call and copied by the
        // codec. The output pointer is writable and matches the C layout.
        match unsafe {
            lince_va_decode(
                self.camera.as_ptr(),
                bytes.as_ptr(),
                bytes.len(),
                &mut params,
            )
        } {
            0 if params.fd >= 0 => {}
            -2 | -3 => return Err(DecodeError::Unsupported),
            _ => return Err(DecodeError::Malformed("VA-API refused this JPEG".into())),
        }
        // SAFETY: success transfers the sole exported descriptor to the caller.
        let fd = unsafe { OwnedFd::from_raw_fd(params.fd) };
        let layout = Layout {
            size: [params.width, params.height],
            pitch: params.pitch,
            modifier: 0,
        };
        pool.import(layout, Arc::new(Export { params, fd }))
    }
}
