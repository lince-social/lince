//! Conservative cube coverage. A lat/lon box lies inside a cap of radius Δlat/2 + Δlon/2.
//! Normalising a cube-face vector has derivative norm ≤1, bounding a cell by its half-diagonal.
use crate::Bounds;
use serde::Serialize;
use std::collections::BTreeMap;
#[derive(Serialize)]
pub struct Cover {
    pub level: u8,
    pub ranges: Vec<[u64; 2]>,
    pub area_km2: f64,
}
pub fn cover(b: Bounds, level: u8) -> Result<Cover, String> {
    let level = level.min(12);
    let r = std::f64::consts::PI / 180.;
    let width = if b.east >= b.west {
        b.east - b.west
    } else {
        360. + b.east - b.west
    };
    let mid = (b.north + b.south) * r / 2.;
    let lon = (b.west + width / 2.) * r;
    let centre = [mid.cos() * lon.cos(), mid.cos() * lon.sin(), mid.sin()];
    let cone = ((b.north - b.south + width) * r / 2.).min(std::f64::consts::PI);
    let mut ids = Vec::new();
    for face in 0..6u64 {
        let mut todo = vec![(0u8, 0., 0., 1., 0u64)];
        while let Some((depth, x, y, half, morton)) = todo.pop() {
            let p = match face {
                0 => [1., x, y],
                1 => [-1., x, y],
                2 => [x, 1., y],
                3 => [x, -1., y],
                4 => [x, y, 1.],
                _ => [x, y, -1.],
            };
            let l = (1f64 + x * x + y * y).sqrt();
            let cos = (0..3)
                .map(|i| centre[i] * p[i] / l)
                .sum::<f64>()
                .clamp(-1., 1.);
            let angle = cos.acos();
            let radius = half * 2f64.sqrt();
            if angle > cone + radius + 1e-12 {
                continue;
            }
            let base = (face << 56) | (morton << (2 * (level - depth)));
            let last = base + ((1u64 << (2 * (level - depth))) - 1);
            if depth == level || angle + radius <= cone {
                ids.push([base, last]);
                if ids.len() > 131072 {
                    return Err("Region cover exceeds its range budget".into());
                }
                continue;
            }
            let h = half * 0.5;
            for i in (0..4).rev() {
                todo.push((
                    depth + 1,
                    x + if i & 1 == 0 { -h } else { h },
                    y + if i & 2 == 0 { -h } else { h },
                    h,
                    (morton << 2) | i,
                ));
            }
        }
    }
    let mut ranges: Vec<[u64; 2]> = Vec::new();
    for i in ids {
        if let Some(last) = ranges.last_mut() {
            if last[1] + 1 == i[0] {
                last[1] = i[1];
                continue;
            }
        }
        ranges.push(i)
    }
    let area = 6371.0088f64.powi(2)
        * (b.north.to_radians().sin() - b.south.to_radians().sin())
        * width
        * r;
    Ok(Cover {
        level,
        ranges,
        area_km2: area,
    })
}
pub fn cost_card(manifest: &crate::pack::Manifest) -> String {
    let Ok(c) = cover(manifest.coverage, manifest.max_zoom) else {
        return "Region cost unavailable".into();
    };
    let mut levels = BTreeMap::<u8, u64>::new();
    for f in &manifest.files {
        if let Some(z) = f.path.split('/').next().and_then(|s| s.parse::<u8>().ok()) {
            *levels.entry(z).or_default() += f.bytes
        }
    }
    (manifest.min_zoom..=manifest.max_zoom)
        .map(|z| {
            let b = levels.get(&z).copied().unwrap_or(0);
            format!(
                "z{z}: {b} bytes, {}",
                if c.area_km2 > 0. {
                    format!("{:.1} B/km²", b as f64 / c.area_km2)
                } else {
                    "point selection".into()
                }
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dateline_area_and_sorted_ranges() {
        let c = cover(
            Bounds {
                west: 179.,
                east: -179.,
                south: -1.,
                north: 1.,
            },
            8,
        )
        .unwrap();
        assert!((c.area_km2 - 49454.).abs() < 50.);
        assert!(c.ranges.windows(2).all(|p| p[0][1] + 1 < p[1][0]));
    }
}
