//! Governor for flat frames (design: `04c` C10): feedback only, because flat frames change
//! slowly. It holds the rate by lowering detail, tier by tier:
//!
//! ```text
//! FLAT_TIERS: 0 full · 1 backdrop blur reuses its last result for moving backdrops ·
//!             2 shadows only on the 64 largest Live items · 3 no shadows, no blur ·
//!             4 LOD bias: Live threshold × 1.25
//! gpu time > target for 2 frames → one tier down;  < 0.7 × target for 60 frames → one tier up;
//! tier 0 whenever the clock goes Idle
//! ```
//!
//! "Down" means cheaper (a higher tier number). In this package tiers 3 and 4 have an effect
//! (shadow prims are culled; the Live threshold rises); tiers 1 and 2 concern blur and Live
//! shadows, which arrive with later packages.

/// Number of flat tiers.
pub const FLAT_TIERS: u8 = 5;
/// Share of the period the GPU may use: `target_ns = 0.60 × period × share`.
pub const TARGET_FRACTION: f64 = 0.60;

/// What a tier changes in the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatTier {
    pub reuse_blur: bool,
    pub shadows_largest_only: bool,
    pub no_shadows: bool,
    /// Factor on the Live threshold.
    pub live_bias: f32,
}

/// One governor per output.
#[derive(Clone, Debug)]
pub struct FlatGovernor {
    pub target_ns: u32,
    pub tier: u8,
    over: u8,
    under: u16,
    /// How often the tier changed (for the counters).
    pub changes: u32,
}

impl FlatGovernor {
    /// `share` is 1 when the other outputs are idle; outputs that both need heavy frames split
    /// the target.
    pub fn new(period_ns: u64, share: f64) -> Self {
        FlatGovernor {
            target_ns: (TARGET_FRACTION * period_ns as f64 * share) as u32,
            tier: 0,
            over: 0,
            under: 0,
            changes: 0,
        }
    }

    pub fn set_share(&mut self, period_ns: u64, share: f64) {
        self.target_ns = (TARGET_FRACTION * period_ns as f64 * share) as u32;
    }

    /// A full flat frame measured `gpu_ns`. Returns `true` if the tier changed.
    pub fn observe(&mut self, gpu_ns: u32) -> bool {
        if gpu_ns > self.target_ns {
            self.under = 0;
            self.over += 1;
            if self.over >= 2 && self.tier + 1 < FLAT_TIERS {
                self.tier += 1;
                self.over = 0;
                self.changes += 1;
                return true;
            }
        } else {
            self.over = 0;
            if (gpu_ns as f64) < 0.7 * self.target_ns as f64 {
                self.under += 1;
                if self.under >= 60 && self.tier > 0 {
                    self.tier -= 1;
                    self.under = 0;
                    self.changes += 1;
                    return true;
                }
            } else {
                self.under = 0;
            }
        }
        false
    }

    /// The clock went idle: back to full quality. Returns `true` if the tier changed.
    pub fn on_idle(&mut self) -> bool {
        self.over = 0;
        self.under = 0;
        if self.tier != 0 {
            self.tier = 0;
            self.changes += 1;
            return true;
        }
        false
    }

    pub fn settings(&self) -> FlatTier {
        FlatTier {
            reuse_blur: self.tier >= 1,
            shadows_largest_only: self.tier == 2,
            no_shadows: self.tier >= 3,
            live_bias: if self.tier >= 4 { 1.25 } else { 1.0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: u64 = 16_666_667;

    #[test]
    fn target_is_sixty_percent_of_the_period_times_the_share() {
        assert_eq!(FlatGovernor::new(P, 1.0).target_ns, 10_000_000);
        assert_eq!(FlatGovernor::new(P, 0.5).target_ns, 5_000_000);
    }

    #[test]
    fn two_frames_over_target_step_down_one_tier() {
        let mut g = FlatGovernor::new(P, 1.0);
        assert!(!g.observe(11_000_000), "one frame over is not enough");
        assert!(g.observe(11_000_000));
        assert_eq!(g.tier, 1);
        assert!(!g.observe(11_000_000));
        assert!(!g.observe(9_000_000));
        assert!(!g.observe(11_000_000));
        assert_eq!(g.tier, 1);
    }

    #[test]
    fn sixty_frames_well_under_target_step_up() {
        let mut g = FlatGovernor::new(P, 1.0);
        g.tier = 3;
        for _ in 0..59 {
            assert!(!g.observe(6_000_000));
        }
        assert!(g.observe(6_000_000));
        assert_eq!(g.tier, 2);
        for _ in 0..200 {
            assert!(!g.observe(8_000_000));
        }
        assert_eq!(g.tier, 2);
    }

    #[test]
    fn never_leaves_the_tier_range_and_idle_restores_full_quality() {
        let mut g = FlatGovernor::new(P, 1.0);
        for _ in 0..100 {
            g.observe(50_000_000);
        }
        assert_eq!(g.tier, FLAT_TIERS - 1);
        assert!(g.settings().no_shadows);
        assert_eq!(g.settings().live_bias, 1.25);
        assert!(g.on_idle());
        assert_eq!(g.tier, 0);
        assert!(!g.on_idle());
        let s = g.settings();
        assert!(!s.no_shadows && !s.reuse_blur && s.live_bias == 1.0);
        for _ in 0..1000 {
            g.observe(1);
        }
        assert_eq!(g.tier, 0);
    }
}
