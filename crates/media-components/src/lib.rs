//! The recorder, players and shared controls of the media components.
pub mod area;
pub mod calls;
pub mod credits;
pub mod dsp;
pub mod mounted;
pub mod practice;
pub mod recorder;
pub mod speech;
pub mod video;

use lince_content::{bus::MutationId, vocab::ItemId, world::World};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const PREFIX: &str = "media.run ";

#[derive(Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub enum Request {
    Cameras,
    Camera(u32),
    Resource {
        json: String,
        download: bool,
    },
    Speech(speech::Operation),
    Video(video::Settings),
    Configure {
        signal: String,
        kind: Option<String>,
        url: Option<String>,
    },
    Library,
    Record {
        name: String,
        #[serde(default, skip_serializing_if="Option::is_none")]
        microphone: Option<String>,
    },
    Preview {
        path: String,
        effects: Option<dsp::Effects>,
        gain: f32,
    },
    Apply {
        path: String,
        effects: dsp::Effects,
    },
}

pub struct Library {
    pub paths: Vec<String>,
    pub selected: Option<String>,
    pub message: String,
}

/// Delivered as recording progress. Finishing saves the take, cancelling the run discards it.
pub struct Finish(pub Arc<dyn Fn() + Send + Sync>);

pub fn request(w: &mut World, item: ItemId, op: Request) -> MutationId {
    let body = serde_json::to_string(&op).expect("media request contains only finite settings");
    w.run(Some(item), None, &format!("{PREFIX}{body}"))
}
