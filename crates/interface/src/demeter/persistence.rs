//! Demeter's durable editor state belongs to the Castle's scene placement.
use super::DemeterCastle;
use crate::saving::Settings;
use lince_scene::{Text, Value};

pub(crate) const KEY: &str = "demeter.castle";
/// The editor admits 1 MB of draft text (up to six JSON bytes per input byte)
/// and a 500 KB encoded configuration. Leave room for the keys and metadata.
const MAX_BYTES: usize = 8 << 20;

pub(super) fn fresh_session() -> String {
    nucleus::new_uid("demeter-editor")
}

fn validate(state: &DemeterCastle) -> Result<(), String> {
    state.config.validate()?;
    if !state.editor_valid() {
        return Err(
            "The saved Demeter editor state exceeds its limits or has an invalid Record identity"
                .into(),
        );
    }
    Ok(())
}

pub(super) fn restore(settings: &[(Text, Value)]) -> Result<DemeterCastle, String> {
    let mut entries = settings.iter().filter(|(key, _)| key.as_ref() == KEY);
    let Some((_, value)) = entries.next() else {
        return Ok(DemeterCastle::default());
    };
    if entries.next().is_some() {
        return Err("The placement contains multiple Demeter states".into());
    }
    let Value::Text(raw) = value else {
        return Err("The saved Demeter editor must be JSON text".into());
    };
    if raw.len() > MAX_BYTES {
        return Err("The saved Demeter editor is too large".into());
    }

    let state: DemeterCastle = serde_json::from_str(raw)
        .map_err(|error| format!("Could not read the saved Demeter editor ({error})"))?;
    validate(&state)?;
    Ok(state)
}

/// The previous interface saved a Demeter Castle's editor (`"castle"` in its saved workspace) in
/// the shape this one saves: the plan, the page, the drafts. It is carried as the text of [`KEY`]
/// when it reads and stays within the editor's limits.
pub(crate) fn import(castle: &serde_json::Value) -> Result<String, String> {
    use serde::Deserialize;
    let state = DemeterCastle::deserialize(castle).map_err(|error| error.to_string())?;
    validate(&state)?;
    let raw = serde_json::to_string(&state).map_err(|error| error.to_string())?;
    if raw.len() > MAX_BYTES {
        return Err("The saved Demeter editor is too large".into());
    }
    Ok(raw)
}

pub(super) fn save(state: &DemeterCastle) -> Result<Settings, String> {
    validate(state)?;
    let raw = serde_json::to_string(state)
        .map_err(|error| format!("Could not save the Demeter editor ({error})"))?;
    if raw.len() > MAX_BYTES {
        return Err("The saved Demeter editor is too large".into());
    }
    Ok(vec![(KEY.into(), Value::Text(raw.into()))])
}
