use serde::{Deserialize, Serialize};

use crate::valid_uid;

pub const MAX_BYTES: usize = 4 * 1024 * 1024;

const REFERENCE_PREFIX: &str = "asset:";
const DIGEST_HEX_BYTES: usize = 64;

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match every supported asset format"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Drawing,
    Png,
    Webp,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Drawing => "drawing",
            Self::Png => "png",
            Self::Webp => "webp",
        }
    }
}

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match every request variant"
)]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Put {
        record: String,
        kind: Kind,
        data_base64: String,
    },
    Get {
        record: String,
        asset: String,
    },
}

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match every response variant"
)]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Response {
    Stored {
        asset: String,
    },
    Data {
        kind: Kind,
        data_base64: String,
    },
}

pub fn reference(record: &str, asset: &str) -> String {
    format!("{REFERENCE_PREFIX}{record}/{asset}")
}

pub fn parse_reference(source: &str) -> Option<(&str, &str)> {
    let (record, asset) = source.strip_prefix(REFERENCE_PREFIX)?.split_once('/')?;
    (valid_uid(record, "r")
        && asset.len() == DIGEST_HEX_BYTES
        && asset
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    .then_some((record, asset))
}
