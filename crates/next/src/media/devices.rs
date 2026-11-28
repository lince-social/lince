//! Process-wide physical devices shared by the media tools and Fiote.
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use lince_av::audio::{Audio, AudioEvent};
use lince_av::camera::Cameras;

fn lock<T>(slot: &Mutex<T>) -> MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

static AUDIO: Mutex<Option<Arc<Audio>>> = Mutex::new(None);
static OUTPUT_ERROR: Mutex<Option<String>> = Mutex::new(None);
static MICROPHONE: Mutex<Option<String>> = Mutex::new(None);

pub fn audio() -> Result<Arc<Audio>, String> {
    let mut slot = lock(&AUDIO);
    if let Some(service) = slot.as_ref() {
        return Ok(service.clone());
    }
    let service = Audio::start(Box::new(lince_av::audio::system::System), Box::new(|event| match event {
        AudioEvent::OutputFailed(reason) => *lock(&OUTPUT_ERROR) = Some(reason),
        AudioEvent::OutputOpened { .. } => *lock(&OUTPUT_ERROR) = None,
        _ => {}
    })).map_err(|e| e.to_string())?;
    let service = Arc::new(service);
    *slot = Some(service.clone());
    Ok(service)
}

pub fn output_error() -> Option<String> {
    lock(&OUTPUT_ERROR).clone()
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
    SERVICE.get_or_init(|| Cameras::new(Box::new(lince_av::camera::system::System), Box::new(|_| {})))
}
