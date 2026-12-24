use std::fmt;

use crate::pid::Pid;

macro_rules! kinds {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
        #[repr(transparent)]
        pub struct $name(pub Pid);

        impl $name {
            pub const NIL: $name = $name(Pid::NIL);

            pub fn generate() -> $name {
                $name(Pid::generate())
            }

            pub fn pid(self) -> Pid {
                self.0
            }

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
    DocumentId;
    ObjectId;
    RevisionId;
    SlotId;
    OccurrenceId;
    RecordId;
    RepresentationId;
    SubelementId;
    SelectionId;
    DerivationId;
    RunId;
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
