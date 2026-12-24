use crate::runs::{InsightRun, ResourcePreview};
use lince_content::image::ImageFit;
use lince_content::reactive::{Host, RtExt};
use lince_content::rows::{Live, NodeIdx, NodeKind, Role, Semantics};
use lince_content::runs::RunState;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::world::World;
use lince_controls::look::{self, DANGER, MUTED, SMALL};
use serde_json::Value as J;
use std::sync::Arc;

pub const LOADING: &str = "Loading source preview…";
pub const MAX_HEIGHT: f32 = 320.0;

const NOT_PREVIEWED: &str = "the source could not be previewed";

#[derive(Clone, PartialEq)]
enum Shown {
    Loading,
    Picture(Arc<[u8]>),
    Failed(Arc<str>),
}

pub fn previewable(media_type: &str) -> bool {
    media_type.starts_with("image/")
        || media_type.starts_with("video/")
        || matches!(media_type, "application/pdf" | "application/epub+zip")
}

pub fn unavailable(reason: &str) -> String {
    format!("Preview unavailable: {reason}")
}

pub fn resource_preview(w: &mut World, parent: NodeIdx, resource: &str) -> Option<NodeIdx> {
    let v = serde_json::from_str::<J>(resource).ok()?;
    let media = v.get("media_type").and_then(J::as_str).unwrap_or("");
    if !previewable(media) {
        return None;
    }
    let name: Arc<str> = match v.get("title").and_then(J::as_str).filter(|t| !t.is_empty()) {
        Some(title) => format!("Preview of {title}").into(),
        None => "Source preview".into(),
    };
    let slot = w.node(
        parent,
        NodeKind::Box,
        LayoutStyle::column().w(Sizing::Fill(1.0)),
        Visual::NONE,
    );
    let shown = w.signal(Shown::Loading);
    let owner = w.rows.item[parent as usize];
    let run = w.run(
        Some(owner),
        None,
        &InsightRun::Preview {
            resource: resource.into(),
        }
        .spec(),
    );
    w.on_cleanup(move |w| w.forget_run(run));
    w.on_run_end(run, move |w, state| {
        if !w.rt_ref().signal_alive(shown.id) {
            return;
        }
        let now = match state {
            RunState::Done(Some(reply)) => match reply.get::<ResourcePreview>() {
                Some(picture) => Shown::Picture(picture.0.clone()),
                None => Shown::Failed(NOT_PREVIEWED.into()),
            },
            RunState::Failed(why) => Shown::Failed(why.clone()),
            _ => Shown::Failed(NOT_PREVIEWED.into()),
        };
        w.set(shown, now);
    });
    w.effect(move |w| {
        let now = w.get(shown);
        let name = name.clone();
        w.untrack(|w| match now {
            Shown::Loading => {
                let waiting = look::label(w, slot, SMALL, MUTED, LOADING);
                w.semantics(
                    waiting,
                    Semantics {
                        role: Role::Label,
                        name: Some("Source preview status".into()),
                        live: Some(Live::Polite),
                        ..Default::default()
                    },
                );
            }
            Shown::Picture(bytes) => {
                let key = w.image_from_bytes(bytes);
                let image = w.image(
                    slot,
                    LayoutStyle {
                        max: [f32::INFINITY, MAX_HEIGHT],
                        ..LayoutStyle::default().w(Sizing::Fill(1.0)).h(Sizing::Fit)
                    },
                    Visual::NONE,
                    key,
                    ImageFit::Contain,
                );
                w.semantics(
                    image,
                    Semantics {
                        role: Role::Image,
                        name: Some(name),
                        ..Default::default()
                    },
                );
            }
            Shown::Failed(why) => {
                look::label(w, slot, SMALL, DANGER, &unavailable(&why));
            }
        });
    });
    Some(slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_videos_and_documents_have_previews() {
        for media in [
            "image/png",
            "image/jpeg",
            "video/mp4",
            "application/pdf",
            "application/epub+zip",
        ] {
            assert!(previewable(media), "{media}");
        }
        for media in ["text/plain", "audio/wav", "application/json", ""] {
            assert!(!previewable(media), "{media}");
        }
        assert_eq!(
            unavailable("no such file"),
            "Preview unavailable: no such file"
        );
    }
}
