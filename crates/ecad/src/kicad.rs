//! Versioned KiCad 10 codec. The KiCad project is the single editable source:
//! this module reads it, reports which edits each file supports, and writes only
//! supported changes while keeping every unknown construct and stable UUID.
//!
//! A second s-expression reader lives in [`sexpr`] rather than reusing the one in
//! `crate::library`: that one is `pub(crate)`, bounded at 1 MiB / 65536 tokens /
//! depth 32, and discards both byte spans and whether an atom was quoted. Byte-exact
//! no-op saves need exactly those two facts, so the codec carries its own reader with
//! 64 MiB / 1e6 node / depth 64 bounds, per-node spans and faithful quoting.
//!
//! Coordinates are integer nanometres in the frame of the file that holds them
//! (sheet millimetres and board millimetres are both 1 mm = 1_000_000 nm).
//! Angles are integer millidegrees, so a placement is free to sit at any angle:
//! this replaces the quarter-turn placement assumption of the schema 1 graph.
//!
//! One project is six kinds of file: `.kicad_pro` (JSON) in [`project`], the
//! `.kicad_sch` sheets in [`sheet`], the optional `.kicad_pcb` in [`board`], the
//! optional `.kicad_dru` custom rules in [`rules`], the `sym-lib-table` and
//! `fp-lib-table` in [`library_table`], and the `.kicad_sym` and `.kicad_mod`
//! libraries in [`symbol`] and [`footprint`]. [`component`] draws a new part into those
//! libraries. [`project::ProjectFile::companions`]
//! lists them by relative path and marks `.kicad_prl`, recovery files and caches
//! as excluded.
pub mod board;
pub mod circuit;
pub mod component;
pub mod edit;
pub mod finished;
pub mod footprint;
pub mod frame;
pub mod hierarchy;
pub mod layout;
pub mod library_table;
pub mod new_board;
pub mod pour;
pub mod project;
pub mod rules;
pub mod sexpr;
pub mod sheet;
pub mod tracks;
pub mod symbol;
pub mod update;

use crate::{MAX_COORD, Result};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};

/// Format versions this codec writes. A file may carry any version between
/// [`MIN_VERSION`] and its family constant; a newer file stays readable and
/// read-only (see [`edit::supported`]).
pub const SYMBOL_VERSION: u32 = 20251024;
/// Footprint and board format version written by this codec.
pub const FOOTPRINT_VERSION: u32 = 20260206;
/// Board format version written by this codec.
pub const BOARD_VERSION: u32 = 20260206;
/// Schematic format version written by this codec.
pub const SHEET_VERSION: u32 = 20260306;
/// Library table format version written by this codec.
pub const LIB_TABLE_VERSION: u32 = 7;
/// Oldest dated s-expression version this codec interprets as KiCad 8 or later.
pub const MIN_VERSION: u32 = 20230101;
/// Generator name stamped into files this codec authors.
pub const GENERATOR: &str = "lince";

/// Which side of the board a placement sits on. Mirrors [`crate::Side`] but is
/// decided by the `layer` field of a KiCad footprint, not by a pad layer set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    /// Front copper (`F.Cu`).
    Front,
    /// Back copper (`B.Cu`).
    Back,
}
impl Side {
    /// The copper layer name a placement on this side anchors to.
    pub fn layer(self) -> &'static str {
        match self {
            Self::Front => "F.Cu",
            Self::Back => "B.Cu",
        }
    }
    /// The side named by a KiCad footprint `layer` field.
    pub fn from_layer(layer: &str) -> Result<Self> {
        match layer {
            "F.Cu" => Ok(Self::Front),
            "B.Cu" => Ok(Self::Back),
            other => Err(format!(
                "footprint layer {other:?} is neither F.Cu nor B.Cu; placement side is undecidable"
            )),
        }
    }
}

/// Decode exact millimetre text into nanometres. Rejects anything that is not a
/// plain decimal with at most six fractional digits, so no value is silently
/// rounded. `where` names the construct for the error message.
pub fn mm_to_nm(text: &str, whence: &str) -> Result<i64> {
    let negative = text.starts_with('-');
    let unsigned = text
        .strip_prefix('-')
        .or_else(|| text.strip_prefix('+'))
        .unwrap_or(text);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || frac.len() > 6
        || !frac.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(format!(
            "{whence}: {text:?} is not exact millimetres to nanometre precision"
        ));
    }
    let scaled = frac
        .parse::<i64>()
        .unwrap_or(0)
        .checked_mul(10i64.pow(6 - frac.len() as u32))
        .ok_or_else(|| format!("{whence}: fractional overflow in {text:?}"))?;
    let value = whole
        .parse::<i64>()
        .ok()
        .and_then(|x| x.checked_mul(1_000_000))
        .and_then(|x| x.checked_add(scaled))
        .ok_or_else(|| format!("{whence}: dimension overflow in {text:?}"))?;
    if value > MAX_COORD {
        return Err(format!("{whence}: {text:?} leaves the bounded frame"));
    }
    Ok(if negative { -value } else { value })
}

/// Encode nanometres back into KiCad's shortest millimetre text: no trailing
/// zeros, no trailing point, `0` for zero. Round trips every value [`mm_to_nm`]
/// accepts.
pub fn nm_to_mm(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.unsigned_abs();
    let whole = magnitude / 1_000_000;
    let frac = magnitude % 1_000_000;
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{frac:06}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// Decode degree text into millidegrees, normalised into `[0, 360_000)`.
pub fn deg_to_mdeg(text: &str, whence: &str) -> Result<i32> {
    let negative = text.starts_with('-');
    let unsigned = text
        .strip_prefix('-')
        .or_else(|| text.strip_prefix('+'))
        .unwrap_or(text);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || frac.len() > 3
        || !frac.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(format!(
            "{whence}: {text:?} is not degrees to millidegree precision"
        ));
    }
    let scaled = frac
        .parse::<i64>()
        .unwrap_or(0)
        .checked_mul(10i64.pow(3 - frac.len() as u32))
        .ok_or_else(|| format!("{whence}: fractional overflow in {text:?}"))?;
    let raw = whole
        .parse::<i64>()
        .ok()
        .and_then(|x| x.checked_mul(1_000))
        .and_then(|x| x.checked_add(scaled))
        .ok_or_else(|| format!("{whence}: angle overflow in {text:?}"))?;
    let signed = if negative { -raw } else { raw };
    Ok(signed.rem_euclid(360_000) as i32)
}

/// Encode millidegrees back into KiCad's shortest degree text.
pub fn mdeg_to_deg(value: i32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.unsigned_abs();
    let whole = magnitude / 1_000;
    let frac = magnitude % 1_000;
    if frac == 0 {
        return format!("{sign}{whole}");
    }
    let digits = format!("{frac:03}");
    format!("{sign}{whole}.{}", digits.trim_end_matches('0'))
}

/// Rotate a local point by `mdeg` using KiCad's screen convention
/// (`x' = x cos + y sin`, `y' = y cos - x sin`, with Y increasing downwards).
/// Exact for quarter turns; other angles go through `f64` and round to the
/// nearest nanometre.
pub fn rotate(point: crate::Point, mdeg: i32) -> crate::Point {
    let [x, y] = point;
    match mdeg.rem_euclid(360_000) {
        0 => [x, y],
        90_000 => [y, -x],
        180_000 => [-x, -y],
        270_000 => [-y, x],
        other => {
            let radians = f64::from(other) / 1_000.0 * std::f64::consts::PI / 180.0;
            let (sin, cos) = radians.sin_cos();
            let fx = x as f64;
            let fy = y as f64;
            [
                (fx * cos + fy * sin).round() as i64,
                (fy * cos - fx * sin).round() as i64,
            ]
        }
    }
}

/// Source of fresh KiCad identities. A newly authored object gets a fresh UUID;
/// an object read from a file keeps the UUID it already had.
///
/// [`Identities::fresh`] mixes the wall clock with a process-wide counter, so two
/// runs never collide. [`Identities::seeded`] is deterministic, which is what the
/// tests use to make authored bytes reproducible.
#[derive(Clone, Debug)]
pub struct Identities {
    seed: [u8; 32],
    counter: u64,
}
static NEXT_SEED: AtomicU64 = AtomicU64::new(0);
impl Identities {
    /// Deterministic source: the same seed always yields the same sequence.
    pub fn seeded(seed: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"lince.kicad.identities\0");
        hasher.update(seed.as_bytes());
        Self {
            seed: hasher.finalize().into(),
            counter: 0,
        }
    }
    /// Unique source for real authoring.
    pub fn fresh() -> Self {
        let ticket = NEXT_SEED.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        Self::seeded(&format!("{nanos}.{ticket}"))
    }
    /// Next UUID, formatted as a version 4 variant 1 string.
    pub fn next(&mut self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(self.seed);
        hasher.update(self.counter.to_be_bytes());
        self.counter = self.counter.wrapping_add(1);
        let digest: [u8; 32] = hasher.finalize().into();
        let mut b = [0u8; 16];
        b.copy_from_slice(&digest[..16]);
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let hex =
            |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
        format!(
            "{}-{}-{}-{}-{}",
            hex(0..4),
            hex(4..6),
            hex(6..8),
            hex(8..10),
            hex(10..16)
        )
    }
}

/// True when `text` is a syntactically well-formed UUID as KiCad writes them.
pub fn is_uuid(text: &str) -> bool {
    let groups = [8usize, 4, 4, 4, 12];
    let mut parts = text.split('-');
    for want in groups {
        match parts.next() {
            Some(part) if part.len() == want && part.bytes().all(|c| c.is_ascii_hexdigit()) => {}
            _ => return false,
        }
    }
    parts.next().is_none()
}

/// Check a dated format version against this codec. A newer file is readable;
/// the caller must keep it read-only.
pub fn version_support(file: &str, construct: &str, version: u32, newest: u32) -> Result<bool> {
    if version < MIN_VERSION {
        return Err(format!(
            "{file}: {construct} version {version} predates the supported KiCad generation (>= {MIN_VERSION})"
        ));
    }
    Ok(version <= newest)
}
