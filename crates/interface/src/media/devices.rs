//! Process-wide physical devices shared by the media components and Fiote.
use lince_av::audio::{Audio, AudioEvent};
use lince_av::camera::Cameras;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

fn lock<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

static AUDIO: Mutex<Option<Arc<Audio>>> = Mutex::new(None);
#[derive(Clone, Default)]
pub(crate) struct OutputState {
    pub open: bool,
    pub error: Option<String>,
    pub failures: u64,
    pub last_failure: Option<String>,
}

fn output_events() -> &'static tokio::sync::watch::Sender<OutputState> {
    static EVENTS: OnceLock<tokio::sync::watch::Sender<OutputState>> = OnceLock::new();
    EVENTS.get_or_init(|| tokio::sync::watch::channel(OutputState::default()).0)
}

pub(crate) fn watch_output() -> tokio::sync::watch::Receiver<OutputState> {
    output_events().subscribe()
}
static MICROPHONE: Mutex<Option<String>> = Mutex::new(None);

pub fn audio() -> Result<Arc<Audio>, String> {
    let mut slot = lock(&AUDIO);
    if let Some(service) = slot.as_ref() {
        return Ok(service.clone());
    }
    let service = Audio::start(
        Box::new(lince_av::audio::system::System),
        Box::new(|event| match event {
            AudioEvent::OutputFailed(reason) => output_events().send_modify(|state| {
                state.open = false;
                state.failures = state.failures.wrapping_add(1);
                state.last_failure = Some(reason.clone());
                state.error = Some(reason);
            }),
            AudioEvent::OutputOpened { .. } => output_events().send_modify(|state| {
                state.open = true;
                state.error = None;
            }),
            AudioEvent::OutputClosed => output_events().send_modify(|state| {
                state.open = false;
                state.error = None;
            }),
            _ => {}
        }),
    )
    .map_err(|e| e.to_string())?;
    let service = Arc::new(service);
    *slot = Some(service.clone());
    Ok(service)
}

pub fn output_error() -> Option<String> {
    output_events().borrow().error.clone()
}

#[derive(Debug)]
pub struct MicrophoneLease {
    _private: (),
}

pub fn claim_microphone(owner: &str) -> Result<MicrophoneLease, String> {
    let mut active = lock(&MICROPHONE);
    if let Some(name) = active.as_ref() {
        return Err(format!("Microphone is in use by {name}"));
    }
    *active = Some(owner.to_owned());
    Ok(MicrophoneLease { _private: () })
}

impl Drop for MicrophoneLease {
    fn drop(&mut self) {
        *lock(&MICROPHONE) = None;
    }
}

pub fn cameras() -> &'static Cameras {
    static SERVICE: OnceLock<Cameras> = OnceLock::new();
    SERVICE
        .get_or_init(|| Cameras::new(Box::new(lince_av::camera::system::System), Box::new(|_| {})))
}
