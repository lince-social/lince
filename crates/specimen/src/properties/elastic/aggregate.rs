use super::{Components, M, Stiffness, compliance, jet::Jet};
use crate::Result;

#[derive(Clone, Copy, Debug, Default)]
pub struct Moduli {
    pub bulk_pa: f64,
    pub shear_pa: f64,
    pub young_pa: f64,
    pub poisson: f64,
}
impl Moduli {
    fn new(k: Jet, g: Jet, derivative: bool) -> Result<Self> {
        let trace = k * 3. + g;
        let e = (k / trace) * g * 9.;
        let nu = (k * 3. - g * 2.) / (trace * 2.);
        let pick = |x: Jet| if derivative { x.d } else { x.v };
        let out = Self {
            bulk_pa: pick(k),
            shear_pa: pick(g),
            young_pa: pick(e),
            poisson: pick(nu),
        };
        if ![out.bulk_pa, out.shear_pa, out.young_pa, out.poisson]
            .iter()
            .all(|x| x.is_finite())
        {
            return Err("elastic modulus outside numerical range".into());
        }
        Ok(out)
    }
    fn accumulate(&mut self, m: Self) {
        self.bulk_pa = self.bulk_pa.hypot(m.bulk_pa);
        self.shear_pa = self.shear_pa.hypot(m.shear_pa);
        self.young_pa = self.young_pa.hypot(m.young_pa);
        self.poisson = self.poisson.hypot(m.poisson);
    }
}

/// Macroscopically isotropic aggregate of randomly oriented grains. The HS
/// bounds delimit bulk and shear separately; Poisson and Young here are the
/// isotropic conversions for each bound's K,G pair (K is exact for cubic grains).
#[derive(Clone, Debug, Default)]
pub struct Aggregate {
    pub voigt: Moduli,
    pub reuss: Moduli,
    pub hill: Moduli,
    pub hashin_shtrikman: Option<[Moduli; 2]>,
    pub self_consistent: Option<Moduli>,
}

// Projection onto hydrostatic and deviatoric Kelvin subspaces.
fn project(m: M) -> (f64, f64) {
    let hydro = m.fixed_view::<3, 3>(0, 0).sum() / 3.;
    (hydro, m.trace() - hydro)
}

fn hs_shear(k: Jet, a: Jet, b: Jet, reference: Jet) -> Jet {
    let z = reference * ((k * 9. + reference * 8.) / (k + reference * 2.)) * (1. / 6.);
    let one = Jet::new(1., 0.);
    // Harmonic mean of the two shear eigenmodes shifted by comparison medium z.
    let denom = (one / (a + z)) * 0.4 + (one / (b + z)) * 0.6;
    one / denom - z
}

// Unique positive root of the Hershey–Kröner cubic. Scale to avoid cubing
// quantities in Pa. The tangent follows by implicit differentiation.
fn self_consistent(k: Jet, a: Jet, b: Jet) -> Result<Jet> {
    let scale = k.v.max(a.v).max(b.v);
    let k = k * (1. / scale);
    let a = a * (1. / scale);
    let b = b * (1. / scale);
    let coef2 = (k * 9. + a * 4.) * (1. / 8.);
    let coef1 = b * (k + a * 4.) * (-3. / 8.);
    let coef0 = k * a * b * (-6. / 8.);
    let t = coef2.v / 3.;
    let p = coef1.v - 3. * t * t;
    let q = 2. * t.powi(3) - coef1.v * t + coef0.v;
    let disc = (q / 2.).powi(2) + (p / 3.).powi(3);
    let g = if disc <= 0. {
        let mag = (-p / 3.).sqrt();
        let angle = (-q / (2. * mag.powi(3))).clamp(-1., 1.).acos() / 3.;
        2. * mag * angle.cos() - t
    } else {
        let u = (-q / 2. - disc.sqrt().copysign(q)).cbrt();
        u - p / (3. * u) - t
    };
    if !g.is_finite() || g <= 0. || g < a.v.min(b.v) * (1. - 1e-8) || g > a.v.max(b.v) * (1. + 1e-8)
    {
        return Err("self-consistent shear root outside stable range".into());
    }
    let dg = -(coef2.d * g * g + coef1.d * g + coef0.d) / (3. * g * g + 2. * coef2.v * g + coef1.v);
    Ok(Jet::new(g * scale, dg * scale))
}

impl Stiffness {
    fn aggregate(&self, mode: Option<&Components>, derivative: bool) -> Result<Aggregate> {
        let c = self.value.kelvin;
        let s = compliance(c)?;
        let dc = mode.map_or_else(M::zeros, |m| m.kelvin);
        let ds = -s * dc * s;
        let (cp, cd) = project(c);
        let (sp, sd) = project(s);
        let (dcp, dcd) = project(dc);
        let (dsp, dsd) = project(ds);
        if [cp, cd, sp, sd].iter().any(|v| !v.is_finite() || *v <= 0.) {
            return Err("invalid volumetric or shear projection".into());
        }
        let kv = Jet::new(cp, dcp) * (1. / 3.);
        let gv = Jet::new(cd, dcd) * 0.1;
        let kr = Jet::new(1. / 3., 0.) / Jet::new(sp, dsp);
        let gr = Jet::new(2.5, 0.) / Jet::new(sd, dsd);
        let mut out = Aggregate {
            voigt: Moduli::new(kv, gv, derivative)?,
            reuss: Moduli::new(kr, gr, derivative)?,
            hill: Moduli::new((kv + kr) * 0.5, (gv + gr) * 0.5, derivative)?,
            hashin_shtrikman: None,
            self_consistent: None,
        };
        if let Some(constants) = self.value.cubic {
            let deltas = mode.and_then(|d| d.cubic).unwrap_or_default();
            let [k, a, b] = std::array::from_fn(|i| Jet::new(constants[i], deltas[i]));
            let (lo, hi) = if a.v <= b.v { (a, b) } else { (b, a) };
            out.hashin_shtrikman = Some([
                Moduli::new(k, hs_shear(k, a, b, lo), derivative)?,
                Moduli::new(k, hs_shear(k, a, b, hi), derivative)?,
            ]);
            out.self_consistent = Some(Moduli::new(k, self_consistent(k, a, b)?, derivative)?);
        }
        Ok(out)
    }

    pub fn random_aggregate(&self) -> Result<Aggregate> {
        self.aggregate(None, false)
    }

    /// First-order standard uncertainties of every returned modulus under
    /// the input covariance. Unspecified covariance produces an absent report.
    pub fn random_aggregate_std(&self) -> Result<Option<Aggregate>> {
        let Some(modes) = &self.modes else {
            return Ok(None);
        };
        let mut std = self.aggregate(None, true)?;
        for mode in modes {
            let slope = self.aggregate(Some(mode), true)?;
            std.voigt.accumulate(slope.voigt);
            std.reuss.accumulate(slope.reuss);
            std.hill.accumulate(slope.hill);
            if let (Some(out), Some(values)) = (&mut std.hashin_shtrikman, slope.hashin_shtrikman) {
                for (i, d) in out.iter_mut().zip(values) {
                    i.accumulate(d);
                }
            }
            if let (Some(out), Some(d)) = (&mut std.self_consistent, slope.self_consistent) {
                out.accumulate(d);
            }
        }
        Ok(Some(std))
    }
}
