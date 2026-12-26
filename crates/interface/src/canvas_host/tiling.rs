use super::{api::declaration::tiling::*, placement_id};
use lince_scene::{Arrangement, HeightSpec, Pid, Scene, TileColumn, TileMode, WidthSpec};
use std::collections::BTreeMap;

pub(super) fn capture(
    scene: &Scene,
    a: &Arrangement,
    items: &BTreeMap<String, Pid>,
) -> Option<Tiling> {
    let mode = match a.mode {
        TileMode::Off => return None,
        TileMode::Columns => Mode::Columns,
        TileMode::Row => Mode::Row,
        TileMode::Column => Mode::Column,
        TileMode::Grid => Mode::Grid,
    };
    let mut layout = Tiling {
        mode,
        gap: a.gap,
        columns: a
            .columns
            .iter()
            .map(|c| Column {
                width: match c.width {
                    WidthSpec::Third => Width::Third,
                    WidthSpec::Half => Width::Half,
                    WidthSpec::TwoThirds => Width::TwoThirds,
                    WidthSpec::Full => Width::Full,
                    WidthSpec::Px(n) => Width::Px(n),
                    WidthSpec::Fraction(n) => Width::Fraction(n),
                },
                tiles: c
                    .tiles
                    .iter()
                    .map(|t| Tile {
                        members: t
                            .members
                            .iter()
                            .filter_map(|&pid| {
                                let id = placement_id(scene, pid);
                                (items.get(&id) == Some(&pid)).then_some(id)
                            })
                            .collect(),
                        height: match t.height {
                            HeightSpec::Auto(n) => Height::Auto(n),
                            HeightSpec::Px(n) => Height::Px(n),
                        },
                    })
                    .collect(),
            })
            .collect(),
    };
    layout.retain(|_| true);
    Some(layout)
}

pub(super) fn restore(
    current: Option<&Arrangement>,
    layout: Option<&Tiling>,
    items: &BTreeMap<String, Pid>,
) -> Result<Arrangement, String> {
    let mut result = current.cloned().unwrap_or_default();
    let Some(layout) = layout else {
        result.mode = TileMode::Off;
        result.columns.clear();
        result.focus = None;
        return Ok(result);
    };
    layout.validate()?;
    result.mode = match layout.mode {
        Mode::Columns => TileMode::Columns,
        Mode::Row => TileMode::Row,
        Mode::Column => TileMode::Column,
        Mode::Grid => TileMode::Grid,
    };
    result.gap = layout.gap;
    let active = result
        .columns
        .iter()
        .flat_map(|c| &c.tiles)
        .filter_map(|t| t.members.get(usize::from(t.active)))
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    result.columns.clear();
    for column in &layout.columns {
        let width = match column.width {
            Width::Third => WidthSpec::Third,
            Width::Half => WidthSpec::Half,
            Width::TwoThirds => WidthSpec::TwoThirds,
            Width::Full => WidthSpec::Full,
            Width::Px(n) => WidthSpec::Px(n),
            Width::Fraction(n) => WidthSpec::Fraction(n),
        };
        let mut tiles = Vec::new();
        for tile in &column.tiles {
            let members = tile
                .members
                .iter()
                .map(|id| items.get(id).copied().ok_or("Tiled item disappeared."))
                .collect::<Result<Vec<_>, _>>()?;
            let height = match tile.height {
                Height::Auto(n) => HeightSpec::Auto(n),
                Height::Px(n) => HeightSpec::Px(n),
            };
            tiles.push(lince_scene::Tile {
                active: members
                    .iter()
                    .position(|pid| active.contains(pid))
                    .unwrap_or_default() as u16,
                members,
                height,
            });
        }
        result.columns.push(TileColumn { width, tiles });
    }
    result.focus = result
        .focus
        .filter(|pid| layout.members().any(|id| items.get(id) == Some(pid)));
    Ok(result)
}
