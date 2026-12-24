use std::borrow::Cow::{Borrowed, Owned};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::DecimalValue;

const MAX_PROPERTY_BYTES: usize = 4096;

#[expect(
    clippy::exhaustive_enums,
    reason = "callers match every supported property"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Property {
    Title,
    Slug,
    Kind,
    Quantity,
    Identity,
    ApplicationId,
}

impl Property {
    pub const ALL: [Self; 6] = [
        Self::Title,
        Self::Slug,
        Self::Kind,
        Self::Quantity,
        Self::Identity,
        Self::ApplicationId,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Slug => "Slug",
            Self::Kind => "Kind",
            Self::Quantity => "Quantity",
            Self::Identity => "Record identity",
            Self::ApplicationId => "Application ID",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Title => "head",
            Self::Slug => "slug",
            Self::Kind => "kind",
            Self::Quantity => "quantity",
            Self::Identity => "uid",
            Self::ApplicationId => "app_id",
        }
    }

    pub fn valid_value(self, value: &str) -> bool {
        valid_text(value) && (self != Self::Quantity || DecimalValue::parse_inferred(value).is_ok())
    }
}

fn valid_text(value: &str) -> bool {
    value.len() <= MAX_PROPERTY_BYTES && !value.trim().is_empty()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyRule {
    pub property: Property,
    pub value: String,
}

impl PropertyRule {
    pub fn validate(&self) -> bool {
        self.property.valid_value(&self.value)
    }

    pub fn matches(&self, properties: &Value) -> bool {
        if !valid_text(&self.value) {
            return false;
        }
        let Some(value) = properties.get(self.property.key()) else {
            return false;
        };
        if self.property != Property::Quantity {
            return value.as_str() == Some(self.value.as_str());
        }
        let Ok(expected) = DecimalValue::parse_inferred(&self.value) else {
            return false;
        };
        let actual = match value {
            Value::String(text) => Borrowed(text.as_str()),
            Value::Number(_) => Owned(value.to_string()),
            _ => return false,
        };
        DecimalValue::parse_inferred(&actual)
            .is_ok_and(|actual| actual.exact_numeric_cmp(expected).is_eq())
    }
}
