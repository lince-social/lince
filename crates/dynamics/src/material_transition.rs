//! Revision-fenced material adoption on a free planar body. Mass is specified explicitly;
//! geometry and contact parameters are independent of the bulk material measurement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    PreserveMomentum,
    Restart,
    Defer,
    Pin,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Original,
    Pending,
    Transferred,
    Restarted,
    Deferred,
    Pinned,
    Stale,
    Unsupported,
}
#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub requested: u64,
    pub active: u64,
    pub epoch: u64,
    pub decision: Decision,
}
impl Default for Status {
    fn default() -> Self {
        Self {
            requested: 0,
            active: 0,
            epoch: 0,
            decision: Decision::Original,
        }
    }
}
