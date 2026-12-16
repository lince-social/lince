//! One dispatch intent per private binding revision. A binding cannot
//! start a second decision until its predecessor has a durable sequence,
//! receipt and checkpointed head. Reusing this file therefore never
//! overwrites the only evidence of an attempted effect.
use super::*;
use sha2::{Digest as _, Sha256};

const HEADER: usize = 8 + 8 + 32;

fn encode(body: &[u8]) -> Vec<u8> {
    let length = body.len() as u64;
    let mut frame = Vec::with_capacity(HEADER + body.len());
    frame.extend_from_slice(&length.to_le_bytes());
    frame.extend_from_slice(&(!length).to_le_bytes());
    frame.extend_from_slice(&Sha256::digest(body));
    frame.extend_from_slice(body);
    frame
}

impl Private {
    fn intent_path(&self, id: &Revision) -> PathBuf {
        self.folder(&id.uid)
            .join("history")
            .join(id.revision.to_string())
            .join("event-intent")
    }

    pub(super) fn prepare_intent(&self, id: &Revision) -> Result<(), String> {
        // Do not truncate on activation or supervisor restart. The caller
        // fences this directory chain before it registers the source.
        let mut options = fs::File::options();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.intent_path(id))
            .map(drop)
            .map_err(error)
    }

    /// The binding lock is held from admission through the owner response.
    /// The effect may start only after sync_data and a new freshness check.
    pub(in crate::geist) fn dispatch_intent(&self, t: &Trace) -> Result<(), String> {
        if !is_attempt(t) {
            return Err("Expected a single private native attempt".into());
        }
        let body = serde_json::to_vec(&Self::redacted(t)).map_err(error)?;
        if body.len() as u64 > MAX_BYTES {
            return Err("Behavior data exceeds 64 MiB".into());
        }
        let frame = encode(&body);
        // A new directory entry would need another barrier. Never create
        // one on this path. A torn, short write cannot authorize an effect.
        let mut file = fs::File::options()
            .write(true)
            .truncate(true)
            .open(self.intent_path(&t.binding))
            .map_err(error)?;
        file.write_all(&frame)
            .and_then(|()| file.sync_data())
            .map_err(error)?;
        #[cfg(all(feature = "measure", target_os = "linux"))]
        metering::persisted();
        Ok(())
    }

    pub(super) fn event_intent(&self, id: &Revision) -> Result<Option<Trace>, String> {
        let file = match fs::File::open(self.intent_path(id)) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + HEADER as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(error)?;
        let Some(body) = payload(&bytes)? else {
            return Ok(None);
        };
        let intent: Trace = serde_json::from_slice(body).map_err(error)?;
        if intent.binding != *id || !is_attempt(&intent) {
            return Err("Invalid native dispatch intent".into());
        }
        Ok(Some(intent))
    }

    pub(super) fn entry(&self, head: &Head, n: u64) -> Result<Option<(Revision, String)>, String> {
        let id = &head.binding;
        if n == head.sequence
            && let Some(ticket) = &head.pending
        {
            return Ok(Some((id.clone(), ticket.clone())));
        }
        load(&self.folder(&id.uid).join("sequence").join(n.to_string()))
    }
}

fn is_attempt(t: &Trace) -> bool {
    t.ephemeral
        && t.admitted
        && t.ticket.starts_with("event:")
        && t.status == "dispatching"
        && t.children.len() == 1
        && t.children[0].attempts.len() == 1
        && t.unresolved() == Some(0)
        && t.effects.is_empty()
}

// A short frame can only precede the completed write. A complete frame
// with damaged content must block recovery rather than allow a retry.
fn payload(bytes: &[u8]) -> Result<Option<&[u8]>, String> {
    if bytes.len() < HEADER {
        return Ok(None);
    }
    let length = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let body = &bytes[HEADER..];
    if !length != u64::from_le_bytes(bytes[8..16].try_into().unwrap()) {
        return Err("Damaged native dispatch length".into());
    }
    if length > MAX_BYTES {
        return Err("Oversized native dispatch intent".into());
    }
    if (body.len() as u64) < length {
        return Ok(None);
    }
    if body.len() as u64 != length || Sha256::digest(body)[..] != bytes[16..HEADER] {
        return Err("Damaged native dispatch intent".into());
    }
    Ok(Some(body))
}

#[test]
fn interrupted_private_attempt_never_decodes_a_partial_or_damaged_frame() {
    let body = b"sealed native attempt";
    let mut frame = encode(body);
    for n in 0..frame.len() {
        assert!(payload(&frame[..n]).unwrap().is_none());
    }
    assert_eq!(payload(&frame).unwrap(), Some(body.as_slice()));
    for i in 0..frame.len() {
        for mask in 1..=u8::MAX {
            frame[i] ^= mask;
            assert!(
                payload(&frame).is_err(),
                "corruption at byte {i}, mask {mask}"
            );
            frame[i] ^= mask;
        }
    }
    frame.push(0);
    assert!(payload(&frame).is_err());
}
