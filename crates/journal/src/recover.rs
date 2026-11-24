//! Recovery: the newest readable snapshot, then the journal entries after it (`02f` §15).

use std::io;

use crate::codec::Entry;
use crate::frame::{self, Frames, Step};
use lince_scene::model::Scene;
use lince_scene::op::SceneOp;
use crate::snapshot;
use crate::storage::{Listing, Storage};

/// What recovery found and rebuilt.
#[derive(Debug)]
pub struct Recovered {
    pub scene: Scene,
    /// The sequence number the next entry must take: above every entry found in any file, so a
    /// number is never used twice even when entries of an interrupted batch were discarded.
    pub next_seq: u64,
    /// The snapshot recovery started from, if any.
    pub snapshot_seq: Option<u64>,
    /// Entries applied after the snapshot.
    pub replayed: u64,
    /// Something was lost or damaged and the user should be told, in words. Empty after an
    /// ordinary crash: an interrupted last write is expected and is not a notice.
    pub notices: Vec<String>,
    /// The last write was cut short by a crash; entries of an unfinished batch were dropped.
    pub torn_tail: bool,
    /// Entries of unfinished batches that were dropped.
    pub dropped_entries: u64,
    /// The files as found, minus snapshots that could not be read.
    pub listing: Listing,
    /// Snapshots that could not be read.
    pub unreadable_snapshots: Vec<u64>,
}

/// Rebuilds the saved scene from `storage`.
pub fn recover(storage: &dyn Storage) -> io::Result<Recovered> {
    let mut listing = storage.list()?;
    let mut notices = Vec::new();
    let mut unreadable = Vec::new();
    let mut complete = None;
    let mut partial = None;
    for &seq in listing.snapshots.iter().rev() {
        let loaded = match storage.read_snapshot(seq) {
            Ok(bytes) => snapshot::decode(&bytes),
            Err(e) => {
                notices.push(format!("snapshot {seq} could not be read: {e}"));
                None
            }
        };
        match loaded {
            Some(l) if l.complete && l.seq == seq => {
                complete = Some(l);
                break;
            }
            Some(l) if l.seq == seq => {
                notices.push(format!("snapshot {seq} is incomplete"));
                partial.get_or_insert(l);
            }
            _ => {
                notices.push(format!("snapshot {seq} is unreadable"));
                unreadable.push(seq);
            }
        }
    }
    let base = complete.or(partial);
    let (mut scene, snapshot_seq) = match base {
        Some(l) => {
            notices.extend(l.notices);
            (l.scene, Some(l.seq))
        }
        None => (Scene::new(), None),
    };
    listing.snapshots.retain(|s| !unreadable.contains(s));

    let after = snapshot_seq.unwrap_or(0);
    let mut next_seq = after + 1;
    let mut expected = after + 1;
    let mut replayed = 0;
    let mut dropped = 0;
    let mut torn_tail = false;
    let mut pending: Vec<(u64, Result<SceneOp, crate::codec::DecodeError>)> = Vec::new();

    for &base in &listing.segments {
        let bytes = match storage.read_segment(base) {
            Ok(bytes) => bytes,
            Err(e) => {
                notices.push(format!("journal segment {base} could not be read: {e}"));
                continue;
            }
        };
        // A batch never spans segments: one left open by the previous segment was cut by a crash.
        dropped += pending.len() as u64;
        pending.clear();
        let header_base = match frame::read_segment_header(&bytes) {
            Some(header_base) => header_base,
            // A durable entry is always a whole frame. With none after the header, the crash
            // came before the segment's first sync and nothing durable was in it.
            None if !Frames::new(&bytes, frame::SEGMENT_HEADER).any(|s| matches!(s, Step::Frame { .. })) => {
                torn_tail = true;
                continue;
            }
            None => {
                notices.push(format!("the header of journal segment {base} is damaged; its entries were read anyway"));
                base
            }
        };
        if header_base != base {
            notices.push(format!("journal segment {base} names itself {header_base}"));
        }
        if header_base > expected {
            // Every entry that was whole when this segment began moved `expected` past it, kept or
            // dropped; so numbers below this base that were not seen were lost since.
            notices.push(format!("entries {expected}–{} are missing", header_base - 1));
            expected = header_base;
        }
        next_seq = next_seq.max(header_base);
        for step in Frames::new(&bytes, frame::SEGMENT_HEADER) {
            match step {
                Step::Frame { payload, .. } => {
                    let Ok((seq, _time, _group, end, op)) = Entry::decode_parts(payload) else {
                        notices.push(format!("an entry of journal segment {base} could not be read"));
                        continue;
                    };
                    next_seq = next_seq.max(seq + 1);
                    if seq <= after {
                        continue;
                    }
                    if seq < expected {
                        notices.push(format!("entry {seq} appears twice; the later copy was ignored"));
                        continue;
                    }
                    if seq > expected {
                        notices.push(format!("entries {expected}–{} are missing", seq - 1));
                        if !pending.is_empty() {
                            notices.push(format!("an action of {} entries before entry {seq} was incomplete and dropped", pending.len()));
                            dropped += pending.len() as u64;
                            pending.clear();
                        }
                    }
                    expected = seq + 1;
                    pending.push((seq, op));
                    if end {
                        for (seq, op) in pending.drain(..) {
                            match op {
                                Ok(op) => match scene.apply(&op) {
                                    Ok(_) => replayed += 1,
                                    Err(e) => notices.push(format!("entry {seq} could not be applied: {e}")),
                                },
                                Err(e) => notices.push(format!("entry {seq} was skipped: {e}")),
                            }
                        }
                    }
                }
                Step::Skipped { from, to } => {
                    notices.push(format!("bytes {from}–{to} of journal segment {base} were damaged and skipped"));
                }
                Step::Torn { .. } => {
                    torn_tail = true;
                }
            }
        }
    }
    if !pending.is_empty() {
        torn_tail = true;
        dropped += pending.len() as u64;
    }
    Ok(Recovered {
        scene,
        next_seq,
        snapshot_seq,
        replayed,
        notices,
        torn_tail,
        dropped_entries: dropped,
        listing,
        unreadable_snapshots: unreadable,
    })
}
