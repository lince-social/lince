use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

static KEYS: LazyLock<Mutex<HashMap<String, (Instant, String)>>> = LazyLock::new(Mutex::default);

pub fn put(secret: String) -> Option<String> {
    if secret.len() > 8192 {
        return None;
    }
    let mut keys = KEYS.lock().ok()?;
    keys.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(30));
    if keys.len() >= 8 {
        return None;
    }
    let id = nucleus::new_uid("speech-key");
    keys.insert(id.clone(), (Instant::now(), secret));
    Some(id)
}

pub fn take(id: &str) -> Result<cell::FioteSecret, &'static str> {
    KEYS.lock()
        .ok()
        .and_then(|mut keys| keys.remove(id))
        .filter(|(at, _)| at.elapsed() < Duration::from_secs(30))
        .map(|(_, s)| cell::FioteSecret(s))
        .ok_or("The endpoint key expired. Enter it again")
}
