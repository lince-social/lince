//! `firmware/<folder>/installation.json` and `firmware/<folder>/enrollment.json`: what was put on
//! a device and which unit was enrolled (Ailuros 14), read here so each file is a source family
//! of its own (`firmware-installation`, `firmware-enrollment`) written whole through
//! `Edit::Source` and undone like any edit.
//!
//! The records are written by `lince_ailuros::firmware::origin::ProjectRecord`. This crate cannot
//! depend on that one, so this is an independent reader of the same rules:
//!
//! - at most [`MAX_RECORD`] bytes, one JSON object;
//! - **a record enables nothing**: no `enabled`, `grant`, `token`, `password` or `private_key`
//!   member, and no `PRIVATE KEY` text anywhere;
//! - exactly the fields of [`Installation`] or [`Enrollment`], by the schema it names;
//! - every SHA-384 (a board revision's, an image's) is 96 lowercase hexadecimal characters;
//! - an installation that saw the application start names the images it verified;
//!
//! and one rule of its place in the package: it lives at exactly `firmware/<folder>/<name>`, one
//! folder deep, and its `folder` field is that folder. Every refusal names the file.

use serde::Deserialize;

use crate::Error;

/// The file name of an installation record inside its firmware folder.
pub const INSTALLATION: &str = "installation.json";
/// The schema an installation record carries.
pub const INSTALLATION_SCHEMA: &str = "ailuros.firmware-installation/1";
/// The file name of an enrollment record inside its firmware folder.
pub const ENROLLMENT: &str = "enrollment.json";
/// The schema an enrollment record carries.
pub const ENROLLMENT_SCHEMA: &str = "ailuros.firmware-enrollment/1";
/// The largest record either file may hold.
pub const MAX_RECORD: usize = 64 * 1024;

/// Members no device record may carry: an access state, a grant, a credential.
const FORBIDDEN: [&str; 5] = ["enabled", "grant", "token", "password", "private_key"];

/// The physical board revision a record is evidence for, and for that revision only.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardRevision {
    /// `<board> <revision>`, for a person reading the record.
    pub label: String,
    /// The digest of the board revision record as it was read.
    pub sha384: String,
}

/// One installation Karma confirmed, as the project keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    /// The revision the folder was exported at.
    pub revision: Option<String>,
    /// The physical board revision the image was built for and installed on.
    pub board_revision: Option<BoardRevision>,
    /// The installed artifact's fingerprint.
    pub artifact_fingerprint: String,
    pub chip: String,
    pub device_mac: String,
    /// Each image's offset and the SHA-384 the device held there after the write, in JSON
    /// `[[offset, sha384], …]`.
    pub images: Vec<(u32, String)>,
    /// The boot line that showed the application starting.
    pub started: Option<String>,
    /// What authorized the write, in Karma's words. A record of it, never the authorization.
    pub authorized: String,
    /// What confirmed it, in Karma's words.
    pub evidence: String,
    pub at: String,
}

/// One enrollment Karma confirmed: the unit's public key and its device record, never its access
/// state.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    pub revision: Option<String>,
    /// The physical board revision the enrolled unit sits on.
    pub board_revision: Option<BoardRevision>,
    pub device_uid: String,
    pub device_revision: i64,
    pub public_key: String,
    pub authorized: String,
    pub evidence: String,
    pub at: String,
}

/// Read and validate `bytes` as the installation record at `path`.
pub fn read_installation(path: &str, bytes: &[u8]) -> Result<Installation, Error> {
    let named = |why: String| Error::Refused(format!("{path}: {why}"));
    let folder = folder_of(path, INSTALLATION).map_err(named)?;
    let record: Installation = record(bytes, INSTALLATION_SCHEMA).map_err(named)?;
    installation_holds(&record).map_err(named)?;
    same_folder(&record.folder, folder).map_err(named)?;
    Ok(record)
}

/// Read and validate `bytes` as the enrollment record at `path`.
pub fn read_enrollment(path: &str, bytes: &[u8]) -> Result<Enrollment, Error> {
    let named = |why: String| Error::Refused(format!("{path}: {why}"));
    let folder = folder_of(path, ENROLLMENT).map_err(named)?;
    let record: Enrollment = record(bytes, ENROLLMENT_SCHEMA).map_err(named)?;
    board_holds(record.board_revision.as_ref()).map_err(named)?;
    same_folder(&record.folder, folder).map_err(named)?;
    Ok(record)
}

/// The record's own rules, without its place in the package: what a file admits wherever it is.
pub fn check_installation(name: &str, bytes: &[u8]) -> Result<Installation, Error> {
    let named = |why: String| Error::Refused(format!("{name}: {why}"));
    let record: Installation = record(bytes, INSTALLATION_SCHEMA).map_err(named)?;
    installation_holds(&record).map_err(named)?;
    Ok(record)
}

/// See [`check_installation`].
pub fn check_enrollment(name: &str, bytes: &[u8]) -> Result<Enrollment, Error> {
    let named = |why: String| Error::Refused(format!("{name}: {why}"));
    let record: Enrollment = record(bytes, ENROLLMENT_SCHEMA).map_err(named)?;
    board_holds(record.board_revision.as_ref()).map_err(named)?;
    Ok(record)
}

/// An installation's digests are SHA-384s, and one that saw the application start names the
/// images it verified.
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

/// The rules of `ProjectRecord::read`, for the one schema this file must carry.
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

/// The folder of `firmware/<folder>/<name>`, refusing any other place.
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
