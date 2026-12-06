//! What entering a hosted tiny document costs, before joining (stage 011; D05.8, H3 R0248 to
//! R0258, task 02.T07).
//!
//! A peer asks the host for a [`super::Description`] and turns each of its offers into a
//! [`Card`] with what it already holds ([`super::Peer::assess`]). The card keeps apart what the
//! host **declared** (the projection's published size, the chunk sizes of its manifest, the
//! bytes its caps allow), what the peer **verified** itself (the chunks it holds already, each
//! checked against its hash when it arrived or made from operations), what was **measured**
//! (pushes the host sent sessions of that projection) and what is only **estimated** (the
//! decoded replica's memory, a live edit's bytes before any was measured), and names what it
//! does not cover ([`Gap`]): how often the document changes is not known, so continuing traffic
//! is a cost per edit, never disguised as a finite size.
//!
//! **The entry download** is the bytes the join then moves on the stream, both ways, each
//! frame with its length: the join ask, the welcome (whose size the host computed by encoding
//! it), and the fetches of the chunks the peer lacks, as the peer asks for them and the host
//! answers ([`fetching`] follows both sides' rules exactly). It is computed from the manifest
//! the welcome then carries, so the cost shown before joining and the bytes transferred agree
//! to within one chunk (exactly, when nothing changes in between).
//!
//! **The decision** ([`decide`]) takes the profiles in the host's order, the grant's whole
//! projection first: the first that fits the declared network and memory budgets and the
//! host's caps is entered. The first profile fitting is admission; a later one is a downgrade;
//! when the continuing budget does not cover [`LIVE_EDITS`] live edits the session enters
//! without live updates (partial entry); when none fits the entry is refused, before anything
//! is redeemed, reserved or downloaded.

use super::host::{MAX_ANSWER, MAX_FETCH};
use super::{Profile, Role};
use crate::model::codec::Hash;
use crate::model::tree::Revision;

/// The length before every frame on the reliable stream, in bytes.
pub const FRAME: u64 = 4;
/// Live updates are on when the continuing budget covers this many pushed edits.
pub const LIVE_EDITS: u64 = 64;
/// A live edit's bytes before any was measured: an estimate.
pub const EDIT_ESTIMATE: u64 = 512;
/// A decoded placement in memory, with its share of the map holding it: an estimate.
pub const PLACEMENT_BYTES: u64 = 320;
/// A decoded definition in memory: an estimate.
pub const DEFINITION_BYTES: u64 = 1_024;
/// A session's id on the wire.
const PID: u64 = 16;
/// A chunk's hash on the wire.
const HASH: u64 = 32;

/// Where a value comes from (R0249).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Stated by the host.
    Declared,
    /// Checked by the peer itself.
    Verified,
    /// Counted from what actually moved.
    Measured,
    /// Inferred: not a promise.
    Estimated,
}

impl Basis {
    pub fn name(self) -> &'static str {
        match self {
            Basis::Declared => "declared",
            Basis::Verified => "verified",
            Basis::Measured => "measured",
            Basis::Estimated => "estimate",
        }
    }
}

/// A number of bytes and where it comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    pub bytes: u64,
    pub basis: Basis,
}

impl Value {
    pub fn declared(bytes: u64) -> Value {
        Value {
            bytes,
            basis: Basis::Declared,
        }
    }
    pub fn verified(bytes: u64) -> Value {
        Value {
            bytes,
            basis: Basis::Verified,
        }
    }
    pub fn measured(bytes: u64) -> Value {
        Value {
            bytes,
            basis: Basis::Measured,
        }
    }
    pub fn estimated(bytes: u64) -> Value {
        Value {
            bytes,
            basis: Basis::Estimated,
        }
    }
}

/// What a card does not cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// How often the document changes: continuing traffic is per edit, not a total.
    Rate,
    /// The decoded replica's memory is estimated from its rows.
    Decoded,
    /// No push of this projection was measured yet: a live edit's bytes are estimated.
    Unmeasured,
    /// The host listed no manifest (too many chunks): the download is estimated.
    Manifest,
}

impl Gap {
    pub fn words(self) -> &'static str {
        match self {
            Gap::Rate => "how often the document changes, so continuing traffic is per edit",
            Gap::Decoded => "the decoded replica's memory, estimated from its rows",
            Gap::Unmeasured => "a live edit's bytes, as no push was measured yet",
            Gap::Manifest => "each missing chunk's size, as the host listed no manifest",
        }
    }
}

/// What entering with one profile costs, as the peer sees it before joining.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub role: Role,
    pub profile: Profile,
    /// The log position and revision the projection stands at.
    pub seq: u64,
    pub to: Revision,
    /// Every chunk of the projection, and their bytes: the published size.
    pub chunks: u64,
    pub published: Value,
    /// Bytes of the missing chunks the peer holds already.
    pub reused: Value,
    /// Chunk bytes the entry downloads at most: what the host reserves and charges.
    pub payload: u64,
    /// The bytes the join moves on the stream, both ways, with frames.
    pub download: Value,
    /// The same when the welcome's operations do not bring the replica to the revision and
    /// every missing chunk is fetched: what the budget is held against.
    pub most: u64,
    /// The peak memory of the replica after entry: chunks held, the decoded document and the
    /// largest answer in flight.
    pub memory: Value,
    /// The bytes of one live edit, frame included.
    pub per_edit: Value,
    /// Pushes measured.
    pub pushes: u64,
    /// Chunk bytes the host's caps still allow; `None`: no cap.
    pub left: Option<u64>,
    /// The largest chunk the entry downloads: the cost shown and the bytes moved agree within it.
    pub largest: u64,
    pub gaps: Vec<Gap>,
}

/// What a peer declares it may spend on an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// Bytes the entry may move on the stream.
    pub network: u64,
    /// Bytes the replica may take in memory.
    pub memory: u64,
    /// Bytes live updates may move after entry.
    pub continuing: u64,
}

/// Which limit an entry met.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Network,
    Memory,
    /// The host's caps.
    Host,
    Continuing,
}

impl Limit {
    /// "the network budget", "the host's cap", ...
    pub fn words(self) -> &'static str {
        match self {
            Limit::Network => "the network budget",
            Limit::Memory => "the memory budget",
            Limit::Host => "the host's cap",
            Limit::Continuing => "the continuing budget",
        }
    }
}

/// What the peer decides before joining (R0257, R0258).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// Ready: the grant's whole projection, live.
    Admit { profile: Profile },
    /// Ready with an adjustment: a lower profile, as the whole one meets `from`.
    Downgrade {
        profile: Profile,
        live: bool,
        from: Limit,
    },
    /// Partly ready: the profile without live updates, as they meet `from`.
    Partial { profile: Profile, from: Limit },
    /// Unable to enter: even the last profile meets `from`. Nothing is asked of the host.
    Refuse { from: Limit },
}

impl Admission {
    /// The profile entered and whether the session is live; `None` when refused.
    pub fn terms(self) -> Option<(Profile, bool)> {
        match self {
            Admission::Admit { profile } => Some((profile, true)),
            Admission::Downgrade { profile, live, .. } => Some((profile, live)),
            Admission::Partial { profile, .. } => Some((profile, false)),
            Admission::Refuse { .. } => None,
        }
    }
}

/// What fetching some chunks moves on the stream.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fetching {
    /// Bytes of the fetch asks, with frames.
    pub up: u64,
    /// Bytes of the chunk answers, with frames.
    pub down: u64,
    /// Asks sent.
    pub rounds: u64,
    /// The largest answer, with its frame.
    pub largest: u64,
}

/// The bytes of `v` as a variable-length integer.
pub fn var_len(v: u64) -> u64 {
    let mut n = 1;
    let mut v = v;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

/// What fetching `wanted` (each chunk's hash and size, sorted by hash and without repeats, as
/// the peer keeps them) moves: the peer asks for the first [`MAX_FETCH`] it still lacks, the
/// host answers in that order until [`MAX_ANSWER`] bytes (at least one chunk), and the peer
/// takes each answered chunk out of its list the way it does (`swap_remove`).
pub fn fetching(wanted: Vec<(Hash, u64)>) -> Fetching {
    let mut wanted = wanted;
    let mut out = Fetching::default();
    let cap = MAX_ANSWER as u64;
    while !wanted.is_empty() {
        let asked: Vec<(Hash, u64)> = wanted.iter().take(MAX_FETCH).copied().collect();
        let n = asked.len() as u64;
        // Tag, session, count, hashes.
        out.up = out
            .up
            .saturating_add(FRAME + 1 + PID + var_len(n) + HASH.saturating_mul(n));
        let mut answered: Vec<(Hash, u64)> = Vec::new();
        let mut total = 0u64;
        for (hash, size) in asked {
            if !answered.is_empty() && total.saturating_add(size) > cap {
                break;
            }
            total = total.saturating_add(size);
            answered.push((hash, size));
        }
        // Tag, count, then each hash and its bytes with their length.
        let body: u64 = answered
            .iter()
            .map(|(_, size)| HASH + var_len(*size) + size)
            .sum();
        let frame = FRAME + 1 + var_len(answered.len() as u64) + body;
        out.down = out.down.saturating_add(frame);
        out.largest = out.largest.max(frame);
        out.rounds += 1;
        for (hash, _) in &answered {
            if let Some(at) = wanted.iter().position(|(w, _)| w == hash) {
                wanted.swap_remove(at);
            }
        }
    }
    out
}

/// The limit `card` meets under `budget`, if any.
fn over(card: &Card, budget: &Budget) -> Option<Limit> {
    if card.most > budget.network {
        return Some(Limit::Network);
    }
    if card.memory.bytes > budget.memory {
        return Some(Limit::Memory);
    }
    if card.left.is_some_and(|left| card.payload > left) {
        return Some(Limit::Host);
    }
    None
}

/// Whether `budget` covers live updates of `card`'s projection.
pub fn live(card: &Card, budget: &Budget) -> bool {
    budget.continuing >= card.per_edit.bytes.saturating_mul(LIVE_EDITS)
}

/// The decision under `budget` over the cards of a description's offers, in its order.
pub fn decide(cards: &[Card], budget: &Budget) -> Admission {
    let mut first: Option<Limit> = None;
    let mut last = Limit::Network;
    for card in cards {
        match over(card, budget) {
            Some(limit) => {
                if first.is_none() {
                    first = Some(limit);
                }
                last = limit;
            }
            None => {
                let live = live(card, budget);
                return match first {
                    Some(from) => Admission::Downgrade {
                        profile: card.profile,
                        live,
                        from,
                    },
                    None if live => Admission::Admit {
                        profile: card.profile,
                    },
                    None => Admission::Partial {
                        profile: card.profile,
                        from: Limit::Continuing,
                    },
                };
            }
        }
    }
    Admission::Refuse { from: last }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(profile: Profile, most: u64, memory: u64, payload: u64) -> Card {
        Card {
            role: Role::Editor,
            profile,
            seq: 0,
            to: Revision::default(),
            chunks: 1,
            published: Value::declared(payload),
            reused: Value::verified(0),
            payload,
            download: Value::declared(most),
            most,
            memory: Value::estimated(memory),
            per_edit: Value::measured(100),
            pushes: 1,
            left: None,
            largest: payload,
            gaps: vec![Gap::Rate, Gap::Decoded],
        }
    }

    #[test]
    fn the_first_profile_that_fits_is_entered() {
        let cards = [
            card(Profile::Full, 1_000, 5_000, 800),
            card(Profile::Public, 900, 4_500, 700),
        ];
        let roomy = Budget {
            network: 10_000,
            memory: 10_000,
            continuing: 100 * LIVE_EDITS,
        };
        assert_eq!(
            decide(&cards, &roomy),
            Admission::Admit {
                profile: Profile::Full
            }
        );
        let narrow = Budget {
            network: 950,
            ..roomy
        };
        assert_eq!(
            decide(&cards, &narrow),
            Admission::Downgrade {
                profile: Profile::Public,
                live: true,
                from: Limit::Network
            }
        );
        let small = Budget {
            memory: 4_800,
            continuing: 0,
            ..roomy
        };
        assert_eq!(
            decide(&cards, &small),
            Admission::Downgrade {
                profile: Profile::Public,
                live: false,
                from: Limit::Memory
            }
        );
        let quiet = Budget {
            continuing: 100 * LIVE_EDITS - 1,
            ..roomy
        };
        assert_eq!(
            decide(&cards, &quiet),
            Admission::Partial {
                profile: Profile::Full,
                from: Limit::Continuing
            }
        );
        let tiny = Budget {
            network: 64,
            ..roomy
        };
        assert_eq!(
            decide(&cards, &tiny),
            Admission::Refuse {
                from: Limit::Network
            }
        );
        assert_eq!(decide(&cards, &tiny).terms(), None);
        let capped: Vec<Card> = cards
            .iter()
            .cloned()
            .map(|c| Card {
                left: Some(750),
                ..c
            })
            .collect();
        assert_eq!(
            decide(&capped, &roomy),
            Admission::Downgrade {
                profile: Profile::Public,
                live: true,
                from: Limit::Host
            }
        );
    }

    #[test]
    fn fetching_counts_every_ask_and_answer() {
        assert_eq!(fetching(Vec::new()), Fetching::default());
        let wanted = vec![([1; 32], 100), ([2; 32], 200)];
        let f = fetching(wanted);
        assert_eq!(f.rounds, 1);
        assert_eq!(f.up, FRAME + 1 + PID + 1 + 2 * HASH);
        assert_eq!(f.down, FRAME + 1 + 1 + (HASH + 1 + 100) + (HASH + 2 + 200));
        assert_eq!(f.largest, f.down);
        // Two chunks that do not fit one answer together take two rounds, the second asking
        // again for what the first did not bring.
        let big = MAX_ANSWER as u64;
        let f = fetching(vec![([1; 32], big), ([2; 32], 10)]);
        assert_eq!(f.rounds, 2);
        assert_eq!(f.up, 2 * (FRAME + 1 + PID + 1) + 3 * HASH);
        assert_eq!(var_len(127), 1);
        assert_eq!(var_len(128), 2);
    }
}
