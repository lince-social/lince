//! The backend boundary as Content's store takes it: Content's own types (`lince_content::bus`;
//! DECISIONS.md P-03), and the demands the program uses.

use std::sync::Arc;

pub use lince_content::bus::*;

/// Live, every row and field in full.
pub fn everything() -> SubDemand {
    SubDemand {
        live: true,
        window: 0..u32::MAX,
        fields: Arc::from([]),
        keys_only: false,
    }
}
