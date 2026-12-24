pub mod building;
mod epub;
mod geometry;
mod pdf;
mod pdf_online;
mod reader;
mod resources;
mod tile;

use serde::{Deserialize, Serialize};

pub use reader::Reader;
pub use tile::Tile;

pub const TILE_HEIGHT: u32 = 512;
pub const TILE_OVERLAP: u32 = 2;
pub const MAX_WIDTH: u32 = 2048;
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

pub type Result<T> = std::result::Result<T, String>;

const MAX_SECTIONS: usize = 100_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Scroll,
    Pages,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub section: usize,
    pub fraction: f32,
    pub mode: Mode,
}

impl Position {
    pub fn valid(&self) -> bool {
        self.section < MAX_SECTIONS
            && self.fraction.is_finite()
            && (0.0..=1.0).contains(&self.fraction)
    }

    pub fn offset(&self, height: f32, viewport: f32) -> f32 {
        self.fraction * (height - viewport).max(0.0)
    }

    pub fn set_offset(&mut self, offset: f32, height: f32, viewport: f32) {
        let extent = (height - viewport).max(0.0);
        self.fraction = if extent > 0.0 {
            (offset / extent).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
}

#[derive(Clone, Debug)]
pub struct Info {
    pub title: String,
    pub sections: Vec<String>,
    pub format: Format,
}

impl Info {
    pub fn is_pdf(&self) -> bool {
        self.format == Format::Pdf
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Epub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
}

#[cfg(test)]
mod tests;
