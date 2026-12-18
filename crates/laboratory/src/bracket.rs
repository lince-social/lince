//! Bounded B10 bracket. Dimensions are in mm. The exact profile is a rounded
//! rectangle minus a circular through-bore. A top pocket can leave a shell
//! and a linear scale along Z produces a two-section homothetic loft.
pub mod exchange;
pub mod history;
pub mod kernels;
pub mod solids;
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};
pub const METHOD: &str = "cad.bracket/1";
pub const TOL_MM: f64 = 1e-5;
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    pub width: f64,
    pub depth: f64,
    pub height: f64,
    pub bore: f64,
    pub fillet: f64,
    pub shell: f64,
    pub top_scale: f64,
}
impl Sketch {
    pub fn validate(self) -> Result<(), String> {
        let dims = [
            self.width,
            self.depth,
            self.height,
            self.bore,
            self.fillet,
            self.shell,
            self.top_scale,
        ];
        if dims.iter().any(|v| !v.is_finite() || v.abs() > 1e5) {
            return Err("nonfinite or oversized dimension".into());
        }
        let min = 10. * TOL_MM;
        let side = self.width.min(self.depth);
        if self.height < min
            || self.bore < min
            || self.bore + 2. * min >= side
            || self.fillet < 0.
            || self.fillet * 2. > side
            || self.shell < 0.
            || self.top_scale < 0.1
            || self.top_scale > 10.
        {
            return Err(format!(
                "feature invalid at absolute tolerance {TOL_MM} mm (minimum {min} mm)"
            ));
        }
        if [self.fillet, self.shell].iter().any(|&v| v > 0. && v < min)
            || self.shell > 0.
                && (self.shell + min >= self.height || 2. * self.shell + self.bore + min >= side)
        {
            return Err(format!(
                "fillet or shell would collapse at {TOL_MM} mm tolerance"
            ));
        }
        Ok(())
    }
    fn area(self, inset: f64) -> f64 {
        let r = (self.fillet - inset).max(0.);
        (self.width - 2. * inset) * (self.depth - 2. * inset) - (4. - PI) * r * r
    }
    fn scale(self, z: f64) -> f64 {
        1. + (self.top_scale - 1.) * z / self.height
    }
    /// The bracket's exact volume in mm³, from its closed form alone: no mesh, no worker. The
    /// independent reference a part migrated from this bracket is checked against.
    pub fn volume_mm3(self) -> Result<f64, String> {
        self.validate()?;
        Ok(self.properties().0)
    }
    pub fn section_area(self, z: f64) -> Result<f64, String> {
        self.validate()?;
        if !(0.0..=self.height).contains(&z) {
            return Err("section outside extrusion".into());
        }
        let cut = if self.shell > 0. && z > self.shell {
            self.area(self.shell)
        } else {
            PI * (self.bore * 0.5).powi(2)
        };
        Ok((self.area(0.) - cut) * self.scale(z).powi(2))
    }
    /// Uniform density means centroid z is the first volume moment divided by volume.
    fn properties(self) -> (f64, f64) {
        let q = (self.top_scale - 1.) / self.height;
        let vol = |z: f64| z + q * z * z + q * q * z.powi(3) / 3.;
        let moment = |z: f64| z * z / 2. + 2. * q * z.powi(3) / 3. + q * q * z.powi(4) / 4.;
        let floor = self.area(0.) - PI * (self.bore * 0.5).powi(2);
        let pocket = if self.shell > 0. {
            self.area(self.shell) - PI * (self.bore * 0.5).powi(2)
        } else {
            0.
        };
        let v = floor * vol(self.height) - pocket * (vol(self.height) - vol(self.shell));
        let m = floor * moment(self.height) - pocket * (moment(self.height) - moment(self.shell));
        (v, m / v)
    }
    fn radius(self, angle: f64, inset: f64) -> f64 {
        let (sin, cos) = angle.sin_cos();
        let (x, y) = (cos.abs(), sin.abs());
        let (w, d) = (self.width * 0.5 - inset, self.depth * 0.5 - inset);
        let edge = (w / x).min(d / y);
        let r = (self.fillet - inset).max(0.);
        if r == 0. || edge * x <= w - r || edge * y <= d - r {
            return edge;
        }
        let (cx, cy) = (w - r, d - r);
        let dot = cx * x + cy * y;
        dot + (r * r - (cx * y - cy * x).powi(2)).max(0.).sqrt()
    }
}
#[derive(Serialize, Deserialize)]
pub struct Solid {
    pub sketch: Sketch,
    pub xyz: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub face: Vec<u8>,
    pub exact_mm3: f64,
    pub mesh_mm3: f64,
    pub centroid_z: f64,
}
impl Solid {
    fn ring(&mut self, z: f64, inset: Option<f64>, angles: &[f64]) -> u32 {
        let start = self.xyz.len() as u32;
        for &a in angles {
            let r = inset
                .map(|i| self.sketch.radius(a, i))
                .unwrap_or(self.sketch.bore * 0.5)
                * self.sketch.scale(z);
            self.xyz.push([r * a.cos(), r * a.sin(), z]);
        }
        start
    }
    fn strip(&mut self, n: u32, a: u32, b: u32, face: u8, flip: bool) {
        for i in 0..n {
            let j = (i + 1) % n;
            for mut t in [[a + i, a + j, b + j], [a + i, b + j, b + i]] {
                if flip {
                    t.swap(1, 2)
                }
                self.triangles.push(t);
                self.face.push(face);
            }
        }
    }
    pub fn build(s: Sketch) -> Result<Self, String> {
        Self::generate(s, |_, _| {})
    }
    fn generate(
        s: Sketch,
        mut emit: impl FnMut(history::Patch, std::ops::Range<usize>),
    ) -> Result<Self, String> {
        use history::Patch;
        let mut strip = |solid: &mut Self, n, a, b, patch: Patch, flip| {
            let start = solid.triangles.len();
            solid.strip(n, a, b, patch as u8, flip);
            emit(patch, start..solid.triangles.len());
        };
        s.validate()?;
        let (v, cz) = s.properties();
        let mut out = Self {
            sketch: s,
            xyz: vec![],
            triangles: vec![],
            face: vec![],
            exact_mm3: v,
            mesh_mm3: 0.,
            centroid_z: cz,
        };
        let mut angles: Vec<f64> = (0..128).map(|i| TAU * i as f64 / 128.).collect();
        // Include exact tangent and sharp corner directions at both profiles.
        for inset in [0., s.shell] {
            let (w, h, r) = (
                s.width / 2. - inset,
                s.depth / 2. - inset,
                (s.fillet - inset).max(0.),
            );
            for a in [h.atan2(w - r), (h - r).atan2(w)] {
                angles.extend([a, PI - a, PI + a, TAU - a]);
            }
        }
        angles.sort_by(f64::total_cmp);
        angles.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        if angles.last().is_some_and(|a| TAU - a < 1e-12) {
            angles.pop();
        }
        let n = angles.len() as u32;
        let lo = out.ring(0., Some(0.), &angles);
        let hi = out.ring(s.height, Some(0.), &angles);
        let bore = out.ring(0., None, &angles);
        strip(&mut out, n, lo, hi, Patch::Outer, false);
        strip(&mut out, n, bore, lo, Patch::Base, false);
        let inner_top = if s.shell == 0. {
            let top = out.ring(s.height, None, &angles);
            strip(&mut out, n, bore, top, Patch::Bore, true);
            top
        } else {
            let lip = out.ring(s.shell, None, &angles);
            let floor = out.ring(s.shell, Some(s.shell), &angles);
            let top = out.ring(s.height, Some(s.shell), &angles);
            strip(&mut out, n, bore, lip, Patch::Bore, true);
            strip(&mut out, n, floor, lip, Patch::Ledge, false);
            strip(&mut out, n, floor, top, Patch::Wall, true);
            top
        };
        strip(&mut out, n, hi, inner_top, Patch::Top, false);
        for &[a, b, c] in &out.triangles {
            let [x, y, z] = out.xyz[a as usize];
            let [u, v, w] = out.xyz[b as usize];
            let [i, j, k] = out.xyz[c as usize];
            out.mesh_mm3 += (x * (v * k - w * j) + y * (w * i - u * k) + z * (u * j - v * i)) / 6.;
        }
        Ok(out)
    }
}
pub fn method(input: &[u8], _: &[u8]) -> Result<Vec<u8>, String> {
    if input.len() > 4096 {
        return Err("oversized sketch".into());
    }
    let s: Sketch = serde_json::from_slice(input).map_err(|e| e.to_string())?;
    serde_json::to_vec(&Solid::build(s)?).map_err(|e| e.to_string())
}
