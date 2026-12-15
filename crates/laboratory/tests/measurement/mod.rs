//! Shared input for the release clock and the separately instrumented allocator.
//! No model training or file IO happens inside a measured decision.
use lince_laboratory::geist::learning::{
    network::{Network, Schema},
    package::{self, Prepared},
};
pub const SEED: u64 = 27;
pub fn frozen() -> Vec<u8> {
    let network = Network::new(Schema::AngleRateTarget, SEED);
    package::export_network(&network, SEED, false, 0).unwrap()
}
pub fn policy() -> Prepared {
    Prepared::open(&frozen()).unwrap()
}

pub fn record(value: &serde_json::Value) {
    let path =
        std::env::var_os("LINCE_GEIST_MEASUREMENT").expect("use the product measurement runner");
    let file = std::fs::File::create_new(path).unwrap();
    serde_json::to_writer_pretty(file, value).unwrap();
}
