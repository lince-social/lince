use crate::Tile;

pub fn earth(layer: &str, tile: Tile) -> Option<&'static [u8]> {
    match (layer, tile.z, tile.x, tile.y) {
        ("dem", 12, 1465, 2406) => Some(include_bytes!("../data/earth/dem-12-1465-2406.webp")),
        ("dem", 12, 1466, 2406) => Some(include_bytes!("../data/earth/dem-12-1466-2406.webp")),
        ("dem", 12, 2027, 1367) => Some(include_bytes!("../data/earth/dem-12-2027-1367.webp")),
        ("dem", 12, 2027, 1368) => Some(include_bytes!("../data/earth/dem-12-2027-1368.webp")),
        ("dem", 12, 2135, 1457) => Some(include_bytes!("../data/earth/dem-12-2135-1457.webp")),
        ("dem", 9, 183, 300) => Some(include_bytes!("../data/earth/dem-9-183-300.webp")),
        ("dem", 9, 253, 170) => Some(include_bytes!("../data/earth/dem-9-253-170.webp")),
        ("dem", 9, 253, 171) => Some(include_bytes!("../data/earth/dem-9-253-171.webp")),
        ("dem", 9, 266, 182) => Some(include_bytes!("../data/earth/dem-9-266-182.webp")),
        ("osm", 14, 5861, 9626) => Some(include_bytes!("../data/earth/osm-14-5861-9626.pbf.gz")),
        ("osm", 14, 5861, 9627) => Some(include_bytes!("../data/earth/osm-14-5861-9627.pbf.gz")),
        ("osm", 14, 5862, 9626) => Some(include_bytes!("../data/earth/osm-14-5862-9626.pbf.gz")),
        ("osm", 14, 5862, 9627) => Some(include_bytes!("../data/earth/osm-14-5862-9627.pbf.gz")),
        ("osm", 14, 5863, 9626) => Some(include_bytes!("../data/earth/osm-14-5863-9626.pbf.gz")),
        ("osm", 14, 5863, 9627) => Some(include_bytes!("../data/earth/osm-14-5863-9627.pbf.gz")),
        ("osm", 14, 5864, 9626) => Some(include_bytes!("../data/earth/osm-14-5864-9626.pbf.gz")),
        ("osm", 14, 5864, 9627) => Some(include_bytes!("../data/earth/osm-14-5864-9627.pbf.gz")),
        ("osm", 14, 8108, 5471) => Some(include_bytes!("../data/earth/osm-14-8108-5471.pbf.gz")),
        ("osm", 14, 8108, 5472) => Some(include_bytes!("../data/earth/osm-14-8108-5472.pbf.gz")),
        ("osm", 14, 8109, 5471) => Some(include_bytes!("../data/earth/osm-14-8109-5471.pbf.gz")),
        ("osm", 14, 8109, 5472) => Some(include_bytes!("../data/earth/osm-14-8109-5472.pbf.gz")),
        ("sat", 12, 1465, 2406) => Some(include_bytes!("../data/earth/sat-12-1465-2406.webp")),
        ("sat", 12, 1466, 2406) => Some(include_bytes!("../data/earth/sat-12-1466-2406.webp")),
        ("sat", 12, 2027, 1367) => Some(include_bytes!("../data/earth/sat-12-2027-1367.webp")),
        ("sat", 12, 2027, 1368) => Some(include_bytes!("../data/earth/sat-12-2027-1368.webp")),
        ("sat", 12, 2135, 1457) => Some(include_bytes!("../data/earth/sat-12-2135-1457.webp")),
        ("sat", 6, 21, 37) => Some(include_bytes!("../data/earth/sat-6-21-37.webp")),
        ("sat", 6, 31, 21) => Some(include_bytes!("../data/earth/sat-6-31-21.webp")),
        ("sat", 6, 33, 22) => Some(include_bytes!("../data/earth/sat-6-33-22.webp")),
        ("sat", 9, 183, 300) => Some(include_bytes!("../data/earth/sat-9-183-300.webp")),
        ("sat", 9, 253, 170) => Some(include_bytes!("../data/earth/sat-9-253-170.webp")),
        ("sat", 9, 253, 171) => Some(include_bytes!("../data/earth/sat-9-253-171.webp")),
        ("sat", 9, 266, 182) => Some(include_bytes!("../data/earth/sat-9-266-182.webp")),
        _ => None,
    }
}

#[cfg(all(test, feature = "software"))]
mod tests {
    use super::*;
    use crate::raster::{Frame, Palette};

    #[test]
    fn porto_alegre_streets_and_footprints_render_in_theme() {
        let t = Tile {
            z: 14,
            x: 5862,
            y: 9626,
        };
        let bytes = earth("osm", t).unwrap();
        let palette = Palette {
            land: [240, 240, 240, 255],
            roads: [80, 80, 80, 255],
            water: [0, 20, 250, 255],
            nature: [55, 144, 22, 255],
            ink: [0, 0, 0, 255],
        };
        let (pixels, labels) = Frame::surface(t, 0, [0, 0], bytes, palette).unwrap();
        assert_eq!(pixels.len(), 65536);
        assert!(pixels.contains(&u32::from_le_bytes([180, 180, 180, 255])));
        assert!(labels.iter().any(|l| !l.name.is_empty()));
        let colour = [68, 12, 179, 255];
        let mut layers = crate::raster::SurfaceLayers {
            footprint: Some(colour),
            hide_places: true,
            hide_symbols: true,
            tagged_heights: true,
            hide_streets: true,
            ..Default::default()
        };
        let (styled, names, outlines) =
            Frame::themed_surface(t, 0, [0, 0], bytes, palette, layers).unwrap();
        assert!(styled.contains(&u32::from_le_bytes(colour)));
        assert!(names.is_empty());
        assert!(!outlines.is_empty() && outlines.len() <= 45);
        assert!(
            outlines
                .iter()
                .all(|p| p.path.first() == p.path.last() && p.metres > 0.)
        );
        layers.hide_buildings = true;
        let (without, _, outlines) =
            Frame::themed_surface(t, 0, [0, 0], bytes, palette, layers).unwrap();
        assert!(outlines.is_empty());
        assert!(!without.contains(&u32::from_le_bytes(colour)));
        assert!(Frame::surface(t, 3, [8, 1], bytes, palette).is_err());
        let close = Frame::ground(t, 3, [4, 3], bytes, palette, Default::default()).unwrap();
        assert!(!close.mesh.indices.is_empty());
        assert!(
            close
                .mesh
                .indices
                .iter()
                .all(|&i| (i as usize) < close.mesh.vertices.len())
        );
    }
}
