//! Two independently governed sources in one desktop (Workspace stage 109: Federation 14.T01 to
//! 14.T03; D14.1, D14.2, D14.3, D14.5).
//!
//! ```text
//!  Ana's home Organ (place, furniture, work drafts,       the city's Roads Organ (stage 108's
//!  the doorway camera of stage 094)                        issues, review, repair requests)
//!        │  its own credentials, grants, log, receipts            │
//!        ▼                                                         ▼
//!  Session (home, one per principal)                    Session (city, one per principal)
//!    a high-water mark and a bounded out-of-order window (D14.3), a replica of what the grant
//!    lets it read, drafts the person keeps; nothing replayed by itself (D14.5)
//!        └──────────────── page(): one cursor per source, k-way merge (D14.2) ─┘
//!                          a composed View with the version vector it was read at (D14.1)
//! ```
//!
//! **Routing.** Every subject belongs to one Organ (its key's first part); a native or Fiote
//! action goes to that Organ through the actor's own session with it. A credential opens a session
//! with the Organ that issued it only, so no host credential satisfies another Organ. Fiote acts
//! under a delegation each Organ issues itself: Ana's grant there, narrowed to a scope; it never
//! widens what Ana may read or propose.
//!
//! **Two workflows on one path (14.T02).** Furnishing the place (Fiote places, Ana moves a piece
//! by hand) and coordinating the kerb-ramp repair and the sofa's delivery go through the same
//! `Mutation`, `Receipt`, `Grant`, `Session` and composed view; neither workflow has its own save,
//! permission or query path.

pub(crate) mod cells;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use super::civic::{self, OBSERVATIONS, Outcome};
use super::quantity::money;
use crate::driver::corridor::{Corridor, INITIAL};

/// The Laboratory's button.
pub const BENCH: &str = "Two sources";
/// The out-of-order window each session keeps, in sequence numbers (D14.3).
pub const WINDOW: u64 = 8;

/// An independently governed source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Organ {
    Home,
    City,
}

impl Organ {
    pub fn name(self) -> &'static str {
        match self {
            Organ::Home => "home",
            Organ::City => "city",
        }
    }

    /// The Organ responsible for a subject: its key's first part.
    pub fn of(key: &str) -> Option<Organ> {
        match key.split('/').next() {
            Some("home") => Some(Organ::Home),
            Some("city") => Some(Organ::City),
            _ => None,
        }
    }
}

/// Someone who acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Principal {
    Ana,
    /// Fiote, acting for Ana under a delegation.
    Fiote,
}

/// A credential one Organ issued to one principal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub organ: Organ,
    pub principal: Principal,
    token: u64,
}

/// What a principal may read and propose at one Organ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub fields: BTreeSet<&'static str>,
    /// Key prefixes it may propose changes to; empty: read only.
    pub propose: BTreeSet<&'static str>,
    pub epoch: u32,
}

impl Grant {
    pub fn new(fields: &[&'static str], propose: &[&'static str]) -> Grant {
        Grant {
            fields: fields.iter().copied().collect(),
            propose: propose.iter().copied().collect(),
            epoch: 1,
        }
    }

    fn may_propose(&self, key: &str) -> bool {
        self.propose.iter().any(|p| key.starts_with(p))
    }

    /// This grant narrowed to `fields` and `propose`: a delegation never widens it.
    pub fn narrowed(&self, fields: &[&'static str], propose: &[&'static str]) -> Grant {
        Grant {
            fields: fields
                .iter()
                .copied()
                .filter(|f| self.fields.contains(f))
                .collect(),
            propose: propose
                .iter()
                .copied()
                .filter(|p| self.may_propose(p))
                .collect(),
            epoch: self.epoch,
        }
    }
}

/// One record event of a source's log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub organ: Organ,
    pub seq: u64,
    pub key: String,
    pub fields: BTreeMap<&'static str, String>,
}

/// A change proposed to the responsible Organ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutation {
    /// The client's request id: a retry gets the recorded receipt.
    pub request: String,
    pub key: String,
    pub fields: BTreeMap<&'static str, String>,
}

/// An Organ's receipt for an accepted mutation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub organ: Organ,
    pub request: String,
    pub seq: u64,
    pub actor: Principal,
}

/// Why something was not done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The source is disconnected; the mutation stays a draft, never sent by itself.
    Offline(Organ),
    /// A credential from another Organ, or one it never issued or has withdrawn.
    Credential,
    /// The grant does not let this principal propose to this subject.
    NotPermitted,
    /// No Organ is responsible for this subject.
    NoOrgan,
    /// No draft with this request id.
    NoDraft,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Offline(o) => write!(
                f,
                "the {} source is disconnected; kept as a draft",
                o.name()
            ),
            Refusal::Credential => f.write_str("that credential does not open this Organ"),
            Refusal::NotPermitted => f.write_str("the grant does not permit it"),
            Refusal::NoOrgan => f.write_str("no Organ is responsible for it"),
            Refusal::NoDraft => f.write_str("no such draft"),
        }
    }
}

/// An Organ as the desktop sees it from outside: its own log, grants, credentials and receipts.
#[derive(Debug)]
pub struct Source {
    pub organ: Organ,
    log: Vec<Event>,
    grants: BTreeMap<Principal, Grant>,
    tokens: BTreeMap<u64, Principal>,
    receipts: BTreeMap<String, Receipt>,
    next_token: u64,
    pub connected: bool,
}

impl Source {
    pub fn new(organ: Organ) -> Source {
        Source {
            organ,
            log: Vec::new(),
            grants: BTreeMap::new(),
            tokens: BTreeMap::new(),
            receipts: BTreeMap::new(),
            // Each Organ's tokens are its own numbers.
            next_token: match organ {
                Organ::Home => 1_000,
                Organ::City => 9_000,
            },
            connected: true,
        }
    }

    /// Issues `principal` a credential with `grant`.
    pub fn issue(&mut self, principal: Principal, grant: Grant) -> Credential {
        let token = self.next_token;
        self.next_token = self.next_token.saturating_add(1);
        self.tokens.insert(token, principal);
        self.grants.insert(principal, grant);
        Credential {
            organ: self.organ,
            principal,
            token,
        }
    }

    /// Delegates to Fiote what `from` holds here, narrowed (14.T03).
    pub fn delegate(
        &mut self,
        from: Principal,
        fields: &[&'static str],
        propose: &[&'static str],
    ) -> Option<Credential> {
        let grant = self.grants.get(&from)?.narrowed(fields, propose);
        Some(self.issue(Principal::Fiote, grant))
    }

    pub fn grant(&self, principal: Principal) -> Option<&Grant> {
        self.grants.get(&principal)
    }

    /// Narrows `principal`'s grant: `field` no longer readable, and proposing withdrawn when
    /// `propose` is false. A new epoch.
    pub fn revoke(&mut self, principal: Principal, field: Option<&str>, propose: bool) {
        if let Some(g) = self.grants.get_mut(&principal) {
            if let Some(f) = field {
                g.fields.remove(f);
            }
            if !propose {
                g.propose.clear();
            }
            g.epoch = g.epoch.saturating_add(1);
        }
    }

    /// The Organ's own authoring: an event in its log.
    pub fn append(&mut self, key: &str, fields: &[(&'static str, String)]) -> u64 {
        let seq = u64::try_from(self.log.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        self.log.push(Event {
            organ: self.organ,
            seq,
            key: key.to_string(),
            fields: fields.iter().cloned().collect(),
        });
        seq
    }

    fn principal(&self, c: &Credential) -> Result<Principal, Refusal> {
        if c.organ != self.organ {
            return Err(Refusal::Credential);
        }
        match self.tokens.get(&c.token) {
            Some(p) if *p == c.principal => Ok(*p),
            _ => Err(Refusal::Credential),
        }
    }

    /// The events after `after`, each with only the fields the credential's grant reads.
    pub fn read(&self, c: &Credential, after: u64) -> Result<Vec<Event>, Refusal> {
        if !self.connected {
            return Err(Refusal::Offline(self.organ));
        }
        let who = self.principal(c)?;
        let grant = self.grants.get(&who).ok_or(Refusal::Credential)?;
        Ok(self
            .log
            .iter()
            .filter(|e| e.seq > after)
            .map(|e| Event {
                fields: e
                    .fields
                    .iter()
                    .filter(|(k, _)| grant.fields.contains(*k))
                    .map(|(k, v)| (*k, v.clone()))
                    .collect(),
                ..e.clone()
            })
            .collect())
    }

    /// Accepts a mutation from the credential's principal if its grant permits it. A retry with
    /// the same request id gets the recorded receipt and changes nothing.
    pub fn submit(&mut self, c: &Credential, m: &Mutation) -> Result<Receipt, Refusal> {
        if !self.connected {
            return Err(Refusal::Offline(self.organ));
        }
        let who = self.principal(c)?;
        if let Some(r) = self.receipts.get(&m.request) {
            return Ok(r.clone());
        }
        let grant = self.grants.get(&who).ok_or(Refusal::Credential)?;
        if Organ::of(&m.key) != Some(self.organ) || !grant.may_propose(&m.key) {
            return Err(Refusal::NotPermitted);
        }
        let fields: Vec<(&'static str, String)> =
            m.fields.iter().map(|(k, v)| (*k, v.clone())).collect();
        let seq = self.append(&m.key, &fields);
        let receipt = Receipt {
            organ: self.organ,
            request: m.request.clone(),
            seq,
            actor: who,
        };
        self.receipts.insert(m.request.clone(), receipt.clone());
        Ok(receipt)
    }

    /// Receipts it has given.
    pub fn receipts(&self) -> usize {
        self.receipts.len()
    }
}

/// What the out-of-order window made of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    New,
    /// Late but inside the window: merged once.
    Late,
    Duplicate,
    /// Older than the window: dropped (the replica is past it).
    Stale,
}

/// A high-water mark with a bounded out-of-order window (D14.3): at most [`WINDOW`] sequence
/// numbers are remembered, never an unbounded set of keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub high: u64,
    /// Everything up to here was seen or fell out of the window.
    pub contiguous: u64,
    seen: BTreeSet<u64>,
    pub late: u64,
    pub duplicates: u64,
    pub stale: u64,
    /// Sequence numbers that left the window unseen.
    pub lost: u64,
}

impl Window {
    pub fn admit(&mut self, seq: u64) -> Admit {
        if self.high > 0 && seq.saturating_add(WINDOW) <= self.high {
            self.stale = self.stale.saturating_add(1);
            return Admit::Stale;
        }
        let out = if seq > self.high {
            self.high = seq;
            self.seen.insert(seq);
            Admit::New
        } else if self.seen.insert(seq) {
            self.late = self.late.saturating_add(1);
            Admit::Late
        } else {
            self.duplicates = self.duplicates.saturating_add(1);
            return Admit::Duplicate;
        };
        loop {
            let next = self.contiguous.saturating_add(1);
            if next > self.high {
                break;
            }
            if self.seen.contains(&next) {
                self.contiguous = next;
            } else if next.saturating_add(WINDOW) <= self.high {
                self.lost = self.lost.saturating_add(1);
                self.contiguous = next;
            } else {
                break;
            }
        }
        let high = self.high;
        self.seen.retain(|s| s.saturating_add(WINDOW) > high);
        out
    }

    /// How many sequence numbers it remembers.
    pub fn remembered(&self) -> usize {
        self.seen.len()
    }
}

/// A record as a session holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub organ: Organ,
    pub key: String,
    pub fields: BTreeMap<&'static str, String>,
    pub seq: u64,
}

/// One principal's session with one Organ (D14.5): its own credential, window and replica, and
/// the drafts its person keeps. A mutation made while the source is away stays a draft and is
/// sent only when the person sends it again.
#[derive(Debug)]
pub struct Session {
    pub organ: Organ,
    credential: Credential,
    pub window: Window,
    rows: BTreeMap<String, Row>,
    pub drafts: Vec<Mutation>,
    pub receipts: Vec<Receipt>,
    pub reachable: bool,
}

impl Session {
    pub fn open(credential: Credential) -> Session {
        Session {
            organ: credential.organ,
            credential,
            window: Window::default(),
            rows: BTreeMap::new(),
            drafts: Vec::new(),
            receipts: Vec::new(),
            reachable: true,
        }
    }

    /// Takes events in the order they arrive.
    pub fn deliver(&mut self, events: &[Event]) -> Vec<Admit> {
        events
            .iter()
            .map(|e| {
                let a = self.window.admit(e.seq);
                if matches!(a, Admit::New | Admit::Late) {
                    // A later revision of a key wins over a late, older one.
                    let keep = self.rows.get(&e.key).is_none_or(|r| r.seq < e.seq);
                    if keep {
                        self.rows.insert(
                            e.key.clone(),
                            Row {
                                organ: e.organ,
                                key: e.key.clone(),
                                fields: e.fields.clone(),
                                seq: e.seq,
                            },
                        );
                    }
                }
                a
            })
            .collect()
    }

    /// Reads what came since the high-water mark; an unreachable source leaves the replica as it
    /// was read (partial, with its cut).
    pub fn sync(&mut self, source: &Source) -> Result<usize, Refusal> {
        match source.read(&self.credential, self.window.contiguous) {
            Ok(events) => {
                self.reachable = true;
                let n = events.len();
                self.deliver(&events);
                Ok(n)
            }
            Err(e) => {
                if matches!(e, Refusal::Offline(_)) {
                    self.reachable = false;
                }
                Err(e)
            }
        }
    }

    /// Re-reads everything the grant lets it see now (after a grant changed): fields no longer
    /// granted leave the replica.
    pub fn refresh(&mut self, source: &Source) -> Result<usize, Refusal> {
        let events = source.read(&self.credential, 0)?;
        self.rows.clear();
        self.window = Window::default();
        let n = events.len();
        self.deliver(&events);
        Ok(n)
    }

    /// Sends a mutation to the responsible Organ through this session. Offline, it is kept as a
    /// draft (not queued for replay).
    pub fn submit(&mut self, source: &mut Source, m: Mutation) -> Result<Receipt, Refusal> {
        if Organ::of(&m.key) != Some(self.organ) || source.organ != self.organ {
            return Err(Refusal::NoOrgan);
        }
        match source.submit(&self.credential, &m) {
            Ok(r) => {
                self.drafts.retain(|d| d.request != m.request);
                if !self.receipts.contains(&r) {
                    self.receipts.push(r.clone());
                }
                Ok(r)
            }
            Err(e) => {
                if matches!(e, Refusal::Offline(_)) && !self.drafts.contains(&m) {
                    self.drafts.push(m);
                }
                Err(e)
            }
        }
    }

    /// The person sends a kept draft again.
    pub fn send_draft(&mut self, source: &mut Source, request: &str) -> Result<Receipt, Refusal> {
        let m = self
            .drafts
            .iter()
            .find(|d| d.request == request)
            .cloned()
            .ok_or(Refusal::NoDraft)?;
        self.submit(source, m)
    }

    pub fn row(&self, key: &str) -> Option<&Row> {
        self.rows.get(key)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

/// Where a source stands in a composed view (D14.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub high: u64,
    pub contiguous: u64,
    pub reachable: bool,
}

/// A composed list: rows of several sessions and the version vector it was read at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub rows: Vec<Row>,
    pub vector: BTreeMap<Organ, Cut>,
    /// Rows taken from each source to make this page.
    pub taken: BTreeMap<Organ, usize>,
}

impl View {
    /// "as of home 5 · city 7 (partial: disconnected)".
    pub fn badge(&self) -> String {
        let parts: Vec<String> = self
            .vector
            .iter()
            .map(|(o, c)| {
                let mut t = format!("{} {}", o.name(), c.contiguous);
                if c.high != c.contiguous {
                    t.push_str(&format!(" (up to {})", c.high));
                }
                if !c.reachable {
                    t.push_str(" (partial: disconnected)");
                }
                t
            })
            .collect();
        format!("as of {}", parts.join(" · "))
    }
}

/// One cursor per source: the last key each gave (D14.2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub at: BTreeMap<Organ, String>,
}

/// The next `n` rows of the sessions' composed list in key order, by a k-way merge with one
/// cursor per source: no source is read whole.
pub fn page(sessions: &[&Session], cursor: &Cursor, n: usize) -> (View, Cursor) {
    let mut iters: Vec<_> = sessions
        .iter()
        .map(|s| {
            let it = match cursor.at.get(&s.organ) {
                Some(k) => s
                    .rows
                    .range::<String, _>((Bound::Excluded(k.clone()), Bound::Unbounded)),
                None => s.rows.range::<String, _>(..),
            };
            (s.organ, it.peekable())
        })
        .collect();
    let mut rows = Vec::new();
    let mut next = cursor.clone();
    let mut taken: BTreeMap<Organ, usize> = BTreeMap::new();
    while rows.len() < n {
        let mut best: Option<(usize, String)> = None;
        for (i, (_, it)) in iters.iter_mut().enumerate() {
            if let Some((k, _)) = it.peek()
                && best.as_ref().is_none_or(|(_, b)| k.as_str() < b.as_str())
            {
                best = Some((i, (*k).clone()));
            }
        }
        let Some((i, key)) = best else {
            break;
        };
        let (organ, it) = &mut iters[i];
        if let Some((_, row)) = it.next() {
            rows.push(row.clone());
            *taken.entry(*organ).or_default() += 1;
            next.at.insert(*organ, key);
        }
    }
    let vector = sessions
        .iter()
        .map(|s| {
            (
                s.organ,
                Cut {
                    high: s.window.high,
                    contiguous: s.window.contiguous,
                    reachable: s.reachable,
                },
            )
        })
        .collect();
    (
        View {
            rows,
            vector,
            taken,
        },
        next,
    )
}

fn fields(pairs: &[(&'static str, &str)]) -> BTreeMap<&'static str, String> {
    pairs.iter().map(|(k, v)| (*k, (*v).to_string())).collect()
}

fn mutation(request: &str, key: &str, pairs: &[(&'static str, &str)]) -> Mutation {
    Mutation {
        request: request.to_string(),
        key: key.to_string(),
        fields: fields(pairs),
    }
}

/// The fixture: the two Organs, their records, and the credentials each issued.
#[derive(Debug)]
pub struct Fixture {
    pub home: Source,
    pub city: Source,
    pub ana_home: Credential,
    pub ana_city: Credential,
    pub fiote_home: Credential,
    pub fiote_city: Credential,
}

/// Fields of the home place.
pub const HOME_FIELDS: [&str; 5] = ["item", "position", "room", "camera", "state"];
/// The city's public fields, and its private ones (the reviewer's alone).
pub const CITY_PUBLIC: [&str; 4] = ["category", "status", "cell", "reports"];
pub const CITY_PRIVATE: [&str; 3] = ["reporter", "evidence", "station"];

/// Builds both Organs: the home place with its doorway camera (stage 094's descriptor fields),
/// and the city's issues reviewed from stage 108's observations on stage 103's corridor.
pub fn fixture() -> Result<Fixture, String> {
    let mut home = Source::new(Organ::Home);
    home.append(
        "home/camera/doorway",
        &[
            (
                "camera",
                "ESP doorway camera · 1920 × 1080 · pose estimated".into(),
            ),
            ("room", "hall".into()),
        ],
    );
    home.append(
        "home/room/living",
        &[
            ("room", "living room 4 × 5 m".into()),
            ("position", "flat 3B, north wall at 2.10 m".into()),
        ],
    );
    let parts: Vec<&str> = INITIAL.split('|').collect();
    let corridor = match parts.as_slice() {
        [design, survey, ..] => Corridor::parse(design, survey)?,
        _ => return Err("the corridor fixture is not readable".into()),
    };
    let mut city = Source::new(Organ::City);
    for (i, issue) in civic::group(&OBSERVATIONS).iter().enumerate() {
        let Some(first) = issue.members.first().and_then(|&f| OBSERVATIONS.get(f)) else {
            continue;
        };
        let reviewed = civic::review(&corridor, issue, &OBSERVATIONS)
            .ok_or("an issue could not be reviewed")?;
        let status = match &reviewed.outcome {
            Outcome::Accepted => format!(
                "reviewed: accepted · {} · estimate {}",
                reviewed.change,
                reviewed.estimate.map_or("?".to_string(), money)
            ),
            Outcome::Evidence(why) => format!("evidence requested: {why}"),
        };
        let count = issue.members.len();
        let reports = if count >= civic::MIN_GROUP {
            count.to_string()
        } else {
            format!("fewer than {}", civic::MIN_GROUP)
        };
        let reporters: Vec<&str> = issue
            .members
            .iter()
            .filter_map(|&m| OBSERVATIONS.get(m).map(|o| o.reporter))
            .collect();
        let category = match first.category {
            civic::Category::Accessibility => "Accessibility barrier",
            civic::Category::Maintenance => "Maintenance",
        };
        city.append(
            &format!("city/issue/{}", char::from(b'a'.saturating_add(i as u8))),
            &[
                ("category", category.to_string()),
                ("status", status),
                (
                    "cell",
                    civic::public_cell(&corridor, first.station, first.offset).to_string(),
                ),
                ("reports", reports),
                ("reporter", reporters.join(", ")),
                ("evidence", first.evidence.to_string()),
                ("station", format!("{:.2} m", first.station)),
            ],
        );
    }
    let ana_home = home.issue(Principal::Ana, Grant::new(&HOME_FIELDS, &["home/"]));
    let ana_city = city.issue(Principal::Ana, Grant::new(&CITY_PUBLIC, &["city/request/"]));
    // Fiote: furnishing at home (no camera, no precise position beyond what Ana reads), and at
    // the city only reading what Ana reads; it may not file requests there.
    let fiote_home = home
        .delegate(
            Principal::Ana,
            &["item", "position", "room", "state"],
            &["home/furniture/", "home/draft/"],
        )
        .ok_or("no grant to delegate at home")?;
    let fiote_city = city
        .delegate(
            Principal::Ana,
            &["category", "status", "cell", "reporter"],
            &[],
        )
        .ok_or("no grant to delegate at the city")?;
    Ok(Fixture {
        home,
        city,
        ana_home,
        ana_city,
        fiote_home,
        fiote_city,
    })
}

/// What the workflows did, for the bench and the tests.
#[derive(Debug)]
pub struct Run {
    pub lines: Vec<String>,
    pub outside: Vec<&'static str>,
}

/// Furnishes the place, coordinates the repair and the delivery, then disconnects the city,
/// revokes a grant, delivers a late event and pages the composed list.
pub fn run() -> Result<Run, String> {
    let e = |r: Refusal| r.to_string();
    let mut f = fixture()?;
    let mut out = Vec::new();
    let mut outside: Vec<&'static str> = Vec::new();
    let mut ana_home = Session::open(f.ana_home.clone());
    let mut ana_city = Session::open(f.ana_city.clone());
    let mut fiote_home = Session::open(f.fiote_home.clone());
    let mut fiote_city = Session::open(f.fiote_city.clone());

    // No borrowed credentials: Ana's home credential does not open the city.
    let borrowed = f.city.read(&f.ana_home, 0).err();
    if borrowed != Some(Refusal::Credential) {
        outside.push("the credentials");
    }
    out.push(format!(
        "Two Organs, two sign-ins · Ana's home credential at the city: {}",
        borrowed.map_or("accepted".to_string(), |r| r.to_string())
    ));
    // Delegation never widens: the city did not give Fiote the reporter Ana may not read.
    let widened = f
        .city
        .grant(Principal::Fiote)
        .is_some_and(|g| g.fields.contains("reporter"));
    if widened {
        outside.push("the delegation");
    }

    // Workflow 1: furnish the place. Fiote places a sofa and a table; Ana moves the table.
    let sofa = fiote_home
        .submit(
            &mut f.home,
            mutation(
                "fiote-sofa",
                "home/furniture/sofa",
                &[
                    ("item", "sofa"),
                    ("room", "living"),
                    ("position", "back wall"),
                ],
            ),
        )
        .map_err(e)?;
    fiote_home
        .submit(
            &mut f.home,
            mutation(
                "fiote-table",
                "home/furniture/table",
                &[
                    ("item", "table"),
                    ("room", "living"),
                    ("position", "centre"),
                ],
            ),
        )
        .map_err(e)?;
    let moved = ana_home
        .submit(
            &mut f.home,
            mutation(
                "ana-table",
                "home/furniture/table",
                &[
                    ("item", "table"),
                    ("room", "living"),
                    ("position", "by the window"),
                ],
            ),
        )
        .map_err(e)?;
    if sofa.actor != Principal::Fiote || moved.actor != Principal::Ana {
        outside.push("the furnishing");
    }
    out.push(format!(
        "Furnished the living room · Fiote placed the sofa and the table (receipts {} and {}), Ana \
         moved the table by hand (receipt {}) · routed to the {} Organ",
        sofa.seq,
        sofa.seq.saturating_add(1),
        moved.seq,
        moved.organ.name()
    ));

    // Workflow 2: coordinate the repair and the delivery, through the same path.
    ana_city.sync(&f.city).map_err(e)?;
    let issue = ana_city
        .row("city/issue/a")
        .ok_or("the kerb-ramp issue is not readable")?;
    let private_seen = CITY_PRIVATE.iter().any(|p| issue.fields.contains_key(p));
    if private_seen {
        outside.push("the city's private fields");
    }
    out.push(format!(
        "City issue A · {} · {} · cell {} · reports {} · no reporter, evidence or station",
        issue.fields.get("category").map_or("", String::as_str),
        issue.fields.get("status").map_or("", String::as_str),
        issue.fields.get("cell").map_or("", String::as_str),
        issue.fields.get("reports").map_or("", String::as_str),
    ));
    // Fiote drafts the delivery at home; it may not file the city request.
    fiote_home
        .submit(
            &mut f.home,
            mutation(
                "fiote-delivery",
                "home/draft/delivery",
                &[("item", "sofa delivery"), ("state", "waits for the ramp")],
            ),
        )
        .map_err(e)?;
    let request = mutation(
        "ana-ramp-request",
        "city/request/ramp",
        &[("category", "repair request"), ("status", "for issue A")],
    );
    let fiote_refused = fiote_city.submit(&mut f.city, request.clone()).err();
    if fiote_refused != Some(Refusal::NotPermitted) {
        outside.push("Fiote's city request");
    }
    out.push(format!(
        "Fiote drafted the sofa delivery at home; its city request: {}",
        fiote_refused.map_or("accepted".to_string(), |r| r.to_string())
    ));

    // Disconnect the city: Ana's request stays a draft; home goes on.
    f.city.disconnect();
    let offline = ana_city.submit(&mut f.city, request).err();
    let _ = ana_city.sync(&f.city);
    let home_ok = ana_home
        .submit(
            &mut f.home,
            mutation(
                "ana-lamp",
                "home/furniture/lamp",
                &[
                    ("item", "lamp"),
                    ("room", "living"),
                    ("position", "by the sofa"),
                ],
            ),
        )
        .is_ok();
    ana_home.sync(&f.home).map_err(e)?;
    let (view, _) = page(&[&ana_home, &ana_city], &Cursor::default(), 32);
    if offline != Some(Refusal::Offline(Organ::City))
        || ana_city.drafts.len() != 1
        || !home_ok
        || ana_city.reachable
    {
        outside.push("the disconnection");
    }
    let city_rows = view.rows.iter().filter(|r| r.organ == Organ::City).count();
    out.push(format!(
        "City disconnected · Ana's ramp request kept as a draft, not sent · home still accepts \
         (the lamp) · composed view {} rows, {city_rows} of them the city's as last read, {}",
        view.rows.len(),
        view.badge()
    ));

    // Revoke: home withdraws Fiote's furnishing and its reading of the precise position.
    f.home.revoke(Principal::Fiote, Some("position"), false);
    fiote_home.refresh(&f.home).map_err(e)?;
    let fiote_after = fiote_home.submit(
        &mut f.home,
        mutation("fiote-rug", "home/furniture/rug", &[("item", "rug")]),
    );
    let position_gone = fiote_home
        .row("home/room/living")
        .is_some_and(|r| !r.fields.contains_key("position"));
    let ana_keeps = ana_home
        .row("home/room/living")
        .is_some_and(|r| r.fields.contains_key("position"));
    let receipts_kept = ana_home.receipts.len() == 2 && fiote_home.receipts.len() == 3;
    if fiote_after.is_ok() || !position_gone || !ana_keeps || !receipts_kept {
        outside.push("the revocation");
    }
    out.push(format!(
        "Revoked Fiote at home · its next placement: {} · the precise position gone from its \
         replica, still Ana's · receipts kept: Ana {}, Fiote {}",
        fiote_after
            .err()
            .map_or("accepted".to_string(), |r| r.to_string()),
        ana_home.receipts.len(),
        fiote_home.receipts.len()
    ));

    // Reconnect: the draft is still a draft until Ana sends it; a retry gets the same receipt.
    f.city.reconnect();
    let still_draft = ana_city.drafts.len() == 1 && f.city.receipts() == 0;
    let sent = ana_city
        .send_draft(&mut f.city, "ana-ramp-request")
        .map_err(e)?;
    let again = f
        .city
        .submit(
            &f.ana_city,
            &mutation("ana-ramp-request", "city/request/ramp", &[]),
        )
        .map_err(e)?;
    ana_city.sync(&f.city).map_err(e)?;
    if !still_draft || again != sent || f.city.receipts() != 1 || !ana_city.drafts.is_empty() {
        outside.push("the reconnection");
    }
    out.push(format!(
        "City reconnected · nothing was replayed by itself; Ana sent the draft (receipt {}), a \
         retry got the same receipt",
        sent.seq
    ));

    // A late event inside the window is merged once (D14.3).
    let mut watcher = Session::open(f.ana_city.clone());
    let events = f.city.read(&f.ana_city, 0).map_err(e)?;
    let late = events.get(1).cloned();
    let mut order: Vec<Event> = events.iter().filter(|e| e.seq != 2).cloned().collect();
    if let Some(l) = late {
        order.push(l.clone());
        order.push(l);
    }
    let admits = watcher.deliver(&order);
    let lates = admits.iter().filter(|a| **a == Admit::Late).count();
    let dups = admits.iter().filter(|a| **a == Admit::Duplicate).count();
    if lates != 1 || dups != 1 || watcher.len() != ana_city.len() {
        outside.push("the late event");
    }
    out.push(format!(
        "A late city event inside the window · merged once ({lates} late, {dups} duplicate \
         dropped) · {} sequence numbers remembered, at most {WINDOW}",
        watcher.window.remembered()
    ));

    // The doorway camera (stage 094): pixels for Ana, metadata for Fiote; Ana's viewing revoked,
    // the camera released. No source credential is lent to the feed.
    let (mut feeds, link, _room) =
        lince_av::feed::fixture::feeds().ok_or("the camera fixture was refused")?;
    let (ana_v, fiote_v) = (lince_av::feed::Viewer(1), lince_av::feed::Viewer(2));
    let doorway = lince_av::feed::fixture::DOORWAY;
    let feed_err = |e: lince_av::feed::FeedError| e.to_string();
    feeds
        .grant(doorway, ana_v, lince_av::feed::Access::Pixels)
        .map_err(feed_err)?;
    feeds
        .grant(doorway, fiote_v, lince_av::feed::Access::Metadata)
        .map_err(feed_err)?;
    lince_av::feed::fixture::send_doorway(&link, lince_av::feed::fixture::FULL_HD, 1, 1);
    let t0 = 10_000_000_000;
    feeds.pump(t0);
    let ana_pixels = feeds
        .view(doorway, ana_v, t0)
        .is_ok_and(|v| v.pixels.is_some());
    let fiote_view = feeds.view(doorway, fiote_v, t0).map_err(feed_err)?;
    let fiote_metadata = fiote_view.pixels.is_none() && fiote_view.frame.is_some();
    feeds.revoke(doorway, ana_v).map_err(feed_err)?;
    let released = !feeds.acquiring(doorway) && feeds.pool().held() == 0;
    if !ana_pixels || !fiote_metadata || !released {
        outside.push("the camera feed");
    }
    out.push(format!(
        "Doorway camera · Ana sees pixels, Fiote metadata only ({} × {}) · Ana's viewing revoked: \
         the camera released",
        fiote_view.descriptor.image.advertised[0], fiote_view.descriptor.image.advertised[1]
    ));

    // The composed list paged with one cursor per source, each page with its cut (D14.1, D14.2).
    ana_city.sync(&f.city).map_err(e)?;
    let mut cursor = Cursor::default();
    let mut pages = 0;
    let mut total = 0;
    loop {
        let (v, next) = page(&[&ana_home, &ana_city], &cursor, 3);
        if v.rows.is_empty() {
            break;
        }
        pages += 1;
        total += v.rows.len();
        if v.taken.values().any(|n| *n > 3) || v.vector.len() != 2 {
            outside.push("the paging");
        }
        out.push(format!(
            "Page {pages} · {} · {}",
            v.rows
                .iter()
                .map(|r| r.key.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            v.badge()
        ));
        cursor = next;
    }
    if total != ana_home.len() + ana_city.len() {
        outside.push("the paging");
    }
    Ok(Run {
        lines: out,
        outside,
    })
}

impl Source {
    pub fn disconnect(&mut self) {
        self.connected = false;
    }

    pub fn reconnect(&mut self) {
        self.connected = true;
    }
}

/// "Two sources": the status line and the lines under it.
pub fn bench() -> (String, Vec<String>) {
    match run() {
        Ok(r) if r.outside.is_empty() => (
            format!(
                "{BENCH}: furnished the place and coordinated the repair across two Organs; one \
                 disconnected, a grant revoked, the other source, receipts, private fields and \
                 drafts intact; every view shows its cut"
            ),
            r.lines,
        ),
        Ok(mut r) => {
            r.outside.dedup();
            (
                format!(
                    "{BENCH}: outside the expectation at {}",
                    r.outside.join(", ")
                ),
                r.lines,
            )
        }
        Err(why) => (format!("{BENCH}: {why}"), Vec::new()),
    }
}

#[cfg(test)]
mod tests;
