use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Controller;
use super::record::{BUILD, credentials};
use crate::Result;
use crate::project::revision::{self, Bound};

pub const FILE: &str = ".lince/origin.json";
pub const SCHEMA: &str = "ailuros.firmware-origin/1";
pub const INSTALLATION_FILE: &str = "installation.json";
pub const INSTALLATION_SCHEMA: &str = "ailuros.firmware-installation/1";
pub const ENROLLMENT_FILE: &str = "enrollment.json";
pub const ENROLLMENT_SCHEMA: &str = "ailuros.firmware-enrollment/1";
pub const MAX_RECORD: u64 = 64 * 1024;

pub fn is_device_record(inside: &str) -> bool {
    inside == INSTALLATION_FILE || inside == ENROLLMENT_FILE
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    pub revision: Option<String>,
}

impl Origin {
    pub fn read(bytes: &[u8]) -> Result<Origin> {
        let origin: Origin = serde_json::from_slice(bytes)
            .map_err(|e| format!("{FILE} does not read as a firmware origin: {e}"))?;
        if origin.schema != SCHEMA {
            return Err(format!("{FILE} must declare `{SCHEMA}`"));
        }
        if origin.project.trim().is_empty() || origin.placement.trim().is_empty() {
            return Err(format!("{FILE} names no project or no placement"));
        }
        super::folder_name(&origin.folder)?;
        Ok(origin)
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn matches<'a>(
        &self,
        project: &str,
        controllers: &'a [Controller],
    ) -> std::result::Result<&'a Controller, String> {
        if self.project != project {
            return Err(format!(
                "this folder was exported from project {}, not the open one",
                self.project
            ));
        }
        controllers
            .iter()
            .find(|c| c.placement == self.placement && c.folder == self.folder)
            .ok_or_else(|| {
                format!(
                    "the open project has no firmware/{} for placement {}",
                    self.folder, self.placement
                )
            })
    }

    pub fn line(&self) -> String {
        format!(
            "project {} · placement {} · firmware/{} · {}",
            self.project,
            self.placement,
            self.folder,
            self.revision
                .as_deref()
                .map_or("never saved".to_owned(), |r| format!("revision {r}"))
        )
    }
}

pub fn export(
    controller: &Controller,
    sources: &BTreeMap<String, Vec<u8>>,
    project: &str,
    revision: Option<&str>,
) -> Result<Vec<(String, Vec<u8>)>> {
    let (prefix, outputs) = (controller.path(""), controller.path(BUILD));
    let mut files = Vec::new();
    for (path, bytes) in sources {
        if !path.starts_with(&prefix) || path.starts_with(&outputs) {
            continue;
        }
        let inside = &path[prefix.len()..];
        if inside.is_empty()
            || inside == FILE
            || inside.starts_with(".lince/")
            || is_device_record(inside)
        {
            continue;
        }
        if inside
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(format!("{path} is not a path an export can write"));
        }
        files.push((inside.to_owned(), bytes.clone()));
    }
    if files.is_empty() {
        return Err(format!("{prefix} holds no firmware project"));
    }
    let found = credentials(files.iter().map(|(p, b)| (p.as_str(), b.as_slice())));
    if !found.is_empty() {
        return Err(format!(
            "Nothing was exported: a credential never leaves the project. {}",
            found.join("; ")
        ));
    }
    let origin = Origin {
        schema: SCHEMA.to_owned(),
        project: project.to_owned(),
        placement: controller.placement.clone(),
        folder: controller.folder.clone(),
        revision: revision.map(str::to_owned),
    };
    files.push((FILE.to_owned(), origin.bytes()?));
    Ok(files)
}

pub fn read_folder(root: &Path) -> Result<Option<Origin>> {
    let path = root.join(FILE);
    if let Err(e) = std::fs::symlink_metadata(&path) {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(format!("{FILE}: {e}"));
    }
    let metadata = std::fs::symlink_metadata(&path).map_err(|e| format!("{FILE}: {e}"))?;
    if !metadata.is_file() || metadata.len() > MAX_RECORD {
        return Err(format!("{FILE} must be a regular file of at most {MAX_RECORD} bytes"));
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("{FILE}: {e}"))?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(format!("{FILE} grew beyond {MAX_RECORD} bytes"));
    }
    Origin::read(&bytes).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    pub revision: Option<String>,
    pub board_revision: Option<Bound>,
    pub artifact_fingerprint: String,
    pub chip: String,
    pub device_mac: String,
    pub images: Vec<(u32, String)>,
    pub started: Option<String>,
    pub authorized: String,
    pub evidence: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub schema: String,
    pub project: String,
    pub placement: String,
    pub folder: String,
    pub revision: Option<String>,
    pub board_revision: Option<Bound>,
    pub device_uid: String,
    pub device_revision: i64,
    pub public_key: String,
    pub authorized: String,
    pub evidence: String,
    pub at: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectRecord {
    Installation(Installation),
    Enrollment(Enrollment),
}

const FORBIDDEN: [&str; 5] = ["enabled", "grant", "token", "password", "private_key"];

impl ProjectRecord {
    pub fn read(bytes: &[u8]) -> Result<ProjectRecord> {
        if bytes.len() as u64 > MAX_RECORD {
            return Err("A device record is larger than a record may be".into());
        }
        let value = serde_json::from_slice::<serde_json::Value>(bytes)
            .map_err(|e| format!("A device record does not read: {e}"))?;
        let fields = value.as_object().ok_or("A device record is not an object")?;
        if let Some(word) = FORBIDDEN.iter().find(|w| fields.contains_key(**w)) {
            return Err(format!(
                "A device record never carries `{word}`: a record enables nothing"
            ));
        }
        if bytes.windows(11).any(|w| w == b"PRIVATE KEY") {
            return Err("A device record never carries a private key".into());
        }
        let schema = value["schema"].as_str().unwrap_or_default().to_owned();
        let read = |e: serde_json::Error| format!("A device record does not read: {e}");
        match schema.as_str() {
            INSTALLATION_SCHEMA => serde_json::from_slice(bytes)
                .map(ProjectRecord::Installation)
                .map_err(read),
            ENROLLMENT_SCHEMA => serde_json::from_slice(bytes)
                .map(ProjectRecord::Enrollment)
                .map_err(read),
            other => Err(format!("{other:?} is not a device record this build reads")),
        }
    }

    fn named(&self) -> (&str, &str, &str) {
        match self {
            ProjectRecord::Installation(r) => (&r.project, &r.placement, &r.folder),
            ProjectRecord::Enrollment(r) => (&r.project, &r.placement, &r.folder),
        }
    }

    pub fn path(&self, controller: &Controller) -> String {
        controller.path(match self {
            ProjectRecord::Installation(_) => INSTALLATION_FILE,
            ProjectRecord::Enrollment(_) => ENROLLMENT_FILE,
        })
    }

    pub fn of(&self, origin: &Origin) -> Result<()> {
        let origin_named = (
            origin.project.as_str(),
            origin.placement.as_str(),
            origin.folder.as_str(),
        );
        if self.named() != origin_named {
            return Err("The device record names another project, placement or folder".into());
        }
        Ok(())
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let mut bytes = match self {
            ProjectRecord::Installation(r) => serde_json::to_vec_pretty(r),
            ProjectRecord::Enrollment(r) => serde_json::to_vec_pretty(r),
        }
        .map_err(|e| e.to_string())?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    pub fn board_revision(&self) -> Option<&Bound> {
        match self {
            ProjectRecord::Installation(r) => r.board_revision.as_ref(),
            ProjectRecord::Enrollment(r) => r.board_revision.as_ref(),
        }
    }

    pub fn line(&self) -> String {
        match self {
            ProjectRecord::Installation(r) => format!(
                "{} {} on {}, read back at {} and {} · {}",
                r.chip,
                r.device_mac,
                label(r.board_revision.as_ref()),
                r.images
                    .iter()
                    .map(|(offset, _)| format!("{offset:#x}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                r.started.as_deref().map_or_else(
                    || "its start not observable".to_owned(),
                    |l| format!("seen starting: {l}")
                ),
                r.at
            ),
            ProjectRecord::Enrollment(r) => format!(
                "device {} at revision {} on {} · {}",
                r.device_uid,
                r.device_revision,
                label(r.board_revision.as_ref()),
                r.at
            ),
        }
    }

    pub fn what(&self) -> &'static str {
        match self {
            ProjectRecord::Installation(_) => "installation",
            ProjectRecord::Enrollment(_) => "enrollment",
        }
    }
}

pub fn board_revision(root: &Path) -> Result<Option<Bound>> {
    revision::read(root)?.map(|record| record.bound()).transpose()
}

#[derive(Clone, Copy, Debug)]
pub struct Said<'a> {
    pub authorized: &'a str,
    pub evidence: &'a str,
    pub at: &'a str,
}

pub fn installation(
    origin: &Origin,
    installed: &crate::project::Installation,
    board_revision: Option<Bound>,
    said: Said,
) -> ProjectRecord {
    ProjectRecord::Installation(Installation {
        schema: INSTALLATION_SCHEMA.to_owned(),
        project: origin.project.clone(),
        placement: origin.placement.clone(),
        folder: origin.folder.clone(),
        revision: origin.revision.clone(),
        board_revision,
        artifact_fingerprint: installed.fingerprint.clone(),
        chip: installed.chip.clone(),
        device_mac: installed.mac.clone(),
        images: installed.images.clone(),
        started: installed.started.clone(),
        authorized: said.authorized.to_owned(),
        evidence: said.evidence.to_owned(),
        at: said.at.to_owned(),
    })
}

pub fn enrollment(
    origin: &Origin,
    board_revision: Option<Bound>,
    device_uid: &str,
    device_revision: i64,
    public_key: &str,
    said: Said,
) -> ProjectRecord {
    ProjectRecord::Enrollment(Enrollment {
        schema: ENROLLMENT_SCHEMA.to_owned(),
        project: origin.project.clone(),
        placement: origin.placement.clone(),
        folder: origin.folder.clone(),
        revision: origin.revision.clone(),
        board_revision,
        device_uid: device_uid.to_owned(),
        device_revision,
        public_key: public_key.to_owned(),
        authorized: said.authorized.to_owned(),
        evidence: said.evidence.to_owned(),
        at: said.at.to_owned(),
    })
}

fn label(bound: Option<&Bound>) -> String {
    bound.map_or_else(|| "no board revision".to_owned(), |b| b.label.clone())
}

pub fn standing(
    record: &ProjectRecord,
    current: Option<&Bound>,
) -> std::result::Result<String, String> {
    if record.board_revision() != current {
        return Err(format!(
            "the {} was recorded on {}; the board revision is now {}. Validate the pins against \
             it and record new physical evidence, even when the same source builds",
            record.what(),
            label(record.board_revision()),
            label(current)
        ));
    }
    Ok(record.line())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller() -> Controller {
        Controller {
            placement: "slot-1".into(),
            folder: "head".into(),
        }
    }

    #[test]
    fn an_export_carries_its_origin_and_matches_only_its_own_project_and_placement() {
        let sources = BTreeMap::from([
            ("firmware/head/Cargo.toml".to_owned(), b"[package]\n".to_vec()),
            ("firmware/head/src/main.rs".to_owned(), b"fn main() {}\n".to_vec()),
            ("firmware/head/build/head.elf".to_owned(), b"\x7fELF".to_vec()),
            ("firmware/head/installation.json".to_owned(), b"{}".to_vec()),
            ("firmware/tail/src/main.rs".to_owned(), b"fn main() {}\n".to_vec()),
        ]);
        let files = export(&controller(), &sources, "project-1", Some("rev-1")).unwrap();
        let names: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(names, ["Cargo.toml", "src/main.rs", FILE]);

        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read_folder(folder.path()).unwrap(), None, "no origin, no project");
        for (path, bytes) in &files {
            let at = folder.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, bytes).unwrap();
        }
        let origin = read_folder(folder.path()).unwrap().expect("an origin");
        assert_eq!(origin.revision.as_deref(), Some("rev-1"));
        let list = [controller()];
        assert_eq!(origin.matches("project-1", &list).unwrap(), &list[0]);
        assert!(origin.matches("project-2", &list).is_err());
        let moved = [Controller {
            placement: "slot-2".into(),
            folder: "head".into(),
        }];
        assert!(origin.matches("project-1", &moved).is_err());

        let mut secret = sources.clone();
        secret.insert(
            "firmware/head/src/wifi.rs".into(),
            b"pub const WIFI_PASSWORD: &str = \"hunter2\";\n".to_vec(),
        );
        assert!(export(&controller(), &secret, "project-1", None).is_err());
    }

    #[test]
    fn a_device_record_belongs_to_its_origin_and_enables_nothing() {
        let origin = Origin {
            schema: SCHEMA.into(),
            project: "project-1".into(),
            placement: "slot-1".into(),
            folder: "head".into(),
            revision: Some("rev-1".into()),
        };
        let verified = crate::project::Installation {
            chip: "esp32c3".into(),
            mac: "aa:bb".into(),
            fingerprint: "f1".into(),
            images: vec![(0x10000, "d1".into())],
            started: Some("I (45) boot: Loaded app from partition at offset 0x10000".into()),
        };
        let bench = Bound {
            label: "esp32-c3-devkitm-1 v1.0".into(),
            sha384: "b1".into(),
        };
        let said = Said {
            authorized: "probed",
            evidence: "written",
            at: "t",
        };
        let installed = installation(&origin, &verified, Some(bench.clone()), said);
        let read = ProjectRecord::read(&installed.bytes().unwrap()).unwrap();
        assert_eq!(read, installed);
        assert_eq!(read.path(&controller()), "firmware/head/installation.json");
        assert!(read.of(&origin).is_ok());
        let enrolled = enrollment(&origin, Some(bench.clone()), "e_a", 3, "pk", said);
        let read = ProjectRecord::read(&enrolled.bytes().unwrap()).unwrap();
        assert_eq!(read.path(&controller()), "firmware/head/enrollment.json");
        let mut other = origin.clone();
        other.placement = "slot-2".into();
        assert!(read.of(&other).is_err());

        assert!(standing(&installed, Some(&bench)).unwrap().contains("seen starting"));
        let custom = Bound {
            label: "lince-carrier custom-1".into(),
            sha384: "c1".into(),
        };
        let stale = standing(&installed, Some(&custom)).unwrap_err();
        assert!(stale.contains("recorded on esp32-c3-devkitm-1 v1.0"), "{stale}");
        assert!(stale.contains("now lince-carrier custom-1"), "{stale}");
        assert!(stale.contains("new physical evidence"), "{stale}");
        assert!(standing(&enrolled, None).is_err(), "a revision removed is a change too");

        let mut text = String::from_utf8(enrolled.bytes().unwrap()).unwrap();
        text = text.replacen("\"public_key\"", "\"enabled\": true,\n  \"public_key\"", 1);
        assert!(ProjectRecord::read(text.as_bytes()).unwrap_err().contains("enables nothing"));
    }
}
