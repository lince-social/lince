pub(crate) mod cells;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use super::civic::{self, OBSERVATIONS, Outcome};
use super::quantity::money;
use crate::driver::corridor::{Corridor, INITIAL};

pub const BENCH: &str = "Two sources";
pub const WINDOW: u64 = 8;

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

    pub fn of(key: &str) -> Option<Organ> {
        match key.split('/').next() {
            Some("home") => Some(Organ::Home),
            Some("city") => Some(Organ::City),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Principal {
    Ana,
    Fiote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub organ: Organ,
    pub principal: Principal,
    token: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub fields: BTreeSet<&'static str>,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub organ: Organ,
    pub seq: u64,
    pub key: String,
    pub fields: BTreeMap<&'static str, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mutation {
    pub request: String,
    pub key: String,
    pub fields: BTreeMap<&'static str, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub organ: Organ,
    pub request: String,
    pub seq: u64,
    pub actor: Principal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Offline(Organ),
    Credential,
    NotPermitted,
    NoOrgan,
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
            next_token: match organ {
                Organ::Home => 1_000,
                Organ::City => 9_000,
            },
            connected: true,
        }
    }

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

    pub fn receipts(&self) -> usize {
        self.receipts.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    New,
    Late,
    Duplicate,
    Stale,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    pub high: u64,
    pub contiguous: u64,
    seen: BTreeSet<u64>,
    pub late: u64,
    pub duplicates: u64,
    pub stale: u64,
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

    pub fn remembered(&self) -> usize {
        self.seen.len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub organ: Organ,
    pub key: String,
    pub fields: BTreeMap<&'static str, String>,
    pub seq: u64,
}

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

    pub fn deliver(&mut self, events: &[Event]) -> Vec<Admit> {
        events
            .iter()
            .map(|e| {
                let a = self.window.admit(e.seq);
                if matches!(a, Admit::New | Admit::Late) {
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

    pub fn refresh(&mut self, source: &Source) -> Result<usize, Refusal> {
        let events = source.read(&self.credential, 0)?;
        self.rows.clear();
        self.window = Window::default();
        let n = events.len();
        self.deliver(&events);
        Ok(n)
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    pub high: u64,
    pub contiguous: u64,
    pub reachable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub rows: Vec<Row>,
    pub vector: BTreeMap<Organ, Cut>,
    pub taken: BTreeMap<Organ, usize>,
}

impl View {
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub at: BTreeMap<Organ, String>,
}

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

#[derive(Debug)]
pub struct Fixture {
    pub home: Source,
    pub city: Source,
    pub ana_home: Credential,
    pub ana_city: Credential,
    pub fiote_home: Credential,
    pub fiote_city: Credential,
}

pub const HOME_FIELDS: [&str; 5] = ["item", "position", "room", "camera", "state"];
pub const CITY_PUBLIC: [&str; 4] = ["category", "status", "cell", "reports"];
pub const CITY_PRIVATE: [&str; 3] = ["reporter", "evidence", "station"];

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

#[derive(Debug)]
pub struct Run {
    pub lines: Vec<String>,
    pub outside: Vec<&'static str>,
}

pub fn run() -> Result<Run, String> {
    let e = |r: Refusal| r.to_string();
    let mut f = fixture()?;
    let mut out = Vec::new();
    let mut outside: Vec<&'static str> = Vec::new();
    let mut ana_home = Session::open(f.ana_home.clone());
    let mut ana_city = Session::open(f.ana_city.clone());
    let mut fiote_home = Session::open(f.fiote_home.clone());
    let mut fiote_city = Session::open(f.fiote_city.clone());

    let borrowed = f.city.read(&f.ana_home, 0).err();
    if borrowed != Some(Refusal::Credential) {
        outside.push("the credentials");
    }
    out.push(format!(
        "Two Organs, two sign-ins · Ana's home credential at the city: {}",
        borrowed.map_or("accepted".to_string(), |r| r.to_string())
    ));
    let widened = f
        .city
        .grant(Principal::Fiote)
        .is_some_and(|g| g.fields.contains("reporter"));
    if widened {
        outside.push("the delegation");
    }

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
