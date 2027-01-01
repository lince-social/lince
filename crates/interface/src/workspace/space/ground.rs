use super::*;
use lince_world::scale::{
    frame::{DQuat as Q, Rel},
    geodesy::Ellipsoid,
};
use navigation::{eye, rotation, set_rotation};

pub(super) struct Ground {
    pub body: Ellipsoid,
    pub frame: Rel,
    pub at: [f64; 3],
}

impl Ground {
    pub fn at(s: &Space, v: &View) -> Option<Self> {
        let mut i = v.node;
        if s.nodes[i].land.is_empty() && s.nodes[i].surface.is_none() {
            return None;
        }
        loop {
            let n = &s.nodes[i];
            if n.form == Form::Body && !n.land.is_empty() {
                let frame = navigation::frames(s, v.node)[i];
                let body = Ellipsoid(V::from_array(n.size) * 0.5);
                let at = body.geographic(frame.inverse().apply(eye(v)));
                return Some(Self { body, frame, at });
            }
            if i == 0 {
                return None;
            }
            i = n.parent;
        }
    }

    fn up(&self, p: V) -> V {
        (p - self.frame.trans).normalize_or_zero()
    }

    fn level(&self, p: V, q: Q) -> Q {
        let up = self.up(p);
        let back = q.rotate(V::Z);
        let right = up.cross(back).normalize_or_zero();
        if right.length() < 0.5 {
            return q;
        }
        Q::from_basis(right, up, right.cross(up))
            * Q::from_axis_angle(V::X, -back.dot(up).clamp(-0.9999, 0.9999).asin())
    }
}

fn place(v: &mut View, p: V, q: Q) {
    set_rotation(v, q);
    v.offset = (p - q.rotate(V::Z) * v.distance).to_array();
}

impl Surface {
    pub(super) fn constrain(&self) {
        let mut v = self.camera.borrow_mut();
        let Some(g) = Ground::at(&self.data.borrow(), &v) else {
            return;
        };
        let [lat, lon, alt] = g.at;
        if alt > 150000. && v.travel != Travel::Walk {
            return;
        }
        let floor = self.support(lat, lon, alt);
        let height = match v.travel {
            Travel::Walk => floor + 1.68,
            Travel::Fly => self
                .arrival
                .get()
                .filter(|[a, b, _]| (lat - a).abs() < 1e-7 && (lon - b).abs() < 1e-7)
                .map_or(alt, |[_, _, z]| floor + z)
                .max(floor + 1.68),
            Travel::Orbit if alt >= floor + 0.12 => return,
            Travel::Orbit => floor + 0.12,
        };
        let p = g.frame.apply(g.body.site([lat, lon, height]).trans);
        let q = if v.travel == Travel::Orbit {
            rotation(&v)
        } else {
            g.level(p, rotation(&v))
        };
        place(&mut v, p, q);
    }

    pub(super) fn support(&self, lat: f64, lon: f64, alt: f64) -> f64 {
        let floor = self.height(lat, lon);
        let scene = self.data.borrow();
        if !scene.globe.strokes.iter().any(|b| b.profile.tunnel) {
            return floor;
        }
        let [a, b] = scene.globe.floor_origin;
        let [x, y] = earth::metres(lat, lon, a, b);
        self.earth
            .borrow()
            .volumes(&scene, &self.terrain.borrow())
            .iter()
            .filter_map(|v| {
                v.support([x * 100., y * 100., alt * 100.])
                    .map(|z| z / 100.)
            })
            .fold(floor, f64::max)
    }

    pub(super) fn height(&self, lat: f64, lon: f64) -> f64 {
        self.earth
            .borrow()
            .height(&self.data.borrow(), &self.terrain.borrow(), lat, lon)
    }

    pub(super) fn orbit(&self, v: &mut View) {
        let p = eye(v);
        if let Some(g) = Ground::at(&self.data.borrow(), v) {
            let up = g.up(p);
            let q = rotation(v);
            let tilt = q.rotate(V::Z).dot(up).clamp(-1., 1.).asin();
            let angle = tilt.clamp(0.40, 1.569);
            let back = q * Q::from_axis_angle(V::X, tilt - angle);
            v.distance = (g.at[2] - self.height(g.at[0], g.at[1])).max(1.68) / angle.sin();
            place(v, p, back);
        }
        v.travel = Travel::Orbit;
    }

    pub(super) fn goto(
        self: &Rc<Self>,
        w: &mut World,
        lat: f64,
        lon: f64,
        distance: f64,
        travel: Travel,
    ) {
        if let Some(v) = self.destination(lat, lon, distance, travel) {
            self.fly(w, v);
            if travel == Travel::Fly && !self.flat.get() {
                self.arrival.set(Some([lat, lon, distance]));
            }
        }
    }

    pub(super) fn destination(
        &self,
        lat: f64,
        lon: f64,
        distance: f64,
        travel: Travel,
    ) -> Option<View> {
        if !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
            || !distance.is_finite()
        {
            return None;
        }
        let mut v = self.camera.borrow().clone();
        let s = self.data.borrow();
        let (i, n) = s
            .nodes
            .iter()
            .enumerate()
            .find(|(_, n)| !n.land.is_empty())?;
        let frame = navigation::surface(n, [lat, lon, self.height(lat, lon)]);
        v.node = i;
        v.distance = distance;
        v.travel = travel;
        v.selected = None;
        v.offset = frame.trans.to_array();
        set_rotation(
            &mut v,
            frame.rot
                * navigation::angles([if travel == Travel::Orbit { 78. } else { 8. }, 0., 0.]),
        );
        if travel != Travel::Orbit {
            let height = if travel == Travel::Walk {
                1.68
            } else {
                distance.max(1.68)
            };
            let q = rotation(&v);
            v.distance = 4.;
            place(&mut v, frame.apply(V::Y * height), q);
        }
        Some(v)
    }
}
