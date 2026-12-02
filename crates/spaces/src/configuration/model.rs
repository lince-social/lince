//! The Configuration Sand's request and reply, between the component and its Cell.
use serde::{Deserialize, Serialize};

pub const PREFIX: &str = "spaces.configuration ";
pub const DISCOVERY: [&str; 4] = ["local", "internet", "direct", "accept_unknown"];
pub const MIB: i64 = 1 << 20;

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub name: String,
    pub address: String,
    pub language: String,
    pub discovery: [bool; 4],
    pub minutes: i64,
    pub relays: String,
    pub port: u16,
    pub network: String,
    pub storage: Storage,
    pub contacts: Vec<Contact>,
}

#[derive(Clone, Debug, Default)]
pub struct Storage {
    pub budget: i64,
    pub database: i64,
    pub quarantine: i64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Contact {
    pub uid: String,
    pub name: String,
    pub trust: String,
    pub proximity: u32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Refresh,
    Identity {
        name: String,
        address: String,
    },
    Language {
        tag: String,
    },
    FindLan,
    Discovery {
        enabled: [bool; 4],
        minutes: u32,
        relays: String,
    },
    Port {
        port: u16,
    },
    Budget {
        mib: i64,
    },
    Contact {
        uid: String,
        trust: String,
        proximity: u32,
    },
}

pub fn budget_bytes(mib: i64) -> Result<i64, &'static str> {
    mib.checked_mul(MIB)
        .filter(|bytes| *bytes >= 0)
        .ok_or("Enter a non-negative whole number of MiB within the supported range")
}
