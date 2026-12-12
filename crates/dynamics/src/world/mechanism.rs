//! Free, planar, two-member mechanism at the world's 120 Hz tick.
//! Keep a continuously stepped detailed reference separate from the active representation.
use crate::aggregate::{self, Assembly, Link, project};
use crate::rapier::{
    dynamics::{
        FixedJointBuilder, IntegrationParameters, MassProperties, RevoluteJointBuilder,
        RigidBodyBuilder, RigidBodyHandle,
    },
    geometry::ColliderBuilder,
    math::{Real, Vector},
    pipeline::PhysicsWorld,
};

const STEP: f64 = 1. / 120.;
fn xy([x, y]: [f64; 2]) -> Vector {
    Vector::new(x as Real, y as Real, 0.)
}
fn spin(rate: f64) -> Vector {
    Vector::new(0., 0., rate as Real)
}
fn planar(v: Vector) -> [f64; 2] {
    [v.x.into(), v.y.into()]
}
fn scene() -> PhysicsWorld {
    PhysicsWorld {
        gravity: Vector::ZERO,
        integration_parameters: IntegrationParameters {
            dt: STEP as Real,
            num_solver_iterations: 16,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn body(world: &mut PhysicsWorld, l: Link) -> RigidBodyHandle {
    world.bodies.insert(
        RigidBodyBuilder::dynamic()
            .translation(xy(l.xy))
            .rotation(spin(l.angle))
            .linvel(xy(l.v))
            .angvel(spin(l.spin))
            .additional_mass_properties(MassProperties::new(
                Vector::ZERO,
                l.kg as Real,
                Vector::splat(l.inertia as Real),
            ))
            .can_sleep(false)
            .build(),
    )
}
fn obstacle(world: &mut PhysicsWorld, p: [f64; 2]) {
    world
        .colliders
        .insert(ColliderBuilder::ball(0.1).translation(xy(p)).build());
}

struct Pair {
    world: PhysicsWorld,
    handles: [RigidBodyHandle; 2],
    links: [Link; 2],
}

impl Pair {
    fn new(links: [Link; 2], locked: bool) -> Self {
        let mut world = scene();
        let handles = links.map(|l| {
            let handle = body(&mut world, l);
            world.colliders.insert_with_parent(
                ColliderBuilder::ball(l.radius as Real).density(0.).build(),
                handle,
                &mut world.bodies,
            );
            handle
        });
        let [a, b] = handles;
        let joint: crate::rapier::dynamics::GenericJoint = if locked {
            FixedJointBuilder::new()
                .local_anchor1(Vector::X)
                .local_anchor2(-Vector::X)
                .contacts_enabled(false)
                .build()
                .into()
        } else {
            RevoluteJointBuilder::new(Vector::Z)
                .local_anchor1(Vector::X)
                .local_anchor2(-Vector::X)
                .contacts_enabled(false)
                .build()
                .into()
        };
        world.impulse_joints.insert(a, b, joint, true);
        Self {
            world,
            handles,
            links,
        }
    }

    fn step(&mut self, probe: Option<[f64; 2]>) -> [Link; 2] {
        if let Some(p) = probe {
            obstacle(&mut self.world, p);
        }
        self.world.step();
        for (l, h) in self.links.iter_mut().zip(self.handles) {
            let rb = &self.world.bodies[h];
            l.xy = planar(rb.translation());
            l.v = planar(rb.linvel());
            l.spin = rb.angvel().z.into();
            l.angle = 2. * f64::from(rb.rotation().z).atan2(f64::from(rb.rotation().w));
        }
        self.links
    }
}

// Trial contact step on a compound body. If a solver contact is active, discard
// its response and solve that same tick in the restored detailed world.
fn touches(links: &[Link], probe: [f64; 2]) -> Result<bool, &'static str> {
    let r = project(links)?;
    let mut world = scene();
    let h = body(
        &mut world,
        Link {
            kg: r.kg,
            inertia: r.inertia,
            xy: r.xy,
            v: r.v,
            spin: r.spin,
            angle: 0.,
            ..links[0]
        },
    );
    for l in links {
        world.colliders.insert_with_parent(
            ColliderBuilder::ball(l.radius as Real)
                .translation(xy(l.xy) - xy(r.xy))
                .density(0.)
                .build(),
            h,
            &mut world.bodies,
        );
    }
    obstacle(&mut world, probe);
    world.step();
    Ok(world.contact_pairs().any(|p| p.has_any_active_contact()))
}

pub struct Mechanism {
    assembly: Assembly,
    active: Option<Pair>,
    reference: Pair,
    refined: Pair,
    locked: bool,
    tick: u64,
    rate: f64,
    contacted: bool,
}
impl Default for Mechanism {
    fn default() -> Self {
        let assembly = aggregate::fixture();
        let links = assembly.members().try_into().expect("two-member fixture");
        Self {
            assembly,
            active: Some(Pair::new(links, true)),
            reference: Pair::new(links, true),
            refined: Pair::new(links, true),
            tick: 0,
            rate: 0.,
            locked: true,
            contacted: false,
        }
    }
}

impl Mechanism {
    pub fn members(&self) -> Vec<Link> {
        self.assembly.members()
    }
    pub fn frozen(&self) -> bool {
        self.assembly.frozen()
    }
    pub fn locked(&self) -> bool {
        self.locked
    }

    fn restore(&mut self) -> Result<(), &'static str> {
        let links = self
            .members()
            .try_into()
            .map_err(|_| "member state missing, restart required")?;
        self.assembly.thaw();
        self.active = Some(Pair::new(links, self.locked));
        Ok(())
    }

    pub fn toggle(&mut self) -> Result<(), &'static str> {
        if self.contacted {
            return Err("restart before changing a loaded joint");
        }
        if !self.locked && self.rate.abs() > 1e-6 {
            return Err("moving joint cannot be locked, restart required");
        }
        self.locked = !self.locked;
        self.restore()?;
        self.reference = Pair::new(self.reference.links, self.locked);
        self.refined = Pair::new(self.refined.links, self.locked);
        Ok(())
    }

    pub fn step(&mut self, revision: u64, touch: bool) -> Result<(), &'static str> {
        self.assembly.require_revision(revision)?;
        if touch && self.contacted {
            return Err("probe already present");
        }
        let probe = if touch {
            let links = self.members();
            let l = links[0];
            let p = [l.xy[0] + l.radius + 0.099, l.xy[1]];
            if !touches(&links, p)? {
                return Err("no active solver contact");
            }
            if self.frozen() {
                self.restore()?;
            }
            self.contacted = true;
            Some(p)
        } else {
            None
        };
        if let Some(pair) = &mut self.active {
            let links = pair.step(probe);
            self.rate = links[1].spin - links[0].spin;
            if self
                .assembly
                .measured(links, STEP, self.locked && !self.contacted)?
            {
                self.active = None;
            }
        } else {
            self.assembly.advance_free(STEP)?;
        }
        self.reference.step(probe);
        // The finer detailed world receives the same obstacle once at the
        // start of this interval. Neither reference drives the active pair.
        self.refined.world.integration_parameters.dt = (STEP * 0.5) as Real;
        self.refined.step(probe);
        self.refined.step(None);
        self.tick += 1;
        Ok(())
    }

    pub fn comparison(&self) -> Result<String, &'static str> {
        let links = self.members();
        let r = project(&links)?;
        let reference = project(&self.reference.links)?;
        let [v120, w120] = aggregate::velocity_error(&self.reference.links, reference);
        let [v240, w240] =
            aggregate::velocity_error(&self.refined.links, project(&self.refined.links)?);
        let momentum = |a: aggregate::Rigid| {
            [
                a.kg * a.v[0],
                a.kg * a.v[1],
                a.inertia * a.spin + a.kg * (a.xy[0] * a.v[1] - a.xy[1] * a.v[0]),
            ]
        };
        let [px, py, angular] = momentum(r);
        let [x, y, h] = momentum(reference);
        let mut delta = [0f64; 4];
        for (a, b) in links.iter().zip(self.reference.links) {
            let angle = a.angle - b.angle;
            for (d, x) in delta.iter_mut().zip([
                (a.xy[0] - b.xy[0]).hypot(a.xy[1] - b.xy[1]),
                angle.sin().atan2(angle.cos()).abs(),
                (a.v[0] - b.v[0]).hypot(a.v[1] - b.v[1]),
                (a.spin - b.spin).abs(),
            ]) {
                *d = d.max(x);
            }
        }
        let [pose, angle, speed, spin] = delta;
        let condition = if self.contacted {
            "contact · detailed"
        } else if !self.locked {
            "unlocked · refused"
        } else if self.rate.abs() > 1e-6 {
            "moving · refused"
        } else {
            "locked"
        };
        Ok(format!(
            "Tick {} · {condition} · joint {:.3e} rad/s · dwell {:.3} s · P ({px:.6}, {py:.6}) kg m/s · H {angular:.6} kg m²/s · same-tick reference Δ mass {:.2e} kg, inertia {:.2e} kg m² (nominal 5), P {:.2e}, H {:.2e}, max member Δ {pose:.2e} m, {angle:.2e} rad, {speed:.2e} m/s, {spin:.2e} rad/s\nDetailed rigid-fit residuals, 120 → 240 Hz · {v120:.3e} → {v240:.3e} m/s · {w120:.3e} → {w240:.3e} rad/s · admission ceilings 0.005 m/s and 0.005 rad/s, relative joint rate ≤1e-6 rad/s",
            self.tick,
            self.rate,
            self.assembly.dwell(),
            (r.kg - reference.kg).abs(),
            (r.inertia - reference.inertia).abs(),
            (px - x).hypot(py - y),
            (angular - h).abs()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn momenta(links: &[Link]) -> [f64; 3] {
        let mut sum = [0.; 3];
        for l in links {
            let [px, py] = l.v.map(|v| v * l.kg);
            sum[0] += px;
            sum[1] += py;
            sum[2] += l.inertia * l.spin + l.xy[0] * py - l.xy[1] * px;
        }
        sum
    }

    fn compare_members(m: &Mechanism) {
        let actual = m.members();
        let reference = &m.reference.links;
        let precision = (64. * f64::from(Real::EPSILON)).max(1e-8);
        for (a, b) in actual.iter().zip(reference) {
            assert_eq!((a.id, a.kg, a.inertia), (b.id, b.kg, b.inertia));
            assert!((a.xy[0] - b.xy[0]).hypot(a.xy[1] - b.xy[1]) <= precision);
            assert!((a.angle - b.angle).abs() <= precision);
            assert!((a.v[0] - b.v[0]).hypot(a.v[1] - b.v[1]) <= 0.005);
            assert!((a.spin - b.spin).abs() <= 0.005);
        }
        for (a, b) in momenta(&actual).into_iter().zip(momenta(reference)) {
            assert!((a - b).abs() <= precision, "tick {}: {a} vs {b}", m.tick);
        }
    }

    #[test]
    fn half_step_refines_the_locked_pair_and_contact_restores_the_same_tick() {
        let mut m = Mechanism::default();
        let initial = project(&m.members()).unwrap();
        assert_eq!((initial.kg, initial.inertia), (4., 5.));
        assert_eq!(momenta(&m.members()), [4., 0., 5.]);
        let mut maxima = [[0_f64; 2]; 2];
        for tick in 1..=60 {
            m.step(1, false).unwrap();
            assert_eq!(m.frozen(), tick == 60, "tick {tick}");
            assert!(m.rate.abs() <= 1e-6);
            for (max, pair) in maxima.iter_mut().zip([&m.reference, &m.refined]) {
                let r = project(&pair.links).unwrap();
                let errors = aggregate::velocity_error(&pair.links, r);
                for (peak, sample) in max.iter_mut().zip(errors) {
                    assert!(sample <= 0.005, "tick {tick}: {sample}");
                    *peak = peak.max(sample);
                }
            }
        }
        eprintln!("120 and 240 Hz peak m/s and rad/s errors {maxima:?}");
        for (coarse, fine) in maxima[0].into_iter().zip(maxima[1]) {
            assert!(fine < coarse, "{fine} vs {coarse}");
        }
        compare_members(&m);
        m.step(1, true).unwrap();
        assert_eq!(m.tick, 61);
        assert!(m.contacted && !m.frozen() && m.active.is_some());
        compare_members(&m);
    }

    #[test]
    fn revision_lock_and_relative_rate_are_independent_of_rigid_fit() {
        let mut m = Mechanism::default();
        assert!(m.step(2, false).is_err());
        assert_eq!(m.tick, 0);
        let mut links = m.reference.links;
        assert!(!m.assembly.measured(links, 0.5, false).unwrap());
        links[0].spin += 2e-6;
        let fit = aggregate::velocity_error(&links, project(&links).unwrap());
        assert!(fit.iter().all(|&v| v < 0.005));
        assert!(!m.assembly.measured(links, 0.5, true).unwrap());
        assert_eq!(m.assembly.dwell(), 0.);
    }
}
