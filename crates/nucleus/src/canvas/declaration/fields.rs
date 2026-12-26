use crate::canvas as api;
use std::collections::BTreeMap;

pub fn slug(kind: &str) -> String {
    match kind {
        "files.document" => "document",
        "files.explorer" => "explorer",
        "ide.castle" => "ide",
        "boards.assertions" => "assertion",
        "media.recorder" => "recorder",
        "spaces.drawing" => "drawing",
        "instinct.reader" => "instinct",
        "records.protein-castle" => "protein",
        "sands.link" => "media",
        "sands.square" => "square",
        "sands.text" => "text-sand",
        "sands.editable" => "editable-sand",
        "spaces.simulation" => "simulation",
        "spaces.shader" => "shader",
        "spaces.map" => "map",
        _ => return kind.replace('.', "--"),
    }
    .into()
}

pub fn keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "boards.calendar" => &["calendar.year", "calendar.month", "calendar.zone"],
        "todo" => &["todo.protein", "todo.show-ids"],
        "kanban" => &["kanban.query", "state"],
        "sands.square" => &[
            "sand.name",
            "sand.event",
            "sand.toggles",
            "sand.hover",
            "sand.areas",
        ],
        "sands.text" | "sands.editable" => &["sand.areas"],
        "spaces.drawing" => &["state"],
        "spaces.shader" => &["slug"],
        "files.document" => &["document.zoom"],
        "boards.assertions" => &["assertions.query"],
        "files.explorer" => &["explorer.grid", "explorer.ignored"],
        "ide.castle" => &["ide.autosave", "ide.ignored"],
        "instinct.reader" => &["page"],
        "records.protein-castle" => &["name", "slug", "query"],
        "sands.link" => &["link.url"],
        "media.recorder" | "spaces.simulation" => &["state"],
        _ => &[],
    }
}

pub fn schema(kind: &str) -> BTreeMap<String, api::Setting> {
    keys(kind)
        .iter()
        .map(|key| {
            (
                (*key).into(),
                match *key {
                    "calendar.year" => api::Setting::Integer {
                        default: 2000,
                        min: 1,
                        max: 9999,
                    },
                    "calendar.month" => api::Setting::Integer {
                        default: 1,
                        min: 1,
                        max: 12,
                    },
                    "document.zoom" => api::Setting::Number {
                        default: 1.,
                        min: 0.25,
                        max: 4.,
                    },
                    "state" => api::Setting::Text {
                        default: "{}".into(),
                        max_bytes: 65536,
                    },
                    "ide.autosave" => api::Setting::Integer {
                        default: 0,
                        min: 0,
                        max: 5,
                    },
                    "todo.show-ids" | "sand.hover" | "ide.ignored" | "explorer.grid"
                    | "explorer.ignored" => api::Setting::Boolean { default: false },
                    _ => api::Setting::Text {
                        default: String::new(),
                        max_bytes: 65536,
                    },
                },
            )
        })
        .collect()
}

pub fn field(key: &str) -> &str {
    key.split_once('.').map_or(key, |(_, name)| name)
}

pub fn owner(kind: &str) -> Option<&'static str> {
    match kind {
        "square" => Some("sands.square"),
        "text-sand" => Some("sands.text"),
        "note" | "editable-sand" => Some("sands.editable"),
        "todo" => Some("todo"),
        "document" => Some("files.document"),
        "explorer" => Some("files.explorer"),
        "boards--calendar" | "calendar" => Some("boards.calendar"),
        "recorder" => Some("media.recorder"),
        "drawing" => Some("spaces.drawing"),
        "simulation" => Some("spaces.simulation"),
        "kanban" => Some("kanban"),
        "instinct" => Some("instinct.reader"),
        _ => None,
    }
}

pub fn key(kind: &str, name: &str) -> Option<&'static str> {
    keys(owner(kind)?)
        .iter()
        .copied()
        .find(|&key| field(key) == name)
}

pub fn automatic(kind: &str, name: &str) -> Option<&'static str> {
    let key = key(kind, name)?;
    matches!(
        key,
        "todo.show-ids"
            | "calendar.year"
            | "calendar.month"
            | "document.zoom"
            | "explorer.grid"
            | "explorer.ignored"
            | "sand.hover"
    )
    .then_some(key)
}
