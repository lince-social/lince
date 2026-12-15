//! Draw only the sealed samples returned from the worker. Seeking and
//! replaying them never calls a controller, issues another impulse, or edits
//! the model. A replacement, release or closed Castle invalidates the timer.
use super::{Arc, AtomicBool, Cell, NodeIdx, NodeKind, Ordering, Rc, RefCell, RtExt, Signal, World, look};
use lince_content::style::{Dir, LayoutStyle, Visual, rgba};
use lince_laboratory::geist::control::scene::motion::Sample;
use serde_json::{Value, json};

#[derive(Clone, Copy, serde::Serialize)]
pub(super) struct Load {
    pub at_ns: u64,
    pub level: f64,
    pub impulse: f64,
    pub rate: f64,
    pub ordinary_rate: f64,
}

pub(super) struct Track {
    pub selection: usize,
    pub axis: usize,
    pub target: String,
    pub label: String,
    pub rate_unit: String,
    pub effort_unit: String,
    pub impulse_unit: String,
    pub samples: Vec<[Sample; 2]>,
    pub loads: Vec<Load>,
}

#[derive(Clone)]
pub(super) struct Clip {
    pub playing: Arc<AtomicBool>,
    revoked: Arc<AtomicBool>,
    candidate: String,
    tracks: Arc<[Track]>,
    current: usize,
}
impl std::ops::Deref for Clip {
    type Target = Track;
    fn deref(&self) -> &Self::Target { &self.tracks[self.current] }
}
impl Clip {
    pub fn new(candidate: String, tracks: Vec<Track>, revoked: Arc<AtomicBool>) -> Result<Self, String> {
        if tracks.is_empty() || tracks.iter().any(|t| t.samples.is_empty() || t.samples.len()!=t.loads.len()) {
            return Err("The simulation returned an incomplete trajectory".into());
        }
        Ok(Self {
            candidate, tracks: tracks.into(), current: 0, revoked,
            playing: Arc::new(AtomicBool::new(false)),
        })
    }
    pub fn describe(&self) -> Value {
        Value::Array(self.tracks.iter().map(|t| {
            json!({"selection":t.selection,"target":t.target,"axis":t.axis,"label":t.label,
                   "rate_unit":t.rate_unit,"effort_unit":t.effort_unit,"impulse_unit":t.impulse_unit,
                   "last":t.samples.last(),"load":t.loads.last()})
        }).collect())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Marker {
    centre: [f32; 2],
    tip: [f32; 2],
    ordinary: [f32; 2],
    active: bool,
}

#[derive(Clone)]
struct Scale {
    min: [f64; 2],
    span: f64,
    joint: bool,
    end_ns: u64,
    origin: [f64; 3],
}
impl Scale {
    fn new(clip: &Clip) -> Self {
        let mut scale = Self {
            min: [f64::INFINITY; 2], span: 0.,
            joint: clip.samples[0][0].joint.is_some(),
            end_ns: clip.samples.last().map_or(1, |s| s[0].at_ns.max(1)),
            origin: clip.samples[0][0].xyz_m,
        };
        let mut max = [f64::NEG_INFINITY; 2];
        for &s in clip.samples.iter().flatten() {
            let point = scale.project(s);
            for i in 0..2 {
                scale.min[i] = scale.min[i].min(point[i]);
                max[i] = max[i].max(point[i]);
            }
        }
        let extent = [max[0] - scale.min[0], max[1] - scale.min[1]];
        scale.span = extent[0].max(extent[1]).max(1e-6);
        for (i, d) in extent.into_iter().enumerate() {
            scale.min[i] -= (scale.span - d) * 0.5;
        }
        scale
    }
    fn project(&self, s: Sample) -> [f64; 2] {
        if self.joint {
            [s.at_ns as f64 / self.end_ns as f64, -s.joint.unwrap_or_default()]
        } else {
            let [x, y, z] = std::array::from_fn(|i| s.xyz_m[i] - self.origin[i]);
            [0.8660254 * (x - y), 0.5 * (x + y) - z]
        }
    }
    fn point(&self, s: Sample) -> [f32; 2] {
        let point = self.project(s);
        std::array::from_fn(|i| 24. + (160. * (point[i] - self.min[i]) / self.span) as f32)
    }
}

pub(super) struct Player {
    clip: RefCell<Option<(Clip, Scale)>>,
    epoch: Cell<u64>,
    index: Cell<usize>,
    status: Signal<Arc<str>>,
    marker: Signal<Marker>,
    trace: Signal<Arc<Vec<[f32; 2]>>>,
}
impl Player {
    pub fn new(w: &mut World) -> Rc<Self> {
        Rc::new(Self {
            clip: RefCell::new(None), epoch: Cell::new(0), index: Cell::new(0),
            marker: w.signal(Marker::default()), status: w.signal(Arc::from("Choose a motion to preview.")),
            trace: w.signal(Arc::new(Vec::new())),
        })
    }

    pub fn bind(self: &Rc<Self>, w: &mut World, clip: Option<&Clip>) {
        if self.clip.borrow().as_ref().is_some_and(|(old, _)| {
            clip.is_some_and(|c| Arc::ptr_eq(&old.tracks, &c.tracks) && !c.revoked.load(Ordering::Acquire))
        }) {
            return;
        }
        self.pause();
        self.clip.borrow_mut().take();
        self.index.set(0);
        let Some(clip) = clip.filter(|c| !c.revoked.load(Ordering::Acquire)) else {
            w.set(self.status, Arc::from("Choose a motion to preview."));
            w.set(self.marker, Marker::default());
            w.set(self.trace, Arc::new(Vec::new()));
            return;
        };
        let scale = Scale::new(clip);
        let trace = clip.samples.iter().map(|s| scale.point(s[0])).collect();
        *self.clip.borrow_mut() = Some((clip.clone(), scale));
        w.set(self.trace, Arc::new(trace));
        self.play(w);
    }

    fn show(&self, w: &mut World, at: usize) {
        let active = self.clip.borrow();
        let Some((clip, scale)) = active.as_ref() else { return };
        if clip.revoked.load(Ordering::Acquire) {
            return;
        }
        let at = at.min(clip.samples.len() - 1);
        self.index.set(at);
        let [s, other] = clip.samples[at];
        let centre = scale.point(s);
        let [x, y, z] = s.forward;
        let tip = [
            centre[0] + (12. * (x - y)) as f32,
            centre[1] + (7. * (x + y) - 14. * z) as f32,
        ];
        w.set(self.marker, Marker { centre, tip, ordinary: scale.point(other), active: true });
        let reading = match s.joint {
            Some(q) => format!("joint {q:.6} · ordinary {:.6}", other.joint.unwrap_or_default()),
            None => format!("world xyz {:.5?} m · ordinary {:.5?} m", s.xyz_m, other.xyz_m),
        };
        let load = clip.loads[at];
        w.set(self.status, Arc::from(format!(
            "{} · {}/{} · {:.3} s · {reading} · rate {:.6} {} · command {:.6} {} · impulse {:.6} {}",
            clip.label, clip.current+1, clip.tracks.len(), s.at_ns as f64 / 1e9,
            load.rate, clip.rate_unit, load.level, clip.effort_unit, load.impulse, clip.impulse_unit
        )));
    }

    /// Returns only the frame actually shown on this mounted item. This
    /// reading cannot be mistaken for a committed scene coordinate.
    pub fn read(&self, candidate: &str) -> Result<Value,String> {
        let active = self.clip.borrow();
        let (clip,_) = active.as_ref().filter(|(clip,_)| clip.candidate == candidate
            && !clip.revoked.load(Ordering::Acquire)).ok_or("That motion is no longer on this bench")?;
        let i = self.index.get();
        let [actual,ordinary] = clip.samples[i];
        Ok(json!({"source":"preview","playing":clip.playing.load(Ordering::Acquire),
            "candidate":candidate,"target":clip.target,"selection":clip.selection,"axis":clip.axis,
            "sample":i,"actual":actual,"ordinary":ordinary,"command":clip.loads[i],
            "rate_unit":clip.rate_unit,"effort_unit":clip.effort_unit,"impulse_unit":clip.impulse_unit}))
    }

    pub fn clear_revoked(self: &Rc<Self>, w: &mut World) {
        if self.clip.borrow().as_ref().is_some_and(|(c, _)| c.revoked.load(Ordering::Acquire)) {
            self.bind(w,None);
        }
    }

    fn next_axis(&self, w: &mut World) {
        {
            let mut active = self.clip.borrow_mut();
            let Some((clip,scale)) = active.as_mut() else { return; };
            if clip.revoked.load(Ordering::Acquire) { return; }
            clip.current = (clip.current + 1) % clip.tracks.len();
            *scale = Scale::new(clip);
            w.set(self.trace, Arc::new(clip.samples.iter().map(|s|scale.point(s[0])).collect()));
        }
        self.show(w, self.index.get());
    }

    fn pause(&self) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
        if let Some((c, _)) = self.clip.borrow().as_ref() {
            c.playing.store(false, Ordering::Release);
        }
    }

    fn play(self: &Rc<Self>, w: &mut World) {
        self.pause();
        let start = {
            let active = self.clip.borrow();
            let Some((c, _)) = active.as_ref() else { return };
            if c.revoked.load(Ordering::Acquire) { return; }
            if self.index.get() + 1 >= c.samples.len() { self.index.set(0); }
            c.playing.store(true, Ordering::Release);
            c.samples[self.index.get()][0].at_ns
        };
        self.tick(w, self.epoch.get(), lince_wire::now_ns(), start);
    }

    fn tick(self: &Rc<Self>, w: &mut World, epoch: u64, begin: u64, start: u64) {
        if self.epoch.get() != epoch || !w.rt.signal_alive(self.status.id) { return; }
        let at = lince_wire::now_ns().saturating_sub(begin).saturating_add(start);
        let next = {
            let active = self.clip.borrow();
            let Some((clip, _)) = active.as_ref() else { return };
            if clip.revoked.load(Ordering::Acquire) {
                drop(active);
                self.bind(w, None);
                return;
            }
            let next = clip.samples.partition_point(|s| s[0].at_ns <= at);
            self.show(w, next.saturating_sub(1));
            clip.samples.get(next).map(|s| s[0].at_ns)
        };
        if let Some(next) = next {
            let player = Rc::downgrade(self);
            w.after(next.saturating_sub(at).clamp(1_000_000, 100_000_000), move |w| {
                if let Some(player) = player.upgrade() { player.tick(w, epoch, begin, start); }
            });
        } else {
            self.pause();
        }
    }

    pub fn build(self: &Rc<Self>, w: &mut World, parent: NodeIdx) {
        let status = self.status;
        look::status(w, parent, "Motion playback", move |w| w.get(status));
        let marker = self.marker;
        let trace = self.trace;
        let target = w.node(parent, NodeKind::Box, LayoutStyle::column(), Visual::NONE);
        w.effect(move |w| {
            let frame = w.get(marker);
            let points = w.get(trace);
            if frame.active {
                w.untrack(|w| {
                    let surface = w.node(target, NodeKind::Box, LayoutStyle {
                        dir: Dir::Free, ..LayoutStyle::default().fixed(208., 208.)
                    }, Visual { fill: rgba(245, 243, 238, 255), ..Visual::NONE });
                    let mut dot = |point: [f32; 2], size: f32, fill| {
                        w.node(surface, NodeKind::Box, LayoutStyle {
                            free_pos: point.map(|x| x - 0.5 * size),
                            ..LayoutStyle::default().fixed(size, size)
                        }, Visual { fill, ..Visual::NONE });
                    };
                    for &p in points.iter() { dot(p, 2., rgba(83, 125, 147, 180)); }
                    dot(frame.ordinary, 11., rgba(125, 125, 125, 210));
                    dot(frame.centre, 8., rgba(15, 98, 178, 255));
                    dot(frame.tip, 4., rgba(192, 85, 35, 255));
                    look::paragraph(w, target, look::SMALL, look::MUTED,
                        "Blue shows the selected motion. Grey shows ordinary motion. Orange marks the forward direction.");
                });
            }
        });
        let row = look::wrap_row(w, parent);
        for (i, label) in ["Play trace", "Pause trace", "Previous sample", "Next sample", "Next motion axis"].into_iter().enumerate() {
            let player = self.clone();
            look::button(w, row, label, move |w| {
                player.pause();
                match i {
                    0 => player.play(w),
                    2 => player.show(w, player.index.get().saturating_sub(1)),
                    3 => player.show(w, player.index.get() + 1),
                    4 => player.next_axis(w),
                    _ => {}
                }
            });
        }
    }
}
