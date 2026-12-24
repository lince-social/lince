use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    UnsupportedFormat,
    UnsupportedVersion(u64),
    MalformedManifest(String),
    DuplicateKey(String),
    DuplicatePath(String),
    PathEscape(String),
    PathNotNormalized(String),
    CaseCollision(String, String),
    AbsolutePath(String),
    Link(String),
    NotRegularFile(String),
    MissingMember(String),
    UndeclaredMember(String),
    DigestMismatch {
        path: String,
        declared: String,
        actual: String,
    },
    CorruptMember {
        path: String,
        detail: String,
    },
    EntryNotSource(String),
    MissingInput {
        path: String,
        input: String,
    },
    DerivedCycle(Vec<String>),
    RoleFields(String),
    LimitExceeded {
        limit: &'static str,
        at: String,
    },
    UnsupportedCompression(String),
    DestinationConflict {
        expected: String,
        found: String,
    },
    Indeterminate(String),
    DuplicateItem(String),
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
