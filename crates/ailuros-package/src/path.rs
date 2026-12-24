use crate::error::{Error, Result};
use serde::{Serialize, Serializer};
use std::fmt;
use unicode_normalization::{UnicodeNormalization, is_nfc};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PackagePath(String);

impl PackagePath {
    pub fn new(path: &str) -> Result<Self> {
        Self::admit(normalized(path))
    }

    pub fn read(path: &str) -> Result<Self> {
        if !is_nfc(path) {
            return Err(Error::PathNotNormalized(path.to_owned()));
        }
        Self::admit(path.to_owned())
    }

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

    pub fn as_str(&self) -> &str {
        &self.0
    }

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

fn normalized(path: &str) -> String {
    if is_nfc(path) {
        path.to_owned()
    } else {
        path.nfc().collect()
    }
}

fn drive_prefixed(path: &str) -> bool {
    let mut characters = path.chars();
    matches!(
        (characters.next(), characters.next()),
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
    )
}

pub fn case_fold(path: &str) -> String {
    let lowered = path.to_lowercase();
    if is_nfc(&lowered) {
        lowered
    } else {
        lowered.nfc().collect()
    }
}

pub fn collides(a: &PackagePath, b: &PackagePath) -> bool {
    a != b && case_fold(a.as_str()) == case_fold(b.as_str())
}
