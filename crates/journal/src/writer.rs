//! A Cell's writer fence. The lock is never replaced. Only the small decision
//! file is replaced, with file and directory barriers at each transition.
//! A Store pool and all scene/model journals hold shared leases. A transfer
//! needs exclusive leases on both mounted roots, including on a retry.

use crate::transfer::{Generation, Transfer, TransferState, Verified};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const CONTROL: &str = ".lince-writer";
const DECISION: &str = "decision.json";
pub const ANCHOR: &str = "lince.db.owner";
const LOCK: &str = "lock";

fn denied(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message.into())
}
fn nonce() -> io::Result<String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(format!("{:032x}", u128::from_be_bytes(random)))
}
fn identity(root: &Path) -> io::Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!("{}#{}", root.display(), root.metadata()?.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(root.display().to_string())
    }
}
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

pub fn durable_file(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    if Path::new(name).file_name() != Some(std::ffi::OsStr::new(name)) {
        return Err(denied("Unsafe decision name"));
    }
    let tmp = dir.join(format!(".{}.new", nonce()?));
    let mut f = File::create_new(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, dir.join(name))?;
    sync_dir(dir)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub lineage: String,
    pub endpoint: String,
    pub generation: Generation,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Move {
    pub transfer: Transfer,
    /// Digest of the intended devices and ports. No names of people or grants.
    pub proposal: String,
    pub retired_on: Option<String>,
    pub approval: Option<String>,
    /// A failed physical replacement can be returned before it accepts.
    /// This binds a new proposal without releasing the retired writer.
    pub return_plan: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    root: String,
    pub ticket: Ticket,
    /// Generation zero is a blank destination. Generation one is the founder.
    pub granted: Option<Move>,
    /// Retained on the old host until a later grant back to that very host.
    pub outgoing: Option<Move>,
    pub incoming: Option<Move>,
}

impl Decision {
    pub fn may_write(&self) -> bool {
        if self.outgoing.is_some() || self.incoming.is_some() {
            return false;
        }
        let ticket = &self.ticket;
        match &self.granted {
            None => ticket.generation.0 == 1 && ticket.lineage == ticket.endpoint,
            Some(m) => {
                m.approval.as_ref().is_some_and(|s| s.len() == 96)
                    && m.retired_on.is_some()
                    && m.transfer.state == TransferState::Accepted
                    && ticket.generation.0 > 1
                    && m.transfer
                        .admit_write(&ticket.endpoint, ticket.generation)
                        .is_ok()
            }
        }
    }
    pub fn report(&self) -> String {
        let name = if self.may_write() {
            "edits enabled"
        } else {
            "read-only"
        };
        let movement = self
            .incoming
            .as_ref()
            .or(self.outgoing.as_ref())
            .or(self.granted.as_ref());
        let detail = movement
            .map(|m| {
                format!(
                    " · transfer {} {:?} · {}",
                    m.transfer.id,
                    m.transfer.state,
                    m.transfer
                        .snapshot
                        .as_ref()
                        .map_or("save unverified".into(), |s| format!(
                            "{} · {}",
                            s.revision, s.digest
                        ))
                )
            })
            .unwrap_or_default();
        format!(
            "Cell {} · generation {} · {name}{detail}",
            self.ticket.endpoint, self.ticket.generation.0
        )
    }
    fn read(root: &Path) -> io::Result<Self> {
        let p = root.join(CONTROL).join(DECISION);
        regular(&p)?;
        let state: Self = serde_json::from_slice(&fs::read(p)?).map_err(denied_json)?;
        regular(&root.join(ANCHOR))?;
        if fs::read(root.join(ANCHOR))? != state.ticket.endpoint.as_bytes() {
            return Err(denied("The writer decision does not belong to this Cell"));
        }
        if identity(root)? != state.root {
            return Err(denied(
                "This is a copy or a different mount. Writer identity is uncertain.",
            ));
        }
        if state.ticket.lineage.len() != 32 || state.ticket.endpoint.len() != 32 {
            return Err(denied("Incomplete Cell identity"));
        }
        for m in [&state.granted, &state.incoming, &state.outgoing]
            .into_iter()
            .flatten()
        {
            Transfer::restore(&m.transfer.record().map_err(denied)?).map_err(denied)?;
            if m.proposal.is_empty() {
                return Err(denied("Incomplete exchange proposal"));
            }
        }
        Ok(state)
    }
    fn save(&self, root: &Path) -> io::Result<()> {
        durable_file(
            &root.join(CONTROL),
            DECISION,
            &serde_json::to_vec_pretty(self).map_err(denied_json)?,
        )
    }
}
fn denied_json(e: serde_json::Error) -> io::Error {
    denied(format!("Uncertain writer record: {e}"))
}
fn regular(path: &Path) -> io::Result<()> {
    let metadata = path.symlink_metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(denied("The writer cannot share a linked file"));
        }
    }
    if !metadata.is_file() {
        return Err(denied("A writer record must be an ordinary local file"));
    }
    Ok(())
}
fn init(root: &Path, lineage: Option<&str>) -> io::Result<()> {
    if root.join(ANCHOR).try_exists()? || root.ancestors().skip(1).any(|p| p.join(CONTROL).exists())
    {
        return Err(denied(
            "Writer record lost or nested data directory. Keep both Cells stopped.",
        ));
    }
    let dir = root.join(CONTROL);
    let mut create = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        create.mode(0o700);
    }
    create.create(&dir)?;
    let endpoint = nonce()?;
    let ticket = Ticket {
        generation: Generation(if lineage.is_some() { 0 } else { 1 }),
        lineage: lineage.unwrap_or(&endpoint).to_owned(),
        endpoint,
    };
    let mut anchor = File::create_new(root.join(ANCHOR))?;
    anchor.write_all(ticket.endpoint.as_bytes())?;
    anchor.sync_all()?;
    File::create_new(dir.join(LOCK))?.sync_all()?;
    Decision {
        root: identity(root)?,
        ticket,
        granted: None,
        outgoing: None,
        incoming: None,
    }
    .save(root)?;
    sync_dir(root)
}
fn lock(root: &Path, exclusive: bool) -> io::Result<File> {
    let dir = root.join(CONTROL);
    if !dir.symlink_metadata()?.is_dir() {
        return Err(denied("Unsafe writer directory"));
    }
    let path = dir.join(LOCK);
    regular(&path)?;
    let f = OpenOptions::new().read(true).write(true).open(path)?;
    let locked = if exclusive {
        f.try_lock()
    } else {
        f.try_lock_shared()
    };
    locked.map_err(|e| match e {
        fs::TryLockError::WouldBlock => io::Error::new(
            io::ErrorKind::WouldBlock,
            format!(
                "{} has a live Store, journal or module exchange. Close it first.",
                root.display()
            ),
        ),
        fs::TryLockError::Error(e) => e,
    })?;
    Ok(f)
}

#[derive(Debug)]
pub struct Lease {
    pub ticket: Ticket,
    _lock: File,
}

impl Lease {
    pub fn for_database(path: &Path) -> io::Result<Option<Self>> {
        if path.file_name().and_then(|s| s.to_str()) != Some("lince.db") {
            return Ok(None);
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let root = parent.canonicalize()?;
        match path.symlink_metadata() {
            Ok(_) => regular(path)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        if !root.join(CONTROL).try_exists()? {
            init(&root, None)?;
        }
        Self::open(&root).map(Some)
    }
    fn open(root: &Path) -> io::Result<Self> {
        let guard = lock(root, false)?;
        let state = Decision::read(root)?;
        if !state.may_write() {
            return Err(denied(format!(
                "{} · use module-transfer status before opening this Cell",
                state.report()
            )));
        }
        Ok(Self {
            ticket: state.ticket,
            _lock: guard,
        })
    }
}
pub(crate) fn for_journal(path: &Path) -> io::Result<Option<Lease>> {
    let base = path
        .ancestors()
        .find(|p| p.is_dir())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    for root in base.ancestors() {
        if root.join(CONTROL).try_exists()? || root.join(ANCHOR).try_exists()? {
            return Lease::open(root).map(Some);
        }
    }
    Ok(None)
}
pub fn inspect(root: &Path) -> io::Result<Decision> {
    let root = root.canonicalize()?;
    let _lock = lock(&root, false)?;
    Decision::read(&root)
}

struct Stopped {
    root: PathBuf,
    state: Decision,
    _guard: File,
}
impl Stopped {
    fn open(root: PathBuf) -> io::Result<Self> {
        let guard = lock(&root, true)?;
        Ok(Self {
            state: Decision::read(&root)?,
            root,
            _guard: guard,
        })
    }
    fn save(&mut self, change: impl FnOnce(&mut Decision)) -> io::Result<()> {
        let mut next = self.state.clone();
        change(&mut next);
        next.save(&self.root)?;
        self.state = next;
        Ok(())
    }
}

/// Even an absent copy cannot have become active before positive
/// retirement. This path cannot be used once retirement has started.
pub fn cancel_disconnected(root: &Path, id: &str) -> io::Result<()> {
    let mut source = Stopped::open(root.canonicalize()?)?;
    let mut m = source
        .state
        .outgoing
        .clone()
        .ok_or_else(|| denied("No pending transfer"))?;
    if m.transfer.id != id
        || m.transfer.from != source.state.ticket.endpoint
        || m.transfer.writer != source.state.ticket.generation
    {
        return Err(denied("Stale transfer"));
    }
    m.transfer
        .cancel("destination unavailable")
        .map_err(denied)?;
    source.save(|d| d.outgoing = None)
}

/// The source and destination are simultaneously mounted for each decision.
/// Neither endpoint can be promoted from a detached backup or an inbox.
pub struct Exchange {
    source: Stopped,
    target: Stopped,
}
impl Exchange {
    pub fn begin(from: &Path, to: &Path, proposal: String) -> io::Result<Self> {
        if proposal.is_empty() {
            return Err(denied("Describe the destination before stopping work"));
        }
        let mut pair = Self::open(from, to, true)?;
        let old = &pair.source.state;
        // A cancellation with disconnected media, or power loss just after
        // a return grant, can leave a stale reservation at the other end.
        if old.may_write()
            && pair.target.state.incoming.as_ref().is_some_and(|i| {
                i.transfer.from == old.ticket.endpoint
                    && i.transfer.to == pair.target.state.ticket.endpoint
                    && (i.transfer.writer == old.ticket.generation
                        || old.granted.as_ref().is_some_and(|grant| {
                            grant.return_plan.is_some() && grant.transfer.id == i.transfer.id
                        }))
            })
        {
            pair.target.save(|d| d.incoming = None)?;
        }
        let new = &pair.target.state;
        if !old.may_write() || new.may_write() || new.incoming.is_some() {
            return Err(denied(
                "Only the current writer can start an exchange into a dormant destination",
            ));
        }
        if new.ticket.generation.0 != 0 {
            let Some(retired) = new.outgoing.as_ref() else {
                return Err(denied("Destination retirement missing"));
            };
            if retired.transfer.state != TransferState::WriterRetired
                || new.ticket.generation >= old.ticket.generation
                || retired.transfer.from != new.ticket.endpoint
                || retired.transfer.writer != new.ticket.generation
            {
                return Err(denied("The destination may hold newer work"));
            }
        }
        let transfer = Transfer::propose(
            &nonce()?,
            &old.ticket.endpoint,
            &new.ticket.endpoint,
            old.ticket.generation,
        )
        .map_err(denied)?;
        let movement = Move {
            transfer,
            proposal,
            retired_on: None,
            approval: None,
            return_plan: None,
        };
        // Step one disallows any further opening of the current writer, even
        // when the process dies before the destination records the proposal.
        pair.source.save(|d| d.outgoing = Some(movement.clone()))?;
        pair.target.save(|d| d.incoming = Some(movement))?;
        Ok(pair)
    }
    fn open(from: &Path, to: &Path, create: bool) -> io::Result<Self> {
        let from = from.canonicalize()?;
        let to = to.canonicalize()?;
        if from.starts_with(&to)
            || to.starts_with(&from)
            || from
                .ancestors()
                .skip(1)
                .chain(to.ancestors().skip(1))
                .any(|dir| dir.join(CONTROL).exists())
        {
            return Err(denied("Use two disjoint Cell directories"));
        }
        let source = Stopped::open(from)?;
        if create && !to.join(CONTROL).try_exists()? {
            if !source.state.may_write() || fs::read_dir(&to)?.next().is_some() {
                return Err(denied("Choose an empty destination and an active source"));
            }
            init(&to, Some(&source.state.ticket.lineage))?;
        }
        let target = Stopped::open(to)?;
        if source.state.ticket.lineage != target.state.ticket.lineage
            || source.state.ticket.endpoint == target.state.ticket.endpoint
        {
            return Err(denied("These are unrelated Cells or a duplicate endpoint"));
        }
        Ok(Self { source, target })
    }

    pub fn resume(from: &Path, to: &Path, id: &str) -> io::Result<Self> {
        let pair = Self::open(from, to, false)?;
        let m = pair.movement()?;
        if m.transfer.id != id
            || m.transfer.from != pair.source.state.ticket.endpoint
            || m.transfer.writer != pair.source.state.ticket.generation
            || m.transfer.to != pair.target.state.ticket.endpoint
            || pair.target.state.ticket.generation >= m.transfer.writer
        {
            return Err(denied("Stale generation or proposal for another host"));
        }
        if let Some(i) = &pair.target.state.incoming
            && (i.transfer.id != id
                || i.proposal != m.proposal
                || i.transfer.from != m.transfer.from
                || i.transfer.to != m.transfer.to
                || i.transfer.writer != m.transfer.writer)
        {
            return Err(denied("The two exchange records disagree"));
        }
        Ok(pair)
    }

    pub fn source(&self) -> &Path {
        &self.source.root
    }
    pub fn target(&self) -> &Path {
        &self.target.root
    }
    pub fn movement(&self) -> io::Result<&Move> {
        self.source
            .state
            .outgoing
            .as_ref()
            .ok_or_else(|| denied("No outgoing exchange on this Cell"))
    }
    pub fn seal(&mut self, verified: Verified) -> io::Result<()> {
        let mut m = self.movement()?.clone();
        m.transfer.snapshot(verified).map_err(denied)?;
        self.target.save(|d| d.incoming = Some(m.clone()))?;
        self.source.save(|d| d.outgoing = Some(m))
    }
    fn matched(&self, verified: &Verified) -> io::Result<Move> {
        let m = self.movement()?;
        let incoming = self
            .target
            .state
            .incoming
            .as_ref()
            .ok_or_else(|| denied("No verified incoming copy"))?;
        if m.transfer.snapshot.as_ref() != Some(verified)
            || incoming.transfer.snapshot.as_ref() != Some(verified)
            || incoming.transfer.state != TransferState::SnapshotTaken
            || self.target.state.may_write()
        {
            return Err(denied("Restored save does not match both writer decisions"));
        }
        Ok(m.clone())
    }
    pub fn retire(&mut self, verified: &Verified, boot: &str) -> io::Result<()> {
        if boot.is_empty() {
            return Err(denied("Unknown retirement boot"));
        }
        let mut m = self.matched(verified)?;
        m.transfer.begin_retirement().map_err(denied)?;
        self.source.save(|d| d.outgoing = Some(m.clone()))?;
        m.transfer.retire().map_err(denied)?;
        m.retired_on = Some(boot.to_owned());
        self.source.save(|d| d.outgoing = Some(m))
    }
    pub fn confirm_retirement(&self, verified: &Verified) -> io::Result<()> {
        let m = self.matched(verified)?;
        if m.retired_on.is_none()
            || m.transfer.state != TransferState::WriterRetired
            || Decision::read(self.source())? != self.source.state
            || Decision::read(self.target())? != self.target.state
        {
            return Err(denied(
                "Retirement is uncertain. Keep both copies read-only.",
            ));
        }
        Ok(())
    }
    pub fn redirect(
        &mut self,
        verified: &Verified,
        proposal: String,
        boot: &str,
    ) -> io::Result<()> {
        self.confirm_retirement(verified)?;
        if self.movement()?.return_plan.is_some() || proposal.is_empty() || boot.is_empty() {
            return Err(denied(
                "A return needs one new host proposal and a powered-off exchange",
            ));
        }
        let mut m = self.movement()?.clone();
        m.return_plan = Some(proposal);
        m.retired_on = Some(boot.into());
        self.source.save(|d| d.outgoing = Some(m))
    }
    pub fn receiving_root(&self) -> io::Result<&Path> {
        Ok(if self.movement()?.return_plan.is_some() {
            self.source()
        } else {
            self.target()
        })
    }
    pub fn grant(&mut self, verified: Verified, approval: String) -> io::Result<Ticket> {
        if approval.len() != 96 || !approval.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(denied("Missing exchange approval"));
        }
        regular(&self.receiving_root()?.join("lince.db"))?;
        self.confirm_retirement(&verified)?;
        let mut m = self.movement()?.clone();
        m.transfer.accept(verified).map_err(denied)?;
        m.approval = Some(approval);
        if m.return_plan.is_some() {
            std::mem::swap(&mut m.transfer.from, &mut m.transfer.to);
            self.source.save(|d| {
                d.ticket.generation = m.transfer.writer;
                d.outgoing = None;
                d.incoming = None;
                d.granted = Some(m);
            })?;
            // The grant is already durable and the other end remains
            // blocked. begin can finish cleanup if the drive goes away.
            let _ = self.target.save(|d| d.incoming = None);
            return Ok(self.source.state.ticket.clone());
        }
        self.target.save(|d| {
            d.ticket.generation = m.transfer.writer;
            d.outgoing = None;
            d.incoming = None;
            d.granted = Some(m);
        })?;
        Ok(self.target.state.ticket.clone())
    }
    pub fn cancel(&mut self) -> io::Result<()> {
        let mut m = self.movement()?.clone();
        m.transfer
            .cancel("exchange cancelled by owner")
            .map_err(denied)?;
        self.target.save(|d| d.incoming = None)?;
        self.source.save(|d| d.outgoing = None)
    }
}
