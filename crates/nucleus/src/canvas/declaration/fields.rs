mod area;
mod contract;
mod projection;
pub use area::{area_fields, board_fields};
pub use contract::{
    Adapter, Contract, Effect, Export, Field, Projection, Reset, Section, Write, projection,
    reviewed_copy, section,
};
pub use projection::{accepts, for_canvas, for_file, safe_link, simulation, validate_item};

pub const TASK_QUERY_BYTES: usize = 1024;

pub const fn version() -> u32 {
    1
}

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
        "laboratory.practice" => "practice",
        "laboratory.ailuros_workbench" => "ailuros-workbench",
        "laboratory.geist" => "geist",
        _ => return kind.replace('.', "--"),
    }
    .into()
}

pub fn keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "lynx" => &["lynx.style", "lynx.window", "lynx.behavior"],
        "laboratory.practice" => &["practice.lesson", "practice.inputs", "practice.progress"],
        "laboratory.ailuros_workbench" => &[
            "bench.supply", "bench.jumper", "bench.target", "bench.load", "bench.tracks",
            "bench.bridge", "bench.reversed", "bench.steering", "bench.delay", "bench.traction",
            "bench.cargo", "bench.flange", "bench.radius",
        ],
        "laboratory.geist" => &["geist.study", "geist.angle"],
        "boards.calendar" => &[
            "calendar.year",
            "calendar.month",
            "calendar.zone",
            "calendar.start",
            "calendar.end",
            "calendar.setting-end",
            "calendar.area",
        ],
        "life.time-castle" => &[
            "castle.mode",
            "castle.aperture-ms",
            "castle.zone",
            "castle.cards",
            "castle.physics",
            "castle.past-tasks",
        ],
        "todo" => &["todo.protein", "todo.show-ids"],
        "kanban" => &["kanban.query", "state"],
        "sands.square" | "sands.text" | "sands.editable" => &[
            "sand.name",
            "sand.event",
            "sand.toggles",
            "sand.hover",
            "sand.areas",
        ],
        "spaces.drawing" => &["state"],
        "spaces.shader" => &["slug"],
        "files.document" => &["document.zoom"],
        "boards.assertions" => &["assertions.query"],
        "files.explorer" => &["explorer.grid", "explorer.ignored"],
        "ide.castle" => &["ide.autosave", "ide.ignored", "ide.sidebar"],
        "instinct.reader" => &["page"],
        "records.protein-castle" => &["name", "slug", "query"],
        "records.relation-castle" | "records.relation-orbit" => &["query"],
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
                    "lynx.style" => api::Setting::Choice {
                        default: "white".into(),
                        values: ["white","ghost","black"].into_iter().map(String::from).collect(),
                    },
                    "lynx.window" => api::Setting::Boolean { default: false },
                    "lynx.behavior" => api::Setting::Text { default: String::new(), max_bytes: 2048 },
                    "practice.lesson" => api::Setting::Choice {
                        default: "Commons".into(),
                        values: ["Commons", "Village", "Matter", "Motion", "Studio", "Desk", "Showoff"]
                            .into_iter().map(String::from).collect(),
                    },
                    "practice.inputs" | "practice.progress" => api::Setting::Text {
                        default: String::new(),
                        max_bytes: 16384,
                    },
                    "bench.supply" => api::Setting::Boolean { default: true },
                    "bench.jumper" | "bench.target" | "bench.bridge" | "bench.reversed"
                    | "bench.cargo" => api::Setting::Boolean { default: false },
                    "bench.flange" => api::Setting::Integer { default: 8, min: 4, max: 12 },
                    "bench.radius" => api::Setting::Integer { default: 2, min: 1, max: 3 },
                    "bench.load" => api::Setting::Integer { default: 100, min: 50, max: 400 },
                    "bench.tracks" => api::Setting::Integer { default: 3, min: 0, max: 3 },
                    "bench.steering" => api::Setting::Integer { default: 0, min: -40, max: 40 },
                    "bench.delay" => api::Setting::Integer { default: 0, min: 0, max: 400 },
                    "bench.traction" => api::Setting::Integer { default: 100, min: 50, max: 100 },
                    "geist.study" => api::Setting::Choice {
                        default: "pendulum".into(),
                        values: ["pendulum", "chair", "clock", "tank", "bell", "room"]
                            .into_iter().map(String::from).collect(),
                    },
                    "geist.angle" => api::Setting::Integer { default: 45, min: -170, max: 170 },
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
                    "calendar.start" | "calendar.end" => api::Setting::Integer {
                        default: 0,
                        min: -719_162,
                        max: 2_932_896,
                    },
                    "calendar.setting-end" => api::Setting::Boolean { default: false },
                    "calendar.area" => api::Setting::Text {
                        default: "{}".into(),
                        max_bytes: 1024,
                    },
                    "todo.protein" | "kanban.query" => api::Setting::Text {
                        default: String::new(),
                        max_bytes: TASK_QUERY_BYTES,
                    },
                    "page" => api::Setting::Text {
                        default: String::new(),
                        max_bytes: 256,
                    },
                    "calendar.zone" | "castle.zone" => api::Setting::Text {
                        default: "UTC".into(),
                        max_bytes: 64,
                    },
                    "castle.mode" => api::Setting::Choice {
                        default: "coiled".into(),
                        values: vec!["coiled".into(), "straight".into()],
                    },
                    "castle.cards" => api::Setting::Choice {
                        default: "floating".into(),
                        values: vec!["floating".into(), "hover".into()],
                    },
                    "castle.aperture-ms" => api::Setting::Integer {
                        default: 3_600_000,
                        min: 1_000,
                        max: 366 * 86_400_000 - 600_000,
                    },
                    "castle.physics" | "castle.past-tasks" => {
                        api::Setting::Boolean { default: true }
                    }
                    "sand.name" | "sand.toggles" | "sand.event" => api::Setting::Text {
                        default: String::new(),
                        max_bytes: 128,
                    },
                    "sand.areas" => api::Setting::Text {
                        default: "[]".into(),
                        max_bytes: 65536,
                    },
                    "link.url" => api::Setting::Text {
                        default: String::new(),
                        max_bytes: 2048,
                    },
                    "ide.sidebar" => api::Setting::Integer {
                        default: 240,
                        min: 180,
                        max: 600,
                    },
                    "document.zoom" => api::Setting::Number {
                        default: 1.,
                        min: 0.5,
                        max: 2.,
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
    if key == "state" {
        return "data";
    }
    key.split_once('.').map_or(key, |(_, name)| name)
}

pub fn owner(kind: &str) -> Option<&'static str> {
    match kind {
        "lynx" => Some("lynx"),
        "practice" => Some("laboratory.practice"),
        "ailuros-workbench" => Some("laboratory.ailuros_workbench"),
        "geist" => Some("laboratory.geist"),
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
        "ide" => Some("ide.castle"),
        "life--time-castle" => Some("life.time-castle"),
        "assertion" => Some("boards.assertions"),
        "protein" => Some("records.protein-castle"),
        "records--relation-castle" => Some("records.relation-castle"),
        "records--relation-orbit" => Some("records.relation-orbit"),
        "shader" => Some("spaces.shader"),
        "media" => Some("sands.link"),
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
