use std::fs::File;
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;

const SLOWEST: f64 = 2.4;
const FASTER_POWER: f64 = 0.75;

pub(crate) fn cost_ratio(f: u32, u: u32) -> f64 {
    if f == 0 || u == 0 {
        return 1.0;
    }
    let r = u as f64 / f as f64;
    if r >= 1.0 {
        r.min(SLOWEST)
    } else {
        r.powf(FASTER_POWER)
    }
}

#[derive(Debug)]
pub(crate) struct GpuClock {
    requested: File,
}

impl GpuClock {
    pub(crate) fn open(primary: Option<(i64, i64)>) -> Option<GpuClock> {
        let (major, minor) = primary?;
        let card = std::path::PathBuf::from(format!("/sys/dev/char/{major}:{minor}"));
        ["gt_cur_freq_mhz", "device/tile0/gt0/freq0/cur_freq"]
            .iter()
            .find_map(|f| File::open(card.join(f)).ok())
            .map(|requested| GpuClock { requested })
    }

    pub(crate) fn requested_mhz(&self) -> u32 {
        let mut buf = [0u8; 16];
        #[cfg(windows)]
        let n = self.requested.seek_read(&mut buf, 0).unwrap_or(0);
        #[cfg(unix)]
        let n = self.requested.read_at(&mut buf, 0).unwrap_or(0);
        buf[..n]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .fold(0u32, |v, &c| {
                v.saturating_mul(10).saturating_add((c - b'0') as u32)
            })
    }
}

const BIN_MHZ: u32 = 25;
const BINS: usize = 128;
const WINDOW: usize = 128;

#[derive(Clone, Debug)]
pub(crate) struct UsualClock {
    ring: [u8; WINDOW],
    len: usize,
    at: usize,
    hist: [u16; BINS],
}

impl Default for UsualClock {
    fn default() -> UsualClock {
        UsualClock {
            ring: [0; WINDOW],
            len: 0,
            at: 0,
            hist: [0; BINS],
        }
    }
}

impl UsualClock {
    pub(crate) fn add(&mut self, mhz: u32) {
        if mhz == 0 {
            return;
        }
        let bin = ((mhz + BIN_MHZ / 2) / BIN_MHZ).min(BINS as u32 - 1) as u8;
        if self.len == WINDOW {
            let old = self.ring[self.at] as usize;
            self.hist[old] -= 1;
        } else {
            self.len += 1;
        }
        self.ring[self.at] = bin;
        self.hist[bin as usize] += 1;
        self.at = (self.at + 1) % WINDOW;
    }

    pub(crate) fn mhz(&self) -> u32 {
        if self.len == 0 {
            return 0;
        }
        let half = self.len.div_ceil(2);
        let mut seen = 0usize;
        for (b, &n) in self.hist.iter().enumerate() {
            seen += n as usize;
            if seen >= half {
                return b as u32 * BIN_MHZ;
            }
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cost_follows_the_clock_slower_below_the_usual_one() {
        assert_eq!(cost_ratio(0, 350), 1.0);
        assert_eq!(cost_ratio(350, 0), 1.0);
        assert!((cost_ratio(350, 350) - 1.0).abs() < 1e-12);
        assert_eq!(
            cost_ratio(100, 350),
            SLOWEST,
            "capped: the driver raises the lowest clock during the frame"
        );
        assert!((cost_ratio(200, 350) - 1.75).abs() < 1e-12);
        let boosted = cost_ratio(1250, 350);
        assert!((0.35..0.4).contains(&boosted), "{boosted}");
        assert!(
            cost_ratio(300, 350) < cost_ratio(200, 350)
                && cost_ratio(200, 350) < cost_ratio(100, 350)
        );
    }

    #[test]
    fn the_usual_clock_is_the_median_of_the_last_frames() {
        let mut u = UsualClock::default();
        assert_eq!(u.mhz(), 0);
        u.add(0);
        assert_eq!(u.mhz(), 0, "an unknown clock is not noted");
        for _ in 0..100 {
            u.add(350);
        }
        for _ in 0..20 {
            u.add(1300);
        }
        for _ in 0..8 {
            u.add(100);
        }
        assert_eq!(u.mhz(), 350, "boosts and dips do not move it");
        for _ in 0..WINDOW {
            u.add(600);
        }
        assert_eq!(u.mhz(), 600);
        u.add(5000);
        assert_eq!(u.mhz(), 600, "a clock past the bins counts in the last");
    }
}
