//! The laboratory's steps (the "Offline package" section of the edit panel's Workspaces tab):
//! export the supplied scene's profile to both forms, inspect the package, open it with the
//! network off, take a required payload out and see what is missing, locate one payload with one
//! range read, and interrupt and resume a transfer. Each step returns its report; its first words
//! are the step's constant, which the driver case waits for.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::dir::DirPackage;
use super::export::{ExportReport, Reason, export};
use super::fixture::{PROFILE, supplied};
use super::manifest::{Manifest, Role};
use super::open::{Access, Gate, Opened, RemotePack, open};
use super::pack::{self, Counted, FileSource, Index, Pack};
use super::transfer::{Cut, Outcome, transfer};
use super::{Blobs, DocumentForm, Hash, bytes_text, digest, short};

pub const EXPORTED: &str = "Exported the scene package";
pub const INSPECTED: &str = "Inspected the package";
pub const OPENED: &str = "Opened the package offline";
pub const REMOVED: &str = "Removed a required payload";
pub const LOCATED: &str = "Located one payload with one range read";
pub const TRANSFERRED: &str = "Interrupted and resumed a transfer";
pub const NOT_EXPORTED: &str = "Export the package first.";

/// The packed form's file in the showcase's folder.
pub const PACKED: &str = "bracket-scene.lince-workspace";
/// The directory form's folder.
pub const DIRECTORY: &str = "bracket-scene";
/// The copy with a required payload taken out.
pub const WITHOUT: &str = "without-ground.lince-workspace";
/// A transfer's staging folder.
pub const STAGING: &str = "staging";
/// The payload located by one range read.
pub const LOCATE_PAYLOAD: &str = "Bracket surface";
/// The share of the pack delivered before the transfer's connection drops.
pub const CUT_SHARE: f64 = 0.4;

struct Exported {
    root: Hash,
    manifest: Manifest,
    report: ExportReport,
    pack_len: u64,
    /// Digests of what the grant did not admit: none may be in either form.
    withheld: Vec<Hash>,
    ground_root: String,
}

/// The showcase: its folder, the one store's document form, the last export.
pub struct Showcase {
    dir: PathBuf,
    form: Box<dyn DocumentForm + Send>,
    exported: Option<Exported>,
}

fn list(items: &[String], most: usize) -> String {
    if items.is_empty() {
        return "none".into();
    }
    let mut out = items[..items.len().min(most)].join("; ");
    if items.len() > most {
        out.push_str(&format!("; and {} more", items.len() - most));
    }
    out
}

/// The items an export left out for one kind of reason.
fn left(r: &ExportReport, kind: fn(&Reason) -> bool) -> Vec<String> {
    r.left_out
        .iter()
        .filter(|l| kind(&l.reason))
        .map(|l| match l.reason {
            Reason::Denied(rights) => format!("{}, {rights}", l.what),
            _ => l.what.clone(),
        })
        .collect()
}

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1e3
}

impl Showcase {
    pub fn new(dir: &Path, form: Box<dyn DocumentForm + Send>) -> Showcase {
        Showcase {
            dir: dir.to_path_buf(),
            form,
            exported: None,
        }
    }

    pub fn packed(&self) -> PathBuf {
        self.dir.join(PACKED)
    }

    pub fn directory(&self) -> PathBuf {
        self.dir.join(DIRECTORY)
    }

    /// Exports the supplied scene's profile to both forms.
    pub fn export(&mut self) -> String {
        let start = Instant::now();
        let fixture = supplied();
        let done = match export(&fixture.catalogue, &fixture.profile, &*self.form) {
            Ok(done) => done,
            Err(e) => return format!("Could not export the package: {e}."),
        };
        let mut withheld = Vec::new();
        for p in &fixture.catalogue.payloads {
            if p.rights > fixture.profile.grant {
                withheld.push(digest(&p.bytes));
            }
        }
        for d in fixture.catalogue.documents.values() {
            if d.rights > fixture.profile.grant {
                withheld.extend(self.form.chunks(&d.document).1.into_iter().map(|(h, _)| h));
            }
        }
        let admitted = done.manifest.blobs();
        withheld.retain(|h| !admitted.contains(h) && *h != done.root);
        let _ = fs::remove_dir_all(self.directory());
        let _ = fs::remove_dir_all(self.dir.join(STAGING));
        let _ = fs::remove_file(self.dir.join(WITHOUT));
        if let Err(e) = fs::create_dir_all(&self.dir) {
            return format!("Could not make the package folder: {e}.");
        }
        let pack_len = match pack::write(&self.packed(), &done.root, &done.blobs) {
            Ok(len) => len,
            Err(e) => return format!("Could not write the packed form: {e}."),
        };
        if let Err(e) = DirPackage::write(&self.directory(), done.root, &done.blobs) {
            return format!("Could not write the directory form: {e}.");
        }
        let took = ms(start);
        let r = &done.report;
        let carried: Vec<String> = r
            .documents
            .iter()
            .map(|d| {
                format!(
                    "{} document {} ({} chunks, {})",
                    d.role.word(),
                    d.name,
                    d.chunks,
                    bytes_text(d.bytes)
                )
            })
            .collect();
        let denied = left(r, |x| matches!(x, Reason::Denied(_)));
        let outside = left(r, |x| matches!(x, Reason::Outside));
        let unavailable = left(r, |x| matches!(x, Reason::Unavailable));
        let credits: Vec<String> = r
            .credits
            .iter()
            .map(|c| format!("{}: {}, {}", c.item, c.credit, c.licence))
            .collect();
        let text = format!(
            "{EXPORTED}: profile “{PROFILE}” ({} and below, to level {}, for drawing) in {took:.0} ms.\n\
             Carried: {}.\n\
             Payloads: {} required, {} optional, {}; {} blobs, {} in all.\n\
             Left out by the grant ({}): {}.\n\
             Outside the profile ({}): {}.\n\
             Not held here ({}): {}.\n\
             Credits: {}.\n\
             Packed form {PACKED}: {}. Directory form {DIRECTORY}/: {} files.",
            fixture.profile.grant,
            fixture.profile.max_level,
            carried.join("; "),
            r.required_payloads,
            r.optional_payloads,
            bytes_text(r.payload_bytes),
            r.blobs,
            bytes_text(r.bytes),
            denied.len(),
            list(&denied, 4),
            outside.len(),
            list(&outside, 3),
            unavailable.len(),
            list(&unavailable, 3),
            list(&credits, 4),
            bytes_text(pack_len),
            done.blobs.len() + 1,
        );
        self.exported = Some(Exported {
            root: done.root,
            manifest: done.manifest,
            report: done.report,
            pack_len,
            withheld,
            ground_root: fixture.ground_root,
        });
        text
    }

    /// Inspects both forms: the mapped table, every blob verified, the manifest, equivalence,
    /// nothing withheld disclosed.
    pub fn inspect(&self) -> String {
        let Some(ex) = &self.exported else {
            return NOT_EXPORTED.into();
        };
        let pack = match Pack::open(&self.packed()) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the packed form: {e}."),
        };
        let dir = match DirPackage::open(&self.directory()) {
            Ok(d) => d,
            Err(e) => return format!("Could not open the directory form: {e}."),
        };
        let verified = match pack.verify() {
            Ok(()) => "every blob matches its digest".to_string(),
            Err(h) => format!("blob {} does not match its digest", short(&h)),
        };
        let (ph, dh) = (pack.hashes(), dir.hashes());
        let same_bytes = ph == dh && ph.iter().all(|h| pack.get(h) == dir.get(h));
        let equivalent = same_bytes && pack.root() == dir.root() && pack.root() == ex.root;
        let disclosed = ex
            .withheld
            .iter()
            .filter(|h| pack.has(h) || dir.has(h))
            .count();
        let m = &ex.manifest;
        let documents: Vec<String> = m
            .documents
            .iter()
            .map(|d| {
                format!(
                    "{} {} at {} ({} chunks, {})",
                    d.role.word(),
                    d.name,
                    short(&d.revision),
                    d.chunks.len(),
                    d.rights
                )
            })
            .collect();
        let required = m.payloads.iter().filter(|p| p.required).count();
        let chunked = m.payloads.iter().filter(|p| !p.parts.is_empty()).count();
        let layout = pack.layout();
        format!(
            "{INSPECTED}: the packed form is {} ({}), {} blobs; its table of hash, offset and length is {} sorted by hash after an 80-byte header; root {}; {verified}.\n\
             Manifest: profile “{}”, grant {}, levels 0 to {}; documents: {}; {} payloads ({required} required, {chunked} split into chunks of 16 KiB); credits {}; left out {} by the grant, {} outside the profile, {} not held (counted only).\n\
             Directory form: {} blobs, {}; {}.\n\
             Withheld items in either form: {disclosed} of {}.",
            if pack.mapped() {
                "memory-mapped"
            } else {
                "in memory"
            },
            bytes_text(layout.file_len),
            layout.count,
            bytes_text(pack.index_bytes() - pack::HEADER as u64),
            short(&layout.root),
            m.profile,
            m.grant,
            m.max_level,
            documents.join("; "),
            m.payloads.len(),
            m.credits.len(),
            m.denied,
            m.outside,
            m.unavailable,
            dh.len(),
            bytes_text(dir.bytes()),
            if equivalent {
                "the same blobs, bytes and root as the packed form: equivalent"
            } else {
                "NOT the same as the packed form"
            },
            ex.withheld.len(),
        )
    }

    fn scene_line(&self, opened: &Opened) -> String {
        let Some(scene) = opened.scene() else {
            return "no scene".into();
        };
        let entry = opened.manifest.scene_entry();
        let same = entry.is_some_and(|e| self.form.chunks(scene).0 == e.revision);
        let sources: Vec<String> = opened
            .documents
            .iter()
            .filter(|d| d.role == Role::Source)
            .map(|d| d.name.clone())
            .collect();
        format!(
            "scene at revision {} ({}), {} placements and {} definitions; sources: {}",
            entry.map(|e| short(&e.revision)).unwrap_or_default(),
            if same {
                "it hashes to the revision it was exported at"
            } else {
                "it does NOT hash to its exported revision"
            },
            scene.placements.len(),
            scene.definitions.len(),
            list(&sources, 3),
        )
    }

    /// Opens both forms with the network off; a peer stands behind the gate to count what
    /// would reach it.
    pub fn open_offline(&self) -> String {
        if self.exported.is_none() {
            return NOT_EXPORTED.into();
        }
        let packed = self.packed();
        let peer = match FileSource::open(&packed) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the packed form: {e}."),
        };
        let counted = Counted::new(&peer);
        let remote = RemotePack::new(&counted);
        let gate = Gate::new(Access::Offline, Some(&remote));
        let (pack, dir) = match (Pack::open(&packed), DirPackage::open(&self.directory())) {
            (Ok(p), Ok(d)) => (p, d),
            (Err(e), _) => return format!("Could not open the packed form: {e}."),
            (_, Err(e)) => return format!("Could not open the directory form: {e}."),
        };
        let start = Instant::now();
        let from_pack = open(&pack, &gate, &*self.form);
        let pack_ms = ms(start);
        let start = Instant::now();
        let from_dir = open(&dir, &gate, &*self.form);
        let dir_ms = ms(start);
        let (a, b) = match (from_pack, from_dir) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) | (_, Err(e)) => return format!("Could not open the package: {e}."),
        };
        let same = a.scene() == b.scene() && a.payloads == b.payloads;
        let payloads: Vec<String> = a
            .payloads
            .iter()
            .map(|p| format!("{} ({})", p.name, p.detail))
            .collect();
        let missing: Vec<String> = a.missing.iter().map(|m| m.line()).collect();
        format!(
            "{OPENED}: the network is off. Requests asked of the gate {}, sent {}, reaching the peer {}.\n\
             The {}; {}.\n\
             Payloads opened: {} of {}: {}.\n\
             Missing: {}.\n\
             Open took {pack_ms:.1} ms from the packed form and {dir_ms:.1} ms from the directory form; both forms open the same scene and payloads: {}.",
            gate.asked(),
            gate.sent(),
            counted.reads(),
            self.scene_line(&a),
            if a.usable() { "usable" } else { "NOT usable" },
            a.payloads.len(),
            a.manifest.payloads.len(),
            list(&payloads, 4),
            list(&missing, 3),
            if same { "yes" } else { "NO" },
        )
    }

    /// Takes the ground's coarsest tile out of a copy and opens it offline, then with the
    /// network on.
    pub fn remove_required(&self) -> String {
        let Some(ex) = &self.exported else {
            return NOT_EXPORTED.into();
        };
        let Some(payload) = ex
            .manifest
            .payloads
            .iter()
            .find(|p| p.name == ex.ground_root && p.required)
        else {
            return "The package names no required ground payload.".into();
        };
        let pack = match Pack::open(&self.packed()) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the packed form: {e}."),
        };
        let mut blobs = match pack.blobs() {
            Ok(b) => b,
            Err(h) => return format!("Blob {} of the packed form is damaged.", short(&h)),
        };
        for h in payload.blobs() {
            blobs.remove(&h);
        }
        let without = self.dir.join(WITHOUT);
        if let Err(e) = pack::write(&without, &ex.root, &blobs) {
            return format!("Could not write the copy: {e}.");
        }
        let copy = match Pack::open(&without) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the copy: {e}."),
        };
        let peer = match FileSource::open(&self.packed()) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the packed form: {e}."),
        };
        let counted = Counted::new(&peer);
        let remote = RemotePack::new(&counted);
        let offline = Gate::new(Access::Offline, Some(&remote));
        let first = match open(&copy, &offline, &*self.form) {
            Ok(o) => o,
            Err(e) => return format!("Could not open the copy: {e}."),
        };
        let reached_offline = counted.reads();
        let online = Gate::new(Access::Online, Some(&remote));
        let second = match open(&copy, &online, &*self.form) {
            Ok(o) => o,
            Err(e) => return format!("Could not open the copy online: {e}."),
        };
        let missing: Vec<String> = first.missing.iter().map(|m| m.line()).collect();
        let fetched = second.payloads.iter().filter(|p| p.fetched).count();
        format!(
            "{REMOVED}: {} ({}) taken out of a copy, {WITHOUT}.\n\
             Opened with the network off: {}; requests sent {}, reaching the peer {}.\n\
             {}\n\
             With the network on: {} payload fetched through the gate in {} requests ({} range reads reached the peer: its index once, then one a blob); {}.",
            payload.describe(),
            bytes_text(payload.len),
            if first.usable() {
                "usable"
            } else {
                "NOT usable"
            },
            first.sent,
            reached_offline,
            list(&missing, 3),
            fetched,
            second.sent,
            counted.reads() - reached_offline,
            if second.usable() && second.missing.is_empty() {
                "usable, nothing missing"
            } else {
                "still missing something"
            },
        )
    }

    /// Reads the packed form's index by ranges, then locates one payload with one range read.
    pub fn locate(&self) -> String {
        let Some(ex) = &self.exported else {
            return NOT_EXPORTED.into();
        };
        let Some(payload) = ex
            .manifest
            .payloads
            .iter()
            .find(|p| p.name == LOCATE_PAYLOAD)
        else {
            return "The package names no bracket surface.".into();
        };
        let peer = match FileSource::open(&self.packed()) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the packed form: {e}."),
        };
        let counted = Counted::new(&peer);
        let index = match Index::read(&counted) {
            Ok(i) => i,
            Err(e) => return format!("Could not read the index: {e}."),
        };
        let index_reads = counted.reads();
        let index_bytes = counted.bytes();
        let Some(entry) = index.locate(&payload.hash) else {
            return "The index does not hold the bracket surface.".into();
        };
        let bytes = match pack::RangeSource::read_range(&counted, entry.offset, entry.len) {
            Ok(b) => b,
            Err(e) => return format!("Could not read the range: {e}."),
        };
        let reads = counted.reads() - index_reads;
        let verified = digest(&bytes) == payload.hash;
        let read_as = match crate::tileset::payload::decode(&bytes) {
            Ok(p) => format!("{} vertices, {} triangles", p.vertices.len(), p.triangles()),
            Err(e) => format!("refused: {e}"),
        };
        let mapped = Pack::open(&self.packed())
            .ok()
            .and_then(|p| p.locate(&payload.hash))
            .is_some_and(|e| e == entry);
        format!(
            "{LOCATED}: {} lies at offset {} and is {} long. Reading it took {reads} range read after the index ({index_reads} reads, {index_bytes} bytes: the header and the table of {} entries, no blob); {}; read as a tile: {read_as}.\n\
             The memory-mapped pack finds the same range by a binary search of its table: {}.",
            LOCATE_PAYLOAD,
            entry.offset,
            bytes_text(entry.len),
            index.count(),
            if verified {
                "it matches its digest"
            } else {
                "it does NOT match its digest"
            },
            if mapped { "yes" } else { "no" },
        )
    }

    /// Fetches the packed form into a staging folder over a connection that drops, then
    /// resumes.
    pub fn transfer(&self) -> String {
        let Some(ex) = &self.exported else {
            return NOT_EXPORTED.into();
        };
        let staging = self.dir.join(STAGING);
        let _ = fs::remove_dir_all(&staging);
        let peer = match FileSource::open(&self.packed()) {
            Ok(p) => p,
            Err(e) => return format!("Could not open the packed form: {e}."),
        };
        let counted = Counted::new(&peer);
        let gate = Gate::new(Access::Online, None);
        let budget = (ex.pack_len as f64 * CUT_SHARE) as u64;
        let first = transfer(&Cut::new(&counted, budget), &staging, &gate);
        let after_first = counted.bytes();
        let second = transfer(&counted, &staging, &gate);
        let mut ranges = counted.ranges();
        let reads = ranges.len();
        ranges.sort_unstable();
        let repeated = ranges.windows(2).filter(|w| w[0].0 == w[1].0).count();
        let overlap = ranges.windows(2).any(|w| w[0].0 + w[0].1 > w[1].0);
        let both = first
            .fetched
            .iter()
            .filter(|h| second.fetched.contains(h))
            .count();
        let opened = DirPackage::open(&staging)
            .map_err(|e| e.to_string())
            .and_then(|d| open(&d, &Gate::offline(), &*self.form).map_err(|e| e.to_string()));
        let reopened = match &opened {
            Ok(o) if o.usable() && o.missing.is_empty() => {
                format!("usable offline, nothing missing; {}", self.scene_line(o))
            }
            Ok(o) => format!("{} missing", o.missing.len()),
            Err(e) => format!("could not be opened: {e}"),
        };
        let outcome = |o: &Outcome| match o {
            Outcome::Complete => "complete".to_string(),
            Outcome::Interrupted(why) => format!("interrupted ({why})"),
            Outcome::Refused(why) => format!("refused ({why})"),
        };
        format!(
            "{TRANSFERRED}: the connection dropped after {} of {}: {}; {} of {} blobs fetched and verified ({}), index {} read.\n\
             Resumed: {}; index {}; {} blobs already there checked and kept, {} fetched ({}).\n\
             Every range was read once: {reads} range reads, {repeated} repeated, {}; blobs fetched in both runs: {both}; {} in all against the pack's {}.\n\
             The staging folder is {}.",
            bytes_text(after_first),
            bytes_text(ex.pack_len),
            outcome(&first.outcome),
            first.fetched.len(),
            first.total,
            bytes_text(first.fetched_bytes),
            bytes_text(first.index_bytes),
            outcome(&second.outcome),
            if second.index_kept {
                "kept from the first run, not read again".to_string()
            } else {
                format!("read again ({})", bytes_text(second.index_bytes))
            },
            second.kept,
            second.fetched.len(),
            bytes_text(second.fetched_bytes),
            if overlap {
                "some overlapping"
            } else {
                "none overlapping"
            },
            bytes_text(counted.bytes()),
            bytes_text(ex.pack_len),
            reopened,
        )
    }

    /// The export report of the last export, for tests.
    pub fn report(&self) -> Option<&ExportReport> {
        self.exported.as_ref().map(|e| &e.report)
    }
}
