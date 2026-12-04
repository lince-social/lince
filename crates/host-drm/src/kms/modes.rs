//! Which mode an output runs: the configured one when it exists, else the connector's preferred
//! mode (B5: "preferred unless configured").

use super::model::Mode;

/// A mode asked for by configuration: a size and, optionally, a refresh rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeRequest {
    pub width: u16,
    pub height: u16,
    /// In mHz; `None`: the best rate at that size.
    pub refresh_mhz: Option<u32>,
}

impl ModeRequest {
    /// Parses "1920x1080", "1920x1080@60" or "1920x1080@59.94".
    pub fn parse(s: &str) -> Option<ModeRequest> {
        let (size, rate) = match s.split_once('@') {
            Some((a, b)) => (a, Some(b)),
            None => (s, None),
        };
        let (w, h) = size.trim().split_once(['x', 'X'])?;
        let width: u16 = w.trim().parse().ok()?;
        let height: u16 = h.trim().parse().ok()?;
        if width == 0 || height == 0 {
            return None;
        }
        let refresh_mhz = match rate {
            None => None,
            Some(r) => {
                let hz: f64 = r.trim().trim_end_matches("Hz").parse().ok()?;
                if !(1.0..=1000.0).contains(&hz) {
                    return None;
                }
                Some((hz * 1000.0).round() as u32)
            }
        };
        Some(ModeRequest {
            width,
            height,
            refresh_mhz,
        })
    }
}

/// Why a mode was chosen, for the host's report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeChoice {
    /// The configured size (and rate, when given) exists.
    Configured,
    /// The configured size does not exist: the default rule applied.
    ConfiguredMissing,
    /// The connector's preferred mode.
    Preferred,
    /// No mode is marked preferred: the largest, then the fastest.
    Largest,
}

/// Progressive modes before interlaced or double-scanned ones.
fn progressive(m: &Mode) -> bool {
    !m.is_interlaced() && !m.is_doublescan()
}

/// The default rule: the first preferred progressive mode; else the largest progressive mode,
/// then the highest refresh; interlaced modes only when nothing else exists.
fn default_mode(modes: &[Mode]) -> Option<(usize, ModeChoice)> {
    if let Some(i) = modes
        .iter()
        .position(|m| m.is_preferred() && progressive(m))
    {
        return Some((i, ModeChoice::Preferred));
    }
    let best = |only_progressive: bool| {
        modes
            .iter()
            .enumerate()
            .filter(|(_, m)| !only_progressive || progressive(m))
            .max_by_key(|(i, m)| {
                (
                    u64::from(m.hdisplay) * u64::from(m.vdisplay),
                    m.refresh_mhz(),
                    std::cmp::Reverse(*i),
                )
            })
            .map(|(i, _)| i)
    };
    best(true)
        .or_else(|| best(false))
        .map(|i| (i, ModeChoice::Largest))
}

/// Picks a mode of `modes` (a connector's list, in the kernel's order). `None` only when the list
/// is empty.
pub fn select_mode(modes: &[Mode], request: Option<&ModeRequest>) -> Option<(usize, ModeChoice)> {
    if let Some(req) = request {
        let same_size: Vec<usize> = modes
            .iter()
            .enumerate()
            .filter(|(_, m)| m.hdisplay == req.width && m.vdisplay == req.height)
            .map(|(i, _)| i)
            .collect();
        if !same_size.is_empty() {
            let pick = match req.refresh_mhz {
                Some(r) => same_size.iter().copied().min_by_key(|&i| {
                    let m = &modes[i];
                    (
                        m.refresh_mhz().abs_diff(r),
                        !m.is_preferred(),
                        !progressive(m),
                        i,
                    )
                }),
                None => same_size
                    .iter()
                    .copied()
                    .find(|&i| modes[i].is_preferred() && progressive(&modes[i]))
                    .or_else(|| {
                        same_size.iter().copied().max_by_key(|&i| {
                            (
                                progressive(&modes[i]),
                                modes[i].refresh_mhz(),
                                std::cmp::Reverse(i),
                            )
                        })
                    }),
            };
            if let Some(i) = pick {
                return Some((i, ModeChoice::Configured));
            }
        }
        return default_mode(modes).map(|(i, _)| (i, ModeChoice::ConfiguredMissing));
    }
    default_mode(modes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kms::model::{MODE_FLAG_INTERLACE, MODE_TYPE_PREFERRED};

    fn mode(w: u16, h: u16, hz: u32, preferred: bool) -> Mode {
        let (htotal, vtotal) = (w + 160, h + 40);
        let clock = (u64::from(htotal) * u64::from(vtotal) * u64::from(hz) / 1000) as u32;
        Mode {
            name: format!("{w}x{h}"),
            clock,
            hdisplay: w,
            hsync_start: w + 48,
            hsync_end: w + 80,
            htotal,
            hskew: 0,
            vdisplay: h,
            vsync_start: h + 3,
            vsync_end: h + 8,
            vtotal,
            vscan: 0,
            vrefresh: hz,
            flags: 0,
            kind: if preferred { MODE_TYPE_PREFERRED } else { 0 },
        }
    }

    #[test]
    fn requests_parse_with_and_without_a_rate() {
        assert_eq!(
            ModeRequest::parse("1920x1080"),
            Some(ModeRequest {
                width: 1920,
                height: 1080,
                refresh_mhz: None
            })
        );
        assert_eq!(
            ModeRequest::parse("1920x1080@60"),
            Some(ModeRequest {
                width: 1920,
                height: 1080,
                refresh_mhz: Some(60_000)
            })
        );
        assert_eq!(
            ModeRequest::parse("2560X1440@143.97Hz"),
            Some(ModeRequest {
                width: 2560,
                height: 1440,
                refresh_mhz: Some(143_970)
            })
        );
        assert_eq!(ModeRequest::parse("1920"), None);
        assert_eq!(ModeRequest::parse("0x1080"), None);
        assert_eq!(ModeRequest::parse("1920x1080@0"), None);
    }

    #[test]
    fn without_configuration_the_preferred_mode_wins_even_over_a_faster_one() {
        let modes = vec![
            mode(1920, 1080, 144, false),
            mode(1920, 1080, 60, true),
            mode(1280, 720, 60, false),
        ];
        assert_eq!(select_mode(&modes, None), Some((1, ModeChoice::Preferred)));
    }

    #[test]
    fn without_a_preferred_mode_the_largest_then_fastest_wins() {
        let modes = vec![
            mode(1280, 720, 60, false),
            mode(1920, 1080, 50, false),
            mode(1920, 1080, 60, false),
        ];
        assert_eq!(select_mode(&modes, None), Some((2, ModeChoice::Largest)));
    }

    #[test]
    fn interlaced_modes_are_taken_only_when_nothing_else_exists() {
        let mut i = mode(1920, 1080, 60, true);
        i.flags = MODE_FLAG_INTERLACE;
        let p = mode(1280, 720, 60, false);
        assert_eq!(
            select_mode(&[i.clone(), p], None),
            Some((1, ModeChoice::Largest))
        );
        assert_eq!(select_mode(&[i], None), Some((0, ModeChoice::Largest)));
    }

    #[test]
    fn a_configured_rate_takes_the_closest_mode_of_that_size() {
        let modes = vec![
            mode(1920, 1080, 60, true),
            mode(1920, 1080, 144, false),
            mode(1920, 1080, 120, false),
        ];
        let req = ModeRequest::parse("1920x1080@143.9").expect("parses");
        assert_eq!(
            select_mode(&modes, Some(&req)),
            Some((1, ModeChoice::Configured))
        );
        let req = ModeRequest::parse("1920x1080@100").expect("parses");
        assert_eq!(
            select_mode(&modes, Some(&req)),
            Some((2, ModeChoice::Configured))
        );
    }

    #[test]
    fn a_configured_size_without_a_rate_takes_its_preferred_else_fastest_mode() {
        let modes = vec![
            mode(2560, 1440, 60, true),
            mode(1920, 1080, 60, false),
            mode(1920, 1080, 75, false),
        ];
        let req = ModeRequest::parse("1920x1080").expect("parses");
        assert_eq!(
            select_mode(&modes, Some(&req)),
            Some((2, ModeChoice::Configured))
        );
    }

    #[test]
    fn a_configured_size_that_does_not_exist_falls_back_to_the_default_rule() {
        let modes = vec![mode(1366, 768, 60, true)];
        let req = ModeRequest::parse("1920x1080@60").expect("parses");
        assert_eq!(
            select_mode(&modes, Some(&req)),
            Some((0, ModeChoice::ConfiguredMissing))
        );
        assert_eq!(select_mode(&[], Some(&req)), None);
        assert_eq!(select_mode(&[], None), None);
    }
}
