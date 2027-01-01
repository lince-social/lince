mod opening;
mod window;
pub(super) use opening::{mounted, single_door, views, visible};

use super::*;
use lince_sync::{Page, Panel, Request, workspace::Command};
use lince_world::scale::{frame::Rel, geodesy::Ellipsoid};
pub(super) use nucleus::canvas::declaration::space::Entrance;

pub(super) struct Return {
    source: Pid,
    dest: Pid,
    stage: u8,
    item: ItemId,
    door: Entrance,
}

#[derive(Default)]
pub(super) struct Doors {
    pub frames: RefCell<Vec<Frame>>,
    pub approved: RefCell<Option<Entrance>>,
    pending: Cell<bool>,
    preparing: Cell<bool>,
    queued: Cell<bool>,
    pub colours: Cell<[u32; 3]>,
    pub lenses: RefCell<std::collections::HashMap<usize, f64>>,
    rearm: Cell<bool>,
    preview: RefCell<Option<(Entrance, Vec<[f64; 4]>)>>,
    epoch: Cell<u64>,
}
pub(super) struct Frame {
    pub index: usize,
    pub site: Rel,
    pub shapes: Option<Vec<[f64; 4]>>,
    pub window: Option<window::Window>,
    pub local: Option<(Pid, u8)>,
}

pub(super) fn host(w: &World, pid: Pid) -> Option<Rc<Surface>> {
    w.ext::<Surfaces>()?
        .mounted
        .try_borrow()
        .ok()?
        .iter()
        .find(|h| h.pid == pid)
        .cloned()
}

pub(super) fn local(ws: &super::super::Saved, e: &Entrance, resolve_square: bool) -> bool {
    e.organ.is_empty()
        && ws.trashed.is_none()
        && ws.stage.is_some()
        && (Pid::from_ulid(&e.target) == Some(ws.pid)
            || resolve_square
                && !ws.temporary
                && e.target == "square"
                && ws.name.as_ref() == "Square"
                && ws.space.is_none())
}

pub(super) fn returns(w: &mut World, surfaces: &Surfaces, sh: &Shared) {
    let mut want = Vec::new();
    {
        let feed = sh.feed.borrow();
        for h in surfaces.mounted.borrow().iter() {
            for e in &h.data.borrow().globe.entrances {
                if e.one_way {
                    continue;
                }
                if let Some(ws) = feed
                    .workspaces
                    .iter()
                    .find(|ws| local(ws, e, !h.temporary.get()))
                    && let Some(stage) = ws.stage
                    && ws.pid != h.pid
                {
                    want.push((h.pid, ws.pid, stage, e.clone(), ws.space.is_some()));
                }
            }
        }
    }
    let mut current = surfaces.returns.borrow_mut();
    current.retain(|r| {
        let keep = want
            .iter()
            .any(|(s, d, t, e, _)| r.source == *s && r.dest == *d && r.stage == *t && r.door == *e);
        if !keep {
            w.remove(&[r.item]);
        }
        keep
    });
    for (source, dest, stage, door, globe) in want {
        if current
            .iter()
            .any(|r| r.source == source && r.dest == dest && r.door == door)
        {
            continue;
        }
        let Some(item) = w.alloc_item() else { break };
        let [x, y, _] = door.arrival;
        let exit = door.clone();
        let landing = host(w, source).and_then(|h| h.return_pose(&door));
        let size = opening::RETURN_SIZE;
        let model = sh.components.model();
        w.within(w.rt.root(), |w| {
            w.declare(
                item,
                "Return through portal",
                Rc::new(move |w, _, root| {
                    let door = exit.clone();
                    if !globe
                        && !door.manual_only
                        && let Some(position) = landing
                    {
                        let mut area = lince_workspace::areas::Spec::new(
                            lince_workspace::areas::Outline::Square,
                        );
                        area.name = "Return to Earth".into();
                        area.depth = Some((door.height * 100.) as f32);
                        area.navigation.destination =
                            Some(lince_wire::cards::AreaDestination::Workspace(
                                source.ulid().into(),
                                position,
                            ));
                        area.navigation.rotation = Some([door.heading, 0., 0.]);
                        w.areas(item, vec![crate::areas::def(&area, size, None)]);
                    }
                    opening::return_view(w, root, item, source, stage, door, model.workspaces);
                }),
                DeclareAt {
                    workspace: stage,
                    pose: Pose::flat(
                        if globe { 0. } else { x + 426. },
                        if globe { 0. } else { y },
                    ),
                    size,
                    layer: 1,
                },
            );
        });
        current.push(Return {
            source,
            dest,
            stage,
            item,
            door,
        });
    }
}

fn crossing_time(e: &Entrance, from: V, to: V) -> Option<f64> {
    if !((from.z > 0. && to.z <= 0.) || (e.two_sided && from.z < 0. && to.z >= 0.)) {
        return None;
    }
    let t = from.z / (from.z - to.z);
    let hit = from.lerp(to, t);
    (hit.x.abs() <= 0.5 * e.width && (0.0..=e.height).contains(&hit.y)).then_some(t)
}

fn through(e: &Entrance, from: V, to: V) -> bool {
    crossing_time(e, from, to).is_some()
}

fn first_contact(contacts: impl Iterator<Item = (usize, f64)>) -> Option<usize> {
    contacts
        .min_by(|(a, x), (b, y)| x.total_cmp(y).then_with(|| a.cmp(b)))
        .map(|pair| pair.0)
}

fn inside(e: &Entrance, [x, y, w, h]: [f64; 4]) -> bool {
    w > 0.
        && h > 0.
        && ((x - e.arrival[0]).abs() + w * 0.5).hypot((y - e.arrival[1]).abs() + h * 0.5)
            <= e.radius
}

impl Doors {
    pub fn obscures(&self, s: &Space, point: V) -> bool {
        self.frames.borrow().iter().any(|frame| {
            let Some(door) = s.globe.entrances.get(frame.index) else {
                return false;
            };
            let inv = frame.site.inverse();
            frame.shapes.is_some() && through(door, inv.trans, inv.apply(point))
        })
    }
    pub fn suspend(&self) {
        self.clear();
        self.pending.set(false);
        self.approved.borrow_mut().take();
    }

    pub fn clear(&self) {
        self.epoch.set(0);
        self.frames.borrow_mut().clear();
        self.preview.borrow_mut().take();
    }
}

impl Surface {
    fn site(&self, e: &Entrance, body: Ellipsoid) -> Rel {
        let [a, b] = e.site;
        body.site([a, b, self.height(a, b)]).compose(&Rel {
            rot: navigation::angles([0., e.heading, 0.]),
            ..Rel::IDENTITY
        })
    }

    fn return_pose(&self, e: &Entrance) -> Option<[f64; 3]> {
        let data = self.data.borrow();
        let n = data.nodes.iter().find(|n| !n.land.is_empty())?;
        let body = Ellipsoid(V::from_array(n.size) * 0.5);
        let [lat, lon, _] = body.geographic(self.site(e, body).apply(V::new(0., 1.68, 6.)));
        let [a, b] = data.globe.floor_origin;
        let [x, y] = earth::metres(lat, lon, a, b);
        Some([x * 100., y * 100., self.height(lat, lon) * 100. + 168.])
    }

    fn land(&self, w: &mut World, view: View) -> bool {
        let s = self.data.borrow();
        let Some(g) = ground::Ground::at(&s, &view) else {
            return false;
        };
        let [lat, lon, alt] = g.at;
        if !alt.is_finite() || alt < self.height(lat, lon) + 1.67 {
            return false;
        }
        let up = navigation::rotation(&view)
            .conjugate()
            .rotate((navigation::eye(&view) - g.frame.trans).normalize_or_zero());
        let refs = self.frames(&s, &view);
        for (n, f) in s.nodes.iter().zip(refs) {
            if n.mount.is_none() || n.form == Form::Frame {
                continue;
            }
            let inv = f.inverse();
            let half = V::from_array(n.size) * 0.5;
            for t in [0., 0.3, 0.6, 0.9, 1.2, 1.47] {
                let p = inv.apply(-up * t);
                if p.x.abs() <= half.x + 0.21
                    && p.y.abs() <= half.y + 0.2
                    && p.z.abs() <= half.z + 0.21
                {
                    return false;
                }
            }
        }
        drop(s);
        self.stop();
        self.seek.set(true);
        self.doors.rearm.set(true);
        *self.camera.borrow_mut() = view;
        self.remember();
        self.refresh(w);
        true
    }

    fn arrive(&self, w: &mut World, e: &Entrance) -> bool {
        let Some([x, y, _]) = self.return_pose(e) else {
            return false;
        };
        let [lat, lon, _] = super::frame::coordinates(&self.data.borrow(), [x, y, 0.]);
        let Some(mut v) = self.destination(lat, lon, 1.68, Travel::Walk) else {
            return false;
        };
        let eye = navigation::eye(&v);
        let q = navigation::rotation(&v) * navigation::angles([0., e.heading, 0.]);
        navigation::set_rotation(&mut v, q);
        v.offset = (eye - q.rotate(V::Z) * v.distance).to_array();
        self.land(w, v)
    }

    pub(super) fn crossing(self: &Rc<Self>, w: &mut World, before: &View) {
        if before.travel == Travel::Orbit
            || self.doors.pending.get()
            || w.peek(self.visiting).flatten().is_some()
        {
            return;
        }
        let crossed = {
            let s = self.data.borrow();
            let Some(g) = ground::Ground::at(&s, before) else {
                return;
            };
            let now = navigation::eye(&self.camera.borrow());
            if self.doors.rearm.get() {
                let inside = s.globe.entrances.iter().any(|e| {
                    let p = g.frame.compose(&self.site(e, g.body)).inverse().apply(now);
                    p.z.abs() <= 0.75
                        && p.x.abs() <= e.width * 0.5 + 0.3
                        && (-0.3..=e.height + 0.3).contains(&p.y)
                });
                self.doors.rearm.set(inside);
                return;
            }
            let start = navigation::eye(before);
            first_contact(s.globe.entrances.iter().enumerate().filter_map(|(i, e)| {
                if e.manual_only {
                    return None;
                }
                let inv = g.frame.compose(&self.site(e, g.body)).inverse();
                crossing_time(e, inv.apply(start), inv.apply(now)).map(|t| (i, t))
            }))
        };
        if let Some(i) = crossed {
            self.seek.set(true);
            self.doors.rearm.set(true);
            *self.camera.borrow_mut() = before.clone();
            self.refresh(w);
            self.enter(w, i)
        }
    }

    pub(super) fn hit_door(&self, ray: V) -> Option<usize> {
        let s = self.data.borrow();
        first_contact(self.doors.frames.borrow().iter().filter_map(|f| {
            let e = s.globe.entrances.get(f.index)?;
            let inv = f.site.inverse();
            let range = e.reveal.max(8.);
            crossing_time(e, inv.trans, inv.apply(ray * range)).map(|t| (f.index, t * range))
        }))
    }

    pub(super) fn enter(self: &Rc<Self>, w: &mut World, i: usize) {
        let Some(e) = self.data.borrow().globe.entrances.get(i).cloned() else {
            return;
        };
        if self.doors.pending.get() {
            if e.target == "square" && self.doors.preparing.get() {
                self.doors.queued.set(true);
            }
            return;
        }
        self.stop();
        w.set(self.menu, Menu::None);
        if !e.organ.is_empty() {
            w.set(self.menu, Menu::Confirm(i));
            return;
        }
        let Some(sh) = w.ext::<Shared>() else { return };
        let dest = sh
            .feed
            .borrow()
            .workspaces
            .iter()
            .find(|ws| local(ws, &e, !self.temporary.get()))
            .map(|ws| ws.pid);
        if let Some(dest) = dest {
            if e.target == "square" {
                self.write(w, false, |s| s.globe.entrances[i].target = dest.ulid());
            }
            if host(w, dest).is_some() && (e.arrival[0].abs() > 90. || e.arrival[1].abs() > 180.) {
                w.set(
                    self.message,
                    "Use latitude, longitude and clearance for a globe arrival".into(),
                );
                return;
            }
            let target = host(w, dest);
            if let Some(target) = &target {
                let [lat, lon, z] = e.arrival;
                let travel = if z >= 100. {
                    Travel::Orbit
                } else if z > 1.68 {
                    Travel::Fly
                } else {
                    Travel::Walk
                };
                if !target
                    .destination(lat, lon, z.max(1.68), travel)
                    .is_some_and(|v| target.land(w, v))
                {
                    w.set(self.message,"This entrance has no clear landing. Move the exit or clear the obstruction.".into());
                    return;
                }
            }
            self.remember();
            if dest == self.pid {
                self.refresh(w);
            } else if target.is_some() {
                crate::workspace::show(w, dest);
            } else if !sh
                .adder
                .arrive(self.pid, dest, w.location.output, e.arrival, w.poster())
            {
                w.set(self.message, "Cannot reach this workspace.".into());
            }
        } else if e.target == "square" {
            self.prepare_square(w, i, e, true);
        } else {
            w.set(
                self.message,
                "This portal has no accessible destination".into(),
            );
        }
    }

    fn prepare_square(&self, w: &mut World, i: usize, e: Entrance, enter: bool) {
        let source = self.pid;
        if self.doors.pending.replace(true) {
            return;
        }
        self.doors.preparing.set(true);
        self.doors.queued.set(enter);
        if crate::workspace::create_scoped(
            w,
            "Square",
            self.temporary.get(),
            true,
            Box::new(move |w, stage| {
                if let Some(h) = host(w, source) {
                    h.doors.preparing.set(false);
                    if !h.doors.pending.replace(false) {
                        return;
                    }
                    if let Some(pid) = stage.and_then(|t| crate::workspace::pid_of_stage(w, t))
                        && h.data.borrow().globe.entrances.get(i) == Some(&e)
                    {
                        h.write(w, false, |s| s.globe.entrances[i].target = pid.ulid());
                        if h.doors.queued.replace(false)
                            && h.data.borrow().globe.entrances[i].target == pid.ulid()
                        {
                            h.enter(w, i);
                        }
                    }
                }
            }),
        )
        .is_none()
        {
            self.doors.pending.set(false);
            self.doors.preparing.set(false);
        }
    }

    pub(super) fn inspect(
        self: &Rc<Self>,
        w: &mut World,
        plan: Option<&earth::Plan>,
        camera: &View,
        size: [u32; 2],
        primary: bool,
    ) {
        let Some(plan) = plan else {
            if primary {
                self.doors.clear();
            }
            return;
        };
        let s = self.data.borrow();
        let theme = w.theme_of(self.item);
        use lince_controls::theme::Token;
        self.doors.colours.set(
            [
                Token::SandBackground,
                Token::ControlEdge,
                Token::CanvasBackground,
            ]
            .map(|t| {
                let [r, g, b, _] = theme.colours[t as usize].to_le_bytes();
                u32::from_be_bytes([0, r, g, b])
            }),
        );
        let mut frames = Vec::new();
        let half = (camera.fov.to_radians() * 0.5).tan();
        let aspect = f64::from(size[0]) / f64::from(size[1].max(1));
        let mut request = None;
        let mut budget = window::Budget::default();
        let sh = w.ext::<Shared>();
        for (index, e) in s.globe.entrances.iter().enumerate() {
            let site = plan.frame.compose(&self.site(e, plan.body));
            let centre = site.apply(V::Y * (e.height * 0.5));
            let distance = centre.length();
            if centre.x.abs() > -centre.z * half * aspect + e.width
                || centre.y.abs() > -centre.z * half + e.height
                || distance > plan.range.min(5000.)
                || centre.z >= e.width
                || (!e.two_sided && site.inverse().trans.z < -0.01)
            {
                continue;
            }
            let inv = plan.frame.inverse();
            if (1..12).any(|i| {
                let [lat, lon, z] = plan.body.geographic(inv.apply(centre * (i as f64 / 12.)));
                z < self.height(lat, lon) - 0.1
            }) {
                continue;
            }
            let mut local_target = None;
            let mut shapes = None;
            let mut window = None;
            let area =
                e.width * e.height / (4. * half * half * aspect * distance.powi(2)).max(0.001);
            if self.previews.get()
                && e.depth > 0
                && distance <= e.reveal
                && (e.organ.is_empty()
                    || primary && self.doors.approved.borrow().as_ref() == Some(e))
                && let Some(steps) = budget.admit(area)
            {
                if e.organ.is_empty() {
                    if let Some(sh) = &sh
                        && let Ok(feed) = sh.feed.try_borrow()
                    {
                        if let Some(ws) = feed
                            .workspaces
                            .iter()
                            .find(|ws| local(ws, e, !self.temporary.get()))
                        {
                            local_target = ws.stage.map(|stage| (ws.pid, stage));
                            if let Some(child) = host(w, ws.pid)
                                && ws.pid != self.pid
                            {
                                window = window::preview(
                                    &child,
                                    self.pid,
                                    e,
                                    site.inverse().trans,
                                    (w, &feed),
                                    if self.moving.get() {
                                        steps.min(8)
                                    } else {
                                        steps
                                    },
                                    &mut budget,
                                );
                            }
                            shapes = Some(if window.is_some() {
                                Vec::new()
                            } else {
                                ws.preview
                                    .iter()
                                    .copied()
                                    .filter(|p| inside(e, *p))
                                    .take(64)
                                    .collect()
                            });
                        } else if e.target == "square" {
                            if primary
                                && !self.doors.pending.get()
                                && !self.doors.preparing.replace(true)
                            {
                                let weak = Rc::downgrade(self);
                                let door = e.clone();
                                w.within(w.rt.root(), |w| {
                                    w.after(1, move |w| {
                                        if let Some(h) = weak.upgrade() {
                                            h.doors.preparing.set(false);
                                            if h.data.borrow().globe.entrances.get(index)
                                                == Some(&door)
                                                && !h.doors.pending.get()
                                                && h.doors.frames.borrow().iter().any(|f| {
                                                    f.index == index
                                                        && f.shapes.is_some()
                                                        && f.local.is_none()
                                                })
                                            {
                                                h.prepare_square(w, index, door, false);
                                            }
                                        }
                                    })
                                });
                            }
                            shapes = Some(Vec::new())
                        }
                    }
                } else if self.doors.approved.borrow().as_ref() == Some(e) {
                    request = Some(e.clone());
                    if let Some((key, items)) = &*self.doors.preview.borrow()
                        && key == e
                    {
                        shapes = Some(items.clone());
                    }
                }
            }
            frames.push(Frame {
                index,
                site,
                shapes,
                window,
                local: local_target,
            });
        }
        drop(s);
        if primary {
            if let Some(e) = request {
                if self.doors.epoch.get() == 0 {
                    self.request(w, e)
                }
            } else {
                self.doors.clear();
            }
        }
        *self.doors.frames.borrow_mut() = frames;
    }

    fn request(self: &Rc<Self>, w: &mut World, e: Entrance) {
        let stamp = lince_wire::now_ns().max(1);
        self.doors.epoch.set(stamp);
        let parent = w.kept_scope(self.item);
        let scope = w.new_scope_in(parent);
        let h = self.clone();
        w.within(scope,|w|{
            let panel=Panel::new(w,self.item,Page::Workspace);
            let op=serde_json::json!({"operation":"aperture","workspace":e.target,"arrival":e.arrival,"radius":e.radius});
            panel.call(w,Request::Workspace(Command::Operation{host:e.organ.clone(),op}),move|w,v|{
                if h.doors.epoch.get()!=stamp || v["lease_ms"].as_u64()!=Some(2500)
                || h.doors.approved.borrow().as_ref()!=Some(&e)
                || !h.data.borrow().globe.entrances.contains(&e)
                || lince_wire::now_ns().saturating_sub(stamp)>=2_500_000_000 {return}
                let Some(rows)=v["shapes"].as_array() else{return};
                let shapes=rows.iter().filter_map(|r|{
                    let p=&r["position"];
                    let size=&r["size"];
                    let shape=[p[0].as_f64()?,p[1].as_f64()?,size[0].as_f64()?,size[1].as_f64()?];
                    inside(&e,shape).then_some(shape)
                }).take(64).collect();
                *h.doors.preview.borrow_mut()=Some((e.clone(),shapes));
                h.refresh(w);
            });
            let h=self.clone();
            w.after(2_500_000_000,move|w|{
                if w.rt.scope_alive(scope){ w.dispose(scope); }
                if h.doors.epoch.get()!=stamp{return}
                h.doors.preview.borrow_mut().take();
                h.doors.epoch.set(0);
                h.refresh(w);
            });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn swept_crossing_and_bounded_footprints() {
        let door = Entrance {
            name: "Square".into(),
            target: "square".into(),
            two_sided: false,
            manual_only: false,
            one_way: false,
            organ: String::new(),
            site: [0.; 2],
            arrival: [0.; 3],
            width: 2.,
            height: 3.,
            depth: 2,
            reveal: 4.,
            radius: 10.,
            heading: 0.,
        };
        let contacts = [25., 5., 5.].into_iter().enumerate().filter_map(|(i, d)| {
            crossing_time(&door, V::new(0., 1.68, d), V::new(0., 1.68, d - 30.)).map(|t| (i, t))
        });
        assert_eq!(first_contact(contacts), Some(1));
        assert!(through(&door, V::new(0., 1.68, 5.), V::new(0., 1.68, -25.)));
        assert!(!through(&door, V::new(2., 1., 1.), V::new(2., 1., -1.)));
        assert!(!through(&door, V::new(0., 4., 1.), V::new(0., 4., -1.)));
        assert!(!through(&door, -V::Z, V::Z));
        let reverse = Entrance {
            two_sided: true,
            ..door.clone()
        };
        assert!(through(&reverse, -V::Z, V::Z));
        assert!(!through(&reverse, V::ZERO, V::Z));
        assert!(inside(&door, [2., 2., 3., 3.]));
        assert!(!inside(&door, [8., 0., 5., 5.]));
        assert!(!Entrance { depth: 3, ..door }.valid());
    }
}
