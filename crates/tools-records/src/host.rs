//! Parts of other tool crates a Record tool shows, installed by the Program with
//! `World::set_ext(Rc::new(Hosted { .. }))` (DECISIONS RE-4): this crate never depends on the crate
//! that builds them. A part the Program did not install is not shown.

use lince_content::bus::RecordId;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use std::rc::Rc;

/// Builds a part for one Record under `parent`, in the caller's scope (it goes with the caller's
/// rows).
pub type HostFn = Rc<dyn Fn(&mut World, NodeIdx, RecordId)>;

/// The parts of other tool crates the Record tools host.
#[derive(Clone, Default)]
pub struct Hosted {
    /// Boards' assertion editor of a Record, saved mode (RV38: E1–E48).
    pub assertions: Option<HostFn>,
    /// Boards' threads of a Record (RV47: T1–T91).
    pub threads: Option<HostFn>,
    /// Life's work timer of a Record: its total, Start or Pause, its status (RV46).
    pub work_timer: Option<HostFn>,
    /// Life's work-log editor of a Record: the intervals and a new one (RV44–RV45).
    pub work_logs: Option<HostFn>,
}

impl std::fmt::Debug for Hosted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hosted")
            .field("assertions", &self.assertions.is_some())
            .field("threads", &self.threads.is_some())
            .field("work_timer", &self.work_timer.is_some())
            .field("work_logs", &self.work_logs.is_some())
            .finish()
    }
}

/// The installed parts, if the Program installed any.
pub fn hosted(w: &World) -> Option<Rc<Hosted>> {
    w.ext::<Hosted>()
}
