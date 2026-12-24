use std::collections::{BTreeMap, VecDeque};

use lince_scene::doc::{Document, MAX_DEPTH, Pose, rotate};
use lince_scene::ids::SlotId;
use lince_scene::pid::Pid;

use crate::codec::{Codec, DecodeError, Decoded, Reader, Writer, decode, encode};

pub const HEARTBEAT: u64 = 1_000;
pub const EXPIRY: u64 = 3 * HEARTBEAT;
pub const DELAY: u64 = 150;
pub const MIN_INTERVAL: u64 = 16;
pub const MIN_RELAY: u64 = MIN_INTERVAL / 2;
pub const MAX_DATAGRAM: usize = 64;
pub const STEPS: f64 = 1_000.0;
pub const MAX_PRESENT: usize = super::host::MAX_SESSIONS;
const KEPT: usize = 32;

const FRAME_BIT: u8 = 1;
const SELECTION_BIT: u8 = 1 << 1;
const AVATAR_BIT: u8 = 1 << 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Cursor,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    pub frame: Option<SlotId>,
    pub at: [i32; 3],
    pub shape: Shape,
    pub selection: Option<SlotId>,
}

impl Presence {
    pub fn cursor(frame: Option<SlotId>, metres: [f64; 3]) -> Option<Presence> {
        Some(Presence {
            frame,
            at: fixed(metres)?,
            shape: Shape::Cursor,
            selection: None,
        })
    }

    pub fn selecting(self, selection: Option<SlotId>) -> Presence {
        Presence { selection, ..self }
    }

    pub fn metres(&self) -> [f64; 3] {
        self.at.map(|v| f64::from(v) / STEPS)
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub seq: u16,
    pub presence: Presence,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Datagram {
    Mine(Sample),
    Bye,
    Theirs { handle: u16, sample: Sample },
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

pub fn covered(doc: &Document, p: &Presence) -> bool {
    [p.frame, p.selection]
        .into_iter()
        .flatten()
        .all(|slot| doc.placements.contains_key(&slot))
}

#[derive(Clone, Debug, Default)]
pub struct Publisher {
    seq: u16,
    sent: Option<(u64, Presence)>,
}

impl Publisher {
    pub fn new() -> Publisher {
        Publisher::default()
    }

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

    pub fn bye(&mut self) -> Option<Vec<u8>> {
        self.sent.take().map(|_| encode(&Datagram::Bye))
    }

    pub fn reset(&mut self) {
        self.sent = None;
    }

    pub fn seq(&self) -> u16 {
        self.seq
    }

    pub fn shared(&self) -> Option<Presence> {
        self.sent.map(|(_, p)| p)
    }
}

#[derive(Clone, Copy, Debug)]
struct Present {
    handle: u16,
    heard: u64,
    seq: u16,
}

#[derive(Debug, Default)]
pub struct Relay {
    present: BTreeMap<Pid, Present>,
    next: u16,
    out: Vec<(Pid, Vec<u8>)>,
    relayed: u64,
    dropped: u64,
}

impl Relay {
    pub fn sharing(&self) -> usize {
        self.present.len()
    }

    pub fn handle(&self, session: Pid) -> Option<u16> {
        self.present.get(&session).map(|p| p.handle)
    }

    pub fn counts(&self) -> (u64, u64) {
        (self.relayed, self.dropped)
    }

    pub fn take(&mut self) -> Vec<(Pid, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }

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

    pub(super) fn ended(&mut self, session: Pid, open: &[Pid]) -> bool {
        self.out.retain(|(id, _)| *id != session);
        self.forget(session, open)
    }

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

#[derive(Clone, Debug)]
struct Track {
    heard: u64,
    seq: u16,
    samples: VecDeque<(u64, Presence)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub handle: u16,
    pub frame: Option<SlotId>,
    pub metres: [f64; 3],
    pub shape: Shape,
    pub selection: Option<SlotId>,
}

#[derive(Clone, Debug, Default)]
pub struct Others {
    tracks: BTreeMap<u16, Track>,
    stale: u64,
}

impl Others {
    pub fn new() -> Others {
        Others::default()
    }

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

    pub fn expire(&mut self, now: u64) -> usize {
        let before = self.tracks.len();
        self.tracks
            .retain(|_, t| now.saturating_sub(t.heard) < EXPIRY);
        before - self.tracks.len()
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn stale(&self) -> u64 {
        self.stale
    }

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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewpoint {
    pub frame: Option<SlotId>,
    pub eye: Pose,
}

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
