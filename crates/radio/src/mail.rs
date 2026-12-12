//! Separate mail from the normal replication queue. A radio peer can exchange
//! these short notes only. It gains no right to read or edit ordinary Records.
use super::{
    Result, invalid,
    seal::{Identity, Incoming, LIFETIME},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const LIMIT: usize = 256;
const MIN_GAP: u64 = 30;
const SKEW: u64 = 300;
const MAX_BYTES: u64 = 1_048_576;

#[derive(Serialize, Deserialize, PartialEq)]
struct Peer {
    node: u32,
    card: String,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Letter {
    peer: String,
    id: String,
    sent: u64,
    wire: Vec<u8>,
    next: u64,
    attempts: u16,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Receipt {
    peer: String,
    id: String,
    received: u64,
}

#[derive(Default, Serialize, Deserialize, PartialEq)]
struct State {
    owner: String,
    peers: BTreeMap<String, Peer>,
    outbox: Vec<Letter>,
    inbox: Vec<Letter>,
    delivered: Vec<Receipt>,
    next_send: u64,
}

pub struct Mail {
    directory: PathBuf,
    identity: Identity,
}

pub struct Packet {
    pub node: u32,
    pub payload: Vec<u8>,
}

impl Mail {
    pub fn new(root: &Path, identity: Identity) -> Self {
        Self {
            directory: root.join("radio"),
            identity,
        }
    }

    // Read and replace under a separate stable lock, allowing concurrent enqueue
    // while the serial bridge is listening. Commit the inbox before any ACK.
    fn update<T>(&self, now: u64, f: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        fs::create_dir_all(&self.directory)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.directory.join("mail.lock"))?;
        lock.lock()?;
        let path = self.directory.join("mail-v1.json");
        let mut previous = Vec::new();
        let mut state: State = match File::open(&path) {
            Ok(file) => {
                file.take(MAX_BYTES + 1).read_to_end(&mut previous)?;
                if previous.len() as u64 > MAX_BYTES {
                    return Err(invalid("Radio mailbox exceeds the storage limit"));
                }
                serde_json::from_slice(&previous)?
            }
            Err(e) if e.kind() == ErrorKind::NotFound => State {
                owner: self.identity.card.clone(),
                ..State::default()
            },
            Err(e) => return Err(e),
        };
        if state.owner != self.identity.card {
            return Err(invalid("Radio mailbox belongs to a different Cell"));
        }
        state
            .outbox
            .retain(|letter| letter.sent.saturating_add(LIFETIME) > now);
        state
            .inbox
            .retain(|letter| letter.sent.saturating_add(LIFETIME) > now);
        state
            .delivered
            .retain(|r| r.received.saturating_add(LIFETIME) > now);
        let result = f(&mut state)?;
        let bytes = serde_json::to_vec(&state)?;
        if bytes != previous {
            if bytes.len() as u64 > MAX_BYTES {
                return Err(invalid("Radio mailbox is full"));
            }
            let mut temp = tempfile::NamedTempFile::new_in(&self.directory)?;
            temp.write_all(&bytes)?;
            temp.as_file().sync_all()?;
            temp.persist(path).map_err(|e| e.error)?;
            #[cfg(unix)]
            File::open(&self.directory)?.sync_all()?;
        }
        Ok(result)
    }

    pub fn pair(&self, now: u64, name: &str, node: u32, card: &str) -> Result<()> {
        if name.is_empty()
            || name.len() > 32
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err(invalid(
                "Use a short peer name with letters, digits, underscores or dashes",
            ));
        }
        if node <= 3 || node >= u32::MAX - 1 {
            return Err(invalid("Use the remote radio's unicast node number"));
        }
        self.identity.pair(card)?;
        self.update(now, |s| {
            if s.peers.len() >= 32
                || s.peers.contains_key(name)
                || s.peers
                    .values()
                    .any(|peer| peer.node == node || peer.card == card)
            {
                return Err(invalid(
                    "Peer list full or name, node or Cell already paired",
                ));
            }
            s.peers.insert(
                name.into(),
                Peer {
                    node,
                    card: card.into(),
                },
            );
            Ok(())
        })
    }

    pub fn forget(&self, now: u64, name: &str) -> Result<()> {
        self.update(now, |s| {
            s.peers
                .remove(name)
                .ok_or_else(|| invalid("Unknown radio peer"))?;
            s.outbox.retain(|l| l.peer != name);
            s.inbox.retain(|l| l.peer != name);
            s.delivered.retain(|l| l.peer != name);
            Ok(())
        })
    }

    pub fn send(&self, now: u64, name: &str, text: &str) -> Result<String> {
        self.update(now, |s| {
            if s.outbox.len() >= LIMIT {
                return Err(invalid("Radio outbox full"));
            }
            let peer = s
                .peers
                .get(name)
                .ok_or_else(|| invalid("Unknown radio peer"))?;
            let (id, wire) = self.identity.pair(&peer.card)?.note(now, text)?;
            s.outbox.push(Letter {
                peer: name.into(),
                id: id.clone(),
                sent: now,
                wire,
                next: now,
                attempts: 0,
            });
            Ok(id)
        })
    }

    pub fn cancel(&self, now: u64, id: &str) -> Result<()> {
        self.update(now, |s| {
            let i = s
                .outbox
                .iter()
                .position(|l| l.id == id)
                .ok_or_else(|| invalid("No pending note with that ID"))?;
            s.outbox.remove(i);
            Ok(())
        })
    }

    pub fn status(&self, now: u64) -> Result<Value> {
        self.update(now, |s| {
            let peers = s.peers.iter().map(|(name, p)| json!({
                "name": name, "node": format!("!{:08x}", p.node), "card": p.card,
            })).collect::<Vec<_>>();
            let pending = s.outbox.iter().map(|l| json!({
                "peer": l.peer, "id": l.id, "expires": l.sent.saturating_add(LIFETIME),
                "attempts": l.attempts, "next_attempt": l.next.max(s.next_send),
            })).collect::<Vec<_>>();
            Ok(json!({"peers": peers, "pending": pending, "delivered": s.delivered, "inbox_count": s.inbox.len()}))
        })
    }

    pub fn inbox(&self, now: u64) -> Result<Value> {
        self.update(now, |s| {
            let mut items = Vec::new();
            for letter in &s.inbox {
                let peer = s
                    .peers
                    .get(&letter.peer)
                    .ok_or_else(|| invalid("Unknown inbox peer"))?;
                let Some(Incoming::Note { id, sent, text, .. }) =
                    self.identity.pair(&peer.card)?.open(&letter.wire)
                else {
                    return Err(invalid("Invalid sealed inbox entry"));
                };
                items.push(json!({"peer": letter.peer, "id": id, "sent": sent, "text": text}));
            }
            Ok(Value::Array(items))
        })
    }

    // Persist the attempt before handing it to the radio. A crash can delay
    // another attempt, but cannot mark unsent mail as delivered.
    pub fn due(&self, now: u64) -> Result<Option<Packet>> {
        self.update(now, |s| {
            if now < s.next_send {
                return Ok(None);
            }
            let Some(l) = s
                .outbox
                .iter_mut()
                .filter(|l| l.next <= now)
                .min_by_key(|l| l.next)
            else {
                return Ok(None);
            };
            let peer = s
                .peers
                .get(&l.peer)
                .ok_or_else(|| invalid("Unknown outbox peer"))?;
            let delay = (MIN_GAP << l.attempts.min(7)).min(3600);
            l.next = now.saturating_add(delay);
            l.attempts = l.attempts.saturating_add(1);
            s.next_send = now.saturating_add(MIN_GAP);
            Ok(Some(Packet {
                node: peer.node,
                payload: l.wire.clone(),
            }))
        })
    }

    pub fn receive(&self, now: u64, from: u32, wire: Vec<u8>) -> Result<Option<Packet>> {
        self.update(now, |s| {
            let Some((name, peer)) = s.peers.iter().find(|(_, p)| p.node == from) else {
                return Ok(None);
            };
            match self.identity.pair(&peer.card)?.open(&wire) {
                Some(Incoming::Receipt { id, sent }) => {
                    if let Some(index) = s.outbox.iter().position(|l| {
                        &l.peer == name && l.id == id && l.sent == sent && l.attempts > 0
                    }) {
                        s.outbox.remove(index);
                        if s.delivered.len() >= LIMIT {
                            s.delivered.remove(0);
                        }
                        s.delivered.push(Receipt {
                            peer: name.clone(),
                            id,
                            received: now,
                        });
                    }
                    Ok(None)
                }
                Some(Incoming::Note {
                    id, sent, receipt, ..
                }) => {
                    if sent > now.saturating_add(SKEW) || sent.saturating_add(LIFETIME) <= now {
                        return Ok(None);
                    }
                    if let Some(l) = s.inbox.iter_mut().find(|l| &l.peer == name && l.id == id) {
                        if now < l.next || wire != l.wire {
                            return Ok(None);
                        }
                        // The original ACK may have been lost.
                        l.next = now.saturating_add(MIN_GAP);
                    } else {
                        if s.inbox.len() >= LIMIT {
                            return Ok(None);
                        }
                        s.inbox.push(Letter {
                            peer: name.clone(),
                            id,
                            sent,
                            wire,
                            next: now.saturating_add(MIN_GAP),
                            attempts: 0,
                        });
                    }
                    Ok(Some(Packet {
                        node: from,
                        payload: receipt,
                    }))
                }
                None => Ok(None),
            }
        })
    }
}
