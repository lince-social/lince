//! Verified, offline input and atomic, non-overwriting publication of small place packages.
use crate::offline_package::OneStore;
use lince_world::package::{
    Blobs,
    export::{Catalogue, Export, Profile, SourceDocument, SourcePayload},
    open::{Gate, open},
    pack::{self, Pack},
};
use std::{io::Write, path::Path};
pub(crate) fn catalogue(path: &Path) -> Result<(Catalogue, Profile), String> {
    let len = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if len > 128 << 20 {
        return Err("Select a packed scene of at most 128 MiB".into());
    }
    let pack = Pack::open(path).map_err(|e| e.to_string())?;
    let read = open(&pack, &Gate::offline(), &OneStore).map_err(|e| e.to_string())?;
    if !read.usable() {
        return Err(read
            .missing
            .iter()
            .filter(|m| m.required)
            .map(|m| m.line())
            .collect::<Vec<_>>()
            .join("\n"));
    }
    let m = read.manifest;
    let credit = |name: &str| {
        m.credits
            .iter()
            .find(|c| c.item == name)
            .map(|c| (c.credit.clone(), c.licence.clone()))
    };
    let mut cat = Catalogue::default();
    for doc in read.documents {
        let d = m
            .documents
            .iter()
            .find(|d| d.id == doc.id)
            .ok_or("Undeclared document")?;
        if d.rights > m.grant {
            return Err("Document exceeds source grant".into());
        }
        cat.documents.insert(
            doc.id,
            SourceDocument {
                name: doc.name.clone(),
                credit: credit(&doc.name),
                rights: d.rights,
                document: doc.document,
            },
        );
    }
    let mut decoded = 0usize;
    for p in &m.payloads {
        if p.rights > m.grant {
            return Err("Payload exceeds source grant".into());
        }
        let mut bytes = Vec::new();
        for h in p.blobs() {
            let Some(chunk) = pack.get(&h) else {
                if p.required {
                    return Err("Required content unavailable".into());
                }
                bytes.clear();
                break;
            };
            decoded = decoded
                .checked_add(chunk.len())
                .filter(|b| *b <= 128 << 20)
                .ok_or("Decoded payload limit exceeded")?;
            bytes.extend_from_slice(&chunk)
        }
        if bytes.len() as u64 != p.len || lince_world::package::digest(&bytes) != p.hash {
            if p.required {
                return Err("Required payload failed integrity check".into());
            }
            continue;
        }
        cat.payloads.push(SourcePayload {
            owner: p.owner,
            name: p.name.clone(),
            purpose: p.purpose,
            format: p.format,
            level: p.level,
            rights: p.rights,
            required: p.required,
            bytes,
            credit: credit(&p.name),
        });
    }
    Ok((
        cat,
        Profile {
            name: m.profile,
            scene: m.scene,
            grant: m.grant,
            max_level: m.max_level,
            purposes: m.purposes,
        },
    ))
}
pub(crate) fn write_new(path: &Path, export: &Export) -> Result<(), String> {
    let bytes = pack::encode(&export.root, &export.blobs).map_err(|e| e.to_string())?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut f = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    f.write_all(&bytes)
        .and_then(|_| f.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    f.persist_noclobber(path).map_err(|e| e.to_string())?;
    Ok(())
}
