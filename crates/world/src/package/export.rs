use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use lince_scene::doc::Document;
use lince_scene::ids::{DocumentId, RevisionId};
use lince_scene::pid::Pid;

use super::manifest::{
    Credit, DocumentEntry, Format, MAX_PAYLOAD, Manifest, PayloadEntry, Purpose, Role,
};
use super::{CHUNK, DocumentForm, Hash, Rights, digest};

#[derive(Clone, Debug)]
pub struct SourceDocument {
    pub name: String,
    pub document: Document,
    pub rights: Rights,
    pub credit: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct SourcePayload {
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

#[derive(Clone, Debug, Default)]
pub struct Catalogue {
    pub documents: BTreeMap<DocumentId, SourceDocument>,
    pub payloads: Vec<SourcePayload>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub scene: DocumentId,
    pub grant: Rights,
    pub max_level: u8,
    pub purposes: Vec<Purpose>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Denied(Rights),
    Outside,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeftOut {
    pub what: String,
    pub reason: Reason,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carried {
    pub name: String,
    pub role: Role,
    pub chunks: usize,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ExportReport {
    pub documents: Vec<Carried>,
    pub required_payloads: usize,
    pub optional_payloads: usize,
    pub payload_bytes: u64,
    pub left_out: Vec<LeftOut>,
    pub credits: Vec<Credit>,
    pub blobs: usize,
    pub bytes: u64,
}

impl ExportReport {
    pub fn count(&self, kind: fn(&Reason) -> bool) -> usize {
        self.left_out.iter().filter(|l| kind(&l.reason)).count()
    }
}

#[derive(Clone, Debug)]
pub struct Export {
    pub root: Hash,
    pub manifest: Manifest,
    pub blobs: BTreeMap<Hash, Vec<u8>>,
    pub report: ExportReport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportError {
    NoScene,
    SceneDenied(Rights),
    InvalidScene(String),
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
