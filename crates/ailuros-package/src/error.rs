//! Every way a version 1 package can be refused, each naming the member or field at fault.
//!
//! A reader that cannot say *which* member is wrong forces a builder to guess, so no variant here
//! is anonymous: a path, a field name, a declared digest or the two colliding names travel with the
//! rejection. Messages read lowercase-first and name the offender last, so a caller can prefix them
//! with its own context.

use std::fmt;

/// The result of every fallible operation in this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Why a package, manifest, path or destination was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The `format` field is not the literal `ailuros`.
    UnsupportedFormat,
    /// The container version is not 1. The number is kept so a caller can list members read-only.
    UnsupportedVersion(u64),
    /// The manifest bytes are not the JSON object version 1 describes.
    MalformedManifest(String),
    /// One JSON object repeats this key. The last value never silently wins.
    DuplicateKey(String),
    /// Two file entries, or two archive members, carry this same path.
    DuplicatePath(String),
    /// The path leaves the package root or carries an empty, dot or control component.
    PathEscape(String),
    /// A path read from an existing package is not already Unicode NFC. It is refused rather
    /// than composed: composing it would make the manifest name a different file than the
    /// archive holds. A path the writer creates is normalized instead, by `PackagePath::new`.
    PathNotNormalized(String),
    /// Two distinct paths fold to the same name. Holds both, in manifest order.
    CaseCollision(String, String),
    /// The path is absolute: a leading separator or a drive prefix.
    AbsolutePath(String),
    /// The member is a link. A package carries bytes, never a reference to bytes elsewhere.
    Link(String),
    /// The member is neither a regular file nor a link: a directory entry or a device node.
    NotRegularFile(String),
    /// A file entry that no payload member satisfies: the bytes are absent.
    MissingMember(String),
    /// A payload member that no file entry declares: the bytes are unaccounted for.
    UndeclaredMember(String),
    /// The member's bytes do not hash to the digest its file entry declares.
    DigestMismatch {
        /// The member whose bytes disagree.
        path: String,
        /// The digest the manifest declares.
        declared: String,
        /// The digest the streamed bytes produce.
        actual: String,
    },
    /// The container could not deliver this member's bytes intact: its own checksum disagrees,
    /// or the stream broke while the member was being read.
    CorruptMember {
        /// The member whose bytes could not be read.
        path: String,
        /// What the container reported.
        detail: String,
    },
    /// `entry` names a member whose role is not `source`.
    EntryNotSource(String),
    /// A `derived` entry names an input that no file entry declares.
    MissingInput {
        /// The derived member.
        path: String,
        /// The input it names.
        input: String,
    },
    /// The `derived` input edges close a cycle. Holds the cycle in visit order.
    DerivedCycle(Vec<String>),
    /// A file entry carries `inputs` or `producer` for a role that must not, or omits them for
    /// `derived`.
    RoleFields(String),
    /// A declared bound was reached. `limit` names the field in [`crate::Limits`].
    LimitExceeded {
        /// The bound that was reached, spelled as its field name.
        limit: &'static str,
        /// The member, path or document that reached it.
        at: String,
    },
    /// The archive member uses a compression method this reader does not admit.
    UnsupportedCompression(String),
    /// The destination does not hold what the caller stated it expected to replace.
    DestinationConflict {
        /// The identity the caller stated, or `absent`.
        expected: String,
        /// The identity actually found, or `absent`.
        found: String,
    },
    /// No complete snapshot could be identified after an interrupted write.
    Indeterminate(String),
    /// A dependency inventory repeats this item id.
    DuplicateItem(String),
    /// The underlying reader, writer or filesystem failed.
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat => f.write_str("format is not ailuros"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported container version {version}")
            }
            Self::MalformedManifest(detail) => write!(f, "malformed manifest: {detail}"),
            Self::DuplicateKey(key) => write!(f, "duplicate manifest field {key}"),
            Self::DuplicatePath(path) => write!(f, "duplicate path {path}"),
            Self::PathEscape(path) => write!(f, "escaping or unusable path {path}"),
            Self::PathNotNormalized(path) => write!(f, "path is not normalized {path}"),
            Self::CaseCollision(first, second) => {
                write!(f, "paths collide after case folding: {first} and {second}")
            }
            Self::AbsolutePath(path) => write!(f, "absolute path {path}"),
            Self::Link(path) => write!(f, "member is a link {path}"),
            Self::NotRegularFile(path) => write!(f, "member is not a regular file {path}"),
            Self::MissingMember(path) => write!(f, "missing member {path}"),
            Self::UndeclaredMember(path) => write!(f, "undeclared member {path}"),
            Self::DigestMismatch {
                path,
                declared,
                actual,
            } => write!(
                f,
                "digest mismatch for {path}: declared {declared}, read {actual}"
            ),
            Self::CorruptMember { path, detail } => {
                write!(f, "member {path} could not be read intact: {detail}")
            }
            Self::EntryNotSource(path) => write!(f, "entry is not a source {path}"),
            Self::MissingInput { path, input } => {
                write!(f, "derived member {path} names missing input {input}")
            }
            Self::DerivedCycle(cycle) => {
                write!(f, "cycle of derived inputs: {}", cycle.join(" -> "))
            }
            Self::RoleFields(path) => write!(f, "role fields do not match the role of {path}"),
            Self::LimitExceeded { limit, at } => write!(f, "limit {limit} exceeded at {at}"),
            Self::UnsupportedCompression(path) => {
                write!(f, "unsupported compression method for {path}")
            }
            Self::DestinationConflict { expected, found } => write!(
                f,
                "destination holds {found} but {expected} was expected"
            ),
            Self::Indeterminate(at) => write!(f, "no complete snapshot survives at {at}"),
            Self::DuplicateItem(id) => write!(f, "duplicate dependency item {id}"),
            Self::Io(detail) => write!(f, "io failure: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(error: zip::result::ZipError) -> Self {
        match error {
            zip::result::ZipError::CompressionMethodNotSupported(method) => {
                Self::UnsupportedCompression(format!("method {method}"))
            }
            other => Self::Io(other.to_string()),
        }
    }
}
