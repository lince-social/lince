//! A lesson observes the sample placement that actually performed an operation. An
//! asynchronous receipt cannot advance another Cell that later inherits its screen slot.
use lince_content::{vocab::ItemId, world::World};
use std::sync::Arc;

pub const SAMPLE: &str = "recordings/instinct-demo.wav";
pub(crate) const PLAY: &str = "play a recording";
pub(crate) const STOP: &str = "stop a recording";
pub(crate) const ENABLE: &str = "enable an Area sound";
pub(crate) const ASSIGN: &str = "assign an Area sound";
pub(crate) const PREVIEW: &str = "preview an Area sound";

/// The mixer accepted this clip and a real speaker output opened. The stop control belongs
/// to that voice. The renderer later distinguishes cancellation from natural completion.
pub struct PlaybackStarted(pub Arc<dyn Fn() + Send + Sync>);
pub struct PlaybackStopped;

#[derive(Clone)]
pub(crate) struct Ticket {
    item: ItemId,
    cell: Arc<str>,
}
impl Ticket {
    pub fn for_item(w: &World, item: ItemId) -> Option<Self> {
        Some(Self {
            item,
            cell: w.cell_source(item)?.clone(),
        })
    }
    pub fn report(&self, w: &mut World, op: &str) {
        if w.operation_allowed(op)
            && w.items.contains_key(&self.item)
            && w.cell_source(self.item) == Some(&self.cell)
        {
            w.report_operation(self.item, op);
        }
    }
}
