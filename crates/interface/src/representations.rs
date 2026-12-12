//! The "Representation tree" section of the edit panel's Workspaces tab: Workspace stage 018's
//! exhibit in the Laboratory's Showoff workspace (and every other workspace).
//!
//! "Open the coarse scene" publishes the stage's supplied ground and sculpture as two revisioned
//! layers (`lince_world::tileset::scenario`), each with its representation tree, and runs a view
//! from far away until their covering products are resident. "Zoom in" moves the view close to a
//! point of the ground over a second, "Reverse direction" moves it back out, and "Edit the ground
//! under the view" raises the ground there. Each step runs at 60 Hz in a thread of its own; the
//! products are built, decoded and staged on the process's one admitted pool
//! (`lince_world::tileset::pool::shared`). When the step ends its report replaces the status: what
//! became resident or obsolete, the deepest levels drawn, the time the view's thread spent, the
//! payload sizes against the uncompressed source, and what the pool admitted.
//!
//! Nothing is drawn in the 3D world yet (the drawing of tile products is stage 019's); the
//! exhibit is the refinement itself and its measures. Nothing is saved: the fixture is made again
//! by each "Open the coarse scene".
//!
//! The section is hosted by the edit panel through `lince_component_hosts::RepresentationPage`.

use lince_content::media::{ScaleDeadline, ScaleView};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look::{self, MUTED, SMALL};
use lince_world::tileset::pool;
use lince_world::tileset::scenario::{FAR, MOVE_FRAMES, NEAR, Pace, Scene};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

pub const HEADING: &str = "Representation tree";
pub const CLOSE: &str = "Close representation tree";
pub const STATUS: &str = "Representation tree status";
pub const OPEN: &str = "Open the coarse scene";
pub const ZOOM: &str = "Zoom in";
pub const REVERSE: &str = "Reverse direction";
pub const EDIT: &str = "Edit the ground under the view";
const ABOUT: &str = "A supplied ground (257 × 257 heights) and sculpture (about 16,000 triangles), each published with an implicit tile tree. The view asks only for the tiles whose error it would see; products are built, decoded and staged on the admitted pool.";
const READY: &str =
    "Open the coarse scene to publish the ground and the sculpture with their covering products.";
const BUSY: &str = "Still refining: wait for this step to finish.";
const NOT_OPEN: &str = "Open the coarse scene first.";
const NO_FIXTURE: &str = "The supplied ground and sculpture could not be published.";
const NO_THREAD: &str = "The step could not start.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Open,
    Zoom,
    Reverse,
    Edit,
}

impl Step {
    /// What the status says while the step runs.
    fn working(self) -> &'static str {
        match self {
            Step::Open => "Opening the coarse scene…",
            Step::Zoom => "Zooming in…",
            Step::Reverse => "Reversing direction…",
            Step::Edit => "Editing the ground under the view…",
        }
    }
}

/// What the section keeps across its builds.
type Picture = (Arc<ScaleView>, Arc<ScaleDeadline>);

struct Kept {
    picture: Signal<Option<Picture>>,
    generation: Arc<AtomicU64>,
    status: Signal<Arc<str>>,
    shown: Signal<bool>,
    scene: Arc<Mutex<Option<Scene>>>,
    busy: Arc<AtomicBool>,
}

/// Installs the section's builder for the edit panel's Workspaces tab.
pub fn install(w: &mut World) {
    let root = w.rt.root();
    let (status, shown) = w.within(root, |w| {
        (w.signal(Arc::<str>::from(READY)), w.signal(false))
    });
    let kept = Rc::new(Kept {
        generation: Arc::new(AtomicU64::new(0)),
        picture: w.within(root, |w| w.signal(None)),
        status,
        shown,
        scene: Arc::new(Mutex::new(None)),
        busy: Arc::new(AtomicBool::new(false)),
    });
    w.set_ext(Rc::new(lince_component_hosts::RepresentationPage(Rc::new(
        move |w: &mut World, parent: NodeIdx| section(w, parent, &kept),
    ))));
}

/// Collapsed, one button; open, the steps and the status.
fn section(w: &mut World, parent: NodeIdx, kept: &Rc<Kept>) {
    let holder = look::column(w, parent, 6.0);
    let kept = kept.clone();
    w.effect(move |w| {
        let shown = kept.shown;
        if !w.get(shown) {
            w.untrack(|w| {
                look::button(w, holder, HEADING, move |w| w.set(shown, true));
            });
            return;
        }
        let k = kept.clone();
        w.untrack(|w| draw(w, holder, &k));
    });
}

fn draw(w: &mut World, holder: NodeIdx, kept: &Rc<Kept>) {
    let shown = kept.shown;
    look::heading(w, holder, HEADING);
    look::button(w, holder, CLOSE, move |w| w.set(shown, false));
    look::paragraph(w, holder, SMALL, MUTED, ABOUT);
    for (name, step) in [
        (OPEN, Step::Open),
        (ZOOM, Step::Zoom),
        (REVERSE, Step::Reverse),
        (EDIT, Step::Edit),
    ] {
        let k = kept.clone();
        look::button(w, holder, name, move |w| run(w, &k, step));
    }
    let picture = kept.picture;
    let size = w.memo(move |w| w.get(picture).map(|(view, _)| view.size));
    w.effect(move |w| {
        let Some(size) = w.read(size) else {
            return;
        };
        let node = w.scale_layer(holder, size);
        w.semantics(
            node,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Image,
                name: Some("Ground and sculpture".into()),
                ..Default::default()
            },
        );
        w.effect(move |w| {
            if let Some((view, timing)) = w.get(picture) {
                w.update_timed_scale_view(node, view, Some(timing));
            }
        });
    });
    let status = kept.status;
    look::status(w, holder, STATUS, move |w| w.get(status));
}

/// Starts a step in a thread of its own; its report comes back as the status.
fn run(w: &mut World, kept: &Kept, step: Step) {
    if kept.busy.swap(true, Ordering::AcqRel) && step != Step::Reverse {
        w.set(kept.status, Arc::from(BUSY));
        return;
    }
    let picture = kept.picture;
    let generation = kept.generation.clone();
    let current = generation.fetch_add(1, Ordering::AcqRel) + 1;
    w.set(kept.status, Arc::from(step.working()));
    let (poster, scene, busy, status) = (
        w.poster(),
        kept.scene.clone(),
        kept.busy.clone(),
        kept.status,
    );
    // The step runs for seconds with its status unchanged ("Zooming in…"): counted as work, so
    // a case's wait on its report is not ended as stuck.
    let working = crate::driver::Working::start();
    let started = std::thread::Builder::new()
        .name("lince-representations".into())
        .spawn(move || {
            let pending: Arc<Mutex<Option<Picture>>> = Arc::default();
            let on_time = Arc::new(AtomicU64::new(0));
            let mut present = |s: &Scene, deadline: Instant| {
                if generation.load(Ordering::Acquire) != current {
                    return false;
                }
                let view = s.stage_view();
                let timing = Arc::new(ScaleDeadline {
                    run: None,
                    deadline,
                    on_time: on_time.clone(),
                    counted: AtomicBool::new(false),
                });
                let newest = pending.clone();
                if newest
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .replace((view, timing))
                    .is_none()
                {
                    let guard = generation.clone();
                    poster.post(move |w: &mut World| {
                        let frame = newest.lock().unwrap_or_else(PoisonError::into_inner).take();
                        if guard.load(Ordering::Acquire) == current {
                            w.set_always(picture, frame);
                        }
                    });
                }
                true
            };
            let text = perform(&scene, step, &mut present, &on_time);
            if generation.load(Ordering::Acquire) != current {
                return;
            }
            busy.store(false, Ordering::Release);
            poster.post(move |w: &mut World| {
                if generation.load(Ordering::Acquire) == current {
                    w.set(status, Arc::from(text.as_str()));
                }
            });
            drop(working);
        });
    if started.is_err() {
        kept.busy.store(false, Ordering::Release);
        w.set(kept.status, Arc::from(NO_THREAD));
    }
}

/// Runs a step on the shared pool, in real time, and says what it did.
fn perform(
    scene: &Mutex<Option<Scene>>,
    step: Step,
    present: &mut dyn FnMut(&Scene, Instant) -> bool,
    on_time: &AtomicU64,
) -> String {
    let pool = pool::shared();
    let mut guard = scene.lock().unwrap_or_else(PoisonError::into_inner);
    if step == Step::Open {
        *guard = Scene::open();
        if guard.is_none() {
            return NO_FIXTURE.into();
        }
    }
    let Some(s) = guard.as_mut() else {
        return NOT_OPEN.into();
    };
    let (label, distance, frames) = match step {
        Step::Open => ("Opened the coarse scene", FAR, 1),
        Step::Zoom => ("Zoomed in", NEAR, MOVE_FRAMES),
        Step::Reverse => ("Reversed direction", FAR, MOVE_FRAMES),
        Step::Edit => {
            s.raise_ground();
            ("Edited the ground under the view", s.distance, 0)
        }
    };
    let done = s.fly(label, distance, frames, Pace::RealTime, pool, present);
    let stats = pool.stats();
    let count = on_time.load(Ordering::Acquire).min(done.frames as u64);
    let late: u64 = s.views.iter().map(|v| v.stats.late).sum();
    let decoded: u64 = s.views.iter().map(|v| v.stats.decoded_bytes).sum();
    let staged: u64 = s.views.iter().map(|v| v.stats.staged_bytes).sum();
    format!(
        "{}\n{}\n{}\nStage submitted {count}/{} on time, {} missed. {decoded} decoded bytes, {staged} prepared bytes, {late} obsolete completions. Peak decoded in flight {} bytes, peak uploads {} of {} bytes per frame. lince-pool ran {} decodes, {} uploads and {} terrain or splat jobs.",
        done.line(),
        s.payload_line(),
        Scene::pool_line(pool),
        done.frames,
        done.frames as u64 - count,
        stats.peak_decoded_bytes,
        stats.peak_upload_bytes,
        pool.limits().upload_bytes_per_frame,
        stats.pool_decodes,
        stats.pool_uploads,
        stats.support_jobs
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_step_says_it_is_working_with_its_own_words() {
        let words = [Step::Open, Step::Zoom, Step::Reverse, Step::Edit].map(Step::working);
        for (i, a) in words.iter().enumerate() {
            assert!(a.ends_with('…'));
            assert!(words[i + 1..].iter().all(|b| b != a));
        }
        // The finished reports begin otherwise, so a case can tell them apart.
        assert!(!"Opened the coarse scene".starts_with(Step::Open.working().trim_end_matches('…')));
    }
}
