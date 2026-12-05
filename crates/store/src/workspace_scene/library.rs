//! A local source directory grants access to its published catalogue. Import reads only the
//! permitted dependency closure of the chosen pin. Placements, Records and jobs stay at source.
//!
//! The source is a scene's store, or a folder of the first format, read ([`super::open`]): its
//! definitions are its catalogue, a definition kept local has no published name and its body is
//! never disclosed. The source is checked again before an import adopts anything: a source
//! whose revision moved (a definition made local, another published) asks to be browsed again.

use super::*;
use nucleus::canvas::scene::{DefinitionKind, DocumentId, MAX_PARTS, Part, Pin};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

pub const MAX_CLOSURE: usize = 32;
pub const MAX_DEPTH: usize = 8;
pub const MAX_IMPORT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub pin: Pin,
    /// Private bodies have no published name.
    pub name: Option<String>,
}

fn verify_index(rows: &[Entry]) -> io::Result<()> {
    let mut pins = BTreeSet::new();
    if rows.len() > MAX_PARTS
        || rows.iter().any(|r| {
            !r.pin.valid()
                || !pins.insert(&r.pin)
                || r.name.as_ref().is_some_and(|s| {
                    s.trim().is_empty() || s.len() > 128 || s.chars().any(char::is_control)
                })
        })
    {
        return Err(invalid("Invalid or duplicate definition catalogue entry."));
    }
    Ok(())
}

/// What reading a source cost: the scenes read and the bytes of their definitions.
#[derive(Debug, Default, Clone, Copy, Serialize)]
pub struct ReadCost {
    pub files: usize,
    pub bytes: usize,
    pub largest_input_bytes: usize,
}

impl ReadCost {
    fn count(&mut self, bytes: usize) -> io::Result<()> {
        self.files += 1;
        self.bytes += bytes;
        self.largest_input_bytes = self.largest_input_bytes.max(bytes);
        if self.bytes > MAX_IMPORT_BYTES.saturating_mul(self.files) {
            return Err(invalid("The source exceeds its read budget."));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Catalog {
    dir: PathBuf,
    pub document: DocumentId,
    pub revision: CanonicalHash,
    rows: Vec<Entry>,
    bodies: BTreeMap<Pin, Part>,
    pub cost: ReadCost,
}

/// The encoded size of a source's definitions, for its read cost.
fn size(parts: &[Part]) -> usize {
    serde_json::to_vec(parts).map_or(0, |b| b.len())
}

impl Catalog {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let mut cost = ReadCost::default();
        let source = open(dir)?;
        cost.count(size(&source.scene.parts))?;
        let document = source.scene.document.clone();
        let mut rows = Vec::with_capacity(source.scene.parts.len());
        let mut bodies = BTreeMap::new();
        for part in source.scene.parts.iter() {
            let pin = part.pin(&document).map_err(invalid)?;
            rows.push(Entry {
                pin: pin.clone(),
                name: (!part.local_only).then(|| part.name.clone()),
            });
            bodies.insert(pin, part.clone());
        }
        verify_index(&rows)?;
        Ok(Self {
            dir: dir.to_owned(),
            revision: source.revision,
            document,
            rows,
            bodies,
            cost,
        })
    }

    pub fn available(&self) -> impl Iterator<Item = &Entry> {
        self.rows.iter().filter(|e| e.name.is_some())
    }

    fn current(&self, cost: &mut ReadCost) -> io::Result<()> {
        let source = open(&self.dir)?;
        cost.count(size(&source.scene.parts))?;
        if source.revision == self.revision {
            Ok(())
        } else {
            Err(io::Error::other(
                "The source or its import permissions changed. Browse the source again.",
            ))
        }
    }

    pub fn preview(&self, root: &Pin, dest: &Scene) -> io::Result<Review> {
        self.resolve(root, dest).map(|(review, _)| review)
    }

    pub fn import(&self, root: &Pin, dest: &mut Scene, preview: &Review) -> io::Result<usize> {
        let (mut verified, added) = self.resolve(root, dest)?;
        if verified.items != preview.items || !verified.complete() {
            return Err(io::Error::other(
                "Incomplete or changed import. Review the required definitions again.",
            ));
        }
        if added.is_empty() {
            return Ok(0);
        }
        let mut next = dest.clone();
        let count = added.len();
        Arc::make_mut(&mut next.parts).extend(added);
        next.validate().map_err(invalid)?;
        self.current(&mut verified.cost)?;
        *dest = next;
        Ok(count)
    }

    fn resolve(&self, root: &Pin, dest: &Scene) -> io::Result<(Review, Vec<Part>)> {
        let mut walk = Walk {
            catalog: self,
            dest,
            seen: BTreeSet::new(),
            visiting: BTreeSet::new(),
            added: Vec::new(),
            review: Review {
                items: Vec::new(),
                cost: self.cost,
            },
        };
        self.current(&mut walk.review.cost)?;
        walk.visit(root, 0)?;
        if dest.parts.len() + walk.added.len() > MAX_PARTS {
            return Err(invalid(format!(
                "Import exceeds the {MAX_PARTS} definition revisions in a scene."
            )));
        }
        self.current(&mut walk.review.cost)?;
        Ok((walk.review, walk.added))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    BringIn,
    Reuse,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub pin: Pin,
    pub name: Option<String>,
    pub intrinsic: Option<DefinitionKind>,
    pub status: Status,
    pub conflicts: Vec<Pin>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Review {
    pub items: Vec<Item>,
    pub cost: ReadCost,
}
impl Review {
    pub fn complete(&self) -> bool {
        self.items
            .iter()
            .all(|r| !matches!(r.status, Status::Unavailable(_)))
    }
}
struct Walk<'a> {
    catalog: &'a Catalog,
    dest: &'a Scene,
    seen: BTreeSet<Pin>,
    visiting: BTreeSet<Pin>,
    added: Vec<Part>,
    review: Review,
}
impl Walk<'_> {
    fn read(&mut self, pin: &Pin) -> io::Result<Part> {
        let row = self
            .catalog
            .rows
            .iter()
            .find(|entry| &entry.pin == pin)
            .ok_or_else(|| invalid("Missing required definition."))?;
        if row.name.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "The source keeps this definition local.",
            ));
        }
        let mut part = self
            .catalog
            .bodies
            .get(pin)
            .cloned()
            .ok_or_else(|| invalid("Missing required definition."))?;
        part.validate().map_err(invalid)?;
        part.source = (pin.document != self.dest.document).then(|| pin.document.clone());
        part.local_only = false;
        Ok(part)
    }

    fn visit(&mut self, pin: &Pin, depth: usize) -> io::Result<()> {
        if self.visiting.contains(pin) {
            return Err(invalid("Cycle in required definitions."));
        }
        if self.seen.contains(pin) {
            return Ok(());
        }
        if depth >= MAX_DEPTH || self.seen.len() >= MAX_CLOSURE {
            return Err(invalid(
                "Definition import exceeds its depth or closure bound.",
            ));
        }
        self.seen.insert(pin.clone());
        let part = match self.read(pin) {
            Ok(part) => part,
            Err(error) => {
                self.review.items.push(Item {
                    pin: pin.clone(),
                    name: None,
                    intrinsic: None,
                    status: Status::Unavailable(error.to_string()),
                    conflicts: vec![],
                });
                return Ok(());
            }
        };
        self.visiting.insert(pin.clone());
        for dep in &part.requires {
            self.visit(dep, depth + 1)?;
        }
        self.visiting.remove(pin);
        let mut conflicts = Vec::new();
        let mut reused = false;
        for other in self.dest.parts.iter().chain(&self.added) {
            if other.id != part.id && other.name != part.name {
                continue;
            }
            let other_pin = other.pin(&self.dest.document).map_err(invalid)?;
            if other_pin == *pin {
                if other.content() != part.content() {
                    return Err(invalid("Pinned definition content differs."));
                }
                reused = true;
            } else if (other.id == part.id && other_pin.document == pin.document)
                || other.name == part.name
            {
                conflicts.push(other_pin);
            }
        }
        self.review.items.push(Item {
            pin: pin.clone(),
            name: Some(part.name.clone()),
            intrinsic: Some(part.intrinsic.clone()),
            status: if reused {
                Status::Reuse
            } else {
                Status::BringIn
            },
            conflicts,
        });
        if !reused {
            self.added.push(part);
        }
        Ok(())
    }
}
