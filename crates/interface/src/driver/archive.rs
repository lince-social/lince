//! An **independent reader** of a saved `.ailuros` archive, for the driver's `archive` step
//! (Authoring, "Check the archive and the retained bench map with a reader the app does not use for
//! its own save").
//!
//! The app writes and reads its archives through `lince-ailuros-package`, on the `zip` crate. This
//! reader shares neither: it walks the ZIP structure itself from the end-of-central-directory
//! record, reads every member's local header and bytes, checks each member's CRC-32 and sizes
//! against both headers, and then checks the inventory (`manifest.json`) against the bytes: every
//! member is declared exactly once, every declared file is present, and each SHA-256 matches. A
//! member the writer stored compressed is refused by name, because the package writer stores every
//! member and a reader that guessed at compression would be checking something else.
//!
//! Zip64 and multi-disk archives are refused: a project archive is far below their limits.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

/// The inventory's name at the archive's root.
const MANIFEST: &str = "manifest.json";
/// The bytes this reader looks back over for the end-of-central-directory record: its 22 bytes
/// and the longest comment a ZIP may carry.
const TAIL: usize = 22 + u16::MAX as usize;

/// What an archive holds, read and checked.
#[derive(Debug)]
pub(crate) struct Read {
    pub(crate) project: String,
    pub(crate) revision: String,
    /// Every member but the inventory, by its path.
    pub(crate) members: BTreeMap<String, Vec<u8>>,
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes
        .get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| format!("the archive ends inside a field at byte {at}"))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| format!("the archive ends inside a field at byte {at}"))
}

/// CRC-32 as ZIP defines it (reflected, polynomial 0xEDB88320), computed here bit by bit.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads and checks `bytes` as a `.ailuros` archive.
pub(crate) fn read(bytes: &[u8]) -> Result<Read, String> {
    let start = bytes.len().saturating_sub(TAIL);
    let end = (start..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&at| u32_at(bytes, at) == Ok(0x0605_4b50))
        .ok_or("no end-of-central-directory record: not a ZIP archive")?;
    if u16_at(bytes, end + 4)? != 0 || u16_at(bytes, end + 6)? != 0 {
        return Err("a multi-disk archive is not read".into());
    }
    let count = u16_at(bytes, end + 10)?;
    let size = u32_at(bytes, end + 12)? as usize;
    let offset = u32_at(bytes, end + 16)? as usize;
    if count == u16::MAX || size == u32::MAX as usize || offset == u32::MAX as usize {
        return Err("a Zip64 archive is not read".into());
    }
    if offset + size > end {
        return Err("the central directory runs past its end record".into());
    }
    let mut members: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut at = offset;
    for _ in 0..count {
        if u32_at(bytes, at)? != 0x0201_4b50 {
            return Err(format!("no central directory header at byte {at}"));
        }
        let method = u16_at(bytes, at + 10)?;
        let crc = u32_at(bytes, at + 16)?;
        let stored = u32_at(bytes, at + 20)? as usize;
        let length = u32_at(bytes, at + 24)? as usize;
        let name_len = u16_at(bytes, at + 28)? as usize;
        let extra_len = u16_at(bytes, at + 30)? as usize;
        let comment_len = u16_at(bytes, at + 32)? as usize;
        let local = u32_at(bytes, at + 42)? as usize;
        let name = bytes
            .get(at + 46..at + 46 + name_len)
            .ok_or("a member's name runs past the archive")?;
        let name = String::from_utf8(name.to_vec())
            .map_err(|_| format!("a member's name at byte {at} is not UTF-8"))?;
        at += 46 + name_len + extra_len + comment_len;
        if name.ends_with('/') {
            continue;
        }
        if name.starts_with('/') || name.split('/').any(|part| part == ".." || part.is_empty()) {
            return Err(format!("{name} is not a relative path inside the archive"));
        }
        if method != 0 {
            return Err(format!(
                "{name} is compressed (method {method}); the package writer stores every member"
            ));
        }
        if stored != length {
            return Err(format!("{name} is stored with {stored} bytes but declares {length}"));
        }
        if u32_at(bytes, local)? != 0x0403_4b50 {
            return Err(format!("{name} has no local header at byte {local}"));
        }
        let local_name_len = u16_at(bytes, local + 26)? as usize;
        let local_extra_len = u16_at(bytes, local + 28)? as usize;
        let local_name = bytes
            .get(local + 30..local + 30 + local_name_len)
            .ok_or_else(|| format!("{name}'s local header runs past the archive"))?;
        if local_name != name.as_bytes() {
            return Err(format!("{name}'s local header names another member"));
        }
        let data = local + 30 + local_name_len + local_extra_len;
        let content = bytes
            .get(data..data + length)
            .ok_or_else(|| format!("{name}'s bytes run past the archive"))?;
        if crc32(content) != crc {
            return Err(format!("{name}'s bytes do not match their CRC-32"));
        }
        if members.insert(name.clone(), content.to_vec()).is_some() {
            return Err(format!("{name} is in the archive twice"));
        }
    }
    let (project, revision) = inventory(&members)?;
    members.remove(MANIFEST);
    Ok(Read { project, revision, members })
}

/// Apply the same inventory checks to the members of an unpacked project
/// before copying them into another installation.
pub(super) fn inventory(members: &BTreeMap<String, Vec<u8>>) -> Result<(String, String), String> {
    let manifest = members
        .get(MANIFEST)
        .ok_or("the archive carries no manifest.json")?;
    let manifest: serde_json::Value = serde_json::from_slice(manifest)
        .map_err(|e| format!("manifest.json is not JSON: {e}"))?;
    let text = |key: &str| {
        manifest[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("manifest.json has no {key}"))
    };
    if manifest["format"] != "ailuros" {
        return Err("manifest.json does not say format ailuros".into());
    }
    let files = manifest["files"]
        .as_array()
        .ok_or("manifest.json lists no files")?;
    let mut declared = BTreeSet::new();
    for file in files {
        let path = file["path"].as_str().ok_or("a manifest file has no path")?;
        let digest = file["sha256"]
            .as_str()
            .ok_or_else(|| format!("{path} has no sha256 in the manifest"))?;
        if path == MANIFEST {
            return Err("The inventory cannot list itself as a payload.".into());
        }
        if !declared.insert(path.to_owned()) {
            return Err(format!("{path} is declared twice"));
        }
        let content = members
            .get(path)
            .ok_or_else(|| format!("{path} is declared but not in the archive"))?;
        let found = hex(&Sha256::digest(content));
        if found != digest {
            return Err(format!(
                "{path} hashes to {found}, not the {digest} the manifest declares"
            ));
        }
    }
    if let Some(stray) = members.keys().find(|path| path.as_str() != MANIFEST && !declared.contains(*path)) {
        return Err(format!("{stray} is in the archive but not declared"));
    }
    Ok((text("project")?, text("revision")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stored ZIP of `members`, written here by hand so the test shares nothing with the app's
    /// writer either.
    fn zipped(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, bytes) in members {
            let local = out.len() as u32;
            let crc = crc32(bytes);
            let fixed = |sig: u32| {
                let mut h = sig.to_le_bytes().to_vec();
                h.extend_from_slice(&20u16.to_le_bytes());
                h
            };
            let mut head = fixed(0x0403_4b50);
            head.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            head.extend_from_slice(&crc.to_le_bytes());
            head.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            head.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            head.extend_from_slice(&(name.len() as u16).to_le_bytes());
            head.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&head);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(bytes);
            let mut entry = fixed(0x0201_4b50);
            entry.extend_from_slice(&20u16.to_le_bytes());
            entry.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
            entry.extend_from_slice(&crc.to_le_bytes());
            entry.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            entry.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            entry.extend_from_slice(&(name.len() as u16).to_le_bytes());
            entry.extend_from_slice(&[0; 12]);
            entry.extend_from_slice(&local.to_le_bytes());
            entry.extend_from_slice(name.as_bytes());
            central.extend_from_slice(&entry);
        }
        let offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(members.len() as u16).to_le_bytes());
        out.extend_from_slice(&(members.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn manifest(files: &[(&str, &[u8])]) -> Vec<u8> {
        let files: Vec<serde_json::Value> = files
            .iter()
            .map(|(path, bytes)| {
                serde_json::json!({
                    "path": path, "role": "source", "sha256": hex(&Sha256::digest(bytes))
                })
            })
            .collect();
        serde_json::to_vec(&serde_json::json!({
            "format": "ailuros", "version": 1, "project": "Head", "revision": "r1",
            "entry": "electronics/Head.kicad_sch", "files": files
        }))
        .expect("json")
    }

    #[test]
    fn crc32_is_the_zip_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn an_archive_is_read_independently_and_every_mismatch_is_named() {
        let contacts: &[u8] = b"hole,lead\nA2,J1.2\n";
        let layout: &[u8] = b"{\"holes\":[]}";
        let files = [("bench/contacts.csv", contacts), ("bench/layout.json", layout)];
        let inventory = manifest(&files);
        let whole = zipped(&[
            ("manifest.json", &inventory),
            ("bench/contacts.csv", contacts),
            ("bench/layout.json", layout),
        ]);
        let read = read(&whole).expect("a whole archive reads");
        assert_eq!((read.project.as_str(), read.revision.as_str()), ("Head", "r1"));
        assert_eq!(read.members["bench/contacts.csv"], contacts);

        // A member changed after the inventory was written.
        let changed = zipped(&[
            ("manifest.json", &inventory),
            ("bench/contacts.csv", b"hole,lead\nA3,J1.2\n"),
            ("bench/layout.json", layout),
        ]);
        assert!(super::read(&changed).unwrap_err().contains("hashes to"));
        // A declared member missing, and one nobody declared.
        let missing = zipped(&[("manifest.json", &inventory), ("bench/contacts.csv", contacts)]);
        assert!(super::read(&missing).unwrap_err().contains("declared but not in the archive"));
        let stray = zipped(&[
            ("manifest.json", &inventory),
            ("bench/contacts.csv", contacts),
            ("bench/layout.json", layout),
            ("notes.txt", b"x"),
        ]);
        assert!(super::read(&stray).unwrap_err().contains("not declared"));
        // A flipped byte inside a member fails its CRC before any digest is read.
        let mut flipped = whole.clone();
        let at = flipped
            .windows(contacts.len())
            .position(|w| w == contacts)
            .expect("the member's bytes");
        flipped[at] ^= 1;
        assert!(super::read(&flipped).unwrap_err().contains("CRC-32"));
        // Not an archive at all.
        assert!(super::read(b"plain text").is_err());
    }
}
