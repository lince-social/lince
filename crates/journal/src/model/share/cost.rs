use super::host::{MAX_ANSWER, MAX_FETCH};
use super::{Profile, Role};
use crate::model::codec::Hash;
use crate::model::tree::Revision;

pub const FRAME: u64 = 4;
pub const LIVE_EDITS: u64 = 64;
pub const EDIT_ESTIMATE: u64 = 512;
pub const PLACEMENT_BYTES: u64 = 320;
pub const DEFINITION_BYTES: u64 = 1_024;
const PID: u64 = 16;
const HASH: u64 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Declared,
    Verified,
    Measured,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    Rate,
    Decoded,
    Unmeasured,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub role: Role,
    pub profile: Profile,
    pub seq: u64,
    pub to: Revision,
    pub chunks: u64,
    pub published: Value,
    pub reused: Value,
    pub payload: u64,
    pub download: Value,
    pub most: u64,
    pub memory: Value,
    pub per_edit: Value,
    pub pushes: u64,
    pub left: Option<u64>,
    pub largest: u64,
    pub gaps: Vec<Gap>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub network: u64,
    pub memory: u64,
    pub continuing: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Network,
    Memory,
    Host,
    Continuing,
}

impl Limit {
    pub fn words(self) -> &'static str {
        match self {
            Limit::Network => "the network budget",
            Limit::Memory => "the memory budget",
            Limit::Host => "the host's cap",
            Limit::Continuing => "the continuing budget",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Admit { profile: Profile },
    Downgrade {
        profile: Profile,
        live: bool,
        from: Limit,
    },
    Partial { profile: Profile, from: Limit },
    Refuse { from: Limit },
}

impl Admission {
    pub fn terms(self) -> Option<(Profile, bool)> {
        match self {
            Admission::Admit { profile } => Some((profile, true)),
            Admission::Downgrade { profile, live, .. } => Some((profile, live)),
            Admission::Partial { profile, .. } => Some((profile, false)),
            Admission::Refuse { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fetching {
    pub up: u64,
    pub down: u64,
    pub rounds: u64,
    pub largest: u64,
}

pub fn var_len(v: u64) -> u64 {
    let mut n = 1;
    let mut v = v;
    while v >= 0x80 {
        v >>= 7;
        n += 1;
    }
    n
}

pub fn fetching(wanted: Vec<(Hash, u64)>) -> Fetching {
    let mut wanted = wanted;
    let mut out = Fetching::default();
    let cap = MAX_ANSWER as u64;
    while !wanted.is_empty() {
        let asked: Vec<(Hash, u64)> = wanted.iter().take(MAX_FETCH).copied().collect();
        let n = asked.len() as u64;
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

pub fn live(card: &Card, budget: &Budget) -> bool {
    budget.continuing >= card.per_edit.bytes.saturating_mul(LIVE_EDITS)
}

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
        let big = MAX_ANSWER as u64;
        let f = fetching(vec![([1; 32], big), ([2; 32], 10)]);
        assert_eq!(f.rounds, 2);
        assert_eq!(f.up, 2 * (FRAME + 1 + PID + 1) + 3 * HASH);
        assert_eq!(var_len(127), 1);
        assert_eq!(var_len(128), 2);
    }
}
