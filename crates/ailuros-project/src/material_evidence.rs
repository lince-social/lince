//! `evidence/materials/`: the raw observations and supplier packs a material revision is imported
//! from (06), kept as they arrived beside the revisions under `materials/` that cite them.
//!
//! | Path | Holds | Read by |
//! | --- | --- | --- |
//! | `evidence/materials/<name>.csv` | a coupon table: UTF-8 CSV, units in the numeric headers | [`lince_specimen::properties::material::read_csv`] |
//! | `evidence/materials/<name>.json` | the table's metadata (source, revision, temperature, absolute bounds, conditioning, calibration), or an offline supplier pack | [`lince_specimen::properties::material::read_metadata`], [`lince_specimen::properties::pack::Pack::import`] |
//! | `evidence/materials/<name>.fit.json` | a density fitted on some coupons and tested on the rest, kept passed or failed | [`lince_specimen::properties::coupons::Fit::from_json`] |
//!
//! A member is written whole through `Edit::Source` and versioned by its SHA-256, so the revision
//! a material's source cites is the exact bytes it was imported from. Bytes neither reader takes
//! are refused, naming the path. Other `evidence/` files stay unclaimed and are kept as they are.

use lince_ailuros_package::manifest::Role;
use lince_specimen::properties::coupons::Fit;
use lince_specimen::properties::material::{read_csv, read_metadata};
use lince_specimen::properties::pack::Pack;

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId, RevisionId};

/// The folder material evidence lives in.
pub const FOLDER: &str = "evidence/materials/";

/// Coupon tables, their metadata and offline supplier packs.
pub static MATERIAL_EVIDENCE: Family = Family {
    id: "material-evidence",
    directory: "evidence/",
    extensions: &["materials/"],
    role: Role::Source,
    operations: &["read", "import"],
};

/// What `bytes` hold, or why no material evidence reader takes them.
fn read(path: &str, bytes: &[u8]) -> Result<&'static str, Error> {
    let refuse = |why: String| Error::Refused(format!("{path}: {why}"));
    let name = path
        .strip_prefix(FOLDER)
        .ok_or_else(|| refuse(format!("not under {FOLDER}")))?;
    let (stem, extension) = name
        .rsplit_once('.')
        .ok_or_else(|| refuse("names no .csv or .json file".to_owned()))?;
    if stem.is_empty() || stem.contains('/') {
        return Err(refuse(format!(
            "a file directly in {FOLDER}, named before its extension, is expected"
        )));
    }
    match extension {
        "csv" => {
            let text = std::str::from_utf8(bytes)
                .map_err(|_| refuse("a coupon table is UTF-8 text".to_owned()))?;
            read_csv(text).map_err(|why| refuse(format!("not a coupon table: {why}")))?;
            Ok("coupon table")
        }
        "json" if stem.ends_with(".elastic") => {
            lince_specimen::properties::predict::record::ElasticRecord::read(bytes)
                .map_err(|why| refuse(format!("invalid elastic evidence: {why}")))?;
            Ok("elastic evidence")
        }
        "json" if stem.ends_with(".fit") => {
            Fit::from_json(bytes).map_err(|why| refuse(format!("not a coupon fit: {why}")))?;
            Ok("coupon fit")
        }
        "json" => match Pack::import(bytes) {
            Ok(_) => Ok("supplier pack"),
            Err(pack) => match read_metadata(bytes) {
                Ok(_) => Ok("coupon metadata"),
                Err(metadata) => Err(refuse(format!(
                    "neither an offline supplier pack ({pack}) nor a coupon table's metadata \
                     ({metadata})"
                ))),
            },
        },
        other => Err(refuse(format!(
            "a .{other} file is no material evidence: a coupon table is .csv, its metadata or a \
             supplier pack .json"
        ))),
    }
}

/// `evidence/materials/<name>.csv` and `.json`.
pub struct MaterialEvidence;

impl SourceHandler for MaterialEvidence {
    fn family(&self) -> &'static Family {
        &MATERIAL_EVIDENCE
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        read(path, bytes).map(|_| ())
    }

    /// The file itself, at the revision its own bytes name: their SHA-256.
    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { path } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "material evidence resolves as the file itself only".to_owned(),
            });
        };
        read(path, bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Evidence,
                key.clone(),
            )?,
            revision: Some(RevisionId(crate::session::sha256_hex(bytes))),
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    /// Bytes one of the readers takes may be replaced whole; anything else is kept as it is.
    fn support(&self, bytes: &[u8]) -> Support {
        let as_csv = read(&format!("{FOLDER}any.csv"), bytes);
        let as_json = read(&format!("{FOLDER}any.json"), bytes);
        let as_fit = read(&format!("{FOLDER}any.fit.json"), bytes);
        match (as_csv, as_json, as_fit) {
            (Ok(_), _, _) | (_, Ok(_), _) | (_, _, Ok(_)) => Support::Writable,
            (Err(_), Err(error), Err(_)) => Support::read_only(error.to_string()),
        }
    }
}
