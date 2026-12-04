//! A reply of the Cell kept as it came, with its pretty text made once per part and cut in pages
//! (the old `trust_castle/snapshot.rs`, as it was, without the backend's counters).

use serde_json::Value;
use std::{
    ops::Deref,
    sync::{Arc, OnceLock},
};

pub const PAGE_CHARACTERS: usize = 4096;

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum JsonPart {
    Whole,
    Document,
    Artifact,
    ReviewedArtifact,
}

impl JsonPart {
    fn value(self, root: &Value) -> &Value {
        match self {
            Self::Whole => root,
            Self::Document => &root["document"],
            Self::Artifact => &root["artifact"],
            Self::ReviewedArtifact => &root["review"]["artifact"],
        }
    }
}

#[derive(Clone, Default)]
pub struct Snapshot(Option<Arc<Payload>>);

struct Payload {
    value: Value,
    text: [OnceLock<JsonText>; 4],
}

pub struct JsonText {
    text: String,
    characters: usize,
    pages: Vec<usize>,
}

impl JsonText {
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn characters(&self) -> usize {
        self.characters
    }

    /// How many pages the text has (at least one).
    pub fn page_count(&self) -> usize {
        self.pages.len().max(1)
    }

    pub fn page(&self, page: usize) -> &str {
        let Some(&start) = self.pages.get(page) else {
            return "";
        };
        let end = self.pages.get(page + 1).copied().unwrap_or(self.text.len());
        &self.text[start..end]
    }
}

impl Snapshot {
    pub fn text(&self, part: JsonPart) -> Option<&JsonText> {
        let payload = self.0.as_ref()?;
        Some(payload.text[part as usize].get_or_init(|| {
            let text = serde_json::to_string_pretty(part.value(&payload.value)).unwrap_or_default();
            let mut pages = Vec::new();
            let mut characters = 0;
            for (index, (byte, _)) in text.char_indices().enumerate() {
                if index % PAGE_CHARACTERS == 0 {
                    pages.push(byte);
                }
                characters += 1;
            }
            JsonText {
                text,
                characters,
                pages,
            }
        }))
    }
}

impl From<Value> for Snapshot {
    fn from(value: Value) -> Self {
        if value.is_null() {
            return Self::default();
        }
        Self(Some(Arc::new(Payload {
            value,
            text: std::array::from_fn(|_| OnceLock::new()),
        })))
    }
}

impl Deref for Snapshot {
    type Target = Value;

    fn deref(&self) -> &Self::Target {
        self.0
            .as_ref()
            .map_or(&Value::Null, |payload| &payload.value)
    }
}

/// The same reply (not an equal one): what a signal compares, so a new reply always shows.
impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Snapshot").field(&self["kind"]).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_long_text_is_cut_in_pages_of_4096_characters() {
        let s = Snapshot::from(json!({ "document": "é".repeat(5000) }));
        let t = s.text(JsonPart::Document).expect("an object");
        assert_eq!(t.characters(), 5002, "the text and its quotes");
        assert_eq!(t.page_count(), 2);
        assert_eq!(t.page(0).chars().count(), PAGE_CHARACTERS);
        assert_eq!(t.page(1).chars().count(), 5002 - PAGE_CHARACTERS);
        assert_eq!(t.page(2), "");
        assert!(Snapshot::from(Value::Null).text(JsonPart::Whole).is_none());
        assert!(s == s.clone() && s != Snapshot::from(json!({ "document": 1 })));
    }
}
