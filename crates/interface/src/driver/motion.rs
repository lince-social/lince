//! The Movement clip: the Laboratory's player of authored clips on the fixture arm (stage 039,
//! contract 11's D11.3, [`lince_world::motion`]). Two occurrences of the arm of stage 038 play
//! the clips "Idle" and "Walk" as one domain of the time and event kernel's master; placed from
//! the Laboratory's shelf ("Movement clip") or the store.
//!
//! - **Its data**: the rig, the surface and the bind of the fixture arm; the authored clips and
//!   their sampled products; a [`Master`] holding the [`Motion`] domain whose occurrences "A" and
//!   "B" keep their own clip, transition, blend, distance and rate; the clip and channel whose
//!   curve is shown; the updates each occurrence had when the last play began.
//! - **Its rows**: the heading and "Remove"; "Occurrence A" and "Occurrence B" (each arm deformed
//!   by its own pose, seen from the side, shoulder at the top); "Joint curve" (the authored curve
//!   in grey, the samples in blue, the keys in gold); "Play 0.25 s", "Play 1 s", "Restart"; "A
//!   walks", "B walks", "Send B away", "Bring B near"; "Clip", "Curve"; "Retarget to a longer
//!   forearm", "Retarget to a turned wrist"; the status lines.
//! - **Its handlers**: every action runs at once (the fixture is small). Play advances the master
//!   on the kernel's clock by the span asked for, so a run is the same on every press; walking
//!   and distances are inputs on the domain's ports. Nothing is saved.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{Dir, LayoutStyle, Sizing, Visual, rgba};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_kernel::{DomainId, Master, PortId, SECOND, Time, Value as Input};
use lince_scene::{Pid, SceneOp, Text, Value};
use lince_workspace::model::StoreGroup;
use lince_world::math::Vec3;
use lince_world::motion::clip::MILLISECOND;
use lince_world::motion::curve::seconds;
use lince_world::motion::fixture::{self as clips, IDLE, TOLERANCE, TRANSITION, WALK};
use lince_world::motion::{Axis, Clip, Map, Motion, Occurrence, Sampled, State, inspect, retarget};
use lince_world::skin::fixture::{self, Arm, ELBOW, SHOULDER};
use lince_world::skin::{Bind, Rig};

use crate::store::{ComponentKinds, Entry};

/// The saved scene's native kind.
pub const KIND: &str = "laboratory.motion";
/// The workspace setting of its seeding (it has no default elements).
pub const SEEDED: &str = "laboratory.motion.seeded";
pub const TITLE: &str = "Movement clip";
pub const STATUS: &str = "Movement clip status";
pub const LINE_A: &str = "Movement clip A";
pub const LINE_B: &str = "Movement clip B";
pub const EVENT: &str = "Movement clip event";
pub const CURVE: &str = "Movement clip curve";
pub const ERROR: &str = "Movement clip error";
pub const RETARGET: &str = "Movement clip retarget";
pub const VIEWS: [&str; 2] = ["Occurrence A", "Occurrence B"];
pub const CURVE_VIEW: &str = "Joint curve";
const REMOVE: &str = "Remove this Castle from the workspace";

/// The occurrences' names, as their ports know them.
const NAMES: [&str; 2] = ["A", "B"];
/// Metres from the viewer: near, and sent away (beyond the reduced rate's distance).
const NEAR_M: f32 = 3.0;
const AWAY_M: f32 = 30.0;
/// Each occurrence's view: a square of this many px, the shoulder this far below its top, and
/// this many px a metre.
const ARM_PX: f32 = 200.0;
const SHOULDER_PX: f32 = 16.0;
const PX_PER_M: f32 = 210.0;
const CURVE_W: f32 = 420.0;
const CURVE_H: f32 = 140.0;
const DOT: f32 = 3.0;
const KEY: f32 = 7.0;
/// Authored points drawn on the curve.
const POINTS: usize = 121;

/// The store's entry.
pub const ENTRY: Entry = Entry {
    kind: KIND,
    name: TITLE,
    description: "Two occurrences of a rigged arm playing authored clips: an idle-to-walk transition, a joint curve against its samples, update rates by distance and retargeting.",
    size: [700.0, 1_000.0],
    group: StoreGroup::Castles,
};

/// The Movement clip on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind,
    is_default,
    declare,
    forget,
    starting: starting_settings,
    seeded: SEEDED,
    seed_ops,
};

pub fn is_kind(kind: &str) -> bool {
    kind == KIND
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

pub fn starting_settings(_kind: &str) -> Vec<(Text, Value)> {
    Vec::new()
}

/// The Laboratory shelf's "Movement clip": one placed at the centre of the view.
pub fn place(w: &mut World) {
    if !crate::store::add_item(w, KIND) {
        w.notices
            .push(Arc::from("The Movement clip could not be placed here."));
    }
}

/// What the views show, in px.
#[derive(Clone, Debug, Default, PartialEq)]
struct Views {
    arms: [Vec<[f32; 2]>; 2],
    authored: Vec<[f32; 2]>,
    samples: Vec<[f32; 2]>,
    keys: Vec<[f32; 2]>,
}

/// Every line and label, computed together.
struct Lines {
    status: String,
    occurrences: [String; 2],
    curve: String,
    clip: String,
    channel: String,
    views: Views,
}

/// The player's state.
struct Playing {
    rig: Rig,
    arm: Arm,
    bind: Bind,
    clips: Vec<Clip>,
    sampled: Vec<Sampled>,
    master: Master,
    id: DomainId,
    /// The clip and channel whose curve is shown.
    clip: usize,
    channel: usize,
    /// Each occurrence's updates when the last play began, and the span played.
    marks: [u64; 2],
    played: Time,
    /// The sampled clips against the authored curves, measured once.
    error: String,
}

/// An occurrence's view px for a point of the rig's side (x right, y up), shoulder at the top.
fn project_arm(p: Vec3) -> [f32; 2] {
    [
        (ARM_PX * 0.5 + p.x * PX_PER_M).clamp(0.0, ARM_PX - DOT),
        (SHOULDER_PX - p.y * PX_PER_M).clamp(0.0, ARM_PX - DOT),
    ]
}

impl Playing {
    fn fixture() -> Result<Playing, String> {
        let rig = fixture::rig();
        let arm = fixture::arm();
        let bind = fixture::bind(&rig, &arm).map_err(|e| e.to_string())?;
        let authored = clips::clips();
        let sampled = clips::sampled(&rig).map_err(|e| e.to_string())?;
        let mut motion =
            Motion::new("Movement", rig.len(), sampled.clone()).map_err(|e| e.to_string())?;
        for name in NAMES {
            motion
                .add(name, IDLE, TRANSITION, NEAR_M)
                .map_err(|e| e.to_string())?;
        }
        let mut master = Master::new();
        let id = master.add(Box::new(motion));
        master.advance_to(0);

        let mut inside = true;
        let parts: Vec<String> = authored
            .iter()
            .zip(&sampled)
            .map(|(c, s)| {
                let measured = s.measure(c, MILLISECOND);
                inside &= measured <= s.error;
                format!(
                    "{} {:.4}° of {:.4}° at {} Hz",
                    c.name, measured, s.error, s.rate
                )
            })
            .collect();
        let error = format!(
            "{}: {} (checked every millisecond against the authored curves; tolerance {}°)",
            if inside {
                "Sampled clips inside their stated error"
            } else {
                "Outside the stated error"
            },
            parts.join(" · "),
            TOLERANCE
        );
        let channel = authored
            .get(WALK)
            .and_then(|c| c.channel(ELBOW, Axis::Z))
            .unwrap_or(0);
        Ok(Playing {
            rig,
            arm,
            bind,
            clips: authored,
            sampled,
            master,
            id,
            clip: WALK,
            channel,
            marks: [0; 2],
            played: 0,
            error,
        })
    }

    /// The domain's state now.
    fn state(&self) -> Option<State> {
        let snapshot = self.master.domain(self.id)?.get_state();
        snapshot.state.downcast::<State>().ok().map(|s| *s)
    }

    fn clip_name(&self, c: usize) -> &str {
        self.clips.get(c).map_or("?", |c| c.name.as_str())
    }

    /// Occurrence `k`'s port `<name>.<suffix>`.
    fn port(&self, k: usize, suffix: &str) -> Option<PortId> {
        let name = format!("{}.{suffix}", NAMES.get(k)?);
        let domain = self.master.domain(self.id)?;
        domain
            .ports()
            .iter()
            .position(|p| p.name == name)
            .and_then(|i| PortId::try_from(i).ok())
    }

    fn input(&mut self, k: usize, suffix: &str, value: Input) -> Result<(), String> {
        let port = self
            .port(k, suffix)
            .ok_or_else(|| format!("occurrence {k} has no port {suffix}"))?;
        self.master
            .set_input(self.id, port, value)
            .map_err(|e| e.to_string())
    }

    /// The master advanced by `span` on the kernel's clock.
    fn play(&mut self, span: Time) -> String {
        if let Some(s) = self.state() {
            for (mark, o) in self.marks.iter_mut().zip(&s.occurrences) {
                *mark = o.updates;
            }
        }
        self.played = span;
        let to = self.master.now().saturating_add(span);
        let done = self.master.advance_to(to);
        format!(
            "Played {:.2} s to {:.3} s: {} occurrence updates",
            seconds(span),
            seconds(to),
            done.work
        )
    }

    /// Occurrence `k` enters Walk now.
    fn walk(&mut self, k: usize) -> String {
        let name = NAMES.get(k).copied().unwrap_or("?");
        let already = self
            .state()
            .and_then(|s| s.occurrences.get(k).map(|o| o.target() == WALK))
            .unwrap_or(false);
        if already {
            return format!("{name} walks already.");
        }
        let now = self.master.now();
        match self.input(k, "clip", Input::Int(WALK as i64)) {
            Ok(()) => format!(
                "{name} enters Walk at {:.3} s over {:.1} s.",
                seconds(now),
                seconds(TRANSITION)
            ),
            Err(e) => format!("Refused: {e}"),
        }
    }

    /// Occurrence `k` is `metres` from the viewer.
    fn distance(&mut self, k: usize, metres: f32) -> String {
        let name = NAMES.get(k).copied().unwrap_or("?");
        match self.input(k, "distance", Input::Real(f64::from(metres))) {
            Ok(()) => format!("{name} is {metres:.0} m away."),
            Err(e) => format!("Refused: {e}"),
        }
    }

    /// Walk retargeted to `target`, matched by joint names.
    fn retarget_to(&self, target: &Rig, label: &str) -> String {
        let Some(walk) = self.clips.get(WALK) else {
            return "Refused: there is no Walk clip.".to_string();
        };
        match retarget(walk, &self.rig, target, &Map::by_name(&self.rig, target)) {
            Ok(r) => match Sampled::bake(&r, TOLERANCE) {
                Ok(s) => {
                    let mut joints: Vec<String> = Vec::new();
                    for ch in &r.channels {
                        if let Some(j) = target.joints.get(usize::from(ch.joint))
                            && !joints.contains(&j.name)
                        {
                            joints.push(j.name.clone());
                        }
                    }
                    format!(
                        "Retargeted Walk to {label}: {} channels on {} · from {} · sampled at {} Hz within {:.4}°",
                        r.channels.len(),
                        joints.join(", "),
                        r.lineage.join(" ← "),
                        s.rate,
                        s.error
                    )
                }
                Err(e) => format!("Refused: {e}"),
            },
            Err(e) => format!("Refused: {e}"),
        }
    }

    fn occurrence_line(&self, k: usize, o: &Occurrence) -> String {
        let playing = match o.transition {
            Some(t) => format!(
                "{} → {} · blend {:.2}",
                self.clip_name(o.clip),
                self.clip_name(t.to),
                o.blend
            ),
            None => self.clip_name(o.clip).to_string(),
        };
        let recent = o
            .updates
            .saturating_sub(self.marks.get(k).copied().unwrap_or(0));
        format!(
            "{}: {playing} · {} Hz at {:.0} m · {} updates, {recent} in the last {:.2} s · shoulder {:.0}° · elbow {:.0}°",
            o.name,
            o.rate.hertz(),
            o.distance,
            o.updates,
            seconds(self.played),
            o.pose.bend(usize::from(SHOULDER), Vec3::Z),
            o.pose.bend(usize::from(ELBOW), Vec3::Z)
        )
    }

    fn lines(&self) -> Lines {
        let state = self.state();
        let now = state.as_ref().map_or(0, |s| s.now);
        let mut occurrences = [String::new(), String::new()];
        let mut views = Views::default();
        if let Some(s) = &state {
            for (k, o) in s.occurrences.iter().enumerate().take(2) {
                occurrences[k] = self.occurrence_line(k, o);
                if let Ok(d) = self
                    .bind
                    .deform(&self.rig, &self.arm.surface, &o.pose, &[1.0])
                {
                    views.arms[k] = d.positions.iter().map(|p| project_arm(*p)).collect();
                }
            }
        }
        let sampled_bytes: usize = self.sampled.iter().map(Sampled::bytes).sum();
        let status = format!(
            "{} occurrences · {} joints · {} · {:.1} KiB sampled · time {:.3} s",
            state.as_ref().map_or(0, |s| s.occurrences.len()),
            self.rig.len(),
            self.sampled
                .iter()
                .map(|s| format!("{} {:.1} s at {} Hz", s.name, seconds(s.duration), s.rate))
                .collect::<Vec<_>>()
                .join(", "),
            sampled_bytes as f64 / 1024.0,
            seconds(now)
        );
        let view = self
            .clips
            .get(self.clip)
            .zip(self.sampled.get(self.clip))
            .and_then(|(c, s)| inspect(c, s, &self.rig, self.channel, POINTS));
        let (curve, channel) = match &view {
            Some(v) => {
                let (mut lo, mut hi) = v
                    .authored
                    .iter()
                    .chain(&v.samples)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(_, y)| {
                        (lo.min(y), hi.max(y))
                    });
                let pad = ((hi - lo) * 0.1).max(1.0);
                lo -= pad;
                hi += pad;
                let duration = v.duration.max(1) as f64;
                let at = |t: Time, y: f64, size: f32| {
                    [
                        ((t as f64 / duration) as f32 * (CURVE_W - size))
                            .clamp(0.0, CURVE_W - size),
                        (((hi - y) / (hi - lo)) as f32 * (CURVE_H - size))
                            .clamp(0.0, CURVE_H - size),
                    ]
                };
                views.authored = v.authored.iter().map(|&(t, y)| at(t, y, DOT)).collect();
                views.samples = v.samples.iter().map(|&(t, y)| at(t, y, DOT)).collect();
                views.keys = v.keys.iter().map(|k| at(k.at, k.value, KEY)).collect();
                (v.line(), format!("Curve: {} {}", v.joint, v.axis.name()))
            }
            None => ("No curve to show.".to_string(), "Curve".to_string()),
        };
        Lines {
            status,
            occurrences,
            curve,
            clip: format!("Clip: {}", self.clip_name(self.clip)),
            channel,
            views,
        }
    }
}

/// One Movement clip, kept for its item.
struct MotionLab {
    item: ItemId,
    inert: bool,
    play: RefCell<Option<Playing>>,
    status: Signal<Arc<str>>,
    a: Signal<Arc<str>>,
    b: Signal<Arc<str>>,
    event: Signal<Arc<str>>,
    curve: Signal<Arc<str>>,
    error: Signal<Arc<str>>,
    retarget: Signal<Arc<str>>,
    clip: Signal<Arc<str>>,
    channel: Signal<Arc<str>>,
    views: Signal<Arc<Views>>,
}

/// The players declared.
#[derive(Default)]
struct MotionLabs(RefCell<Vec<Rc<MotionLab>>>);

/// Declares item `item` as a Movement clip; false for another kind.
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    _settings: &[(Text, Value)],
    _pid: Pid,
    _ws: u8,
) -> bool {
    if kind != KIND {
        return false;
    }
    let root = w.rt.root();
    let inert = w.is_inert(item);
    let playing = Playing::fixture();
    let (first, error) = match &playing {
        Ok(p) => ("Playing the arm…".to_string(), p.error.clone()),
        Err(e) => (
            format!("The fixture clips did not load: {e}"),
            String::new(),
        ),
    };
    let lab = w.within(root, |w| {
        let text = |w: &mut World, s: &str| w.signal(Arc::<str>::from(s));
        Rc::new(MotionLab {
            item,
            inert,
            play: RefCell::new(playing.ok()),
            status: text(w, &first),
            a: text(w, ""),
            b: text(w, ""),
            event: text(w, "Nothing played yet."),
            curve: text(w, ""),
            error: text(w, &error),
            retarget: text(w, "Nothing retargeted yet."),
            clip: text(w, "Clip"),
            channel: text(w, "Curve"),
            views: w.signal(Arc::new(Views::default())),
        })
    });
    if w.ext::<MotionLabs>().is_none() {
        w.set_ext(Rc::new(MotionLabs::default()));
    }
    if let Some(l) = w.ext::<MotionLabs>() {
        l.0.borrow_mut().push(lab.clone());
    }
    w.add_item(item, title, builder(lab.clone()));
    refresh(w, &lab);
    true
}

/// Items removed: their players go.
pub fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(l) = w.ext::<MotionLabs>() {
        l.0.borrow_mut().retain(|lab| !items.contains(&lab.item));
    }
}

/// Every line computed again from the player's state.
fn refresh(w: &mut World, lab: &MotionLab) {
    let lines = {
        let slot = lab.play.borrow();
        let Some(p) = slot.as_ref() else {
            return;
        };
        p.lines()
    };
    let [a, b] = lines.occurrences;
    w.set(lab.status, Arc::from(lines.status));
    w.set(lab.a, Arc::from(a));
    w.set(lab.b, Arc::from(b));
    w.set(lab.curve, Arc::from(lines.curve));
    w.set(lab.clip, Arc::from(lines.clip));
    w.set(lab.channel, Arc::from(lines.channel));
    w.set(lab.views, Arc::new(lines.views));
}

/// Runs `f` on the player's state (not while inert), then refreshes; `f`'s text, if any, goes to
/// line `to`.
fn edit(
    w: &mut World,
    lab: &MotionLab,
    to: Option<Signal<Arc<str>>>,
    f: impl FnOnce(&mut Playing) -> Option<String>,
) {
    if lab.inert {
        return;
    }
    let said = {
        let mut slot = lab.play.borrow_mut();
        let Some(p) = slot.as_mut() else {
            return;
        };
        f(p)
    };
    if let (Some(line), Some(text)) = (to, said) {
        w.set(line, Arc::from(text));
    }
    refresh(w, lab);
}

/// A button of the player that says what it did on the event line.
fn action(
    w: &mut World,
    line: NodeIdx,
    lab: &Rc<MotionLab>,
    name: &str,
    f: impl Fn(&mut Playing) -> String + 'static,
) {
    let l = lab.clone();
    look::button(w, line, name, move |w| {
        let to = Some(l.event);
        edit(w, &l, to, |p| Some(f(p)))
    });
}

/// A canvas of fixed size named `name`.
fn canvas(w: &mut World, parent: NodeIdx, name: &str, width: f32, height: f32) -> NodeIdx {
    let c = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle {
            dir: Dir::Free,
            ..LayoutStyle::default()
        }
        .fixed(width, height),
        Visual {
            fill: rgba(245, 243, 238, 255),
            border: 1.0,
            border_colour: look::INK,
            ..Visual::NONE
        },
    );
    w.semantics(
        c,
        Semantics {
            role: Role::Group,
            name: Some(name.into()),
            ..Default::default()
        },
    );
    c
}

/// Dots of `size` px at `points` inside `canvas`.
fn dots(w: &mut World, canvas: NodeIdx, points: &[[f32; 2]], size: f32, fill: u32) {
    for &at in points {
        w.node(
            canvas,
            NodeKind::Box,
            LayoutStyle {
                free_pos: at,
                ..LayoutStyle::default().fixed(size, size)
            },
            Visual {
                fill,
                ..Visual::NONE
            },
        );
    }
}

/// The builder of a Movement clip.
fn builder(lab: Rc<MotionLab>) -> Builder {
    Rc::new(move |w: &mut World, item: ItemId, root| {
        let frame = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(6.0)
                .clip(),
            look::panel_visual(),
        );
        w.semantics(
            frame,
            Semantics {
                role: Role::Group,
                name: Some(TITLE.into()),
                ..Default::default()
            },
        );
        let header = look::row(w, frame, 12.0);
        let title = w.label(
            header,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            look::text(22.0, look::INK),
            TITLE,
        );
        w.rows.handlers.entry(title).or_default().drag = true;
        let remove = w.label(
            header,
            LayoutStyle::default().pad(4.0),
            look::text(look::BODY, look::ACCENT),
            "Remove",
        );
        look::make_button(w, remove, Some(REMOVE.into()), move |w| w.remove(&[item]));
        look::paragraph(
            w,
            frame,
            look::SMALL,
            look::MUTED,
            "Two occurrences of the rigged arm from the side, shoulder at the top, each deformed by its own pose; below, the chosen joint curve: authored in grey, samples in blue, keys in gold.",
        );

        // The two occurrences.
        let row = look::row(w, frame, 12.0);
        let views = lab.views;
        let fills = [rgba(170, 70, 50, 220), rgba(40, 110, 220, 220)];
        for (k, (name, fill)) in VIEWS.iter().zip(fills).enumerate() {
            let c = canvas(w, row, name, ARM_PX, ARM_PX);
            w.effect(move |w| {
                let v = w.get(views);
                w.untrack(|w| {
                    if let Some(points) = v.arms.get(k) {
                        dots(w, c, points, DOT, fill);
                    }
                });
            });
        }

        // The joint curve.
        let c = canvas(w, frame, CURVE_VIEW, CURVE_W, CURVE_H);
        w.effect(move |w| {
            let v = w.get(views);
            w.untrack(|w| {
                dots(w, c, &v.authored, DOT, rgba(110, 110, 110, 255));
                dots(w, c, &v.samples, DOT, rgba(40, 110, 220, 255));
                dots(w, c, &v.keys, KEY, rgba(200, 160, 40, 255));
            });
        });

        // Time.
        let line = look::row(w, frame, 6.0);
        action(w, line, &lab, "Play 0.25 s", |p| p.play(SECOND / 4));
        action(w, line, &lab, "Play 1 s", |p| p.play(SECOND));
        action(w, line, &lab, "Restart", |p| match Playing::fixture() {
            Ok(mut fresh) => {
                fresh.clip = p.clip;
                fresh.channel = p.channel;
                *p = fresh;
                "Restarted: both occurrences idle at 0 s.".to_string()
            }
            Err(e) => format!("Refused: {e}"),
        });

        // Instance-local control.
        let line = look::row(w, frame, 6.0);
        action(w, line, &lab, "A walks", |p| p.walk(0));
        action(w, line, &lab, "B walks", |p| p.walk(1));
        action(w, line, &lab, "Send B away", |p| p.distance(1, AWAY_M));
        action(w, line, &lab, "Bring B near", |p| p.distance(1, NEAR_M));

        // The curve shown.
        let line = look::row(w, frame, 6.0);
        let (l, label) = (lab.clone(), lab.clip);
        look::bound_button(
            w,
            line,
            "Clip",
            move |w| w.get(label),
            move |w| {
                edit(w, &l, None, |p| {
                    p.clip = (p.clip + 1) % p.clips.len().max(1);
                    p.channel = 0;
                    None
                })
            },
        );
        let (l, label) = (lab.clone(), lab.channel);
        look::bound_button(
            w,
            line,
            "Curve",
            move |w| w.get(label),
            move |w| {
                edit(w, &l, None, |p| {
                    let n = p.clips.get(p.clip).map_or(1, |c| c.channels.len().max(1));
                    p.channel = (p.channel + 1) % n;
                    None
                })
            },
        );

        // Retargeting.
        let line = look::row(w, frame, 6.0);
        let l = lab.clone();
        look::button(w, line, "Retarget to a longer forearm", move |w| {
            let to = Some(l.retarget);
            edit(w, &l, to, |p| {
                let target = fixture::longer_forearm(&p.rig);
                Some(p.retarget_to(&target, "a longer forearm"))
            })
        });
        let l = lab.clone();
        look::button(w, line, "Retarget to a turned wrist", move |w| {
            let to = Some(l.retarget);
            edit(w, &l, to, |p| {
                let target = clips::turned_wrist(&p.rig);
                Some(p.retarget_to(&target, "a turned wrist"))
            })
        });

        let lines = [
            (STATUS, lab.status),
            (LINE_A, lab.a),
            (LINE_B, lab.b),
            (EVENT, lab.event),
            (CURVE, lab.curve),
            (ERROR, lab.error),
            (RETARGET, lab.retarget),
        ];
        for (name, signal) in lines {
            look::status(w, frame, name, move |w| w.get(signal));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_player_walks_two_occurrences_inspects_a_curve_and_retargets() {
        assert!(is_kind(KIND) && !is_default(KIND) && !is_kind("laboratory.rig"));
        let mut p = Playing::fixture().expect("the fixture loads");
        let l = p.lines();
        assert!(
            l.status
                .starts_with("2 occurrences · 5 joints · Idle 2.0 s at 30 Hz, Walk 1.0 s at 60 Hz"),
            "{}",
            l.status
        );
        assert!(
            l.occurrences[0].starts_with("A: Idle · 60 Hz at 3 m"),
            "{}",
            l.occurrences[0]
        );
        assert!(l.views.arms[0].len() == 152 && l.views.arms[1].len() == 152);
        assert!(
            l.curve.starts_with(
                "Walk · Elbow Z: 5 smooth keys from 15.0° to 40.0° · sampled at 60 Hz"
            ),
            "{}",
            l.curve
        );
        assert_eq!(l.channel, "Curve: Elbow Z");
        assert_eq!(l.views.keys.len(), 5);
        assert_eq!(l.views.authored.len(), POINTS);
        assert!(
            p.error
                .starts_with("Sampled clips inside their stated error: Idle "),
            "{}",
            p.error
        );

        // A walks at 0 s; after a second it walks; B starts at 1 s and is half way at 1.25 s.
        assert_eq!(p.walk(0), "A enters Walk at 0.000 s over 0.4 s.");
        assert_eq!(p.walk(0), "A walks already.");
        p.play(SECOND);
        let l = p.lines();
        assert!(
            l.occurrences[0].starts_with("A: Walk · 60 Hz at 3 m"),
            "{}",
            l.occurrences[0]
        );
        assert!(
            l.occurrences[1].starts_with("B: Idle · 60 Hz at 3 m"),
            "{}",
            l.occurrences[1]
        );
        p.walk(1);
        p.play(SECOND / 4);
        let l = p.lines();
        assert!(
            l.occurrences[1].starts_with("B: Idle → Walk · blend 0."),
            "{}",
            l.occurrences[1]
        );
        p.play(SECOND);
        assert!(p.lines().occurrences[1].starts_with("B: Walk · 60 Hz"));

        // Sent away: the lower rate; brought near: the full rate again.
        p.distance(1, AWAY_M);
        p.play(SECOND);
        let l = p.lines();
        assert!(
            l.occurrences[1].starts_with("B: Walk · 15 Hz at 30 m · "),
            "{}",
            l.occurrences[1]
        );
        let s = p.state().expect("a state");
        let recent = s.occurrences[1].updates - p.marks[1];
        assert!((14..=16).contains(&recent), "{recent}");
        let recent_a = s.occurrences[0].updates - p.marks[0];
        assert!((59..=61).contains(&recent_a), "{recent_a}");
        p.distance(1, NEAR_M);
        p.play(SECOND);
        assert!(p.lines().occurrences[1].starts_with("B: Walk · 60 Hz at 3 m"));

        // Retargets.
        let longer = fixture::longer_forearm(&p.rig);
        let said = p.retarget_to(&longer, "a longer forearm");
        assert!(
            said.starts_with(
                "Retargeted Walk to a longer forearm: 3 channels on Shoulder, Elbow, Wrist"
            ),
            "{said}"
        );
        let turned = clips::turned_wrist(&p.rig);
        let said = p.retarget_to(&turned, "a turned wrist");
        assert!(
            said.starts_with("Refused: Wrist's rest axes are turned 90°"),
            "{said}"
        );
    }
}
