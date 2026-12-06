//! A case carried out in the running program: each step through the Stage's own input lane, each
//! wait and expectation polled against what Content and the Stage say.
//!
//! **A wait that cannot succeed ends early.** A wait polls up to the case's `timeout`, but a wait
//! on a control (`wait for`, `expect`, `wait gone`, and the look for the control a press, a hover,
//! a drag or a wheel acts on) fails at once, with the reason it would have given at the timeout,
//! when one of two rules says that waiting longer cannot change its outcome:
//! - **off the output**: the control is there and placed off the output, and scrolling it into
//!   view ([`Run::reveal`]) leaves it at the same place [`OFF_TRIES`] times over at least
//!   [`OFF_FOR`];
//! - **no progress**: nothing in the program changed for the case's `patience` (5 s by default):
//!   not the accessible tree (its controls, names, values, states and boxes), not the jobs (none
//!   in flight, none started or landed), not the Stage's transactions from Content, not where the
//!   Stage places the awaited control; and the program is not busy elsewhere: no child process
//!   (a bounded worker), less than half a core spent ([`COMPUTING`]), the Stage's layout asleep.
//!
//! The expectations themselves are as strict as ever: a rule only stops a poll whose last look
//! failed, with that look's reason. Waits on a state that is still changing keep their whole
//! timeout: `moving`, `wait rest`, `settle` and the placing of every store kind are not watched,
//! and anything that moves or computes counts as a change. `patience 0` in a case (or
//! `drive --patient`) turns both rules off.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use lince_content::jobs::Poster;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, Role};
use lince_content::world::World;
use lince_stage::stage::proto::StageCtl;
use lince_stage::stage::{PointerCtl, StageStatus};
use serde_json::json;

use super::case::{Case, Payload, State, Step, Target};
use super::find::{self, Found};
use super::input;

/// What the window run lends a case: the Stage's control lane and status, Content's poster, the
/// way onto the Stage thread, and the first output.
pub struct Reach<'a> {
    pub ctl: &'a mut lince_wire::Sender<StageCtl>,
    pub status: &'a StageStatus,
    pub poster: Option<Poster>,
    pub adder: crate::adding::Adder,
    /// The first output: device px and scale.
    pub output: ([u32; 2], f32),
    /// Whether the host gives its picture back (`painted`, `snapshot`).
    pub picture: bool,
    /// Where pictures and crops are written.
    pub out_dir: PathBuf,
}

/// A control Content has, where the Stage shows it.
#[derive(Clone, Debug)]
struct Seen {
    found: Found,
    /// Its box on the first output, logical px; `None`: no view shows it there.
    at: Option<[f32; 4]>,
    /// Where the Stage places it, logical px, on the output or off it; `None`: hidden, or no view
    /// places it.
    placed: Option<[f32; 4]>,
    hidden: bool,
}

/// How many tries to scroll a control into view, at least, before the off-output rule ends its
/// wait.
const OFF_TRIES: u32 = 3;
/// How long, at least, a control stays at one place off the output before that rule ends its wait.
const OFF_FOR: Duration = Duration::from_millis(500);
/// How often the no-progress rule looks at the program.
const SAMPLE: Duration = Duration::from_millis(250);
/// The share of one core the program spends, between two looks of the no-progress rule, from
/// which it counts as computing (a change): a solve on a thread of its own that shows nothing
/// until it ends.
const COMPUTING: f64 = 0.5;

/// Whether this process has a child process (a bounded worker, a converter): the program waits
/// on work done elsewhere, which counts as a change for the no-progress rule.
fn children_running() -> bool {
    std::fs::read_dir("/proc/self/task").is_ok_and(|tasks| {
        tasks.flatten().any(|task| {
            std::fs::read_to_string(task.path().join("children"))
                .is_ok_and(|children| !children.trim().is_empty())
        })
    })
}

/// Whether the program spent at least [`COMPUTING`] of a core since the last look (`last`: when,
/// and its CPU time then, ms), which this look replaces.
fn computing(last: &mut Option<(Instant, f64)>, now: Instant, cpu_ms: f64) -> bool {
    let busy = last.is_some_and(|(then, cpu)| {
        let wall = now.duration_since(then).as_secs_f64() * 1e3;
        wall > 0.0 && (cpu_ms - cpu) / wall >= COMPUTING
    });
    *last = Some((now, cpu_ms));
    busy
}

/// The off-output rule: a control that is there, off the output, and stays at the same place
/// through the tries to scroll it into view.
#[derive(Clone, Copy, Debug, Default)]
struct OffOutput {
    node: Option<NodeIdx>,
    at: [f32; 4],
    first: Option<Instant>,
    tries: u32,
}

impl OffOutput {
    /// Notes a try at `now` to scroll control `node`, placed at `at` off the output, into view:
    /// whether it has stayed at that place through [`OFF_TRIES`] tries over [`OFF_FOR`]. Another
    /// control or another place starts the count again.
    fn stuck(&mut self, node: NodeIdx, at: [f32; 4], now: Instant) -> bool {
        let same =
            self.node == Some(node) && self.at.iter().zip(&at).all(|(a, b)| (a - b).abs() <= 0.5);
        if !same {
            *self = OffOutput {
                node: Some(node),
                at,
                first: Some(now),
                tries: 1,
            };
            return false;
        }
        self.tries += 1;
        self.tries >= OFF_TRIES
            && self
                .first
                .is_some_and(|first| now.duration_since(first) >= OFF_FOR)
    }
}

/// The no-progress rule: what the program showed at each look, and since when it is the same.
#[derive(Clone, Copy, Debug)]
struct Stillness {
    patience: Duration,
    last: Option<u64>,
    since: Instant,
}

impl Stillness {
    fn new(patience: Duration, now: Instant) -> Self {
        Stillness {
            patience,
            last: None,
            since: now,
        }
    }

    /// Notes a look at `now` (`None`: the program is busy or could not be asked, which counts as
    /// a change): whether it has shown the same for the whole patience.
    fn still(&mut self, sample: Option<u64>, now: Instant) -> bool {
        if sample.is_none() || sample != self.last {
            self.last = sample;
            self.since = now;
            return false;
        }
        now.duration_since(self.since) >= self.patience
    }
}

/// What a step says about itself in the record.
type Told = Result<Option<serde_json::Value>, String>;

struct Run<'a> {
    r: Reach<'a>,
    timeout: Duration,
    /// The no-progress rule's patience; `None`: every wait polls its whole timeout (both rules
    /// off).
    patience: Option<Duration>,
    /// The step being carried out, as the case writes it: what a wait that ends early names.
    awaited: String,
    /// The off-output rule's count in the poll under way.
    off: OffOutput,
    /// The no-progress rule's last look at the program's CPU time: when, and the time then (ms).
    cpu_seen: Option<(Instant, f64)>,
    /// Why the poll under way gives up now (the off-output rule), set by [`Run::sought`].
    give_up: Option<String>,
    /// The usable rectangle the case set, logical px.
    usable: Option<[f32; 4]>,
}

fn meets(a: [f32; 4], b: [f32; 4]) -> Option<[f32; 4]> {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    let (x1, y1) = (
        (a[0] + a[2]).min(b[0] + b[2]),
        (a[1] + a[3]).min(b[1] + b[3]),
    );
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// Of every control the target names, the one on the output: the last of several unless `#N`
/// chose.
fn pick(t: &Target, all: &[Seen]) -> Result<Seen, String> {
    if let Some(s) = all.iter().rev().find(|s| s.at.is_some()) {
        return Ok(s.clone());
    }
    Err(match all.last() {
        None => format!("no {t}"),
        Some(s) if s.hidden => format!("{t} is hidden"),
        Some(_) => format!("{t} is not on the output"),
    })
}

fn boxed(b: [f32; 4]) -> String {
    format!("[{:.1} {:.1} {:.1} {:.1}]", b[0], b[1], b[2], b[3])
}

/// Relative luminance of an sRGB colour (WCAG).
fn luminance(rgb: [u8; 3]) -> f64 {
    let lin = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.040_45 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])
}

/// The contrast ratio of two colours (1 to 21).
pub(super) fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Of a crop's pixels (RGB): its background (the most frequent colour, in steps of 8 a channel)
/// and how many pixels stand out from it with a contrast of at least 3 (`05am` §4, §5).
pub(super) fn ink(pixels: &[[u8; 3]]) -> ([u8; 3], usize) {
    let mut counts: std::collections::HashMap<[u8; 3], usize> = std::collections::HashMap::new();
    for p in pixels {
        *counts
            .entry([p[0] & 0xF8, p[1] & 0xF8, p[2] & 0xF8])
            .or_default() += 1;
    }
    let background = counts
        .into_iter()
        .max_by_key(|(colour, n)| (*n, *colour))
        .map_or([0, 0, 0], |(c, _)| c);
    (
        background,
        pixels
            .iter()
            .filter(|p| contrast(**p, background) >= 3.0)
            .count(),
    )
}

impl Run<'_> {
    fn poster(&self) -> Result<&Poster, String> {
        self.r
            .poster
            .as_ref()
            .ok_or_else(|| "the Content thread gave no poster".to_string())
    }

    fn send(&mut self, m: StageCtl) {
        self.r.ctl.flush();
        self.r.ctl.send(m);
        self.r.ctl.flush();
    }

    fn frames(&self) -> u64 {
        self.r.status.frames[0].load(Ordering::Relaxed)
    }

    /// The first output in logical px.
    fn output(&self) -> [f32; 4] {
        let s = self.r.output.1.max(1e-3);
        [
            0.0,
            0.0,
            self.r.output.0[0] as f32 / s,
            self.r.output.0[1] as f32 / s,
        ]
    }

    /// Polls `f` until it succeeds or the case's timeout passes; the last reason then. For a
    /// state that may still be changing: neither rule of the module's doc ends it early.
    fn until<T>(&mut self, f: impl FnMut(&mut Self) -> Result<T, String>) -> Result<T, String> {
        self.poll(None, f)
    }

    /// [`Run::until`] for a wait on control `t`: it also ends, failed with the last reason, when
    /// the off-output or the no-progress rule says waiting longer cannot change its outcome.
    fn watched<T>(
        &mut self,
        t: &Target,
        f: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.poll(Some(t), f)
    }

    fn poll<T>(
        &mut self,
        watch: Option<&Target>,
        mut f: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let start = Instant::now();
        let deadline = start + self.timeout;
        let patience = self.patience;
        let watch = watch.filter(|_| patience.is_some());
        let mut still = patience
            .filter(|_| watch.is_some())
            .map(|patience| Stillness::new(patience, start));
        let mut next_look = start;
        self.off = OffOutput::default();
        self.give_up = None;
        self.cpu_seen = None;
        loop {
            let tried = f(self);
            let give_up = self.give_up.take();
            let e = match tried {
                Ok(v) => return Ok(v),
                Err(e) => e,
            };
            let now = Instant::now();
            if now >= deadline {
                return Err(format!("{e} (waited {:.1} s)", self.timeout.as_secs_f64()));
            }
            let Some(t) = watch else {
                thread::sleep(Duration::from_millis(15));
                continue;
            };
            if let Some(why) = give_up {
                return Err(format!(
                    "{e} ({why}: the wait ended after {:.1} s of its {:.1} s)",
                    start.elapsed().as_secs_f64(),
                    self.timeout.as_secs_f64()
                ));
            }
            if let Some(still) = still.as_mut()
                && now >= next_look
            {
                next_look = now + SAMPLE;
                let sample = self.sample(t);
                if still.still(sample, Instant::now()) {
                    return Err(format!(
                        "{e} (nothing changed for {:.1} s while waiting for {t} at `{}`: the accessible tree, the labels' values, the jobs, the Stage's transactions and where {t} is placed all stayed the same, so the wait ended after {:.1} s of its {:.1} s)",
                        still.patience.as_secs_f64(),
                        self.awaited,
                        start.elapsed().as_secs_f64(),
                        self.timeout.as_secs_f64()
                    ));
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
    }

    /// What the program shows now, as one number, for the no-progress rule: the accessible tree
    /// (controls, names, values, states, boxes), the jobs' counts, the Stage's transactions and
    /// where it places the controls `t` names. `None` when the program is busy (a job in flight,
    /// a child process, half a core or more spent since the last look, the Stage's layout awake)
    /// or the Content thread did not answer: each counts as a change.
    fn sample(&mut self, t: &Target) -> Option<u64> {
        use std::hash::{Hash, Hasher};
        let busy = computing(&mut self.cpu_seen, Instant::now(), cpu_ms());
        if busy || children_running() || self.r.status.dyn_awake.load(Ordering::Relaxed) {
            return None;
        }
        let txns = self.r.status.txns.load(Ordering::Relaxed);
        let content = find::ask(self.poster().ok()?, |w: &mut World| {
            (w.jobs.in_flight() == 0).then(|| {
                let mut h = std::hash::DefaultHasher::new();
                find::tree(w).hash(&mut h);
                let jobs = w.jobs.stats;
                (jobs.started, jobs.finished, jobs.cancelled).hash(&mut h);
                h.finish()
            })
        })
        .ok()??;
        let placed: Vec<Option<[u32; 4]>> = self
            .see(t)
            .ok()?
            .iter()
            .map(|s| s.placed.map(|b| b.map(f32::to_bits)))
            .collect();
        let mut h = std::hash::DefaultHasher::new();
        (content, txns, placed).hash(&mut h);
        Some(h.finish())
    }

    /// Every control the target names, each with where the Stage shows it.
    fn see(&mut self, t: &Target) -> Result<Vec<Seen>, String> {
        let target = t.clone();
        let found = find::ask(self.poster()?, move |w: &mut World| find::look(w, &target))?;
        let out = self.output();
        Ok(found
            .into_iter()
            .map(|found| {
                let located = self.r.adder.locate(0, found.item, found.slot, found.rect);
                let hidden = located.is_some_and(|(_, hidden)| hidden);
                let placed = located.map(|(b, _)| b).filter(|_| !hidden);
                let at = placed.filter(|b| meets(*b, out).is_some());
                Seen {
                    found,
                    at,
                    placed,
                    hidden,
                }
            })
            .collect())
    }

    /// The control the target names, on the output: the last of several unless `#N` chose.
    fn one(&mut self, t: &Target) -> Result<Seen, String> {
        let all = self.see(t)?;
        pick(t, &all)
    }

    /// [`Run::one`] for a step that looks for a control as a person does: one that is there but
    /// off the output (below a panel's fold, scrolled away in its list) is scrolled to before the
    /// next look ([`Run::reveal`]). The presses and the waits and expectations that a control
    /// shows go through it; the ones that it does not show (`gone`, `showing N`) do not, so they
    /// never scroll a panel to find what they test is away. A control the Stage places off the
    /// output that the scrolling leaves where it was is the off-output rule's (the module's doc).
    fn sought(&mut self, t: &Target) -> Result<Seen, String> {
        let all = self.see(t)?;
        match pick(t, &all) {
            Err(e) => {
                // Present but off the output: it may be scrolled away in its panel.
                if let Some(s) = all.last().filter(|s| !s.hidden) {
                    let (node, placed) = (s.found.node, s.placed);
                    self.reveal(node)?;
                    if let Some(at) = placed
                        && self.off.stuck(node, at, Instant::now())
                    {
                        self.give_up = Some(format!(
                            "it stays off the output at {} after {} tries to scroll it into view",
                            boxed(at),
                            self.off.tries
                        ));
                    }
                }
                Err(e)
            }
            found => found,
        }
    }

    /// Scrolls the containers that hold control `node` until it shows, as a person scrolls to a
    /// control before pressing it (`World::scroll_into_view`: nothing moves when it shows
    /// already), then has the Stage draw a frame with the move: a control below a panel's fold is
    /// otherwise pressed where the panel clips it, on nothing.
    fn reveal(&mut self, node: NodeIdx) -> Result<(), String> {
        find::ask(self.poster()?, move |w: &mut World| {
            w.scroll_into_view(node, 0.0)
        })?;
        // A turn later, the transaction that carries the move has gone to the Stage.
        find::ask(self.poster()?, |_: &mut World| ())?;
        let (before, t) = (self.frames(), Instant::now());
        self.send(StageCtl::Redraw { output: 0 });
        while self.frames() == before && t.elapsed() < Duration::from_secs(1) {
            thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    /// The middle of what shows of a control, device px.
    fn middle(&self, s: &Seen) -> [f64; 2] {
        let b =
            s.at.and_then(|b| meets(b, self.output()))
                .unwrap_or([0.0; 4]);
        let scale = f64::from(self.r.output.1);
        [
            f64::from(b[0] + b[2] / 2.0) * scale,
            f64::from(b[1] + b[3] / 2.0) * scale,
        ]
    }

    fn pointer(&mut self, pos: [f64; 2], kind: PointerCtl) {
        self.send(StageCtl::Pointer {
            output: 0,
            pos,
            kind,
        });
    }

    /// The pointer over the control, once it stands still: a control that moved since it was
    /// found is found again, so a press never lands where the control was.
    fn point_at(&mut self, t: &Target) -> Result<(Seen, [f64; 2]), String> {
        for _ in 0..4 {
            let seen = self.watched(t, |r| r.sought(t))?;
            self.reveal(seen.found.node)?;
            let seen = self.watched(t, |r| r.one(t))?;
            let p = self.middle(&seen);
            self.pointer(p, PointerCtl::Motion);
            thread::sleep(Duration::from_millis(40));
            let again = self.one(t)?;
            let moved = seen
                .at
                .zip(again.at)
                .is_none_or(|(a, b)| a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 0.5));
            if !moved {
                return Ok((again, p));
            }
        }
        Err(format!("{t} kept moving"))
    }

    fn click(&mut self, t: &Target, right: bool) -> Told {
        let (seen, p) = self.point_at(t)?;
        if seen.found.disabled {
            return Err(format!("{t} is disabled"));
        }
        let button = if right {
            lince_wire::button::RIGHT
        } else {
            lince_wire::button::LEFT
        };
        self.pointer(p, PointerCtl::Press { button });
        self.pointer(p, PointerCtl::Release { button });
        Ok(Some(json!({ "at": [p[0], p[1]] })))
    }

    /// `drag`: the left button pressed at `from` (the control's centre by default), the pointer
    /// moved through `path` about every 8 device px, a frame's time apart, then released at the
    /// last point. Points are logical px from the control's top-left corner.
    fn drag(&mut self, t: &Target, from: Option<[f32; 2]>, path: &[[f32; 2]], right: bool) -> Told {
        let (seen, centre) = self.point_at(t)?;
        if seen.found.disabled {
            return Err(format!("{t} is disabled"));
        }
        let b = seen.at.unwrap_or([0.0; 4]);
        let scale = f64::from(self.r.output.1);
        let at = |p: [f32; 2]| {
            [
                f64::from(b[0] + p[0]) * scale,
                f64::from(b[1] + p[1]) * scale,
            ]
        };
        let start = from.map_or(centre, at);
        let button = if right {
            lince_wire::button::RIGHT
        } else {
            lince_wire::button::LEFT
        };
        let frame = Duration::from_millis(16);
        self.pointer(start, PointerCtl::Motion);
        thread::sleep(frame);
        self.pointer(start, PointerCtl::Press { button });
        thread::sleep(frame);
        let mut last = start;
        for p in path {
            let end = at(*p);
            let steps = ((end[0] - last[0]).hypot(end[1] - last[1]) / 8.0)
                .ceil()
                .clamp(1.0, 256.0) as usize;
            for i in 1..=steps {
                let f = i as f64 / steps as f64;
                self.pointer(
                    [
                        last[0] + (end[0] - last[0]) * f,
                        last[1] + (end[1] - last[1]) * f,
                    ],
                    PointerCtl::Motion,
                );
                thread::sleep(frame);
            }
            thread::sleep(frame * 4);
            last = end;
        }
        self.pointer(last, PointerCtl::Release { button });
        Ok(Some(
            json!({ "from": [start[0], start[1]], "to": [last[0], last[1]] }),
        ))
    }

    fn key(&mut self, chord: &str) -> Told {
        let key = input::chord(chord)?;
        for pressed in [true, false] {
            self.send(StageCtl::KeyEvent {
                keysym: key.keysym,
                code: key.code,
                pressed,
                repeat: false,
                mods: lince_wire::Mods(key.mods),
                text: if pressed { key.text.clone() } else { None },
                t_dev: lince_wire::now_ns(),
            });
        }
        Ok(None)
    }

    fn type_text(&mut self, text: &str) -> Told {
        for ch in text.chars() {
            match input::typed(ch) {
                Some(key) => {
                    for pressed in [true, false] {
                        self.send(StageCtl::KeyEvent {
                            keysym: key.keysym,
                            code: key.code,
                            pressed,
                            repeat: false,
                            mods: lince_wire::Mods(key.mods),
                            text: if pressed { key.text.clone() } else { None },
                            t_dev: lince_wire::now_ns(),
                        });
                    }
                }
                None => self.send(StageCtl::Ime {
                    ev: lince_wire::ImeEvent::Commit {
                        text: ch.to_string().into(),
                    },
                    t_dev: lince_wire::now_ns(),
                }),
            }
        }
        Ok(None)
    }

    /// `settle`: `rest` for at most `seconds`; whether it came to rest goes into the record.
    fn settle(&mut self, seconds: f64) -> Told {
        Ok(Some(
            match self.rest_within(Duration::from_secs_f64(seconds)) {
                Ok(_) => json!({ "rest": true }),
                Err(e) => json!({ "rest": false, "why": e }),
            },
        ))
    }

    fn rest(&mut self) -> Told {
        self.rest_within(self.timeout.max(Duration::from_secs(40)))
    }

    fn rest_within(&mut self, limit: Duration) -> Told {
        let deadline = Instant::now() + limit;
        let mut last = (self.frames(), Instant::now());
        loop {
            let frames = self.frames();
            if frames != last.0 {
                last = (frames, Instant::now());
            }
            let s = self.r.status;
            let quiet = s.idle[0].load(Ordering::Relaxed)
                && s.text_quiet.load(Ordering::Relaxed)
                && !s.dyn_awake.load(Ordering::Relaxed);
            if quiet && last.1.elapsed() >= Duration::from_millis(250) {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the program did not come to rest: output idle {}, text quiet {}, layout awake {}, last frame {:.0} ms ago",
                    s.idle[0].load(Ordering::Relaxed),
                    s.text_quiet.load(Ordering::Relaxed),
                    s.dyn_awake.load(Ordering::Relaxed),
                    last.1.elapsed().as_secs_f64() * 1e3
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// The first output's picture as the Stage composes it now.
    fn picture(&mut self) -> Result<lince_stage::stage::SnapshotImage, String> {
        if !self.r.picture {
            return Err("this host gives no picture".into());
        }
        let before = self.r.status.snapshot_count.load(Ordering::Relaxed);
        self.send(StageCtl::Snapshot { output: 0 });
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.r.status.snapshot_count.load(Ordering::Relaxed) == before
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(5));
        }
        self.r
            .status
            .snapshots
            .lock()
            .map_err(|_| "the snapshots' lock is poisoned".to_string())?
            .pop()
            .ok_or_else(|| "the host gave no picture".to_string())
    }

    fn write_png(
        &self,
        name: &str,
        width: u32,
        height: u32,
        rgb: &[[u8; 3]],
    ) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.r.out_dir)
            .map_err(|e| format!("{}: {e}", self.r.out_dir.display()))?;
        let path = self.r.out_dir.join(format!("{name}.png"));
        let bytes: Vec<u8> = rgb.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let image = image::RgbImage::from_raw(width, height, bytes)
            .ok_or_else(|| "a picture's size and its bytes differ".to_string())?;
        image
            .save(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }

    /// A control's text on the frame (`05am` §5): inside its box, pixels that stand out from the
    /// box's background with a contrast of 3, three for each character of its name at least. A
    /// failed check keeps the crop.
    fn painted(&mut self, t: &Target, seen: &Seen) -> Told {
        if !self.r.picture {
            return Ok(Some(
                json!({ "skipped": "this host gives no picture; run with --host headless" }),
            ));
        }
        let image = self.picture()?;
        let scale = self.r.output.1;
        let b = seen
            .at
            .and_then(|b| meets(b, self.output()))
            .ok_or_else(|| format!("{t} is not on the output"))?;
        let (x0, y0) = (
            (b[0] * scale).floor().max(0.0) as u32,
            (b[1] * scale).floor().max(0.0) as u32,
        );
        let (x1, y1) = (
            (((b[0] + b[2]) * scale).ceil() as u32).min(image.width),
            (((b[1] + b[3]) * scale).ceil() as u32).min(image.height),
        );
        if x1 <= x0 || y1 <= y0 {
            return Err(format!("{t} has no pixels on the picture"));
        }
        let mut crop = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * image.width + x) * 4) as usize;
                match image.bgra.get(i..i + 3) {
                    Some(px) => crop.push([px[2], px[1], px[0]]),
                    None => return Err("the picture is smaller than its size says".into()),
                }
            }
        }
        let (background, standing_out) = ink(&crop);
        let needed = (seen
            .found
            .name
            .chars()
            .filter(|c| !c.is_whitespace())
            .count()
            * 3)
        .max(12);
        if standing_out >= needed {
            return Ok(Some(
                json!({ "pixels": standing_out, "background": background }),
            ));
        }
        let kept = self.write_png(
            &format!("unpainted-{}", seen.found.node),
            x1 - x0,
            y1 - y0,
            &crop,
        );
        Err(format!(
            "{t} is not painted: {standing_out} of the {needed} pixels needed stand out from its background{}",
            kept.map(|p| format!("; its crop is {}", p.display()))
                .unwrap_or_default()
        ))
    }

    fn expect(&mut self, t: &Target, state: &State) -> Told {
        match state {
            State::Absent => {
                return self.watched(t, |r| match r.see(t)?.iter().find_map(|s| s.at) {
                    Some(at) => Err(format!("{t} is on the output at {}", boxed(at))),
                    None => Ok(None),
                });
            }
            State::Showing(n) => {
                return self.watched(t, |r| {
                    let found = r.see(t)?.iter().filter(|s| s.at.is_some()).count();
                    if found == *n {
                        Ok(None)
                    } else {
                        Err(format!("{found} of {t} on the output, not {n}"))
                    }
                });
            }
            State::Still(seconds) => {
                let before = self.one(t)?.at.unwrap_or_default();
                thread::sleep(Duration::from_secs_f64(*seconds));
                let after = self.one(t)?.at.unwrap_or_default();
                return if before.iter().zip(after).all(|(a, b)| (a - b).abs() <= 0.5) {
                    Ok(Some(json!({ "box": after })))
                } else {
                    Err(format!(
                        "{t} moved from {} to {} in {seconds} s",
                        boxed(before),
                        boxed(after)
                    ))
                };
            }
            State::Moving => {
                return self.until(|r| {
                    let before = r.one(t)?.at.unwrap_or_default();
                    thread::sleep(Duration::from_millis(100));
                    let after = r.one(t)?.at.unwrap_or_default();
                    if before.iter().zip(after).any(|(a, b)| (a - b).abs() > 0.5) {
                        Ok(Some(json!({ "from": before, "to": after })))
                    } else {
                        Err(format!("{t} stays at {}", boxed(after)))
                    }
                });
            }
            State::Count(n) => {
                return self.watched(t, |r| {
                    let found = r.see(t)?.len();
                    if found == *n {
                        Ok(None)
                    } else {
                        Err(format!("{found} of {t}, not {n}"))
                    }
                });
            }
            State::Painted => {
                let seen = self.watched(t, |r| r.sought(t))?;
                thread::sleep(Duration::from_millis(60));
                return self.painted(t, &seen);
            }
            _ => {}
        }
        self.watched(t, |r| {
            let s = r.sought(t)?;
            let at = s.at.unwrap_or([0.0; 4]);
            let is = |ok: bool, otherwise: String| {
                if ok {
                    Ok(Some(json!({ "box": at })))
                } else {
                    Err(otherwise)
                }
            };
            match state {
                State::Shown => is(true, String::new()),
                State::Value(v) => is(
                    s.found
                        .value
                        .as_deref()
                        .is_some_and(|shown| find::names(v, shown)),
                    format!(
                        "{t} shows “{}”, not “{v}”",
                        s.found.value.as_deref().unwrap_or("")
                    ),
                ),
                State::Other(v) => match s
                    .found
                    .value
                    .as_deref()
                    .map(str::trim)
                    .filter(|shown| !shown.is_empty() && *shown != v.as_str())
                {
                    Some(shown) => Ok(Some(json!({ "box": at, "shows": shown }))),
                    None => Err(format!(
                        "{t} still shows “{}”",
                        s.found.value.as_deref().unwrap_or("")
                    )),
                },
                State::Focused => is(s.found.focused, format!("{t} does not have the keyboard")),
                State::Checked(on) => is(
                    s.found.checked == Some(*on),
                    format!("{t} is {}", if *on { "not checked" } else { "checked" }),
                ),
                State::Expanded(on) => is(
                    s.found.expanded == Some(*on),
                    format!("{t} is {}", if *on { "not expanded" } else { "expanded" }),
                ),
                State::Selected(on) => is(
                    s.found.selected == Some(*on),
                    format!("{t} is {}", if *on { "not selected" } else { "selected" }),
                ),
                State::Enabled(on) => is(
                    s.found.disabled != *on,
                    format!("{t} is {}", if *on { "disabled" } else { "enabled" }),
                ),
                State::Box(b, within) => is(
                    at.iter().zip(b).all(|(x, y)| (x - y).abs() <= *within),
                    format!("{t} is at {}, not {}", boxed(at), boxed(*b)),
                ),
                State::Measure(which, value, within) => {
                    let name = ["left edge", "top", "width", "height"]
                        .get(*which)
                        .copied()
                        .unwrap_or("box");
                    let found = at.get(*which).copied().unwrap_or(0.0);
                    is(
                        (found - value).abs() <= *within,
                        format!("the {name} of {t} is {found:.1}, not {value}"),
                    )
                }
                State::Above(other, gap, within) => {
                    let o = r.one(other)?.at.unwrap_or([0.0; 4]);
                    let found = o[1] - (at[1] + at[3]);
                    is(
                        (found - gap).abs() <= *within,
                        format!("{t} ends {found:.1} px above {other}, not {gap}"),
                    )
                }
                State::Inside => {
                    let u = r.usable.unwrap_or_else(|| r.output());
                    let inside = at[0] >= u[0] - 0.1
                        && at[1] >= u[1] - 0.1
                        && at[0] + at[2] <= u[0] + u[2] + 0.1
                        && at[1] + at[3] <= u[1] + u[3] + 0.1;
                    is(
                        inside,
                        format!("{t} at {} is not inside {}", boxed(at), boxed(u)),
                    )
                }
                State::Absent
                | State::Count(_)
                | State::Showing(_)
                | State::Still(_)
                | State::Moving
                | State::Painted => is(true, String::new()),
            }
        })
    }

    /// The store's kind a name stands for: its store name or its kind.
    fn kind(name: &str) -> Result<&'static crate::store::Entry, String> {
        crate::store::KINDS
            .iter()
            .find(|e| e.name == name || e.kind == name)
            .ok_or_else(|| format!("the store offers no “{name}”"))
    }

    fn place(&mut self, name: &str) -> Told {
        let kind = Self::kind(name)?.kind;
        match find::ask(self.poster()?, move |w: &mut World| {
            crate::store::add_item(w, kind)
        })? {
            true => Ok(None),
            false => Err(format!(
                "“{name}” was not placed: the Stage has stopped or the store is not installed"
            )),
        }
    }

    fn emit(&mut self, event: &str, payload: &Payload) -> Told {
        let (event, payload) = (event.to_string(), payload.clone());
        find::ask(self.poster()?, move |w: &mut World| -> Result<(), String> {
            let carried: Rc<dyn std::any::Any> = match payload {
                Payload::None => Rc::new(()) as Rc<dyn std::any::Any>,
                Payload::Item(title) => Rc::new(
                    find::item_named(w, &title)
                        .ok_or_else(|| format!("no item titled “{title}”"))?,
                ) as Rc<dyn std::any::Any>,
                Payload::Text(text) => {
                    Rc::new(Arc::<str>::from(text.as_str())) as Rc<dyn std::any::Any>
                }
                Payload::Number(n) => Rc::new(n) as Rc<dyn std::any::Any>,
            };
            let name = w.rt.event_name(&event);
            let root = w.rt.root();
            w.emit(root, name, carried);
            Ok(())
        })??;
        Ok(None)
    }

    /// The Record some live result shows under the title `from` gets the title `to`: an edit of
    /// its title's text, as a field bound to it makes one. Every view of the Record follows it;
    /// the backend gets it as it gets typing.
    fn retitle(&mut self, from: &str, to: &str) -> Told {
        let (from, to) = (from.to_string(), to.to_string());
        find::ask(self.poster()?, move |w: &mut World| -> Result<(), String> {
            let head = w
                .schema
                .id("head")
                .ok_or_else(|| "the catalogue has no title field".to_string())?;
            let shown: Vec<u64> = w
                .store
                .subs
                .values()
                .flat_map(|s| {
                    s.keys
                        .iter()
                        .map(|k| s.records.get(k).copied().unwrap_or(*k))
                })
                .collect();
            let record = shown
                .into_iter()
                .find(|r| *w.store.peek(*r, head).display() == *from)
                .ok_or_else(|| format!("no live result shows a Record titled “{from}”"))?;
            if w.edit_text(record, head, 0, from.len(), &to) {
                Ok(())
            } else {
                Err(format!("the title of “{from}” did not take the edit"))
            }
        })??;
        Ok(None)
    }

    /// A plain Record made now, through Content's store as any component's creation goes.
    fn create(&mut self, title: &str, body: &str, quantity: Option<f64>) -> Told {
        let (title, body) = (title.to_string(), body.to_string());
        find::ask(self.poster()?, move |w: &mut World| -> Result<(), String> {
            use lince_content::bus::Value;
            let field = |w: &World, name: &str| {
                w.schema
                    .id(name)
                    .ok_or_else(|| format!("the catalogue has no {name} field"))
            };
            let mut values = vec![(field(w, "head")?, Value::Text(Arc::from(title.as_str())))];
            if !body.is_empty() {
                values.push((field(w, "body")?, Value::Text(Arc::from(body.as_str()))));
            }
            if let Some(q) = quantity {
                values.push((
                    field(w, "quantity")?,
                    if q.fract() == 0.0 && q.abs() < 1e15 {
                        Value::Int(q as i64)
                    } else {
                        Value::Float(q)
                    },
                ));
            }
            w.create_record(values);
            Ok(())
        })??;
        Ok(None)
    }

    fn command(&mut self, path: &str) -> Told {
        if crate::commands::id_of(path).is_none() {
            return Err(format!("{path} is not a command of the table"));
        }
        let op = lince_workspace::model::Op::RunCommand(Arc::from(path));
        match find::ask(self.poster()?, move |w: &mut World| {
            w.ext::<crate::store::Placing>()
                .map(|p| p.workspace.model().push(op))
                .is_some()
        })? {
            true => Ok(None),
            false => Err("the workspace components are not installed".into()),
        }
    }

    /// Data dropped on the bare canvas from another program, as the Stage's side posts it.
    fn drop_data(&mut self, mime: &str, data: &str) -> Told {
        let (mime, data) = (mime.to_string(), data.to_string());
        find::ask(self.poster()?, move |w: &mut World| {
            crate::files::canvas_drop(w, &mime, data.as_bytes())
        })?;
        Ok(None)
    }

    /// The time a whole redraw of the first output takes, over `samples` forced frames: the mean
    /// and the longest, ms.
    fn frame_ms(&mut self, samples: usize) -> Result<(f64, f64), String> {
        let (mut total, mut worst) = (0.0, 0.0f64);
        for _ in 0..samples {
            let (before, t) = (self.frames(), Instant::now());
            self.send(StageCtl::Redraw { output: 0 });
            while self.frames() == before {
                if t.elapsed() > Duration::from_secs(5) {
                    return Err("the Stage drew no frame in 5 s".into());
                }
                thread::sleep(Duration::from_micros(200));
            }
            let ms = t.elapsed().as_secs_f64() * 1e3;
            total += ms;
            worst = worst.max(ms);
        }
        Ok((total / samples.max(1) as f64, worst))
    }

    /// Items of one kind added, doubling, until a frame takes longer than the budget or the limit
    /// is reached: how many the program held within the budget.
    fn stress(&mut self, name: &str, budget_ms: f64, limit: usize) -> Told {
        let kind = Self::kind(name)?.kind;
        let (mut placed, mut batch, mut within) = (0usize, 1usize, 0usize);
        let mut measurements = Vec::new();
        let (base, _) = self.frame_ms(10)?;
        while placed < limit {
            let n = batch.min(limit - placed);
            let added = find::ask(self.poster()?, move |w: &mut World| {
                (0..n).filter(|_| crate::store::add_item(w, kind)).count()
            })?;
            if added == 0 {
                return Err(format!("“{name}” was not placed"));
            }
            placed += added;
            thread::sleep(Duration::from_millis(300));
            let (mean, worst) = self.frame_ms(10)?;
            measurements.push(json!({ "items": placed, "frame_ms": mean, "worst_ms": worst }));
            if mean > budget_ms {
                break;
            }
            within = placed;
            batch = batch.saturating_mul(2);
        }
        Ok(Some(
            json!({ "kind": kind, "budget_ms": budget_ms, "limit": limit, "empty_frame_ms": base, "items_within_budget": within, "items_placed": placed, "measurements": measurements }),
        ))
    }

    /// Every kind of the store placed in turn; each must come up as an item that shows controls
    /// or text.
    fn components(&mut self) -> Told {
        let mut silent = Vec::new();
        let mut shown = Vec::new();
        for entry in crate::store::KINDS {
            let before: Vec<u32> = find::ask(self.poster()?, |w: &mut World| {
                w.items.keys().copied().collect()
            })?;
            let kind = entry.kind;
            if !find::ask(self.poster()?, move |w: &mut World| {
                crate::store::add_item(w, kind)
            })? {
                silent.push(format!("{} (not placed)", entry.name));
                continue;
            }
            let came = self.until(|r| {
                let known = before.clone();
                let rows = find::ask(r.poster()?, move |w: &mut World| {
                    let new: Vec<u32> = w
                        .items
                        .values()
                        .filter(|it| !it.presentational && !known.contains(&it.id))
                        .map(|it| it.id)
                        .collect();
                    w.rows
                        .semantics
                        .keys()
                        .filter(|&&n| w.rows.is_live(n) && new.contains(&w.rows.item[n as usize]))
                        .count()
                })?;
                if rows > 0 {
                    Ok(rows)
                } else {
                    Err("nothing shown".to_string())
                }
            });
            match came {
                Ok(rows) => {
                    shown.push(json!({ "kind": entry.kind, "name": entry.name, "controls": rows }))
                }
                Err(_) => silent.push(entry.name.to_string()),
            }
        }
        if silent.is_empty() {
            Ok(Some(json!({ "shown": shown })))
        } else {
            Err(format!(
                "these kinds of the store showed nothing: {}",
                silent.join(", ")
            ))
        }
    }

    fn step(&mut self, step: &Step) -> Told {
        match step {
            Step::Click(t, right) => self.click(t, *right),
            Step::Hover(t) => self
                .point_at(t)
                .map(|(_, p)| Some(json!({ "at": [p[0], p[1]] }))),
            Step::Drag(t, from, path, right) => self.drag(t, *from, path, *right),
            Step::Wheel(t, point, steps) => {
                let (seen, centre) = self.point_at(t)?;
                let b = seen.at.unwrap_or([0.0; 4]);
                let scale = f64::from(self.r.output.1);
                let p = point.map_or(centre, |q| {
                    [
                        f64::from(b[0] + q[0]) * scale,
                        f64::from(b[1] + q[1]) * scale,
                    ]
                });
                self.pointer(p, PointerCtl::Motion);
                let mut remaining = *steps;
                while remaining != 0.0 {
                    let notch = remaining.clamp(-1.0, 1.0);
                    remaining -= notch;
                    self.pointer(
                        p,
                        PointerCtl::Wheel {
                            steps: [0.0, notch],
                        },
                    );
                    thread::sleep(Duration::from_millis(8));
                }
                Ok(Some(json!({ "at": [p[0], p[1]], "steps": steps })))
            }
            Step::Key(chord) => self.key(chord),
            Step::Type(text) => self.type_text(text),
            Step::Choose(t, choice) => {
                self.click(t, false)?;
                self.click(
                    &Target {
                        role: Some(Role::Button),
                        name: choice.clone(),
                        nth: None,
                        within: None,
                    },
                    false,
                )
            }
            Step::Expect(t, state) => self.expect(t, state),
            Step::Gone(t) => self.expect(t, &State::Absent),
            Step::Rest => self.rest(),
            Step::Settle(seconds) => self.settle(*seconds),
            Step::Sleep(seconds) => {
                #[cfg(feature = "measure")]
                let before = (*seconds >= 1.0).then(crate::window::measure::ProcSample::take);
                thread::sleep(Duration::from_secs_f64(*seconds));
                #[cfg(feature = "measure")]
                let detail = before.map(|b| json!({ "process": crate::window::measure::ProcSample::take().since(&b), "rss_kib": crate::memory::rss_kib() }));
                #[cfg(not(feature = "measure"))]
                let detail = None;
                Ok(detail)
            }
            Step::Place(name) => self.place(name),
            Step::Emit(event, payload) => self.emit(event, payload),
            Step::Retitle(from, to) => self.retitle(from, to),
            Step::Create(title, body, quantity) => self.create(title, body, *quantity),
            Step::Command(path) => self.command(path),
            Step::Drop(mime, data) => self.drop_data(mime, data),
            Step::Usable(rect) => {
                self.usable = *rect;
                self.send(StageCtl::Usable {
                    output: 0,
                    rect: *rect,
                });
                Ok(None)
            }
            Step::Edit(on) => {
                self.send(StageCtl::EditMode { on: *on });
                Ok(None)
            }
            Step::Camera(centre, zoom) => {
                self.send(StageCtl::Camera {
                    view: 0,
                    centre: *centre,
                    zoom: *zoom,
                });
                Ok(None)
            }
            Step::Snapshot(name) => {
                if !self.r.picture {
                    return Ok(Some(
                        json!({ "skipped": "this host gives no picture; run with --host headless" }),
                    ));
                }
                let image = self.picture()?;
                let rgb: Vec<[u8; 3]> = image
                    .bgra
                    .chunks_exact(4)
                    .map(|px| [px[2], px[1], px[0]])
                    .collect();
                let path = self.write_png(name, image.width, image.height, &rgb)?;
                Ok(Some(json!({ "picture": path })))
            }
            Step::Tree => Ok(Some(
                json!({ "tree": find::ask(self.poster()?, |w: &mut World| find::tree(w))? }),
            )),
            #[cfg(feature = "measure")]
            Step::Resources => Ok(Some(crate::memory::audit(self.r.poster.as_ref()))),
            #[cfg(not(feature = "measure"))]
            Step::Resources => Ok(Some(
                json!({ "skipped": "the memory audit is in a build with --features measure" }),
            )),
            Step::Stress(name, budget, limit) => self.stress(name, *budget, *limit),
            Step::Components => self.components(),
        }
    }
}

/// The process's CPU time so far, every thread, ended ones too (user and system), ms: from
/// `/proc/self/stat`, in clock ticks of 10 ms (Linux's `USER_HZ` is 100).
fn cpu_ms() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat
        .rsplit_once(')')
        .map_or(Vec::new(), |(_, rest)| rest.split_whitespace().collect());
    let ticks = |i: usize| {
        fields
            .get(i)
            .and_then(|f| f.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    (ticks(11) + ticks(12)) * 10.0
}

/// Carries out a case's steps in order, stopping at the first that fails; the record names each
/// step with its line, the frames the Stage drew (with `--features measure`, how long it took and
/// the process's CPU time meanwhile), and the failure with its file, line and reason.
pub fn run(case: &Case, reach: Reach<'_>) -> serde_json::Value {
    let mut run = Run {
        r: reach,
        timeout: Duration::from_secs_f64(case.timeout),
        patience: (case.patience > 0.0).then(|| Duration::from_secs_f64(case.patience)),
        awaited: String::new(),
        off: OffOutput::default(),
        cpu_seen: None,
        give_up: None,
        usable: None,
    };
    let mut steps = Vec::new();
    let mut failure = None;
    let mut failures = Vec::new();
    let mut skipping = false;
    let started = Instant::now();
    for line in &case.steps {
        if skipping {
            if matches!(line.step, Step::Snapshot(_)) {
                skipping = false;
            }
            steps.push(json!({ "line": line.line, "step": line.text, "skipped": "an earlier step failed" }));
            continue;
        }
        #[cfg(feature = "measure")]
        let (t, cpu) = (Instant::now(), cpu_ms());
        let frames = run.frames();
        run.awaited.clone_from(&line.text);
        let told = run.step(&line.step);
        let mut record = json!({ "line": line.line, "step": line.text, "frames": run.frames().saturating_sub(frames) });
        #[cfg(feature = "measure")]
        {
            record["ms"] = json!(t.elapsed().as_secs_f64() * 1e3);
            record["cpu_ms"] = json!(cpu_ms() - cpu);
        }
        match told {
            Ok(detail) => {
                if let Some(detail) = detail {
                    record["detail"] = detail;
                }
                steps.push(record);
            }
            Err(reason) => {
                record["failed"] = json!(reason);
                steps.push(record);
                let tree = run
                    .r
                    .poster
                    .as_ref()
                    .and_then(|p| find::ask(p, |w: &mut World| find::tree(w)).ok());
                let failed = json!({ "file": case.path, "line": line.line, "step": line.text, "reason": reason, "tree": tree });
                if case.go_on {
                    failures
                        .push(json!({ "line": line.line, "step": line.text, "reason": reason }));
                    failure.get_or_insert(failed);
                    skipping = !matches!(line.step, Step::Snapshot(_));
                    continue;
                }
                failure = Some(failed);
                break;
            }
        }
    }
    json!({
        "case": case.name,
        "file": case.path,
        "covers": case.covers,
        "failures": failures,
        "passed": failure.is_none(),
        "ms": started.elapsed().as_secs_f64() * 1e3,
        "steps_run": steps.len(),
        "steps_total": case.steps.len(),
        "steps": steps,
        "failure": failure,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_stands_out_from_its_background_and_an_empty_box_does_not() {
        assert!(contrast([255, 255, 255], [0, 0, 0]) > 20.9);
        assert!(contrast([120, 120, 120], [128, 128, 128]) < 1.2);
        let mut crop = vec![[30u8, 30, 34]; 400];
        for p in crop.iter_mut().take(40) {
            *p = [230, 230, 235];
        }
        let (background, standing_out) = ink(&crop);
        assert_eq!((background, standing_out), ([24, 24, 32], 40));
        let mut faint = vec![[30u8, 30, 34]; 400];
        for p in faint.iter_mut().take(40) {
            *p = [44, 44, 48];
        }
        assert_eq!(ink(&faint).1, 0);
        assert_eq!(ink(&[]), ([0, 0, 0], 0));
    }

    #[test]
    fn a_control_off_the_output_that_scrolling_leaves_in_place_is_stuck() {
        let t0 = Instant::now();
        let at = [10.0, 2_400.0, 80.0, 24.0];
        let mut off = OffOutput::default();
        assert!(!off.stuck(7, at, t0), "the first try only starts the count");
        assert!(!off.stuck(7, at, t0 + OFF_FOR), "two tries are not enough");
        assert!(
            off.stuck(7, at, t0 + OFF_FOR),
            "three tries over OFF_FOR are"
        );
        let mut quick = OffOutput::default();
        for _ in 0..OFF_TRIES * 4 {
            assert!(
                !quick.stuck(7, at, t0),
                "many tries in less than OFF_FOR are not stuck"
            );
        }
        assert!(quick.stuck(7, at, t0 + OFF_FOR));
        // A control that moves between the tries (a panel sliding in, a list scrolling) starts
        // the count again, and so does another control.
        let mut moving = OffOutput::default();
        for i in 0..10 {
            let at = [10.0, 2_400.0 - 40.0 * i as f32, 80.0, 24.0];
            assert!(!moving.stuck(7, at, t0 + OFF_FOR * i));
        }
        let mut other = OffOutput::default();
        assert!(!other.stuck(7, at, t0));
        assert!(!other.stuck(7, at, t0 + OFF_FOR));
        assert!(!other.stuck(8, at, t0 + OFF_FOR * 2));
        assert!(!other.stuck(8, at, t0 + OFF_FOR * 3));
        assert!(other.stuck(8, at, t0 + OFF_FOR * 3));
        // Half a pixel is the same place; more is a move.
        let mut jitter = OffOutput::default();
        assert!(!jitter.stuck(7, at, t0));
        assert!(!jitter.stuck(7, [10.4, 2_400.0, 80.0, 24.0], t0 + OFF_FOR));
        assert!(jitter.stuck(7, [10.0, 2_400.4, 80.0, 24.0], t0 + OFF_FOR));
        let mut moved = OffOutput::default();
        assert!(!moved.stuck(7, at, t0));
        assert!(!moved.stuck(7, at, t0 + OFF_FOR));
        assert!(!moved.stuck(7, [10.0, 2_401.0, 80.0, 24.0], t0 + OFF_FOR));
    }

    #[test]
    fn a_wait_ends_only_after_the_whole_patience_without_a_change() {
        let t0 = Instant::now();
        let patience = Duration::from_secs(5);
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut s = Stillness::new(patience, t0);
        assert!(!s.still(Some(1), at(0)));
        assert!(!s.still(Some(1), at(4_999)));
        assert!(s.still(Some(1), at(5_000)), "five seconds the same");
        // Any change starts the patience again: a new tree, a busy program, no answer.
        let mut s = Stillness::new(patience, t0);
        assert!(!s.still(Some(1), at(0)));
        assert!(!s.still(Some(2), at(4_000)));
        assert!(!s.still(Some(2), at(8_999)));
        assert!(s.still(Some(2), at(9_000)));
        let mut busy = Stillness::new(patience, t0);
        for ms in (0..60_000).step_by(250) {
            assert!(
                !busy.still(None, at(ms)),
                "a busy program never ends a wait"
            );
        }
        assert!(!busy.still(Some(3), at(60_000)));
        assert!(!busy.still(Some(3), at(64_999)));
        assert!(busy.still(Some(3), at(65_000)));
        // Changing back and forth is changing (a value that ticks, a body that settles).
        let mut ticking = Stillness::new(patience, t0);
        for (i, ms) in (0..60_000).step_by(1_000).enumerate() {
            assert!(!ticking.still(Some(i as u64 % 2), at(ms)));
        }
    }

    #[test]
    fn a_program_that_computes_or_waits_on_a_child_is_busy() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut last = None;
        assert!(
            !computing(&mut last, at(0), 1_000.0),
            "the first look has nothing to compare"
        );
        assert!(
            !computing(&mut last, at(250), 1_020.0),
            "8 % of a core is idle"
        );
        assert!(
            computing(&mut last, at(500), 1_270.0),
            "a whole core is computing"
        );
        assert!(
            computing(&mut last, at(750), 1_395.0),
            "half a core is computing"
        );
        assert!(!computing(&mut last, at(1_000), 1_405.0));
        assert!(!computing(&mut last, at(1_000), 1_505.0), "no time passed");
        assert_eq!(
            last,
            Some((at(1_000), 1_505.0)),
            "each look replaces the last"
        );
    }

    #[test]
    fn boxes_meet_where_they_overlap() {
        assert_eq!(
            meets([0.0, 0.0, 10.0, 10.0], [5.0, 5.0, 10.0, 10.0]),
            Some([5.0, 5.0, 5.0, 5.0])
        );
        assert_eq!(meets([0.0, 0.0, 10.0, 10.0], [10.0, 0.0, 5.0, 5.0]), None);
    }
}
