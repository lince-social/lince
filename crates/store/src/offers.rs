mod history;
mod listing;

pub use history::{
    REFUSAL_WINDOW_DAYS, Refusal, forget_refusal, local_outcomes, refusals, refuse,
    refused_by_party, remember_outcome, standing_refusal,
};
pub use listing::pending;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferKind {
    BlobSync,
    ThreadInvite,
    ReplicaGrant,
    RecordMove,
    Transfer,
}

impl OfferKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BlobSync => "blob-sync",
            Self::ThreadInvite => "thread-invite",
            Self::ReplicaGrant => "replica-grant",
            Self::RecordMove => "record-move",
            Self::Transfer => "transfer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Incoming,
    Outgoing,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Incoming => "incoming",
            Self::Outgoing => "outgoing",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Offer {
    pub kind: OfferKind,
    pub direction: Direction,
    pub subject_uid: String,
    pub title: String,
    pub other_party: String,
    pub created_at: String,
    pub previously_refused: bool,
}
