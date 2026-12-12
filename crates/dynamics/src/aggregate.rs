//! Exact free planar motion of a fixed-joint assembly, with compound disc contact geometry.
//! Units are kg, metres, seconds and radians. Inertia is about each body's centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub id: u64,
    pub kg: f64,
    pub inertia: f64,
    pub radius: f64,
    pub xy: [f64; 2],
    pub angle: f64,
    pub v: [f64; 2],
    pub spin: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid {
    pub kg: f64,
    pub inertia: f64,
    pub xy: [f64; 2],
    pub v: [f64; 2],
    pub spin: f64,
    pub angle: f64,
}
fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: [f64; 2], s: f64) -> [f64; 2] {
    [a[0] * s, a[1] * s]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn perp(a: [f64; 2]) -> [f64; 2] {
    [-a[1], a[0]]
}
fn norm(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}
fn rotate(a: [f64; 2], angle: f64) -> [f64; 2] {
    let (s, c) = angle.sin_cos();
    [c * a[0] - s * a[1], s * a[0] + c * a[1]]
}
/// Residual against the best rigid velocity field at the current tick.
/// Track translation and spin separately so refinement has meaningful units.
pub(crate) fn velocity_error(links: &[Link], r: Rigid) -> [f64; 2] {
    let mut worst = [0_f64; 2];
    for l in links {
        let offset = sub(l.xy, r.xy);
        let predicted = add(r.v, mul(perp(offset), r.spin));
        worst[0] = worst[0].max(norm(sub(l.v, predicted)));
        worst[1] = worst[1].max((l.spin - r.spin).abs());
    }
    worst
}
pub fn project(links: &[Link]) -> Result<Rigid, &'static str> {
    if links.len() < 2 || links.len() > 4096 {
        return Err("assembly size outside supported range");
    }
    let mut ids = std::collections::BTreeSet::new();
    let (mut kg, mut weighted, mut momentum) = (0., [0.; 2], [0.; 2]);
    for l in links {
        if !ids.insert(l.id)
            || ![
                l.kg, l.inertia, l.radius, l.angle, l.spin, l.xy[0], l.xy[1], l.v[0], l.v[1],
            ]
            .iter()
            .all(|x| x.is_finite())
            || l.kg <= 0.
            || l.inertia <= 0.
            || l.radius <= 0.
        {
            return Err("invalid member");
        }
        kg += l.kg;
        weighted = add(weighted, mul(l.xy, l.kg));
        momentum = add(momentum, mul(l.v, l.kg));
    }
    let xy = mul(weighted, 1. / kg);
    let v = mul(momentum, 1. / kg);
    let (mut inertia, mut angular) = (0., 0.);
    for l in links {
        let r = sub(l.xy, xy);
        inertia += l.inertia + l.kg * norm(r).powi(2);
        angular += l.inertia * l.spin + l.kg * cross(r, sub(l.v, v));
    }
    let spin = angular / inertia;
    if ![kg, xy[0], xy[1], v[0], v[1], inertia, spin]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err("projection overflow");
    }
    Ok(Rigid {
        kg,
        inertia,
        xy,
        v,
        spin,
        angle: 0.,
    })
}
pub struct Assembly {
    revision: u64,
    source: Vec<Link>,
    origin: [f64; 2],
    reduced: Option<Rigid>,
    quiet: f64,
}
impl Assembly {
    pub fn new(revision: u64, links: Vec<Link>) -> Result<Self, &'static str> {
        project(&links)?;
        Ok(Self {
            revision,
            source: links,
            origin: [0.; 2],
            reduced: None,
            quiet: 0.,
        })
    }
    pub fn frozen(&self) -> bool {
        self.reduced.is_some()
    }
    pub fn members(&self) -> Vec<Link> {
        let Some(r) = self.reduced else {
            return self.source.clone();
        };
        self.source
            .iter()
            .map(|l| {
                let offset = rotate(sub(l.xy, self.origin), r.angle);
                Link {
                    xy: add(r.xy, offset),
                    v: add(r.v, mul(perp(offset), r.spin)),
                    angle: l.angle + r.angle,
                    spin: r.spin,
                    ..*l
                }
            })
            .collect()
    }
    /// Dwell comes from measured joint velocity. An unlocked joint or incompatible fine
    /// state resets the dwell. No relative motion can be reconstructed from the aggregate.
    pub fn sample(
        &mut self,
        revision: u64,
        dt: f64,
        locked: bool,
        joint_speed: f64,
    ) -> Result<bool, &'static str> {
        if revision != self.revision {
            return Err("source revision changed");
        }
        if !dt.is_finite() || dt <= 0. || !joint_speed.is_finite() {
            return Err("invalid boundary");
        }
        if !locked || joint_speed.abs() > 1e-6 {
            self.thaw();
            return Ok(false);
        }
        if self.frozen() {
            return Ok(true);
        }
        let r = project(&self.source)?;
        if self.source.iter().any(|l| {
            let predicted = add(r.v, mul(perp(sub(l.xy, r.xy)), r.spin));
            norm(sub(l.v, predicted)) > 1e-10 || (l.spin - r.spin).abs() > 1e-10
        }) {
            self.quiet = 0.;
            return Err("relative motion requires detailed state");
        }
        self.quiet += dt;
        if self.quiet >= 0.5 {
            self.origin = r.xy;
            self.reduced = Some(r);
        }
        Ok(self.frozen())
    }
    pub fn advance_free(&mut self, dt: f64) -> Result<(), &'static str> {
        if !dt.is_finite() || dt < 0. {
            return Err("invalid time");
        }
        let Some(mut r) = self.reduced else {
            return Err("detailed source owns this step");
        };
        r.xy = add(r.xy, mul(r.v, dt));
        r.angle += dt * r.spin;
        if !r.xy.iter().all(|x| x.is_finite()) || !r.angle.is_finite() {
            return Err("step overflow");
        }
        self.reduced = Some(r);
        Ok(())
    }
    pub fn contact(&mut self, point: [f64; 2]) -> Option<u64> {
        let touched = self
            .members()
            .iter()
            .find(|l| norm(sub(l.xy, point)) <= l.radius)
            .map(|l| l.id);
        if touched.is_some() {
            self.thaw();
        }
        touched
    }
    pub(crate) fn require_revision(&self, revision: u64) -> Result<(), &'static str> {
        if revision != self.revision {
            return Err("source revision changed, restart required");
        }
        Ok(())
    }
    pub(crate) fn dwell(&self) -> f64 {
        self.quiet
    }

    /// Accept only measurements from the detailed solver. Discrete constraint
    /// stabilization permits a small radial residual at a step boundary.
    pub(crate) fn measured(
        &mut self,
        links: [Link; 2],
        dt: f64,
        locked: bool,
    ) -> Result<bool, &'static str> {
        let r = project(&links)?;
        let rate = links[1].spin - links[0].spin;
        let [speed, spin] = velocity_error(&links, r);
        let moving = speed > 0.005 || spin > 0.005;
        self.source = links.to_vec();
        if !locked || rate.abs() > 1e-6 || moving {
            self.quiet = 0.;
            return Ok(false);
        }
        self.quiet += dt;
        if self.quiet >= 0.5 {
            self.origin = r.xy;
            self.reduced = Some(r);
        }
        Ok(self.frozen())
    }
    pub(crate) fn thaw(&mut self) {
        if self.frozen() {
            self.source = self.members();
            self.reduced = None;
        }
        self.quiet = 0.;
    }
}
pub fn fixture() -> Assembly {
    Assembly::new(
        1,
        [-1., 1.]
            .into_iter()
            .enumerate()
            .map(|(i, x)| Link {
                id: i as u64 + 1,
                kg: 2.,
                inertia: 0.5,
                radius: 0.5,
                xy: [x, 0.],
                angle: 0.,
                v: [1., x],
                spin: 1.,
            })
            .collect(),
    )
    .unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compound_preserves_two_momenta_and_thaws_on_real_contact() {
        let mut a = fixture();
        let before = project(&a.members()).unwrap();
        assert_eq!(before.inertia, 5.);
        assert!(!a.sample(1, 0.25, true, 0.).unwrap());
        assert!(a.sample(1, 0.25, true, 0.).unwrap());
        a.advance_free(0.25).unwrap();
        assert_eq!(a.contact([100., 100.]), None);
        assert!(a.frozen());
        let p = a.members()[0].xy;
        assert_eq!(a.contact(p), Some(1));
        assert!(!a.frozen());
        let after = project(&a.members()).unwrap();
        assert_eq!(before.kg, after.kg);
        assert!((after.spin * after.inertia - before.spin * before.inertia).abs() < 1e-12);
        assert!(norm(sub(before.v, after.v)) < 1e-12);
        assert!(a.sample(2, 0.5, true, 0.).is_err());
    }
}
