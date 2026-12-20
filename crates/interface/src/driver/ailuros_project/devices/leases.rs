//! A bound sensor has one producer and one retention slot. Each live panel
//! has its own view lease. The producer only knows the source generation, so
//! a late post cannot paint a panel that has already moved to another unit.

use super::{Bench, Live, hand, live, observed::Observed};
use lince_ailuros::bench::{Binding, Interface};
use lince_ailuros_project::objects::ObjectRef;
use lince_av::feed::observation::{Lease, Scope, SensorRef};
use lince_content::{
    jobs::Poster,
    reactive::{RtExt, Signal},
    vocab::ItemId,
    world::World,
};
use std::{
    rc::Rc,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

static NEXT: AtomicU64 = AtomicU64::new(1);
pub(super) type Hands = Arc<Mutex<Option<hand::Input>>>;

pub(super) struct Source {
    id: u64,
    capture: Arc<Lease>,
    pub(super) hands: Hands,
}

impl Source {
    pub(super) fn open(sensor: SensorRef) -> Result<Rc<Self>, String> {
        let capture = Lease::take(Scope::Capture, sensor, None).ok_or("Capture was revoked")?;
        Ok(Rc::new(Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            capture: Arc::new(capture),
            hands: Hands::default(),
        }))
    }

    pub(super) fn worker(&self, w: &mut World) -> Worker {
        Worker {
            id: self.id,
            capture: Arc::downgrade(&self.capture),
            poster: w.poster(),
        }
    }
}

#[derive(Clone)]
struct Target {
    panel: Rc<live::Panel>,
    observation: Signal<Option<Observed>>,
    posted: Rc<std::cell::Cell<Option<Instant>>>,
}

impl Target {
    fn clear(&self, w: &mut World) {
        if w.peek(self.panel.status).is_some() {
            let [x, y] = live::PREVIEW;
            w.set_image_pixels(
                self.panel.key,
                live::PREVIEW,
                vec![0; (x * y * 4) as usize].into(),
            );
            w.set(self.panel.seen, None);
        }
        if w.peek(self.observation).is_some() {
            w.set(self.observation, None);
        }
    }
}

pub(super) struct Viewer {
    pub(super) source: Rc<Source>,
    view: Lease,
    permission: std::cell::RefCell<Rc<()>>,
    object: ObjectRef,
    binding: Binding,
    interface: Interface,
    target: Target,
}

impl Viewer {
    pub(super) fn join(
        source: Rc<Source>,
        object: ObjectRef,
        binding: Binding,
        interface: Interface,
        panel: Rc<live::Panel>,
        observation: Signal<Option<Observed>>,
    ) -> Result<Self, String> {
        let view = Lease::take(Scope::View, source.capture.sensor().clone(), None)
            .ok_or("Viewing was revoked")?;
        Ok(Self {
            source,
            view,
            object,
            binding,
            interface,
            permission: Default::default(),
            target: Target {
                panel,
                observation,
                posted: Default::default(),
            },
        })
    }
    pub(super) fn current(&self) -> bool {
        self.source.capture.current() && self.view.current()
    }
    pub(super) fn matches(
        &self,
        object: &ObjectRef,
        binding: &Binding,
        interface: &Interface,
    ) -> bool {
        let mut expected = self.binding.clone();
        // Consent is decided at the moment of recording. A viewer can keep
        // watching when the builder withdraws that separate permission.
        expected.retention = binding.retention;
        self.current()
            && &self.object == object
            && &expected == binding
            && &self.interface == interface
    }
    pub(super) fn record(&self) -> Option<Lease> {
        self.current()
            .then(|| Lease::take(Scope::Record, self.view.sensor().clone(), None))
            .flatten()
    }
    pub(super) fn instrument(&self, w: &World) -> Result<Instrument, String> {
        let Some(at) = self.target.posted.get() else {
            return Err("Wait for a live observation of the selected instrument.".into());
        };
        let age = if let Some(seen) = w.peek(self.target.panel.seen).flatten() {
            if let Some(why) = seen.refused {
                return Err(why);
            }
            Duration::from_nanos(
                seen.age_ns
                    .saturating_add(seen.error_ns.ok_or("Missing receiver timing.")?),
            )
        } else {
            let sample = w
                .peek(self.target.observation)
                .flatten()
                .filter(|o| o.keepable() && o.sequence.is_some())
                .ok_or("No live sample from the selected instrument.")?;
            let (age, error) = sample.age_ms.ok_or("No sample timestamp.")?;
            if sample.verdict.starts_with("refused:")
                || (sample.observation.is_none()
                    && error.is_none()
                    && self.binding.host() == super::Host::Controller)
            {
                return Err(format!("Unavailable measurement · {}", sample.verdict));
            }
            Duration::from_millis(age.saturating_add(error.unwrap_or(0)))
        };
        if age.saturating_add(at.elapsed()) > Duration::from_millis(self.interface.max_age_ms) {
            return Err(
                "The latest instrument sample is stale. Wait for a fresh observation.".into(),
            );
        }
        Ok(Instrument {
            view: Rc::downgrade(&self.permission.borrow()),
            sensor: self.view.sensor().clone(),
        })
    }
    pub(super) fn unit(&self) -> &str {
        self.view.sensor().unit.as_deref().unwrap_or("unbound")
    }
}

/// A passive availability check issues no lease. Starting the timer
/// acquires recording permission without keeping a closed viewer alive.
pub(in crate::driver::ailuros_project) struct Instrument {
    view: std::rc::Weak<()>,
    sensor: SensorRef,
}
pub(in crate::driver::ailuros_project) struct Measurement {
    view: std::rc::Weak<()>,
    recording: Lease,
}
impl Instrument {
    pub(in crate::driver::ailuros_project) fn begin(self) -> Result<Measurement, String> {
        let recording = Lease::take(Scope::Record, self.sensor, None)
            .ok_or("Recording permission was revoked.")?;
        Ok(Measurement {
            view: self.view,
            recording,
        })
    }
}
impl Measurement {
    pub(in crate::driver::ailuros_project) fn recordable(&self) -> bool {
        self.recording.current()
    }
    pub(in crate::driver::ailuros_project) fn permitted(&self) -> bool {
        self.recordable() && self.view.upgrade().is_some()
    }
}

/// A saved edit, undo or new project policy may remove access while the
/// panel is still open. Recheck the original placement even if the operator
/// has since selected a different one.
pub(in crate::driver::ailuros_project) fn reconcile(w: &mut World, shared: &super::Shared) {
    let Some(bench) = w.ext::<Bench>() else {
        return;
    };
    if !bench.live.try_borrow_mut().is_ok_and(|entries| {
        entries
            .iter()
            .any(|l| l.project == shared.project && l.viewer.is_some())
    }) {
        return;
    }
    let Ok(session) = shared.session.try_borrow() else {
        return;
    };
    let all = super::Bindings::read(session.bytes_of(super::file::PATH)).ok();
    release(
        w,
        &bench,
        |l| {
            if l.project != shared.project {
                return false;
            }
            let Some(v) = &l.viewer else { return false };
            let Some((binding, interface)) = all
                .as_ref()
                .and_then(|all| Some((all.of(&l.placement)?, all.interface(&l.placement)?)))
            else {
                return true;
            };
            if binding.retention != super::Retention::Consented
                && Rc::weak_count(&v.permission.borrow()) > 0
            {
                *v.permission.borrow_mut() = Rc::new(());
            }
            !v.matches(&v.object, binding, interface)
                || session.resolve(&v.object).is_err()
                || super::check_unit(&session, &v.object, binding).is_err()
                || l.calibration != super::calibrate::revision_of(session.scene(), &v.object)
                || super::super::system::allows_observation(
                    &session,
                    &l.placement,
                    &binding.unit,
                    binding.device.as_deref(),
                    interface.measure().quantity.name(),
                )
                .is_err()
        },
        false,
    );
}

/// The worker holds no strong authority. Releasing the last subscriber
/// withdraws capture even if an asynchronous open has not yet answered.
pub(in crate::driver) struct Worker {
    id: u64,
    capture: Weak<Lease>,
    poster: Poster,
}

impl Worker {
    pub(in crate::driver) fn current(&self) -> bool {
        self.capture.upgrade().is_some_and(|c| c.current())
    }
    fn send(&self, f: impl Fn(&mut World, &Target) + Send + 'static) {
        let id = self.id;
        self.poster.post(move |w| {
            let Some(bench) = w.ext::<Bench>() else {
                return;
            };
            let mut revoked = false;
            let targets: Vec<_> = bench
                .live
                .borrow()
                .iter()
                .filter_map(|l| {
                    let v = l.viewer.as_ref()?;
                    if v.source.id != id {
                        return None;
                    }
                    if !v.current() {
                        revoked = true;
                        return None;
                    }
                    Some(v.target.clone())
                })
                .collect();
            if revoked {
                release(
                    w,
                    &bench,
                    |l| l.viewer.as_ref().is_some_and(|v| v.source.id == id),
                    false,
                );
                return;
            }
            for t in targets {
                if w.peek(t.panel.status).is_some() {
                    f(w, &t);
                }
            }
        });
    }
    pub(super) fn say(&self, message: String, observed: Option<Observed>) {
        let text: Arc<str> = message.into();
        let at = observed.as_ref().map(|_| Instant::now());
        self.send(move |w, t| {
            t.posted.set(at);
            w.set(t.panel.status, text.clone());
            if w.peek(t.observation).is_some() {
                w.set(t.observation, observed.clone());
            }
        });
    }
    pub(in crate::driver) fn camera(&self, message: String, preview: Option<Vec<u8>>) {
        let text: Arc<str> = message.into();
        let rgba: Option<Arc<[u8]>> = preview.map(|px| {
            px.into_iter()
                .flat_map(|y| [y, y, y, 255])
                .collect::<Vec<_>>()
                .into()
        });
        self.send(move |w, t| {
            if let Some(rgba) = &rgba {
                w.set_image_pixels(t.panel.key, live::PREVIEW, rgba.clone())
            }
            w.set(t.panel.status, text.clone());
        });
    }
    pub(in crate::driver) fn seen(&self, seen: Option<live::Seen>) {
        let at = seen.as_ref().map(|_| Instant::now());
        self.send(move |w, t| {
            t.posted.set(at);
            w.set(t.panel.seen, seen.clone())
        });
    }
    pub(super) fn picture(&self, size: [u32; 2], rgba: Vec<u8>) {
        let pixels: Arc<[u8]> = rgba.into();
        self.send(move |w, t| w.set_image_pixels(t.panel.key, size, pixels.clone()));
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let id = self.id;
        self.poster.post(move |w| {
            if let Some(bench) = w.ext::<Bench>() {
                // Keep the final status and session identity for the reconnect explanation.
                release(
                    w,
                    &bench,
                    |l| l.viewer.as_ref().is_some_and(|v| v.source.id == id),
                    true,
                );
            }
        });
    }
}

pub(super) fn release(
    w: &mut World,
    bench: &Bench,
    ends: impl Fn(&Live) -> bool,
    keep_reason: bool,
) -> usize {
    let mut gone = Vec::new();
    {
        let mut entries = bench.live.borrow_mut();
        entries.retain_mut(|l| {
            if !ends(l) {
                return true;
            }
            if let Some(v) = l.viewer.take() {
                gone.push((l.item, v, l.held.clone(), l.stop.clone()));
            }
            keep_reason
        });
    }
    let count = gone.len();
    for (item, v, held, stop) in gone {
        super::calibrate::desk::leave(w, item);
        hand::revoke(w, item);
        if let Ok(mut input) = v.source.hands.lock()
            && input.as_ref().is_some_and(|i| i.item == item)
        {
            input.take();
        }
        v.target.clear(w);
        if !keep_reason && w.peek(v.target.panel.status).is_some() {
            w.set(v.target.panel.status, Arc::from("Live view stopped"));
        }
        if Rc::strong_count(&v.source) == 1 {
            live::local_stop(&stop);
            if let Ok(mut slot) = held.lock() {
                slot.take();
            }
        }
    }
    count
}

pub(super) fn stop_source(w: &mut World, item: ItemId) -> usize {
    let bench = super::bench(w);
    let source = bench
        .live
        .borrow()
        .iter()
        .find(|l| l.item == item)
        .and_then(|l| l.viewer.as_ref())
        .map(|v| v.source.id);
    release(
        w,
        &bench,
        |l| {
            l.item == item
                || l.viewer
                    .as_ref()
                    .is_some_and(|v| Some(v.source.id) == source)
        },
        false,
    )
}

/// Only one gate may drive the pointer for a shared source.
pub(super) fn controller(w: &mut World, item: ItemId) -> Result<(), String> {
    let bench = super::bench(w);
    let hands = bench
        .live
        .borrow()
        .iter()
        .find(|l| l.item == item && l.running())
        .and_then(|l| l.viewer.as_ref())
        .map(|v| v.source.hands.clone())
        .ok_or("Watch this camera live before granting control")?;
    let input = hand::Input::of(w, item)?;
    let mut slot = hands.lock().map_err(|_| "Camera control unavailable")?;
    if slot
        .as_ref()
        .is_some_and(|other| other.item != item && other.registered())
    {
        return Err("Another view controls this camera. Revoke its hand input first.".into());
    }
    *slot = Some(input);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_timed_measurement_cannot_resume_on_another_view_of_the_same_unit() {
        let attach = |view: &Rc<()>| Instrument {
            view: Rc::downgrade(view),
            sensor: SensorRef::occurrence("test head").with_unit("gauge A"),
        };
        let live = Rc::new(());
        let timed = attach(&live).begin().unwrap();
        assert!(timed.permitted());
        drop(live);
        let fresh = Rc::new(());
        assert!(!timed.permitted());
        assert!(attach(&fresh).begin().unwrap().permitted());
    }

    #[test]
    fn closing_one_view_keeps_the_source_and_the_last_close_withdraws_it() {
        let sensor = SensorRef::occurrence("pod").with_unit("camera A");
        let source = Source::open(sensor.clone()).unwrap();
        let capture = Arc::downgrade(&source.capture);
        let second = source.clone();
        let recording = Lease::take(Scope::Record, sensor, None).unwrap();
        drop(source);
        assert_eq!(capture.upgrade().unwrap().scope(), Scope::Capture);
        let id = second.id;
        drop(second);
        assert!(capture.upgrade().is_none());
        assert_ne!(Source::open(recording.sensor().clone()).unwrap().id, id);
        assert!(recording.current());
    }
}
