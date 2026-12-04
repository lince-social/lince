//! The GPU's clock as an input of the spatial governor (DW-22).
//!
//! The reference GPU's driver moves its clock between frames on its own (i915's RPS): a client's
//! wait boosts it to its maximum, then down-steps that double at each 32 ms interval take it past
//! the efficient clock to the lowest (100 MHz) while the GPU stays awake, and an idle GPU starts
//! again at the efficient clock. A spatial frame that starts at the lowest clock takes about twice
//! its usual time; the governor's κ, which had followed the boosted frames down, then chose a tier
//! that did not fit: H2's late frames were such frames (DW-22's figures).
//!
//! So the governor reads the clock the driver requests when it chooses a frame's tier (one `pread`
//! of a sysfs file kept open, about 0.5 µs; reading it does not wake the GPU, render's DR-53), and
//! compares it with the clock spatial frames usually start at (the median of the last 128): the
//! prediction scales by the cost of the one against the other ([`cost_ratio`]), never below 1 for
//! the choice (a boost lasts a few frames: chasing it would flicker the tiers), and κ learns at the
//! usual clock. Where the files are missing (another driver, lavapipe) the ratio is 1: the governor
//! behaves as before.

use std::fs::File;
use std::os::unix::fs::FileExt;

/// How a frame's GPU time follows its start clock `f` against the usual clock `u`, fitted on 2,553
/// H2 flight frames of the reference GPU (Iris Xe, DW-22; the measured ratio's 75th percentile
/// below the usual clock, its median above). Below it the time grows as `u / f` — a clock on its
/// way down keeps falling during the frame — up to [`SLOWEST`]: from the lowest clock the driver
/// raises it during the frame (a start at 100 MHz against 350 took 2.07× at the median, 2.32× at
/// the 75th percentile, 2.48× at the 90th). Above it the time shrinks as `(u / f)^0.75` (1,250 MHz:
/// 0.37×).
const SLOWEST: f64 = 2.4;
const FASTER_POWER: f64 = 0.75;

/// The cost of a frame that starts at clock `f` against one that starts at the usual clock `u`
/// (MHz); 1 when either is unknown (0).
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

/// The clock the driver requests for the Stage's GPU, from the DRM card's sysfs files.
#[derive(Debug)]
pub(crate) struct GpuClock {
    requested: File,
}

impl GpuClock {
    /// The requested-clock file of the DRM device whose primary node is `primary` (major, minor):
    /// i915's `gt_cur_freq_mhz` or xe's `freq0/cur_freq`. `None` without one.
    pub(crate) fn open(primary: Option<(i64, i64)>) -> Option<GpuClock> {
        let (major, minor) = primary?;
        let card = std::path::PathBuf::from(format!("/sys/dev/char/{major}:{minor}"));
        ["gt_cur_freq_mhz", "device/tile0/gt0/freq0/cur_freq"]
            .iter()
            .find_map(|f| File::open(card.join(f)).ok())
            .map(|requested| GpuClock { requested })
    }

    /// The requested clock now, MHz (0 when unreadable).
    pub(crate) fn requested_mhz(&self) -> u32 {
        let mut buf = [0u8; 16];
        let n = self.requested.read_at(&mut buf, 0).unwrap_or(0);
        buf[..n]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .fold(0u32, |v, &c| {
                v.saturating_mul(10).saturating_add((c - b'0') as u32)
            })
    }
}

/// Bins of the usual clock's histogram: 25 MHz each, up to 3.2 GHz.
const BIN_MHZ: u32 = 25;
const BINS: usize = 128;
/// Frames the usual clock is the median of.
const WINDOW: usize = 128;

/// The clock spatial frames usually start at: the median of the last [`WINDOW`] clocks seen at
/// their choice, by 25 MHz bins (O(1) to add, O(bins) to read: no sort per frame).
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
    /// Notes a frame's clock (MHz; 0, unknown, is not noted).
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

    /// The median clock noted (MHz, to the bin's centre); 0 before any.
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
