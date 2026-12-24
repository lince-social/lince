use std::collections::BTreeSet;
use std::fmt;

use lince_scene::doc::{DocOp, Document, Field, Placement, Pose};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_scene::pid::Pid;

use super::codec::{Hash, get_hash, put_hash};
use super::tree::Revision;
use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer};

pub mod cost;
#[cfg(test)]
mod entry_tests;
pub mod host;
pub mod peer;
pub mod presence;
#[cfg(test)]
mod presence_tests;
#[cfg(test)]
mod tests;

pub use cost::{Admission, Basis, Budget, Card, FRAME, Gap, Limit, Value};
pub use host::{Account, Caps, Host, Participant};
pub use peer::{Assessment, Next, Peer, PeerError};
pub use presence::{Datagram, Others, Presence, Publisher, Relay, Sample, Seen, Shape, Viewpoint};

pub const SCHEMA: u32 = 2;
pub const MAX_RANGES: usize = 64;
pub const CELL_METRES: f64 = 1.0;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Principal {
    Identified(Pid),
    Visitor(Pid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    Visitor,
    Viewer,
    Editor,
    Manager,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Visitor => "visitor",
            Role::Viewer => "viewer",
            Role::Editor => "editor",
            Role::Manager => "manager",
        }
    }
}

impl Codec for Role {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Role::Visitor => 1,
            Role::Viewer => 2,
            Role::Editor => 3,
            Role::Manager => 4,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            1 => Ok(Role::Visitor),
            2 => Ok(Role::Viewer),
            3 => Ok(Role::Editor),
            4 => Ok(Role::Manager),
            tag => Err(DecodeError::Tag { what: "role", tag }),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Profile {
    #[default]
    Full,
    Public,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Profile::Full => "full",
            Profile::Public => "public",
        }
    }

    pub fn narrow(self, read: Kinds) -> Kinds {
        match self {
            Profile::Full => read,
            Profile::Public => Kinds(read.0 & Kinds::PUBLIC.0),
        }
    }
}

impl Codec for Profile {
    fn put(&self, w: &mut Writer<'_>) {
        w.u8(match self {
            Profile::Full => 1,
            Profile::Public => 2,
        });
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        match r.u8()? {
            1 => Ok(Profile::Full),
            2 => Ok(Profile::Public),
            tag => Err(DecodeError::Tag {
                what: "profile",
                tag,
            }),
        }
    }
}

fn put_limit(w: &mut Writer<'_>, v: Option<u64>) {
    match v {
        None => w.u8(0),
        Some(v) => {
            w.u8(1);
            w.var(v);
        }
    }
}

fn get_limit(r: &mut Reader<'_>) -> Decoded<Option<u64>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(r.var()?)),
        tag => Err(DecodeError::Tag { what: "limit", tag }),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Terms {
    pub request: Option<Text>,
    pub profile: Profile,
    pub live: bool,
    pub limit: Option<u64>,
}

impl Default for Terms {
    fn default() -> Terms {
        Terms {
            request: None,
            profile: Profile::Full,
            live: true,
            limit: None,
        }
    }
}

fn put_fixed_limit(w: &mut Writer<'_>, v: Option<u64>) {
    match v {
        None => w.u8(0),
        Some(v) => {
            w.u8(1);
            for b in v.to_le_bytes() {
                w.u8(b);
            }
        }
    }
}

fn get_fixed_limit(r: &mut Reader<'_>) -> Decoded<Option<u64>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(u64::from_le_bytes(r.array()?))),
        tag => Err(DecodeError::Tag { what: "limit", tag }),
    }
}

impl Codec for Terms {
    fn put(&self, w: &mut Writer<'_>) {
        w.put(&self.request);
        self.profile.put(w);
        w.bool(self.live);
        put_fixed_limit(w, self.limit);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let request = r.get()?;
        let profile = r.get()?;
        let live = r.bool()?;
        Ok(Terms {
            request,
            profile,
            live,
            limit: get_fixed_limit(r)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub profile: Profile,
    pub to: Revision,
    pub chunks: u64,
    pub chunk_bytes: u64,
    pub missing: Option<Vec<(Hash, u32)>>,
    pub missing_count: u64,
    pub missing_bytes: u64,
    pub largest: u64,
    pub welcome: u64,
    pub ops: bool,
    pub placements: u64,
    pub definitions: u64,
    pub pushes: u64,
    pub push_bytes: u64,
}

fn put_offer(w: &mut Writer<'_>, o: &Offer) {
    o.profile.put(w);
    put_hash(w, &o.to.0);
    w.var(o.chunks);
    w.var(o.chunk_bytes);
    match &o.missing {
        None => w.u8(0),
        Some(list) => {
            w.u8(1);
            w.var(list.len() as u64);
            for (hash, size) in list {
                put_hash(w, hash);
                w.var(u64::from(*size));
            }
        }
    }
    w.var(o.missing_count);
    w.var(o.missing_bytes);
    w.var(o.largest);
    w.var(o.welcome);
    w.bool(o.ops);
    w.var(o.placements);
    w.var(o.definitions);
    w.var(o.pushes);
    w.var(o.push_bytes);
}

fn get_offer(r: &mut Reader<'_>) -> Decoded<Offer> {
    let profile = r.get()?;
    let to = Revision(get_hash(r)?);
    let chunks = r.var()?;
    let chunk_bytes = r.var()?;
    let missing = match r.u8()? {
        0 => None,
        1 => {
            let n = r.count(33)?;
            let mut list = Vec::with_capacity(n);
            for _ in 0..n {
                let hash = get_hash(r)?;
                let size = u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?;
                list.push((hash, size));
            }
            Some(list)
        }
        tag => {
            return Err(DecodeError::Tag {
                what: "manifest",
                tag,
            });
        }
    };
    Ok(Offer {
        profile,
        to,
        chunks,
        chunk_bytes,
        missing,
        missing_count: r.var()?,
        missing_bytes: r.var()?,
        largest: r.var()?,
        welcome: r.var()?,
        ops: r.bool()?,
        placements: r.var()?,
        definitions: r.var()?,
        pushes: r.var()?,
        push_bytes: r.var()?,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub seq: u64,
    pub epoch: u64,
    pub role: Role,
    pub offers: Vec<Offer>,
    pub left: Option<u64>,
}

impl Codec for Description {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.seq);
        w.var(self.epoch);
        self.role.put(w);
        w.var(self.offers.len() as u64);
        for offer in &self.offers {
            put_offer(w, offer);
        }
        put_limit(w, self.left);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let seq = r.var()?;
        let epoch = r.var()?;
        let role = r.get()?;
        let n = r.count(40)?;
        let mut offers = Vec::with_capacity(n);
        for _ in 0..n {
            offers.push(get_offer(r)?);
        }
        Ok(Description {
            seq,
            epoch,
            role,
            offers,
            left: get_limit(r)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Kinds(pub u16);

impl Kinds {
    pub const NONE: Kinds = Kinds(0);
    pub const DEFINITION: Kinds = Kinds(1);
    pub const PLACED: Kinds = Kinds(1 << 1);
    pub const POSE: Kinds = Kinds(1 << 2);
    pub const PARENT: Kinds = Kinds(1 << 3);
    pub const RECORD: Kinds = Kinds(1 << 4);
    pub const OVERRIDE: Kinds = Kinds(1 << 5);
    pub const LINK: Kinds = Kinds(1 << 6);
    pub const BEHAVIOR: Kinds = Kinds(1 << 7);
    pub const UNIT: Kinds = Kinds(1 << 8);
    pub const CALIBRATION: Kinds = Kinds(1 << 9);
    pub const HIDDEN: Kinds = Kinds(1 << 10);
    pub const SUPPORT: Kinds = Kinds(1 << 11);
    pub const INSTALLATION: Kinds = Kinds(1 << 12);
    pub const ALL: Kinds = Kinds(0x1FFF);
    pub const PUBLIC: Kinds = Kinds(0x1FFF & !((1 << 4) | (1 << 6) | (1 << 7) | (1 << 12)));
    pub const EDITABLE: Kinds = Kinds(
        (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | (1 << 10) | (1 << 11),
    );

    pub fn has(self, other: Kinds) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn of(field: &Field) -> Kinds {
        match field {
            Field::Definition(_) => Kinds::DEFINITION,
            Field::Placed(_) => Kinds::PLACED,
            Field::Pose(_) => Kinds::POSE,
            Field::Parent(_) => Kinds::PARENT,
            Field::Record(_) => Kinds::RECORD,
            Field::Override(..) => Kinds::OVERRIDE,
            Field::Link => Kinds::LINK,
            Field::Behavior(..) => Kinds::BEHAVIOR,
            Field::Unit(_) => Kinds::UNIT,
            Field::Calibration => Kinds::CALIBRATION,
            Field::Hidden(..) => Kinds::HIDDEN,
            Field::Support(_) => Kinds::SUPPORT,
            Field::Mount(_) => Kinds::POSE,
            Field::Relations(_) => Kinds::PARENT,
            Field::Shape(_) => Kinds::SUPPORT,
            Field::Wall(_) => Kinds::SUPPORT,
            Field::Mate(_) => Kinds::PARENT,
            Field::Harness(_) => Kinds::SUPPORT,
            Field::Installation(_) | Field::Service(_) => Kinds::INSTALLATION,
            Field::Key(_) => Kinds::RECORD,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub principal: Principal,
    pub role: Role,
    pub schema: u32,
    pub epoch: u64,
    pub read: Kinds,
    pub write: Kinds,
    pub ceiling: Option<BTreeSet<SlotId>>,
}

impl Grant {
    pub fn compile(
        principal: &Principal,
        role: Role,
        epoch: u64,
        ceiling: Option<&BTreeSet<SlotId>>,
    ) -> Grant {
        let (read, write) = match role {
            Role::Visitor => (Kinds::PUBLIC, Kinds::NONE),
            Role::Viewer => (Kinds::ALL, Kinds::NONE),
            Role::Editor => (Kinds::ALL, Kinds::EDITABLE),
            Role::Manager => (Kinds::ALL, Kinds::ALL),
        };
        Grant {
            principal: principal.clone(),
            role,
            schema: SCHEMA,
            epoch,
            read,
            write,
            ceiling: match role {
                Role::Editor => ceiling.cloned(),
                _ => None,
            },
        }
    }

    pub fn reads(&self, field: &Field) -> bool {
        self.read.has(Kinds::of(field))
    }

    pub fn writes(&self, field: &Field) -> bool {
        self.write != Kinds::NONE
            && self.write.has(Kinds::of(field))
            && match &self.ceiling {
                None => true,
                Some(allowed) => field.slot().is_some_and(|s| allowed.contains(&s)),
            }
    }
}

fn strip(placement: &mut Placement, read: Kinds) {
    if !read.has(Kinds::RECORD) {
        placement.record = None;
        placement.key = None;
    }
    if !read.has(Kinds::OVERRIDE) {
        placement.overrides.clear();
    }
    if !read.has(Kinds::BEHAVIOR) {
        placement.behaviors.clear();
    }
    if !read.has(Kinds::INSTALLATION) {
        placement.installation = None;
        placement.service = lince_scene::doc::mount::Service::default();
    }
}

pub fn project(doc: &Document, read: Kinds) -> Document {
    let mut out = doc.clone();
    if !read.has(Kinds::LINK) {
        out.canvas = None;
    }
    if read != Kinds::ALL {
        for placement in out.placements.values_mut() {
            strip(placement, read);
        }
    }
    out
}

pub fn project_op(op: &DocOp, read: Kinds) -> Option<DocOp> {
    let readable = |k: Kinds| read.has(k).then(|| op.clone());
    match op {
        DocOp::Define { .. } | DocOp::Undefine { .. } => readable(Kinds::DEFINITION),
        DocOp::Place { slot, placement } => read.has(Kinds::PLACED).then(|| {
            let mut placement = placement.clone();
            strip(&mut placement, read);
            DocOp::Place {
                slot: *slot,
                placement,
            }
        }),
        DocOp::Remove { slot, was } => read.has(Kinds::PLACED).then(|| {
            let mut was = was.clone();
            strip(&mut was, read);
            DocOp::Remove { slot: *slot, was }
        }),
        DocOp::Move { .. } => readable(Kinds::POSE),
        DocOp::Reparent { .. } => readable(Kinds::PARENT),
        DocOp::Override { .. } => readable(Kinds::OVERRIDE),
        DocOp::Select { .. } => readable(Kinds::BEHAVIOR),
        DocOp::Bind { .. } => readable(Kinds::RECORD),
        DocOp::Link { .. } => readable(Kinds::LINK),
        DocOp::Declare { .. } => readable(Kinds::UNIT),
        DocOp::Calibrate { .. } => readable(Kinds::CALIBRATION),
        DocOp::Hide { .. } => readable(Kinds::HIDDEN),
        DocOp::Support { .. } => readable(Kinds::SUPPORT),
        DocOp::Mount { .. } => readable(Kinds::POSE),
        DocOp::Wall { .. } => readable(Kinds::SUPPORT),
        DocOp::Relate { .. } => readable(Kinds::PARENT),
        DocOp::Shape { .. } => readable(Kinds::SUPPORT),
        DocOp::Mate { .. } => readable(Kinds::PARENT),
        DocOp::Harness { .. } => readable(Kinds::SUPPORT),
        DocOp::Install { .. } | DocOp::Service { .. } => readable(Kinds::INSTALLATION),
        DocOp::Key { .. } => readable(Kinds::RECORD),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interest {
    ranges: Vec<(u64, u64)>,
}

impl Interest {
    pub fn all() -> Interest {
        Interest {
            ranges: vec![(0, u64::MAX)],
        }
    }

    pub fn of(mut ranges: Vec<(u64, u64)>) -> Option<Interest> {
        if ranges.is_empty() || ranges.len() > MAX_RANGES || ranges.iter().any(|(a, b)| a > b) {
            return None;
        }
        ranges.sort_unstable();
        let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
        for (a, b) in ranges {
            match out.last_mut() {
                Some(last) if a <= last.1.saturating_add(1) => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        Some(Interest { ranges: out })
    }

    pub fn cell(cell: u64) -> Interest {
        Interest {
            ranges: vec![(cell, cell)],
        }
    }

    pub fn ranges(&self) -> &[(u64, u64)] {
        &self.ranges
    }

    pub fn contains(&self, cell: u64) -> bool {
        self.ranges.iter().any(|(a, b)| (*a..=*b).contains(&cell))
    }
}

impl Codec for Interest {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.ranges.len() as u64);
        for (a, b) in &self.ranges {
            w.var(*a);
            w.var(*b);
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let n = r.count(2)?;
        let mut ranges = Vec::with_capacity(n);
        for _ in 0..n {
            ranges.push((r.var()?, r.var()?));
        }
        Interest::of(ranges).ok_or(DecodeError::Tag {
            what: "interest",
            tag: 0,
        })
    }
}

const HALF_AXIS: i64 = 1 << 20;

fn spread3(v: u64) -> u64 {
    let mut x = v & 0x1F_FFFF;
    x = (x | (x << 32)) & 0x001F_0000_0000_FFFF;
    x = (x | (x << 16)) & 0x001F_0000_FF00_00FF;
    x = (x | (x << 8)) & 0x100F_00F0_0F00_F00F;
    x = (x | (x << 4)) & 0x10C3_0C30_C30C_30C3;
    x = (x | (x << 2)) & 0x1249_2492_4924_9249;
    x
}

pub fn cell_of(pose: &Pose) -> u64 {
    let m = pose.metres();
    let axis = |v: f64| -> u64 {
        let c = (v / CELL_METRES).floor();
        let c = if c.is_finite() {
            c.clamp(-(HALF_AXIS as f64), (HALF_AXIS - 1) as f64) as i64
        } else {
            0
        };
        (c + HALF_AXIS) as u64
    };
    spread3(axis(m[0])) | (spread3(axis(m[1])) << 1) | (spread3(axis(m[2])) << 2)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub epoch: u64,
    pub viewers: BTreeSet<Pid>,
    pub editors: BTreeSet<Pid>,
    pub managers: BTreeSet<Pid>,
    pub ceiling: Option<BTreeSet<SlotId>>,
    pub visitors: bool,
    pub admitted: BTreeSet<Pid>,
}

impl Policy {
    pub fn role(&self, principal: &Principal) -> Option<Role> {
        match principal {
            Principal::Visitor(v) => {
                (self.visitors && self.admitted.contains(v)).then_some(Role::Visitor)
            }
            Principal::Identified(a) if self.managers.contains(a) => Some(Role::Manager),
            Principal::Identified(a) if self.editors.contains(a) => Some(Role::Editor),
            Principal::Identified(a) if self.viewers.contains(a) => Some(Role::Viewer),
            Principal::Identified(_) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Token(pub Hash);

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(..)")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Malformed,
    Schema,
    Unknown,
    Expired,
    Used,
    NotYours,
    Unnamed,
    VisitorsOff,
    NotAdmitted,
    Revoked,
    Session,
    ReadOnly,
    NotAllowed(Field),
    NotAnnounced,
    Unavailable,
    Full,
    Edit(Text),
    Budget { needed: u64, left: u64 },
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Malformed => f.write_str("the request could not be read"),
            Refused::Schema => f.write_str("this client speaks another version of hosting"),
            Refused::Unknown => f.write_str("no invitation has this token"),
            Refused::Expired => f.write_str("the invitation expired"),
            Refused::Used => f.write_str("the invitation was used already"),
            Refused::NotYours => f.write_str("the invitation is for someone else"),
            Refused::Unnamed => f.write_str("an invitation names the person it is for"),
            Refused::VisitorsOff => f.write_str("this document admits no visitors"),
            Refused::NotAdmitted => f.write_str("the host's policy does not admit you"),
            Refused::Revoked => f.write_str("your access was revoked"),
            Refused::Session => f.write_str("the session is closed"),
            Refused::ReadOnly => f.write_str("a visitor or a viewer cannot change the document"),
            Refused::NotAllowed(field) => write!(f, "the grant does not allow {field:?}"),
            Refused::NotAnnounced => f.write_str("that chunk was not offered to this session"),
            Refused::Unavailable => f.write_str("the host no longer has that revision"),
            Refused::Full => f.write_str("the host has too many sessions or invitations"),
            Refused::Edit(why) => write!(f, "the edit was refused: {why}"),
            Refused::Budget { needed, left } => write!(
                f,
                "the entry needs {needed} bytes of chunks and {left} are allowed"
            ),
        }
    }
}

impl std::error::Error for Refused {}

impl Codec for Refused {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Refused::Malformed => w.u8(1),
            Refused::Schema => w.u8(2),
            Refused::Unknown => w.u8(3),
            Refused::Expired => w.u8(4),
            Refused::Used => w.u8(5),
            Refused::NotYours => w.u8(6),
            Refused::Unnamed => w.u8(7),
            Refused::VisitorsOff => w.u8(8),
            Refused::NotAdmitted => w.u8(9),
            Refused::Revoked => w.u8(10),
            Refused::Session => w.u8(11),
            Refused::ReadOnly => w.u8(12),
            Refused::NotAllowed(field) => {
                w.u8(13);
                field.put(w);
            }
            Refused::NotAnnounced => w.u8(14),
            Refused::Unavailable => w.u8(15),
            Refused::Full => w.u8(16),
            Refused::Edit(why) => {
                w.u8(17);
                w.text(why);
            }
            Refused::Budget { needed, left } => {
                w.u8(18);
                w.var(*needed);
                w.var(*left);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Refused::Malformed,
            2 => Refused::Schema,
            3 => Refused::Unknown,
            4 => Refused::Expired,
            5 => Refused::Used,
            6 => Refused::NotYours,
            7 => Refused::Unnamed,
            8 => Refused::VisitorsOff,
            9 => Refused::NotAdmitted,
            10 => Refused::Revoked,
            11 => Refused::Session,
            12 => Refused::ReadOnly,
            13 => Refused::NotAllowed(r.get()?),
            14 => Refused::NotAnnounced,
            15 => Refused::Unavailable,
            16 => Refused::Full,
            17 => Refused::Edit(r.text()?),
            18 => {
                let needed = r.var()?;
                Refused::Budget {
                    needed,
                    left: r.var()?,
                }
            }
            tag => {
                return Err(DecodeError::Tag {
                    what: "refusal",
                    tag,
                });
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub seq: u64,
    pub to: Revision,
    pub ops: Option<Vec<(u64, Vec<DocOp>)>>,
    pub missing: Vec<Hash>,
}

fn put_hashes(w: &mut Writer<'_>, hashes: &[Hash]) {
    w.var(hashes.len() as u64);
    for h in hashes {
        put_hash(w, h);
    }
}

fn get_hashes(r: &mut Reader<'_>) -> Decoded<Vec<Hash>> {
    let n = r.count(32)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(get_hash(r)?);
    }
    Ok(out)
}

fn put_held(w: &mut Writer<'_>, held: &Option<(u64, Revision)>) {
    match held {
        None => w.u8(0),
        Some((seq, revision)) => {
            w.u8(1);
            w.var(*seq);
            put_hash(w, &revision.0);
        }
    }
}

fn get_held(r: &mut Reader<'_>) -> Decoded<Option<(u64, Revision)>> {
    match r.u8()? {
        0 => Ok(None),
        1 => {
            let seq = r.var()?;
            Ok(Some((seq, Revision(get_hash(r)?))))
        }
        tag => Err(DecodeError::Tag {
            what: "held revision",
            tag,
        }),
    }
}

impl Codec for Update {
    fn put(&self, w: &mut Writer<'_>) {
        w.var(self.seq);
        put_hash(w, &self.to.0);
        match &self.ops {
            None => w.u8(0),
            Some(units) => {
                w.u8(1);
                w.var(units.len() as u64);
                for (seq, ops) in units {
                    w.var(*seq);
                    w.put(ops);
                }
            }
        }
        put_hashes(w, &self.missing);
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let seq = r.var()?;
        let to = Revision(get_hash(r)?);
        let ops = match r.u8()? {
            0 => None,
            1 => {
                let n = r.count(2)?;
                let mut units = Vec::with_capacity(n);
                for _ in 0..n {
                    let at = r.var()?;
                    let unit: Vec<DocOp> = r.get()?;
                    units.push((at, unit));
                }
                Some(units)
            }
            tag => return Err(DecodeError::Tag { what: "ops", tag }),
        };
        Ok(Update {
            seq,
            to,
            ops,
            missing: get_hashes(r)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Join {
        token: Option<Hash>,
        held: Option<(u64, Revision)>,
        interest: Interest,
        schema: u32,
        terms: Terms,
    },
    Preflight {
        token: Option<Hash>,
        held: Option<(u64, Revision)>,
        schema: u32,
    },
    Sync {
        session: Pid,
        held: Option<(u64, Revision)>,
    },
    Fetch { session: Pid, hashes: Vec<Hash> },
    Edit {
        session: Pid,
        request: Text,
        seen: u64,
        ops: Vec<DocOp>,
    },
    Leave { session: Pid },
}

fn put_token(w: &mut Writer<'_>, token: &Option<Hash>) {
    match token {
        None => w.u8(0),
        Some(t) => {
            w.u8(1);
            put_hash(w, t);
        }
    }
}

fn get_token(r: &mut Reader<'_>) -> Decoded<Option<Hash>> {
    match r.u8()? {
        0 => Ok(None),
        1 => Ok(Some(get_hash(r)?)),
        tag => Err(DecodeError::Tag { what: "token", tag }),
    }
}

impl Codec for Ask {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Ask::Join {
                token,
                held,
                interest,
                schema,
                terms,
            } => {
                w.u8(1);
                put_token(w, token);
                put_held(w, held);
                interest.put(w);
                w.var(u64::from(*schema));
                terms.put(w);
            }
            Ask::Preflight {
                token,
                held,
                schema,
            } => {
                w.u8(6);
                put_token(w, token);
                put_held(w, held);
                w.var(u64::from(*schema));
            }
            Ask::Sync { session, held } => {
                w.u8(2);
                w.pid(*session);
                put_held(w, held);
            }
            Ask::Fetch { session, hashes } => {
                w.u8(3);
                w.pid(*session);
                put_hashes(w, hashes);
            }
            Ask::Edit {
                session,
                request,
                seen,
                ops,
            } => {
                w.u8(4);
                w.pid(*session);
                w.text(request);
                w.var(*seen);
                w.put(ops);
            }
            Ask::Leave { session } => {
                w.u8(5);
                w.pid(*session);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => {
                let token = get_token(r)?;
                let held = get_held(r)?;
                let interest = r.get()?;
                let schema = u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?;
                Ask::Join {
                    token,
                    held,
                    interest,
                    schema,
                    terms: r.get()?,
                }
            }
            6 => {
                let token = get_token(r)?;
                let held = get_held(r)?;
                Ask::Preflight {
                    token,
                    held,
                    schema: u32::try_from(r.var()?).map_err(|_| DecodeError::Length)?,
                }
            }
            2 => {
                let session = r.pid()?;
                Ask::Sync {
                    session,
                    held: get_held(r)?,
                }
            }
            3 => {
                let session = r.pid()?;
                Ask::Fetch {
                    session,
                    hashes: get_hashes(r)?,
                }
            }
            4 => {
                let session = r.pid()?;
                let request = r.text()?;
                let seen = r.var()?;
                Ask::Edit {
                    session,
                    request,
                    seen,
                    ops: r.get()?,
                }
            }
            5 => Ask::Leave { session: r.pid()? },
            tag => return Err(DecodeError::Tag { what: "ask", tag }),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Welcome {
        session: Pid,
        role: Role,
        epoch: u64,
        update: Update,
    },
    Update(Update),
    Chunks(Vec<(Hash, Vec<u8>)>),
    Receipt {
        request: Text,
        seq: u64,
        replayed: bool,
    },
    Left,
    Refused(Refused),
    Described(Description),
}

impl Codec for Answer {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Answer::Welcome {
                session,
                role,
                epoch,
                update,
            } => {
                w.u8(1);
                w.pid(*session);
                role.put(w);
                w.var(*epoch);
                update.put(w);
            }
            Answer::Update(update) => {
                w.u8(2);
                update.put(w);
            }
            Answer::Chunks(blobs) => {
                w.u8(3);
                w.var(blobs.len() as u64);
                for (hash, bytes) in blobs {
                    put_hash(w, hash);
                    w.bytes(bytes);
                }
            }
            Answer::Receipt {
                request,
                seq,
                replayed,
            } => {
                w.u8(4);
                w.text(request);
                w.var(*seq);
                w.bool(*replayed);
            }
            Answer::Left => w.u8(5),
            Answer::Refused(why) => {
                w.u8(6);
                why.put(w);
            }
            Answer::Described(description) => {
                w.u8(7);
                description.put(w);
            }
        }
    }
    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => {
                let session = r.pid()?;
                let role = r.get()?;
                let epoch = r.var()?;
                Answer::Welcome {
                    session,
                    role,
                    epoch,
                    update: r.get()?,
                }
            }
            2 => Answer::Update(r.get()?),
            3 => {
                let n = r.count(33)?;
                let mut blobs = Vec::with_capacity(n);
                for _ in 0..n {
                    let hash = get_hash(r)?;
                    blobs.push((hash, r.bytes()?.to_vec()));
                }
                Answer::Chunks(blobs)
            }
            4 => {
                let request = r.text()?;
                let seq = r.var()?;
                Answer::Receipt {
                    request,
                    seq,
                    replayed: r.bool()?,
                }
            }
            5 => Answer::Left,
            6 => Answer::Refused(r.get()?),
            7 => Answer::Described(r.get()?),
            tag => {
                return Err(DecodeError::Tag {
                    what: "answer",
                    tag,
                });
            }
        })
    }
}
