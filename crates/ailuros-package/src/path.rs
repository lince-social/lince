//! Member paths: relative, case-preserving UTF-8 with `/` between components.
//!
//! A path in a package is the name an unpacked working directory uses, so KiCad, Cargo and any
//! other tool can open the same file by the same name. That makes the path a security boundary: a
//! name that resolves outside the package root, or that two different names resolve to, would let
//! one member overwrite another on extraction. [`PackagePath::new`] therefore refuses absolute
//! names, drive prefixes, backslashes, leading and trailing separators, empty components, `.` and
//! `..` components and control characters.
//!
//! **Normalization.** Version 1 says to normalize to Unicode NFC, and that an unsupported encoding
//! must never lead to a silently rewritten file. Those two rules pull in opposite directions, so
//! this module splits the path by where the name came from:
//!
//! - [`PackagePath::new`] is the **writer's** door. A name the caller is creating is normalized to
//!   NFC with `unicode-normalization`, and the normalized spelling is what the manifest stores and
//!   what every later comparison uses. `café` typed decomposed (`e` + `U+0301`) and `café` typed
//!   precomposed therefore become one path, not two members racing for one filename.
//! - [`PackagePath::read`] is the **archive's** door. A name that already exists on disk or in a
//!   manifest is only *checked*: a name that is not already NFC is refused with
//!   [`Error::PathNotNormalized`] and never rewritten, because rewriting it would change which
//!   file the manifest names — exactly the silent rewrite version 1 forbids.
//!
//! An ASCII path passes through both doors byte for byte: NFC leaves ASCII alone.
//!
//! **Collision.** Two admitted paths still collide when they fold to one name on a
//! case-insensitive filesystem. [`case_fold`] is ASCII lowercasing — the fold every mainstream
//! filesystem applies to the ASCII range — and [`collides`] compares two distinct paths through
//! it. Both work on the normalized form, so two members that differ only in composition collide.

use crate::error::{Error, Result};
use serde::{Serialize, Serializer};
use std::fmt;
use unicode_normalization::{UnicodeNormalization, is_nfc};

/// A validated relative member path, always in Unicode NFC. Its ordering is byte order, which is
/// the order the reference manifests list `files` in.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackagePath(String);

impl PackagePath {
    /// Validate one path the caller is creating, normalizing it to Unicode NFC first.
    ///
    /// Use this for a name Lince itself is writing. For a name that arrives from an archive or a
    /// manifest, use [`PackagePath::read`], which refuses rather than rewrites.
    pub fn new(path: &str) -> Result<Self> {
        Self::admit(normalized(path))
    }

    /// Validate one path that came off disk or out of a manifest.
    ///
    /// Identical to [`PackagePath::new`] except that a name which is not already NFC is refused
    /// with [`Error::PathNotNormalized`] instead of being rewritten: the archive names a file by
    /// those exact bytes, and composing them would silently name a different file.
    pub fn read(path: &str) -> Result<Self> {
        if !is_nfc(path) {
            return Err(Error::PathNotNormalized(path.to_owned()));
        }
        Self::admit(path.to_owned())
    }

    /// Every rule this module documents, applied to an already-normalized name.
    fn admit(path: String) -> Result<Self> {
        if path.starts_with('/') || path.starts_with('\\') || drive_prefixed(&path) {
            return Err(Error::AbsolutePath(path));
        }
        if path.is_empty() || path.ends_with('/') {
            return Err(Error::PathEscape(path));
        }
        if path.chars().any(|c| c == '\\' || c.is_control()) {
            return Err(Error::PathEscape(path));
        }
        for component in path.split('/') {
            if component.is_empty() || component == "." || component == ".." {
                return Err(Error::PathEscape(path.clone()));
            }
        }
        Ok(Self(path))
    }

    /// The path in its normalized form, case preserved.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The components between separators, in order. Never empty.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

impl fmt::Display for PackagePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for PackagePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl TryFrom<&str> for PackagePath {
    type Error = Error;
    fn try_from(path: &str) -> Result<Self> {
        Self::new(path)
    }
}

/// The Unicode NFC spelling of `path`. An already-normalized name — every ASCII one included — is
/// returned unchanged, so the common case allocates nothing new to compose.
fn normalized(path: &str) -> String {
    if is_nfc(path) {
        path.to_owned()
    } else {
        path.nfc().collect()
    }
}

/// `C:` and friends: a single ASCII letter followed by a colon starts a drive-relative name.
fn drive_prefixed(path: &str) -> bool {
    let mut characters = path.chars();
    matches!(
        (characters.next(), characters.next()),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
    )
}

/// The name a case-insensitive filesystem would see.
///
/// **Unicode lowercase, not ASCII lowercase.** The file systems this guards against fold the
/// whole repertoire: `CAFÉ.csv` and `café.csv` are one file on APFS and on NTFS, so a package
/// carrying both would lose one of them on extraction without anything saying so. Folding only
/// ASCII would let that pair through.
///
/// The result is recomposed, because lowering can decompose: `İ` (U+0130) lowers to `i` followed
/// by a combining dot. Callers pass an already-normalized [`PackagePath`], and an ASCII name —
/// every path Lince itself writes — lowers in place and is already NFC, so the common case
/// allocates once and recomposes nothing.
///
/// It is lowercase rather than full case folding on purpose. Full folding maps `ß` to `ss`, and
/// these file systems do not: `ß.csv` and `SS.csv` are two files on both, so folding them
/// together here would refuse a package that extracts perfectly well. The rule to match is the
/// one the file system applies, not the strictest one Unicode defines.
pub fn case_fold(path: &str) -> String {
    let lowered = path.to_lowercase();
    if is_nfc(&lowered) {
        lowered
    } else {
        lowered.nfc().collect()
    }
}

/// Whether two distinct paths name one file after case folding.
pub fn collides(a: &PackagePath, b: &PackagePath) -> bool {
    a != b && case_fold(a.as_str()) == case_fold(b.as_str())
}
