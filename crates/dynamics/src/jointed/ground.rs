//! Three-point, low speed ground model. Velocity constraints on the two
//! driven wheels are projected onto individual Coulomb disks. The caster
//! swivels freely. Vertical and pitch balance use a rigid quasi-static base.
//! The prediction ends at lift-off, before free flight or rollover.
use super::study::{ContactParameters, Travel};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Threshold {
    pub at_m: f64,
    pub height_m: f64,
    pub width_m: f64,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub slope_deg: f64,
    pub rolling: f64,
    pub threshold: Option<Threshold>,
}

impl Surface {
    pub fn check(self, radius: f64) -> Result<(), String> {
        if !(-45.0..=45.).contains(&self.slope_deg) || !(0.0..=1.).contains(&self.rolling) {
            return Err(
                "Use a slope within ±45 degrees and a rolling coefficient from 0 to 1".into(),
            );
        }
        if let Some(t) = self.threshold {
            if !t.at_m.is_finite()
                || !(t.height_m > 0.
                    && t.height_m < radius
                    && t.width_m >= 4. * t.height_m
                    && t.width_m.is_finite())
            {
                return Err("A low rounded threshold is below the wheel radius and at least four times as wide as it is high".into());
            }
        }
        Ok(())
    }
    /// Height, gradient and curvature of a raised cosine above the grade.
    fn profile(self, x: f64) -> [f64; 3] {
        let Some(t) = self.threshold else {
            return [0.; 3];
        };
        let dx = x - t.at_m;
        if dx <= 0. || dx >= t.width_m {
            return [0.; 3];
        }
        let k = std::f64::consts::TAU / t.width_m;
        let (s, c) = (k * dx).sin_cos();
        [
            0.5 * t.height_m * (1. - c),
            0.5 * t.height_m * k * s,
            0.5 * t.height_m * k * k * c,
        ]
    }
}

#[derive(Clone, Copy)]
pub struct Chassis {
    pub kg: f64,
    pub centre_m: [f64; 3],
    pub yaw_inertia: f64,
    pub sites_m: [[f64; 3]; 3],
    pub radius_m: f64,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prediction {
    pub pose: Travel,
    /// Centre velocity in world axes tangent to the grade, and yaw rate.
    pub velocity: [f64; 3],
    pub speed_m_s: f64,
    pub forces_n: [[f64; 3]; 3],
    pub impulse_ns: [[f64; 3]; 3],
    pub traction_n: [f64; 2],
    pub slip_m_s: [f64; 2],
    pub loss_w: [f64; 3],
    pub slip: bool,
    pub separated: [bool; 3],
    pub tipping: bool,
    pub pitch_rad: f64,
    pub roll_rad: f64,
    pub sight: [f64; 3],
    pub stopping_m: Option<f64>,
    pub stopped: bool,
}

fn rot([x, y]: [f64; 2], a: f64) -> [f64; 2] {
    let (s, c) = a.sin_cos();
    [c * x - s * y, s * x + c * y]
}

type V = [f64; 3];
fn push(v: &mut V, [dx, dy]: [f64; 2], p: [f64; 2], m: f64, i: f64) {
    v[0] += p[0] / m;
    v[1] += p[1] / m;
    v[2] += (dx * p[1] - dy * p[0]) / i;
}
fn at(v: V, [x, y]: [f64; 2]) -> [f64; 2] {
    [v[0] - v[2] * y, v[1] + v[2] * x]
}
fn cap(p: [f64; 2], r: f64) -> [f64; 2] {
    let n = p[0].hypot(p[1]);
    if n > r { p.map(|v| v * r / n) } else { p }
}
fn sight_line(ray: V, heading: f64, grade: f64, up: f64, bank: f64) -> V {
    let [y, z] = rot([ray[1], ray[2]], bank);
    let [x, z] = rot([ray[0], z], up);
    let [x, y] = rot([x, y], heading);
    let [x, z] = rot([x, z], grade);
    [x, y, z]
}

/// At the end of a held command the two axle speeds are affine in
/// contact torque. The motor owns wheel spin. The chassis owns translation
/// and yaw, including the mass and yaw contributions of both wheels.
#[derive(Clone,Copy,Debug)]
pub struct Powered {
    pub initial:[f64;2],
    pub free:[f64;2],
    /// End angular speed lost per N m at either shaft.
    pub response:[[f64;2];2],
}

impl Chassis {
    /// Wheel speeds are prescribed. Body travel is determined by impulses.
    /// The predictor is independent of the ideal trace except for its two
    /// wheel angles, wheel odometry, and the shared initial position.
    pub fn predict(
        self,
        road: Surface,
        contact: ContactParameters,
        command: Travel,
        prior: Option<&Prediction>,
        ray: V,
        dt: f64,
    ) -> Result<Prediction, String> {
        self.advance(road,contact,command,prior,ray,dt,None)
    }

    /// Constrain the two driven wheels and the chassis in the same
    /// friction solve. No angle command is used on the powered path.
    pub fn powered(self, road:Surface,contact:ContactParameters,prior:&Prediction,
        ray:V,dt:f64,axle:Powered)->Result<Prediction,String>{
        let b=axle.response;
        if !b.iter().flatten().chain(&axle.free).chain(&axle.initial).all(|x|x.is_finite())
            || b[0][0]<=0. || b[1][1]<=0. || b[0][0]*b[1][1]<=b[0][1]*b[1][0]
            || (b[0][1]-b[1][0]).abs()>1e-7*(1.+b[0][0]+b[1][1]) {
            return Err("Wheel response is not finite, passive and reciprocal.".into())
        }
        self.advance(road,contact,prior.pose,Some(prior),ray,dt,Some(axle))
    }

    fn advance(self,road:Surface,contact:ContactParameters,command:Travel,
        prior:Option<&Prediction>,ray:V,dt:f64,axle:Option<Powered>)->Result<Prediction,String>{
        let Self {
            kg: m,
            centre_m: [cx, cy, cz],
            yaw_inertia: iz,
            sites_m: sites,
            radius_m: r,
        } = self;
        road.check(r)?;
        let track = sites[0][1] - sites[1][1];
        let [wheelbase, offset, _] = sites[2];
        if !(m > 0. && r > 0. && iz > 0. && track > 0. && wheelbase.abs() > 1e-6 && dt > 0.)
            || !(0.0..=5.).contains(&contact.friction)
            || !(0.0..=1.).contains(&contact.restitution)
            || !(contact.slip_tolerance > 0.)
        {
            return Err("Review drive geometry, contact, step or yaw inertia".into());
        }
        if prior.is_some_and(|p| p.separated.contains(&true)) {
            return Err("No rolling prediction after separation".into());
        }
        let old = prior.map_or(command, |v| v.pose);
        let velocity = prior.map_or([0.; 3], |p| p.velocity);
        let h = old.heading_rad;
        let grade = road.slope_deg.to_radians();
        let (sh, ch) = h.sin_cos();
        let (sg, cg) = grade.sin_cos();
        let [u, v] = rot([velocity[0], velocity[1]], -h);
        let initial = [u, v, velocity[2]];
        let arms = sites.map(|[x, y, _]| [x - cx, y - cy]);
        let profile = sites.map(|[x, y, _]| road.profile(old.at_m[0] + ch * x - sh * y));
        let [hl, hr, hc] = profile.map(|a| a[0]);
        let bank = ((hl - hr) / track).atan();
        let up = ((hc - (hl + hr) * 0.5 - offset * bank.tan()) / wheelbase).atan();
        let grav = [-9.81 * sg * ch, 9.81 * sg * sh, -9.81 * cg];
        let free_wheel=match axle {
            None=> [0,1].map(|i| r*(command.wheel_angle_rad[i]-old.wheel_angle_rad[i])/dt),
            Some(a)=>a.free.map(|v|r*v),
        };
        let inverse=axle.map_or([[0.;2];2],|a|a.response.map(|row|row.map(|x|x*r*r/dt)));
        let rolling=|i:usize,j:&[[f64;2];2]|free_wheel[i]-inverse[i][0]*j[0][0]-inverse[i][1]*j[1][0];
        let mut desired=free_wheel;
        let omega = initial[2];
        let mut accel = [0.; 2];
        let mut next = initial;
        let mut forces = [[0.; 3]; 3];
        let mut losses = [0.; 3];
        let mut traction = [0.; 2];
        let mut tipping = false;
        let mut separation = [false; 3];
        let mut converged = prior.is_none();
        // Resolve traction and load transfer together. With chattering
        // supports require a shorter step instead of accepting negative load.
        for _ in 0..48 {
            let gx = grav[0] - accel[0];
            let gy = grav[1] - accel[1];
            let px = cx - cz * gx / grav[2];
            let py = cy - cz * gy / grav[2];
            let tail = px / wheelbase;
            let left = (1. - tail) * 0.5 + (py - tail * offset) / track;
            let share = [left, 1. - tail - left, tail];
            tipping = share.iter().any(|&a| a <= 0.);
            let mut free = [u + dt * grav[0], v + dt * grav[1], omega];
            for i in 0..3 {
                let [sx, sy] = at(initial, arms[i]);
                let along = sx * ch - sy * sh;
                let [_, gradient, curve] = profile[i];
                if let Some(t) = road.threshold
                    && dt * along.abs() > t.width_m / 6.
                {
                    return Err("Take at least six steps across the threshold".into());
                }
                let normal_accel =
                    curve * along * along + gradient * (ch * accel[0] - sh * accel[1]);
                let effective = -grav[2] + normal_accel;
                let normal = share[i].max(0.) * m * effective.max(0.);
                separation[i] = normal <= 0.;
                // Resistance opposes actual rolling and cannot reverse a
                // resting wheel by more than its current momentum.
                let speed = sx.hypot(sy);
                let drag = (road.rolling * normal).min(share[i].max(0.) * m * speed / dt);
                let scale = if speed > 1e-12 { drag / speed } else { 0. };
                let force = [
                    -gradient * normal * ch - scale * sx,
                    gradient * normal * sh - scale * sy,
                ];
                forces[i] = [force[0], force[1], normal];
                losses[i] = drag * speed;
                push(&mut free, arms[i], force.map(|x| x * dt), m, iz);
            }
            if prior.is_none() {
                break;
            }
            let mut impulses = [[0.; 2]; 2];
            // Projected Gauss-Seidel on the contact velocities. Each
            // constraint uses the exact inverse effective mass of its point.
            for _ in 0..24 {
                for i in 0..2 {
                    let [x, y] = arms[i];
                    let [vx, vy] = at(free, arms[i]);
                    let a = 1. / m + y * y / iz + inverse[i][i];
                    let b = -x * y / iz;
                    let c = 1. / m + x * x / iz;
                    let det = a * c - b * b;
                    let error = rolling(i,&impulses) - vx;
                    let previous = impulses[i];
                    let trial = [
                        previous[0] + (c * error + b * vy) / det,
                        previous[1] + (-b * error - a * vy) / det,
                    ];
                    let actual = cap(trial, contact.friction * forces[i][2] * dt);
                    push(
                        &mut free,
                        arms[i],
                        [actual[0] - previous[0], actual[1] - previous[1]],
                        m,
                        iz,
                    );
                    impulses[i] = actual;
                }
            }
            for i in 0..2 {
                desired[i] = rolling(i,&impulses);
                traction[i] = impulses[i][0] / dt;
                for k in 0..2 {
                    forces[i][k] += impulses[i][k] / dt
                }
                let [vx, vy] = at(free, arms[i]);
                losses[i] +=
                    ((desired[i] - vx) * impulses[i][0] - vy * impulses[i][1]).max(0.) / dt;
            }
            next = free;
            let a = [(next[0] - u) / dt, (next[1] - v) / dt];
            if (a[0] - accel[0]).hypot(a[1] - accel[1]) < 1e-5 {
                converged = true;
                break;
            }
            accel = [0, 1].map(|i| accel[i] * 0.55 + a[i] * 0.45);
        }
        if !converged && !separation.contains(&true) {
            return Err(
                "Ground loads did not converge. Reduce the step or review centre height".into(),
            );
        }
        let slip_m_s = [0, 1].map(|i| desired[i] - at(next, arms[i])[0]);
        let slip = (0..2).any(|i| slip_m_s[i].hypot(at(next, arms[i])[1]) > contact.slip_tolerance);
        let axle_speed = at(next, [-cx, -cy]);
        let speed_m_s = axle_speed[0].hypot(axle_speed[1]);
        let mut pose = old;
        let (motion, turn_rate, ds) = if axle.is_some() {
            let start = at(initial, [-cx, -cy]);
            let mid = [0, 1].map(|i| (start[i] + axle_speed[i]) * 0.5);
            let yaw = (omega + next[2]) * 0.5;
            (rot(mid, h + yaw * dt * 0.5), yaw, mid[0].hypot(mid[1]) * dt)
        } else {
            (rot(axle_speed, h), next[2], speed_m_s * dt)
        };
        pose.at_m = [0, 1].map(|i| old.at_m[i] + motion[i] * dt);
        pose.heading_rad += turn_rate * dt;
        if let Some(motor)=axle{
            let turn=[0,1].map(|i|0.5*dt*(motor.initial[i]+desired[i]/r));
            pose.wheel_angle_rad=[0,1].map(|i|old.wheel_angle_rad[i]+turn[i]);
            pose.wheel_travel_m+=0.5*r*(turn[0]+turn[1]).abs();
        }else{
            pose.wheel_angle_rad = command.wheel_angle_rad;
            pose.wheel_travel_m = command.wheel_travel_m;
        }
        pose.body_travel_m += ds;
        let world = rot([next[0], next[1]], h);
        let wheel_stop = desired.iter().all(|v| v.abs() < 1e-8);
        let stopped = wheel_stop && speed_m_s < 1e-6 && next[2].abs() < 1e-6;
        let stopping_m = if wheel_stop
            && let Some(prev) = prior
            && (prev.stopping_m.is_some() || prev.speed_m_s > 1e-6)
        {
            Some(prev.stopping_m.unwrap_or(0.) + ds)
        } else {
            None
        };
        let sight = sight_line(ray, h, grade, up, bank);
        let pitch_rad = sight_line([1., 0., 0.], h, grade, up, bank)[2]
            .clamp(-1., 1.)
            .asin();
        if forces
            .iter()
            .flatten()
            .chain(&next)
            .chain(&losses)
            .chain(&sight)
            .any(|x| !x.is_finite())
        {
            return Err("Nonfinite ground prediction".into());
        }
        Ok(Prediction {
            pose,
            velocity: [world[0], world[1], next[2]],
            speed_m_s,
            forces_n: forces,
            impulse_ns: forces.map(|f| f.map(|x| if prior.is_some() { x * dt } else { 0. })),
            traction_n: traction,
            slip_m_s,
            loss_w: losses,
            slip,
            separated: separation,
            tipping,
            pitch_rad,
            roll_rad: bank,
            sight,
            stopping_m,
            stopped,
        })
    }
}
