//! Weighted point registration in local double-precision frames. Target units
//! are metres. Each isotropic sigma is a measured one-axis standard deviation.
use nalgebra::{Matrix3, SMatrix, Vector3};
pub type Point = Vector3<f64>;
pub type Covariance = SMatrix<f64, 7, 7>;

#[derive(Clone, Copy, Debug)]
pub struct Control {
    pub local: Point,
    pub target_m: Point,
    pub sigma_m: f64,
}
#[derive(Clone, Copy, Debug)]
pub enum Scale {
    Known(f64),
    Estimate,
}

#[derive(Debug)]
pub struct Fit {
    pub rotation: Matrix3<f64>,
    pub scale: f64,
    pub centre: Point,
    pub target_centre_m: Point,
    /// Translation, infinitesimal rotation and log-scale in target axes.
    pub covariance: Covariance,
}

impl Fit {
    pub fn apply(&self, p: Point) -> Point {
        self.target_centre_m + self.rotation * (p - self.centre) * self.scale
    }
    pub fn position_covariance(&self, p: Point) -> Matrix3<f64> {
        let j = jacobian(self.rotation * (p - self.centre) * self.scale);
        j * self.covariance * j.transpose()
    }
}

fn jacobian(v: Point) -> SMatrix<f64, 3, 7> {
    let mut j = SMatrix::<f64, 3, 7>::zeros();
    j.fixed_view_mut::<3, 3>(0, 0)
        .copy_from(&Matrix3::identity());
    j.fixed_view_mut::<3, 3>(0, 3)
        .copy_from(&Matrix3::new(0., v.z, -v.y, -v.z, 0., v.x, v.y, -v.x, 0.));
    j.set_column(6, &v);
    j
}

pub fn fit(controls: &[Control], scale: Scale) -> Result<Fit, &'static str> {
    if controls.len() < 3 || controls.len() > 1024 {
        return Err("need 3 to 1024 controls");
    }
    let mut total = 0.;
    let mut centre = Point::zeros();
    let mut target = Point::zeros();
    for c in controls {
        if !c
            .local
            .iter()
            .chain(c.target_m.iter())
            .all(|v| v.is_finite())
            || !c.sigma_m.is_finite()
            || c.sigma_m <= 0.
        {
            return Err("invalid control or uncertainty");
        }
        let w = 1. / c.sigma_m.powi(2);
        total += w;
        centre += (c.local - centre) * (w / total);
        target += (c.target_m - target) * (w / total);
    }
    let mut cross = Matrix3::zeros();
    let mut norm = 0.;
    for c in controls {
        let a = c.local - centre;
        let b = c.target_m - target;
        let w = 1. / c.sigma_m.powi(2);
        cross += b * a.transpose() * w;
        norm += a.norm_squared() * w;
    }
    if !norm.is_finite() || !cross.iter().all(|v| v.is_finite()) {
        return Err("control range exceeds precision");
    }
    if norm == 0. {
        return Err("coincident controls leave rotation and unconstrained scale undetermined");
    }
    let svd = cross.svd(true, true);
    if svd.singular_values[1] <= svd.singular_values[0] * 1e-12 {
        return Err("collinear controls leave rotation about the baseline undetermined");
    }
    let (u, vt) = (svd.u.unwrap(), svd.v_t.unwrap());
    let mut sign = Matrix3::identity();
    sign[(2, 2)] = (u * vt).determinant().signum();
    let rotation = u * sign * vt;
    let s = match scale {
        Scale::Known(k) => k,
        Scale::Estimate => (rotation.transpose() * cross).trace() / norm,
    };
    if !s.is_finite() || s <= 0. {
        return Err("missing or invalid physical scale");
    }
    let mut normal = Covariance::zeros();
    for c in controls {
        let j = jacobian(rotation * (c.local - centre) * s);
        normal += j.transpose() * j / c.sigma_m.powi(2);
    }
    let covariance = match scale {
        Scale::Estimate => normal
            .try_inverse()
            .ok_or("degenerate similarity covariance")?,
        Scale::Known(_) => {
            let fixed = normal
                .fixed_view::<6, 6>(0, 0)
                .into_owned()
                .try_inverse()
                .ok_or("degenerate rigid covariance")?;
            let mut m = Covariance::zeros();
            m.fixed_view_mut::<6, 6>(0, 0).copy_from(&fixed);
            m
        }
    };
    if !covariance.iter().all(|x| x.is_finite()) {
        return Err("unbounded registration uncertainty");
    }
    Ok(Fit {
        rotation,
        scale: s,
        centre,
        target_centre_m: target,
        covariance,
    })
}

pub struct Report {
    pub estimate: Fit,
    pub fit_residual_m: Vec<f64>,
    pub withheld_residual_m: Vec<f64>,
    /// A withheld point can leave the reduced fit underdetermined.
    pub leave_one_out_m: Vec<Result<f64, &'static str>>,
}
pub fn register(
    controls: &[Control],
    checks: &[Control],
    scale: Scale,
) -> Result<Report, &'static str> {
    let estimate = fit(controls, scale)?;
    let residual = |c: &Control| (estimate.apply(c.local) - c.target_m).norm();
    let fit_residual_m = controls.iter().map(residual).collect();
    let withheld_residual_m: Vec<_> = checks.iter().map(residual).collect();
    if !withheld_residual_m.iter().all(|r| r.is_finite()) {
        return Err("invalid withheld point");
    }
    let mut reduced = controls.to_vec();
    let mut leave_one_out_m = Vec::with_capacity(controls.len());
    for (i, c) in controls.iter().enumerate() {
        reduced.swap_remove(i);
        leave_one_out_m.push(fit(&reduced, scale).map(|f| (f.apply(c.local) - c.target_m).norm()));
        reduced.push(*c);
        let last = reduced.len() - 1;
        reduced.swap(i, last);
    }
    Ok(Report {
        estimate,
        fit_residual_m,
        withheld_residual_m,
        leave_one_out_m,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measured_axes_scale_and_independent_check() {
        let points = [
            Point::zeros(),
            Point::x(),
            Point::y(),
            Point::z(),
            Point::new(1., 2., 3.),
        ];
        let controls = points.map(|p| Control {
            local: p,
            target_m: Point::new(3. - 2. * p.y, 5. + 2. * p.x, 7. + 2. * p.z),
            sigma_m: 0.01,
        });
        let report = register(&controls[..4], &controls[4..], Scale::Estimate).unwrap();
        assert!((report.estimate.scale - 2.).abs() < 1e-10);
        assert!(report.withheld_residual_m[0] < 1e-10);
        assert!(report.leave_one_out_m.iter().all(|x| x.unwrap() < 1e-10));
        assert!(
            report.estimate.position_covariance(points[4]).trace()
                > report
                    .estimate
                    .position_covariance(report.estimate.centre)
                    .trace()
        );
        let line = [0., 1., 2.].map(|x| Control {
            local: Point::x() * x,
            target_m: Point::y() * x,
            sigma_m: 1.,
        });
        assert!(fit(&line, Scale::Known(1.)).is_err());
    }
}
