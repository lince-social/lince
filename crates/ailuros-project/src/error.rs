//! Why a project command was refused, with the offending object named in every variant.
//!
//! A command that fails without naming what failed forces a builder to guess, and the four
//! outcomes a check can have ([`crate::check::Status`]) are only meaningful if the errors beneath
//! them stay distinct too. So the variants here keep apart:
//!
//! - a *container* fault, which belongs to `lince-ailuros-package` ([`Error::Package`]);
//! - a *reference* that no longer resolves at the viewed revision ([`Error::Unresolved`]);
//! - a *preview* built against fields that have since moved ([`Error::StalePreview`]), which also
//!   carries how to rebase it;
//! - a *conflict* with another writer or with the destination ([`Error::Conflict`]);
//! - an operation the editors genuinely cannot express ([`Error::Unsupported`]);
//! - a capability no provider offers here and now ([`Error::Unavailable`]), which is a missing
//!   tool, not a failure;
//! - an adoption refused by the Openness review ([`Error::Blocked`]), which leaves editing and
//!   saving available;
//! - a refusal this crate makes on its own, such as an over-expanded input set
//!   ([`Error::Refused`]);
//! - and plain I/O ([`Error::Io`]).
//!
//! Collapsing "unavailable" into "failed" is the mistake this enum exists to prevent: an absent
//! simulator is not a wrong answer, and a blocked adoption is not a broken file.

use std::fmt;

use crate::dependencies::Blocked;
use crate::objects::ObjectRef;
use crate::session::Conflict;
use crate::{Generation, ProjectId};

/// The result of every fallible command in this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Why a project command was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The container, manifest, path rules or destination refused the operation. The text is the
    /// `lince-ailuros-package` error, which already names the member at fault.
    Package(String),
    /// The reference does not resolve at the viewed revision. Never invent an identity for it.
    Unresolved(ObjectRef),
    /// The preview was built at an earlier draft generation, so a field it read may have moved.
    /// `rebase` says what to re-read.
    StalePreview {
        /// The generation [`crate::session::Session::apply`] requires.
        expected: Generation,
        /// The generation the preview carries.
        found: Generation,
        /// What to re-read before previewing again.
        rebase: String,
    },
    /// Another writer, another program or the destination holds something incompatible.
    Conflict(Conflict),
    /// No editor can express this change. A variant that cannot be written is absent from
    /// [`crate::session::Edit`]; this is for an operand an existing variant cannot carry.
    Unsupported {
        /// The operation or construct asked for.
        what: String,
        /// Why it cannot be written, in a builder's words.
        reason: String,
    },
    /// The capability is not available here. This is a missing provider, isolation or device, not
    /// a wrong answer: the last good result stays readable.
    Unavailable {
        /// The capability id, as reported by [`crate::session::Capability::id`].
        capability: &'static str,
        /// Why it is unavailable.
        reason: String,
    },
    /// Adoption or release is blocked by the Openness review. Editing and saving stay available.
    Blocked(Vec<Blocked>),
    /// This crate refused the request itself: an over-expanded input set, an empty identity
    /// component, a reply for a job it never started.
    Refused(String),
    /// The underlying reader, writer or filesystem failed.
    Io(String),
}

impl Error {
    /// A refusal naming the project whose identity the caller stated wrongly.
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
