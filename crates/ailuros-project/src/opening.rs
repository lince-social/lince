//! `mechanical/opening.json`: the housing opening a board's plug passes through (05,
//! `connector_clearance`), as the Record prints it.
//!
//! The file states the test envelope in the board's own frame: the opening's centre along x, its
//! width and the mating plug's width, with the occurrence, the frame and the port the plug
//! carries. The plug's own x is never stored here: the plug is centred on its footprint's origin,
//! so a reader takes that x from the board each time. Editing this file moves only the opening,
//! and moving the footprint moves only the plug.
//!
//! **The format.** One object, in this order:
//!
//! | key | value |
//! | --- | --- |
//! | `occurrence` | the occurrence the housing belongs to, as `assembly/bindings` names it (1 to 256 bytes) |
//! | `frame` | the frame the numbers are stated in (1 to 256 bytes) |
//! | `port` | the port the plug carries on that occurrence (1 to 256 bytes) |
//! | `opening_centre_x_mm` | a finite number, at most [`MAX_MM`] from the origin |
//! | `opening_width_mm` | above 0 and at most [`MAX_MM`] |
//! | `plug_width_mm` | above 0 and at most [`MAX_MM`] |
//!
//! The file has no `schema` key, because the Record's example has none; that is why it is a family
//! of its own and not a member of the feature histories that share `mechanical/`. A reader refuses
//! an unknown key, a repeated key and a missing one, so a file of another layout is preserved
//! untouched rather than half read.

use lince_ailuros_package::manifest::Role;
use serde::Deserialize;

use crate::objects::{Discipline, ObjectKey, ObjectRef, Resolved};
use crate::sources::{Family, SourceHandler, Support};
use crate::{Error, ProjectId};

/// Where the opening travels in a package.
pub const PATH: &str = "mechanical/opening.json";
/// The farthest coordinate and the widest width, millimetres: ten metres.
pub const MAX_MM: f64 = 10_000.0;
/// The longest occurrence, frame or port name, bytes.
const MAX_TEXT: usize = 256;

/// `mechanical/opening.json`, read whole.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    /// The occurrence whose housing holds the opening.
    pub occurrence: String,
    /// The frame the numbers are stated in.
    pub frame: String,
    /// The port the plug carries.
    pub port: String,
    pub opening_centre_x_mm: f64,
    pub opening_width_mm: f64,
    pub plug_width_mm: f64,
}

impl Opening {
    /// Every field checked, or the first that is wrong.
    pub fn check(&self) -> Result<(), Error> {
        for (name, text) in [
            ("occurrence", &self.occurrence),
            ("frame", &self.frame),
            ("port", &self.port),
        ] {
            if text.trim().is_empty() {
                return Err(bad(name, "is empty".to_owned()));
            }
            if text.len() > MAX_TEXT {
                return Err(bad(name, format!("is longer than {MAX_TEXT} bytes")));
            }
            if text.trim() != text {
                return Err(bad(name, "starts or ends with a space".to_owned()));
            }
        }
        let centre = self.opening_centre_x_mm;
        if !(centre.is_finite() && centre.abs() <= MAX_MM) {
            return Err(bad(
                "opening_centre_x_mm",
                format!("is not a coordinate within {MAX_MM} mm"),
            ));
        }
        for (name, width) in [
            ("opening_width_mm", self.opening_width_mm),
            ("plug_width_mm", self.plug_width_mm),
        ] {
            if !(width.is_finite() && width > 0.0 && width <= MAX_MM) {
                return Err(bad(
                    name,
                    format!("is not a width above 0 and at most {MAX_MM} mm"),
                ));
            }
        }
        Ok(())
    }

    /// The file's bytes, in the Record's order and layout with a closing newline. A whole number
    /// is written as one (`10`, not `10.0`), so the Record's own file writes back as it reads.
    pub fn write(&self) -> Result<Vec<u8>, Error> {
        self.check()?;
        let text = |s: &str| serde_json::Value::String(s.to_owned()).to_string();
        // `f64`'s `Display` never uses an exponent and prints a whole number without a point, so
        // every finite value is a JSON number that reads back to the same `f64`.
        let out = format!(
            "{{\n  \"occurrence\": {},\n  \"frame\": {},\n  \"port\": {},\n  \
             \"opening_centre_x_mm\": {},\n  \"opening_width_mm\": {},\n  \"plug_width_mm\": {}\n}}\n",
            text(&self.occurrence),
            text(&self.frame),
            text(&self.port),
            plain(self.opening_centre_x_mm),
            plain(self.opening_width_mm),
            plain(self.plug_width_mm),
        );
        Ok(out.into_bytes())
    }
}

/// `-0` is written `0`: the same position, and no reader is asked to tell them apart.
fn plain(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else {
        value.to_string()
    }
}

/// The opening the bytes hold, checked whole.
pub fn read(bytes: &[u8]) -> Result<Opening, Error> {
    let opening: Opening = serde_json::from_slice(bytes)
        .map_err(|e| bad("the file", format!("is not an opening: {e}")))?;
    opening.check()?;
    Ok(opening)
}

fn bad(at: &str, why: String) -> Error {
    Error::Unsupported {
        what: PATH.to_owned(),
        reason: format!("{at} {why}"),
    }
}

/// The source family of `mechanical/opening.json`. Its claim (`/opening.json`, a whole file name)
/// is longer than the feature histories' (`.json`), so the registry hands this file to this family
/// alone, and a part named `dooropening` stays a feature history.
pub static FAMILY: Family = Family {
    id: "mechanical-opening",
    directory: "mechanical/",
    extensions: &["/opening.json"],
    role: Role::Source,
    operations: &["read", "set-opening"],
};

/// `mechanical/opening.json`, read through [`read`]: writable only when it reads whole, so a file
/// of another layout is preserved exactly and never half rewritten.
pub struct OpeningSource;

impl SourceHandler for OpeningSource {
    fn family(&self) -> &'static Family {
        &FAMILY
    }

    fn validate(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path != PATH {
            return Err(Error::Unsupported {
                what: path.to_owned(),
                reason: format!("the opening travels at {PATH} only"),
            });
        }
        read(bytes).map(|_| ())
    }

    fn resolve(
        &self,
        project: &ProjectId,
        bytes: &[u8],
        key: &ObjectKey,
    ) -> Result<Resolved, Error> {
        let ObjectKey::Source { .. } = key else {
            return Err(Error::Unsupported {
                what: key.kind().to_owned(),
                reason: "the opening resolves as the file itself only".to_owned(),
            });
        };
        read(bytes)?;
        Ok(Resolved {
            object: ObjectRef::new(
                project.clone(),
                Vec::new(),
                Discipline::Mechanical,
                key.clone(),
            )?,
            revision: None,
            kind: key.kind(),
            value: None,
            links: Vec::new(),
        })
    }

    fn support(&self, bytes: &[u8]) -> Support {
        match read(bytes) {
            Ok(_) => Support::Writable,
            Err(error) => Support::read_only(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::Registry;

    /// `mechanical/opening.json` exactly as the packaged example carries it (`05-assembly.lingua`).
    const RECORD: &str = "{\n  \"occurrence\": \"head-test\",\n  \"frame\": \"board-top\",\n  \
                          \"port\": \"sense\",\n  \"opening_centre_x_mm\": 10,\n  \
                          \"opening_width_mm\": 6,\n  \"plug_width_mm\": 5\n}\n";

    /// The Record's file reads as written and writes back byte for byte; a moved opening writes
    /// only its centre differently, and a fraction keeps its digits.
    #[test]
    fn the_records_opening_reads_and_writes_back_byte_for_byte() {
        let opening = read(RECORD.as_bytes()).expect("the Record's opening");
        assert_eq!(
            opening,
            Opening {
                occurrence: "head-test".to_owned(),
                frame: "board-top".to_owned(),
                port: "sense".to_owned(),
                opening_centre_x_mm: 10.0,
                opening_width_mm: 6.0,
                plug_width_mm: 5.0,
            }
        );
        assert_eq!(opening.write().expect("writes"), RECORD.as_bytes());
        let moved = Opening {
            opening_centre_x_mm: 11.0,
            ..opening.clone()
        };
        assert_eq!(
            String::from_utf8(moved.write().expect("writes")).expect("UTF-8"),
            RECORD.replace("\": 10,", "\": 11,")
        );
        let fraction = Opening {
            opening_centre_x_mm: -10.25,
            ..opening
        };
        let bytes = fraction.write().expect("writes");
        assert!(String::from_utf8(bytes.clone()).expect("UTF-8").contains("\": -10.25,"));
        assert_eq!(read(&bytes).expect("reads back"), fraction);
    }

    /// Another layout is refused, not half read: an unknown, a repeated or a missing key, an empty
    /// name, a width that is not above zero and a coordinate past ten metres.
    #[test]
    fn a_file_of_another_layout_is_refused() {
        let with = |from: &str, to: &str| {
            assert!(RECORD.contains(from), "{from}");
            RECORD.replace(from, to)
        };
        for bad in [
            with("\"plug_width_mm\": 5", "\"plug_width_mm\": 5,\n  \"mystery\": 1"),
            with("\"plug_width_mm\": 5", "\"plug_width_mm\": 5,\n  \"port\": \"other\""),
            with(",\n  \"plug_width_mm\": 5", ""),
            with("\"head-test\"", "\"\""),
            with("\"sense\"", "\" sense\""),
            with("\"plug_width_mm\": 5", "\"plug_width_mm\": 0"),
            with("\"opening_width_mm\": 6", "\"opening_width_mm\": -6"),
            with("\"opening_centre_x_mm\": 10", "\"opening_centre_x_mm\": 10001"),
            with("\"opening_centre_x_mm\": 10", "\"opening_centre_x_mm\": \"10\""),
            "[]".to_owned(),
        ] {
            assert!(
                matches!(read(bad.as_bytes()), Err(Error::Unsupported { .. })),
                "{bad}"
            );
            assert!(!OpeningSource.support(bad.as_bytes()).writable(), "{bad}");
        }
    }

    /// The registry hands `mechanical/opening.json` to this family and nothing else: a part whose
    /// name merely ends in `opening` stays a feature history.
    #[test]
    fn the_registry_hands_the_opening_to_its_own_family_alone() {
        let registry = Registry::standard();
        assert_eq!(registry.family_of(PATH), Some(FAMILY.id));
        assert_eq!(
            registry.family_of("mechanical/dooropening.json"),
            Some("mechanical-features")
        );
        assert_eq!(registry.family_of("mechanical/carrier.json"), Some("mechanical-features"));
        assert!(registry.validate(PATH, RECORD.as_bytes()).is_ok());
        assert!(registry.support(PATH, RECORD.as_bytes()).writable());
        assert!(
            OpeningSource
                .validate("mechanical/sub/opening.json", RECORD.as_bytes())
                .is_err()
        );
    }
}
