//! Exchanging a part's accepted solid (Ailuros 04, "Exchange accepted solids as STEP AP242 files
//! (`.step`) with precise boundary representation. Import a foreign solid as a versioned base
//! feature and allow new operations on it. Report missing or unsupported geometry. Reserve display
//! tessellations for visualization. Give 05 and 07 the geometry, frames, tolerances, volume and
//! centroid for the selected revision. For additive jobs derive a 3MF build with explicit units,
//! orientation, tessellation tolerance and the extensions the receiving slicer supports. Recheck
//! the sliced dimensions. Editing the original bore must invalidate both exports.").
//!
//! Everything here is kernel-free: the kernel's worker does the geometry under two methods, and
//! this module states what goes in and out of them and the text and arithmetic that need no
//! kernel, so each is checked here once.
//!
//! - **Import** ([`IMPORT_METHOD`]): a STEP file's text in, an [`ImportReport`] out. A file whose
//!   geometry is all readable gives an [`Imported`]: the solid's measures and every face, axis and
//!   edge a later feature may name, which the part's history keeps with the file's path and
//!   SHA-256 ([`super::history::History::imports`]). Anything else is reported, never imported:
//!   each unsupported surface or curve by its STEP entity name, and every missing reference, open
//!   shell or file with no solid ([`survey`]). Tessellated display geometry is no solid: beside a
//!   precise one it is ignored and said so; alone it is refused.
//! - **Export** ([`EXPORT_METHOD`]): the part's [`Program`] and its history revision
//!   ([`super::history::History::revision`]) in, an [`ExportAnswer`] out: every body measured,
//!   and on request the AP242 text and the 3MF build with its recheck.
//! - **AP242** ([`ap242`]): the kernel's precise boundary representation (planes, cylinders,
//!   circles and B-splines, never triangles) given the AP242 product context, the part's name and
//!   the revision it was made from. A tessellated entity in it is refused.
//! - **3MF** ([`model_xml`], [`Recheck`]): millimetres stated on the model, the chosen axis up as
//!   the build item's transform, the tessellation tolerance as metadata, and only the extensions
//!   the receiving slicer was said to support. The build is read back and its extent, volume and
//!   the areas of three slices compared with the precise solid.
//! - **The record** ([`Record`]): what 05 and 07 read for one revision of a part — its frames,
//!   axes, model precision, each body's volume, error bound, centroid and extent — with a stamp
//!   for each export. Any edit of the history changes its revision, so editing the bore leaves
//!   both stamps behind it ([`Record::freshness`]).
//!
//! Lengths are millimetres throughout.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::solid::{Axis, BodyMeasure, Frame, Program, Region, TOLERANCE_MM};

/// The worker method that reads a STEP file: input the file's bytes, parameters an
/// [`ImportRequest`]'s JSON, answer an [`ImportReport`]'s JSON.
pub const IMPORT_METHOD: &str = "cad.import/1";
/// The worker method that exports a part: input an [`ExportRequest`]'s JSON, answer an
/// [`ExportAnswer`]'s JSON.
pub const EXPORT_METHOD: &str = "cad.exchange/1";
/// The encoding of every message of both methods.
pub const SCHEMA: &str = "ailuros.exchange/1";
/// The encoding of a [`Record`].
pub const RECORD_SCHEMA: &str = "ailuros.solid-record/1";
/// The schema an export declares: ISO 10303-242, managed model based 3D engineering.
pub const AP242_SCHEMA: &str = "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }";
/// The folder imported solids are kept in, byte for byte.
pub const IMPORTS: &str = "mechanical/imports/";
/// The largest STEP file a part imports, bytes: half a solid program's bound, so the program
/// that carries it still reaches the worker.
pub const MAX_STEP_BYTES: usize = 8 * 1024 * 1024;
/// The most faces, axes or edges one import publishes.
pub const MAX_IMPORTED: usize = 4096;
/// The finest and coarsest tessellation tolerance a build takes, mm.
pub const BUILD_TOLERANCE_MM: [f64; 2] = [0.001, 1.];
/// The 3MF extensions a receiving slicer may be said to support. Lince writes the production
/// extension's identities when the slicer takes it; the others one solid never needs, so naming
/// them changes nothing in the file.
pub const EXTENSIONS: [&str; 6] = [
    "production",
    "materials",
    "slice",
    "beamlattice",
    "securecontent",
    "volumetric",
];
/// The 3MF core namespace.
pub const CORE_NAMESPACE: &str = "http://schemas.microsoft.com/3dmanufacturing/core/2015/02";
/// The 3MF production extension's namespace.
pub const PRODUCTION_NAMESPACE: &str =
    "http://schemas.microsoft.com/3dmanufacturing/production/2015/06";
/// The namespace of Lince's own build metadata.
pub const LINCE_NAMESPACE: &str = "https://lince.social/3mf/build/1";

/// The surfaces the released kernel's STEP reader builds a face on (brepkit-io 4.12.9,
/// `step::reader`); a complex record holding a B-spline surface is read too.
pub const READABLE_SURFACES: [&str; 10] = [
    "PLANE",
    "CYLINDRICAL_SURFACE",
    "CONICAL_SURFACE",
    "SPHERICAL_SURFACE",
    "TOROIDAL_SURFACE",
    "B_SPLINE_SURFACE_WITH_KNOTS",
    "B_SPLINE_SURFACE",
    "BOUNDED_SURFACE",
    "SURFACE_OF_LINEAR_EXTRUSION",
    "SURFACE_OF_REVOLUTION",
];
/// The edge curves the same reader builds; the three curves on surfaces are read through the 3D
/// curve they carry.
pub const READABLE_CURVES: [&str; 7] = [
    "LINE",
    "CIRCLE",
    "ELLIPSE",
    "B_SPLINE_CURVE_WITH_KNOTS",
    "SURFACE_CURVE",
    "SEAM_CURVE",
    "INTERSECTION_CURVE",
];

/// Whether `name` may name a part or an import: 1 to 64 lower-case letters, digits and dashes, not
/// starting with a dash, so its files can never leave `mechanical/`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The part named by its feature history's path, `mechanical/<name>.json`.
pub fn part_of(path: &str) -> Option<&str> {
    path.strip_prefix("mechanical/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .filter(|name| valid_name(name))
}

/// Where an imported solid named `name` is kept: `mechanical/imports/<name>.step`.
pub fn import_path(name: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!(
            "an import is named with lower-case letters, digits and dashes, not {name:?}"
        ));
    }
    Ok(format!("{IMPORTS}{name}.step"))
}

/// The import name of `mechanical/imports/<name>.step`.
pub fn import_name(path: &str) -> Option<&str> {
    path.strip_prefix(IMPORTS)
        .and_then(|rest| rest.strip_suffix(".step"))
        .filter(|name| valid_name(name))
}

/// The derived AP242 export of part `part`: `mechanical/<part>.step`.
pub fn step_path(part: &str) -> String {
    format!("mechanical/{part}.step")
}

/// The derived 3MF build of part `part`: `mechanical/<part>.3mf`.
pub fn build_path(part: &str) -> String {
    format!("mechanical/{part}.3mf")
}

/// The derived record 05 and 07 read for part `part`: `mechanical/<part>.solid.json`.
pub fn record_path(part: &str) -> String {
    format!("mechanical/{part}.solid.json")
}

/// Whether `path` is a part's derived record rather than a part.
pub fn is_record(path: &str) -> bool {
    path.starts_with("mechanical/") && path.ends_with(".solid.json")
}

/// Whether `text` is a lower-case hexadecimal SHA-256 or BLAKE3 digest.
pub fn is_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `bytes` as lower-case hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 15)]));
    }
    out
}

/// The bytes of hexadecimal `text`.
pub fn unhex(text: &str) -> Result<Vec<u8>, String> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err("the build is not hexadecimal".to_owned()),
    };
    let bytes = text.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err("the build's hexadecimal has an odd length".into());
    }
    bytes
        .chunks_exact(2)
        .map(|pair| Ok((digit(pair[0])? << 4) | digit(pair[1])?))
        .collect()
}

// ── Import ──────────────────────────────────────────────────────────────────────────────────

/// What an import names its file by: where it is kept and the SHA-256 of its bytes. The worker
/// echoes both into the [`Imported`] it answers, so the history records the version it read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    pub schema: String,
    pub file: String,
    pub sha256: String,
}

impl ImportRequest {
    pub fn new(file: &str, sha256: &str) -> Result<ImportRequest, String> {
        let request = ImportRequest {
            schema: SCHEMA.to_owned(),
            file: file.to_owned(),
            sha256: sha256.to_owned(),
        };
        request.check()?;
        Ok(request)
    }

    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    pub fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!("expected an import request {SCHEMA}, found {}", self.schema));
        }
        if import_name(&self.file).is_none() {
            return Err(format!(
                "{} is not an import: an import is {IMPORTS}<name>.step",
                self.file
            ));
        }
        if !is_digest(&self.sha256) {
            return Err("an import names its file's SHA-256 in lower-case hexadecimal".into());
        }
        Ok(())
    }
}

/// A planar face of an imported solid. Its frame's origin is where the part's origin falls on
/// the face's plane and its x axis the part's x axis laid on the plane (its y axis when x is
/// across it), so `drill NAME/face:fK 6 at x,y` reads x and y as the part reads them on a face
/// parallel to its base. The normal points out of the solid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedFace {
    /// `f1`, `f2`, … in the order of their points.
    pub tag: String,
    pub frame: Frame,
    /// A point inside the face, in the part's frame.
    pub point_mm: [f64; 3],
    pub area_mm2: f64,
    /// Its outline in the frame's coordinates, exact for lines and arcs; absent when its edges
    /// make no profile a later split could be watched against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<Region>,
}

/// A cylindrical face of an imported solid: published as a face and as an axis.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedCylinder {
    /// `c1`, `c2`, ….
    pub tag: String,
    pub origin_mm: [f64; 3],
    pub direction: [f64; 3],
    pub radius_mm: f64,
    /// A point on the face.
    pub point_mm: [f64; 3],
}

/// An edge of an imported solid, by a point halfway along it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedEdge {
    /// `e1`, `e2`, ….
    pub tag: String,
    pub point_mm: [f64; 3],
}

/// A foreign solid as a part keeps it: the file and its version, the kernel that read it, its
/// measures, and every face, axis and edge it publishes for later features.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Imported {
    /// `mechanical/imports/<name>.step`.
    pub file: String,
    /// The SHA-256 of the file's bytes: the version the part was built on.
    pub sha256: String,
    pub kernel: String,
    pub version: String,
    pub volume_mm3: f64,
    pub volume_error_mm3: f64,
    pub area_mm2: f64,
    pub centroid_mm: [f64; 3],
    pub extent_mm: [[f64; 2]; 3],
    pub faces: Vec<ImportedFace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cylinders: Vec<ImportedCylinder>,
    pub edges: Vec<ImportedEdge>,
}

impl Imported {
    /// Refuses a record that names no import file or version, holds a measure that is not
    /// finite, a tag out of its sequence, a frame that is not square or an outline that is not a
    /// closed profile.
    pub fn check(&self) -> Result<(), String> {
        if import_name(&self.file).is_none() || !is_digest(&self.sha256) {
            return Err(format!(
                "an imported solid names its file under {IMPORTS} and the file's SHA-256"
            ));
        }
        if self.kernel.trim().is_empty() || self.version.trim().is_empty() {
            return Err("an imported solid names the kernel that read it".into());
        }
        let finite = |v: &[f64]| v.iter().all(|x| x.is_finite());
        if !finite(&[self.volume_mm3, self.volume_error_mm3, self.area_mm2])
            || !finite(&self.centroid_mm)
            || !finite(self.extent_mm.as_flattened())
            || self.volume_mm3 <= 0.
            || self.area_mm2 <= 0.
            || self.volume_error_mm3 < 0.
        {
            return Err(format!("{}: the solid has no positive finite volume", self.file));
        }
        if self.faces.len() > MAX_IMPORTED
            || self.cylinders.len() > MAX_IMPORTED
            || self.edges.len() > MAX_IMPORTED
        {
            return Err(format!(
                "{}: an import publishes at most {MAX_IMPORTED} faces, axes and edges",
                self.file
            ));
        }
        for (k, f) in self.faces.iter().enumerate() {
            if f.tag != format!("f{}", k + 1) {
                return Err(format!("{}: face {} is tagged {}", self.file, k + 1, f.tag));
            }
            f.frame
                .check()
                .map_err(|e| format!("{} face {}: {e}", self.file, f.tag))?;
            if !finite(&f.point_mm) || !(f.area_mm2.is_finite() && f.area_mm2 > 0.) {
                return Err(format!("{} face {}: no finite point and area", self.file, f.tag));
            }
            if let Some(outline) = &f.outline {
                outline
                    .check()
                    .map_err(|e| format!("{} face {}: {e}", self.file, f.tag))?;
            }
        }
        for (k, c) in self.cylinders.iter().enumerate() {
            let unit = (c.direction.iter().map(|v| v * v).sum::<f64>() - 1.).abs() <= 1e-9;
            if c.tag != format!("c{}", k + 1)
                || !finite(&c.origin_mm)
                || !finite(&c.point_mm)
                || !unit
                || !(c.radius_mm.is_finite() && c.radius_mm > 0.)
            {
                return Err(format!(
                    "{}: cylinder {} needs its tag, a finite axis and a positive radius",
                    self.file,
                    k + 1
                ));
            }
        }
        for (k, e) in self.edges.iter().enumerate() {
            if e.tag != format!("e{}", k + 1) || !finite(&e.point_mm) {
                return Err(format!(
                    "{}: edge {} needs its tag and a finite point",
                    self.file,
                    k + 1
                ));
            }
        }
        Ok(())
    }

    /// The face tagged `tag`.
    pub fn face(&self, tag: &str) -> Option<&ImportedFace> {
        self.faces.iter().find(|f| f.tag == tag)
    }

    /// One line as a builder reads it.
    pub fn summary(&self) -> String {
        format!(
            "{} (version {}) read by {} {}: {} mm³ ± {} · centroid ({}, {}, {}) mm · {} planar \
             face(s), {} cylinder(s), {} edge(s)",
            self.file,
            &self.sha256[..12.min(self.sha256.len())],
            self.kernel,
            self.version,
            short(self.volume_mm3),
            short(self.volume_error_mm3),
            short(self.centroid_mm[0]),
            short(self.centroid_mm[1]),
            short(self.centroid_mm[2]),
            self.faces.len(),
            self.cylinders.len(),
            self.edges.len()
        )
    }

    /// Each planar face as `fK` with its outward normal and a point on it, so a builder can name
    /// the one to drill, shell or hold.
    pub fn faces_text(&self) -> String {
        self.faces
            .iter()
            .map(|f| {
                format!(
                    "{} normal ({}, {}, {}) through ({}, {}, {}) · {} mm²",
                    f.tag,
                    short(f.frame.normal[0]),
                    short(f.frame.normal[1]),
                    short(f.frame.normal[2]),
                    short(f.point_mm[0]),
                    short(f.point_mm[1]),
                    short(f.point_mm[2]),
                    short(f.area_mm2)
                )
            })
            .chain(self.cylinders.iter().map(|c| {
                format!(
                    "{} cylinder Ø{} about ({}, {}, {}) along ({}, {}, {})",
                    c.tag,
                    short(2. * c.radius_mm),
                    short(c.origin_mm[0]),
                    short(c.origin_mm[1]),
                    short(c.origin_mm[2]),
                    short(c.direction[0]),
                    short(c.direction[1]),
                    short(c.direction[2])
                )
            }))
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// What reading a STEP file found: the solid it imports, or every reason it imports none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportReport {
    pub schema: String,
    pub kernel: String,
    pub version: String,
    /// The schema the file declares, as written.
    pub file_schema: String,
    /// The precise solids it holds.
    pub solids: usize,
    /// Each entity the kernel cannot build, with how often it occurs: `OFFSET_SURFACE ×2`.
    pub unsupported: Vec<String>,
    /// Each piece of geometry the file lacks: a reference to no entity, an open shell, no solid,
    /// a solid that fails the kernel's topology check.
    pub missing: Vec<String>,
    /// What was read past without importing it: display tessellations beside a precise solid.
    pub ignored: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<Imported>,
}

impl ImportReport {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// Refuses a report that answers another request, imports a solid while naming unsupported
    /// or missing geometry, or names nothing while importing none.
    pub fn check(&self, request: &ImportRequest) -> Result<(), String> {
        if self.schema != SCHEMA || self.kernel.trim().is_empty() || self.version.trim().is_empty() {
            return Err("the import report names no schema, kernel or version".into());
        }
        let clean = self.unsupported.is_empty() && self.missing.is_empty();
        match &self.imported {
            Some(imported) => {
                if !clean {
                    return Err("the report imports a solid and names geometry it lacks".into());
                }
                if imported.file != request.file || imported.sha256 != request.sha256 {
                    return Err("the report imports another file than the one sent".into());
                }
                imported.check()
            }
            None if clean => Err("the report imports nothing and says not why".into()),
            None => Ok(()),
        }
    }

    /// The report as a builder reads it.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!(
            "{} solid(s) in a {} file",
            self.solids,
            if self.file_schema.is_empty() {
                "STEP"
            } else {
                &self.file_schema
            }
        )];
        if !self.unsupported.is_empty() {
            parts.push(format!("unsupported: {}", self.unsupported.join(", ")));
        }
        if !self.missing.is_empty() {
            parts.push(format!("missing: {}", self.missing.join(", ")));
        }
        if !self.ignored.is_empty() {
            parts.push(format!("ignored: {}", self.ignored.join(", ")));
        }
        match &self.imported {
            Some(imported) => parts.push(format!("imports {}", imported.summary())),
            None => parts.push("nothing imported".to_owned()),
        }
        parts.join(" · ")
    }
}

/// What a STEP file holds, read without building any geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Survey {
    pub file_schema: String,
    /// `MANIFOLD_SOLID_BREP` and `BREP_WITH_VOIDS` records: precise solids.
    pub solids: usize,
    /// `SHELL_BASED_SURFACE_MODEL` and `FACE_BASED_SURFACE_MODEL` records: shells that need not
    /// close.
    pub surface_models: usize,
    /// Each surface or curve the kernel's reader cannot build, with how often faces or edges use
    /// it ([`READABLE_SURFACES`], [`READABLE_CURVES`]).
    pub unsupported: BTreeMap<String, usize>,
    /// Display tessellations: `TESSELLATED_*`, `TRIANGULATED_*` and `COMPLEX_TRIANGULATED_*`.
    pub tessellated: BTreeMap<String, usize>,
    /// References to entities the file does not hold, with who names them.
    pub missing: Vec<String>,
}

/// One instance of a STEP exchange structure: its number, its entity name (empty for a complex
/// record) and the text after `=`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: u64,
    pub kind: String,
    pub text: String,
}

impl Entity {
    /// Every `#n` the record names, outside its strings, in order.
    pub fn refs(&self) -> Vec<u64> {
        refs(&self.text)
    }
}

/// Every `#n` in `text` outside its strings, in order.
fn refs(text: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut quoted = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\'' {
            quoted = !quoted;
        } else if c == b'#' && !quoted {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if let Ok(n) = text[start..end].parse::<u64>() {
                out.push(n);
            }
            i = end;
            continue;
        }
        i += 1;
    }
    out
}

/// The instances of a STEP file's DATA section, in file order. Statements are split at `;`
/// outside strings; one that is not `#n = …` is refused by its text.
pub fn entities(text: &str) -> Result<Vec<Entity>, String> {
    let start = text.find("DATA;").ok_or("the file has no DATA section")? + "DATA;".len();
    let mut out = Vec::new();
    let mut statement = String::new();
    let mut quoted = false;
    for c in text[start..].chars() {
        match c {
            '\'' => {
                quoted = !quoted;
                statement.push(c);
            }
            ';' if !quoted => {
                let s = statement.trim();
                if s == "ENDSEC" {
                    return Ok(out);
                }
                if !s.is_empty() {
                    out.push(entity(s)?);
                }
                statement.clear();
            }
            '\n' | '\r' if !quoted => statement.push(' '),
            _ => statement.push(c),
        }
    }
    Err("the DATA section has no ENDSEC".into())
}

fn entity(statement: &str) -> Result<Entity, String> {
    let bad = || {
        format!(
            "{:?} is no instance #n = …",
            statement.chars().take(60).collect::<String>()
        )
    };
    let (id, rest) = statement.split_once('=').ok_or_else(bad)?;
    let id = id
        .trim()
        .strip_prefix('#')
        .and_then(|n| n.trim().parse::<u64>().ok())
        .ok_or_else(bad)?;
    let rest = rest.trim();
    let open = rest.find('(').ok_or_else(bad)?;
    Ok(Entity {
        id,
        kind: rest[..open].trim().to_ascii_uppercase(),
        text: rest.to_owned(),
    })
}

/// The schema named in the header's `FILE_SCHEMA` record, or empty.
pub fn file_schema(text: &str) -> String {
    let header = text.find("DATA;").map_or(text, |end| &text[..end]);
    let Some(at) = header.find("FILE_SCHEMA") else {
        return String::new();
    };
    let record = &header[at..];
    let record = &record[..record.find(';').unwrap_or(record.len())];
    match (record.find('\''), record.rfind('\'')) {
        (Some(a), Some(b)) if b > a => record[a + 1..b].trim().to_owned(),
        _ => String::new(),
    }
}

/// What a STEP file holds, read as text: its solids and surface models, each face's surface and
/// each edge's curve the kernel cannot build, the display tessellations, and every reference to
/// an entity the file lacks.
pub fn survey(text: &str) -> Result<Survey, String> {
    let all = entities(text)?;
    let by_id: BTreeMap<u64, &Entity> = all.iter().map(|e| (e.id, e)).collect();
    let mut s = Survey {
        file_schema: file_schema(text),
        ..Survey::default()
    };
    let kind_of = |id: u64| by_id.get(&id).map(|e| e.kind.as_str());
    for e in &all {
        let k = e.kind.as_str();
        match k {
            "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" => s.solids += 1,
            "SHELL_BASED_SURFACE_MODEL" | "FACE_BASED_SURFACE_MODEL" => s.surface_models += 1,
            _ => {}
        }
        if k.starts_with("TESSELLATED_")
            || k.starts_with("TRIANGULATED_")
            || k.starts_with("COMPLEX_TRIANGULATED_")
        {
            *s.tessellated.entry(k.to_owned()).or_default() += 1;
        }
        for r in e.refs() {
            if !by_id.contains_key(&r) && s.missing.len() < 16 {
                s.missing.push(format!(
                    "#{r}, named by {} #{}",
                    if k.is_empty() { "a complex record" } else { k },
                    e.id
                ));
            }
        }
        // Each face's surface: its last reference, past its bounds.
        if (k == "ADVANCED_FACE" || k == "FACE_SURFACE")
            && let Some(&surface) = e.refs().last()
            && let Some(kind) = kind_of(surface)
            && !readable_surface(kind, by_id.get(&surface).map(|x| x.text.as_str()))
        {
            *s.unsupported.entry(kind.to_owned()).or_default() += 1;
        }
        // Each edge's curve: its third reference, after its two vertices; a curve on a surface
        // is read through the 3D curve it carries.
        if k == "EDGE_CURVE"
            && let Some(&curve) = e.refs().get(2)
            && let Some(kind) = kind_of(curve)
        {
            let (carried, id) =
                if ["SURFACE_CURVE", "SEAM_CURVE", "INTERSECTION_CURVE"].contains(&kind) {
                    match by_id.get(&curve).and_then(|c| c.refs().first().copied()) {
                        Some(inner) => (kind_of(inner).unwrap_or(kind), inner),
                        None => (kind, curve),
                    }
                } else {
                    (kind, curve)
                };
            let text = by_id.get(&id).map(|x| x.text.as_str());
            if !readable_curve(carried, text) {
                *s.unsupported.entry(carried.to_owned()).or_default() += 1;
            }
        }
    }
    Ok(s)
}

fn readable_surface(kind: &str, text: Option<&str>) -> bool {
    READABLE_SURFACES.contains(&kind)
        || (kind.is_empty() && text.is_some_and(|t| t.contains("B_SPLINE_SURFACE")))
}

fn readable_curve(kind: &str, text: Option<&str>) -> bool {
    READABLE_CURVES.contains(&kind)
        || (kind.is_empty() && text.is_some_and(|t| t.contains("B_SPLINE_CURVE")))
}

impl Survey {
    /// The report's unsupported list: each entity with its count.
    pub fn unsupported_list(&self) -> Vec<String> {
        self.unsupported
            .iter()
            .map(|(k, n)| format!("{k} ×{n}"))
            .collect()
    }

    /// The report's missing list, before the kernel reads anything: missing references, and a
    /// file with no precise solid (saying what it holds instead).
    pub fn missing_list(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .missing
            .iter()
            .map(|m| format!("the entity {m}"))
            .collect();
        if self.solids == 0 {
            let held = if !self.tessellated.is_empty() {
                format!(
                    "only display tessellation ({}), which is no precise boundary representation",
                    tessellation_list(&self.tessellated)
                )
            } else if self.surface_models > 0 {
                format!("{} surface model(s), whose shells need not close", self.surface_models)
            } else {
                "no shape".to_owned()
            };
            out.push(format!(
                "a closed solid (MANIFOLD_SOLID_BREP or BREP_WITH_VOIDS): the file holds {held}"
            ));
        }
        out
    }

    /// What is read past beside a precise solid.
    pub fn ignored_list(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.solids > 0 && !self.tessellated.is_empty() {
            out.push(format!(
                "display tessellation {} (reserved for visualization; the precise solid is read)",
                tessellation_list(&self.tessellated)
            ));
        }
        if self.solids > 0 && self.surface_models > 0 {
            out.push(format!("{} surface model(s) beside the solid", self.surface_models));
        }
        out
    }
}

fn tessellation_list(t: &BTreeMap<String, usize>) -> String {
    t.iter()
        .map(|(k, n)| format!("{k} ×{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

// ── AP242 ───────────────────────────────────────────────────────────────────────────────────

/// A STEP string: quotes doubled, a backslash doubled, anything outside printable ASCII as a
/// `\X2\` run (past U+FFFF as `?`).
pub fn step_string(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            c if (c as u32) <= 0xFFFF => out.push_str(&format!("\\X2\\{:04X}\\X0\\", c as u32)),
            _ => out.push('?'),
        }
    }
    out.push('\'');
    out
}

/// The product-structure records the kernel writes once each, which [`ap242`] restates.
const PRODUCT_RECORDS: [&str; 8] = [
    "APPLICATION_CONTEXT",
    "MECHANICAL_CONTEXT",
    "APPLICATION_PROTOCOL_DEFINITION",
    "PRODUCT",
    "PRODUCT_DEFINITION_FORMATION",
    "PRODUCT_DEFINITION_CONTEXT",
    "PRODUCT_DEFINITION",
    "ADVANCED_BREP_SHAPE_REPRESENTATION",
];

/// The kernel's STEP of a part's solids restated as AP242.
///
/// The boundary representation — every point, curve, surface, loop, face, shell and solid, and
/// the millimetre and radian units with the kernel's own uncertainty — is kept record for record
/// under its number. The product structure becomes AP242's: the managed model based 3D
/// engineering application context and protocol (2014), a `PRODUCT_CONTEXT` in place of AP203's
/// `MECHANICAL_CONTEXT`, the product named `part` and categorised as a part, its formation
/// identified by `revision`, and the part's own frame (an `AXIS2_PLACEMENT_3D` at its origin)
/// first among the representation's items. The header declares [`AP242_SCHEMA`] with no time
/// stamp, so the same solid and revision write the same bytes.
///
/// Refused when a product record is missing or repeated, when the representation names no
/// context or solid, or when the kernel wrote any tessellation: an exchange carries the precise
/// solid, and display tessellations stay for visualization.
pub fn ap242(
    kernel_step: &str,
    part: &str,
    revision: &str,
    producer: &str,
) -> Result<String, String> {
    if !valid_name(part) || !is_digest(revision) {
        return Err("an export names its part and the history revision it was made from".into());
    }
    let mut all = entities(kernel_step)?;
    for e in &all {
        if e.kind.contains("TESSELLATED") || e.kind.contains("TRIANGULATED") {
            return Err(format!(
                "the kernel wrote {} #{}: an exchange carries the precise solid, never a display \
                 tessellation",
                e.kind, e.id
            ));
        }
    }
    let mut at: BTreeMap<&str, usize> = BTreeMap::new();
    for kind in PRODUCT_RECORDS {
        let found: Vec<usize> = (0..all.len()).filter(|i| all[*i].kind == kind).collect();
        match found.as_slice() {
            [one] => {
                at.insert(kind, *one);
            }
            _ => {
                return Err(format!(
                    "the kernel's STEP holds {} {kind} record(s); the AP242 writer restates \
                     exactly one",
                    found.len()
                ));
            }
        }
    }
    let app = all[at["APPLICATION_CONTEXT"]].id;
    let product = all[at["PRODUCT"]].id;
    let mut next = all.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    let mut extra: Vec<Entity> = Vec::new();
    let mut add = |kind: &str, text: String| {
        let n = next;
        next += 1;
        extra.push(Entity {
            id: n,
            kind: kind.to_owned(),
            text,
        });
        n
    };
    // The part's own frame, the first item of its representation.
    let origin = add("CARTESIAN_POINT", "CARTESIAN_POINT('',(0.,0.,0.))".into());
    let z = add("DIRECTION", "DIRECTION('',(0.,0.,1.))".into());
    let x = add("DIRECTION", "DIRECTION('',(1.,0.,0.))".into());
    let frame = add(
        "AXIS2_PLACEMENT_3D",
        format!("AXIS2_PLACEMENT_3D('part frame',#{origin},#{z},#{x})"),
    );
    add(
        "PRODUCT_RELATED_PRODUCT_CATEGORY",
        format!("PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#{product}))"),
    );
    let name = step_string(part);
    for (kind, i) in &at {
        let e = &mut all[*i];
        let r = e.refs();
        let text = match *kind {
            "APPLICATION_CONTEXT" => {
                "APPLICATION_CONTEXT('managed model based 3d engineering')".to_owned()
            }
            "MECHANICAL_CONTEXT" => {
                e.kind = "PRODUCT_CONTEXT".into();
                format!("PRODUCT_CONTEXT('',#{app},'mechanical')")
            }
            "APPLICATION_PROTOCOL_DEFINITION" => format!(
                "APPLICATION_PROTOCOL_DEFINITION('international standard',\
                 'ap242_managed_model_based_3d_engineering',2014,#{app})"
            ),
            "PRODUCT" => {
                let context = r.first().ok_or("the PRODUCT names no context")?;
                format!("PRODUCT({name},{name},'',(#{context}))")
            }
            "PRODUCT_DEFINITION_FORMATION" => {
                let of = r.first().ok_or("the formation names no product")?;
                format!(
                    "PRODUCT_DEFINITION_FORMATION({},'feature history revision',#{of})",
                    step_string(revision)
                )
            }
            "ADVANCED_BREP_SHAPE_REPRESENTATION" => {
                let (context, items) = r.split_last().ok_or("the representation names nothing")?;
                if items.is_empty() {
                    return Err("the representation holds no solid".into());
                }
                let items: Vec<String> = std::iter::once(frame)
                    .chain(items.iter().copied())
                    .map(|i| format!("#{i}"))
                    .collect();
                format!(
                    "ADVANCED_BREP_SHAPE_REPRESENTATION({name},({}),#{context})",
                    items.join(",")
                )
            }
            _ => continue,
        };
        e.text = text;
    }
    let mut text = String::new();
    text.push_str("ISO-10303-21;\nHEADER;\n");
    text.push_str(&format!(
        "FILE_DESCRIPTION(({}),'2;1');\n",
        step_string(&format!(
            "Lince part {part}: precise boundary representation of feature history revision \
             {revision}"
        ))
    ));
    text.push_str(&format!(
        "FILE_NAME({},'',(''),(''),{},'Lince','');\n",
        step_string(&format!("{part}.step")),
        step_string(producer)
    ));
    text.push_str(&format!(
        "FILE_SCHEMA(({}));\nENDSEC;\nDATA;\n",
        step_string(AP242_SCHEMA)
    ));
    for e in all.iter().chain(&extra) {
        text.push_str(&format!("#{}={};\n", e.id, e.text));
    }
    text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(text)
}

/// The history revision an export written by [`ap242`] was made from: its product formation's
/// identifier.
pub fn revision_of(step: &str) -> Option<String> {
    let all = entities(step).ok()?;
    let formation = all
        .iter()
        .find(|e| e.kind == "PRODUCT_DEFINITION_FORMATION")?;
    let text = &formation.text;
    let a = text.find('\'')?;
    let b = text[a + 1..].find('\'')? + a + 1;
    let id = &text[a + 1..b];
    is_digest(id).then(|| id.to_owned())
}

/// How many faces stand on each kind of surface in a STEP file: what makes it precise.
pub fn surfaces(step: &str) -> Result<BTreeMap<String, usize>, String> {
    let all = entities(step)?;
    let by_id: BTreeMap<u64, &Entity> = all.iter().map(|e| (e.id, e)).collect();
    let mut out = BTreeMap::new();
    for e in all.iter().filter(|e| e.kind == "ADVANCED_FACE") {
        let kind = e
            .refs()
            .last()
            .and_then(|s| by_id.get(s))
            .map_or("?".to_owned(), |s| {
                if s.kind.is_empty() {
                    "B_SPLINE_SURFACE".to_owned()
                } else {
                    s.kind.clone()
                }
            });
        *out.entry(kind).or_insert(0) += 1;
    }
    Ok(out)
}

// ── 3MF ─────────────────────────────────────────────────────────────────────────────────────

/// Which of the part's axes points up on the build plate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    #[serde(rename = "+z")]
    PlusZ,
    #[serde(rename = "-z")]
    MinusZ,
    #[serde(rename = "+x")]
    PlusX,
    #[serde(rename = "-x")]
    MinusX,
    #[serde(rename = "+y")]
    PlusY,
    #[serde(rename = "-y")]
    MinusY,
}

impl Orientation {
    pub const ALL: [Orientation; 6] = [
        Orientation::PlusZ,
        Orientation::MinusZ,
        Orientation::PlusX,
        Orientation::MinusX,
        Orientation::PlusY,
        Orientation::MinusY,
    ];

    pub fn text(self) -> &'static str {
        match self {
            Orientation::PlusZ => "+z",
            Orientation::MinusZ => "-z",
            Orientation::PlusX => "+x",
            Orientation::MinusX => "-x",
            Orientation::PlusY => "+y",
            Orientation::MinusY => "-y",
        }
    }

    /// `+z up`, `-x`, `x` …: the part axis that points up.
    pub fn parse(text: &str) -> Result<Orientation, String> {
        let t = text.trim().trim_end_matches("up").trim().to_ascii_lowercase();
        let t = if t.len() == 1 { format!("+{t}") } else { t };
        Orientation::ALL
            .into_iter()
            .find(|o| o.text() == t)
            .ok_or_else(|| {
                format!(
                    "{:?} is no orientation: name the part axis that points up, +z, -z, +x, -x, \
                     +y or -y",
                    text.trim()
                )
            })
    }

    /// The rotation taking the part's frame to the build's, rows by build axis: the chosen axis
    /// becomes the build's +z. Each is a quarter or half turn, so an axis-aligned box stays one.
    pub fn rotation(self) -> [[f64; 3]; 3] {
        match self {
            Orientation::PlusZ => [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            Orientation::MinusZ => [[1., 0., 0.], [0., -1., 0.], [0., 0., -1.]],
            Orientation::PlusX => [[0., 0., -1.], [0., 1., 0.], [1., 0., 0.]],
            Orientation::MinusX => [[0., 0., 1.], [0., 1., 0.], [-1., 0., 0.]],
            Orientation::PlusY => [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]],
            Orientation::MinusY => [[1., 0., 0.], [0., 0., 1.], [0., -1., 0.]],
        }
    }
}

/// How an additive job wants its build.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildSettings {
    /// The largest distance a triangle may stand from the precise surface, mm.
    pub tolerance_mm: f64,
    pub orientation: Orientation,
    /// The 3MF extensions the receiving slicer supports, from [`EXTENSIONS`].
    pub extensions: Vec<String>,
}

impl BuildSettings {
    /// Settings as a builder types them: a tolerance (`0.01`, `0.01 mm`), an orientation
    /// ([`Orientation::parse`]) and the slicer's extensions separated by commas or spaces
    /// (`production, materials`; empty or `core` for none).
    pub fn parse(
        tolerance: &str,
        orientation: &str,
        extensions: &str,
    ) -> Result<BuildSettings, String> {
        let t = tolerance.trim();
        let t = t.strip_suffix("mm").unwrap_or(t).trim();
        let tolerance_mm: f64 = t
            .parse()
            .map_err(|_| format!("{tolerance:?} is no tessellation tolerance in mm"))?;
        let mut names: Vec<String> = Vec::new();
        for word in extensions
            .split(|c: char| c == ',' || c.is_whitespace())
            .map(str::trim)
            .filter(|w| !w.is_empty())
        {
            let word = word.to_ascii_lowercase();
            if word == "core" || names.contains(&word) {
                continue;
            }
            names.push(word);
        }
        let settings = BuildSettings {
            tolerance_mm,
            orientation: Orientation::parse(orientation)?,
            extensions: names,
        };
        settings.check()?;
        Ok(settings)
    }

    pub fn check(&self) -> Result<(), String> {
        let [fine, coarse] = BUILD_TOLERANCE_MM;
        if !(self.tolerance_mm.is_finite() && (fine..=coarse).contains(&self.tolerance_mm)) {
            return Err(format!(
                "the tessellation tolerance is from {fine} to {coarse} mm, not {}",
                self.tolerance_mm
            ));
        }
        for e in &self.extensions {
            if !EXTENSIONS.contains(&e.as_str()) {
                return Err(format!(
                    "{e:?} is no 3MF extension Lince knows: name those of {} the slicer supports",
                    EXTENSIONS.join(", ")
                ));
            }
        }
        Ok(())
    }

    /// The extensions the file uses: those of the slicer's that one solid needs.
    pub fn used(&self) -> Vec<String> {
        self.extensions
            .iter()
            .filter(|e| e.as_str() == "production")
            .cloned()
            .collect()
    }

    /// The settings as a builder reads them.
    pub fn summary(&self) -> String {
        format!(
            "millimetres · {} up · tessellation tolerance {} mm · slicer extensions {} · used {}",
            self.orientation.text(),
            short(self.tolerance_mm),
            if self.extensions.is_empty() {
                "core only".to_owned()
            } else {
                self.extensions.join(", ")
            },
            if self.used().is_empty() {
                "core only".to_owned()
            } else {
                format!("core, {}", self.used().join(", "))
            }
        )
    }
}

/// A 3MF build transform: the twelve numbers of its `transform` attribute, rows `m0`…`m3`, so a
/// point `p` goes to `p · [m0; m1; m2] + m3`.
pub type Transform = [[f64; 3]; 4];

/// The build transform for `orientation` of a solid whose part-frame extent is `extent`: turned
/// so the chosen axis points up, then moved so it stands on the plate (z from 0) centred on the
/// plate's origin.
pub fn placement(orientation: Orientation, extent: [[f64; 2]; 3]) -> Transform {
    let r = orientation.rotation();
    let turned = turn_extent(&r, extent);
    let shift = [
        -(turned[0][0] + turned[0][1]) / 2.,
        -(turned[1][0] + turned[1][1]) / 2.,
        -turned[2][0],
    ];
    // m_ij = r[j][i]: row i of the 3MF matrix is what part axis i contributes to each build axis.
    [
        [r[0][0], r[1][0], r[2][0]],
        [r[0][1], r[1][1], r[2][1]],
        [r[0][2], r[1][2], r[2][2]],
        shift,
    ]
}

/// The extent of a box `extent` turned by the signed permutation `r`.
fn turn_extent(r: &[[f64; 3]; 3], extent: [[f64; 2]; 3]) -> [[f64; 2]; 3] {
    let mut out = [[0.; 2]; 3];
    for (j, row) in r.iter().enumerate() {
        let (mut lo, mut hi) = (0., 0.);
        for (i, &c) in row.iter().enumerate() {
            if c > 0.5 {
                lo += extent[i][0];
                hi += extent[i][1];
            } else if c < -0.5 {
                lo -= extent[i][1];
                hi -= extent[i][0];
            }
        }
        out[j] = [lo, hi];
    }
    out
}

/// The extent of the box `extent` once `t` places it: exact, since `t` turns by quarter turns.
pub fn placed_extent(t: &Transform, extent: [[f64; 2]; 3]) -> [[f64; 2]; 3] {
    let corners: Vec<[f64; 3]> = (0..8)
        .map(|k| {
            [
                extent[0][k & 1],
                extent[1][(k >> 1) & 1],
                extent[2][(k >> 2) & 1],
            ]
        })
        .map(|c| apply(t, c))
        .collect();
    mesh_extent(&corners)
}

/// `p` placed by `t`.
pub fn apply(t: &Transform, p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|j| p[0] * t[0][j] + p[1] * t[1][j] + p[2] * t[2][j] + t[3][j])
}

/// The point of the part's frame that `t` places at `p`: `t` is a turn and a shift.
pub fn unapply(t: &Transform, p: [f64; 3]) -> [f64; 3] {
    let d = [p[0] - t[3][0], p[1] - t[3][1], p[2] - t[3][2]];
    unturn(t, d)
}

/// The direction of the part's frame that `t` turns to `d`.
pub fn unturn(t: &Transform, d: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| t[i][0] * d[0] + t[i][1] * d[1] + t[i][2] * d[2])
}

/// A triangle mesh: one body tessellated.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub name: String,
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// A 3MF number: up to the nanometre, no exponent, no negative zero.
fn number3(v: f64) -> String {
    let r = (v * 1e9).round() / 1e9;
    let r = if r == 0. { 0. } else { r };
    let text = format!("{r:.9}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

fn xml_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A deterministic RFC 4122 identifier for `what` of the build of `revision`.
fn uuid(revision: &str, what: &str) -> String {
    let h = blake3::hash(format!("{revision}/{what}").as_bytes());
    let mut b: [u8; 16] = [0; 16];
    b.copy_from_slice(&h.as_bytes()[..16]);
    b[6] = (b[6] & 0x0f) | 0x50;
    b[8] = (b[8] & 0x3f) | 0x80;
    let x = hex(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &x[..8],
        &x[8..12],
        &x[12..16],
        &x[16..20],
        &x[20..]
    )
}

/// The `3D/3dmodel.model` part of a build: millimetres stated on the model, each mesh one object
/// placed by `transform` as a build item, the tolerance, orientation, part and revision as Lince
/// metadata, and the production extension's identities only when the slicer supports it.
pub fn model_xml(
    part: &str,
    revision: &str,
    settings: &BuildSettings,
    transform: &Transform,
    meshes: &[Mesh],
) -> String {
    let production = settings.used().iter().any(|e| e == "production");
    let mut x = String::new();
    x.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    x.push_str(&format!(
        "<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"{CORE_NAMESPACE}\" \
         xmlns:lince=\"{LINCE_NAMESPACE}\""
    ));
    if production {
        x.push_str(&format!(" xmlns:p=\"{PRODUCTION_NAMESPACE}\""));
    }
    x.push_str(">\n");
    let meta = |x: &mut String, name: &str, value: &str| {
        x.push_str(&format!(
            " <metadata name=\"{name}\">{}</metadata>\n",
            xml_text(value)
        ));
    };
    meta(&mut x, "Title", part);
    meta(&mut x, "Application", "Lince");
    meta(&mut x, "lince:Revision", revision);
    meta(
        &mut x,
        "lince:TessellationTolerance",
        &format!("{} mm", number3(settings.tolerance_mm)),
    );
    meta(
        &mut x,
        "lince:Orientation",
        &format!("{} up", settings.orientation.text()),
    );
    meta(
        &mut x,
        "lince:SlicerExtensions",
        &if settings.extensions.is_empty() {
            "core".to_owned()
        } else {
            settings.extensions.join(",")
        },
    );
    x.push_str(" <resources>\n");
    for (k, mesh) in meshes.iter().enumerate() {
        x.push_str(&format!(
            "  <object id=\"{}\" type=\"model\" name=\"{}\"",
            k + 1,
            xml_text(&mesh.name)
        ));
        if production {
            x.push_str(&format!(
                " p:UUID=\"{}\"",
                uuid(revision, &format!("object {}", k + 1))
            ));
        }
        x.push_str(">\n   <mesh>\n    <vertices>\n");
        for v in &mesh.vertices {
            x.push_str(&format!(
                "     <vertex x=\"{}\" y=\"{}\" z=\"{}\"/>\n",
                number3(v[0]),
                number3(v[1]),
                number3(v[2])
            ));
        }
        x.push_str("    </vertices>\n    <triangles>\n");
        for t in &mesh.triangles {
            x.push_str(&format!(
                "     <triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>\n",
                t[0], t[1], t[2]
            ));
        }
        x.push_str("    </triangles>\n   </mesh>\n  </object>\n");
    }
    x.push_str(" </resources>\n <build");
    if production {
        x.push_str(&format!(" p:UUID=\"{}\"", uuid(revision, "build")));
    }
    x.push_str(">\n");
    let m = transform
        .iter()
        .flatten()
        .map(|v| number3(*v))
        .collect::<Vec<_>>()
        .join(" ");
    for k in 0..meshes.len() {
        x.push_str(&format!("  <item objectid=\"{}\" transform=\"{m}\"", k + 1));
        if production {
            x.push_str(&format!(
                " p:UUID=\"{}\"",
                uuid(revision, &format!("item {}", k + 1))
            ));
        }
        x.push_str("/>\n");
    }
    x.push_str(" </build>\n</model>\n");
    x
}

/// The `[Content_Types].xml` part of a 3MF package.
pub const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types \
     xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n <Default \
     Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n \
     <Default Extension=\"model\" \
     ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\n</Types>\n";
/// The `_rels/.rels` part of a 3MF package.
pub const RELATIONSHIPS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships \
     xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n <Relationship \
     Target=\"/3D/3dmodel.model\" Id=\"rel0\" \
     Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\n</Relationships>\n";

/// What a build's model states besides its meshes, read back from its text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelFacts {
    pub unit: String,
    /// Each build item's object and transform, in order.
    pub items: Vec<(u32, Transform)>,
    /// Each `metadata` element by name.
    pub metadata: BTreeMap<String, String>,
    /// The namespaces the model element declares, by prefix (`""` for the default).
    pub namespaces: BTreeMap<String, String>,
}

/// The value of attribute `name` in the start tag `tag`.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(at) = rest.find(name) {
        let before = rest[..at].chars().last();
        let after = &rest[at + name.len()..];
        let after_trim = after.trim_start();
        if before.is_some_and(char::is_whitespace) && after_trim.starts_with('=') {
            let value = after_trim[1..].trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let end = value[1..].find(quote)?;
                return Some(value[1..1 + end].to_owned());
            }
        }
        rest = after;
    }
    None
}

/// Every start tag named `name` in `xml`, as text.
fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let tail = &rest[at..];
        let next = tail[open.len()..].chars().next();
        let end = tail.find('>').map_or(tail.len(), |e| e + 1);
        if next.is_some_and(|c| c.is_whitespace() || c == '>' || c == '/') {
            out.push(&tail[..end]);
        }
        rest = &tail[end..];
    }
    out
}

/// The unit, build items, metadata and namespaces of a build's model text. A transform that is
/// not twelve numbers is refused.
pub fn model_facts(xml: &str) -> Result<ModelFacts, String> {
    let model = tags(xml, "model")
        .into_iter()
        .next()
        .ok_or("the build's model has no model element")?;
    let mut facts = ModelFacts {
        unit: attribute(model, "unit").unwrap_or_else(|| "millimeter".to_owned()),
        ..ModelFacts::default()
    };
    if let Some(ns) = attribute(model, "xmlns") {
        facts.namespaces.insert(String::new(), ns);
    }
    for prefix in ["p", "lince", "m", "s", "b"] {
        if let Some(ns) = attribute(model, &format!("xmlns:{prefix}")) {
            facts.namespaces.insert(prefix.to_owned(), ns);
        }
    }
    for item in tags(xml, "item") {
        let object = attribute(item, "objectid")
            .and_then(|o| o.parse::<u32>().ok())
            .ok_or("a build item names no object")?;
        let t = match attribute(item, "transform") {
            None => [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.], [0., 0., 0.]],
            Some(text) => {
                let v: Vec<f64> = text
                    .split_whitespace()
                    .map(str::parse::<f64>)
                    .collect::<Result<_, _>>()
                    .map_err(|_| format!("the transform {text:?} is not numbers"))?;
                if v.len() != 12 || v.iter().any(|x| !x.is_finite()) {
                    return Err(format!("the transform {text:?} is not twelve numbers"));
                }
                [
                    [v[0], v[1], v[2]],
                    [v[3], v[4], v[5]],
                    [v[6], v[7], v[8]],
                    [v[9], v[10], v[11]],
                ]
            }
        };
        facts.items.push((object, t));
    }
    let mut rest = xml;
    while let Some(at) = rest.find("<metadata") {
        let tail = &rest[at..];
        let Some(close) = tail.find('>') else { break };
        let tag = &tail[..=close];
        let body = &tail[close + 1..];
        let end = body.find("</metadata>").unwrap_or(0);
        if let Some(name) = attribute(tag, "name") {
            let value = body[..end]
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&amp;", "&");
            facts.metadata.insert(name, value);
        }
        rest = &body[end..];
    }
    Ok(facts)
}

/// The volume a closed triangle mesh encloses, by the signed tetrahedra on the origin.
pub fn mesh_volume(vertices: &[[f64; 3]], triangles: &[[u32; 3]]) -> f64 {
    triangles
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| vertices.get(i as usize).copied());
            Some(dot(a?, cross(b?, c?)))
        })
        .sum::<f64>()
        / 6.
}

/// The box holding `vertices`, `[[x0, x1], [y0, y1], [z0, z1]]`.
pub fn mesh_extent(vertices: &[[f64; 3]]) -> [[f64; 2]; 3] {
    let mut e = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for v in vertices {
        for k in 0..3 {
            e[k][0] = e[k][0].min(v[k]);
            e[k][1] = e[k][1].max(v[k]);
        }
    }
    e
}

/// The area and outline length of a closed mesh cut by the plane z = `z`.
///
/// Each triangle crossing the plane gives one segment, run so the material lies on its left
/// (along `ẑ × n`, `n` the triangle's outward normal); Green's theorem over those segments is the
/// enclosed area, holes subtracted, without joining them into loops. A vertex on the plane counts
/// as above it, so no crossing is counted twice.
pub fn mesh_section(vertices: &[[f64; 3]], triangles: &[[u32; 3]], z: f64) -> (f64, f64) {
    let (mut area, mut length) = (0., 0.);
    for t in triangles {
        let [Some(a), Some(b), Some(c)] = t.map(|i| vertices.get(i as usize).copied()) else {
            continue;
        };
        let n = cross(sub(b, a), sub(c, a));
        let corners = [a, b, c];
        let mut cut: Vec<[f64; 2]> = Vec::with_capacity(2);
        for k in 0..3 {
            let (p, q) = (corners[k], corners[(k + 1) % 3]);
            if (p[2] >= z) != (q[2] >= z) {
                let s = (z - p[2]) / (q[2] - p[2]);
                cut.push([p[0] + s * (q[0] - p[0]), p[1] + s * (q[1] - p[1])]);
            }
        }
        let [p, q] = match cut.as_slice() {
            [p, q] => [*p, *q],
            _ => continue,
        };
        // Along ẑ × n = (−n_y, n_x).
        let along = [-n[1], n[0]];
        let (p, q) = if (q[0] - p[0]) * along[0] + (q[1] - p[1]) * along[1] >= 0. {
            (p, q)
        } else {
            (q, p)
        };
        area += (p[0] * q[1] - q[0] * p[1]) / 2.;
        length += (q[0] - p[0]).hypot(q[1] - p[1]);
    }
    (area, length)
}

/// One slice of a build compared with the precise solid.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// Its height above the plate, mm.
    pub z_mm: f64,
    /// The area of the build's mesh cut there.
    pub mesh_area_mm2: f64,
    /// The area of the precise solid cut there.
    pub exact_area_mm2: f64,
    /// The most the two may differ: the cut's outline length × the tessellation tolerance.
    pub bound_mm2: f64,
}

/// What a build read back measures, and what the precise solid measures placed the same way.
#[derive(Clone, Debug, PartialEq)]
pub struct Measured {
    /// The unit the model states.
    pub unit: String,
    pub extent_mm: [[f64; 2]; 3],
    pub expected_extent_mm: [[f64; 2]; 3],
    pub volume_mm3: f64,
    pub expected_volume_mm3: f64,
    /// The precise solid's area × the tolerance plus the kernel's own volume error.
    pub volume_bound_mm3: f64,
    pub layers: Vec<Layer>,
}

/// A build read back and compared with the precise solid it was tessellated from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recheck {
    /// The unit the model states.
    pub unit: String,
    /// The build's extent on the plate, read back, and the precise solid's placed the same way.
    pub extent_mm: [[f64; 2]; 3],
    pub expected_extent_mm: [[f64; 2]; 3],
    /// The read-back mesh's volume, the precise solid's, and their allowed difference.
    pub volume_mm3: f64,
    pub expected_volume_mm3: f64,
    pub volume_bound_mm3: f64,
    /// Three slices, at a quarter, half and three quarters of the build's height.
    pub layers: Vec<Layer>,
    /// Every comparison outside its bound, said in words; empty when the build is faithful.
    pub failures: Vec<String>,
}

impl Recheck {
    /// Compares a read-back build with the precise solid: the unit is millimetres, the extent
    /// within the tolerance and the model precision, the volume and each slice within their
    /// bounds.
    pub fn compare(m: Measured, tolerance_mm: f64) -> Recheck {
        let mut failures = Vec::new();
        if m.unit != "millimeter" {
            failures.push(format!("the model states {:?}, not millimeter", m.unit));
        }
        let slack = tolerance_mm + TOLERANCE_MM;
        for (k, axis) in ["x", "y", "z"].iter().enumerate() {
            for (s, side) in ["low", "high"].iter().enumerate() {
                let d = (m.extent_mm[k][s] - m.expected_extent_mm[k][s]).abs();
                if !(d <= slack) {
                    failures.push(format!(
                        "the build's {side} {axis} is {} mm, the solid's {} mm: {} mm apart, \
                         above {} mm",
                        short(m.extent_mm[k][s]),
                        short(m.expected_extent_mm[k][s]),
                        short(d),
                        short(slack)
                    ));
                }
            }
        }
        let dv = (m.volume_mm3 - m.expected_volume_mm3).abs();
        if !(dv <= m.volume_bound_mm3) {
            failures.push(format!(
                "the build holds {} mm³, the solid {} mm³: {} mm³ apart, above {} mm³",
                short(m.volume_mm3),
                short(m.expected_volume_mm3),
                short(dv),
                short(m.volume_bound_mm3)
            ));
        }
        for l in &m.layers {
            let d = (l.mesh_area_mm2 - l.exact_area_mm2).abs();
            if !(d <= l.bound_mm2) || l.exact_area_mm2 <= 0. {
                failures.push(format!(
                    "the slice at z = {} mm is {} mm² in the build and {} mm² in the solid: {} \
                     mm² apart, above {} mm²",
                    short(l.z_mm),
                    short(l.mesh_area_mm2),
                    short(l.exact_area_mm2),
                    short(d),
                    short(l.bound_mm2)
                ));
            }
        }
        if m.layers.len() != 3 {
            failures.push(format!("{} slices were compared, not 3", m.layers.len()));
        }
        Recheck {
            unit: m.unit,
            extent_mm: m.extent_mm,
            expected_extent_mm: m.expected_extent_mm,
            volume_mm3: m.volume_mm3,
            expected_volume_mm3: m.expected_volume_mm3,
            volume_bound_mm3: m.volume_bound_mm3,
            layers: m.layers,
            failures,
        }
    }

    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    /// The recheck as a builder reads it.
    pub fn summary(&self) -> String {
        let e = self.extent_mm;
        let mut text = format!(
            "{} × {} × {} mm on the plate · {} mm³ (solid {} ± {}) · slices {}",
            short(e[0][1] - e[0][0]),
            short(e[1][1] - e[1][0]),
            short(e[2][1] - e[2][0]),
            short(self.volume_mm3),
            short(self.expected_volume_mm3),
            short(self.volume_bound_mm3),
            self.layers
                .iter()
                .map(|l| format!(
                    "z {}: {}/{} mm²",
                    short(l.z_mm),
                    short(l.mesh_area_mm2),
                    short(l.exact_area_mm2)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if self.passed() {
            text.push_str(" · recheck passed");
        } else {
            text.push_str(&format!(" · recheck FAILED: {}", self.failures.join("; ")));
        }
        text
    }
}

/// The three slice heights of a build `height_mm` tall: a quarter, half and three quarters up,
/// moved a hair off any round number so no slice runs along a flat face.
pub fn layer_heights(height_mm: f64) -> [f64; 3] {
    [0.2513, 0.5013, 0.7513].map(|f| height_mm * f)
}

// ── Export ──────────────────────────────────────────────────────────────────────────────────

/// A part to export: its program, the revision of the history it was lowered from, and what to
/// write.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub schema: String,
    pub part: String,
    pub revision: String,
    pub program: Program,
    /// Write the AP242 text.
    pub step: bool,
    /// Write a 3MF build so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildSettings>,
}

impl ExportRequest {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// A request read and checked.
    pub fn from_json(bytes: &[u8]) -> Result<ExportRequest, String> {
        let r: ExportRequest =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable export request: {e}"))?;
        r.check()?;
        Ok(r)
    }

    /// Refuses a request for another schema, a malformed part name or revision, an empty or
    /// malformed program, an import whose text is not attached, or bad build settings.
    pub fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!(
                "expected an export request {SCHEMA}, found {}",
                self.schema
            ));
        }
        if !valid_name(&self.part) || !is_digest(&self.revision) {
            return Err(
                "an export names its part and the history revision it was made from".into(),
            );
        }
        self.program.check()?;
        self.program.attached()?;
        if self.program.steps.is_empty() {
            return Err("the part has no solid to export".into());
        }
        if !self.step && self.build.is_none() {
            return Err("an export writes STEP, a 3MF build or both".into());
        }
        if let Some(b) = &self.build {
            b.check()?;
        }
        Ok(())
    }
}

/// The AP242 export of a part, with what reading it back found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepExport {
    pub text: String,
    /// How many faces stand on each kind of surface: precise surfaces, never triangles.
    pub surfaces: BTreeMap<String, usize>,
    /// Each solid the kernel read back from `text`, keyed by its order in the file.
    pub readback: Vec<BodyMeasure>,
}

/// The 3MF build of a part, as bytes in hexadecimal, with its settings and recheck.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildExport {
    pub hex: String,
    pub settings: BuildSettings,
    /// The extensions the file uses.
    pub extensions: Vec<String>,
    pub transform: Transform,
    pub triangles: usize,
    pub recheck: Recheck,
}

/// A kernel's answer to an [`ExportRequest`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExportAnswer {
    pub schema: String,
    pub kernel: String,
    pub version: String,
    pub part: String,
    pub revision: String,
    /// The precision the kernel keeps its model to, mm: never a manufacturing tolerance.
    pub model_precision_mm: f64,
    pub bodies: Vec<BodyMeasure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<StepExport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildExport>,
}

impl ExportAnswer {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_default()
    }

    /// An answer read and checked against its request.
    pub fn from_json(bytes: &[u8], request: &ExportRequest) -> Result<ExportAnswer, String> {
        let a: ExportAnswer =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable export: {e}"))?;
        a.check(request)?;
        Ok(a)
    }

    /// Refuses an answer for another part or revision, one that leaves out a live body, writes
    /// what was not asked or leaves out what was, an export that is not AP242 of this revision
    /// or carries no solid, or a build whose bytes are not hexadecimal.
    pub fn check(&self, request: &ExportRequest) -> Result<(), String> {
        if self.schema != SCHEMA || self.kernel.trim().is_empty() || self.version.trim().is_empty() {
            return Err("the export names no schema, kernel or version".into());
        }
        if self.part != request.part || self.revision != request.revision {
            return Err("the export answers another part or revision".into());
        }
        if !(self.model_precision_mm.is_finite() && self.model_precision_mm > 0.) {
            return Err("the export states no model precision".into());
        }
        let live = request.program.live_bodies()?;
        let measured: std::collections::BTreeSet<&String> =
            self.bodies.iter().map(|b| &b.body).collect();
        if measured.len() != self.bodies.len()
            || measured.len() != live.len()
            || !live.iter().all(|b| measured.contains(b))
        {
            return Err("the export does not measure every body the part leaves".into());
        }
        match (&self.step, request.step) {
            (Some(step), true) => {
                if file_schema(&step.text) != AP242_SCHEMA {
                    return Err("the export does not declare AP242".into());
                }
                if revision_of(&step.text).as_deref() != Some(request.revision.as_str()) {
                    return Err("the export is not stamped with the requested revision".into());
                }
                if step.readback.is_empty() {
                    return Err("the export was not read back".into());
                }
            }
            (None, false) => {}
            _ => return Err("the export writes STEP when not asked, or not when asked".into()),
        }
        match (&self.build, &request.build) {
            (Some(b), Some(settings)) => {
                if b.settings != *settings {
                    return Err("the build answers other settings".into());
                }
                unhex(&b.hex)?;
            }
            (None, None) => {}
            _ => return Err("the export builds 3MF when not asked, or not when asked".into()),
        }
        Ok(())
    }

    /// The precise solid's total volume and its kernel error bound.
    pub fn volume_mm3(&self) -> (f64, f64) {
        (
            self.bodies.iter().map(|b| b.volume_mm3).sum(),
            self.bodies.iter().map(|b| b.volume_error_mm3).sum(),
        )
    }

    /// Whether the STEP read back holds the same volume as the solid it was written from, within
    /// both measures' error bounds and 04's 0.01 mm³; `None` when no STEP was written.
    pub fn step_faithful(&self) -> Option<Result<(), String>> {
        let step = self.step.as_ref()?;
        let (v, e) = self.volume_mm3();
        let back: f64 = step.readback.iter().map(|b| b.volume_mm3).sum();
        let back_e: f64 = step.readback.iter().map(|b| b.volume_error_mm3).sum();
        let bound = e + back_e + 0.01;
        Some(if (back - v).abs() <= bound && step.readback.len() == self.bodies.len() {
            Ok(())
        } else {
            Err(format!(
                "the STEP reads back {} solid(s) of {} mm³ where the part has {} of {} mm³ (bound \
                 {} mm³)",
                step.readback.len(),
                short(back),
                self.bodies.len(),
                short(v),
                short(bound)
            ))
        })
    }
}

// ── The record ──────────────────────────────────────────────────────────────────────────────

/// One export of the record: where it is, the revision it was made from and the SHA-256 of its
/// bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub path: String,
    pub revision: String,
    pub sha256: String,
}

/// The build of the record: its stamp, its settings and its recheck.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildStamp {
    pub stamp: Stamp,
    pub settings: BuildSettings,
    pub extensions: Vec<String>,
    pub transform: Transform,
    pub recheck: Recheck,
}

/// What 05 and 07 read of one revision of a part: the frames and axes it publishes, where its
/// frame stands in the assembly, the precision of its model, each body's volume, error bound,
/// area, centroid and extent from the kernel, and the exports made of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub schema: String,
    pub part: String,
    /// The history revision these measures are of.
    pub revision: String,
    pub kernel: String,
    pub version: String,
    /// The kernel's model precision, mm (a program's coordinate limit is [`TOLERANCE_MM`]);
    /// manufacturing tolerances are a build's own.
    pub model_precision_mm: f64,
    /// The part frame's origin in the assembly frame, from its held datum.
    pub offset_mm: [f64; 3],
    /// Every plane the part publishes, by reference (`3/face:top`), in the part's frame.
    pub frames: BTreeMap<String, Frame>,
    /// Every axis it publishes, by reference.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub axes: BTreeMap<String, Axis>,
    pub bodies: Vec<BodyMeasure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Stamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<BuildStamp>,
}

/// Whether an export still stands for the part.
#[derive(Clone, Debug, PartialEq)]
pub enum Freshness {
    /// Made from the current revision, and its bytes are the ones stamped.
    Current,
    /// Made from an earlier revision: an edit since invalidated it.
    Stale { made: String, now: String },
    /// Its bytes are not the ones stamped, or it is gone from the project.
    Altered { path: String },
    /// Never made.
    Missing,
}

impl std::fmt::Display for Freshness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Freshness::Current => write!(f, "current"),
            Freshness::Stale { made, now } => write!(
                f,
                "stale: made from revision {}, the part is now {}",
                &made[..12.min(made.len())],
                &now[..12.min(now.len())]
            ),
            Freshness::Altered { path } => {
                write!(f, "invalid: {path} is not the file that was exported")
            }
            Freshness::Missing => write!(f, "not exported"),
        }
    }
}

impl Record {
    pub fn to_json(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    pub fn from_json(bytes: &[u8]) -> Result<Record, String> {
        let r: Record =
            serde_json::from_slice(bytes).map_err(|e| format!("unreadable solid record: {e}"))?;
        if r.schema != RECORD_SCHEMA || !valid_name(&r.part) || !is_digest(&r.revision) {
            return Err(format!("not a solid record {RECORD_SCHEMA} of a named part"));
        }
        if r.bodies.is_empty()
            || r.bodies
                .iter()
                .any(|b| !(b.volume_mm3.is_finite() && b.volume_mm3 > 0.))
        {
            return Err("a solid record measures at least one body with a positive volume".into());
        }
        Ok(r)
    }

    /// This record when it measures `revision`, the one a consumer selected; refused by name
    /// when an edit since made it stale.
    pub fn at(&self, revision: &str) -> Result<&Record, String> {
        if self.revision == revision {
            Ok(self)
        } else {
            Err(format!(
                "{} measures revision {} but the part is now {}: export it again",
                record_path(&self.part),
                &self.revision[..12.min(self.revision.len())],
                &revision[..12.min(revision.len())]
            ))
        }
    }

    /// Whether `stamp` stands for revision `now` with the bytes `sha256` now in the project.
    fn fresh(stamp: Option<&Stamp>, now: &str, sha256: Option<&str>) -> Freshness {
        let Some(s) = stamp else {
            return Freshness::Missing;
        };
        if sha256 != Some(s.sha256.as_str()) {
            return Freshness::Altered {
                path: s.path.clone(),
            };
        }
        if s.revision != now {
            return Freshness::Stale {
                made: s.revision.clone(),
                now: now.to_owned(),
            };
        }
        Freshness::Current
    }

    /// The STEP export's and the build's standing for revision `now`, given the SHA-256 of each
    /// file the project holds now.
    pub fn freshness(
        &self,
        now: &str,
        step_sha256: Option<&str>,
        build_sha256: Option<&str>,
    ) -> (Freshness, Freshness) {
        (
            Record::fresh(self.step.as_ref(), now, step_sha256),
            Record::fresh(self.build.as_ref().map(|b| &b.stamp), now, build_sha256),
        )
    }

    /// The total volume and the volume-weighted centroid of its bodies.
    pub fn mass(&self) -> (f64, [f64; 3]) {
        let v: f64 = self.bodies.iter().map(|b| b.volume_mm3).sum();
        let c = std::array::from_fn(|k| {
            self.bodies
                .iter()
                .map(|b| b.volume_mm3 * b.centroid_mm[k])
                .sum::<f64>()
                / v
        });
        (v, c)
    }

    /// The box holding every body, in the part's frame.
    pub fn extent(&self) -> [[f64; 2]; 3] {
        let mut e = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
        for b in &self.bodies {
            for k in 0..3 {
                e[k][0] = e[k][0].min(b.extent_mm[k][0]);
                e[k][1] = e[k][1].max(b.extent_mm[k][1]);
            }
        }
        e
    }

    /// One line as a builder reads it.
    pub fn summary(&self) -> String {
        let (v, c) = self.mass();
        let error: f64 = self.bodies.iter().map(|b| b.volume_error_mm3).sum();
        format!(
            "revision {} · {} {} · {} body(ies) · {} mm³ ± {} · centroid ({}, {}, {}) mm in the \
             part frame, ({}, {}, {}) mm in the assembly · {} frame(s), {} axis(es) · model \
             precision {} mm",
            &self.revision[..12.min(self.revision.len())],
            self.kernel,
            self.version,
            self.bodies.len(),
            short(v),
            short(error),
            short(c[0]),
            short(c[1]),
            short(c[2]),
            short(c[0] + self.offset_mm[0]),
            short(c[1] + self.offset_mm[1]),
            short(c[2] + self.offset_mm[2]),
            self.frames.len(),
            self.axes.len(),
            short(self.model_precision_mm)
        )
    }
}

/// A number as a status line shows it: to the micrometre or the cubic micrometre.
pub fn short(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    let r = if r == 0. { 0. } else { r };
    format!("{r}")
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The STEP brepkit 4.12.9 writes for one solid, cut to its product records and one face:
    /// the shape the AP242 writer restates.
    const KERNEL_STEP: &str = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('brepkit STEP export', \
        'face bounds per ISO 10303-42', 'cone semi-angles per ISO 10303-42'), '2;1');\n\
        FILE_NAME('output.stp', '2024-01-01T00:00:00', (''), (''), 'brepkit', 'brepkit', '');\n\
        FILE_SCHEMA(('CONFIG_CONTROL_DESIGN'));\nENDSEC;\nDATA;\n\
        #1 = ( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );\n\
        #2 = ( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );\n\
        #3 = ( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() );\n\
        #4 = UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07), #1, 'distance_accuracy_value', 'confusion accuracy');\n\
        #5 = ( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#4)) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3)) REPRESENTATION_CONTEXT('Context3D','3D Context with UNIT and UNCERTAINTY') );\n\
        #6 = APPLICATION_CONTEXT('configuration controlled 3D design of mechanical parts and assemblies');\n\
        #7 = MECHANICAL_CONTEXT('', #6, 'mechanical');\n\
        #8 = APPLICATION_PROTOCOL_DEFINITION('international standard', 'config_control_design', 1994, #6);\n\
        #9 = PRODUCT('brepkit_solid', 'brepkit_solid', '', (#7));\n\
        #10 = PRODUCT_DEFINITION_FORMATION('', '', #9);\n\
        #11 = PRODUCT_DEFINITION_CONTEXT('part definition', #6, 'design');\n\
        #12 = PRODUCT_DEFINITION('design', '', #10, #11);\n\
        #13 = CARTESIAN_POINT('', (0.000000000000000E0, 0.000000000000000E0, 5.000000000000000E0));\n\
        #14 = DIRECTION('', (0.000000000000000E0, 0.000000000000000E0, 1.000000000000000E0));\n\
        #15 = DIRECTION('', (1.000000000000000E0, 0.000000000000000E0, 0.000000000000000E0));\n\
        #16 = AXIS2_PLACEMENT_3D('', #13, #14, #15);\n\
        #17 = CYLINDRICAL_SURFACE('', #16, 5.000000000000000E0);\n\
        #18 = ADVANCED_FACE('', (), #17, .T.);\n\
        #19 = CLOSED_SHELL('', (#18));\n\
        #20 = MANIFOLD_SOLID_BREP('', #19);\n\
        #21 = ADVANCED_BREP_SHAPE_REPRESENTATION('brepkit export', (#20), #5);\n\
        #22 = PRODUCT_DEFINITION_SHAPE('','',#12);\n\
        #23 = SHAPE_DEFINITION_REPRESENTATION(#22, #21);\n\
        ENDSEC;\nEND-ISO-10303-21;\n";

    const REVISION: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// The product structure becomes AP242's, the B-rep stays record for record, and the export
    /// names its revision; the kernel's legacy marker is gone so a reader reads ISO bounds.
    #[test]
    fn the_kernels_step_is_restated_as_ap242_of_its_revision() {
        let text = ap242(KERNEL_STEP, "carrier", REVISION, "Lince brepkit 4.12.9").expect("AP242");
        assert_eq!(file_schema(&text), AP242_SCHEMA);
        assert_eq!(revision_of(&text).as_deref(), Some(REVISION));
        assert!(!text.contains("brepkit STEP export"));
        assert!(!text.contains("MECHANICAL_CONTEXT") && !text.contains("config_control_design"));
        assert!(text.contains("#7=PRODUCT_CONTEXT('',#6,'mechanical');"));
        assert!(text.contains("'ap242_managed_model_based_3d_engineering',2014,#6"));
        assert!(text.contains("#9=PRODUCT('carrier','carrier','',(#7));"));
        // The cylinder, its placement and the solid keep their numbers and text.
        assert!(text.contains("#17=CYLINDRICAL_SURFACE('', #16, 5.000000000000000E0);"));
        // The part frame is the representation's first item, then the solid.
        assert!(text.contains("#21=ADVANCED_BREP_SHAPE_REPRESENTATION('carrier',(#27,#20),#5);"));
        assert!(text.contains("#27=AXIS2_PLACEMENT_3D('part frame',#24,#25,#26);"));
        assert!(text.contains("#28=PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#9));"));
        assert_eq!(
            surfaces(&text).expect("surfaces"),
            BTreeMap::from([("CYLINDRICAL_SURFACE".to_owned(), 1)])
        );
        // It surveys as one solid on readable surfaces.
        let s = survey(&text).expect("a survey");
        assert_eq!((s.solids, s.unsupported.len(), s.missing.len()), (1, 0, 0));
        // A kernel STEP with a tessellation or two products is refused.
        let tessellated = KERNEL_STEP.replace(
            "#23 = SHAPE",
            "#30 = TRIANGULATED_FACE('',#5,0,(),$,(),());\n#23 = SHAPE",
        );
        assert!(
            ap242(&tessellated, "carrier", REVISION, "x")
                .unwrap_err()
                .contains("tessellation")
        );
        let twice = KERNEL_STEP.replace(
            "#23 = SHAPE",
            "#31 = PRODUCT('a','a','',(#7));\n#23 = SHAPE",
        );
        assert!(
            ap242(&twice, "carrier", REVISION, "x")
                .unwrap_err()
                .contains("2 PRODUCT")
        );
    }

    /// Unsupported surfaces and curves are named with their counts, a dangling reference and a
    /// file of display tessellation alone are missing geometry, and beside a solid a tessellation
    /// is only ignored.
    #[test]
    fn a_survey_names_unsupported_and_missing_geometry() {
        let offset = KERNEL_STEP
            .replace(
                "#17 = CYLINDRICAL_SURFACE('', #16, 5.000000000000000E0);",
                "#17 = OFFSET_SURFACE('', #16, 1.0, .F.);",
            )
            .replace(
                "#19 = CLOSED_SHELL('', (#18));",
                "#19 = CLOSED_SHELL('', (#18, #40));\n#40 = ADVANCED_FACE('', (), #41, .T.);\n\
                 #41 = OFFSET_SURFACE('', #16, 2.0, .F.);\n\
                 #42 = EDGE_CURVE('', #13, #13, #43, .T.);\n#43 = POLYLINE('', (#13, #13));",
            );
        let s = survey(&offset).expect("a survey");
        assert_eq!(s.unsupported.get("OFFSET_SURFACE"), Some(&2));
        assert_eq!(s.unsupported.get("POLYLINE"), Some(&1));
        assert_eq!(s.unsupported_list(), vec!["OFFSET_SURFACE ×2", "POLYLINE ×1"]);
        let dangling = KERNEL_STEP.replace(
            "#19 = CLOSED_SHELL('', (#18));",
            "#19 = CLOSED_SHELL('', (#18, #99));",
        );
        let s = survey(&dangling).expect("a survey");
        assert_eq!(s.missing, vec!["#99, named by CLOSED_SHELL #19".to_owned()]);
        let mesh_only = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n\
            #1=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));\n\
            #2=TRIANGULATED_FACE('',#1,0,(),$,(1,2,3),((1,2,3)));\n\
            #3=TESSELLATED_SHELL('',(#2),$);\nENDSEC;\nEND-ISO-10303-21;\n";
        let s = survey(mesh_only).expect("a survey");
        assert_eq!(s.solids, 0);
        assert!(s.missing_list()[0].contains(
            "only display tessellation (TESSELLATED_SHELL ×1, TRIANGULATED_FACE ×1)"
        ));
        let beside = KERNEL_STEP.replace(
            "#23 = SHAPE",
            "#30 = TRIANGULATED_FACE('',#1,0,(),$,(),());\n#23 = SHAPE",
        );
        let s = survey(&beside).expect("a survey");
        assert!(s.missing_list().is_empty());
        assert!(s.ignored_list()[0].contains("reserved for visualization"));
    }

    /// A unit cube's mesh by hand: 1 mm³, its slice at half height 1 mm² with a 4 mm outline,
    /// and an 80 × 40 × 8 plate with +x up stands 8 × 40 × 80 on the plate from z = 0.
    #[test]
    fn mesh_measures_and_build_placement_match_a_cube_by_hand() {
        let v = vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [1., 1., 1.],
            [0., 1., 1.],
        ];
        // Outward, counter-clockwise seen from outside.
        let t: Vec<[u32; 3]> = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        assert!((mesh_volume(&v, &t) - 1.).abs() < 1e-12);
        let (area, length) = mesh_section(&v, &t, 0.5);
        assert!((area - 1.).abs() < 1e-12 && (length - 4.).abs() < 1e-12);
        let extent = [[-40., 40.], [-20., 20.], [0., 8.]];
        let p = placement(Orientation::PlusX, extent);
        assert_eq!(placed_extent(&p, extent), [[-4., 4.], [-20., 20.], [0., 80.]]);
        assert_eq!(unapply(&p, apply(&p, [3., -7., 2.])), [3., -7., 2.]);
        assert_eq!(unturn(&p, [0., 0., 1.]), [1., 0., 0.]);
        let down = placement(Orientation::MinusZ, extent);
        assert_eq!(placed_extent(&down, extent), [[-40., 40.], [-20., 20.], [0., 8.]]);
        assert_eq!(apply(&down, [0., 0., 8.]), [0., 0., 0.]);
    }

    /// The model states millimetres, the tolerance, orientation and revision, uses the
    /// production extension only when the slicer takes it, and reads back as written.
    #[test]
    fn a_build_model_states_its_units_orientation_tolerance_and_extensions() {
        let core = BuildSettings::parse("0.01 mm", "+z up", "").expect("settings");
        let mesh = Mesh {
            name: "body 2".into(),
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            triangles: vec![[0, 1, 2]],
        };
        let t = placement(core.orientation, [[0., 1.], [0., 1.], [0., 0.]]);
        let xml = model_xml("carrier", REVISION, &core, &t, std::slice::from_ref(&mesh));
        let facts = model_facts(&xml).expect("facts");
        assert_eq!(facts.unit, "millimeter");
        assert_eq!(facts.items, vec![(1, t)]);
        assert_eq!(facts.metadata["lince:TessellationTolerance"], "0.01 mm");
        assert_eq!(facts.metadata["lince:Orientation"], "+z up");
        assert_eq!(facts.metadata["lince:Revision"], REVISION);
        assert!(!facts.namespaces.contains_key("p") && !xml.contains("p:UUID"));
        let production =
            BuildSettings::parse("0.05", "-y", "production, materials").expect("settings");
        assert_eq!(production.used(), vec!["production".to_owned()]);
        let xml = model_xml("carrier", REVISION, &production, &t, &[mesh]);
        let facts = model_facts(&xml).expect("facts");
        assert_eq!(facts.namespaces["p"], PRODUCTION_NAMESPACE);
        assert_eq!(xml.matches("p:UUID=").count(), 3);
        assert!(
            BuildSettings::parse("0.01", "+z", "colour")
                .unwrap_err()
                .contains("no 3MF extension")
        );
        assert!(BuildSettings::parse("5", "+z", "").unwrap_err().contains("tolerance"));
        assert!(Orientation::parse("sideways").is_err());
    }
}
