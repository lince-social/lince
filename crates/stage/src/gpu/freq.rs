use std::fs::File;
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};

static RECORD: AtomicBool = AtomicBool::new(false);

pub fn record_per_frame(on: bool) {
    RECORD.store(on, Ordering::Relaxed);
}

pub(crate) fn recording() -> bool {
    RECORD.load(Ordering::Relaxed)
        || std::env::var_os("LINCE_STAGE_GPU_FREQ").is_some_and(|v| v == "1")
}

#[derive(Debug)]
pub(crate) struct GpuFreq {
    requested: File,
    actual: File,
    throttle: Option<File>,
}

impl GpuFreq {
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

    pub(crate) fn requested(&self) -> u16 {
        read_mhz(&self.requested)
    }

    pub(crate) fn actual(&self) -> u16 {
        read_mhz(&self.actual)
    }

    pub(crate) fn throttled(&self) -> bool {
        self.throttle.as_ref().is_some_and(|f| read_mhz(f) != 0)
    }
}

fn read_mhz(f: &File) -> u16 {
    let mut buf = [0u8; 16];
    #[cfg(windows)]
    let n = f.seek_read(&mut buf, 0).unwrap_or(0);
    #[cfg(unix)]
    let n = f.read_at(&mut buf, 0).unwrap_or(0);
    parse_mhz(&buf[..n])
}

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
