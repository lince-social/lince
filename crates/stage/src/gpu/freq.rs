//! The GPU's clock, read per frame for measurements (render's DR-53).
//!
//! At a light duty the reference GPU's driver lowers its clock between frames (design issue 9),
//! and a frame that meets the lowest clock takes a multiple of its usual time. To match a late
//! frame to the clock it ran at, a measured run records three figures per frame, from the DRM card
//! of the Stage's own device:
//! - the clock the driver requested just before the frame was submitted (`gt_cur_freq_mhz` on
//!   i915, `freq0/cur_freq` on xe): a GPU waking from idle starts the frame at it;
//! - the GPU's actual clock when the Stage saw the frame's fence (`gt_act_freq_mhz`,
//!   `freq0/act_freq`): 0 when the GPU had already gone idle by then;
//! - whether a power or thermal limit held the clock down at that moment (i915's
//!   `throttle_reason_status`, xe's `freq0/throttle/status`): under a full CPU load the shared
//!   package budget throttles the integrated GPU (PL4 seen on 26 November).
//!
//! Each figure is one `pread` of a sysfs file kept open, 1–2 µs; on i915 from Gen12 none of them
//! wakes the GPU (its RC6 residency is unchanged by a thousand reads a second). Off unless a
//! measurement asks for it: the proof does ([`record_per_frame`]), and `LINCE_STAGE_GPU_FREQ=1`
//! turns it on in any program.

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};

static RECORD: AtomicBool = AtomicBool::new(false);

/// Frame pools made from now on record the GPU's clock with every frame (measurements only).
pub fn record_per_frame(on: bool) {
    RECORD.store(on, Ordering::Relaxed);
}

/// Whether measurements are recorded: the GPU's clock per frame, and the pipeline statistics
/// (render's DR-58: lince-interface pays for neither).
pub(crate) fn recording() -> bool {
    RECORD.load(Ordering::Relaxed)
        || std::env::var_os("LINCE_STAGE_GPU_FREQ").is_some_and(|v| v == "1")
}

/// The clock files of one GPU, open for reading.
#[derive(Debug)]
pub(crate) struct GpuFreq {
    requested: File,
    actual: File,
    throttle: Option<File>,
}

impl GpuFreq {
    /// The clock files of the DRM device whose primary node is `primary` (major, minor), when
    /// recording is on and its driver has them (i915 or xe); `None` otherwise.
    pub(crate) fn open_if_recording(primary: Option<(i64, i64)>) -> Option<GpuFreq> {
        if !recording() {
            return None;
        }
        let (major, minor) = primary?;
        let card = std::path::PathBuf::from(format!("/sys/dev/char/{major}:{minor}"));
        const FILES: [(&str, &str, &str); 2] = [
            (
                "gt_cur_freq_mhz",
                "gt_act_freq_mhz",
                "gt/gt0/throttle_reason_status",
            ),
            (
                "device/tile0/gt0/freq0/cur_freq",
                "device/tile0/gt0/freq0/act_freq",
                "device/tile0/gt0/freq0/throttle/status",
            ),
        ];
        FILES.iter().find_map(|(req, act, thr)| {
            Some(GpuFreq {
                requested: File::open(card.join(req)).ok()?,
                actual: File::open(card.join(act)).ok()?,
                throttle: File::open(card.join(thr)).ok(),
            })
        })
    }

    /// The clock the driver requests now, MHz (0 when unreadable).
    pub(crate) fn requested(&self) -> u16 {
        read_mhz(&self.requested)
    }

    /// The GPU's clock now, MHz: 0 while it idles (or when unreadable).
    pub(crate) fn actual(&self) -> u16 {
        read_mhz(&self.actual)
    }

    /// Whether a power or thermal limit holds the GPU's clock down now (false when unknown).
    pub(crate) fn throttled(&self) -> bool {
        self.throttle.as_ref().is_some_and(|f| read_mhz(f) != 0)
    }
}

/// One sysfs number (a clock in MHz, a status), read from the start of its file: each read runs
/// the driver's `show` anew.
fn read_mhz(f: &File) -> u16 {
    let mut buf = [0u8; 16];
    let n = f.read_at(&mut buf, 0).unwrap_or(0);
    parse_mhz(&buf[..n])
}

/// The leading decimal number of `b`, saturated to `u16`; 0 when there is none.
fn parse_mhz(b: &[u8]) -> u16 {
    let mut v: u32 = 0;
    for &c in b.iter().take_while(|c| c.is_ascii_digit()) {
        v = (v * 10 + (c - b'0') as u32).min(u16::MAX as u32);
    }
    v as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sysfs_number_is_parsed_up_to_its_newline() {
        assert_eq!(parse_mhz(b"350\n"), 350);
        assert_eq!(parse_mhz(b"0\n"), 0);
        assert_eq!(parse_mhz(b""), 0);
        assert_eq!(parse_mhz(b"1300"), 1300);
        assert_eq!(parse_mhz(b"9999999\n"), u16::MAX);
        assert_eq!(parse_mhz(b"x"), 0);
    }

    #[test]
    fn nothing_is_opened_without_a_drm_node() {
        assert!(GpuFreq::open_if_recording(None).is_none());
    }
}
