//! The kinds of durable identity (R0120, D02.2, architecture M2.R1): each a distinct type over
//! the same 16 bytes of a [`Pid`], so a slot cannot be passed where a definition revision is
//! asked for. Text ids exist only at the edges of an API; the first model format's
//! `prefix_ULID` ids map onto these on import ([`Pid::from_ulid`]).
//!
//! Rows (dense 32-bit indices of a thread's tables, M2.R2) are not ids: they are never saved
//! or sent.

use std::fmt;

use crate::pid::Pid;

macro_rules! kinds {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
        #[repr(transparent)]
        pub struct $name(pub Pid);

        impl $name {
            /// The nil id: none of this kind.
            pub const NIL: $name = $name(Pid::NIL);

            /// A fresh id of this kind.
            pub fn generate() -> $name {
                $name(Pid::generate())
            }

            /// The 16 bytes it is.
            pub fn pid(self) -> Pid {
                self.0
            }

            /// Whether this is the nil id.
            pub fn is_nil(self) -> bool {
                self.0.is_nil()
            }
        }

        impl From<$name> for Pid {
            fn from(id: $name) -> Pid {
                id.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }
    )*};
}

kinds! {
    /// A model document.
    DocumentId;
    /// A logical object: a part across its revisions and the documents that import it. Moving a
    /// chair changes its revision, not which chair it is (R0125).
    ObjectId;
    /// One immutable revision of a definition: its key in a document (R0121).
    RevisionId;
    /// An instance slot: a stable child placement inside a definition, or a placement of the
    /// document's root (R0122). Reordering never changes it.
    SlotId;
    /// The root instance of a composition, which every occurrence's slot path starts below
    /// (R0123).
    OccurrenceId;
    /// A Record bound to a model object (R0124).
    RecordId;
    /// A representation of an object (a mesh, a flat symbol, a proxy).
    RepresentationId;
    /// A subelement of a representation (a face, an atom, a vertex group).
    SubelementId;
    /// A named selection.
    SelectionId;
    /// A derivation: a product computed from sources.
    DerivationId;
    /// A run: a recorded evaluation or simulation.
    RunId;
    /// A port of a device's typed external interface: the same port across the interface's
    /// revisions and every occurrence of the device (stage 006).
    PortId;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_share_the_bytes_and_stay_apart_as_types() {
        let pid = Pid::generate();
        let slot = SlotId(pid);
        let revision = RevisionId(pid);
        assert_eq!(slot.pid(), revision.pid());
        assert_eq!(Pid::from(slot), pid);
        assert_eq!(slot.to_string(), pid.to_string());
        assert!(SlotId::NIL.is_nil());
        assert!(SlotId::generate() > slot);
    }
}
