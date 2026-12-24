use std::cell::RefCell;
use std::collections::BTreeSet;

use lince_ailuros_package::Role;
use lince_ailuros_project::release::{self, Accepted, DIRECTORY};
use lince_ailuros_project::session::{Session, Staged};
use lince_ailuros_project::{ProjectId, RevisionId};

use super::{Prepared, SECTIONS, blocking, current, last};

pub(crate) const RECORD: &str = "release/delivery.json";
pub(crate) const SCHEMA: &str = "ailuros.delivery/1";
const PUBLISHER: &str = "lince-interface Publish delivery (ailuros.delivery/1)";

thread_local! {
    static SHOWING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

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

pub(crate) fn showing(project: &ProjectId) -> bool {
    SHOWING.with(|showing| showing.borrow().contains(&project.0))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct File {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) inputs: Vec<String>,
    pub(crate) producer: String,
    pub(crate) basis: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Record {
    pub(crate) target: String,
    pub(crate) kind: String,
    pub(crate) revision: RevisionId,
    pub(crate) at: String,
    pub(crate) digest: String,
    pub(crate) files: Vec<File>,
    pub(crate) sources: Vec<(String, String)>,
    pub(crate) sections: Vec<(String, String)>,
    pub(crate) history: Vec<Accepted>,
    pub(crate) exceptions: Vec<String>,
}

impl Record {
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

pub(crate) fn read(session: &Session) -> Result<Option<Record>, String> {
    match session.bytes_of(RECORD) {
        None => Ok(None),
        Some(bytes) => Record::from_bytes(bytes).map(Some),
    }
}

fn set_digest(files: &[File]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| format!("{} {}\n", f.path, f.sha256))
        .collect();
    lines.sort();
    release::digest(lines.concat().as_bytes())
}

fn short(digest: &str) -> &str {
    digest.get(..12).unwrap_or(digest)
}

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

fn intact(session: &Session, record: &Record) -> String {
    let altered = altered(session, record);
    if altered.is_empty() {
        format!("{} file(s) intact under {DIRECTORY}", record.files.len())
    } else {
        format!("not intact: {}", altered.join(", "))
    }
}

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

fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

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
    for (path, _) in &previous {
        if !written.contains(path) {
            session.unstage_source(path);
        }
    }
    Ok(record)
}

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
