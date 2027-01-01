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
        let jump = self.jump.get().map_or(0., |start| {
            let t = lince_wire::now_ns().saturating_sub(start) as f64 / 1e9;
            (4.3 * t - 4.905 * t * t).max(0.)
        });
        let floor = self.height(lat, lon);
        let height = match v.travel {
            Travel::Walk => floor + 1.68 + jump,
            Travel::Fly => alt.max(floor + 1.68),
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

    pub(super) fn height(&self, lat: f64, lon: f64) -> f64 {
        self.earth
            .borrow()
            .height(&self.data.borrow(), &self.terrain.borrow(), lat, lon)
    }

    pub(super) fn look(self: &Rc<Self>, w: &mut World, yaw: f64, pitch: f64) {
        self.change(w, |v| {
            let yaw = yaw * self.sensitivity.get();
            let pitch = pitch * self.sensitivity.get();
            if let Some(g) = Ground::at(&self.data.borrow(), v) {
                let p = eye(v);
                let up = g.up(p);
                let q = rotation(v);
                let tilt = -q.rotate(V::Z).dot(up).clamp(-1., 1.).asin();
                let pitch = (tilt + pitch).clamp(-1.569, 1.569) - tilt;
                let q = Q::from_axis_angle(up, yaw) * q * Q::from_axis_angle(V::X, pitch);
                if v.travel == Travel::Orbit {
                    set_rotation(v, q)
                } else {
                    place(v, p, q)
                }
            } else {
                navigation::turn(v, yaw, pitch, v.travel != Travel::Orbit);
            }
        });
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

    pub(super) fn mode(self: &Rc<Self>, w: &mut World, m: Travel) {
        self.jump.set(None);
        self.change(w, |v| {
            if m == Travel::Orbit && v.travel != m {
                self.orbit(v);
            }
            v.travel = m;
        });
        if let Some(n) = self.picture.get() {
            w.set_focus(Some(n));
        }
    }

    pub(super) fn advance(&self, v: &mut View, d: V) {
        let s = self.data.borrow();
        if let Some(g) = Ground::at(&s, v) {
            let p = eye(v);
            let q = rotation(v);
            let up = g.up(p);
            let delta = q.rotate(V::new(d.x, 0., d.z));
            let flat = delta - up * delta.dot(up);
            let speed = self.speed.get();
            let clearance = (g.at[2] - self.height(g.at[0], g.at[1])).max(0.);
            let step = match v.travel {
                Travel::Walk => flat.normalize_or_zero() * (d.x.hypot(d.z) * 0.138),
                Travel::Fly => (delta + up * d.y) * (0.32 + clearance * 0.035),
                Travel::Orbit => {
                    (flat.normalize_or_zero() * d.x.hypot(d.z) + up * d.y) * (v.distance * 0.08)
                }
            } * speed;
            let next = p + step;
            if v.travel == Travel::Walk {
                let [lat, lon, _] = g.body.geographic(g.frame.inverse().apply(next));
                if self.height(lat, lon) - self.height(g.at[0], g.at[1]) > step.length().max(0.35) {
                    return;
                }
            }
            place(v, next, g.level(next, q));
        } else {
            navigation::translate(&s, v, d * self.speed.get(), v.travel == Travel::Walk);
        }
    }

    pub(super) fn leap(self: &Rc<Self>, w: &mut World) {
        if self.jump.get().is_some()
            || Ground::at(&self.data.borrow(), &self.camera.borrow()).is_none()
        {
            return;
        }
        self.jump.set(Some(lince_wire::now_ns()));
        self.air(w);
    }

    fn air(self: &Rc<Self>, w: &mut World) {
        let Some(start) = self.jump.get() else { return };
        if lince_wire::now_ns().saturating_sub(start) >= 877_000_000
            || w.item_demand(self.item).0 == lince_wire::Lod::Hidden
        {
            self.jump.set(None);
            self.constrain();
            self.remember();
        } else {
            self.constrain();
            let h = self.clone();
            w.after(16_000_000, move |w| h.air(w));
        }
        self.refresh(w);
    }
}

impl Surface {
    pub(super) fn goto(
        self: &Rc<Self>,
        w: &mut World,
        lat: f64,
        lon: f64,
        distance: f64,
        travel: Travel,
    ) {
        let mut v = self.camera.borrow().clone();
        let s = self.data.borrow();
        let Some((i, n)) = s.nodes.iter().enumerate().find(|(_, n)| !n.land.is_empty()) else {
            return;
        };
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
        drop(s);
        self.fly(w, v);
    }
}
