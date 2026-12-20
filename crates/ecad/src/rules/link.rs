//! Inspect a routed digital link. Return coverage is clipped against actual
//! filled polygons. A geometric coupling fraction and a lower bound on a
//! detour are screening measurements. Neither is a field solution.
use crate::{
    Point, Result,
    kicad::{board::Segment, finished::Finished},
    rules::stack,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// One interval along a signal where its reference fill is absent.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Gap {
    pub from: Point,
    pub to: Point,
    /// Closest copper in the chosen plane on the perpendicular bisector.
    /// Even a straight two-leg path through this point costs this much more.
    pub detour: Option<(Point, f64)>,
}
/// One segment, with results in the original PCB frame.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Span {
    pub id: String,
    pub layer: String,
    pub plane: Option<String>,
    pub gaps: Vec<Gap>,
    pub z_ohm: std::result::Result<f64, String>,
    pub from: Point,
    pub to: Point,
}
/// One physical net. Flight time includes the span of each via.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Route {
    pub net: String,
    pub length_mm: f64,
    pub flight_ns: Option<f64>,
    pub spans: Vec<Span>,
    pub issues: Vec<String>,
}
/// Distance matching and coupled length of both halves, at the specified edge gap.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pair {
    pub second: Route,
    pub coupled_percent: f64,
    pub skew_mm: f64,
    pub skew_ps: Option<f64>,
}
type Vec2 = [f64; 2];
fn delta(a: Point, b: Point) -> Vec2 {
    [(b[0] - a[0]) as f64, (b[1] - a[1]) as f64]
}
fn length([x, y]: Vec2) -> f64 {
    x.hypot(y)
}
struct Section {
    a: Point,
    len: f64,
    c: f64,
    s: f64,
}
impl Section {
    fn new(a: Point, b: Point) -> Result<Self> {
        let [x, y] = delta(a, b);
        let len = x.hypot(y);
        if len < 1. {
            return Err(format!("Zero length track at {a:?}"));
        }
        Ok(Self {
            a,
            len,
            c: x / len,
            s: y / len,
        })
    }
    fn local(&self, p: Point) -> Vec2 {
        let [x, y] = delta(self.a, p);
        [x * self.c + y * self.s, y * self.c - x * self.s]
    }
    fn point(&self, x: f64, y: f64) -> Point {
        [
            self.a[0] + (x * self.c - y * self.s).round() as i64,
            self.a[1] + (x * self.s + y * self.c).round() as i64,
        ]
    }
}
fn merged(mut spans: Vec<(f64, f64)>, len: f64) -> Vec<(f64, f64)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = vec![];
    for (a, b) in spans {
        let (a, b) = (a.max(0.), b.min(len));
        if b <= a {
            continue;
        }
        if let Some(last) = out.last_mut()
            && a <= last.1 + 1e-5
        {
            last.1 = last.1.max(b);
        } else {
            out.push((a, b))
        }
    }
    out
}
/// Scan in local track coordinates. Half-open vertex crossings count once.
/// Collinear boundary intervals count as copper.
fn cross(ring: &[Vec2], ordinate: usize, line: f64) -> Vec<(f64, f64)> {
    let mut cuts = vec![];
    let mut spans = vec![];
    let along = 1 - ordinate;
    for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let [u, v] =
            [p[ordinate] - line, q[ordinate] - line].map(|d| if d.abs() < 1e-5 { 0. } else { d });
        let (x, y) = (p[along], q[along]);
        if (u > 0.) != (v > 0.) {
            cuts.push(x + (y - x) * u / (u - v))
        } else if u == 0. && v == 0. {
            spans.push((x.min(y), x.max(y)))
        }
    }
    cuts.sort_by(f64::total_cmp);
    spans.extend(cuts.chunks_exact(2).map(|p| (p[0], p[1])));
    spans
}
fn gaps(line: &Section, rings: &[&[Point]]) -> Result<Vec<Gap>> {
    let polygons = rings
        .iter()
        .map(|r| r.iter().map(|&p| line.local(p)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let covered = merged(
        polygons.iter().flat_map(|r| cross(r, 1, 0.)).collect(),
        line.len,
    );
    let mut out = vec![];
    let mut previous = 0.;
    for (a, b) in covered.into_iter().chain([(line.len, line.len)]) {
        if a - previous > 1e-5 {
            if out.len() >= 256 {
                return Err(
                    "More than 256 plane gaps on a single track. Review the return plane.".into(),
                );
            }
            let mid = (a + previous) * 0.5;
            let nearest = polygons
                .iter()
                .flat_map(|r| cross(r, 0, mid))
                .map(|(a, b)| 0.0_f64.clamp(a, b))
                .min_by(|a, b| a.abs().total_cmp(&b.abs()));
            let span = a - previous;
            out.push(Gap {
                from: line.point(previous, 0.),
                to: line.point(a, 0.),
                detour: nearest.map(|y| (line.point(mid, y), (span.hypot(2. * y) - span) * 1e-6)),
            });
        }
        previous = b;
    }
    Ok(out)
}
fn tracks<'a>(f: &'a Finished<'_>, net: &'a str) -> impl Iterator<Item = &'a Segment> {
    f.board
        .segments()
        .iter()
        .filter(move |s| s.net.as_deref() == Some(net))
}
/// Parallel, same-layer overlap measured as the union on each segment. Adjacent
/// pieces of the other trace never count an overlap twice.
fn coupling(f: &Finished<'_>, net: &str, other: &str, max_gap_mm: f64) -> Result<f64> {
    let mut total = 0.;
    let mut coupled = 0.;
    for wire in tracks(f, net) {
        let line = Section::new(wire.start, wire.end)?;
        total += line.len;
        let mut spans = vec![];
        for b in tracks(f, other).filter(|b| wire.layer == b.layer) {
            let [x, y] = line.local(b.start);
            let [u, v] = line.local(b.end);
            if (v - y).abs() > 1e-3 * (x - u).abs() || x == u {
                continue;
            }
            let gap = y.abs().max(v.abs()) - 0.5 * (wire.width + b.width) as f64;
            if gap <= max_gap_mm * 1e6 {
                spans.push((x.min(u), x.max(u)))
            }
        }
        coupled += merged(spans, line.len)
            .iter()
            .map(|(a, b)| b - a)
            .sum::<f64>();
    }
    if total == 0. {
        return Err(format!("Route {net} to measure coupling"));
    }
    Ok(100. * coupled / total)
}
/// Examine the complete signal route, against a named reference net. Branches,
/// stubs and unsupported transitions withhold a point-to-point delay.
pub fn inspect(
    f: &Finished<'_>,
    signal: &str,
    return_net: &str,
    partner: Option<(&str, f64)>,
) -> Result<(Route, Option<Pair>)> {
    if signal.is_empty() || return_net.is_empty() || signal == return_net {
        return Err("Choose different signal and return nets".into());
    }
    let layout = f.electrical()?;
    let refs = stack::references(&layout.design, &layout.layers, &f.stack)?;
    let by_id = refs
        .iter()
        .filter_map(|r| Some((layout.design.board.copper.get(&r.id)?.uuid.as_deref()?, r)))
        .collect::<BTreeMap<_, _>>();
    let mut planes = BTreeMap::<&str, Vec<&[Point]>>::new();
    for z in f
        .board
        .zones()
        .iter()
        .filter(|z| z.keepout.is_none() && z.net.as_deref() == Some(return_net))
    {
        for (layer, path) in &z.polygons {
            planes.entry(layer).or_default().push(path);
        }
    }
    let islands = f.board.islands()?;
    let for_net = |net: &str| -> Result<Route> {
        let mut result = Route {
            net: net.to_owned(),
            length_mm: 0.,
            flight_ns: None,
            spans: vec![],
            issues: vec![],
        };
        let mut delay = 0.;
        let mut known = true;
        let mut ends = BTreeMap::new();
        let mut groups = islands.iter().filter(|i| i.nets.contains(net));
        let first = groups
            .next()
            .ok_or_else(|| format!("No physical net {net}"))?;
        if groups.next().is_some() || first.nets.len() != 1 {
            return Err(format!(
                "{net} is open or shorted. Repair its copper before checking a link."
            ));
        }
        if first.pads.len() != 2
            || f.board
                .zones()
                .iter()
                .any(|z| z.net.as_deref() == Some(net))
        {
            result.issues.push(format!(
                "{} pads or distributed signal copper · measure each branch",
                first.pads.len()
            ));
            known = false;
        }
        if !f.specified {
            result.issues.push(
                "Nominal layer construction. Confirm impedance and delay on the built board."
                    .into(),
            )
        }
        let mut return_islands = islands.iter().filter(|i| i.nets.contains(return_net));
        if !matches!(return_islands.next(),Some(i) if i.nets.len()==1)
            || return_islands.next().is_some()
        {
            result.issues.push(format!(
                "{return_net} has no single continuous unshorted return island"
            ));
        }
        let mut work = 0usize;
        for track in tracks(f, net) {
            if result.spans.len() >= 2048 {
                return Err("Inspect at most 2048 tracks per signal".into());
            }
            let section = Section::new(track.start, track.end)?;
            for pt in [track.start, track.end] {
                *ends.entry(pt).or_insert(0usize) += 1;
            }
            let len = section.len * 1e-6;
            result.length_mm += len;
            let layer = layout
                .layers
                .index(&track.layer)
                .ok_or("Unknown signal layer")?;
            let reference = by_id
                .get(track.uuid.as_str())
                .ok_or("No stack reference for a track")?;
            let actual = reference
                .above
                .iter()
                .chain(&reference.below)
                .filter(|p| p.net == return_net)
                .min_by_key(|p| p.height);
            let other = actual
                .and_then(|p| layout.layers.index(&p.layer))
                .or_else(|| {
                    planes
                        .keys()
                        .filter_map(|l| layout.layers.index(l))
                        .filter(|i| *i != layer)
                        .min_by_key(|i| i.abs_diff(layer))
                });
            let plane = other.map(|i| layout.layers.names[i].clone());
            let rings = plane
                .as_deref()
                .and_then(|p| planes.get(p))
                .map(Vec::as_slice)
                .unwrap_or_default();
            work = work.saturating_add(rings.iter().map(|r| r.len()).sum::<usize>());
            if work > 4_000_000 {
                return Err("The plane review exceeds four million edges. Split the route or simplify its fill.".into());
            }
            let gaps = gaps(&section, rings)?;
            let all_match = actual.is_some()
                && reference
                    .above
                    .iter()
                    .chain(&reference.below)
                    .all(|p| p.net == return_net);
            let z_ohm = if !gaps.is_empty() || !all_match {
                Err(format!(
                    "No continuous {return_net} reference on the required faces"
                ))
            } else {
                reference.impedance.clone()
            };
            if let Some(p) = actual
                && gaps.is_empty()
                && all_match
            {
                // Conservative homogeneous dielectric estimate. Surface
                // microstrip also propagates through the surrounding air.
                let er = reference
                    .above
                    .iter()
                    .chain(&reference.below)
                    .map(|p| p.permittivity)
                    .fold(p.permittivity, f64::max);
                delay += len * er.sqrt() / 299.792458;
            } else {
                known = false
            }
            result.spans.push(Span {
                id: track.uuid.clone(),
                from: track.start,
                to: track.end,
                layer: track.layer.clone(),
                plane,
                gaps,
                z_ohm,
            });
        }
        if result.spans.is_empty() {
            return Err(format!("Route {net} before inspecting it"));
        }
        if ends.values().any(|n| *n > 2) || ends.values().filter(|&&n| n == 1).count() != 2 {
            result.issues.push("Branch, stub or loop. A summed route length cannot establish end-to-end flight time.".into());
            known = false;
        }
        for via in f
            .board
            .vias()
            .iter()
            .filter(|v| v.net.as_deref() == Some(net))
        {
            let layers = f
                .board
                .via_span(via, &layout.layers.names)?
                .into_iter()
                .filter_map(|name| layout.layers.index(&name))
                .collect::<BTreeSet<_>>();
            let (Some(&lo), Some(&hi)) = (layers.first(), layers.last()) else {
                return Err("Missing via layers".into());
            };
            let (height, er) = f.stack.between(lo, hi).ok_or("Missing via span")?;
            let len = (height as f64
                + 0.5
                    * (f.stack.copper_thickness(lo).ok_or("Missing foil")?
                        + f.stack.copper_thickness(hi).ok_or("Missing foil")?)
                        as f64)
                * 1e-6;
            delay += len * er.sqrt() / 299.792458;
            result.length_mm += len;
            if ends.get(&via.at) != Some(&2) {
                known = false;
                result
                    .issues
                    .push(format!("Via {} at {:?} may have a stub", via.uuid, via.at));
            }
            let stitched = f
                .board
                .vias()
                .iter()
                .filter(|v| v.net.as_deref() == Some(return_net))
                .filter_map(|v| {
                    let span = f.board.via_span(v, &layout.layers.names).ok()?;
                    (span.contains(&layout.layers.names[lo])
                        && span.contains(&layout.layers.names[hi]))
                    .then(|| length(delta(via.at, v.at)))
                })
                .min_by(f64::total_cmp);
            if stitched.is_none_or(|d| d > height as f64) {
                result.issues.push(format!(
                    "Layer transition at {:?} nm · return stitching {} · inspect the return detour",
                    via.at,
                    stitched
                        .map(|n| format!("{:.3} mm away", n * 1e-6))
                        .unwrap_or_else(|| "missing".into())
                ));
            }
        }
        result.flight_ns = known.then_some(delay);
        Ok(result)
    };
    let a = for_net(signal)?;
    let pair = if let Some((other, gap)) = partner {
        if other == signal || other == return_net || gap <= 0. || !gap.is_finite() {
            return Err("Give a different mate net and a positive separation".into());
        }
        let second = for_net(other)?;
        let coupled_percent =
            coupling(f, signal, other, gap)?.min(coupling(f, other, signal, gap)?);
        let skew_mm = (a.length_mm - second.length_mm).abs();
        let skew_ps = a
            .flight_ns
            .zip(second.flight_ns)
            .map(|(x, y)| (x - y).abs() * 1000.);
        Some(Pair {
            second,
            coupled_percent,
            skew_mm,
            skew_ps,
        })
    } else {
        None
    };
    Ok((a, pair))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrow_plane_gap_and_return_detour() {
        let section = Section::new([0, 0], [1_000_000, 0]).unwrap();
        let left = [
            [0, -200_000],
            [400_000, -200_000],
            [400_000, 200_000],
            [0, 200_000],
        ];
        let right = [
            [410_000, -200_000],
            [1_000_000, -200_000],
            [1_000_000, 200_000],
            [410_000, 200_000],
        ];
        let bridge = [
            [390_000, 100_000],
            [420_000, 100_000],
            [420_000, 200_000],
            [390_000, 200_000],
        ];
        let gap = gaps(&section, &[&left, &right, &bridge]).unwrap();
        assert_eq!(gap.len(), 1);
        assert_eq!((gap[0].from, gap[0].to), ([400_000, 0], [410_000, 0]));
        let (at, cost) = gap[0].detour.unwrap();
        assert_eq!(at, [405_000, 100_000]);
        assert!((cost - 0.190249843945).abs() < 1e-10);
        assert_eq!(
            merged(vec![(0., 90.), (80., 100.), (80., 85.)], 100.),
            [(0., 100.)]
        );
    }
}
