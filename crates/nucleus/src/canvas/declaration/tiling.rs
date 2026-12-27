use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Columns,
    Row,
    Column,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Width {
    Third,
    Half,
    TwoThirds,
    Full,
    Fraction(f32),
    Px(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Height {
    Auto(f32),
    Px(f32),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tile {
    pub members: Vec<String>,
    pub height: Height,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub width: Width,
    pub tiles: Vec<Tile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tiling {
    pub mode: Mode,
    pub gap: f32,
    pub columns: Vec<Column>,
}

impl Tiling {
    pub fn members(&self) -> impl Iterator<Item = &String> {
        self.columns
            .iter()
            .flat_map(|column| &column.tiles)
            .flat_map(|tile| &tile.members)
    }

    pub fn retain(&mut self, mut include: impl FnMut(&String) -> bool) {
        for column in &mut self.columns {
            for tile in &mut column.tiles {
                tile.members.retain(&mut include);
            }
            column.tiles.retain(|tile| !tile.members.is_empty());
        }
        self.columns.retain(|column| !column.tiles.is_empty());
    }

    pub fn validate(&self) -> Result<(), String> {
        let pixels = |n: f32| (1.0..=1_000_000.0).contains(&n);
        if !(0.0..=4096.0).contains(&self.gap) {
            return Err("Invalid tiling gap.".into());
        }
        let mut seen = BTreeSet::new();
        for column in &self.columns {
            let valid = match column.width {
                Width::Fraction(f) => f > 0.0 && f <= 1.0,
                Width::Px(px) => pixels(px),
                _ => true,
            };
            if !valid || column.tiles.is_empty() {
                return Err("Choose a valid width and at least one tile per column.".into());
            }
            for tile in &column.tiles {
                let valid = match tile.height {
                    Height::Auto(n) => n > 0.0 && n <= 1_000_000.0,
                    Height::Px(px) => pixels(px),
                };
                if !valid || tile.members.is_empty() {
                    return Err("Choose a valid height and at least one item per tile.".into());
                }
                for member in &tile.members {
                    if member.is_empty() || member.len() > 80 || !seen.insert(member) {
                        return Err("An item can occupy only one tile.".into());
                    }
                }
            }
        }
        Ok(())
    }
}
