//! Remote drafts and previews belong to the Organ that granted access to the Record.
use super::*;

pub const REMOTE_LOOKUP: &str = "spaces.shader.organ.lookup ";
pub const REMOTE_PUBLISH: &str = "spaces.shader.organ.publish ";

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteRecord {
    pub uid: String,
    pub extension: String,
    pub quantity: String,
}

pub enum Target<'a> {
    Local(RecordId),
    Organ(&'a str, &'a str),
}

impl Castle {
    pub(super) fn remote_lookup(self: &Rc<Self>, w: &mut World, organ: &str, slug: &str) {
        let spec = format!("{REMOTE_LOOKUP}{}", serde_json::json!([organ, slug]));
        let id = w.run(Some(self.item), None, &spec);
        w.on_cleanup(move |w| w.forget_run(id));
        let castle = self.clone();
        let (organ, slug) = (organ.to_owned(), slug.to_owned());
        w.effect(move |w| {
            let Some(state) = w.run_state(id) else { return };
            {
                let saved = castle.saved.borrow();
                if saved.organ != organ || saved.slug != slug {
                    return;
                }
            }
            let record = state
                .progress()
                .and_then(|p| p.partial.as_ref())
                .and_then(|p| p.get::<Option<RemoteRecord>>());
            match record {
                Some(Some(r)) => w.untrack(|w| {
                    castle.receive(w, None, r.uid.clone(), &r.extension, r.quantity.clone())
                }),
                Some(None) => castle.unavailable(
                    w,
                    "Record unavailable on this Organ. Review its connection and permissions."
                        .into(),
                ),
                None => {
                    if let lince_content::runs::RunState::Failed(e) = state {
                        castle.unavailable(w, e);
                    }
                }
            }
        });
    }

    pub(super) fn unavailable(&self, w: &mut World, reason: Arc<str>) {
        self.capture();
        self.previewing.set(false);
        (self.host.release)(w, self.item);
        self.live.take();
        self.document.take();
        w.notify(self.display.id);
        w.set(self.status, reason);
    }
}
