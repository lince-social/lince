//! A profile's permitted dependency closure (06.T05, 06.M03): from the scene the profile selects,
//! the definitions its placements use (through assembly slots and required definitions), the
//! documents those definitions come from (and theirs, in turn), and the payloads of the objects
//! used and of the scene itself, at the profile's purposes and detail levels.
//!
//! What the profile's grant does not admit is left out whole: a private source document, a
//! private payload. What the profile does not select (a definition no placement uses, a finer
//! level, another purpose) is left out too, and so is what the exporter does not have. The report
//! names each of these for the person exporting; the manifest only counts them, so the package
//! discloses neither the name nor the digest of what it does not carry.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use lince_scene::doc::Document;
use lince_scene::ids::{DocumentId, RevisionId};
use lince_scene::pid::Pid;

use super::manifest::{
    Credit, DocumentEntry, Format, MAX_PAYLOAD, Manifest, PayloadEntry, Purpose, Role,
};
use super::{CHUNK, DocumentForm, Hash, Rights, digest};

/// A document the exporter holds.
#[derive(Clone, Debug)]
pub struct SourceDocument {
    pub name: String,
    pub document: Document,
    pub rights: Rights,
    /// Who made it and its licence.
    pub credit: Option<(String, String)>,
}

/// A payload the exporter holds.
#[derive(Clone, Debug)]
pub struct SourcePayload {
    /// The object it represents (a definition's part), or the scene document.
    pub owner: Pid,
    pub name: String,
    pub purpose: Purpose,
    pub format: Format,
    pub level: u8,
    pub rights: Rights,
    pub required: bool,
    pub bytes: Vec<u8>,
    pub credit: Option<(String, String)>,
}

/// What the exporter holds: documents by id, payloads.
#[derive(Clone, Debug, Default)]
pub struct Catalogue {
    pub documents: BTreeMap<DocumentId, SourceDocument>,
    pub payloads: Vec<SourcePayload>,
}

/// What to carry: a scene, the most its recipient may receive, the finest level and the
/// purposes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub scene: DocumentId,
    pub grant: Rights,
    pub max_level: u8,
    pub purposes: Vec<Purpose>,
}

/// Why an item was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The grant does not admit its rights.
    Denied(Rights),
    /// The profile does not select it.
    Outside,
    /// The exporter does not have it.
    Unavailable,
}

/// One item left out, for the person exporting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub what: String,
    pub reason: Reason,
}

/// One document carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carried {
    pub name: String,
    pub role: Role,
    pub chunks: usize,
    pub bytes: u64,
}

/// What an export did.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ExportReport {
    pub documents: Vec<Carried>,
    pub required_payloads: usize,
    pub optional_payloads: usize,
    pub payload_bytes: u64,
    pub left_out: Vec<LeftOut>,
    pub credits: Vec<Credit>,
    /// Blobs in the package, the manifest among them.
    pub blobs: usize,
    pub bytes: u64,
}

impl ExportReport {
    /// Items left out for one kind of reason.
    pub fn count(&self, kind: fn(&Reason) -> bool) -> usize {
        self.left_out.iter().filter(|l| kind(&l.reason)).count()
    }
}

/// An exported package: its root, its manifest and its blobs, ready for either form.
#[derive(Clone, Debug)]
pub struct Export {
    pub root: Hash,
    pub manifest: Manifest,
    pub blobs: BTreeMap<Hash, Vec<u8>>,
    pub report: ExportReport,
}

/// Why nothing was exported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    /// The exporter does not hold the profile's scene.
    NoScene,
    /// The grant does not admit the scene itself.
    SceneDenied(Rights),
    /// The scene document breaks a rule of the model.
    InvalidScene(String),
    /// A payload is larger than a package may carry.
    TooLarge(String),
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportError::NoScene => f.write_str("the scene of the profile is not held here"),
            ExportError::SceneDenied(r) => {
                write!(f, "the scene is {r}: the profile's grant does not admit it")
            }
            ExportError::InvalidScene(e) => write!(f, "the scene cannot be exported: {e}"),
            ExportError::TooLarge(what) => write!(f, "{what} is larger than a package may carry"),
        }
    }
}

impl std::error::Error for ExportError {}

/// The definitions of `doc` that `roots` use: the roots and, transitively, the definitions they
/// require and place in their slots. Keys `doc` does not hold are skipped.
pub fn reachable(
    doc: &Document,
    roots: impl IntoIterator<Item = RevisionId>,
) -> BTreeSet<RevisionId> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<RevisionId> = roots.into_iter().collect();
    while let Some(key) = stack.pop() {
        let Some(definition) = doc.definitions.get(&key) else {
            continue;
        };
        if !seen.insert(key) {
            continue;
        }
        stack.extend(definition.requires.iter().copied());
        stack.extend(definition.slots.values().map(|s| s.definition));
    }
    seen
}

fn credit_of(item: &str, credit: &Option<(String, String)>) -> Option<Credit> {
    credit.as_ref().map(|(by, licence)| Credit {
        item: item.to_string(),
        credit: by.clone(),
        licence: licence.clone(),
    })
}

/// The payload's entry and blobs: one blob up to [`CHUNK`] bytes, chunks of it beyond.
fn split(p: &SourcePayload) -> (PayloadEntry, Vec<(Hash, Vec<u8>)>) {
    let hash = digest(&p.bytes);
    let mut blobs = Vec::new();
    let mut parts = Vec::new();
    if p.bytes.len() <= CHUNK {
        blobs.push((hash, p.bytes.clone()));
    } else {
        for chunk in p.bytes.chunks(CHUNK) {
            let h = digest(chunk);
            parts.push(h);
            blobs.push((h, chunk.to_vec()));
        }
    }
    let entry = PayloadEntry {
        owner: p.owner,
        name: p.name.clone(),
        purpose: p.purpose,
        format: p.format,
        level: p.level,
        rights: p.rights,
        required: p.required,
        hash,
        len: p.bytes.len() as u64,
        parts,
    };
    (entry, blobs)
}

/// Exports `profile` from `catalogue`: its permitted dependency closure as blobs, with the
/// manifest as their root.
pub fn export(
    catalogue: &Catalogue,
    profile: &Profile,
    form: &dyn DocumentForm,
) -> Result<Export, ExportError> {
    let scene = catalogue
        .documents
        .get(&profile.scene)
        .ok_or(ExportError::NoScene)?;
    if scene.rights > profile.grant {
        return Err(ExportError::SceneDenied(scene.rights));
    }
    scene
        .document
        .validate()
        .map_err(|e| ExportError::InvalidScene(format!("{e:?}")))?;
    let mut report = ExportReport::default();
    let mut carried: Vec<(DocumentId, Role)> = vec![(profile.scene, Role::Scene)];
    let mut owners: BTreeSet<Pid> = BTreeSet::from([profile.scene.pid()]);
    let mut seen: BTreeSet<DocumentId> = BTreeSet::from([profile.scene]);
    let used = reachable(
        &scene.document,
        scene.document.placements.values().map(|p| p.definition),
    );
    let mut queue: VecDeque<(DocumentId, BTreeSet<RevisionId>)> =
        VecDeque::from([(profile.scene, used)]);
    while let Some((id, keys)) = queue.pop_front() {
        let Some(holder) = catalogue.documents.get(&id) else {
            continue;
        };
        let mut by_source: BTreeMap<DocumentId, BTreeSet<RevisionId>> = BTreeMap::new();
        for key in &keys {
            if let Some(definition) = holder.document.definitions.get(key) {
                owners.insert(definition.part.pid());
                if let Some(source) = definition.source {
                    by_source.entry(source).or_default().insert(*key);
                }
            }
        }
        for (source, imported) in by_source {
            if !seen.insert(source) {
                continue;
            }
            match catalogue.documents.get(&source) {
                None => report.left_out.push(LeftOut {
                    what: format!("the source document {source} of {}", holder.name),
                    reason: Reason::Unavailable,
                }),
                Some(s) if s.rights > profile.grant => report.left_out.push(LeftOut {
                    what: format!("the source document {}", s.name),
                    reason: Reason::Denied(s.rights),
                }),
                Some(s) => {
                    carried.push((source, Role::Source));
                    queue.push_back((source, reachable(&s.document, imported)));
                }
            }
        }
    }
    let mut blobs: BTreeMap<Hash, Vec<u8>> = BTreeMap::new();
    let mut documents = Vec::new();
    let mut credits = BTreeSet::new();
    for (id, role) in &carried {
        let Some(s) = catalogue.documents.get(id) else {
            continue;
        };
        let (revision, chunks) = form.chunks(&s.document);
        let mut names = Vec::with_capacity(chunks.len());
        let mut bytes = 0u64;
        for (hash, chunk) in chunks {
            if names.contains(&hash) {
                continue;
            }
            bytes += chunk.len() as u64;
            names.push(hash);
            blobs.entry(hash).or_insert(chunk);
        }
        report.documents.push(Carried {
            name: s.name.clone(),
            role: *role,
            chunks: names.len(),
            bytes,
        });
        credits.extend(credit_of(&s.name, &s.credit));
        documents.push(DocumentEntry {
            id: *id,
            name: s.name.clone(),
            role: *role,
            rights: s.rights,
            revision,
            chunks: names,
            required: *role == Role::Scene,
        });
    }
    let mut payloads = Vec::new();
    for p in &catalogue.payloads {
        let what = format!("{} (level {}, {})", p.name, p.level, p.purpose.word());
        if !owners.contains(&p.owner)
            || p.level > profile.max_level
            || !profile.purposes.contains(&p.purpose)
        {
            report.left_out.push(LeftOut {
                what,
                reason: Reason::Outside,
            });
            continue;
        }
        if p.rights > profile.grant {
            report.left_out.push(LeftOut {
                what,
                reason: Reason::Denied(p.rights),
            });
            continue;
        }
        if p.bytes.len() as u64 > MAX_PAYLOAD {
            return Err(ExportError::TooLarge(what));
        }
        let (entry, parts) = split(p);
        for (hash, bytes) in parts {
            blobs.entry(hash).or_insert(bytes);
        }
        if entry.required {
            report.required_payloads += 1;
        } else {
            report.optional_payloads += 1;
        }
        report.payload_bytes += entry.len;
        credits.extend(credit_of(&p.name, &p.credit));
        payloads.push(entry);
    }
    let manifest = Manifest {
        profile: profile.name.clone(),
        grant: profile.grant,
        max_level: profile.max_level,
        purposes: profile.purposes.clone(),
        scene: profile.scene,
        documents,
        payloads,
        credits: credits.into_iter().collect(),
        denied: report.count(|r| matches!(r, Reason::Denied(_))) as u32,
        outside: report.count(|r| matches!(r, Reason::Outside)) as u32,
        unavailable: report.count(|r| matches!(r, Reason::Unavailable)) as u32,
    };
    let encoded = manifest.encode();
    let root = digest(&encoded);
    blobs.insert(root, encoded);
    report.credits = manifest.credits.clone();
    report.blobs = blobs.len();
    report.bytes = blobs.values().map(|b| b.len() as u64).sum();
    Ok(Export {
        root,
        manifest,
        blobs,
        report,
    })
}
