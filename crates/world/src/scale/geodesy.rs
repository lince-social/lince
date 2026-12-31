use super::frame::{DQuat, Rel};
use crate::math::DVec3 as V;

#[derive(Clone, Copy)]
pub struct Ellipsoid(pub V);

impl Ellipsoid {
    pub fn site(self, [lat, lon, height]: [f64; 3]) -> Rel {
        let (s, c) = lat.to_radians().sin_cos();
        let (u, v) = lon.to_radians().sin_cos();
        let normal = V::new(c * u, s, c * v);
        let east = V::new(v, 0., -u);
        let point = self.0.mul_elem(normal);
        Rel {
            trans: self.0.mul_elem(point) / point.length() + normal * height,
            rot: DQuat::from_basis(east, normal, east.cross(normal)),
            scale: 1.,
        }
    }

    pub fn geographic(self, p: V) -> [f64; 3] {
        let r = self.0;
        let lon = p.x.atan2(p.z);
        let rho = p.x.hypot(p.z);
        let e = 1. - (r.y / r.x).powi(2);
        let mut lat = p.y.atan2(rho * (1. - e));
        for _ in 0..4 {
            let s = lat.sin();
            lat = (p.y + e * r.x * s / (1. - e * s * s).sqrt()).atan2(rho);
        }
        let (s, c) = lat.sin_cos();
        [
            lat.to_degrees(),
            lon.to_degrees(),
            rho * c + p.y * s - r.x * (1. - e * s * s).sqrt(),
        ]
    }

    pub fn gravity(self, p: V) -> V {
        -p.normalize_or_zero()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn site_roundtrips_across_dateline_and_poles() {
        for b in [
            Ellipsoid(V::new(6378137., 6356752.314245, 6378137.)),
            Ellipsoid(V::new(500., 500., 500.)),
        ] {
            for lat in [-90., -30.04, 0., 51.1789, 89.999999, 90.] {
                for lon in [-180., -1.8262, 0., 179.99999] {
                    for h in [-10., 0., 1.68, 100000.] {
                        let p = b.site([lat, lon, h]).trans;
                        assert!((b.site(b.geographic(p)).trans - p).length() < 1e-6);
                        assert!((b.gravity(p).dot(p) + p.length()).abs() < 1e-6);
                    }
                }
            }
        }
    }
}
