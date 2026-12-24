use std::path::{Path, PathBuf};

use lince_scene::ids::SlotId;
use serde::{Deserialize, Serialize};

use crate::cad::history::MECHANICAL;
use crate::interference::{self, Body, Clearance, Placed};

pub const FILE: &str = "opening.json";

const DEPTH_MM: f64 = 8.0;
const HEIGHT_MM: f64 = 2.0;
const WALL_MM: f64 = 4.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opening {
    pub occurrence: String,
    pub frame: String,
    pub port: String,
    pub opening_centre_x_mm: f64,
    pub opening_width_mm: f64,
    pub plug_width_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    Malformed(String),
    File { path: String, reason: String },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Malformed(why) => write!(f, "{MECHANICAL}/{FILE}: {why}"),
            Error::File { path, reason } => write!(f, "{path}: {reason}"),
        }
    }
}

impl std::error::Error for Error {}

impl Opening {
    pub fn from_json(bytes: &[u8]) -> Result<Opening, Error> {
        let opening: Opening =
            serde_json::from_slice(bytes).map_err(|e| Error::Malformed(e.to_string()))?;
        opening.check()?;
        Ok(opening)
    }

    pub fn to_json(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("an opening always serializes");
        bytes.push(b'\n');
        bytes
    }

    fn check(&self) -> Result<(), Error> {
        for (name, text) in [
            ("occurrence", &self.occurrence),
            ("frame", &self.frame),
            ("port", &self.port),
        ] {
            if text.trim().is_empty() {
                return Err(Error::Malformed(format!("{name} is empty")));
            }
        }
        if !self.opening_centre_x_mm.is_finite() {
            return Err(Error::Malformed("opening_centre_x_mm is not finite".into()));
        }
        for (name, width) in [
            ("opening_width_mm", self.opening_width_mm),
            ("plug_width_mm", self.plug_width_mm),
        ] {
            if !(width.is_finite() && width > 0.0) {
                return Err(Error::Malformed(format!("{name} is not a positive width")));
            }
        }
        Ok(())
    }

    pub fn path(root: &Path) -> PathBuf {
        root.join(MECHANICAL).join(FILE)
    }

    pub fn save(&self, root: &Path) -> Result<PathBuf, Error> {
        self.check()?;
        let path = Opening::path(root);
        let failed = |e: std::io::Error| Error::File {
            path: format!("{MECHANICAL}/{FILE}"),
            reason: e.to_string(),
        };
        std::fs::create_dir_all(root.join(MECHANICAL)).map_err(failed)?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, self.to_json()).map_err(failed)?;
        std::fs::rename(&partial, &path).map_err(failed)?;
        Ok(path)
    }

    pub fn open(root: &Path) -> Result<Opening, Error> {
        let bytes = std::fs::read(Opening::path(root)).map_err(|e| Error::File {
            path: format!("{MECHANICAL}/{FILE}"),
            reason: e.to_string(),
        })?;
        Opening::from_json(&bytes)
    }

    pub fn right_gap(
        &self,
        plug_centre_x_mm: f64,
        plug: &[SlotId],
        housing: &[SlotId],
    ) -> Clearance {
        self.gap(plug_centre_x_mm, plug, 1.0, housing)
    }

    pub fn left_gap(
        &self,
        plug_centre_x_mm: f64,
        plug: &[SlotId],
        housing: &[SlotId],
    ) -> Clearance {
        self.gap(plug_centre_x_mm, plug, -1.0, housing)
    }

    fn gap(
        &self,
        plug_centre_x_mm: f64,
        plug: &[SlotId],
        side: f64,
        housing: &[SlotId],
    ) -> Clearance {
        let plug = self.plug(plug_centre_x_mm, plug);
        let wall = self.wall(side, housing);
        interference::clearance(&Placed::of(&plug), &Placed::of(&wall))
    }

    pub fn envelopes(&self, plug_centre_x_mm: f64) -> [Body; 3] {
        [
            self.plug(plug_centre_x_mm, &[]),
            self.wall(-1.0, &[]),
            self.wall(1.0, &[]),
        ]
    }

    fn plug(&self, plug_centre_x_mm: f64, occurrence: &[SlotId]) -> Body {
        let half = HEIGHT_MM / 2.0;
        Body::box_mm(
            occurrence.to_vec(),
            [plug_centre_x_mm, 0.0, half],
            [self.plug_width_mm, DEPTH_MM, HEIGHT_MM],
        )
    }

    fn wall(&self, side: f64, housing: &[SlotId]) -> Body {
        let half = HEIGHT_MM / 2.0;
        let wall_x_mm = self.opening_centre_x_mm + side * (self.opening_width_mm / 2.0 + WALL_MM / 2.0);
        Body::box_mm(
            housing.to_vec(),
            [wall_x_mm, 0.0, half],
            [WALL_MM, DEPTH_MM, HEIGHT_MM],
        )
    }
}
