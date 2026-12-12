//! The mobile capability owner and the on-device operator panel.
mod bridge;
mod catalog;
mod editor;
mod surface;

pub(crate) use bridge::{Attachment, Dispatch, Envelope};
pub use editor::Editor;
pub(crate) use editor::{apply, handle_response, launch, opened, render};
pub(crate) use surface::{
    Context, acknowledge, change, dispatch, edited, preserve_drafts, pump, reset, resume,
};

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn digest(value: &impl serde::Serialize) -> Result<String, String> {
    let text = serde_json::to_string(value).map_err(error)?;
    Ok(
        nucleus::karma::canonical_hash("lince.mobile.control.v1", &text)
            .map_err(error)?
            .as_str()
            .to_owned(),
    )
}

pub(crate) fn automation<S: serde::Serializer>(
    value: &lince_mobile_presentation::karma::transfers::Automation,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    use lince_mobile_presentation::karma::transfers::Automation;
    serializer.serialize_str(match value {
        Automation::Reopen => "reopen",
        Automation::Repeat => "repeat",
    })
}

#[cfg(test)]
mod tests;
