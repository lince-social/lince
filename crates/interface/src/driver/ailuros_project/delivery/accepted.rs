//! **The accepted delivery** (19, "Test `workshop_delivery` … Mirror the bottom placement or change
//! the source after review and block publication. Restore the last accepted delivery.").
//!
//! `Publish delivery` takes the delivery `Prepare handoff` reviewed and publishes it only when
//! nothing blocks it ([`super::blocking`], read again at that moment): a part turned onto the
//! other face since review, a source edited since review, a missing or failed inspection, a region
//! with no material, a readback finding or a dependency the review withholds each refuse it by
//! name, write nothing and leave editing available.
//!
//! **One coherent set under `release/`.** A publication stages every generated file of the
//! delivery as a derived member with its inputs and producer ([`Delivery::stage`] decides what may
//! be staged) and, beside them, the record [`RECORD`]: what was accepted, at which revision, from
//! which source digests, the sections the builder reviewed, and the history of every delivery
//! accepted in the project. The files of an earlier accepted delivery that the new one does not
//! carry are removed with it. A refusal part way puts the previous set back exactly as it was.
//! Both families are registered with the project ([`lince_ailuros_project::sources`]), so the set
//! is saved with the project and validated again when it is reopened.
//!
//! **Restore.** `Restore delivery` brings back the last accepted delivery
//! ([`release::last_accepted`] over the record's history): it checks that every file of it still
//! holds its accepted digest under `release/`, and the Delivery panel shows that delivery again
//! in place of a blocked candidate, saying what has changed in the project since. Publishing it
//! again is not needed: it is the published one. Nothing here edits a source.
//!
//! [`Delivery::stage`]: lince_ailuros_project::release::Delivery::stage

use std::cell::RefCell;
use std::collections::BTreeSet;

use lince_ailuros_package::Role;
use lince_ailuros_project::release::{self, Accepted, DIRECTORY};
use lince_ailuros_project::session::{Session, Staged};
use lince_ailuros_project::{ProjectId, RevisionId};

use super::{Prepared, SECTIONS, blocking, current, last};

/// The record of the accepted delivery, beside its files.
pub(crate) const RECORD: &str = "release/delivery.json";
/// The schema the record is written in; the `release-record` family reads it.
pub(crate) const SCHEMA: &str = "ailuros.delivery/1";
/// The producer the record names.
const PUBLISHER: &str = "lince-interface Publish delivery (ailuros.delivery/1)";

thread_local! {
    /// The projects whose Delivery panel shows the accepted delivery rather than a prepared one.
    static SHOWING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Show the accepted delivery in `project`'s Delivery panel, or stop showing it.
pub(crate) fn show(project: &ProjectId, on: bool) {
    SHOWING.with(|showing| {
        let mut showing = showing.borrow_mut();
        if on {
            showing.insert(project.0.clone());
        } else {
            showing.remove(&project.0);
        }
    });
}

/// Whether `project`'s Delivery panel shows the accepted delivery.
pub(crate) fn showing(project: &ProjectId) -> bool {
    SHOWING.with(|showing| showing.borrow().contains(&project.0))
}

/// One published file of the accepted delivery.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct File {
    /// Its path under `release/`.
    pub(crate) path: String,
    /// The digest it was accepted with.
    pub(crate) sha256: String,
    /// The sources it was generated from.
    pub(crate) inputs: Vec<String>,
    /// The tool that generated it.
    pub(crate) producer: String,
    /// The units, origin and process assumptions it was generated under
    /// ([`release::Basis::text`]); empty in a record written before outputs stated one.
    pub(crate) basis: String,
}

/// The record of the accepted delivery, as [`RECORD`] keeps it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Record {
    /// What was delivered, in a builder's words.
    pub(crate) target: String,
    /// The delivery kind.
    pub(crate) kind: String,
    /// The revision whose sources were reviewed.
    pub(crate) revision: RevisionId,
    /// When it was accepted.
    pub(crate) at: String,
    /// The digest of the published set: every file's path and digest.
    pub(crate) digest: String,
    /// The published files.
    pub(crate) files: Vec<File>,
    /// Each reviewed source with its digest at acceptance.
    pub(crate) sources: Vec<(String, String)>,
    /// Each section of the Delivery panel as the builder reviewed it.
    pub(crate) sections: Vec<(String, String)>,
    /// Every delivery accepted in this project, this one last.
    pub(crate) history: Vec<Accepted>,
    /// The exceptions approved for it ([`release::Exception::text`]).
    pub(crate) exceptions: Vec<String>,
}

impl Record {
    /// The record as JSON.
    fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let document = serde_json::json!({
            "schema": SCHEMA,
            "target": self.target,
            "kind": self.kind,
            "revision": self.revision.0,
            "at": self.at,
            "digest": self.digest,
            "files": self.files.iter().map(|f| serde_json::json!({
                "path": f.path,
                "sha256": f.sha256,
                "inputs": f.inputs,
                "producer": f.producer,
                "basis": f.basis,
            })).collect::<Vec<_>>(),
            "sources": self.sources.iter().map(|(path, sha256)| serde_json::json!({
                "path": path,
                "sha256": sha256,
            })).collect::<Vec<_>>(),
            "sections": self.sections.iter().map(|(name, text)| serde_json::json!({
                "name": name,
                "text": text,
            })).collect::<Vec<_>>(),
            "history": self.history.iter().map(|a| serde_json::json!({
                "revision": a.revision.0,
                "digest": a.digest,
                "at": a.at,
            })).collect::<Vec<_>>(),
            "exceptions": self.exceptions,
        });
        let mut bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Read a record, naming the first field that is missing or of the wrong kind.
    fn from_bytes(bytes: &[u8]) -> Result<Record, String> {
        let document: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|e| format!("{RECORD} does not read: {e}"))?;
        let text = |value: &serde_json::Value, field: &str| -> Result<String, String> {
            value
                .get(field)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("{RECORD} has no text {field:?}"))
        };
        let list = |field: &str| -> Result<Vec<serde_json::Value>, String> {
            document
                .get(field)
                .and_then(serde_json::Value::as_array)
                .cloned()
                .ok_or_else(|| format!("{RECORD} has no list {field:?}"))
        };
        if text(&document, "schema")? != SCHEMA {
            return Err(format!("{RECORD} is not an {SCHEMA} record"));
        }
        let mut files = Vec::new();
        for file in list("files")? {
            let inputs = file
                .get("inputs")
                .and_then(serde_json::Value::as_array)
                .ok_or_else(|| format!("{RECORD}: a file has no inputs"))?
                .iter()
                .map(|input| {
                    input
                        .as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| format!("{RECORD}: an input is not a path"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            files.push(File {
                path: text(&file, "path")?,
                sha256: text(&file, "sha256")?,
                inputs,
                producer: text(&file, "producer")?,
                // A record written before outputs stated a basis still reads.
                basis: file
                    .get("basis")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
        let mut sources = Vec::new();
        for source in list("sources")? {
            sources.push((text(&source, "path")?, text(&source, "sha256")?));
        }
        let mut sections = Vec::new();
        for section in list("sections")? {
            sections.push((text(&section, "name")?, text(&section, "text")?));
        }
        let mut history = Vec::new();
        for accepted in list("history")? {
            history.push(Accepted {
                revision: RevisionId(text(&accepted, "revision")?),
                digest: text(&accepted, "digest")?,
                at: text(&accepted, "at")?,
            });
        }
        Ok(Record {
            target: text(&document, "target")?,
            kind: text(&document, "kind")?,
            revision: RevisionId(text(&document, "revision")?),
            at: text(&document, "at")?,
            digest: text(&document, "digest")?,
            files,
            sources,
            sections,
            history,
            exceptions: match document.get("exceptions") {
                None => Vec::new(),
                Some(list) => list
                    .as_array()
                    .ok_or_else(|| format!("{RECORD} has no list \"exceptions\""))?
                    .iter()
                    .map(|e| {
                        e.as_str()
                            .map(str::to_owned)
                            .ok_or_else(|| format!("{RECORD}: an exception is not text"))
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            },
        })
    }
}

/// The accepted delivery the project keeps, if any.
pub(crate) fn read(session: &Session) -> Result<Option<Record>, String> {
    match session.bytes_of(RECORD) {
        None => Ok(None),
        Some(bytes) => Record::from_bytes(bytes).map(Some),
    }
}

/// The digest of a published set: each file's path and digest, in path order.
fn set_digest(files: &[File]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| format!("{} {}\n", f.path, f.sha256))
        .collect();
    lines.sort();
    release::digest(lines.concat().as_bytes())
}

/// The first twelve hex digits of a digest, for a line a builder reads.
fn short(digest: &str) -> &str {
    digest.get(..12).unwrap_or(digest)
}

/// Each file of `record` that no longer holds its accepted digest under `release/`.
fn altered(session: &Session, record: &Record) -> Vec<String> {
    record
        .files
        .iter()
        .filter_map(|file| match session.bytes_of(&file.path) {
            None => Some(format!("{} is missing", file.path)),
            Some(bytes) if release::digest(bytes) != file.sha256 => {
                Some(format!("{} no longer holds its accepted bytes", file.path))
            }
            Some(_) => None,
        })
        .collect()
}

/// What changed in the project's reviewed sources since `record` was accepted.
fn changed_since(session: &Session, record: &Record) -> String {
    let changed: Vec<&str> = record
        .sources
        .iter()
        .filter(|(path, sha256)| {
            session
                .bytes_of(path)
                .map(release::digest)
                .as_deref()
                != Some(sha256.as_str())
        })
        .map(|(path, _)| path.as_str())
        .collect();
    if changed.is_empty() {
        "its sources are unchanged since".to_owned()
    } else {
        format!("the project has changed since: {}", changed.join(", "))
    }
}

/// Whether the record's files are all intact, in a builder's words.
fn intact(session: &Session, record: &Record) -> String {
    let altered = altered(session, record);
    if altered.is_empty() {
        format!("{} file(s) intact under {DIRECTORY}", record.files.len())
    } else {
        format!("not intact: {}", altered.join(", "))
    }
}

/// What a refused publication leaves in place.
fn kept(session: &Session) -> String {
    match read(session) {
        Ok(Some(record)) => format!(
            "The last accepted delivery, {} at revision {} accepted {}, stays under {DIRECTORY} \
             unchanged.",
            record.target, record.revision, record.at
        ),
        Ok(None) => "No delivery has been accepted in this project yet.".to_owned(),
        Err(why) => format!(
            "The release record does not read ({why}); nothing under {DIRECTORY} was touched."
        ),
    }
}

/// The time an acceptance is recorded at.
fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// `Publish delivery`: publish the prepared delivery of `project` when nothing blocks it.
pub(crate) fn publish(session: &mut Session, project: &ProjectId) -> Result<String, String> {
    if showing(project) {
        return Err(
            "Not published: the panel shows the accepted delivery, which is already published. \
             Press Prepare handoff to review a new delivery first."
                .to_owned(),
        );
    }
    let Some(prepared) = last(project) else {
        return Err(
            "Not published: no delivery is prepared. Press Prepare handoff, review it and record \
             its inspection first."
                .to_owned(),
        );
    };
    let reasons = blocking(session, &prepared);
    if !reasons.is_empty() {
        return Err(format!(
            "Not published: {} reason(s) block it: {}. Nothing was written and editing stays \
             available. {}",
            reasons.len(),
            reasons.join(" | "),
            kept(session)
        ));
    }
    let record = accept(session, &prepared, &now())?;
    show(project, true);
    Ok(format!(
        "Published {} at revision {}: {} with its record {RECORD} · set {} · accepted {} · {} \
         accepted in all. Save revision keeps it in the project.",
        record.target,
        record.revision,
        record
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        short(&record.digest),
        record.at,
        record.history.len()
    ))
}

/// Stage `prepared`, as the project holds it now, as the accepted delivery at time `at`: every
/// generated file and the record, in place of the previous set. The caller has found nothing
/// blocking it ([`publish`]).
pub(crate) fn accept(session: &mut Session, prepared: &Prepared, at: &str) -> Result<Record, String> {
    let delivery = current(session, prepared);
    delivery
        .stage()
        .map_err(|e| format!("Not published: {e}"))?;
    if delivery.files.is_empty() {
        return Err(format!(
            "Not published: the {} delivery carries no generated file yet",
            delivery.kind
        ));
    }
    let files: Vec<File> = delivery
        .files
        .iter()
        .map(|(path, produced)| File {
            path: path.to_string(),
            sha256: produced.sha256.clone(),
            inputs: produced
                .input_paths()
                .iter()
                .map(|p| p.to_string())
                .collect(),
            producer: produced.producer.clone(),
            basis: produced
                .basis
                .as_ref()
                .map(release::Basis::text)
                .unwrap_or_default(),
        })
        .collect();
    let digest = set_digest(&files);
    let earlier = read(session).map_err(|why| format!("Not published: {why}"))?;
    // The same files are the same delivery, whatever else was staged since (an observation, the
    // release itself): publishing it again would only repeat the history.
    if let Some(earlier) = &earlier
        && earlier.digest == digest
    {
        return Err(format!(
            "Not published: this delivery is already the accepted one (set {}, accepted {})",
            short(&digest),
            earlier.at
        ));
    }
    let mut history = earlier.map(|r| r.history).unwrap_or_default();
    history.push(Accepted {
        revision: delivery.revision.clone(),
        digest: digest.clone(),
        at: at.to_owned(),
    });
    let sections = super::lines(session, prepared)
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text))
        .collect();
    let record = Record {
        target: prepared.target.clone(),
        kind: delivery.kind.to_string(),
        revision: delivery.revision.clone(),
        at: at.to_owned(),
        digest,
        files,
        sources: delivery
            .sources
            .iter()
            .map(|s| (s.path.to_string(), s.found.clone()))
            .collect(),
        sections,
        history,
        exceptions: delivery.exceptions.iter().map(release::Exception::text).collect(),
    };
    let bytes = record.to_bytes()?;

    // The previous derived set, kept to be put back if anything below is refused.
    let previous: Vec<(String, Staged)> = session
        .sources()
        .iter()
        .filter(|(path, staged)| path.starts_with(DIRECTORY)
            && !path.starts_with(lince_ailuros_project::silicon::sharing::RELEASE)
            && staged.role == Role::Derived)
        .map(|(path, staged)| (path.clone(), staged.clone()))
        .collect();
    let mut written: Vec<String> = Vec::new();
    let staged = || -> Result<(), String> {
        for (path, produced) in &delivery.files {
            session
                .stage_derived(
                    path.as_str(),
                    produced.bytes.clone(),
                    produced
                        .input_paths()
                        .iter()
                        .map(|p| p.to_string())
                        .collect(),
                    produced.producer.clone(),
                )
                .map_err(|e| format!("{path}: {e}"))?;
            written.push(path.to_string());
        }
        let mut inputs: Vec<String> = record.files.iter().map(|f| f.path.clone()).collect();
        inputs.extend(record.sources.iter().map(|(path, _)| path.clone()));
        session
            .stage_derived(RECORD, bytes, inputs, PUBLISHER.to_owned())
            .map_err(|e| format!("{RECORD}: {e}"))?;
        written.push(RECORD.to_owned());
        Ok(())
    };
    if let Err(why) = staged() {
        for path in &written {
            session.unstage_source(path);
        }
        for (path, was) in previous {
            let _ = session.stage_derived(
                &path,
                was.bytes,
                was.inputs,
                was.producer.unwrap_or_default(),
            );
        }
        return Err(format!(
            "Not published: {why}. The previous release under {DIRECTORY} was put back as it was; \
             editing stays available."
        ));
    }
    // The earlier set's files that this delivery does not carry leave with it.
    for (path, _) in &previous {
        if !written.contains(path) {
            session.unstage_source(path);
        }
    }
    Ok(record)
}

/// `Restore delivery`: bring the last accepted delivery back into `project`'s Delivery panel,
/// after checking that each of its files still holds its accepted bytes.
pub(crate) fn restore(session: &Session, project: &ProjectId) -> Result<String, String> {
    let record = read(session)
        .map_err(|why| format!("Nothing restored: {why}"))?
        .ok_or_else(|| {
            "Nothing restored: no delivery has been accepted in this project yet. Prepare handoff, \
             record its inspection and Publish delivery first."
                .to_owned()
        })?;
    let Some(last) = release::last_accepted(&record.history) else {
        return Err(format!(
            "Nothing restored: {RECORD} lists no accepted delivery"
        ));
    };
    if last.digest != record.digest || last.revision != record.revision {
        return Err(format!(
            "Nothing restored: {RECORD} describes set {} at revision {}, but its history ends with \
             set {} at revision {}",
            short(&record.digest),
            record.revision,
            short(&last.digest),
            last.revision
        ));
    }
    let altered = altered(session, &record);
    if !altered.is_empty() {
        return Err(format!(
            "Nothing restored: the accepted delivery does not hold under {DIRECTORY}: {}",
            altered.join(", ")
        ));
    }
    show(project, true);
    Ok(format!(
        "Restored the last accepted delivery: {} at revision {}, accepted {} · set {} · {} · {}. \
         Editing stays available.",
        record.target,
        record.revision,
        record.at,
        short(&record.digest),
        intact(session, &record),
        changed_since(session, &record)
    ))
}

/// The `Delivery accepted` line: the accepted delivery the project keeps, whether its files are
/// intact and what changed since.
pub(crate) fn summary(session: &Session) -> String {
    match read(session) {
        Err(why) => why,
        Ok(None) => "No delivery accepted yet: Prepare handoff, record its inspection, then \
                     Publish delivery."
            .to_owned(),
        Ok(Some(record)) => format!(
            "{} at revision {} · accepted {} · set {} · {} · {} accepted in all · {}",
            record.target,
            record.revision,
            record.at,
            short(&record.digest),
            intact(session, &record),
            record.history.len(),
            changed_since(session, &record)
        ),
    }
}

/// The Delivery panel's sections for the accepted delivery: each as the builder reviewed it,
/// with its target, its files and its standing read again now.
pub(crate) fn lines(session: &Session, record: &Record) -> Vec<(&'static str, String)> {
    let reviewed = |name: &str| {
        record
            .sections
            .iter()
            .find(|(section, _)| section == name)
            .map(|(_, text)| text.clone())
            .unwrap_or_default()
    };
    SECTIONS
        .into_iter()
        .map(|name| {
            let text = match name {
                "Delivery target" => format!(
                    "accepted {}: {} · {}",
                    record.at,
                    reviewed(name),
                    intact(session, record)
                ),
                "Delivery preview" => format!(
                    "{} file(s) published: {}",
                    record.files.len(),
                    record
                        .files
                        .iter()
                        .map(|f| format!("{} ({}, {})", f.path, short(&f.sha256), f.producer))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "Delivery blocked" => format!(
                    "published: the recipient holds this delivery, accepted {} · {}",
                    record.at,
                    changed_since(session, record)
                ),
                _ => reviewed(name),
            };
            (name, text)
        })
        .collect()
}
