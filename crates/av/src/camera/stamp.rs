//! The Linux camera backend returns the V4L2 monotonic timestamp translated
//! to wall time with two clock reads inside frame(). Bracket that call, before
//! decoding. A buffered frame may predate the entire call. The gap between
//! the backend's clock reads can be as large as the call itself.

use lince_wire::time::Ns;

#[derive(Clone, Copy)]
pub(super) struct Clocks {
    start: Ns,
    wall: Ns,
    end: Ns,
}

#[cfg(all(feature = "device", target_os = "linux"))]
impl Clocks {
    pub(super) fn read() -> Option<Self> {
        use std::time::{SystemTime, UNIX_EPOCH};
        let start = lince_wire::time::real_ns();
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        let end = lince_wire::time::real_ns();
        Some(Self { start, wall: wall.as_nanos().try_into().ok()?, end })
    }
}

#[derive(Default)]
pub(super) struct Mapping {
    last: Option<(Ns, Ns, Ns)>,
}

impl Mapping {
    /// Midpoint and maximum absolute error on the receiver's monotonic
    /// clock. These bounds concern the driver stamp, not optical latency.
    pub(super) fn map(
        &mut self,
        before: Option<Clocks>,
        stamp: Option<Ns>,
        after: Option<Clocks>,
    ) -> Result<(Ns, Ns), &'static str> {
        let (Some(a), Some(wall), Some(b)) = (before, stamp, after) else {
            return Err("missing camera timestamp or clock reading");
        };
        if a.start > a.end || a.end > b.start || b.start > b.end || a.wall > b.wall {
            return Err("camera clock went backwards");
        }
        // Both readings must allow the same realtime-minus-monotonic
        // offset. A wall clock step invalidates this frame.
        let low = (i128::from(a.wall) - i128::from(a.end))
            .max(i128::from(b.wall) - i128::from(b.end));
        let high = (i128::from(a.wall) - i128::from(a.start))
            .min(i128::from(b.wall) - i128::from(b.start));
        if low > high {
            return Err("camera clock mapping changed during acquisition");
        }
        if wall == 0 || wall > b.wall {
            return Err("camera timestamp outside the receiver clock");
        }
        if let Some((previous, at, error)) = self.last {
            if wall == previous {
                return Ok((at, error));
            }
            if wall < previous {
                return Err("camera timestamp reversed");
            }
        }
        // V4L2 supplies microseconds. At the oldest extreme, the backend
        // read monotonic at a.start and realtime at b.wall. At the newest
        // extreme, the two reads were simultaneous.
        let earliest = a.start.checked_sub(b.wall - wall)
            .ok_or("camera timestamp predates the receiver clock")?;
        let latest = u64::try_from(i128::from(wall) - low + 999)
            .map_err(|_| "camera timestamp outside the receiver clock")?
            .min(b.end);
        let width = latest.checked_sub(earliest).ok_or("inconsistent camera timestamp")?;
        let error = width.div_ceil(2);
        let at = earliest + width / 2;
        if self.last.is_some_and(|(_, old, bound)| latest < old.saturating_sub(bound)) {
            return Err("camera capture time reversed");
        }
        self.last = Some((wall, at, error));
        Ok((at, error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MS: u64 = 1_000_000;
    const OFFSET: u64 = 500_000 * MS;

    fn read(at: u64) -> Option<Clocks> {
        Some(Clocks { start: at, wall: at + OFFSET, end: at })
    }

    #[test]
    fn the_camera_bound_includes_driver_queueing_but_never_decoding_as_capture() {
        let mut map = Mapping::default();
        let stamp = Some(OFFSET + 910 * MS);
        let (at, error) = map.map(read(990 * MS), stamp, read(1000 * MS)).unwrap();
        // A 90 ms old frame, with the maximum possible gap between
        // clock reads. Its oldest endpoint is 100 ms, before decoding.
        assert!(at - error <= 900 * MS && at + error >= 910 * MS + 999);
        assert!((900 * MS - (at - error)) <= 1);
        assert!(1001 * MS - (at - error) > 100 * MS);
        let replay = map.map(read(1200 * MS), stamp, read(1201 * MS)).unwrap();
        assert_eq!(replay, (at, error));
        let fresh = map.map(read(1201 * MS), Some(OFFSET + 1200 * MS), read(1202 * MS)).unwrap();
        assert!(fresh.0 - fresh.1 > at + error);
    }

    #[test]
    fn a_reset_reordered_or_unstamped_camera_frame_has_no_control_time() {
        let mut map = Mapping::default();
        let a = read(500 * MS);
        let b = read(501 * MS);
        let first = Some(OFFSET + 499 * MS);
        assert!(map.map(a, first, b).is_ok());
        for stamp in [None, Some(0), Some(OFFSET + 498 * MS), Some(OFFSET + 502 * MS)] {
            assert!(map.map(a, stamp, b).is_err());
        }
        assert!(map.map(b, first, a).is_err());
        assert!(map.map(a, first, None).is_err());
        let mut jump = b.unwrap();
        jump.wall += MS;
        assert!(map.map(a, Some(OFFSET + 500 * MS), Some(jump)).is_err());
        assert!(map.map(a, Some(OFFSET + 500 * MS), b).is_ok());
    }
}
