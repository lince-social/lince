//! Provider requests and region preparation are independent of the map's tile fetches.
use super::{castle::Castle, *};
use lince_content::{rows::NodeKind, style::Visual};
use lince_map::{
    Coordinate,
    navigation::{Mode, Place, Route, Settings},
    region::Definition,
};

pub const PREFIX: &str = "spaces.map.navigation ";
#[derive(Serialize, Deserialize)]
pub enum Command {
    Load,
    Save {
        revision: u64,
        geocoder: String,
        router: String,
        credits: String,
        online: bool,
        interval: u64,
        index: Option<String>,
        clear_index: bool,
    },
    Search(String),
    Reverse(Coordinate),
    Route {
        start: Coordinate,
        end: Coordinate,
        mode: Mode,
    },
    Region {
        definition: Definition,
        parent: String,
        name: String,
    },
}
#[derive(Clone, Copy)]
enum Endpoint {
    Geocoder,
    Router,
}

impl Endpoint {
    fn save(self, revision: u64, saved: &Settings, url: String) -> Command {
        let (geocoder, router) = match self {
            Self::Geocoder => (url, saved.router.clone()),
            Self::Router => (saved.geocoder.clone(), url),
        };
        Command::Save {
            revision,
            geocoder,
            router,
            credits: saved.credits.clone(),
            online: saved.online,
            interval: saved.minimum_interval_ms,
            index: None,
            clear_index: false,
        }
    }
}

pub enum Answer {
    Settings { revision: u64, settings: Settings },
    Places(Vec<Place>),
    Route(Route),
    Region(String),
}
#[derive(Clone, Copy)]
enum Pick {
    Index,
    Output,
}
pub(super) struct Navigation {
    open: Signal<bool>,
    pub route: Signal<Arc<Vec<Coordinate>>>,
    pub settings: Signal<bool>,
    endpoints: Cell<[Option<Coordinate>; 2]>,
    mode: Signal<Mode>,
    results: Signal<Arc<Vec<Place>>>,
    status: Signal<Arc<str>>,
    snapshot: RefCell<Option<(u64, Settings)>>,
    job: Signal<Option<MutationId>>,
    picker: Cell<Option<Pick>>,
    index: RefCell<Option<String>>,
    clear: Cell<bool>,
    output: RefCell<Option<String>>,
    generation: Cell<u64>,
}
impl Navigation {
    pub fn new(w: &mut World) -> Self {
        Self {
            open: w.signal(false),
            route: w.signal(Arc::new(vec![])),
            settings: w.signal(false),
            endpoints: Cell::new([None; 2]),
            mode: w.signal(Mode::Driving),
            results: w.signal(Arc::new(vec![])),
            status: w.signal("".into()),
            snapshot: Default::default(),
            job: w.signal(None),
            picker: Cell::new(None),
            index: Default::default(),
            clear: Cell::new(false),
            output: Default::default(),
            generation: Cell::new(0),
        }
    }
    fn cancel(&self, w: &mut World) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(id) = w.peek(self.job).flatten() {
            w.forget_run(id);
            w.set(self.job, None);
        }
    }
    pub fn clear_route(&self, w: &mut World) {
        self.cancel(w);
        self.endpoints.set([None; 2]);
        w.set(self.status, "".into());
        w.set(self.route, Arc::new(vec![]));
        w.set(self.results, Arc::new(vec![]));
    }
}
impl Castle {
    pub fn navigation_ready(&self, w: &World, command: &Command) -> bool {
        let n = &self.navigation;
        w.peek(n.job) == Some(None) && match command {
            Command::Save {revision, ..} => n.snapshot.borrow().as_ref()
                .is_some_and(|(current,_)| current == revision),
            _ => true,
        }
    }

    pub fn nav_job(self: &Rc<Self>, w: &mut World, command: Command, fields: Option<[NodeIdx; 5]>) {
        let Some((command, fields)) = crate::behavior::review(w, self.item, self, (command,fields)) else { return };
        let n = &self.navigation;
        n.cancel(w);
        let generation = n.generation.get();
        let Ok(s) = serde_json::to_string(&command) else {
            return;
        };
        let id = w.run(Some(self.item), None, &format!("{PREFIX}{s}"));
        w.set(n.job, Some(id));
        let before = fields.map(|nodes| nodes.map(|f| look::field_text(w, f)));
        let panel = self.clone();
        w.on_run_end(id, move |w, state| {
            let n = &panel.navigation;
            if generation != n.generation.get() {
                return;
            }
            w.set(n.job, None);
            let note: Arc<str> = match state.reply().and_then(|r| r.get::<Answer>()) {
                Some(Answer::Settings { revision, settings }) => {
                    if let (Some(nodes), Some(before)) = (fields, before) {
                        let values = [
                            settings.geocoder.clone(),
                            settings.router.clone(),
                            settings.credits.clone(),
                            settings.online.to_string(),
                            settings.minimum_interval_ms.to_string(),
                        ];
                        for (i, field) in nodes.into_iter().enumerate() {
                            if look::field_text(w, field) == before[i] {
                                w.set_field_text(field, &values[i]);
                            }
                        }
                        n.index.take();
                        n.clear.set(false);
                    }
                    n.snapshot.replace(Some((*revision, settings.clone())));
                    format!(
                        "Provider settings · local index {}",
                        if settings.places.as_os_str().is_empty() {
                            "none".into()
                        } else {
                            settings.places.display().to_string()
                        }
                    )
                    .into()
                }
                Some(Answer::Places(places)) => {
                    w.set(n.results, Arc::new(places.clone()));
                    format!("{} matching places", places.len()).into()
                }
                Some(Answer::Route(route)) => {
                    w.set(n.route, Arc::new(route.points.clone()));
                    format!(
                        "{:.1} km · {:.0} min · {} · {}",
                        route.distance_metres / 1000.,
                        route.duration_seconds / 60.,
                        route.calculated_at,
                        route.credits
                    )
                    .into()
                }
                Some(Answer::Region(note)) => note.as_str().into(),
                None => match state {
                    RunState::Failed(e) => e.clone(),
                    _ => "Request stopped".into(),
                },
            };
            w.set(n.status, note);
            w.forget_run(id);
        });
    }
    /// "Search / directions" in the controls row.
    pub(super) fn navigation_button(self: &Rc<Self>, w: &mut World, row: NodeIdx) -> Signal<bool> {
        let open = self.navigation.open;
        let b = crate::parts::button(w, row, "Search / directions", false, move |w| {
            let value = !w.get(open);
            w.set(open, value);
        });
        w.effect(move |w| {
            let on = w.get(open);
            w.untrack(|w| w.set_visual(b, crate::parts::visual(on)));
        });
        open
    }
    /// The search and directions panel, while open, in its own place under the controls.
    pub(super) fn navigation_panel_in(
        self: &Rc<Self>,
        w: &mut World,
        body: NodeIdx,
        open: Signal<bool>,
    ) {
        let parent = w.node(
            body,
            NodeKind::Box,
            LayoutStyle::column().w(Sizing::Fill(1.)).gap(8.),
            Visual::NONE,
        );
        let c = self.clone();
        w.effect(move |w| {
            if w.get(open) {
                w.untrack(|w| c.navigation_panel(w, parent));
            }
        });
    }
    fn navigation_panel(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let n = &self.navigation;
        let field = |w: &mut World, parent, label: &str, text: &str| {
            crate::parts::field(w, parent, label, text, 4096)
        };
        let open = n.open;
        crate::parts::button(w, parent, "Close search / directions", false, move |w| {
            w.set(open, false)
        });
        look::paragraph(
            w,
            parent,
            crate::parts::CAPTION,
            look::INK,
            "Search changes nothing until you choose and save a place. Route endpoints use the visible map point.",
        );
        let query = field(w, parent, "Place search", "");
        let ctl = crate::parts::row(w, parent);
        let p = self.clone();
        crate::parts::button(w, ctl, "Search", false, move |w| {
            let text = look::field_text(w, query);
            p.nav_job(w, Command::Search(text), None);
        });
        let p = self.clone();
        crate::parts::button(w, ctl, "Name map point", false, move |w| {
            let pt = p.map_point(w);
            p.nav_job(w, Command::Reverse(pt), None);
        });
        for (i, label) in ["Use point as start", "Use point as destination"]
            .into_iter()
            .enumerate()
        {
            let p = self.clone();
            crate::parts::button(w, ctl, label, false, move |w| {
                let n = &p.navigation;
                n.cancel(w);
                let mut ends = n.endpoints.get();
                let pt = p.map_point(w);
                ends[i] = Some(pt);
                n.endpoints.set(ends);
                w.set(n.route, Arc::new(vec![]));
                w.set(
                    n.status,
                    format!("{label} · {:.5}, {:.5}", pt.latitude, pt.longitude).into(),
                );
            });
        }
        let ctl = crate::parts::row(w, parent);
        let mode = n.mode;
        let p = self.clone();
        w.effect(move |w| {
            let m = w.get(mode);
            let p = p.clone();
            crate::parts::button(w, ctl, &format!("Travel mode · {m:?}"), false, move |w| {
                p.navigation.cancel(w);
                w.set(p.navigation.route, Arc::new(vec![]));
                w.set(
                    mode,
                    match m {
                        Mode::Driving => Mode::Cycling,
                        Mode::Cycling => Mode::Walking,
                        Mode::Walking => Mode::Driving,
                    },
                );
            });
        });
        let p = self.clone();
        crate::parts::button(w, ctl, "Find route", false, move |w| {
            if let [Some(start), Some(end)] = p.navigation.endpoints.get() {
                let mode = w.get(p.navigation.mode);
                p.nav_job(w, Command::Route { start, end, mode }, None);
            } else {
                w.set(
                    p.navigation.status,
                    "Choose a start and a destination".into(),
                );
            }
        });
        let p = self.clone();
        crate::parts::button(w, ctl, "Cancel / clear", false, move |w| {
            p.navigation.clear_route(w)
        });
        let sig = n.settings;
        crate::parts::button(w, ctl, "Providers / regional packs", false, move |w| {
            let v = !w.get(sig);
            w.set(sig, v);
        });
        let p = self.clone();
        w.effect(move |w| {
            if !w.get(sig) {
                return;
            }
            let parent = look::column(w, parent, 8.);
            w.part_key(parent, "geist-authority");
            let fields = [
                "Geocoding base URL (Nominatim)",
                "Routing base URL (OSRM)",
                "Provider/data credits",
                "Allow provider requests (true/false)",
                "Minimum provider request interval (milliseconds)",
            ]
            .map(|label| field(w, parent, label, ""));
            let row = crate::parts::row(w, parent);
            for (label, endpoint, field) in [
                ("Save geocoding URL", Endpoint::Geocoder, fields[0]),
                ("Save routing URL", Endpoint::Router, fields[1]),
            ] {
                let panel = p.clone();
                crate::parts::button(w, row, label, false, move |w| {
                    let n = &panel.navigation;
                    let Some((revision, saved)) = n.snapshot.borrow().clone() else {
                        w.set(n.status, "Load provider settings before saving".into());
                        return;
                    };
                    // Leave other edits, including a pending index selection, in the form.
                    let command = endpoint.save(revision, &saved, look::field_text(w, field));
                    panel.nav_job(w, command, None);
                });
            }
            let row = crate::parts::row(w, parent);
            let p2 = p.clone();
            crate::parts::button(w, row, "Choose local place index", false, move |w| {
                p2.navigation.picker.set(Some(Pick::Index));
                w.pick_file(p2.item, FileMode::Read, FileScope::File, false);
            });
            let p2 = p.clone();
            crate::parts::button(w, row, "Clear local index", false, move |w| {
                p2.navigation.index.take();
                p2.navigation.clear.set(true);
                w.set(
                    p2.navigation.status,
                    "Local index will be removed on save".into(),
                );
            });
            let p2 = p.clone();
            crate::parts::button(w, row, "Save providers", false, move |w| {
                let n = &p2.navigation;
                let Some(revision) = n.snapshot.borrow().as_ref().map(|s| s.0) else {
                    w.set(n.status, "Load provider settings before saving".into());
                    return;
                };
                let [geocoder, router, credits, online, interval] =
                    fields.map(|f| look::field_text(w, f));
                let (Ok(online), Ok(interval)) = (online.parse(), interval.parse()) else {
                    w.set(
                        n.status,
                        "Enter true/false and a whole interval in milliseconds".into(),
                    );
                    return;
                };
                p2.nav_job(
                    w,
                    Command::Save {
                        revision,
                        geocoder,
                        router,
                        credits,
                        online,
                        interval,
                        index: n.index.borrow().clone(),
                        clear_index: n.clear.get(),
                    },
                    Some(fields),
                );
            });
            let regional = [
                ("Regional dataset name", "my-region"),
                ("Regional data date", ""),
                ("Regional original source", ""),
                ("Regional data license", ""),
                ("Regional credits", ""),
                ("New pack directory name", "my-region"),
                ("Regional minimum zoom", "0"),
                ("Regional maximum zoom", "14"),
            ]
            .map(|(label, v)| field(w, parent, label, v));
            let p2 = p.clone();
            crate::parts::button(w, parent, "Choose output folder", false, move |w| {
                p2.navigation.picker.set(Some(Pick::Output));
                w.pick_file(p2.item, FileMode::ReadWrite, FileScope::Folder, false);
            });
            let p2 = p.clone();
            crate::parts::button(w, parent, "Prepare selected region", false, move |w| {
                let n = &p2.navigation;
                let Some(parent) = n.output.borrow().clone() else {
                    w.set(n.status, "Choose an output folder".into());
                    return;
                };
                let Some(coverage) = w.get(p2.selection) else {
                    w.set(n.status, "Draw the region on the map".into());
                    return;
                };
                let [dataset, date, source, license, credits, name, min, max] =
                    regional.map(|f| look::field_text(w, f));
                let (Ok(min_zoom), Ok(max_zoom)) = (min.parse(), max.parse()) else {
                    w.set(n.status, "Enter whole zoom levels".into());
                    return;
                };
                let definition = Definition {
                    dataset,
                    date,
                    source,
                    license,
                    credits,
                    coverage,
                    min_zoom,
                    max_zoom,
                };
                p2.nav_job(
                    w,
                    Command::Region {
                        definition,
                        parent,
                        name,
                    },
                    None,
                );
            });
            let p2 = p.clone();
            w.on_shell(Rc::new(move |w, event| match event {
                ShellEvent::FileGranted { item, grants } if *item == p2.item => {
                    if let (Some(pick), Some(g)) = (p2.navigation.picker.take(), grants.first()) {
                        match pick {
                            Pick::Output => {
                                p2.navigation.output.replace(Some(g.source.to_string()));
                            }
                            Pick::Index => {
                                p2.navigation.clear.set(false);
                                p2.navigation.index.replace(Some(g.source.to_string()));
                            }
                        }
                        w.set(p2.navigation.status, format!("Selected {}", g.name).into());
                    }
                }
                ShellEvent::FileRefused { item, reason }
                    if *item == p2.item && p2.navigation.picker.take().is_some() =>
                {
                    w.set(p2.navigation.status, reason.clone().into())
                }
                _ => (),
            }));
            let p2 = p.clone();
            w.on_cleanup(move |w| {
                p2.navigation.cancel(w);
                p2.navigation.picker.take();
            });
            p.navigation.snapshot.take();
            w.untrack(|w| p.nav_job(w, Command::Load, Some(fields)));
        });
        let p = self.clone();
        w.effect(move |w| {
            for place in w.get(p.navigation.results).iter() {
                let p = p.clone();
                let pt = place.coordinate;
                crate::parts::button(
                    w,
                    parent,
                    &format!("{} · {}", place.name, place.credits),
                    false,
                    move |w| {
                        let mut c = w.get(p.camera);
                        c.center = pt;
                        c.zoom = c.zoom.max(11.);
                        p.private_center.set(true);
                        p.move_to(w, c);
                        w.set(p.picked, Some(pt));
                    },
                );
            }
        });
        let job = n.job;
        let status = n.status;
        look::status(w, parent, "Map navigation", move |w| {
            w.get(job)
                .and_then(|id| w.run_state(id))
                .and_then(|s| s.progress()?.note.clone())
                .unwrap_or_else(|| w.get(status))
        });
        let p = self.clone();
        w.on_cleanup(move |w| p.navigation.cancel(w));
    }
    fn map_point(&self, w: &mut World) -> Coordinate {
        w.get(self.picked)
            .unwrap_or_else(|| w.get(self.camera).center)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_one_url_preserves_the_other_provider_and_shared_settings() {
        let saved = Settings {
            geocoder: "https://places.example".into(),
            router: "https://routes.example".into(),
            credits: "Test data".into(),
            minimum_interval_ms: 2500,
            ..Default::default()
        };
        let new = "https://new.example";
        for (endpoint, places, routes) in [
            (Endpoint::Geocoder, new, saved.router.as_str()),
            (Endpoint::Router, saved.geocoder.as_str(), new),
        ] {
            let Command::Save {
                revision,
                geocoder,
                router,
                credits,
                online,
                interval,
                index,
                clear_index,
            } = endpoint.save(7, &saved, new.into())
            else {
                panic!("expected a save")
            };
            assert_eq!(revision, 7);
            assert_eq!(geocoder, places);
            assert_eq!(router, routes);
            assert_eq!(credits, saved.credits);
            assert!(!online);
            assert_eq!(interval, 2500);
            assert!(index.is_none() && !clear_index);
        }
    }
}
