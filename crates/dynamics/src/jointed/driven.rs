//! A driven instance of the rigid solver. Its fixture indices remain the
//! only body handles exposed to callers. Local anchors admit arbitrary hinge
//! graphs, including cycles. An actuator applies equal and opposite couples.
use super::rp::{
    dynamics::{GenericJoint, ImpulseJointHandle, JointAxis},
    geometry::{Group, InteractionGroups},
    math::{Rotation, Vector},
};
use super::{BodyState, Fixture, Mode, PhysicsWorld, Refused, Rig, f, finite, r, v};

#[derive(Clone, Copy, Debug)]
pub struct Initial {
    pub rotation: [f64; 4],
    pub velocity: [f64; 3],
    pub spin: [f64; 3],
    pub damping: f64,
    pub memberships: u32,
    pub filter: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Load {
    pub force: [f64; 3],
    pub torque: [f64; 3],
    pub impulse: [f64; 3],
    pub angular_impulse: [f64; 3],
}

#[derive(Clone, Copy, Debug)]
pub struct Reaction {
    pub angle: f64,
    pub rate: f64,
    pub closure_m: f64,
    pub axis_error_rad: f64,
    /// Magnitudes inferred from the last internal solver increment.
    pub force_n: f64,
    pub moment_nm: f64,
    pub axis: [f64; 3],
}

pub struct Driven {
    rig: Rig,
    pins: Vec<ImpulseJointHandle>,
    initial: Vec<Initial>,
}

impl Clone for Driven {
    fn clone(&self) -> Self {
        // Preserve the constraint impulses and active contacts on branching.
        // Pipelines and CCD workspace are transient. A Rig has no soft bodies.
        let w = &self.rig.world;
        let world = PhysicsWorld {
            gravity: w.gravity,
            integration_parameters: w.integration_parameters,
            islands: w.islands.clone(),
            broad_phase: w.broad_phase.clone(),
            narrow_phase: w.narrow_phase.clone(),
            bodies: w.bodies.clone(),
            colliders: w.colliders.clone(),
            impulse_joints: w.impulse_joints.clone(),
            multibody_joints: w.multibody_joints.clone(),
            ..PhysicsWorld::default()
        };
        let rig = Rig {
            fixture: self.rig.fixture.clone(),
            handles: self.rig.handles.clone(),
            before: self.rig.before.clone(),
            tick: self.rig.tick,
            paused: self.rig.paused,
            world,
        };
        Self {
            rig,
            pins: self.pins.clone(),
            initial: self.initial.clone(),
        }
    }
}

fn invalid() -> Refused {
    Refused::Invalid("Invalid driven body, port, limit or activation".into())
}

/// The joint's local X is a direction. Rapier 0.36's local_axis helpers
/// apply the full joint pose to X, adding the anchor offset to that direction.
/// Compose only rotations, for both actuation and feedback.
fn hinge_axis(body: Rotation, joint: Rotation) -> Vector {
    ((body * joint) * Vector::X).normalize()
}

impl Driven {
    /// Here each hinge axis is in the initial root frame, and the rotation
    /// at activation defines angle zero. Limits are relative to that zero.
    pub fn new(
        mut fixture: Fixture,
        initial: &[Initial],
        iterations: usize,
    ) -> Result<Self, Refused> {
        if !(1..=32).contains(&iterations)
            || initial.len() != fixture.bodies.len()
            || fixture.hinges.len() > super::MAX_BODIES * 2
        {
            return Err(invalid());
        }
        for h in &mut fixture.hinges {
            let [x, y, z] = h.axis;
            let n = x.hypot(y).hypot(z);
            if n < 1e-9 || !n.is_finite() {
                return Err(invalid());
            }
            h.axis = h.axis.map(|v| v / n);
        }
        let mut rig = Rig::new(fixture)?;
        let w = &mut rig.world;
        w.integration_parameters.num_solver_iterations = iterations;
        for (i, (start, &h)) in initial.iter().zip(&rig.handles).enumerate() {
            if !finite(&start.rotation)
                || (start.rotation.iter().map(|v| v * v).sum::<f64>() - 1.).abs() > 1e-8
                || !finite(&start.velocity)
                || !finite(&start.spin)
                || !(0.0..=1e9).contains(&start.damping)
                || !v(start.velocity).is_finite()
                || !v(start.spin).is_finite()
            {
                return Err(invalid());
            }
            let b = &mut w.bodies[h];
            let [x, y, z, s] = start.rotation.map(r);
            b.set_rotation(Rotation::from_xyzw(x, y, z, s).normalize(), true);
            if rig.fixture.bodies[i].mode == Mode::Dynamic {
                b.set_linvel(v(start.velocity), true);
                b.set_angvel(v(start.spin), true);
                b.enable_ccd(true);
                b.set_linear_damping(r(start.damping));
                b.set_angular_damping(r(start.damping));
            }
            let collider = &mut w.colliders[*b.colliders().first().ok_or_else(invalid)?];
            collider.user_data = i as u128;
            collider.set_collision_groups(
                InteractionGroups::all()
                    .with_memberships(Group::from_bits_truncate(start.memberships))
                    .with_filter(Group::from_bits_truncate(start.filter)),
            );
            b.recompute_mass_properties_from_colliders(&w.colliders);
        }
        let mut pins = Vec::with_capacity(rig.fixture.hinges.len());
        for ((handle, j), hinge) in w.impulse_joints.iter_mut().zip(&rig.fixture.hinges) {
            let [a, b] = hinge.bodies.map(|i| rig.handles[i]);
            if (j.body1(), j.body2()) != (a, b) {
                return Err(invalid());
            }
            let common = GenericJoint::complete_ang_frame(v(hinge.axis).normalize());
            j.data.local_frame1.rotation = w.bodies[a].rotation().inverse() * common;
            j.data.local_frame2.rotation = w.bodies[b].rotation().inverse() * common;
            pins.push(handle);
        }
        if pins.len() != rig.fixture.hinges.len() {
            return Err(invalid());
        }
        Ok(Self {
            rig,
            pins,
            initial: initial.to_vec(),
        })
    }

    /// The accepted zero pose defines a common angular frame even when the
    /// bodies have different principal axes. Anchors are already body-local.
    pub fn align_mates(&mut self, axes:&[[f64;3]]) -> Result<(),Refused>{
        if axes.len()!=self.rig.fixture.mates.len(){return Err(invalid())}
        let world=&mut self.rig.world;
        let mut seen=0;
        for ((_,j),(mate,axis)) in world.impulse_joints.iter_mut().skip(self.pins.len())
            .zip(self.rig.fixture.mates.iter().zip(axes)){
            let [a,b]=mate.bodies.map(|k|self.rig.handles[k]);
            if (a,b)!=(j.body1(),j.body2()) || !finite(axis)||v(*axis).length()<r(1e-9){return Err(invalid())}
            let common=GenericJoint::complete_ang_frame(v(*axis).normalize());
            j.data.local_frame1.rotation=world.bodies[a].rotation().inverse()*common;
            j.data.local_frame2.rotation=world.bodies[b].rotation().inverse()*common;
            seen+=1;
        }
        if seen!=axes.len(){return Err(invalid())}
        Ok(())
    }

    /// The force balance and the integrator must share the same gravity and dt.
    pub fn gravity(&mut self, acceleration:[f64;3])->Result<(),Refused>{
        if !finite(&acceleration) || !v(acceleration).is_finite(){return Err(invalid())}
        self.rig.fixture.gravity=acceleration;
        self.rig.world.gravity=v(acceleration);
        Ok(())
    }

    pub fn balance(&self, body:usize)->Option<[f64;6]>{
        self.rig.constraint_wrench(body)
    }

    pub fn state(&self, body: usize) -> Option<BodyState> {
        self.rig.state(body)
    }

    pub fn properties(&self, body: usize) -> Option<&super::BodyDef> {
        self.rig.fixture.bodies.get(body)
    }

    /// Prepare a replacement without mutating the current world. Positions
    /// and joint zeroes survive. Contact manifolds and warm-start impulses
    /// belong to the previous geometry and mass matrix and are rebuilt.
    /// Velocities are in the root frame, including angular rates.
    pub fn revised(
        &self,
        index: usize,
        mass: super::Mass,
        half: [f64; 3],
        damping: f64,
        rates: &[[f64; 6]],
    ) -> Result<Self, Refused> {
        let mut fixture = self.rig.fixture.clone();
        let mut initial = self.initial.clone();
        let body = fixture.bodies.get_mut(index).ok_or_else(invalid)?;
        if body.mode != Mode::Dynamic || rates.len() != initial.len() {
            return Err(invalid());
        }
        body.mass = mass;
        body.half = half;
        initial[index].damping = damping;
        for (i, start) in initial.iter_mut().enumerate() {
            let state = self.state(i).ok_or_else(invalid)?;
            fixture.bodies[i].at = state.at;
            let length = state.rotation.iter().map(|v| v * v).sum::<f64>().sqrt();
            start.rotation = state.rotation.map(|v| v / length);
            start.velocity = std::array::from_fn(|j| rates[i][j]);
            start.spin = std::array::from_fn(|j| rates[i][j + 3]);
        }
        let iterations = self.rig.world.integration_parameters.num_solver_iterations;
        let mut next = Self::new(fixture, &initial, iterations)?;
        for ((_, joint), &old) in next.rig.world.impulse_joints.iter_mut().zip(&self.pins) {
            let reference = &self
                .rig
                .world
                .impulse_joints
                .get(old)
                .ok_or_else(invalid)?
                .data;
            joint.data.local_frame1.rotation = reference.local_frame1.rotation;
            joint.data.local_frame2.rotation = reference.local_frame2.rotation;
        }
        next.rig.tick = self.rig.tick;
        next.rig.paused = self.rig.paused;
        Ok(next)
    }

    /// Replace a body's previous continuous wrench and deliver pulses once.
    pub fn load(&mut self, body: usize, load: Load) -> Result<(), Refused> {
        let h = *self.rig.handles.get(body).ok_or_else(invalid)?;
        let [force, torque, pulse, turn] =
            [load.force, load.torque, load.impulse, load.angular_impulse].map(v);
        let rb = &mut self.rig.world.bodies[h];
        if !rb.is_dynamic() || ![force, torque, pulse, turn].iter().all(|x| x.is_finite()) {
            return Err(invalid());
        }
        rb.reset_forces(false);
        rb.reset_torques(false);
        rb.add_force(force, true);
        rb.add_torque(torque, true);
        rb.apply_impulse(pulse, true);
        rb.apply_torque_impulse(turn, true);
        Ok(())
    }

    /// Call after replacing all body loads. A fixed base takes its side of
    /// the couple as a ground reaction and never gains a velocity.
    pub fn motor(&mut self, pin: usize, torque: f64, impulse: f64) -> Result<(), Refused> {
        let j = self
            .rig
            .world
            .impulse_joints
            .get(*self.pins.get(pin).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        let [a, b] = [j.body1(), j.body2()];
        let axis = hinge_axis(
            *self.rig.world.bodies[a].rotation(),
            j.data.local_frame1.rotation,
        );
        if !r(torque).is_finite() || !r(impulse).is_finite() {
            return Err(invalid());
        }
        for (h, direction) in [(a, -axis), (b, axis)] {
            let body = &mut self.rig.world.bodies[h];
            if body.is_dynamic() {
                body.add_torque(direction * r(torque), true);
                body.apply_torque_impulse(direction * r(impulse), true);
            }
        }
        Ok(())
    }
    pub fn step(&mut self, ns: u64) -> Result<(), Refused> {
        if !(1..=100_000_000).contains(&ns) {
            return Err(invalid());
        }
        self.rig.fixture.step=ns as f64*1e-9;
        self.rig.world.integration_parameters.dt = r(self.rig.fixture.step);
        self.rig.step();
        Ok(())
    }

    pub fn reaction(&self, index: usize) -> Option<Reaction> {
        let w = &self.rig.world;
        let pin = w.impulse_joints.get(*self.pins.get(index)?)?;
        let a = &w.bodies[pin.body1()];
        let b = &w.bodies[pin.body2()];
        let j = &pin.data;
        let axis = hinge_axis(*a.rotation(), j.local_frame1.rotation);
        let other = hinge_axis(*b.rotation(), j.local_frame2.rotation);
        let delta = *a.position() * j.local_anchor1() - *b.position() * j.local_anchor2();
        let angle = j.as_revolute()?.angle(a.rotation(), b.rotation());
        let spin = b.angvel() - a.angvel();
        let linear = Vector::new(pin.impulses[0], pin.impulses[1], pin.impulses[2]);
        let moment = Vector::new(
            j.limits(JointAxis::AngX).map_or(0., |l| l.impulse),
            pin.impulses[4],
            pin.impulses[5],
        );
        let frequency =
            w.integration_parameters.num_solver_iterations as f64 / f(w.integration_parameters.dt);
        Some(Reaction {
            angle: f(angle),
            rate: f(axis.dot(spin)),
            closure_m: f(delta.length()),
            axis_error_rad: f(axis.cross(other).length().atan2(axis.dot(other))),
            force_n: f(linear.length()) * frequency,
            moment_nm: f(moment.length()) * frequency,
            axis: [f(axis.x), f(axis.y), f(axis.z)],
        })
    }

    pub fn contacts(&self, mut visit: impl FnMut(usize, usize, f64)) {
        let world = &self.rig.world;
        for pair in world.contact_pairs().filter(|p| p.has_any_active_contact()) {
            let ids =
                [pair.collider1, pair.collider2].map(|c| world.colliders[c].user_data as usize);
            visit(ids[0], ids[1], f(pair.total_impulse_magnitude()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jointed::{BodyDef, Contact, HingeDef, Mass, Real};

    #[test]
    fn offset_rotated_hinges_measure_and_drive_the_same_world_axis() {
        // Each body's local Z points from its centre to the origin. The
        // different moment arms must affect neither motor direction nor gain.
        let mass = Mass::solid_box([0.2; 3], 125., "uniform cube".into());
        let body = |source, at| BodyDef {
            source,
            name: "rotor".into(),
            mode: Mode::Dynamic,
            half: [0.1; 3],
            at,
            turn: 0.,
            mass: mass.clone(),
            contact: Contact {
                friction: 0.,
                restitution: 0.,
            },
        };
        let fixture = Fixture {
            bodies: vec![body(1, [-0.5, 0., 0.]), body(2, [0., 0.25, 0.])],
            hinges: vec![HingeDef {
                name: "coupler".into(),
                bodies: [0, 1],
                anchors: [[0., 0., 0.5], [0., 0., 0.25]],
                axis: [0., 0., 1.],
                limits: None,
            }],
            mates: Vec::new(),
            gravity: [0.; 3],
            step: 0.001,
        };
        let initial = |rotation| Initial {
            rotation,
            velocity: [0.; 3],
            spin: [0.; 3],
            damping: 0.,
            memberships: 1,
            filter: 1,
        };
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let mut world = Driven::new(
            fixture,
            &[initial([0., s, 0., s]), initial([s, 0., 0., s])],
            8,
        )
        .unwrap();
        let tol = 128. * f(Real::EPSILON);
        let pin = world.reaction(0).unwrap();
        assert!(pin.closure_m < tol && pin.axis_error_rad < tol);
        for (measured, expected) in pin.axis.into_iter().zip([0., 0., 1.]) {
            assert!((measured - expected).abs() < tol);
        }
        // Read back the applied impulse before the solver redistributes
        // momentum to enforce the shared anchor on the next step.
        world.motor(0, 0., 0.2 * mass.inertia[2]).unwrap();
        for (index, sign) in [(0, -1.), (1, 1.)] {
            let [x, y, z] = world.state(index).unwrap().spin;
            assert!(x.abs() < tol && y.abs() < tol);
            assert!((z - sign * 0.2).abs() < tol);
        }
        assert!((world.reaction(0).unwrap().rate - 0.4).abs() < tol);
    }
}
