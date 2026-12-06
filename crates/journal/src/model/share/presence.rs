//! Shared presence (stage 015; D03.6, SH.R2, task 03.T05): a participant's opted-in cursor,
//! selection or lightweight avatar, projected through canonical frame identity into every
//! other participant's own view.
//!
//! **What a sample is.** A [`Presence`] names a frame of the hosted document (a placement's
//! [`SlotId`], the same id its frame parents use; `None`: the document's root frame), a
//! position local to that frame in whole millimetres, a [`Shape`] (a cursor, or an avatar with
//! its heading) and, optionally, the placement it selects. It never names a world position: a
//! viewer resolves the frame in its own replica and shows the sample relative to its own eye
//! ([`apparent`], through the nearest frame both share), so every viewer moves its view on its
//! own and a pointer posed in a placement's frame moves with that placement.
//!
//! **How it travels** (SH.R2). Presence is not part of the document and never reaches the
//! store: it rides unreliable datagrams beside the reliable stream of asks and answers
//! ([`Datagram`]), each under [`MAX_DATAGRAM`] bytes. A [`Publisher`] sends on change (at most
//! once every [`MIN_INTERVAL`]) and a heartbeat every [`HEARTBEAT`] while nothing changes. The
//! host's [`Relay`] checks that the sender's session is open and admitted now and that the frame
//! and the selection are placements of the document, gives each sharing session an integer
//! handle scoped to the host's sessions, and fans the sample out to the other sessions. Each
//! sample carries a wrapping sequence number: a datagram older than the newest one heard (a
//! reordered or duplicated one) is dropped, a lost one is simply missing.
//!
//! **How it ends.** A participant that opts out sends [`Datagram::Bye`]; a session that ends
//! (it leaves, its connection is lost, its access is revoked) ends its presence at once; a
//! participant heard from for none of three heartbeats ([`EXPIRY`]) is dropped by the host and
//! by every receiver, so a process that ended without a goodbye leaves no pointer behind for
//! longer than three seconds. Each end reaches the others as [`Datagram::Gone`].
//!
//! **How it is shown.** A receiver ([`Others`]) keeps the last few samples of each handle with
//! the time they arrived and shows each participant [`DELAY`] in the past, interpolating between
//! the two samples around that moment: a lost datagram only widens the span between two
//! samples, so motion stays continuous.

use std::collections::{BTreeMap, VecDeque};

use lince_scene::doc::{Document, MAX_DEPTH, Pose, rotate};
use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;

use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer, decode, encode};

/// A sharing participant sends at least this often while nothing changes, in milliseconds.
pub const HEARTBEAT: u64 = 1_000;
/// A participant not heard from for three heartbeats is gone.
pub const EXPIRY: u64 = 3 * HEARTBEAT;
/// How far in the past a receiver shows the others, to interpolate between two samples.
pub const DELAY: u64 = 150;
/// The shortest interval between two samples a publisher sends: 60 a second at most.
pub const MIN_INTERVAL: u64 = 16;
/// The shortest interval between two samples of one session the host relays; faster ones are
/// dropped.
pub const MIN_RELAY: u64 = MIN_INTERVAL / 2;
/// Every presence datagram is shorter than this.
pub const MAX_DATAGRAM: usize = 64;
/// Fixed-point steps of a position per metre: whole millimetres.
pub const STEPS: f64 = 1_000.0;
/// Participants sharing at once, as the host relays them and a receiver keeps them.
pub const MAX_PRESENT: usize = super::host::MAX_SESSIONS;
/// Samples a receiver keeps of each participant.
const KEPT: usize = 32;

const FRAME_BIT: u8 = 1;
const SELECTION_BIT: u8 = 1 << 1;
const AVATAR_BIT: u8 = 1 << 2;

/// What a participant shows of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Cursor,
    /// A lightweight avatar facing `heading`, a turn about the frame's Z in 1/65,536 of a turn.
    /// It is a picture: it has no body and collides with nothing.
    Avatar {
        heading: u16,
    },
}

impl Shape {
    pub fn name(self) -> &'static str {
        match self {
            Shape::Cursor => "pointer",
            Shape::Avatar { .. } => "avatar",
        }
    }
}

/// One participant's presence: where in which frame, as what, selecting what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    /// The placement whose frame `at` is in; `None`: the document's root frame.
    pub frame: Option<SlotId>,
    /// Millimetres from the frame's origin, along its axes.
    pub at: [i32; 3],
    pub shape: Shape,
    /// The placement it selects.
    pub selection: Option<SlotId>,
}

impl Presence {
    /// A cursor at `metres` in `frame`; `None` when a coordinate is not finite or lies farther
    /// than about two thousand kilometres from the frame's origin.
    pub fn cursor(frame: Option<SlotId>, metres: [f64; 3]) -> Option<Presence> {
        Some(Presence {
            frame,
            at: fixed(metres)?,
            shape: Shape::Cursor,
            selection: None,
        })
    }

    /// The same presence selecting `selection`.
    pub fn selecting(self, selection: Option<SlotId>) -> Presence {
        Presence { selection, ..self }
    }

    /// Its position in metres from its frame's origin.
    pub fn metres(&self) -> [f64; 3] {
        self.at.map(|v| f64::from(v) / STEPS)
    }
}

/// `metres` as whole millimetres; `None` when one is not finite or out of range.
pub fn fixed(metres: [f64; 3]) -> Option<[i32; 3]> {
    let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
    let mut out = [0i32; 3];
    for (slot, m) in out.iter_mut().zip(metres) {
        let v = (m * STEPS).round();
        if !v.is_finite() || !range.contains(&v) {
            return None;
        }
        *slot = v as i32;
    }
    Some(out)
}

/// A presence with its sender's sequence number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Wrapping: a sample is newer than another when it is less than half the range ahead.
    pub seq: u16,
    pub presence: Presence,
}

/// Whether sequence number `a` comes after `b`, on the wrapping 16-bit sequence.
pub fn newer(a: u16, b: u16) -> bool {
    let ahead = a.wrapping_sub(b);
    ahead != 0 && ahead < 0x8000
}

impl Codec for Sample {
    fn put(&self, w: &mut Writer<'_>) {
        let p = &self.presence;
        w.buf.extend_from_slice(&self.seq.to_le_bytes());
        let mut flags = 0;
        if p.frame.is_some() {
            flags |= FRAME_BIT;
        }
        if p.selection.is_some() {
            flags |= SELECTION_BIT;
        }
        if matches!(p.shape, Shape::Avatar { .. }) {
            flags |= AVATAR_BIT;
        }
        w.u8(flags);
        if let Some(frame) = p.frame {
            w.pid(frame.0);
        }
        for v in p.at {
            w.ivar(i64::from(v));
        }
        if let Shape::Avatar { heading } = p.shape {
            w.buf.extend_from_slice(&heading.to_le_bytes());
        }
        if let Some(selection) = p.selection {
            w.pid(selection.0);
        }
    }

    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        let seq = u16::from_le_bytes(r.array()?);
        let flags = r.u8()?;
        if flags & !(FRAME_BIT | SELECTION_BIT | AVATAR_BIT) != 0 {
            return Err(DecodeError::Tag {
                what: "presence flags",
                tag: flags,
            });
        }
        let frame = if flags & FRAME_BIT != 0 {
            Some(SlotId(r.pid()?))
        } else {
            None
        };
        let mut at = [0i32; 3];
        for v in &mut at {
            *v = i32::try_from(r.ivar()?).map_err(|_| DecodeError::Length)?;
        }
        let shape = if flags & AVATAR_BIT != 0 {
            Shape::Avatar {
                heading: u16::from_le_bytes(r.array()?),
            }
        } else {
            Shape::Cursor
        };
        let selection = if flags & SELECTION_BIT != 0 {
            Some(SlotId(r.pid()?))
        } else {
            None
        };
        Ok(Sample {
            seq,
            presence: Presence {
                frame,
                at,
                shape,
                selection,
            },
        })
    }
}

/// What travels as an unreliable datagram beside the reliable stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Datagram {
    /// A participant's own presence, to the host, on its session's connection.
    Mine(Sample),
    /// A participant ends its presence (it opted out), to the host.
    Bye,
    /// Another participant's presence, from the host: its handle among the host's sessions.
    Theirs { handle: u16, sample: Sample },
    /// Another participant's presence ended, from the host.
    Gone { handle: u16 },
}

fn get_handle(r: &mut Reader<'_>) -> Decoded<u16> {
    u16::try_from(r.var()?).map_err(|_| DecodeError::Length)
}

impl Codec for Datagram {
    fn put(&self, w: &mut Writer<'_>) {
        match self {
            Datagram::Mine(sample) => {
                w.u8(1);
                sample.put(w);
            }
            Datagram::Bye => w.u8(2),
            Datagram::Theirs { handle, sample } => {
                w.u8(3);
                w.var(u64::from(*handle));
                sample.put(w);
            }
            Datagram::Gone { handle } => {
                w.u8(4);
                w.var(u64::from(*handle));
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Decoded<Self> {
        Ok(match r.u8()? {
            1 => Datagram::Mine(r.get()?),
            2 => Datagram::Bye,
            3 => {
                let handle = get_handle(r)?;
                Datagram::Theirs {
                    handle,
                    sample: r.get()?,
                }
            }
            4 => Datagram::Gone {
                handle: get_handle(r)?,
            },
            tag => {
                return Err(DecodeError::Tag {
                    what: "presence datagram",
                    tag,
                });
            }
        })
    }
}

/// Whether the frame and the selection of `p` are placements of `doc`.
pub fn covered(doc: &Document, p: &Presence) -> bool {
    [p.frame, p.selection]
        .into_iter()
        .flatten()
        .all(|slot| doc.placements.contains_key(&slot))
}

/// A participant's own side: what it last sent, and when.
#[derive(Clone, Debug, Default)]
pub struct Publisher {
    seq: u16,
    sent: Option<(u64, Presence)>,
}

impl Publisher {
    pub fn new() -> Publisher {
        Publisher::default()
    }

    /// The datagram to send at `now` for `presence`, called as often as the caller likes (once
    /// a frame): when it changed and [`MIN_INTERVAL`] has passed since the last sample, or when
    /// [`HEARTBEAT`] has passed; otherwise nothing.
    pub fn publish(&mut self, presence: Presence, now: u64) -> Option<Vec<u8>> {
        let due = match &self.sent {
            None => true,
            Some((at, last)) => {
                let since = now.saturating_sub(*at);
                (*last != presence && since >= MIN_INTERVAL) || since >= HEARTBEAT
            }
        };
        if !due {
            return None;
        }
        self.seq = self.seq.wrapping_add(1);
        self.sent = Some((now, presence));
        Some(encode(&Datagram::Mine(Sample {
            seq: self.seq,
            presence,
        })))
    }

    /// Opting out: the goodbye to send, when something was shared.
    pub fn bye(&mut self) -> Option<Vec<u8>> {
        self.sent.take().map(|_| encode(&Datagram::Bye))
    }

    /// The session ended: nothing is shared any more, and nothing is said.
    pub fn reset(&mut self) {
        self.sent = None;
    }

    /// The sequence number of the last sample.
    pub fn seq(&self) -> u16 {
        self.seq
    }

    /// What was last shared, while sharing.
    pub fn shared(&self) -> Option<Presence> {
        self.sent.map(|(_, p)| p)
    }
}

/// A sharing session, as the host's relay keeps it.
#[derive(Clone, Copy, Debug)]
struct Present {
    handle: u16,
    /// When it was last heard from.
    heard: u64,
    seq: u16,
}

/// The host's side: who shares a presence, and the datagrams to send.
#[derive(Debug, Default)]
pub struct Relay {
    present: BTreeMap<Pid, Present>,
    /// The last handle given.
    next: u16,
    /// Datagrams waiting for the transport, each with the session it is for.
    out: Vec<(Pid, Vec<u8>)>,
    relayed: u64,
    dropped: u64,
}

impl Relay {
    /// Sessions sharing a presence now.
    pub fn sharing(&self) -> usize {
        self.present.len()
    }

    /// The handle of `session`'s presence, while it shares one.
    pub fn handle(&self, session: Pid) -> Option<u16> {
        self.present.get(&session).map(|p| p.handle)
    }

    /// Samples relayed (once per receiver) and datagrams dropped (stale, too fast, outside
    /// the document, or from no admitted session).
    pub fn counts(&self) -> (u64, u64) {
        (self.relayed, self.dropped)
    }

    /// The datagrams to send, each with the session it is for, oldest first.
    pub fn take(&mut self) -> Vec<(Pid, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }

    /// A datagram that was not taken.
    pub(super) fn drop_one(&mut self) {
        self.dropped = self.dropped.saturating_add(1);
    }

    fn fresh_handle(&mut self) -> u16 {
        loop {
            self.next = self.next.wrapping_add(1);
            if self.next != 0 && self.present.values().all(|p| p.handle != self.next) {
                return self.next;
            }
        }
    }

    /// Hears `datagram` from `session`, whose transport authenticated it, at `now`; `to` are
    /// the other open sessions. Whether it was taken.
    pub(super) fn hear(
        &mut self,
        session: Pid,
        datagram: Datagram,
        doc: &Document,
        to: &[Pid],
        now: u64,
    ) -> bool {
        match datagram {
            Datagram::Mine(sample) => {
                if !covered(doc, &sample.presence) {
                    self.drop_one();
                    return false;
                }
                let handle = match self.present.get_mut(&session) {
                    Some(p) => {
                        if !newer(sample.seq, p.seq) || now.saturating_sub(p.heard) < MIN_RELAY {
                            self.dropped = self.dropped.saturating_add(1);
                            return false;
                        }
                        p.seq = sample.seq;
                        p.heard = now;
                        p.handle
                    }
                    None => {
                        if self.present.len() >= MAX_PRESENT {
                            self.drop_one();
                            return false;
                        }
                        let handle = self.fresh_handle();
                        self.present.insert(
                            session,
                            Present {
                                handle,
                                heard: now,
                                seq: sample.seq,
                            },
                        );
                        handle
                    }
                };
                let bytes = encode(&Datagram::Theirs { handle, sample });
                for id in to {
                    self.out.push((*id, bytes.clone()));
                }
                self.relayed = self
                    .relayed
                    .saturating_add(u64::try_from(to.len()).unwrap_or(u64::MAX));
                true
            }
            Datagram::Bye => self.forget(session, to),
            Datagram::Theirs { .. } | Datagram::Gone { .. } => {
                self.drop_one();
                false
            }
        }
    }

    /// The session `session` ended: what was waiting for it is dropped, and its presence ends.
    pub(super) fn ended(&mut self, session: Pid, open: &[Pid]) -> bool {
        self.out.retain(|(id, _)| *id != session);
        self.forget(session, open)
    }

    /// `session`'s presence ends, if it had one: the others in `to` hear that it is gone.
    /// Whether it had one.
    pub(super) fn forget(&mut self, session: Pid, to: &[Pid]) -> bool {
        let Some(p) = self.present.remove(&session) else {
            return false;
        };
        let bytes = encode(&Datagram::Gone { handle: p.handle });
        for id in to.iter().filter(|id| **id != session) {
            self.out.push((*id, bytes.clone()));
        }
        true
    }

    /// The presences heard from for none of [`EXPIRY`] at `now` end; `open` are the open
    /// sessions. How many ended.
    pub(super) fn expire(&mut self, now: u64, open: &[Pid]) -> usize {
        let late: Vec<Pid> = self
            .present
            .iter()
            .filter(|(_, p)| now.saturating_sub(p.heard) >= EXPIRY)
            .map(|(id, _)| *id)
            .collect();
        for id in &late {
            self.forget(*id, open);
        }
        late.len()
    }
}

/// Another participant, as a receiver keeps it.
#[derive(Clone, Debug)]
struct Track {
    heard: u64,
    seq: u16,
    /// Samples with the time each arrived, oldest first.
    samples: VecDeque<(u64, Presence)>,
}

/// Another participant's presence, as a receiver shows it at one moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub handle: u16,
    pub frame: Option<SlotId>,
    /// Metres from the frame's origin, interpolated.
    pub metres: [f64; 3],
    pub shape: Shape,
    pub selection: Option<SlotId>,
}

/// A receiver's side: the other participants' presences.
#[derive(Clone, Debug, Default)]
pub struct Others {
    tracks: BTreeMap<u16, Track>,
    stale: u64,
}

impl Others {
    pub fn new() -> Others {
        Others::default()
    }

    /// Takes a datagram from the host at `now`. Whether it changed what is kept: a sample
    /// older than the newest one of its participant is dropped.
    pub fn receive(&mut self, bytes: &[u8], now: u64) -> bool {
        match decode::<Datagram>(bytes) {
            Ok(Datagram::Theirs { handle, sample }) => {
                if let Some(t) = self.tracks.get_mut(&handle) {
                    if !newer(sample.seq, t.seq) {
                        self.stale = self.stale.saturating_add(1);
                        return false;
                    }
                    t.seq = sample.seq;
                    t.heard = now;
                    t.samples.push_back((now, sample.presence));
                    while t.samples.len() > KEPT {
                        t.samples.pop_front();
                    }
                    return true;
                }
                if self.tracks.len() >= MAX_PRESENT {
                    return false;
                }
                self.tracks.insert(
                    handle,
                    Track {
                        heard: now,
                        seq: sample.seq,
                        samples: VecDeque::from([(now, sample.presence)]),
                    },
                );
                true
            }
            Ok(Datagram::Gone { handle }) => self.tracks.remove(&handle).is_some(),
            _ => false,
        }
    }

    /// The participants heard from for none of [`EXPIRY`] at `now` are gone. How many.
    pub fn expire(&mut self, now: u64) -> usize {
        let before = self.tracks.len();
        self.tracks
            .retain(|_, t| now.saturating_sub(t.heard) < EXPIRY);
        before - self.tracks.len()
    }

    /// Forgets everyone: this participant's own session ended.
    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Samples dropped as older than one already heard.
    pub fn stale(&self) -> u64 {
        self.stale
    }

    /// Every other participant as shown at `now`: [`DELAY`] in the past, between the two
    /// samples around that moment, or the nearest one.
    pub fn seen(&self, now: u64) -> Vec<Seen> {
        let t = now.saturating_sub(DELAY);
        self.tracks
            .iter()
            .filter_map(|(handle, track)| {
                let (p, metres) = interpolate(&track.samples, t)?;
                Some(Seen {
                    handle: *handle,
                    frame: p.frame,
                    metres,
                    shape: p.shape,
                    selection: p.selection,
                })
            })
            .collect()
    }
}

/// The presence of `samples` at time `t`, with its interpolated position.
fn interpolate(samples: &VecDeque<(u64, Presence)>, t: u64) -> Option<(Presence, [f64; 3])> {
    let (_, first) = samples.front()?;
    let Some(i) = samples.iter().rposition(|(arrived, _)| *arrived <= t) else {
        return Some((*first, first.metres()));
    };
    let (a_at, a) = samples[i];
    let Some(&(b_at, b)) = samples.get(i + 1) else {
        return Some((a, a.metres()));
    };
    let span = b_at.saturating_sub(a_at);
    if a.frame != b.frame || span == 0 {
        return Some((a, a.metres()));
    }
    let f = t.saturating_sub(a_at) as f64 / span as f64;
    let (ma, mb) = (a.metres(), b.metres());
    Some((a, [0, 1, 2].map(|k| ma[k] + (mb[k] - ma[k]) * f)))
}

/// Where a viewer looks from: a frame of the document and its eye's pose in that frame. It is
/// the viewer's own: it is never sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewpoint {
    pub frame: Option<SlotId>,
    pub eye: Pose,
}

/// The placements from the root down to `frame`, root first; `None` when one is missing or
/// they nest deeper than the document allows.
fn chain(doc: &Document, frame: Option<SlotId>) -> Option<Vec<SlotId>> {
    let mut out = Vec::new();
    let mut at = frame;
    while let Some(slot) = at {
        if out.len() > MAX_DEPTH {
            return None;
        }
        out.push(slot);
        at = doc.placements.get(&slot)?.parent;
    }
    out.reverse();
    Some(out)
}

/// Where `metres` in `frame` appears from `view`: metres along the eye's own axes. The two
/// are related through the nearest frame they share, never by subtracting positions far from
/// it. `None` when a frame is not a placement of `doc`.
pub fn apparent(
    doc: &Document,
    frame: Option<SlotId>,
    metres: [f64; 3],
    view: &Viewpoint,
) -> Option<[f64; 3]> {
    let there = chain(doc, frame)?;
    let here = chain(doc, view.frame)?;
    let common = there.iter().zip(&here).take_while(|(a, b)| a == b).count();
    let mut point = metres;
    for slot in there[common..].iter().rev() {
        point = doc.placements.get(slot)?.pose.apply(point);
    }
    let mut eye = Pose::IDENTITY;
    for slot in &here[common..] {
        eye = eye.compose(&doc.placements.get(slot)?.pose);
    }
    let eye = eye.compose(&view.eye);
    let origin = eye.metres();
    let d = [0, 1, 2].map(|k| point[k] - origin[k]);
    let q = eye.rotation;
    let turned = rotate([-q[0], -q[1], -q[2], q[3]], d);
    Some(turned.map(|v| v / eye.scale))
}
