use super::*;
use lince_dynamics::jointed::ground::{Chassis, Prediction, Surface, Threshold};
use lince_scene::doc::rotate;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Sensor {
    pub slot: String,
    pub direction: [f64; 3],
}
impl Sensor {
    pub fn parse(g: &handoff::MotionInput, text: &str) -> Result<Self, String> {
        let (id, d) = text
            .trim()
            .split_once(char::is_whitespace)
            .ok_or("Choose sensor slot followed by local direction x,y,z")?;
        let direction = forms::vector(d)?;
        let v = Self {
            slot: slot(g, id)?.to_string(),
            direction,
        };
        v.unit()?;
        Ok(v)
    }
    pub(super) fn unit(&self) -> Result<[f64; 3], String> {
        let n = model::dot(self.direction, self.direction).sqrt();
        if !(1e-9..=1e9).contains(&n) {
            return Err("Give a finite nonzero sensor direction".into());
        }
        Ok(self.direction.map(|x| x / n))
    }
    pub fn text(&self) -> String {
        format!("{} {}", self.slot, forms::list(self.direction))
    }
}
pub(super) fn floor(text: &str) -> Result<Surface, String> {
    let v = text
        .split(',')
        .map(forms::number)
        .collect::<Result<Vec<_>, _>>()?;
    let (slope_deg, rolling, threshold) = match *v.as_slice() {
        [s, r] => (s, r, None),
        [s, r, x, h, w] => (
            s,
            r,
            Some(Threshold {
                at_m: x * 1e-3,
                height_m: h * 1e-3,
                width_m: w * 1e-3,
            }),
        ),
        _ => {
            return Err(
                "Give grade,rolling or grade,rolling,threshold start,height,width in mm".into(),
            );
        }
    };
    Ok(Surface {
        slope_deg,
        rolling,
        threshold,
    })
}
pub(super) fn text(f: &Surface) -> String {
    let mut v = forms::list([f.slope_deg, f.rolling]);
    if let Some(t) = f.threshold {
        v.push(',');
        v.push_str(&forms::list([
            t.at_m * 1000.,
            t.height_m * 1000.,
            t.width_m * 1000.,
        ]))
    }
    v
}
pub(super) fn gravity(f: &Surface, heading: f64) -> [f64; 3] {
    let a = f.slope_deg.to_radians();
    [
        -9.81 * a.sin() * heading.cos(),
        9.81 * a.sin() * heading.sin(),
        -9.81 * a.cos(),
    ]
}
/// Follow the selected sensor and every moving centre. The moment about
/// yaw includes the new parallel-axis contribution as the head extends.
pub(super) fn predict(
    c: &Config,
    m: &Model,
    rig: &Mechanism,
    pose: Pose2,
    old: Option<&Sample>,
) -> Result<Option<Prediction>, String> {
    let pose = if old.is_none() {
        c.branch.as_ref().map(|b| b.ground).unwrap_or(pose)
    } else {
        pose
    };
    let previous = old.and_then(|p| p.contact.as_ref());
    if old.is_some() && previous.is_none_or(|p| p.separated.contains(&true)) {
        return Ok(None);
    }
    let a = &m.assembly;
    let sensor = m
        .frames
        .iter()
        .position(|f| f.name == c.sensor.slot)
        .ok_or("Missing sensor occurrence")?;
    let local = m.frames[sensor].basis;
    let d = c.sensor.unit()?;
    let axis = [0, 1, 2].map(|i| local[0][i] * d[0] + local[1][i] * d[1] + local[2][i] * d[2]);
    let sight = rotate(rig.orientation_change(sensor)?, axis);
    let centres = rig.centres()?;
    let kg = a.transformed.total_mass_kg;
    let centre_m = [0, 1, 2].map(|i| {
        a.bodies
            .iter()
            .zip(&centres)
            .map(|(b, x)| x[i] * b.mass_kg / kg)
            .sum::<f64>()
    });
    let mut yaw = 0.;
    for (i, (b, x)) in a.bodies.iter().zip(&centres).enumerate().skip(1) {
        let z = rotate(spatial::inverse(rig.orientation_change(i)?), [0., 0., 1.]);
        let d = model::sub(*x, centre_m);
        yaw += model::dot(z, b.inertia_kg_m2.map(|row| model::dot(row, z)))
            + b.mass_kg * (d[0] * d[0] + d[1] * d[1]);
    }
    let chassis = Chassis {
        kg,
        centre_m,
        yaw_inertia: yaw,
        radius_m: c.radius_mm / 1000.,
        sites_m: m.floor.map(|i| a.constraints[i].anchor_a.origin_m),
    };
    chassis
        .predict(
            c.floor,
            c.settings.contact,
            pose,
            previous,
            sight,
            c.settings.step_ns as f64 * 1e-9,
        )
        .map(Some)
}

#[derive(Default)]
pub(super) struct Measures {
    pub peak_n: f64,
    pub distance_m: f64,
    pub end_ns: u64,
    first_slip: Option<u64>,
    lost: Option<u64>,
    tipped: Option<u64>,
    stopping: Option<f64>,
}
impl Measures {
    pub fn add(&mut self, s: &Sample) {
        if let Some(p) = s.contact {
            self.end_ns = s.at_ns;
            self.distance_m = p.pose.body_travel_m;
            self.peak_n = p.forces_n.iter().map(|f| f[2]).fold(self.peak_n, f64::max);
            if p.slip {
                self.first_slip.get_or_insert(s.at_ns);
            }
            if p.tipping {
                self.tipped.get_or_insert(s.at_ns);
            }
            if p.separated.contains(&true) {
                self.lost.get_or_insert(s.at_ns);
            }
            if p.stopped && p.stopping_m.is_some() {
                self.stopping = p.stopping_m
            }
        }
    }
    pub fn text(&self) -> String {
        let time = |v: Option<u64>| {
            v.map(|t| format!("{t} ns"))
                .unwrap_or_else(|| "none".into())
        };
        let stop = self
            .stopping
            .map(|d| format!("{:.5} mm", d * 1000.))
            .unwrap_or_else(|| "no complete stop".into());
        format!(
            "through {} ns · travelled {:.5} mm · peak normal {:.5} N · slip onset {} · separation {} · tipping onset {} · stopping distance {stop}",
            self.end_ns,
            self.distance_m * 1000.,
            self.peak_n,
            time(self.first_slip),
            time(self.lost),
            time(self.tipped)
        )
    }
}
pub(super) fn inspect(t: &Timeline, i: usize) -> Result<String, String> {
    let s = t.samples.get(i).ok_or("No such time step")?;
    let Some(p) = s.contact else {
        return Ok(format!(
            "No ground solution at this step · {} · {}",
            s.warning, t.ground_report
        ));
    };
    Ok(format!(
        "Friction prediction at {} ns · axle {:.5?} mm · heading {:.6} rad · wheel vs body {:.5} vs {:.5} mm · speed {:.5} m/s · yaw {:.6} rad/s · traction {:.5?} N · slip {:.6?} m/s · contact forces {:.5?} N · impulses {:.6?} N s · loss {:.5?} W · separated L/R/caster {:?} · pitching {:.5}° · roll {:.5}° · sensor direction {:.6?} · {}",
        s.at_ns,
        p.pose.at_m.map(|x| 1000. * x),
        p.pose.heading_rad,
        p.pose.wheel_travel_m * 1000.,
        p.pose.body_travel_m * 1000.,
        p.speed_m_s,
        p.velocity[2],
        p.traction_n,
        p.slip_m_s,
        p.forces_n,
        p.impulse_ns,
        p.loss_w,
        p.separated,
        p.pitch_rad.to_degrees(),
        p.roll_rad.to_degrees(),
        p.sight,
        t.ground_report
    ))
}
