//! Writing one accepted revision, recovering an interrupted write, and preparing a handoff.
//!
//! **The sequence.** [`Session::save_revision`] freezes the draft, gathers the changed sources,
//! builds a snapshot and hands it to `lince_ailuros_package`, which writes a temporary sibling of
//! the destination, syncs it, reopens and validates the candidate with its own reader, rechecks
//! the destination identity against the [`Expectation`] the caller stated, replaces it with a
//! same-directory rename and syncs the directory. Only then is the receipt recorded. A refusal at
//! any step publishes nothing: before the replacement the original survives, after a confirmed
//! durable replacement the new snapshot survives, and at an uncertain boundary
//! [`Session::reconcile`] identifies the complete surviving snapshot by digest before anything is
//! retried.
//!
//! **Written is not accepted.** A caller that publishes the snapshot somewhere else after it is
//! written — the interface stages it in a scratch directory and hands the bytes to a write grant
//! — splits the save in two: [`Session::prepare_revision`] writes and validates the candidate and
//! adopts nothing, and [`Session::adopt_prepared`] adopts it once the place it is published to has
//! accepted those very bytes. A destination that refuses them leaves the base, the exported
//! revision and every unsaved source exactly as they were. [`Session::save_revision`] is the two
//! in one call, for a destination this process writes itself.
//!
//! **Serialization is not adoption.** A snapshot can be written perfectly and still not be
//! adoptable: an unresolved dependency, a control obligation with no tested replacement, a missing
//! independent procedure. That is [`SaveOutcome::Blocked`] — the receipt is real, the bytes are
//! durable, [`Session::exported`] advances, [`Session::base`] does not, and editing stays
//! available. An unfinished design may be saved with visible findings; what it may not do is claim
//! to be accepted.
//!
//! **Authority never travels.** A grant to read a dropped project does not imply authority to
//! overwrite it, which is why [`Expectation`] must state what the caller expects to replace. A
//! handoff carries sources, evidence and notices; it carries no account, no key and no live
//! authority over any device ([`Handoff::live_authority`] is always false).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use lince_ailuros_package::write::{self, Member, Snapshot};
use lince_ailuros_package::{Error as PackageError, PackagePath};

use super::{Session, revision_of};
use crate::check::Status;
use crate::dependencies::{Blocked, Obligation};
use crate::objects::{Discipline, ObjectRef};
use crate::session::Conflict;
use crate::{Error, ProjectId, RevisionId};

/// What the caller expects to replace at the destination.
pub type Expectation = lince_ailuros_package::write::Expectation;
/// What one durable write published: project, revision and the digest of the archive bytes.
pub type Receipt = lince_ailuros_package::write::Receipt;

/// What a save did.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveOutcome {
    /// The revision was written and adopted.
    Saved {
        /// Project, revision and archive digest.
        receipt: Receipt,
        /// The revision that was issued.
        revision: RevisionId,
    },
    /// Serialization succeeded; adoption did not. Editing stays available.
    Blocked {
        /// The receipt of the bytes that were written, when they were.
        receipt: Option<Receipt>,
        /// Every operation that cannot be adopted, and the dependency responsible.
        blocked: Vec<Blocked>,
    },
    /// Nothing was written: the destination holds something this save may not replace.
    Conflicted(Conflict),
}

impl SaveOutcome {
    /// The receipt, when one was issued.
    pub fn receipt(&self) -> Option<&Receipt> {
        match self {
            SaveOutcome::Saved { receipt, .. } => Some(receipt),
            SaveOutcome::Blocked { receipt, .. } => receipt.as_ref(),
            SaveOutcome::Conflicted(_) => None,
        }
    }
}

/// What [`Session::prepare_revision`] did.
#[derive(Clone, Debug, PartialEq)]
pub enum Prepared {
    /// The snapshot is written and validated where it was staged. Nothing is adopted until
    /// [`Session::adopt_prepared`] is given this receipt.
    Written {
        /// Project, revision and archive digest of the staged snapshot.
        receipt: Receipt,
        /// The revision the snapshot carries.
        revision: RevisionId,
        /// The kept results whose frozen input digests no longer match the sources this
        /// snapshot carries. Generated files stay with their earlier revisions.
        stale: Vec<ObjectRef>,
    },
    /// Nothing was written: the place holds something this save may not replace.
    Conflicted(Conflict),
}

/// What survived an interrupted write, judged against the receipt this session last recorded.
#[derive(Clone, Debug, PartialEq)]
pub enum Reconciled {
    /// The destination holds the snapshot this session wrote. Nothing to retry.
    DestinationIsOurs(Receipt),
    /// The destination holds a complete snapshot that is not the one this session last wrote.
    /// Both receipts are given so a builder chooses rather than guesses.
    DestinationIsOlder {
        /// What the destination actually holds.
        destination: Receipt,
        /// What this session last wrote.
        pending: Receipt,
    },
    /// No complete snapshot could be identified at the destination itself. The surviving snapshot
    /// is named by digest, and nothing is deleted or promoted automatically.
    Indeterminate {
        /// The digest, or the place, of the complete snapshot that does survive.
        surviving: String,
    },
}

/// Who a handoff is for, and what they do *not* have.
///
/// The flags are what the recipient is missing, stated positively: a handoff is only meaningful if
/// every required operation is checked against its original criteria with the optional services,
/// local libraries and access tokens actually absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient {
    /// Who the delivery is for. Never a path or an account.
    pub id: String,
    /// The operations they must be able to perform.
    pub operations: Vec<String>,
    /// Whether optional vendor services are available to them.
    pub services: bool,
    /// Whether the original machine's local libraries are available to them.
    pub local_libraries: bool,
    /// Whether any access token travels. A handoff never needs one.
    pub tokens: bool,
}

/// One required operation, checked against its original criteria.
#[derive(Clone, Debug, PartialEq)]
pub struct OperationCheck {
    /// The operation.
    pub operation: String,
    /// What the recipient would find: passed, failed, inconclusive, blocked or unrun.
    pub status: Status,
    /// Why, when it is not a pass.
    pub reason: Option<String>,
}

/// A delivery prepared from the accepted sources.
#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    /// The project identity the recipient receives.
    pub project: ProjectId,
    /// The exact revision the delivery describes.
    pub revision: RevisionId,
    /// The package paths that travel.
    pub include: Vec<String>,
    /// The dependency items whose payloads must not travel. A payload is identified by its
    /// inventory item, not by a path, because the inventory is what records the restriction.
    pub exclude: Vec<String>,
    /// The notices that must travel with what does ship.
    pub notices: Vec<Obligation>,
    /// Every operation that cannot be adopted from this delivery.
    pub blocked: Vec<Blocked>,
    /// Every required operation, checked against its original criteria.
    pub operations: Vec<OperationCheck>,
    /// The requirements' unknowns and conflicts, shown before the build is accepted. A build
    /// with a conflict is not accepted ([`crate::requirements::Review::accepts`]).
    pub requirements: crate::requirements::Review,
    /// Always false. A snapshot, a result, a rollback, a restored session or a shared file cannot
    /// activate a device; explicit installation, enrollment and physical activation have their own
    /// authorization and evidence.
    pub live_authority: bool,
}

impl Session {
    /// Validate the proposed snapshot, compare its base with the destination and return a receipt.
    ///
    /// Independence and acceptance are evaluated separately from successful serialization: a
    /// snapshot that writes perfectly and cannot be adopted comes back
    /// [`SaveOutcome::Blocked`] with its receipt, and the session keeps editing.
    pub fn save_revision(&mut self, to: &Path, expect: Expectation) -> Result<SaveOutcome, Error> {
        match self.prepare_revision(to, expect)? {
            Prepared::Conflicted(conflict) => Ok(SaveOutcome::Conflicted(conflict)),
            Prepared::Written { receipt, .. } => self.adopt_prepared(&receipt),
        }
    }

    /// Write and validate the snapshot of the current sources at `to`, and adopt nothing.
    ///
    /// The first half of [`Session::save_revision`], for a caller that publishes the bytes
    /// somewhere else afterwards. [`Session::base`], [`Session::exported`] and
    /// [`Session::unsaved`] stay as they were until [`Session::adopt_prepared`] is given the
    /// returned receipt, so a destination that refuses the bytes discards no local edit and
    /// claims no revision. A later preparation replaces this one.
    pub fn prepare_revision(&mut self, to: &Path, expect: Expectation) -> Result<Prepared, Error> {
        self.refuse_unreconciled()?;
        self.freeze_draft()?;
        self.scene_travels()?;
        // The journal names this scene revision together with exactly the sources it saves.
        self.journal_staged("save")?;
        let stale = self.stale_evidence();
        let members = self.publishable_members();
        let revision = self.revision_to_issue(&members);
        let snapshot = self.snapshot_of(&revision, &members)?;
        if let Some(conflict) = self.same_identity_other_content(to, &expect) {
            return Ok(Prepared::Conflicted(conflict));
        }
        // The intent is durable before any byte is written, so a crash in the write leaves a
        // draft that knows which revision it was saving.
        self.begin_save(&revision)?;
        let receipt = match write::write_snapshot(&snapshot, to, &expect, self.limits) {
            Ok(receipt) => receipt,
            Err(PackageError::DestinationConflict { expected: _, found }) => {
                // Refused before any byte reached the destination: nothing is in flight.
                self.pending_save = None;
                self.write_state()?;
                return Ok(Prepared::Conflicted(Conflict::Destination {
                    project: self.project.clone(),
                    revision,
                    digest: found,
                }));
            }
            Err(error) => return Err(Error::Package(error.to_string())),
        };
        self.pending_receipt = Some(receipt.clone());
        self.wrote_save(&receipt)?;
        let adoption = self.verified_review().releasable(&revision);
        self.prepared = Some((receipt.clone(), revision.clone(), members, adoption));
        self.prepared_at = Some(self.store.seen());
        Ok(Prepared::Written {
            receipt,
            revision,
            stale,
        })
    }

    /// Adopt the snapshot [`Session::prepare_revision`] last wrote, now that the place it was
    /// published to has accepted exactly those bytes.
    ///
    /// The members adopted are the ones the snapshot holds, not the draft as it is now: a source
    /// edited while the bytes were on their way stays unsaved. A receipt that is not the last
    /// prepared one is refused and adopts nothing, so an older or foreign write can never move
    /// the base.
    pub fn adopt_prepared(&mut self, receipt: &Receipt) -> Result<SaveOutcome, Error> {
        let (receipt, revision, members, adoption) = match self.prepared.take() {
            Some(prepared) if prepared.0 == *receipt => prepared,
            other => {
                self.prepared = other;
                return Err(Error::Refused(format!(
                    "revision {} · digest {} is not the snapshot this session prepared last, so \
                     nothing was adopted; save the revision again",
                    receipt.revision, receipt.sha256
                )));
            }
        };
        self.exported = Some(revision.clone());
        self.exported_members = members;
        if !self.history.contains(&revision) {
            self.history.push(revision.clone());
        }
        // The exported revision and the journal head are tracked apart: the head moves with
        // every edit, the export only here.
        self.exported_at = self.prepared_at.take();
        let outcome = match adoption {
            Ok(()) => {
                self.base = Some(revision.clone());
                SaveOutcome::Saved {
                    receipt,
                    revision: revision.clone(),
                }
            }
            Err(blocked) => SaveOutcome::Blocked {
                receipt: Some(receipt),
                blocked,
            },
        };
        let members = self.exported_members.clone();
        self.adopted_save(&revision, &members)?;
        Ok(outcome)
    }

    /// [`Session::save_revision`], stopped at one of the four points the Record names.
    ///
    /// The session-level seam over [`write::write_snapshot_interrupted`]. It is public because the
    /// interface driver that exercises `package_recovery` lives in another crate. Nothing is
    /// adopted, whatever point the write stopped at: [`Session::base`], [`Session::exported`] and
    /// every staged edit stay exactly as they were, so an interrupted export never discards a
    /// local edit. The staged receipt is remembered, so [`Session::reconcile`] can say afterwards
    /// whether the destination holds it, and a retry with the expectation that matches what
    /// survived writes the same revision again.
    pub fn save_revision_interrupted(
        &mut self,
        to: &Path,
        expect: Expectation,
        at: write::Interrupt,
    ) -> Result<write::Outcome, Error> {
        self.refuse_unreconciled()?;
        self.freeze_draft()?;
        self.scene_travels()?;
        self.journal_staged("save")?;
        let members = self.publishable_members();
        let revision = self.revision_to_issue(&members);
        let snapshot = self.snapshot_of(&revision, &members)?;
        self.begin_save(&revision)?;
        let outcome = write::write_snapshot_interrupted(&snapshot, to, &expect, self.limits, at)
            .map_err(|error| match error {
                PackageError::DestinationConflict { found, .. } => {
                    Error::Conflict(Conflict::Destination {
                        project: self.project.clone(),
                        revision: revision.clone(),
                        digest: found,
                    })
                }
                other => Error::Package(other.to_string()),
            })?;
        let receipt = match &outcome {
            write::Outcome::Completed(receipt) => receipt,
            write::Outcome::Interrupted { receipt, .. } => receipt,
        };
        self.pending_receipt = Some(receipt.clone());
        self.wrote_save(receipt)?;
        Ok(outcome)
    }

    /// The revision a save of the current sources carries.
    ///
    /// Changed contents get a fresh, content-derived revision. Unchanged contents keep the
    /// revision they were opened or last saved at, whatever label an earlier writer gave it, so
    /// saving an untouched design never makes it look like a new one.
    fn revision_to_issue(&self, members: &BTreeMap<String, super::Staged>) -> RevisionId {
        match &self.exported {
            Some(revision) if members == &self.exported_members => revision.clone(),
            _ => revision_of(&self.project, &self.entry, members),
        }
    }

    /// The conflict when the destination carries the project and revision this save expects to
    /// replace, but not the content this session holds for that revision.
    ///
    /// The package writer compares identities only. A destination edited by another program, or
    /// written by another installation under the same labels, carries the expected identity and
    /// different bytes, and replacing it would discard that work without anyone choosing to.
    fn same_identity_other_content(&self, to: &Path, expect: &Expectation) -> Option<Conflict> {
        let expected = expect.revision.as_deref()?;
        if self.exported.as_ref().map(|revision| revision.0.as_str()) != Some(expected)
            || !to.is_file()
        {
            return None;
        }
        let mut archive = lince_ailuros_package::read::Archive::open_path(to).ok()?;
        let listed = Session::inspect(&mut archive, self.limits).ok()?;
        drop(archive);
        self.conflict_with(&listed).map(|conflict| match conflict {
            Conflict::Destination {
                project, revision, ..
            } => Conflict::Destination {
                project,
                revision,
                digest: std::fs::read(to)
                    .map(|bytes| super::sha256_hex(&bytes))
                    .unwrap_or_else(|error| error.to_string()),
            },
            other => other,
        })
    }

    /// Keep a byte-for-byte copy of the saved snapshot for transport.
    ///
    /// The copy is built from the members as they were last written, not from the working draft,
    /// so its manifest and therefore its archive bytes are identical to the saved snapshot's. Any
    /// edit made since is listed separately by [`Session::unsaved`] and travels in no copy.
    pub fn save_copy(&self, to: &Path) -> Result<Receipt, Error> {
        let Some(revision) = self.exported.clone() else {
            return Err(Error::Refused(
                "nothing has been saved yet, so there is no snapshot to copy".to_owned(),
            ));
        };
        let snapshot = self.snapshot_of(&revision, &self.exported_members)?;
        write::write_snapshot(&snapshot, to, &Expectation::absent(), self.limits)
            .map_err(|error| Error::Package(error.to_string()))
    }

    /// Write a distinct, reviewable recipient snapshot without adopting a revision,
    /// changing the draft, or granting the recipient any of the author's authority.
    pub fn save_recipient(&self, to: &Path) -> Result<Receipt, Error> {
        self.save_recipient_with_tools(to, false)
    }

    pub fn save_recipient_with_tools(&self, to: &Path, bundle: bool) -> Result<Receipt, Error> {
        let copy = self.recipient_with_tools(bundle);
        if !copy.refusals.is_empty() {
            return Err(Error::Refused(format!(
                "Resolve the recipient references before sharing · {}", copy.refusals.join(" · ")
            )));
        }
        let revision = revision_of(&self.project, &self.entry, &copy.members);
        let snapshot = self.snapshot_of(&revision, &copy.members)?;
        write::write_snapshot(&snapshot, to, &Expectation::absent(), self.limits)
            .map_err(|error| Error::Package(error.to_string()))
    }

    /// The sources edited since the last save, which belong to no copy of it.
    pub fn unsaved(&self) -> Vec<String> {
        let stale = self.stale_derivations();
        let mut out: Vec<String> = self
            .staged
            .iter()
            .filter(|(path, staged)| {
                !stale.contains_key(*path) && self.exported_members.get(*path) != Some(*staged)
            })
            .map(|(path, _)| path.clone())
            .collect();
        for path in self.exported_members.keys() {
            if !self.staged.contains_key(path) || stale.contains_key(path) {
                out.push(path.clone());
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Reconcile the destination against the receipt this session last recorded.
    ///
    /// Call this after a crash, before retrying a save. It names the complete surviving snapshot
    /// by digest and deletes nothing: at an uncertain boundary the right answer is to say which
    /// snapshot survived, not to pick one.
    pub fn reconcile(&mut self, to: &Path) -> Result<Reconciled, Error> {
        // Whatever it finds, the builder has now been told what survived; a retry may follow.
        self.unreconciled = false;
        let recovery = match write::recover(to, self.limits) {
            Ok(recovery) => recovery,
            Err(PackageError::Indeterminate(at)) => {
                return Ok(Reconciled::Indeterminate { surviving: at });
            }
            Err(error) => return Err(Error::Package(error.to_string())),
        };
        if recovery.surviving_at.as_path() != to {
            return Ok(Reconciled::Indeterminate {
                surviving: recovery.surviving.sha256,
            });
        }
        match self.pending_receipt.clone() {
            Some(pending) if pending == recovery.surviving => {
                Ok(Reconciled::DestinationIsOurs(recovery.surviving))
            }
            Some(pending) => Ok(Reconciled::DestinationIsOlder {
                destination: recovery.surviving,
                pending,
            }),
            None => Ok(Reconciled::DestinationIsOurs(recovery.surviving)),
        }
    }

    /// Check the recipient's permissions and select a delivery.
    ///
    /// Every required operation is checked against its original criteria with the recipient's
    /// missing services, libraries and tokens taken into account. A withheld required dependency
    /// names the affected operation and blocks adoption; editing stays available either way, and
    /// the previous release stays usable because nothing here touches it.
    pub fn prepare_handoff(&self, recipient: &Recipient) -> Result<Handoff, Error> {
        if recipient.id.trim().is_empty() {
            return Err(Error::Refused(
                "a handoff needs a recipient; a delivery to nobody is not a delivery".to_owned(),
            ));
        }
        if recipient.tokens {
            return Err(Error::Refused(format!(
                "the delivery for {} would carry an access token; a handoff needs none, and a \
                 shared file cannot be allowed to grant access",
                recipient.id
            )));
        }
        let verified = self.verified_review();
        let shared = verified.shareable();
        let mut exclude = shared.excluded.clone();
        let copy = self.recipient_projection(false, recipient.local_libraries, &verified, shared);
        if !copy.refusals.is_empty() {
            return Err(Error::Refused(format!("Resolve the recipient references before handing off · {}", copy.refusals.join(" · "))));
        }
        let revision = revision_of(&self.project, &self.entry, &copy.members);
        let portable = verified.for_delivery(&copy.members);
        let blocked = match portable.releasable(&revision) {
            Ok(()) => Vec::new(),
            Err(blocked) => blocked,
        };
        let report = self.check(None)?;
        let mut operations = Vec::new();
        for operation in &recipient.operations {
            let counts = report.counts_for(operation);
            let affected: Vec<&Blocked> = blocked
                .iter()
                .filter(|one| &one.operation == operation)
                .collect();
            let (status, reason) = if let Some(one) = affected.first() {
                let detail = if recipient.services {
                    format!(
                        "{one}; the recipient's optional services do not satisfy the independence \
                         test, which must pass without them"
                    )
                } else {
                    one.to_string()
                };
                (Status::Blocked, Some(detail))
            } else if copy.needs_review.iter().any(|one| one == operation) {
                (
                    Status::Blocked,
                    Some(format!(
                        "{operation} depends on a payload this copy excludes, so it needs review \
                         before it can be adopted"
                    )),
                )
            } else if counts.required == 0 {
                (
                    Status::Unrun,
                    Some(format!("no check is mapped to {operation}")),
                )
            } else if counts.blocked > 0 {
                (
                    Status::Blocked,
                    Some(format!("{} check(s) cannot start", counts.blocked)),
                )
            } else if counts.unrun > 0 {
                (
                    Status::Unrun,
                    Some(format!(
                        "{} check(s) have not run for {revision}",
                        counts.unrun
                    )),
                )
            } else if counts.failed > 0 {
                (
                    Status::Failed,
                    Some(format!(
                        "{} check(s) report a measured difference",
                        counts.failed
                    )),
                )
            } else if counts.inconclusive > 0 {
                (
                    Status::Inconclusive,
                    Some(format!(
                        "{} check(s) ran and could not decide",
                        counts.inconclusive
                    )),
                )
            } else {
                (Status::Passed, None)
            };
            operations.push(OperationCheck {
                operation: operation.clone(),
                status,
                reason,
            });
        }
        let include = copy.members.into_keys().collect();
        exclude.extend(copy.withheld.into_iter().map(|(_, item)| item));
        exclude.sort();
        exclude.dedup();
        Ok(Handoff {
            project: self.project.clone(),
            revision,
            include,
            exclude,
            notices: copy.notices,
            blocked,
            operations,
            requirements: self.requirement_review()?,
            live_authority: false,
        })
    }

    /// Publish any queued draft edits so the snapshot describes exactly one accepted revision.
    ///
    /// A recoverable local draft is kept distinct from a saved snapshot, so this is the one point
    /// at which the two meet: whatever the draft holds becomes part of the revision, and the draft
    /// is re-held over the new head.
    fn freeze_draft(&mut self) -> Result<(), Error> {
        if self.draft.is_empty() {
            return Ok(());
        }
        self.draft.publish(&mut self.store).map_err(|refusal| {
            Error::Refused(format!("the draft could not be frozen: {refusal:?}"))
        })?;
        self.store.commit()?;
        self.draft.rehold(&self.store);
        Ok(())
    }

    /// Rechecks every kept result's input digests against the sources staged now: a result run
    /// on a frozen draft stays current only while every file it read still has the digest it
    /// read. Those that do not are returned, in reference order.
    pub fn stale_evidence(&self) -> Vec<ObjectRef> {
        self.stale_against(&self.staged)
    }

    /// [`Session::stale_evidence`] against the members last saved, which is what
    /// [`Session::save_copy`] writes.
    pub fn exported_stale_evidence(&self) -> Vec<ObjectRef> {
        self.stale_against(&self.exported_members)
    }

    /// Every kept result stale against `members`: a file or field it read moved, or a result it
    /// consumed is stale ([`Session::stale_results`]).
    fn stale_against(&self, members: &BTreeMap<String, super::Staged>) -> Vec<ObjectRef> {
        self.stale_in(members)
    }

    /// Make the scene design travel: `assembly/scene.json` is the encoding of exactly the design
    /// the journal holds when the revision is cut.
    ///
    /// Every scene edit already restages it ([`super::Edit::Scene`]); this re-encodes after the
    /// draft is frozen, so nothing published by another route is left behind. What version 1
    /// cannot carry is refused by name and nothing is written ([`crate::scene::write`]). A scene
    /// this build only preserves (a newer schema) was never read into the design, is never edited
    /// and travels exactly as it arrived; a blank design with no scene source adds none.
    fn scene_travels(&mut self) -> Result<(), Error> {
        let path = crate::scene::PATH;
        let current = match self.staged.get(path) {
            Some(staged) if !self.registry.support(path, &staged.bytes).writable() => {
                return Ok(());
            }
            Some(staged) => Some(staged.bytes.clone()),
            None if crate::scene::is_blank(self.store.document()) => return Ok(()),
            None => None,
        };
        let bytes = crate::scene::write(self.store.document())?;
        if current.as_ref() != Some(&bytes) {
            let role = self.registry.role_of(path);
            self.put_staged(path, super::Staged::new(bytes, role));
        }
        Ok(())
    }

    /// The snapshot of a given member set at `revision`.
    fn snapshot_of(
        &self,
        revision: &RevisionId,
        members: &BTreeMap<String, super::Staged>,
    ) -> Result<Snapshot, Error> {
        self.snapshot_with(&self.entry, revision, members)
    }

    /// The snapshot of `members` at `revision`, whose primary design is `entry`.
    pub(super) fn snapshot_with(
        &self,
        entry: &str,
        revision: &RevisionId,
        members: &BTreeMap<String, super::Staged>,
    ) -> Result<Snapshot, Error> {
        if members.is_empty() {
            return Err(Error::Refused(
                "a blank draft has no source to pack yet".to_owned(),
            ));
        }
        if let Some((path, reason)) = super::derivation::stale(members).first_key_value() {
            return Err(Error::Refused(format!("A stale output cannot enter revision {revision} · {path} · {reason}")));
        }
        let entry_path = PackagePath::new(entry)?;
        if !members.contains_key(entry) {
            return Err(Error::Refused(format!(
                "the entry {entry} is not among the sources this revision carries"
            )));
        }
        let mut out = BTreeMap::new();
        for (path, staged) in members {
            let key = PackagePath::new(path)?;
            let member = match (&staged.producer, staged.inputs.is_empty()) {
                (Some(producer), false) => {
                    let inputs = staged
                        .inputs
                        .iter()
                        .map(|input| PackagePath::new(input))
                        .collect::<Result<Vec<_>, _>>()?;
                    Member::derived(staged.bytes.clone(), inputs, producer.clone())
                }
                _ => Member::plain(staged.role, staged.bytes.clone()),
            };
            out.insert(key, member);
        }
        Ok(Snapshot {
            project: self.project.0.clone(),
            revision: revision.0.clone(),
            entry: entry_path,
            members: out,
        })
    }

    /// The disciplines whose sources changed since the last save.
    ///
    /// What a save shows a builder before it writes: exactly which sources travel.
    pub fn changed_disciplines(&self) -> BTreeSet<Discipline> {
        self.unsaved()
            .iter()
            .filter_map(|path| crate::objects::discipline_of(path))
            .collect()
    }
}
