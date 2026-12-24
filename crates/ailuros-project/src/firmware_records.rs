use serde::Deserialize;

use crate::Error;

pub const INSTALLATION: &str = "installation.json";
pub const INSTALLATION_SCHEMA: &str = "ailuros.firmware-installation/1";
pub const ENROLLMENT: &str = "enrollment.json";
pub const ENROLLMENT_SCHEMA: &str = "ailuros.firmware-enrollment/1";
pub const MAX_RECORD: usize = 64 * 1024;

const FORBIDDEN: [&str; 5] = ["enabled", "grant", "token", "password", "private_key"];

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardRevision {
    pub label: String,
    pub sha384: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    pub revision: Option<String>,
    pub board_revision: Option<BoardRevision>,
    pub artifact_fingerprint: String,
    pub chip: String,
    pub device_mac: String,
    pub images: Vec<(u32, String)>,
    pub started: Option<String>,
    pub authorized: String,
    pub evidence: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    pub revision: Option<String>,
    pub board_revision: Option<BoardRevision>,
    pub device_uid: String,
    pub device_revision: i64,
    pub public_key: String,
    pub authorized: String,
    pub evidence: String,
    pub at: String,
}

pub fn read_installation(path: &str, bytes: &[u8]) -> Result<Installation, Error> {
    let named = |why: String| Error::Refused(format!("{path}: {why}"));
    let folder = folder_of(path, INSTALLATION).map_err(named)?;
    let record: Installation = record(bytes, INSTALLATION_SCHEMA).map_err(named)?;
    installation_holds(&record).map_err(named)?;
    same_folder(&record.folder, folder).map_err(named)?;
    Ok(record)
}

pub fn read_enrollment(path: &str, bytes: &[u8]) -> Result<Enrollment, Error> {
    let named = |why: String| Error::Refused(format!("{path}: {why}"));
    let folder = folder_of(path, ENROLLMENT).map_err(named)?;
    let record: Enrollment = record(bytes, ENROLLMENT_SCHEMA).map_err(named)?;
    board_holds(record.board_revision.as_ref()).map_err(named)?;
    same_folder(&record.folder, folder).map_err(named)?;
    Ok(record)
}

pub fn check_installation(name: &str, bytes: &[u8]) -> Result<Installation, Error> {
    let named = |why: String| Error::Refused(format!("{name}: {why}"));
    let record: Installation = record(bytes, INSTALLATION_SCHEMA).map_err(named)?;
    installation_holds(&record).map_err(named)?;
    Ok(record)
}

pub fn check_enrollment(name: &str, bytes: &[u8]) -> Result<Enrollment, Error> {
    let named = |why: String| Error::Refused(format!("{name}: {why}"));
    let record: Enrollment = record(bytes, ENROLLMENT_SCHEMA).map_err(named)?;
    board_holds(record.board_revision.as_ref()).map_err(named)?;
    Ok(record)
}

fn installation_holds(record: &Installation) -> Result<(), String> {
    board_holds(record.board_revision.as_ref())?;
    for (offset, digest) in &record.images {
        sha384(&format!("the image at offset {offset}"), digest)?;
    }
    if record.started.is_some() && record.images.is_empty() {
        return Err("says the application started and names no image it verified".to_owned());
    }
    Ok(())
}

fn board_holds(board: Option<&BoardRevision>) -> Result<(), String> {
    match board {
        Some(board) => sha384(&format!("board revision {:?}", board.label), &board.sha384),
        None => Ok(()),
    }
}

fn sha384(what: &str, digest: &str) -> Result<(), String> {
    if digest.len() == 96 && digest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(())
    } else {
        Err(format!("{what} needs a SHA-384 of 96 lowercase hexadecimal characters"))
    }
}

fn record<T: serde::de::DeserializeOwned>(bytes: &[u8], schema: &str) -> Result<T, String> {
    if bytes.len() > MAX_RECORD {
        return Err(format!("a device record is larger than {MAX_RECORD} bytes"));
    }
    let value = serde_json::from_slice::<serde_json::Value>(bytes)
        .map_err(|e| format!("a device record does not read: {e}"))?;
    let fields = value
        .as_object()
        .ok_or_else(|| "a device record is not an object".to_owned())?;
    if let Some(word) = FORBIDDEN.iter().find(|word| fields.contains_key(**word)) {
        return Err(format!(
            "a device record never carries `{word}`: a record enables nothing"
        ));
    }
    if bytes.windows(11).any(|window| window == b"PRIVATE KEY") {
        return Err("a device record never carries a private key".to_owned());
    }
    let found = value["schema"].as_str().unwrap_or_default();
    if found != schema {
        return Err(format!("declares the schema {found:?}; this file holds {schema}"));
    }
    serde_json::from_value(value).map_err(|e| format!("a device record does not read: {e}"))
}

fn folder_of<'a>(path: &'a str, name: &str) -> Result<&'a str, String> {
    path.strip_prefix("firmware/")
        .and_then(|rest| rest.strip_suffix(name))
        .and_then(|folder| folder.strip_suffix('/'))
        .filter(|folder| !folder.is_empty() && !folder.contains('/'))
        .ok_or_else(|| format!("a firmware record lives at firmware/<folder>/{name}"))
}

fn same_folder(declared: &str, folder: &str) -> Result<(), String> {
    if declared == folder {
        Ok(())
    } else {
        Err(format!("declares the folder {declared:?} and lives in firmware/{folder}/"))
    }
}
