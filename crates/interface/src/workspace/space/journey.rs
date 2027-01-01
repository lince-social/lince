use super::*;
use lince_component_hosts::Journey;
use lince_content::{
    image::ImageFit,
    rows::{NodeIdx, NodeKind},
    runs::RunState,
    style::{Dir, LayoutStyle as Layout, Visual, rgba},
};
use lince_controls::look;
use lince_map::{Bounds, Camera, Coordinate};
use lince_spaces::map::{
    castle::{Answer, Task, VIEW},
    feed::{Page, Scope},
};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Default, PartialEq)]
pub(super) struct Overlay {
    pub selected: Option<usize>,
    pub stops: Vec<Coordinate>,
    pub path: Arc<[Coordinate]>,
    pub live: Option<(Coordinate, Instant)>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Pin {
    source: String,
    records: Vec<String>,
    points: Vec<Coordinate>,
    path: Arc<[Coordinate]>,
}

pub(crate) fn pin_key(pid: Pid) -> Text {
    format!("earth.pin.{}", pid.ulid()).into()
}

fn references(pin: &Pin) -> Option<Text> {
    let value = serde_json::to_string(&(&pin.source, &pin.records)).ok()?;
    restore(&value).map(|_| value.into())
}

pub(super) fn restore(raw: &str) -> Option<Pin> {
    if raw.len() > 32768 {
        return None;
    }
    let (source, records): (String, Vec<String>) = serde_json::from_str(raw).ok()?;
    if source.is_empty()
        || !(1..=64).contains(&records.len())
        || records.iter().any(String::is_empty)
    {
        return None;
    }
    Some(Pin {
        source,
        records,
        points: vec![],
        path: Arc::default(),
    })
}

pub(super) fn remember(w: &mut World, h: &Surface, pin: Option<Pin>) -> bool {
    let raw = pin.as_ref().and_then(references);
    if pin.is_some() && raw.is_none() {
        return false;
    }
    if !h.temporary.get()
        && !h.adder.record(vec![SceneOp::Setting {
            pid: Pid::NIL,
            key: pin_key(h.pid),
            value: raw.clone().map(Value::Text),
        }])
    {
        return false;
    }
    if let Some(sh) = w.ext::<Shared>()
        && let Some(ws) = sh
            .feed
            .borrow_mut()
            .workspaces
            .iter_mut()
            .find(|s| s.pid == h.pid)
    {
        ws.earth_pin = raw;
    }
    w.set(h.pin, pin);
    true
}

struct Subscription {
    scope: lince_content::reactive::ScopeId,
    page: Signal<Arc<Page>>,
    users: usize,
}

#[derive(Default)]
struct Subscriptions(RefCell<std::collections::HashMap<String, Subscription>>);

pub(super) fn install(w: &mut World) {
    w.set_ext(Rc::new(Subscriptions::default()));
    w.set_ext(Rc::new(lince_component_hosts::JourneyMap(Rc::new(mount))));
}

fn earth(w: &World) -> Option<Rc<Surface>> {
    let all = w.ext::<Surfaces>()?;
    let active = w.ext::<Shared>()?.feed.borrow().active;
    let hosts = all.mounted.borrow();
    let mut available = hosts
        .iter()
        .filter(|h| h.data.borrow().nodes.iter().any(|n| !n.land.is_empty()));
    available
        .clone()
        .find(|h| h.pid == active)
        .or_else(|| available.next())
        .cloned()
}

pub(super) struct Projection {
    item: ItemId,
    select: Signal<Option<usize>>,
    pub geometry: Overlay,
}

pub(super) fn select_stop(
    w: &mut World,
    h: &Surface,
    ray: V,
    height: f32,
    ground: [f64; 3],
) -> bool {
    let journey = h.journey.borrow();
    let Some(j) = journey.as_ref() else {
        return false;
    };
    let s = h.data.borrow();
    let view = h.camera.borrow();
    let Some(g) = ground::Ground::at(&s, &view) else {
        return false;
    };
    let distance = (g.frame.apply(g.body.site(ground).trans) - navigation::eye(&view)).length();
    let focal = 0.5 * f64::from(height) / (view.fov.to_radians() * 0.5).tan();
    let hits = j.geometry.stops.iter().enumerate().filter_map(|(i, p)| {
        let z = h.height(p.latitude, p.longitude);
        let point = g
            .frame
            .apply(g.body.site([p.latitude, p.longitude, z]).trans);
        let local = navigation::rotation(&view)
            .conjugate()
            .rotate(point - navigation::eye(&view));
        let depth = local.dot(ray);
        let error = (local - ray * depth).length();
        let tolerance = (depth * 12. / focal).max(0.45);
        (depth > 0.
            && depth < distance + tolerance
            && error <= tolerance
            && depth <= h.earth.borrow().range
            && !h.doors.obscures(&s, local))
        .then_some((i, error))
    });
    let Some((index, _)) = hits.min_by(|a, b| a.1.total_cmp(&b.1)) else {
        return false;
    };
    if w.peek(j.select).is_none() {
        return false;
    }
    w.set(j.select, Some(index));
    true
}

type Selection = Signal<Option<usize>>;
fn project(w: &mut World, item: ItemId, overlay: Option<(Overlay, Selection)>) {
    let Some(all) = w.ext::<Surfaces>() else {
        return;
    };
    let target = overlay.as_ref().and_then(|_| earth(w));
    for h in all.mounted.borrow().iter() {
        if target.as_ref().is_some_and(|t| t.pid == h.pid) {
            *h.journey.borrow_mut() = overlay.clone().map(|(geometry, select)| Projection {
                item,
                geometry,
                select,
            });
        } else if h.journey.borrow().as_ref().is_some_and(|j| j.item == item) {
            h.journey.borrow_mut().take();
        } else {
            continue;
        }
        h.refresh(w);
    }
}

fn mount(w: &mut World, root: NodeIdx, item: ItemId, person: String, legs: Vec<Journey>) {
    if legs.is_empty() {
        look::label(
            w,
            root,
            14.,
            rgba(156, 156, 165, 255),
            "No disclosed itinerary",
        );
        return;
    }
    let selected = w.signal(0usize);
    if legs.len() > 1 {
        for i in 0..legs.len() {
            look::button(w, root, &format!("Promise {}", i + 1), move |w| {
                w.set(selected, i)
            });
        }
    }
    w.effect(move |w| {
        let journey = legs[w.get(selected)].clone();
        w.untrack(|w| watch(w, root, item, person.clone(), journey));
    });
}

fn feed(w: &mut World, scope: Scope) -> Signal<Arc<Page>> {
    let Ok(key) = serde_json::to_string(&Task::Feed(scope)) else {
        return w.signal(Arc::new(Page::default()));
    };
    let Some(hub) = w.ext::<Subscriptions>() else {
        return w.signal(Arc::new(Page::default()));
    };
    let mut table = hub.0.borrow_mut();
    let entry = table.entry(key.clone()).or_insert_with(|| {
        let scope = w.new_scope_in(w.rt.root());
        let page = w.within(scope, |w| {
            let page = w.signal(Arc::new(Page::default()));
            let id = w.run(None, None, &format!("{VIEW}{key}"));
            w.on_cleanup(move |w| w.forget_run(id));
            w.effect(move |w| {
                let state = w.run_state(id);
                let p = state
                    .as_ref()
                    .and_then(|r| {
                        if matches!(r, RunState::Failed(_)) {
                            return None;
                        }
                        r.reply()
                            .or_else(|| r.progress().and_then(|p| p.partial.as_ref()))
                    })
                    .and_then(|r| r.get::<Arc<Page>>())
                    .cloned()
                    .unwrap_or_default();
                w.set(page, p);
            });
            page
        });
        Subscription {
            scope,
            page,
            users: 0,
        }
    });
    entry.users += 1;
    let page = entry.page;
    drop(table);
    w.on_cleanup(move |w| {
        let mut table = hub.0.borrow_mut();
        let Some(entry) = table.get_mut(&key) else {
            return;
        };
        entry.users -= 1;
        if entry.users == 0
            && let Some(old) = table.remove(&key)
        {
            drop(table);
            w.dispose(old.scope);
        }
    });
    page
}

fn ordered(records: &[String], page: &Page) -> Vec<Option<Coordinate>> {
    records
        .iter()
        .map(|uid| {
            let mut matches = page.markers.iter().filter(|m| !m.live && m.record == *uid);
            let m = matches.next()?;
            (m.radius.is_none() && matches.next().is_none() && m.point.valid()).then_some(m.point)
        })
        .collect()
}

fn saved_scope(source: String, records: Vec<String>) -> Scope {
    Scope {
        person: source,
        records,
        live: false,
        saved: true,
        query: None,
        after: None,
        authority: None,
        invitation: None,
        bounds: Bounds {
            west: -180.,
            south: -90.,
            east: 180.,
            north: 90.,
        },
    }
}

pub(super) fn pins(w: &mut World, h: &Rc<Surface>) {
    let c = h.clone();
    w.effect(move |w| {
        c.pinned.borrow_mut().take();
        c.refresh(w);
        let Some(pin) = w.get(c.pin) else { return };
        if w.item_demand(c.item).0 == lince_wire::Lod::Hidden {
            return;
        }
        let page = feed(w, saved_scope(pin.source, pin.records.clone()));
        let h = c.clone();
        w.effect(move |w| {
            let resolved = ordered(&pin.records, w.get(page).as_ref());
            let complete = resolved.iter().all(Option::is_some);
            let stops: Vec<_> = resolved.into_iter().flatten().collect();
            let path = if complete && stops == pin.points {
                pin.path.clone()
            } else {
                Arc::default()
            };
            *h.pinned.borrow_mut() = (!stops.is_empty()).then_some(Overlay {
                selected: None,
                stops,
                path,
                live: None,
            });
            h.refresh(w);
        });
    });
}

fn precise_fix(page: &Page, record: &str, now: Instant) -> Option<(Coordinate, Instant)> {
    let mut candidates = page
        .markers
        .iter()
        .filter(|m| m.live && m.record == record && m.until.is_some_and(|t| t > now));
    let m = candidates.next()?;
    (m.point.valid() && m.radius.is_none() && candidates.next().is_none())
        .then_some((m.point, m.until?))
}

fn watch(w: &mut World, root: NodeIdx, item: ItemId, person: String, journey: Journey) {
    let Journey {
        stops: records,
        tracking,
    } = journey;
    let dashboard = w.signal(false);
    let globe = w.signal(false);
    let follow = w.signal(false);
    let row = look::row(w, root, 5.);
    for (label, sig) in [
        ("In dashboard", dashboard),
        ("On Earth", globe),
        ("Follow", follow),
    ] {
        if sig.id == follow.id && tracking.is_none() {
            continue;
        }
        look::button(w, row, label, move |w| {
            let on = !w.peek(sig).unwrap_or(false);
            w.set(sig, on);
            if sig.id == follow.id && on {
                w.set(globe, true)
            }
            if sig.id == globe.id && !on {
                w.set(follow, false)
            }
        });
    }
    let mut scope = saved_scope(person.clone(), records.clone());
    w.on_cleanup(move |w| project(w, item, None));
    let page = feed(w, scope.clone());
    let order = records.clone();
    let saved = w.memo(move |w| ordered(&order, w.get(page).as_ref()));
    let live = w.signal(None::<(Coordinate, Instant)>);
    if let Some(record) = tracking {
        scope.live = true;
        scope.saved = false;
        scope.records = vec![record.clone()];
        w.effect(move |w| {
            w.set(live, None);
            if !w.get(follow) {
                return;
            }
            let page = feed(w, scope.clone());
            let record = record.clone();
            w.effect(move |w| {
                let fix = precise_fix(w.get(page).as_ref(), &record, Instant::now());
                w.set(live, fix);
                if let Some((_, until)) = fix {
                    let delay = until.saturating_duration_since(Instant::now()).as_nanos() as u64;
                    w.after(delay, move |w| {
                        if w.peek(live) == Some(fix) {
                            w.set(live, None);
                        }
                    });
                }
            });
        });
    }
    w.effect(move |w| {
        let stops = w.read(saved);
        let complete = stops.iter().copied().collect::<Option<Vec<_>>>();
        let coords = stops.into_iter().flatten().collect::<Vec<_>>();
        let selected = w.signal(None::<usize>);
        let status = w.signal(String::new());
        let path = w.signal(Arc::<[Coordinate]>::default());
        let ink = w.theme_of(item).colours[1];
        if let Some(stops) = complete {
            let job = Rc::new(RefCell::new(None::<tokio::task::JoinHandle<()>>));
            let abort = job.clone();
            w.on_cleanup(move |_| {
                if let Some(j) = abort.borrow_mut().take() {
                    j.abort()
                }
            });
            look::button(w, root, "Route via configured provider", move |w| {
                let Some(src) = w.ext::<earth::Sources>() else {
                    return;
                };
                if job.borrow().as_ref().is_some_and(|j| !j.is_finished()) {
                    return;
                }
                let maps = src.0.clone();
                let poster = w.poster();
                let stops = stops.clone();
                w.set(status, "Routing…".into());
                *job.borrow_mut() = Some(src.1.spawn(async move {
                    let result = maps.itinerary(&stops).await;
                    poster.post(move |w| {
                        if w.peek(path).is_none() {
                            return;
                        }
                        match result {
                            Ok((points, credits)) => {
                                w.set(path, points.into());
                                w.set(status, credits);
                            }
                            Err(e) => {
                                w.set(status, e);
                                w.set(path, Arc::default());
                            }
                        }
                    });
                }));
            });
        } else {
            look::label(
                w,
                root,
                13.,
                ink,
                "Missing or approximate stop · road routing unavailable",
            );
        }
        look::value_label(
            w,
            root,
            Layout::default(),
            13.,
            ink,
            "Itinerary",
            move |w| Arc::from(w.get(status)),
        );
        if !coords.is_empty() {
            let source = person.clone();
            let records = records.clone();
            let points = coords.clone();
            look::button(w, root, "Pin this journey", move |w| {
                let Some(h) = earth(w) else {
                    w.set(status, "Open an Earth workspace first".into());
                    return;
                };
                let path = w.peek(path).unwrap_or_default();
                if !remember(
                    w,
                    &h,
                    Some(Pin {
                        source: source.clone(),
                        records: records.clone(),
                        points: points.clone(),
                        path,
                    }),
                ) {
                    w.set(status, "Could not save these stops in Earth".into());
                    return;
                }
                w.set(status, "Pinned in Earth · remove under Layers".into());
            });
        }
        if !coords.is_empty() {
            let stops = coords.clone();
            look::button(w, root, "Locate on Earth", move |w| {
                w.set(globe, true);
                let c = stops[w.peek(selected).flatten().unwrap_or(0)];
                if let Some(h) = earth(w) {
                    h.goto(w, c.latitude, c.longitude, 1700., Travel::Orbit);
                    h.adder.show(h.pid, None, None);
                } else {
                    w.set(status, "Open an Earth workspace first".into())
                }
            });
        }
        let last = Cell::new(None::<Coordinate>);
        w.effect(move |w| {
            w.track_theme();
            let overlay = Overlay {
                selected: None,
                stops: coords.clone(),
                path: w.get(path),
                live: w.get(live),
            };
            let on = w.get(globe);
            let track = w.get(follow);
            let shown = w.get(dashboard);
            let state = format!(
                "{} stops · Dashboard {} · Earth {}",
                overlay.stops.len(),
                if shown { "on" } else { "off" },
                if on { "on" } else { "off" }
            );
            look::label(w, root, 13., ink, &state);
            if track {
                look::label(
                    w,
                    root,
                    13.,
                    ink,
                    if overlay.live.is_some() {
                        "Following live location"
                    } else {
                        "Following · waiting for a precise live location"
                    },
                );
            } else {
                last.set(None);
            }
            if on && earth(w).is_none() {
                look::label(w, root, 13., ink, "Open an Earth workspace first");
            }
            if track
                && let Some((fix, _)) = overlay.live
                && last.replace(Some(fix)) != Some(fix)
                && let Some(h) = earth(w)
            {
                h.goto(w, fix.latitude, fix.longitude, 600., Travel::Orbit);
            }
            if shown {
                dashboard_map(w, root, item, &overlay, selected);
            }
            w.effect(move |w| {
                let choice = w.get(selected);
                if let Some(index) = choice {
                    look::label(w, root, 13., ink, &format!("Selected stop {}", index + 1));
                }
                project(
                    w,
                    item,
                    on.then(|| {
                        (
                            Overlay {
                                selected: choice,
                                ..overlay.clone()
                            },
                            selected,
                        )
                    }),
                );
            });
        });
    });
}

fn frame(points: &[Coordinate]) -> Camera {
    let mut lo = [0.5, 1.];
    let mut hi = [-0.5, 0.];
    let x = points[0].normalized()[0];
    for c in points {
        let [a, b] = c.normalized();
        for (i, v) in [((a - x + 0.5).rem_euclid(1.) - 0.5), b]
            .into_iter()
            .enumerate()
        {
            lo[i] = v.min(lo[i]);
            hi[i] = v.max(hi[i]);
        }
    }
    Camera {
        center: Coordinate::from_normalized(x + (lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5),
        zoom: (1.1 / (hi[0] - lo[0]).max(1.7 * (hi[1] - lo[1])).max(1e-7))
            .log2()
            .clamp(0., 17.),
    }
}

fn dashboard_map(
    w: &mut World,
    root: NodeIdx,
    item: ItemId,
    o: &Overlay,
    selected: Signal<Option<usize>>,
) {
    let mut points = o.stops.clone();
    if let Some((p, _)) = o.live {
        points.push(p)
    }
    if points.is_empty() {
        return;
    }
    let count = points.len();
    points.extend(o.path.iter().copied());
    let camera = frame(&points);
    let size = [360, 218];
    let colours = w.theme_of(item).colours;
    let task = Task::Paint {
        camera,
        size,
        colours: [colours[0], colours[1], colours[2]],
        route: o.path.to_vec(),
    };
    let Ok(json) = serde_json::to_string(&task) else {
        return;
    };
    let id = w.run(Some(item), None, &format!("{VIEW}{json}"));
    w.on_cleanup(move |w| w.forget_run(id));
    let live = o.live.is_some();
    w.effect(move |w| {
        let Some(state) = w.run_state(id) else { return };
        if let RunState::Failed(e) = &state {
            look::label(w, root, 13., colours[1], e);
            return;
        }
        let Some(Answer::Picture(picture)) = state
            .reply()
            .or_else(|| state.progress().and_then(|p| p.partial.as_ref()))
            .and_then(|r| r.get::<Answer>())
        else {
            return;
        };
        let pane = w.node(
            root,
            NodeKind::Box,
            Layout {
                dir: Dir::Free,
                ..Layout::default()
            }
            .fixed(360., 218.)
            .clip(),
            Visual::NONE,
        );
        let key = w.image_from_bytes(picture.png.clone());
        w.image(
            pane,
            Layout::default().fixed(360., 218.),
            Visual::NONE,
            key,
            ImageFit::Fill,
        );
        let choice = w.get(selected);
        for (i, p) in points.iter().take(count).enumerate() {
            let [x, y] = camera.screen(*p, [360., 218.]);
            let tag = w.node(
                pane,
                NodeKind::Box,
                Layout {
                    free_pos: [x as f32 - 8., y as f32 - 8.],
                    ..Layout::column()
                }
                .pad(4.),
                Visual {
                    fill: if choice == Some(i) {
                        colours[1]
                    } else {
                        colours[2]
                    },
                    radius: 10.,
                    ..Visual::NONE
                },
            );
            if !live || i + 1 < count {
                look::make_button(
                    w,
                    tag,
                    Some(format!("Select stop {}", i + 1).into()),
                    move |w| w.set(selected, Some(i)),
                );
            }
            look::label(
                w,
                tag,
                12.,
                colours[0],
                &if live && i + 1 == count {
                    "●".into()
                } else {
                    (i + 1).to_string()
                },
            );
        }
        look::label(
            w,
            root,
            11.,
            colours[1],
            "© OpenStreetMap contributors · VersaTiles",
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_unique_precise_unexpired_fix_from_the_chosen_record_can_move_the_camera() {
        use lince_spaces::map::feed::Marker;
        let now = Instant::now();
        let until = now + std::time::Duration::from_secs(5);
        let point = Coordinate {
            latitude: -30.,
            longitude: -51.,
        };
        let marker = Marker {
            record: "vehicle".into(),
            point,
            radius: None,
            live: true,
            until: Some(until),
        };
        let mut page = Page::default();
        page.markers.push(Marker {
            record: "destination".into(),
            ..marker.clone()
        });
        assert_eq!(precise_fix(&page, "vehicle", now), None);
        page.markers.push(marker.clone());
        assert_eq!(precise_fix(&page, "vehicle", now), Some((point, until)));
        assert_eq!(precise_fix(&page, "vehicle", until), None);
        page.markers.push(marker);
        assert_eq!(precise_fix(&page, "vehicle", now), None);
        page.markers.pop();
        page.markers[1].radius = Some(500);
        assert_eq!(precise_fix(&page, "vehicle", now), None);
    }

    #[test]
    fn stops_keep_the_transfer_order_and_do_not_bridge_revoked_locations() {
        use lince_spaces::map::feed::Marker;
        let marker = |name: &str, longitude| Marker {
            record: name.into(),
            point: Coordinate {
                latitude: 0.,
                longitude,
            },
            radius: None,
            live: false,
            until: None,
        };
        let mut page = Page::default();
        let records = ["a", "b", "c"].map(str::to_owned);
        let (a, b, c) = (marker("a", 1.), marker("b", 2.), marker("c", 3.));
        page.markers = vec![c.clone(), a.clone()];
        assert_eq!(
            ordered(&records, &page),
            [Some(a.point), None, Some(c.point)]
        );
        page.markers.push(b.clone());
        assert_eq!(ordered(&records, &page)[1], Some(b.point));
        page.markers.push(b);
        assert_eq!(ordered(&records, &page)[1], None);
    }

    #[test]
    fn dashboard_frames_both_sides_of_the_dateline() {
        let points = [179.98, -179.98].map(|longitude| Coordinate {
            latitude: 12.,
            longitude,
        });
        let cam = frame(&points);
        assert!(cam.valid() && cam.zoom > 10.);
        assert!(
            points
                .iter()
                .all(|p| (0.0..360.).contains(&cam.screen(*p, [360., 218.])[0]))
        );
    }
}

#[test]
fn pins_restore_identifiers_only_and_bound_the_authorization_request() {
    let mut pin = Pin {
        source: "person".into(),
        records: (0..64).map(|i| format!("stop-{i}")).collect(),
        points: vec![Coordinate {
            latitude: 51.1789,
            longitude: -1.8262,
        }],
        path: Arc::from([Coordinate {
            latitude: 51.1789,
            longitude: -1.8262,
        }]),
    };
    let raw = references(&pin).unwrap();
    assert!(!raw.contains("51.1789"));
    let fresh = restore(&raw).unwrap();
    assert_eq!(fresh.records, pin.records);
    assert!(fresh.points.is_empty() && fresh.path.is_empty());
    pin.records.push("excess".into());
    assert!(references(&pin).is_none());
    assert!(restore(r#"["person", []]"#).is_none());
}
