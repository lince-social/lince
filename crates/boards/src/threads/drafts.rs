//! Drafts (T30, T84, T85): each thread's unsent text, its mentions and its attached items, kept
//! outside every item — switching threads, or a thread section released and built again, finds
//! them — and saved by the Program beside the workspace, so a restart restores them. Sending
//! clears a thread's draft. The design's "local draft" of the composer (`05aa` A).

use super::mentions::Link;
use super::parts::Part;
use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::world::World;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::Arc;

/// Drafts kept at most (T85).
pub const MAX_DRAFTS: usize = 128;
/// Bytes of a draft's text (T85).
pub const MAX_TEXT: usize = 64 * 1024;
pub const TOO_MANY: &str =
    "128 message drafts are already saved. Send or clear a draft before saving more.";
pub const TOO_LONG: &str = "Draft text exceeds 64 KiB.";
pub const SAVED_TOO_LONG: &str = "Saved draft text exceeds its size limit.";
pub const SAVED_TOO_BIG: &str = "Saved draft exceeds its size limit.";

/// One thread's unsent message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: Arc<str>,
    pub links: Vec<Link>,
    pub parts: Vec<Part>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.parts.is_empty()
    }
}

/// A draft as the Program saves it: plain data, its attached items as the JSON they are sent as.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedDraft {
    pub thread: RecordId,
    pub text: Arc<str>,
    /// Each mention's byte range in the text and its Record.
    pub mentions: Vec<(u32, u32, RecordId)>,
    /// The attached items, each the backend's `MessagePart` JSON.
    pub parts: Vec<String>,
}

/// Every thread's draft, kept outside every item.
pub struct Drafts {
    map: RefCell<FxHashMap<RecordId, Draft>>,
    /// Moves on every change: the Program saves the drafts when it moves.
    pub revision: Signal<u64>,
}

impl Drafts {
    pub fn new(w: &mut World, scope: ScopeId) -> Drafts {
        Drafts {
            map: RefCell::new(FxHashMap::default()),
            revision: w.within(scope, |w| w.signal(0)),
        }
    }

    /// The draft of `thread` (empty when there is none).
    pub fn get(&self, thread: RecordId) -> Draft {
        self.map.borrow().get(&thread).cloned().unwrap_or_default()
    }

    /// Keeps `draft` as the draft of `thread`; an empty one is forgotten. Refused past 128 drafts
    /// or with more than 64 KiB of text: the composer keeps the text, unsaved, and says why.
    pub fn put(&self, w: &mut World, thread: RecordId, draft: Draft) -> Result<(), &'static str> {
        {
            let mut map = self.map.borrow_mut();
            if draft.is_empty() {
                if map.remove(&thread).is_none() {
                    return Ok(());
                }
            } else {
                if draft.text.len() > MAX_TEXT {
                    return Err(TOO_LONG);
                }
                if !map.contains_key(&thread) && map.len() >= MAX_DRAFTS {
                    return Err(TOO_MANY);
                }
                if map.get(&thread) == Some(&draft) {
                    return Ok(());
                }
                map.insert(thread, draft);
            }
        }
        self.bump(w);
        Ok(())
    }

    fn bump(&self, w: &mut World) {
        let r = w.peek(self.revision).unwrap_or(0);
        w.set(self.revision, r.wrapping_add(1));
    }

    /// The drafts to save, by thread.
    pub fn saved(&self) -> Vec<SavedDraft> {
        let mut v: Vec<SavedDraft> = self
            .map
            .borrow()
            .iter()
            .map(|(t, d)| SavedDraft {
                thread: *t,
                text: d.text.clone(),
                mentions: d
                    .links
                    .iter()
                    .map(|l| (l.range.start as u32, l.range.end as u32, l.record))
                    .collect(),
                parts: d.parts.iter().map(|p| p.sent().to_string()).collect(),
            })
            .collect();
        v.sort_by_key(|d| d.thread);
        v
    }

    /// Restores saved drafts (at start). A draft over its limits is not restored; the reasons
    /// are returned for the Program's notices.
    pub fn restore(&self, w: &mut World, saved: Vec<SavedDraft>) -> Vec<&'static str> {
        let mut refused = Vec::new();
        {
            let mut map = self.map.borrow_mut();
            for s in saved {
                if s.text.len() > MAX_TEXT {
                    refused.push(SAVED_TOO_LONG);
                    continue;
                }
                let parts: Option<Vec<Part>> = s.parts.iter().map(|p| sent_part(p)).collect();
                let Some(parts) = parts.filter(|p| super::parts::check(p).is_ok()) else {
                    refused.push(SAVED_TOO_BIG);
                    continue;
                };
                if map.len() >= MAX_DRAFTS {
                    refused.push(TOO_MANY);
                    break;
                }
                let links = s
                    .mentions
                    .iter()
                    .filter(|(a, b, _)| {
                        a < b
                            && (*b as usize) <= s.text.len()
                            && s.text.is_char_boundary(*a as usize)
                            && s.text.is_char_boundary(*b as usize)
                    })
                    .map(|&(a, b, r)| Link {
                        range: a as usize..b as usize,
                        record: r,
                    })
                    .collect();
                map.insert(
                    s.thread,
                    Draft {
                        text: s.text,
                        links,
                        parts,
                    },
                );
            }
        }
        self.bump(w);
        refused
    }
}

/// A part from the JSON it is sent as (a saved draft's attached item).
fn sent_part(s: &str) -> Option<Part> {
    use serde_json::Value;
    let v: Value = serde_json::from_str(s).ok()?;
    let t = |k: &str| v.get(k).and_then(Value::as_str).map(Arc::from);
    Some(match v.get("kind")?.as_str()? {
        "attachment" => {
            let bytes = decode64(v.get("data")?.as_str()?)?;
            Part::Attachment {
                name: t("name")?,
                media_type: t("mime_type")?,
                size: bytes.len(),
                bytes: Some(Arc::from(bytes)),
            }
        }
        _ => {
            let arr = Value::Array(vec![v.clone()]).to_string();
            super::parts::parse_stored(&arr)?.into_iter().next()?
        }
    })
}

/// Standard Base64, padded.
fn decode64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for c in b.chunks(4) {
        let pad = c.iter().rev().take_while(|x| **x == b'=').count();
        let mut n = 0u32;
        for (i, x) in c.iter().enumerate() {
            let v = if *x == b'=' && i >= 4 - pad {
                0
            } else {
                val(*x)?
            };
            n |= v << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_reads_back_what_parts_write() {
        for bytes in [&b""[..], b"f", b"fo", b"foo", b"foob", &[0u8, 255, 128, 7]] {
            assert_eq!(
                decode64(&super::super::parts::base64(bytes)).as_deref(),
                Some(bytes)
            );
        }
        assert_eq!(decode64("abc"), None);
    }

    #[test]
    fn a_saved_attachment_and_step_list_come_back() {
        let a = Part::Attachment {
            name: "a.txt".into(),
            media_type: "text/plain".into(),
            size: 2,
            bytes: Some(Arc::from(&b"hi"[..])),
        };
        assert_eq!(sent_part(&a.sent().to_string()), Some(a));
        let s = Part::Steps(super::super::parts::steps_from("One\nTwo").unwrap());
        assert_eq!(sent_part(&s.sent().to_string()), Some(s));
    }
}
