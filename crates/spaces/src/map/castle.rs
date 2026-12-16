//! Map placement state is kept across visibility changes. Device fixes, selections
//! and the camera of a location-linked map never enter a scene snapshot.
use super::*;
use crate::parts;
use lince_content::{
    image::ImageFit,
    rows::{NodeKind, Role, Semantics, ValueSpec},
    style::{Dir, Overflow, TextStyle, Visual, rgba},
    world::Builder,
};
use lince_map::{Bounds, Camera, Coordinate};
use lince_wire::{Mods, ValuePhase};
use std::time::Instant;

pub const VIEW: &str = "spaces.map.view ";
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub camera: Camera,
    pub high_contrast: bool,
    pub records: Vec<String>,
    pub person: String,
    pub area: Option<String>,
    pub authority_node_id: Option<String>,
}
impl Saved {
    // Location grants and the viewpoint they reveal belong to the live session.
    fn for_scene(
        mut self,
        camera: Camera,
        private: bool,
        invited: bool,
        high_contrast: bool,
    ) -> Self {
        self.high_contrast = high_contrast;
        self.camera = if private || invited || !self.records.is_empty() || self.area.is_some() {
            Camera::default()
        } else {
            camera
        };
        if invited {
            self.records.clear();
            self.authority_node_id = None;
            self.person.clear();
        }
        self
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Task {
    Feed(super::feed::Scope),
    Paint {
        camera: Camera,
        size: [u32; 2],
        colours: [u32; 3],
        route: Vec<Coordinate>,
    },
    Download {
        area: Bounds,
        camera: Camera,
    },
    Locate,
    SavePoint {
        record: String,
        point: Coordinate,
    },
}
pub struct Picture {
    pub png: Arc<[u8]>,
    pub labels: Vec<(String, [f32; 2])>,
    pub note: String,
    pub elapsed_us: u64,
    pub rgba_bytes: usize,
    pub tasks: lince_map::diagnostics::Snapshot,
}
pub enum Answer {
    Picture(Arc<Picture>),
    Point(Coordinate),
    Note(String),
}
#[derive(Default)]
struct Diagnostics {
    render: std::collections::VecDeque<u64>,
    input: std::collections::VecDeque<u64>,
    last: Option<Instant>,
    bytes: usize,
    picture_intervals: std::collections::VecDeque<u64>,
    previous: Option<Instant>,
    rgba_bytes: usize,
    tasks: Option<lince_map::diagnostics::Snapshot>,
}
impl Diagnostics {
    fn received(&mut self, p: &Picture) {
        fn sample(q: &mut std::collections::VecDeque<u64>, v: u64) {
            if q.len() >= 16384 {
                q.pop_front();
            }
            q.push_back(v);
        }
        sample(&mut self.render, p.elapsed_us);
        if let Some(start) = self.last.take() {
            sample(
                &mut self.input,
                start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
            );
        }
        let now = Instant::now();
        if let Some(last) = self.previous.replace(now) {
            sample(
                &mut self.picture_intervals,
                now.duration_since(last)
                    .as_micros()
                    .min(u128::from(u64::MAX)) as u64,
            );
        }
        self.bytes = p.png.len();
        self.rgba_bytes = p.rgba_bytes;
        self.tasks = Some(p.tasks.clone());
    }
    fn report(&self) -> String {
        fn p95(q: &std::collections::VecDeque<u64>) -> Option<u64> {
            let mut v: Vec<_> = q.iter().copied().collect();
            let i = v.len().checked_sub(1)? * 95 / 100;
            Some(*v.select_nth_unstable(i).1)
        }
        serde_json::json!({"render_samples":self.render.len(),"raster_p95_us":p95(&self.render),"input_to_picture_p95_us":p95(&self.input),"encoded_image_bytes":self.bytes,"picture_interval_p95_us":p95(&self.picture_intervals),"software_frame_bytes":self.rgba_bytes,"scene_tasks":self.tasks,"gpu_counters":null,"timing_scope":"Raster time includes CPU rendering and encoding. Input latency ends at picture delivery. Picture intervals measure this map; host redraw, GPU and display timing are unavailable."}).to_string()
    }
}

pub struct Castle {
    pub(super) navigation: super::navigation::Navigation,
    pub(super) feed: super::feed::Feed,
    pub(super) item: ItemId,
    pub(super) camera: Signal<Camera>,
    /// The camera where the map rests: the Records' lookup follows it, not each step of a drag.
    pub(super) settled: Signal<Camera>,
    dragging: Cell<bool>,
    pub(super) saved: RefCell<Saved>,
    pub(super) private_center: Cell<bool>,
    draw: Signal<bool>,
    pub(super) selection: Signal<Option<Bounds>>,
    pub(super) picked: Signal<Option<Coordinate>>,
    pub(super) anchor: Cell<Option<Coordinate>>,
    changed: Signal<()>,
    paint_mounted: Cell<bool>,
    pub(super) feed_mounted: Cell<bool>,
    show_settings: Signal<bool>,
    high_contrast: Signal<bool>,
    download: Cell<Option<MutationId>>,
    diag: Signal<bool>,
    metrics: RefCell<Diagnostics>,
    pub(super) job: Signal<Option<MutationId>>,
    pub(super) status: Signal<Arc<str>>,
}
impl Castle {
    pub fn new(
        w: &mut World,
        item: ItemId,
        saved: Saved,
        workspace: u8,
        areas: super::feed::Areas,
        parse: super::feed::ParseReference,
    ) -> Rc<Self> {
        let camera = if saved.camera.valid() {
            saved.camera
        } else {
            Camera::default()
        };
        Rc::new(Self {
            navigation: super::navigation::Navigation::new(w),
            feed: super::feed::Feed::new(
                w,
                workspace,
                areas,
                parse,
                !saved.records.is_empty() || saved.area.is_some(),
            ),
            item,
            camera: w.signal(camera),
            settled: w.signal(camera),
            dragging: Cell::new(false),
            high_contrast: w.signal(saved.high_contrast),
            download: Cell::new(None),
            saved: RefCell::new(saved),
            private_center: Cell::new(false),
            draw: w.signal(false),
            selection: w.signal(None),
            picked: w.signal(None),
            anchor: Default::default(),
            changed: w.signal(()),
            paint_mounted: Cell::new(false),
            feed_mounted: Cell::new(false),
            show_settings: w.signal(false),
            diag: w.signal(false),
            metrics: Default::default(),
            job: w.signal(None),
            status: w.signal("World overview".into()),
        })
    }
    pub fn snapshot(&self, w: &mut World) -> String {
        // Switching a feed can leave the viewpoint unchanged.
        w.get(self.feed.scope);
        let saved = self.saved.borrow().clone().for_scene(
            w.get(self.camera),
            self.private_center.get() || !self.feed.public.borrow().is_empty(),
            self.feed.invitation.borrow().is_some(),
            w.get(self.high_contrast),
        );
        serde_json::to_string(&saved).unwrap_or_default()
    }
    pub(super) fn move_to(&self, w: &mut World, camera: Camera) {
        self.metrics.borrow_mut().last = Some(Instant::now());
        w.set(self.feed.cursor, None);
        w.set(self.camera, camera);
        if !self.dragging.get() {
            w.set(self.settled, camera);
        }
    }
    fn zoom(&self, w: &mut World, d: f64, at: [f64; 2], size: [f64; 2]) {
        let mut c = w.get(self.camera);
        c.zoom_at(d, at, size);
        self.move_to(w, c);
    }
    pub(super) fn drawing(&self, w: &mut World, active: bool) {
        w.set(self.draw, active);
        w.set(self.selection, None);
        w.set(self.picked, None);
        self.anchor.set(None);
    }
    fn pick(&self, w: &mut World, point: Coordinate) {
        if w.get(self.draw) {
            if let Some(a) = self.anchor.take() {
                w.set(self.selection, Some(Bounds::between(a, point)));
                w.set(self.draw, false);
            } else {
                self.anchor.set(Some(point));
            }
        } else {
            w.set(self.picked, Some(point));
        }
    }
    pub fn single_record(&self, record: &str) -> bool {
        matches!(self.saved.borrow().records.as_slice(), [uid] if uid == record)
    }

    pub fn download_matches(&self, w: &World, area: &Bounds, camera: &Camera) -> bool {
        area.valid() && camera.valid() && camera.data_zoom(lince_map::geometry::MAX_DATA_ZOOM) >= 3
            && w.peek(self.selection) == Some(Some(*area)) && w.peek(self.camera) == Some(*camera)
    }

    pub fn view_ready(&self, w: &World) -> bool {
        w.peek(self.job) == Some(None) && w.peek(self.show_settings) == Some(false)
    }

    // A refresh reuses exactly the current authorized viewport or feed.
    // Inputs cannot override its query, camera, invitation or bitmap size.
    pub fn refresh(&self, w: &mut World, feed: bool, apply: bool) -> bool {
        let active = w.peek(self.show_settings)==Some(false) &&
            if feed { self.feed_mounted.get() } else { self.paint_mounted.get() };
        if active && apply {
            w.notify(if feed { self.feed.cursor.id } else { self.changed.id });
        }
        active
    }

    pub fn run(self: &Rc<Self>, w: &mut World, task: Task) {
        let Some(task) = crate::behavior::review(w, self.item, self, task) else { return };
        if let Some(id) = w.get(self.job) {
            w.forget_run(id);
        }
        let Ok(body) = serde_json::to_string(&task) else {
            return;
        };
        let id = w.run(Some(self.item), None, &format!("{VIEW}{body}"));
        let downloading = matches!(task, Task::Download { .. });
        self.download.set(downloading.then_some(id));
        let requested_camera = w.peek(self.camera);
        w.set(self.job, Some(id));
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            if w.peek(p.job).flatten() != Some(id) {
                return;
            }
            w.set(p.job, None);
            p.download.set(None);
            match state.reply().and_then(|r| r.get::<Answer>()) {
                Some(Answer::Point(_)) if w.peek(p.camera) != requested_camera => {
                    w.set(p.status, "Map moved during location lookup".into());
                }
                Some(Answer::Point(point)) => {
                    p.private_center.set(true);
                    let mut c = w.get(p.camera);
                    c.center = *point;
                    c.zoom = c.zoom.max(12.);
                    p.move_to(w, c);
                    w.set(p.status, "Centered on the device position".into());
                }
                Some(Answer::Note(note)) => w.set(p.status, note.as_str().into()),
                _ => w.set(
                    p.status,
                    match state {
                        RunState::Failed(e) => e.clone(),
                        RunState::Stopped(_) if downloading => {
                            "Download cancelled. Completed tiles are still available.".into()
                        }
                        _ => "Map request stopped".into(),
                    },
                ),
            }
            w.forget_run(id);
        });
    }

    /// The Castle as it was: one row of every control, the status, the map (the Castle's width,
    /// 360 high), the selection, the download row, the attribution, the licences and the Records'
    /// list. Map Settings covers the Castle while open.
    pub fn builder(self: &Rc<Self>) -> Builder {
        let p = self.clone();
        Rc::new(move |w, _, root| {
            let frame = w.node(
                root,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .clip(),
                look::sand_visual(),
            );
            let open = LayoutStyle::column()
                .w(Sizing::Fill(1.))
                .h(Sizing::Fill(1.))
                .scroll_y()
                .pad(8.);
            let closed = LayoutStyle::column().fixed(0., 0.).clip();
            let body = w.node(frame, NodeKind::Scroll, open, Visual::NONE);
            let settings = w.node(frame, NodeKind::Scroll, closed, look::castle_visual());
            crate::behavior::mount(w, p.item, body, &p);
            let controls = parts::row(w, body);
            for (name, step) in [("−", -1.), ("+", 1.)] {
                let p = p.clone();
                parts::button(w, controls, name, false, move |w| {
                    p.zoom(w, step, [0., 0.], [0., 0.])
                });
            }
            let c = p.clone();
            parts::button(w, controls, "World", false, move |w| {
                c.private_center.set(false);
                c.move_to(w, Camera::default());
            });
            let c = p.clone();
            let locate = parts::button(w, controls, "Locate me", false, move |w| {
                c.run(w, Task::Locate)
            });
            w.part_key(locate, "geist-authority");
            let pickers = p.feed_buttons(w, controls);
            let c = p.clone();
            let draw = parts::button(w, controls, "Draw area", false, move |w| {
                let draw = !w.get(c.draw);
                c.drawing(w, draw);
            });
            let sig = p.draw;
            w.effect(move |w| {
                let on = w.get(sig);
                w.untrack(|w| w.set_visual(draw, parts::visual(on)));
            });
            let sig = p.changed;
            parts::button(w, controls, "Retry", false, move |w| w.notify(sig.id));
            let sig = p.diag;
            parts::button(w, controls, "Diagnostics", false, move |w| {
                let next = !w.get(sig);
                w.set(sig, next);
            });
            let c = p.clone();
            parts::button(w, controls, "Reset measurements", false, move |w| {
                c.metrics.replace(Default::default());
                w.notify(c.status.id);
            });
            let c = p.clone();
            parts::button(w, controls, "Copy measurement trace", false, move |w| {
                w.copy_text(&c.metrics.borrow().report())
            });
            p.feed_layers(w, controls);
            let contrast = p.high_contrast;
            look::bound_button(
                w,
                controls,
                "Map contrast",
                move |w| {
                    if w.get(contrast) {
                        "Map contrast: high".into()
                    } else {
                        "Map contrast: theme".into()
                    }
                },
                move |w| {
                    let next = !w.get(contrast);
                    w.set(contrast, next);
                },
            );
            let sig = p.show_settings;
            parts::button(w, controls, "Map Settings", false, move |w| {
                w.set(sig, true)
            });
            let navigation = p.navigation_button(w, controls);
            let c = p.clone();
            parts::button(w, controls, "Save point on Record", false, move |w| {
                let records = c.saved.borrow();
                if let ([record], Some(point)) = (records.records.as_slice(), w.get(c.picked)) {
                    c.run(
                        w,
                        Task::SavePoint {
                            record: record.clone(),
                            point,
                        },
                    );
                } else {
                    w.set(c.status, "Select a point on a single Record map".into());
                }
            });
            let licences = parts::credits_button(w, controls);
            p.feed_pickers(w, body, pickers);
            p.navigation_panel_in(w, body, navigation);
            let job = p.job;
            let status = p.status;
            let line =
                |w: &mut World, parent, name: &str, f: Box<dyn FnMut(&mut World) -> Arc<str>>| {
                    let n = w.bound_label(
                        parent,
                        LayoutStyle::default().w(Sizing::Fill(1.)),
                        look::text(parts::CAPTION, look::INK),
                        f,
                    );
                    w.semantics(
                        n,
                        Semantics {
                            role: Role::Label,
                            name: Some(name.into()),
                            live: Some(lince_content::rows::Live::Polite),
                            ..Default::default()
                        },
                    );
                };
            line(
                w,
                body,
                "Map",
                Box::new(move |w| {
                    w.get(job)
                        .and_then(|id| w.run_state(id))
                        .and_then(|s| s.progress().and_then(|p| p.note.clone()))
                        .unwrap_or_else(|| w.get(status))
                }),
            );
            let camera = p.camera;
            look::value_label(
                w,
                body,
                LayoutStyle::default().w(Sizing::Fill(1.)),
                look::SMALL,
                look::INK,
                "Map controls",
                move |w| {
                    format!("Zoom {:.1} · Arrows pan · +/− zoom · D draws · Enter picks a point · Escape clears · Home resets", w.get(camera).zoom).into()
                },
            );
            let holder = w.node(
                body,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)),
                Visual::NONE,
            );
            let c = p.clone();
            w.effect(move |w| {
                let size = c.view_size(w);
                w.untrack(|w| {
                    let view = w.node(holder, NodeKind::Box,
                        LayoutStyle { dir: Dir::Free, overflow: [Overflow::Clip; 2], ..Default::default() }.fixed(size[0] as f32, size[1] as f32),
                        Visual::NONE);
                    w.semantics(view, Semantics {
                        role: Role::Button,
                        name: Some("Map. Drag or use arrow keys to pan. Plus and minus zoom. D draws an area. Enter picks a point. Escape clears.".into()),
                        ..Default::default()
                    });
                    c.viewport(w, view, size);
                });
            });
            let c = p.clone();
            line(
                w,
                body,
                "Map selection",
                Box::new(move |w| {
                    if w.get(c.draw) {
                        "Choose two corners of the area".into()
                    } else if let Some(b) = w.get(c.selection) {
                        format!(
                            "Area {:.5}, {:.5} — {:.5}, {:.5}",
                            b.west, b.south, b.east, b.north
                        )
                        .into()
                    } else if let Some(point) = w.get(c.picked) {
                        format!(
                            "Selected point {:.6}, {:.6}",
                            point.latitude, point.longitude
                        )
                        .into()
                    } else {
                        "Zoom for street detail. External downloads require an enabled map server. Click to choose a point.".into()
                    }
                }),
            );
            let download = parts::row(w, body);
            let c = p.clone();
            let save = parts::button(w, download, "Save selected area offline", false, move |w| {
                if let Some(area) = w.get(c.selection) {
                    let camera = w.get(c.camera);
                    if camera.data_zoom(lince_map::geometry::MAX_DATA_ZOOM) < 3 {
                        w.set(
                            c.status,
                            "The overview is already offline. Zoom in to save street detail."
                                .into(),
                        );
                        return;
                    }
                    c.run(w, Task::Download { area, camera });
                } else {
                    w.set(c.status, "Draw an area first".into());
                }
            });
            w.part_key(save, "geist-authority");
            let c = p.clone();
            parts::button(w, download, "Cancel download", false, move |w| {
                if let Some(id) = w.get(job).filter(|id| Some(*id) == c.download.get()) {
                    w.stop(id);
                }
            });
            look::paragraph(
                w,
                body,
                11.,
                look::INK,
                "Made with Natural Earth · © OpenStreetMap contributors · © ESA WorldCover project 2021 / Contains modified Copernicus Sentinel data (2021) processed by ESA WorldCover consortium",
            );
            parts::credits_area(w, body, licences, super::CREDITS);
            p.feed_list(w, body);
            let diagnostics = w.node(
                body,
                NodeKind::Box,
                LayoutStyle::column().w(Sizing::Fill(1.)),
                Visual::NONE,
            );
            let c = p.clone();
            w.effect(move |w| {
                if w.get(c.diag) {
                    let p = c.clone();
                    w.untrack(|w| {
                        let n = w.bound_label(
                            diagnostics,
                            LayoutStyle::default().w(Sizing::Fill(1.)),
                            look::text(parts::CAPTION, look::INK),
                            move |w| {
                                w.get(p.status);
                                p.metrics.borrow().report().into()
                            },
                        );
                        w.semantics(
                            n,
                            Semantics {
                                role: Role::Label,
                                name: Some("Map diagnostics".into()),
                                ..Default::default()
                            },
                        );
                    });
                }
            });
            let c = p.clone();
            w.effect(move |w| {
                let shown = w.get(c.show_settings);
                w.untrack(|w| {
                    w.set_layout(body, if shown { closed } else { open });
                    let mut l = open;
                    l.padding = [10.; 4];
                    l.gap = [8., 8.];
                    w.set_layout(settings, if shown { l } else { closed });
                    if shown {
                        let sig = c.show_settings;
                        parts::button(w, settings, "Close Map Settings", false, move |w| {
                            w.set(sig, false)
                        });
                        super::settings(w, settings);
                    }
                });
            });
            w.on_cleanup(move |w| {
                if let Some(id) = w.peek(job).flatten() {
                    w.forget_run(id);
                    w.set(job, None);
                }
            });
        })
    }
    /// The map's size: the Castle's width inside its padding, 360 high.
    pub(super) fn view_size(&self, w: &mut World) -> [u32; 2] {
        let width = w.item_size(self.item)[0];
        let padding = lince_controls::theme::number(w, lince_controls::theme::Token::Padding);
        [(width - 2. * padding).clamp(80., 1536.).round() as u32, 360]
    }
    fn viewport(self: &Rc<Self>, w: &mut World, view: NodeIdx, size: [u32; 2]) {
        // Images have their own paint chunk above ordinary siblings. Keep
        // captions and selections in following chunks so the raster cannot hide them.
        let layer = LayoutStyle {
            dir: Dir::Free,
            ..Default::default()
        }
        .fixed(size[0] as f32, size[1] as f32);
        let background = w.node(view, NodeKind::Box, layer, Visual::NONE);
        let captions = w.owner_node(view, NodeKind::Box, layer, Visual::NONE);
        let overlay = w.owner_node(view, NodeKind::Box, layer, Visual::NONE);
        let p = self.clone();
        w.effect(move |w| {
            let camera = w.get(p.camera);
            w.get(p.changed);
            w.track_theme();
            let high_contrast = w.get(p.high_contrast);
            let theme = w.theme_of(p.item);
            let colours = if high_contrast {
                [
                    // Water blends 35% accent into land in linear RGB.
                    rgba(0, 0, 0, 255),
                    rgba(255, 255, 255, 255),
                    rgba(0, 220, 255, 255),
                ]
            } else {
                [theme.colours[0], theme.colours[1], theme.colours[2]]
            };
            let task = Task::Paint {
                route: (*w.get(p.navigation.route)).clone(),
                camera,
                size,
                colours,
            };
            let Ok(body) = serde_json::to_string(&task) else {
                return;
            };
            let id = w.run(Some(p.item), None, &format!("{VIEW}{body}"));
            p.paint_mounted.set(true);
            let live = p.clone();
            w.on_cleanup(move |w| {
                live.paint_mounted.set(false);
                w.forget_run(id);
            });
            let c = p.clone();
            let last = RefCell::<Option<Arc<Picture>>>::default();
            w.effect(move |w| {
                let Some(state) = w.run_state(id) else { return };
                if let RunState::Failed(e) = &state {
                    w.set(c.status, e.clone());
                    return;
                }
                let Some(Answer::Picture(picture)) = state
                    .reply()
                    .or_else(|| state.progress().and_then(|p| p.partial.as_ref()))
                    .and_then(|r| r.get::<Answer>())
                else {
                    return;
                };
                if !last
                    .borrow()
                    .as_ref()
                    .is_some_and(|old| Arc::ptr_eq(old, picture))
                {
                    c.metrics.borrow_mut().received(picture);
                    if w.peek(c.diag) == Some(true) {
                        w.notify(c.status.id);
                    }
                    last.replace(Some(picture.clone()));
                }
                let key = w.image_from_bytes(picture.png.clone());
                w.image(
                    background,
                    LayoutStyle::default().fixed(size[0] as f32, size[1] as f32),
                    Visual::NONE,
                    key,
                    ImageFit::Fill,
                );
                for (text, at) in &picture.labels {
                    // A solid backing keeps labels readable across roads and dark water.
                    let label = w.label(
                        captions,
                        LayoutStyle {
                            free_pos: *at,
                            ..Default::default()
                        }
                        .pad_xy(2., 1.),
                        TextStyle {
                            size: look::SMALL,
                            face: 0,
                            line_height: 1.1,
                            colour: colours[1],
                        },
                        text,
                    );
                    w.set_visual(
                        label,
                        Visual {
                            fill: colours[0],
                            ..Visual::NONE
                        },
                    );
                }
                w.set(c.status, picture.note.as_str().into());
            });
        });
        let size = size.map(f64::from);
        self.markers(w, overlay, size);
        let p = self.clone();
        w.effect(move |w| {
            let c = w.get(p.camera);
            let accent = if w.get(p.high_contrast) {
                rgba(255, 234, 0, 255)
            } else {
                look::ACCENT
            };
            if let Some(pt) = w.get(p.picked) {
                let at = c.screen(pt, size);
                w.node(
                    overlay,
                    NodeKind::Box,
                    LayoutStyle {
                        free_pos: [at[0] as f32 - 3., at[1] as f32 - 3.],
                        ..Default::default()
                    }
                    .fixed(6., 6.),
                    Visual {
                        fill: accent,
                        radius: 3.,
                        ..Visual::NONE
                    },
                );
            }
            if let Some(b) = w.get(p.selection) {
                let [lo, hi] = c.area_screen(b, size);
                w.node(
                    overlay,
                    NodeKind::Box,
                    LayoutStyle {
                        free_pos: lo.map(|x| x as f32),
                        ..Default::default()
                    }
                    .fixed(
                        (hi[0] - lo[0]).max(1.) as f32,
                        (hi[1] - lo[1]).max(1.) as f32,
                    ),
                    Visual {
                        border: 2.,
                        border_colour: accent,
                        ..Visual::NONE
                    },
                );
            }
        });
        let center = size.map(|s| s * 0.5);
        let p = self.clone();
        let handler = w.rows.handlers.entry(view).or_default();
        handler.focusable = true;
        handler.key_mods = Some(Rc::new(move |w, _, key, mods, repeat| {
            if mods.0 & (Mods::CTRL | Mods::ALT | Mods::SUPER) != 0 {
                return false;
            }
            let amount = if mods.has(Mods::SHIFT) { 128. } else { 32. };
            let mut c = w.get(p.camera);
            match key {
                0xff51 => c.pan([amount, 0.]),
                0xff53 => c.pan([-amount, 0.]),
                0xff52 => c.pan([0., amount]),
                0xff54 => c.pan([0., -amount]),
                43 | 61 | 0xffab => c.zoom_at(1., center, size),
                45 | 0xffad => c.zoom_at(-1., center, size),
                0xff50 => {
                    c = Camera::default();
                    p.private_center.set(false);
                }
                0xff0d if !repeat => {
                    p.pick(w, c.center);
                    return true;
                }
                68 | 100 if !repeat => {
                    let on = !w.get(p.draw);
                    p.drawing(w, on);
                    return true;
                }
                0xff1b => {
                    p.drawing(w, false);
                    return true;
                }
                76 | 108 if !repeat => {
                    p.run(w, Task::Locate);
                    return true;
                }
                _ => return false,
            }
            p.move_to(w, c);
            true
        }));
        let cursor = Rc::new(Cell::new(center));
        let position = cursor.clone();
        let p = self.clone();
        handler.wheel = Some(Rc::new(move |w, _, steps| {
            p.zoom(w, -f64::from(steps[1]).clamp(-3., 3.), position.get(), size)
        }));
        let p = self.clone();
        let gesture = Cell::new(None);
        handler.value = Some((
            ValueSpec {
                axes: [true, true],
                steps: [0, 0],
                thumb: None,
            },
            Rc::new(move |w, _, fraction, phase| {
                let at = [
                    f64::from(fraction[0]) * size[0],
                    f64::from(fraction[1]) * size[1],
                ];
                cursor.set(at);
                if phase == ValuePhase::Begin {
                    w.set_focus(Some(view));
                    gesture.set(Some((w.get(p.camera), at)));
                    p.dragging.set(true);
                    return;
                }
                let Some((mut c, from)) = gesture.get() else {
                    return;
                };
                let delta = [at[0] - from[0], at[1] - from[1]];
                let moved = delta[0].hypot(delta[1]) > 3.;
                if w.get(p.draw) {
                    if moved {
                        w.set(p.selection, Some(c.area(from, at, size)));
                    }
                    if phase == ValuePhase::End {
                        if moved {
                            w.set(p.draw, false);
                            p.anchor.set(None);
                        } else {
                            p.pick(w, c.coordinate(at, size));
                        }
                    }
                } else if moved {
                    c.pan(delta);
                    p.move_to(w, c);
                } else if phase == ValuePhase::End {
                    p.pick(w, c.coordinate(at, size));
                }
                if phase == ValuePhase::End {
                    gesture.set(None);
                    p.dragging.set(false);
                    let rest = w.get(p.camera);
                    w.set(p.settled, rest);
                }
            }),
        ));
        w.hit_dirty.insert(self.item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_reopens_with_contrast_and_only_a_public_camera() {
        let camera = Camera {
            zoom: 8.,
            center: Coordinate {
                latitude: 5.,
                longitude: 22.,
            },
        };
        let old: Saved = serde_json::from_str("{}").unwrap();
        assert!(!old.high_contrast);
        let browse = old.for_scene(camera, false, false, true);
        let json = serde_json::to_string(&browse).unwrap();
        let reopened: Saved = serde_json::from_str(&json).unwrap();
        assert_eq!(reopened.camera, camera);
        assert!(reopened.high_contrast);

        let device = reopened.for_scene(camera, true, false, true);
        assert_eq!(device.camera, Camera::default());
        let linked = Saved {
            records: vec!["member".into()],
            person: "holder".into(),
            authority_node_id: Some("host".into()),
            ..device
        };
        let linked = linked.for_scene(camera, false, false, true);
        assert_eq!(linked.camera, Camera::default());
        assert_eq!(linked.records.len(), 1);
        let invitation = linked.for_scene(camera, false, true, true);
        assert_eq!(invitation.camera, Camera::default());
        assert!(invitation.records.is_empty());
        assert!(invitation.person.is_empty());
        assert!(invitation.authority_node_id.is_none());
        assert!(invitation.high_contrast);
    }
}
