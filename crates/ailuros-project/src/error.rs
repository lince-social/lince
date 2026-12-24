use std::fmt;

use crate::dependencies::Blocked;
use crate::objects::ObjectRef;
use crate::session::Conflict;
use crate::{Generation, ProjectId};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Package(String),
    Unresolved(ObjectRef),
    StalePreview {
        expected: Generation,
        found: Generation,
        rebase: String,
    },
    Conflict(Conflict),
    Unsupported {
        what: String,
        reason: String,
    },
    Unavailable {
        capability: &'static str,
        reason: String,
    },
    Blocked(Vec<Blocked>),
    Refused(String),
    Io(String),
}

impl Error {
    pub fn wrong_project(expected: &ProjectId, found: &ProjectId) -> Error {
        Error::Refused(format!(
            "the destination holds project {found}, not {expected}"
        ))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Package(detail) => write!(f, "package: {detail}"),
            Error::Unresolved(object) => write!(f, "unresolved reference {object}"),
            Error::StalePreview {
                expected,
                found,
                rebase,
            } => write!(
                f,
                "preview from generation {found} cannot apply at {expected}: {rebase}"
            ),
            Error::Conflict(conflict) => write!(f, "conflict: {conflict}"),
            Error::Unsupported { what, reason } => write!(f, "unsupported {what}: {reason}"),
            Error::Unavailable { capability, reason } => {
                write!(f, "capability {capability} unavailable: {reason}")
            }
            Error::Blocked(blocked) => {
                f.write_str("blocked:")?;
                for one in blocked {
                    write!(f, " {one};")?;
                }
                Ok(())
            }
            Error::Refused(detail) => write!(f, "refused: {detail}"),
            Error::Io(detail) => write!(f, "io failure: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<lince_ailuros_package::Error> for Error {
    fn from(error: lince_ailuros_package::Error) -> Error {
        Error::Package(error.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Error {
        Error::Io(error.to_string())
    }
}

impl From<Conflict> for Error {
    fn from(conflict: Conflict) -> Error {
        Error::Conflict(conflict)
    }
}
