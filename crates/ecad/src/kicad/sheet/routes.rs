//! Route a batch of schematic wires without creating unintended junctions.
use super::{Point, Result, SheetFile, on_segment};
use std::collections::BTreeSet;

/// Sites and segments already occupied on one sheet, including earlier proposals.
/// Two wire interiors can cross. A site on either interior makes a connection.
pub struct WireRoutes {
    sites: BTreeSet<Point>,
    segments: Vec<(Point, Point)>,
}

impl WireRoutes {
    /// Read the same connection sites as the graph, including unconnected pins.
    pub fn new(file: &SheetFile) -> Result<Self> {
        let mut sites = BTreeSet::new();
        for symbol in file.symbols() {
            sites.extend(file.pin_anchors(symbol)?.into_iter().map(|(_, at, _)| at));
        }
        sites.extend(file.labels().iter().map(|label| label.at));
        sites.extend(file.junctions().iter().map(|junction| junction.at));
        sites.extend(file.no_connects().iter().map(|marker| marker.at));
        sites.extend(
            file.sheets()
                .iter()
                .flat_map(|s| s.ports.iter().map(|p| p.at)),
        );
        let segments = file
            .wires()
            .iter()
            .map(|wire| {
                sites.extend([wire.a, wire.b]);
                (wire.a, wire.b)
            })
            .collect();
        Ok(Self { sites, segments })
    }

    fn clear(&self, points: &[Point]) -> bool {
        let bends = &points[1..points.len() - 1];
        bends.iter().all(|&p| {
            !self.sites.contains(&p) && !self.segments.iter().any(|&(a, b)| on_segment(a, b, p))
        }) && points.windows(2).all(|pair| {
            let (a, b) = (pair[0], pair[1]);
            a != b
                && !self
                    .sites
                    .iter()
                    .any(|&p| p != a && p != b && on_segment(a, b, p))
        })
    }

    /// Prefer a single segment. When another pin lies in its path, try a corner
    /// or a parallel run on a nearby 50 mil grid line, then a diagonal detour.
    /// A failed route reserves nothing. The caller must still check the resulting
    /// partition against the board before committing the batch.
    pub fn between(&mut self, a: Point, b: Point) -> Result<Vec<(Point, Point)>> {
        if a == b {
            return Err(format!("wire ends coincide at {a:?}"));
        }
        let mut keep = |path: &[Point]| {
            if !self.clear(path) {
                return None;
            }
            let added: Vec<_> = path.windows(2).map(|p| (p[0], p[1])).collect();
            self.sites.extend(path.iter().copied());
            self.segments.extend(added.iter().copied());
            Some(added)
        };
        if let Some(route) = keep(&[a, b]) {
            return Ok(route);
        }
        for bend in [[a[0], b[1]], [b[0], a[1]]] {
            if let Some(route) = keep(&[a, bend, b]) {
                return Ok(route);
            }
        }
        let mid = [a[0].midpoint(b[0]), a[1].midpoint(b[1])];
        for step in 1..=16 {
            for delta in [step * 1_270_000, -step * 1_270_000] {
                for axis in 0..2 {
                    let mut p = a;
                    let mut q = b;
                    p[axis] = mid[axis].saturating_add(delta);
                    q[axis] = p[axis];
                    if let Some(route) = keep(&[a, p, q, b]) {
                        return Ok(route);
                    }
                }
            }
        }
        for step in 1..=16 {
            for delta in [step * 1_270_000, -step * 1_270_000] {
                for axis in 0..2 {
                    let mut bend = mid;
                    bend[axis] = mid[axis].saturating_add(delta);
                    if let Some(route) = keep(&[a, bend, b]) {
                        return Ok(route);
                    }
                }
            }
        }
        Err(format!(
            "no clear path between {a:?} and {b:?} without touching another connection; draw this net with Connect"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_and_an_earlier_wire_force_a_clear_detour_without_joining_their_nets() {
        let a = [0, 0];
        let b = [10_160_000, 0];
        let pin = [5_080_000, 0];
        let (start, end) = ([-1_270_000, 1_270_000], [11_430_000, 1_270_000]);
        let mut routes = WireRoutes {
            sites: BTreeSet::from([a, b, pin, start, end]),
            segments: Vec::new(),
        };
        assert_eq!(routes.between(start, end).unwrap(), [(start, end)]);
        let path = routes.between(a, b).unwrap();
        assert_eq!(path.first().unwrap().0, a);
        assert_eq!(path.last().unwrap().1, b);
        assert!(path.windows(2).all(|pair| pair[0].1 == pair[1].0));
        for (p, q) in path {
            assert!(!on_segment(p, q, pin));
            assert!(!on_segment(start, end, p));
            assert!(!on_segment(start, end, q));
        }
    }
}
