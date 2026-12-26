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

pub type Expectation = lince_ailuros_package::write::Expectation;
pub type Receipt = lince_ailuros_package::write::Receipt;

#[derive(Clone, Debug, PartialEq)]
pub enum SaveOutcome {
    Saved {
        receipt: Receipt,
        revision: RevisionId,
    },
    Blocked {
        receipt: Option<Receipt>,
        blocked: Vec<Blocked>,
    },
    Conflicted(Conflict),
}

impl SaveOutcome {
    pub fn receipt(&self) -> Option<&Receipt> {
        match self {
            SaveOutcome::Saved { receipt, .. } => Some(receipt),
            SaveOutcome::Blocked { receipt, .. } => receipt.as_ref(),
            SaveOutcome::Conflicted(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Prepared {
    Written {
        receipt: Receipt,
        revision: RevisionId,
        stale: Vec<ObjectRef>,
    },
    Conflicted(Conflict),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reconciled {
    DestinationIsOurs(Receipt),
    DestinationIsOlder {
        destination: Receipt,
        pending: Receipt,
    },
    Indeterminate {
        surviving: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recipient {
    pub id: String,
    pub operations: Vec<String>,
    pub services: bool,
    pub local_libraries: bool,
    pub tokens: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OperationCheck {
    pub operation: String,
    pub status: Status,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    pub project: ProjectId,
    pub revision: RevisionId,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub notices: Vec<Obligation>,
    pub blocked: Vec<Blocked>,
    pub operations: Vec<OperationCheck>,
    pub requirements: crate::requirements::Review,
    pub live_authority: bool,
}

impl Session {
    pub fn save_revision(&mut self, to: &Path, expect: Expectation) -> Result<SaveOutcome, Error> {
        match self.prepare_revision(to, expect)? {
            Prepared::Conflicted(conflict) => Ok(SaveOutcome::Conflicted(conflict)),
            Prepared::Written { receipt, .. } => self.adopt_prepared(&receipt),
        }
    }

    pub fn prepare_revision(&mut self, to: &Path, expect: Expectation) -> Result<Prepared, Error> {
        self.refuse_unreconciled()?;
        self.freeze_draft()?;
        self.scene_travels()?;
        self.journal_staged("save")?;
        let stale = self.stale_evidence();
        let members = self.publishable_members();
        let revision = self.revision_to_issue(&members);
        let snapshot = self.snapshot_of(&revision, &members)?;
        if let Some(conflict) = self.same_identity_other_content(to, &expect) {
            return Ok(Prepared::Conflicted(conflict));
        }
        self.begin_save(&revision)?;
        let receipt = match write::write_snapshot(&snapshot, to, &expect, self.limits) {
            Ok(receipt) => receipt,
            Err(PackageError::DestinationConflict { expected: _, found }) => {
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
        self.record_saved(&revision, &members, &BTreeMap::new())?;
        self.exported = Some(revision.clone());
        self.exported_members = members;
        if !self.history.contains(&revision) {
            self.history.push(revision.clone());
        }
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
        self.pending_save = None;
        self.write_state()?;
        Ok(outcome)
    }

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

    fn revision_to_issue(&self, members: &BTreeMap<String, super::Staged>) -> RevisionId {
        match &self.exported {
            Some(revision) if members == &self.exported_members => revision.clone(),
            _ => revision_of(&self.project, &self.entry, members),
        }
    }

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

    pub fn reconcile(&mut self, to: &Path) -> Result<Reconciled, Error> {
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

    pub fn stale_evidence(&self) -> Vec<ObjectRef> {
        self.stale_against(&self.staged)
    }

    pub fn exported_stale_evidence(&self) -> Vec<ObjectRef> {
        self.stale_against(&self.exported_members)
    }

    fn stale_against(&self, members: &BTreeMap<String, super::Staged>) -> Vec<ObjectRef> {
        self.stale_in(members)
    }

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

    fn snapshot_of(
        &self,
        revision: &RevisionId,
        members: &BTreeMap<String, super::Staged>,
    ) -> Result<Snapshot, Error> {
        self.snapshot_with(&self.entry, revision, members)
    }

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

    pub fn changed_disciplines(&self) -> BTreeSet<Discipline> {
        self.unsaved()
            .iter()
            .filter_map(|path| crate::objects::discipline_of(path))
            .collect()
    }
}
