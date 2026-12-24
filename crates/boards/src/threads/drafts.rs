use super::mentions::Link;
use super::parts::Part;
use lince_content::bus::RecordId;
use lince_content::reactive::{RtExt, ScopeId, Signal};
use lince_content::world::World;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::sync::Arc;

pub const MAX_DRAFTS: usize = 128;
pub const MAX_TEXT: usize = 64 * 1024;
pub const TOO_MANY: &str =
    "128 message drafts are already saved. Send or clear a draft before saving more.";
pub const TOO_LONG: &str = "Draft text exceeds 64 KiB.";
pub const SAVED_TOO_LONG: &str = "Saved draft text exceeds its size limit.";
pub const SAVED_TOO_BIG: &str = "Saved draft exceeds its size limit.";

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

#[derive(Clone, Debug, PartialEq)]
pub struct SavedDraft {
    pub thread: RecordId,
    pub text: Arc<str>,
    pub mentions: Vec<(u32, u32, RecordId)>,
    pub parts: Vec<String>,
}

pub struct Drafts {
    map: RefCell<FxHashMap<RecordId, Draft>>,
    pub revision: Signal<u64>,
}

impl Drafts {
    pub fn new(w: &mut World, scope: ScopeId) -> Drafts {
        Drafts {
            map: RefCell::new(FxHashMap::default()),
            revision: w.within(scope, |w| w.signal(0)),
        }
    }

    pub fn get(&self, thread: RecordId) -> Draft {
        self.map.borrow().get(&thread).cloned().unwrap_or_default()
    }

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
