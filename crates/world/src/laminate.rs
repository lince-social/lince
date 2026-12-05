//! A finite planar repeated ply stack, dimensions in millimetres.
//! Rotation is the in-plane fibre direction. All plies share one trimmed footprint.
#[derive(Clone, Debug)]
pub struct Ply {
    pub key: String,
    pub material: String,
    pub thickness_mm: f64,
    pub angle_deg: f64,
}
#[derive(Clone, Debug)]
pub struct Layer<'a> {
    pub repeat: u16,
    pub source: &'a Ply,
    pub corners: [[f64; 3]; 8],
    pub fibre: [f64; 3],
}
pub fn generate(size: [f64; 2], repeats: u16, pattern: &[Ply]) -> Result<Vec<Layer<'_>>, String> {
    use std::collections::BTreeSet;
    if repeats == 0
        || pattern.is_empty()
        || pattern.len() > 4096 / usize::from(repeats)
        || !size.iter().all(|v| v.is_finite() && *v > 0.)
    {
        return Err("expected positive trimmed dimensions and 1–4096 plies".into());
    }
    let mut keys = BTreeSet::new();
    for ply in pattern {
        if ply.key.trim().is_empty()
            || !keys.insert(&ply.key)
            || ply.material.trim().is_empty()
            || !ply.thickness_mm.is_finite()
            || ply.thickness_mm <= 0.
            || !ply.angle_deg.is_finite()
        {
            return Err(
                "each ply needs a unique key, material, positive thickness and finite orientation"
                    .into(),
            );
        }
    }
    let mut layers = Vec::new();
    let mut z = 0.;
    for repeat in 0..repeats {
        for p in pattern {
            let next = z + p.thickness_mm;
            if !next.is_finite() || next <= z {
                return Err("unrepresentable cumulative thickness".into());
            }
            let (s, c) = p.angle_deg.rem_euclid(360.).to_radians().sin_cos();
            let footprint = [[0., 0.], [size[0], 0.], size, [0., size[1]]];
            let corners = std::array::from_fn(|i| {
                [
                    footprint[i % 4][0],
                    footprint[i % 4][1],
                    if i < 4 { z } else { next },
                ]
            });
            layers.push(Layer {
                repeat,
                source: p,
                corners,
                fibre: [c, s, 0.],
            });
            z = next;
        }
    }
    Ok(layers)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_geometry_preserves_ply_identity() {
        let mut p = Ply {
            key: "skin".into(),
            material: "mat-A".into(),
            thickness_mm: 0.25,
            angle_deg: 90.,
        };
        for h in [0.25, 0.5] {
            p.thickness_mm = h;
            let layers = generate([30., 80.], 3, std::slice::from_ref(&p)).unwrap();
            assert_eq!(layers[2].corners[6], [30., 80., 3. * h]);
            assert_eq!(layers[2].repeat, 2);
            assert_eq!(layers[2].source.material, "mat-A");
            assert!((layers[0].fibre[1] - 1.).abs() < 1e-12);
        }
    }
}
