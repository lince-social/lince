use std::sync::Arc;

pub use lince_content::bus::*;

pub fn everything() -> SubDemand {
    SubDemand {
        live: true,
        window: 0..u32::MAX,
        fields: Arc::from([]),
        keys_only: false,
    }
}
