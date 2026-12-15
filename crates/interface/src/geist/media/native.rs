//! A grant is installed by a native owner for a single presentation and
//! consumed by one start. Saved behavior data carries only a role and
//! settings, never a device, capture destination or callback.
use super::{Activation, FeedRoute, ItemId, Pipeline, Registry, ResultFrame, Spec, World};
use lince_av::feed::Feeds;
use lince_wire::now_ns;
use nucleus::geist::stream::{Interval, Lease};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};

pub trait Session: Send {
    fn pipeline(&mut self) -> &mut Pipeline;
    /// Return exactly this window. Misses are explicit gaps, never a replay
    /// of the previous sample. Implementations must not wait on acquisition.
    fn next(&mut self, index: u32) -> Result<ResultFrame, String>;
}

impl Session for Pipeline {
    fn pipeline(&mut self) -> &mut Pipeline { self }
    fn next(&mut self, index: u32) -> Result<ResultFrame, String> { self.generate(index, now_ns) }
}

type Open = Box<dyn FnOnce(Spec, Activation) -> Result<Box<dyn Session>, String> + Send>;

pub struct Grant {
    expected: Spec,
    expires_ns: u64,
    calibration: u64,
    public_scores: bool,
    // Include indirect capture dependencies, not just the immediate input.
    captured_squares: Vec<ItemId>,
    withdrawal: Option<Arc<AtomicBool>>,
    open: Open,
    pub(super) sound: Option<lince_av::audio::VoiceWriter>,
    pending: Option<tokio::sync::SemaphorePermit<'static>>,
}

impl Grant {
    /// A granted view may be shown on its target. Exposing derived scores
    /// to Rules and the ordinary media read requires a separate permission.
    /// A new grant is required after a settings, layout or calibration change.
    pub fn new(
        expected: Spec,
        expires_ns: u64,
        calibration: u64,
        public_scores: bool,
        captured_squares: Vec<ItemId>,
        open: impl FnOnce(Spec, Activation) -> Result<Box<dyn Session>, String> + Send + 'static,
    ) -> Result<Self, String> {
        expected.validate()?;
        if expected.source.is_none() || expires_ns <= now_ns() || captured_squares.len() > 4096 {
            return Err("A named, bounded and unexpired media grant is required".into());
        }
        Ok(Self {
            expected, expires_ns, calibration, public_scores, captured_squares, open: Box::new(open),
            withdrawal:None,pending:None,sound:None,
        })
    }

    /// Transfer a separately admitted, device-bound output. An ordinary
    /// voice that could migrate to another device cannot be used here.
    pub fn with_output(mut self, voice:lince_av::audio::VoiceWriter)->Result<Self,String> {
        if voice.output_ready()!=Ok(true) || voice.playing() || voice.buffered()!=0
            || voice.restrict_output(self.expires_ns).is_none() {
            return Err("Choose an empty, admitted monitor on the current output".into());
        }
        self.sound=Some(voice);
        Ok(self)
    }

    pub(super) fn reserve(mut self,permit:tokio::sync::SemaphorePermit<'static>)->Self {
        self.pending=Some(permit);
        self
    }

    pub(super) fn admits(&self, spec: &Spec) -> bool {
        self.expires_ns > now_ns() && self.expected == *spec
            && self.withdrawal.as_ref().is_none_or(|flag|!flag.load(Ordering::Acquire))
    }

    pub(super) fn revoke_with(mut self, flag:Arc<AtomicBool>)->Self {
        self.withdrawal=Some(flag);
        self
    }
    pub(super) fn withdrawal(&self)->Option<Arc<AtomicBool>> { self.withdrawal.clone() }

    pub(super) fn expires(&self) -> u64 { self.expires_ns }
    pub(super) fn scores(&self) -> bool { self.public_scores }

    pub(super) fn open(self, spec: &Spec, mut activation: Activation) -> Result<Box<dyn Session>, String> {
        if !self.admits(spec) { return Err("Media grant expired".into()); }
        activation.calibration = self.calibration;
        let mut session = (self.open)(spec.clone(), activation)?;
        let pipeline = session.pipeline();
        let actual = pipeline.activation();
        if pipeline.settings() != spec || actual.generation != activation.generation
            || actual.epoch != activation.epoch || actual.origin_ns != activation.origin_ns
            || actual.calibration != activation.calibration
        {
            return Err("A live source changed its contract".into());
        }
        Ok(session)
    }
}

/// Offer a native source on a particular live Square. The role cannot be
/// transferred to a different placement, including another copy of the same
/// saved Square. Reject a direct or transitive instantaneous capture loop.
pub fn authorize(w: &mut World, item: ItemId, grant: Grant) -> Result<(), String> {
    let square = w.ext::<Registry>().and_then(|r| r.squares.borrow().get(&item).cloned())
        .ok_or("No such Square")?;
    if !w.items.contains_key(&item) || w.is_inert(item) || grant.captured_squares.contains(&item)
        || grant.expires_ns <= now_ns()
    {
        return Err("Invalid, expired or self-capturing source".into());
    }
    square.grant.replace(Some(grant));
    square.refresh(w);
    Ok(())
}

pub fn withdraw(w: &mut World, item: ItemId) {
    if let Some(square) = w.ext::<Registry>().and_then(|r| r.squares.borrow().get(&item).cloned()) {
        square.grant.take();
        square.active.take();
        square.refresh(w);
    }
}

/// A viewer with a separately authorized stereo source. The acquisition
/// owner pumps the feeds. A busy or missing source skips this window.
pub struct LiveFeed {
    feeds: Arc<Mutex<Feeds>>,
    route: FeedRoute,
    audio: Box<dyn FnMut(u32, Interval) -> Result<Lease, String> + Send>,
}

impl LiveFeed {
    pub fn new(
        feeds: Arc<Mutex<Feeds>>,
        route: FeedRoute,
        audio: impl FnMut(u32, Interval) -> Result<Lease, String> + Send + 'static,
    ) -> Self {
        Self { feeds, route, audio: Box::new(audio) }
    }
}

impl Session for LiveFeed {
    fn pipeline(&mut self) -> &mut Pipeline { self.route.pipeline() }

    fn next(&mut self, index: u32) -> Result<ResultFrame, String> {
        let interval = self.route.pipeline().interval(index).ok_or("Invalid live clock")?;
        let audio = (self.audio)(index, interval)?;
        let sample = {
            let mut feeds = self.feeds.try_lock().map_err(|_| "Camera feed unavailable")?;
            self.route.acquire(&mut feeds, index, &audio, now_ns)?
        };
        // A slow processor never prevents the owner from pumping, closing
        // or revoking a source after the frame has been copied.
        let frame=self.route.pipeline().finish(sample,now_ns);
        if !self.route.current() {
            self.route.pipeline().revoke();
            return Err("The current camera grant ended during processing".into());
        }
        frame
    }
}

impl Drop for LiveFeed {
    fn drop(&mut self) {
        // This runs on the session worker, never on the audio or Stage loop.
        let mut feeds = self.feeds.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = self.route.retire(&mut feeds);
    }
}
