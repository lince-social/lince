//! Private, durable binding heads. Decisions are separate from the head so
//! reopening a binding does not load its entire observation history.
use super::*;
mod selection;
mod intent;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

pub(super) const MAX_BYTES: u64 = 64 << 20;

pub(super) fn digest(data: &impl Serialize) -> Result<String, String> {
    nucleus::json::sha256_hex(data).map_err(error)
}

fn file_key(s: &str) -> String {
    nucleus::fact::sha256_hex(s.as_bytes())
}

pub(super) fn private(dir: &Path) -> Result<(), String> {
    let mut create = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        create.mode(0o700);
    }
    create.recursive(true).create(dir).map_err(error)
}

pub(super) fn write<T: Serialize>(path: &Path, data: &T) -> Result<(), String> {
    write_file(path, data).map(drop)
}

/// Return the exact file we published only after both durability barriers.
/// Reopening by name here could identify a concurrent writer's replacement.
pub(super) fn write_file<T: Serialize>(path: &Path, data: &T) -> Result<fs::File, String> {
    let parent = path.parent().ok_or("Missing store root")?;
    private(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    {
        let mut out = std::io::BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer(&mut out, data).map_err(error)?;
        out.flush().map_err(error)?;
    }
    if tmp.as_file().metadata().map_err(error)?.len() > MAX_BYTES {
        return Err("Behavior data exceeds 64 MiB".into());
    }
    tmp.as_file().sync_all().map_err(error)?;
    let file = tmp.persist(path).map_err(error)?;
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(error)?;
    #[cfg(all(feature = "measure", target_os = "linux"))]
    metering::persisted();
    Ok(file)
}

pub(super) fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(error(e)),
    };
    if file.metadata().map_err(error)?.len() > MAX_BYTES {
        return Err("Oversized behavior data".into());
    }
    serde_json::from_reader(std::io::BufReader::new(file.take(MAX_BYTES + 1)))
        .map(Some)
        .map_err(error)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Status {
    Inert,
    Enabled,
    Paused,
    Released,
    Removed,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Progress {
    pub observation:u64,
    pub inference:u64,
    pub effects:Fields<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Head {
    #[serde(default)]
    pub progress:Progress,
    #[serde(default,skip_serializing_if="Fields::is_empty")]
    pub rules: Fields<i64>,
    pub binding: Revision,
    pub draft: Draft,
    pub status: Status,
    pub epoch: u64,
    pub sequence: u64,
    pub memory: Fields<Value>,
    pub model: Vec<f64>,
    pub grant: Option<String>,
    pub pending: Option<String>,
    #[serde(default, skip_serializing_if = "owners::Endpoints::empty")]
    pub endpoints: owners::Endpoints,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Destination {
    pub action: usize,
    pub key: String,
    pub payload: String,
    pub attempts: Vec<String>,
    /// Index in effects, whose storage order is acknowledgement order. A
    /// missing receipt is never proof that an effect was not applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withdrawn: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Trace {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Destination>,
    #[serde(default)]
    pub admitted: bool,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub usage: Option<graph::Usage>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ephemeral: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destinations: Option<usize>,
    pub binding: Revision,
    pub ticket: String,
    pub sequence: u64,
    pub fingerprint: String,
    pub epoch: u64,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    pub reads: Fields<Value>,
    pub event: Value,
    pub memory: Fields<Value>,
    pub outputs: Fields<Value>,
    pub next_state: Vec<f64>,
    pub decision: Resolved,
    #[serde(default)]
    pub guards: Vec<Value>,
    pub status: String,
    pub effects: Vec<Value>,
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<nucleus::karma::GeistOperation>,
}

impl Trace {
    pub(super) fn acknowledge(&mut self, index:usize, response:Value) {
        if let Some(child)=self.children.get_mut(index) {
            child.receipt=Some(self.effects.len());
        }
        self.effects.push(response);
        self.status="acknowledged".into();
    }

    pub(super) fn unresolved(&self) -> Option<usize> {
        self.children.iter().position(|d| !d.withdrawn && !d.attempts.is_empty() && d.receipt.is_none())
    }

    pub(super) fn waiting(&self) -> Option<usize> {
        self.children.iter().position(|d| !d.withdrawn && d.receipt.is_none())
    }

    pub(super) fn delivered(&self) -> impl Iterator<Item=&Destination> {
        self.children.iter().filter(|child| child.receipt.is_some_and(|i|i<self.effects.len()))
    }
}

impl Head {
    pub(super) fn permits(&self, request:&Invocation) -> bool {
        self.draft.karma.contains(&request.rule) ||
            (matches!(&request.origin, store::karma::geist::Origin::Rule { .. } |
                store::karma::geist::Origin::Operand { .. })
             && self.rules.get(&request.rule).and_then(|v|u64::try_from(*v).ok())==Some(request.generation))
    }
    pub fn summary(&self) -> Value {
        json!({"binding":self.binding, "name":self.draft.name, "status":self.status,
            "epoch":self.epoch,"sequence":self.sequence,"pending":self.pending})
    }
    pub fn invalidate(&mut self, status: Status) -> Result<(), String> {
        self.epoch = self.epoch.checked_add(1).ok_or("Generation exhausted")?;
        self.status = status;
        self.grant = None;
        self.pending = None;
        self.started_by = None;
        Ok(())
    }

    /// Progress is derived from immutable stages of a single decision. Reopening
    /// the journal or redelivering a suffix sets the same cursor again.
    pub(super) fn advance(&mut self, t:&Trace) {
        use nucleus::geist::graph::StateBoundary;
        let Runtime::Graph(graph) = &self.draft.runtime else { return };
        if !t.admitted || t.epoch!=self.epoch || self.sequence!=t.sequence { return; }
        let observed=self.progress.observation < t.sequence;
        let inferred=self.progress.inference < t.sequence &&
            t.usage.as_ref().is_some_and(|used|used.calls>0);
        for (name,cell) in &graph.state {
            let advance=match cell.boundary {
                StateBoundary::Observation => observed,
                StateBoundary::Inference => inferred,
                StateBoundary::Effect { action } => t.delivered().any(|c|c.action==action)
                    && self.progress.effects.get(&action.to_string()).is_none_or(|s|*s<t.sequence),
            };
            if advance && !t.ephemeral && let Some(value)=t.decision.memory.get(name) {
                self.memory.insert(name.clone(),value.clone());
            }
        }
        self.progress.observation=t.sequence;
        if inferred {
            self.progress.inference=t.sequence;
            if !t.ephemeral { self.model.clone_from(&t.next_state); }
        }
        for dest in t.delivered() {
            self.progress.effects.insert(dest.action.to_string(),t.sequence);
        }
    }

    /// The receipt is committed before the new head. Reconstruct precisely
    /// the same generation when reopening after an interruption.
    pub(super) fn accept(&mut self, t: &Trace) -> Result<(), String> {
        use nucleus::karma::GeistOperation;
        if let Some(op) = t.control {
            self.epoch = t.epoch.checked_add(1).ok_or("Generation exhausted")?;
            self.started_by = match op {
                GeistOperation::Start => Some(t.ticket.clone()),
                GeistOperation::Stop => None,
                _ => return Err("Unexpected activation receipt".into()),
            };
        } else if matches!(self.draft.runtime,Runtime::Graph(_)) {
            self.advance(t);
        } else if !t.ephemeral {
            self.memory.clone_from(&t.decision.memory);
            self.model.clone_from(&t.next_state);
        }
        self.pending = None;
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct Private(pub PathBuf);

impl Private {
    pub fn new(root: &Path, actor: Option<&str>) -> Result<Self, String> {
        Ok(Self(root.join(digest(&actor)?)))
    }
    pub fn folder(&self, id: &str) -> PathBuf {
        self.0.join("bindings").join(file_key(id))
    }
    // Publish the sequence and history trees and the reusable dispatch
    // slot before the first capture, including on upgrades of live bindings.
    pub(super) fn prepare_events(&self, id: &Revision) -> Result<(), String> {
        let binding = self.folder(&id.uid);
        let sequence = binding.join("sequence");
        let receipts = binding.join("history").join(id.revision.to_string());
        private(&sequence)?;
        private(&receipts)?;
        self.prepare_intent(id)?;
        #[cfg(unix)]
        for dir in std::iter::once(sequence.as_path()).chain(receipts.ancestors()) {
            fs::File::open(dir).and_then(|f| f.sync_all()).map_err(error)?;
            if Some(dir) == self.0.parent() { break; }
        }
        Ok(())
    }
    pub fn provider(&self, name: &str) -> PathBuf {
        self.0.join("providers").join(file_key(name))
    }
    fn head(&self, id: &str) -> PathBuf {
        self.folder(id).join("current.json")
    }
    pub fn get(&self, id: &Revision) -> Result<Head, String> {
        self.get_for_adoption(id).map(|(head, _)| head)
    }
    /// Distinguish a saved head from decisions recovered through receipts.
    pub(super) fn get_for_adoption(&self, id: &Revision) -> Result<(Head, bool), String> {
        let head: Head = load(&self.head(&id.uid))?.ok_or("Unknown binding")?;
        if &head.binding != id || head.status == Status::Removed {
            return Err("Stale or removed binding".into());
        }
        let checkpoint = head.pending.is_none().then_some(head.sequence);
        let head = self.recover(head)?;
        let current = Some(head.sequence) == checkpoint;
        Ok((head, current))
    }
    /// Under the binding lock, persist a recovered terminal predecessor
    /// before reserving another ticket or reusing a dispatch slot.
    pub(super) fn before_reservation(&self, id: &Revision) -> Result<Head, String> {
        let (head, current) = self.get_for_adoption(id)?;
        if !current && head.pending.is_none() {
            // A rename may have been visible to a second client just before
            // the first one died during the directory barrier.
            if matches!(&head.draft.runtime, Runtime::Graph(g) if !g.retain && g.trigger.is_some()) {
                self.prepare_events(id)?;
            }
            self.save(&head)?;
        }
        Ok(head)
    }
    fn recover(&self, mut head: Head) -> Result<Head, String> {
        let id = head.binding.clone();
        let intent = match &head.draft.runtime {
            Runtime::Graph(g) if !g.retain && g.trigger.is_some() => self.event_intent(&id)?,
            _ => None,
        };
        // A client can see its predecessor's head rename before the directory
        // barrier finishes. After a second interruption, follow contiguous
        // receipts in order until the first outstanding attempt. Never issue
        // an owner request during recovery.
        loop {
            let t = if let Some(ticket) = &head.pending {
                let Some(t) = self.trace(&id, ticket)? else { break };
                if t.sequence != head.sequence {
                    return Err("Pending decision sequence changed".into());
                }
                t
            } else {
                let Some(n) = head.sequence.checked_add(1) else { break };
                let ticket = if let Some(t) = intent.as_ref()
                    && t.sequence == n && t.epoch == head.epoch
                {
                    // An abandoned older reservation may use this number.
                    // The sealed attempt identifies the actual ticket.
                    t.ticket.clone()
                } else {
                    let Some((revision, ticket)) = self.entry(&head, n)? else { break };
                    if revision != id { break; }
                    ticket
                };
                let Some(t) = self.trace(&id, &ticket)? else { break };
                if t.epoch != head.epoch || t.sequence != n { break; }
                head.sequence = n;
                head.pending = Some(ticket);
                t
            };
            head.advance(&t);
            match t.status.as_str() {
                "committed" | "passed" if t.epoch == head.epoch => head.accept(&t)?,
                "committed" | "passed" if head.status != Status::Enabled => head.pending = None,
                "rejected" | "declined" | "partial" | "withdrawn" => head.pending = None,
                _ => break,
            }
        }
        if head.pending.is_none()
            && intent.is_some_and(|t| t.epoch == head.epoch && t.sequence > head.sequence)
        {
            return Err("Missing predecessor of a native dispatch intent".into());
        }
        Ok(head)
    }
    pub fn save(&self, head: &Head) -> Result<(), String> {
        write(&self.head(&head.binding.uid), head)
    }
    fn visible_heads(&self, origin: Option<(String, String)>, mut visit: impl FnMut(&Head)) -> Result<(), String> {
        let dir = self.0.join("bindings");
        if dir.try_exists().map_err(error)? {
            for path in fs::read_dir(dir).map_err(error)? {
                if let Some(h) = load::<Head>(&path.map_err(error)?.path().join("current.json"))?
                    && h.status != Status::Removed
                    && origin.as_ref().is_none_or(|(agent, thread)| {
                        h.draft.fiotes.iter().any(|f| f == agent || f == thread)
                    })
                {
                    if h.pending.is_none()
                        && matches!(&h.draft.runtime, Runtime::Graph(g) if !g.retain && g.trigger.is_some())
                    {
                        visit(&self.recover(h)?);
                    } else {
                        visit(&h);
                    }
                }
            }
        }
        Ok(())
    }
    pub fn list(&self) -> Result<Value, String> {
        let mut result = Vec::new();
        self.visible_heads(engine::operation_origin::current_fiote(), |h| result.push(h.summary()))?;
        result.sort_by(|a, b| {
            a["binding"]["uid"]
                .as_str()
                .cmp(&b["binding"]["uid"].as_str())
        });
        Ok(Value::Array(result))
    }
    fn event(&self, id: &Revision, ticket: &str) -> PathBuf {
        self.folder(&id.uid)
            .join("history")
            .join(id.revision.to_string())
            .join(file_key(ticket))
    }
    pub fn trace(&self, id: &Revision, ticket: &str) -> Result<Option<Trace>, String> {
        let path = self.event(id, ticket);
        let captured: Option<Trace> = load(&path)?;
        if captured.as_ref().is_some_and(|t| &t.binding != id || t.ticket != ticket) {
            return Err("Receipt does not match its binding or ticket".into());
        }
        if captured.is_none() && ticket.starts_with("event:") {
            return Ok(self.event_intent(id)?.filter(|t| t.ticket == ticket));
        }
        // No effect can precede a prepared decision. If the evaluator died
        // or its future was dropped, close that ticket without contacting
        // the provider again. Re-read after taking its cross-process lease.
        if captured.as_ref().is_some_and(|t| t.status == "evaluating")
            && let Ok(_lease) = self.lock(&format!("evaluation/{}", id.uid))
        {
            let Some(mut t) = load::<Trace>(&path)? else {
                return Ok(None);
            };
            if t.status == "evaluating" {
                t.status = "withdrawn".into();
                t.reason = Some("Evaluation interrupted before adoption".into());
                self.record(&t)?;
            }
            return Ok(Some(t));
        }
        Ok(captured)
    }
    pub fn reserve(&self, t: &Trace) -> Result<(), String> {
        self.reserve_index(t)?;
        self.write_receipt(t)
    }
    pub(super) fn reserve_index(&self, t: &Trace) -> Result<(), String> {
        let path = self
            .folder(&t.binding.uid)
            .join("sequence")
            .join(t.sequence.to_string());
        write(&path, &(&t.binding, &t.ticket))
    }
    pub fn record(&self, t: &Trace) -> Result<(), String> {
        // An unreviewed local event can start with only a dispatch intent.
        // Checkpoint its index before the first regular receipt, including
        // on preflight refusal or reconciliation after an interrupted call.
        if t.ephemeral && t.ticket.starts_with("event:")
            && !self.event(&t.binding, &t.ticket).try_exists().map_err(error)?
        {
            self.reserve_index(t)?;
        }
        self.write_receipt(t)
    }

    fn write_receipt(&self, t: &Trace) -> Result<(), String> {
        let path = self.event(&t.binding, &t.ticket);
        if !t.ephemeral { return write(&path, t); }
        write(&path, &Self::redacted(t))
    }

    fn redacted(t: &Trace) -> Trace {
        // The receipt is sufficient for deduplication and reconciliation. Do
        // not serialize private payloads, model state, arguments or diagnostics.
        let mut redacted = t.clone();
        redacted.event = Value::Null;
        redacted.reads.clear();
        redacted.memory.clear();
        redacted.outputs.clear();
        redacted.next_state.clear();
        redacted.guards.clear();
        redacted.decision.actions.clear();
        redacted.decision.memory.clear();
        redacted.decision.result = Value::Null;
        redacted.decision.confidence_ppm = None;
        redacted.effects.fill(Value::Null);
        redacted.reason = t.reason.as_ref().map(|_| "Private decision".into());
        redacted
    }

    /// Retiring the grant must also retire outstanding proposals. An effect
    /// whose acknowledgement is missing remains inspectable and reconcilable.
    pub fn withdraw(&self, h: &mut Head) -> Result<(), String> {
        let Some(ticket) = h.pending.as_deref() else {
            return Ok(());
        };
        let mut trace = self
            .trace(&h.binding, ticket)?
            .ok_or("Pending decision missing")?;
        if trace.unresolved().is_none() && matches!(
            trace.status.as_str(),
            "proposed" | "evaluating" | "prepared"
        ) {
            trace.status = "withdrawn".into();
            trace.reason = Some("The activation ended before adoption".into());
            self.record(&trace)?;
            h.pending = None;
        }
        Ok(())
    }
    pub fn history(&self, head: &Head, after: u64) -> Result<Value, String> {
        let scoped = engine::operation_origin::current_fiote().is_some();
        let mut records = Vec::new();
        for n in after.saturating_add(1)..=head.sequence.min(after.saturating_add(128)) {
            if let Some((id, ticket)) = self.entry(head, n)?
                && (!scoped || id == head.binding)
                && let Some(t) = self.trace(&id, &ticket)?
            {
                records.push(
                    json!({"binding":id,"ticket":ticket,"sequence":n,"status":t.status,
                    "reason":t.reason,"issued_at_ms":t.issued_at_ms,"effects":t.effects.len(),
                    "uncertain_destination":t.unresolved().map(|i| &t.children[i].key),
                    "dispositions":t.children.iter().map(|d|json!({"action":d.action,"id":d.key,
                        "attempts":d.attempts.len(),"receipt":d.receipt,"withdrawn":d.withdrawn})).collect::<Vec<_>>()}),
                );
            }
        }
        Ok(Value::Array(records))
    }
}

impl Private {
    /// Serializes adoption across the live Cell and one-shot command clients.
    /// Model evaluation takes place without this lock.
    pub fn lock(&self, id: &str) -> Result<fs::File, String> {
        let dir = self.folder(id);
        private(&dir)?;
        let handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("lock"))
            .map_err(error)?;
        handle
            .try_lock()
            .map_err(|_| "A change to this binding is in progress")?;
        Ok(handle)
    }
}
