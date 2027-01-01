use crate::{
    Camera, Coordinate, Tile,
    diagnostics::{Counters, Work},
};
use galileo_mvt::{MvtGeometry, MvtTile};
use galileo_types::{Contour, MultiContour, MultiPolygon, Polygon};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock, atomic::Ordering};
use tiny_skia::{Color, FillRule, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Palette {
    pub water: [u8; 4],
    pub land: [u8; 4],
    pub roads: [u8; 4],
    pub nature: [u8; 4],
    pub ink: [u8; 4],
}
fn kind(feature: &galileo_mvt::MvtFeature) -> &str {
    let fields = &feature.properties;
    match fields.get("kind").or_else(|| fields.get("class")) {
        Some(galileo_mvt::MvtValue::String(s)) => s.as_str(),
        _ => "",
    }
}

fn flag(f: &galileo_mvt::MvtFeature, key: &str) -> bool {
    matches!(
        f.properties.get(key),
        Some(galileo_mvt::MvtValue::Bool(true))
    )
}

fn road_scale(f: &galileo_mvt::MvtFeature, rank: u8) -> f32 {
    if flag(f, "link") {
        0.48
    } else if rank <= 2 && flag(f, "oneway") {
        0.64
    } else {
        1.
    }
}

fn street_rank(kind: &str) -> u8 {
    match kind {
        "motorway" | "trunk" | "primary" => 1,
        "secondary" | "tertiary" | "motorway_link" | "primary_link" => 2,
        "service" | "living_street" | "pedestrian" | "busway" => 4,
        "path" | "footway" | "steps" | "cycleway" | "track" => 5,
        _ => 3,
    }
}

fn color([r, g, b, a]: [u8; 4]) -> Color {
    Color::from_rgba8(r, g, b, a)
}
fn paint(c: [u8; 4]) -> Paint<'static> {
    Paint {
        shader: tiny_skia::Shader::SolidColor(color(c)),
        ..Default::default()
    }
}

fn land() -> Result<&'static [Path], String> {
    static LAND: OnceLock<Result<Vec<Path>, String>> = OnceLock::new();
    LAND.get_or_init(|| {
        let collection: geojson::FeatureCollection =
            serde_json::from_str(include_str!("../data/world-land.geojson"))
                .map_err(|e| e.to_string())?;
        let mut paths = Vec::new();
        for feature in collection.features {
            let Some(geometry) = feature.geometry else {
                continue;
            };
            let polygons = match geometry.value {
                geojson::Value::Polygon(p) => vec![p],
                geojson::Value::MultiPolygon(p) => p,
                _ => continue,
            };
            for polygon in polygons {
                let mut path = PathBuilder::new();
                for ring in polygon {
                    for (i, point) in ring.iter().enumerate() {
                        let [x, y, ..] = point[..] else { continue };
                        let [px, py] = Coordinate {
                            longitude: x,
                            latitude: y,
                        }
                        .normalized();
                        if i == 0 {
                            path.move_to(px as f32, py as f32)
                        } else {
                            path.line_to(px as f32, py as f32)
                        }
                    }
                    path.close();
                }
                if let Some(path) = path.finish() {
                    paths.push(path);
                }
            }
        }
        Ok(paths)
    })
    .as_deref()
    .map_err(Clone::clone)
}

#[derive(Clone, Debug)]
pub struct Label {
    pub name: String,
    pub at: [f32; 2],
    pub angle: f32,
    pub road: crate::vector::Baseline,
    pub symbol: bool,
    pub rank: u8,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SurfaceLayers {
    pub footprint: Option<[u8; 4]>,
    pub hide_buildings: bool,
    pub tagged_heights: bool,
    pub hide_places: bool,
    pub hide_symbols: bool,
    pub hide_streets: bool,
}
#[derive(Clone, Debug)]
pub struct HeightOutline {
    pub metres: f64,
    pub path: Vec<[f32; 2]>,
}
struct GroundSource {
    data: MvtTile,
    footprints: OnceLock<Footprints>,
}

struct Footprints {
    cells: Vec<Vec<u32>>,
    large: Vec<u32>,
}

impl Footprints {
    fn index(data: &MvtTile) -> Self {
        let mut out = Self {
            cells: vec![Vec::new(); 256],
            large: Vec::new(),
        };
        let Some(layer) = data.layers.iter().find(|l| l.name == "buildings") else {
            return out;
        };
        for (i, f) in layer.features.iter().enumerate() {
            let MvtGeometry::Polygon(polygons) = &f.geometry else {
                out.large.push(i as u32);
                continue;
            };
            let [mut l, mut t, mut r, mut b] = [15usize, 15, 0, 0];
            for polygon in polygons.polygons() {
                for contour in polygon.iter_contours() {
                    for p in Contour::iter_points(contour) {
                        let [x, y] = p.coords().map(|v| v * 16.);
                        l = l.min((x.ceil() - 1.).clamp(0., 15.) as usize);
                        r = r.max(x.floor().clamp(0., 15.) as usize);
                        t = t.min((y.ceil() - 1.).clamp(0., 15.) as usize);
                        b = b.max(y.floor().clamp(0., 15.) as usize);
                    }
                }
            }
            if l > r || t > b {
                continue;
            }
            if (r + 1 - l) * (b + 1 - t) > 8 {
                out.large.push(i as u32);
            } else {
                for y in t..=b {
                    for x in l..=r {
                        out.cells[16 * y + x].push(i as u32);
                    }
                }
            }
        }
        out
    }

    fn query(&self, detail: u8, q: [u32; 2]) -> Vec<u32> {
        let span = 16usize >> detail;
        let [x, y] = q.map(|v| v as usize * span);
        let mut visible = self.large.clone();
        for v in y..y + span {
            for u in x..x + span {
                visible.extend_from_slice(&self.cells[16 * v + u]);
            }
        }
        visible.sort_unstable();
        visible.dedup();
        visible
    }
}

type TileCell = Arc<OnceLock<Result<Arc<GroundSource>, String>>>;

#[derive(Default)]
pub struct GroundCache {
    recent: std::sync::Mutex<std::collections::VecDeque<(blake3::Hash, TileCell)>>,
}

impl GroundCache {
    fn parse(&self, data: &[u8]) -> Result<Arc<GroundSource>, String> {
        let key = blake3::hash(data);
        let cell = {
            let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            let cell = recent
                .iter()
                .position(|(hash, _)| *hash == key)
                .and_then(|i| recent.remove(i))
                .map(|(_, cell)| cell)
                .unwrap_or_default();
            recent.push_front((key, cell.clone()));
            recent.truncate(4);
            cell
        };
        cell.get_or_init(|| {
            let bytes = crate::source::normalize(data)?;
            MvtTile::decode(bytes, false)
                .map(|data| {
                    Arc::new(GroundSource {
                        data,
                        footprints: OnceLock::new(),
                    })
                })
                .map_err(|e| e.to_string())
        })
        .clone()
    }

    pub fn ground(
        &self,
        tile: Tile,
        detail: u8,
        quadrant: [u32; 2],
        data: &[u8],
        palette: Palette,
        layers: SurfaceLayers,
    ) -> Result<crate::vector::Ground, String> {
        self.scaled_ground(tile, detail, quadrant, data, palette, layers, 1)
    }

    pub fn scaled_ground(
        &self,
        tile: Tile,
        detail: u8,
        quadrant: [u32; 2],
        data: &[u8],
        palette: Palette,
        layers: SurfaceLayers,
        density: u32,
    ) -> Result<crate::vector::Ground, String> {
        if !(1..=2).contains(&density)
            || !tile.valid()
            || detail > 4
            || quadrant.iter().any(|i| *i >= 1 << detail)
        {
            return Err("Invalid map patch".into());
        }
        Frame::from_ground(
            tile,
            detail,
            quadrant,
            self.parse(data)?.as_ref(),
            palette,
            layers,
            density,
        )
    }
}

pub struct Frame {
    vector: Option<crate::vector::Mesh>,
    outlines: Vec<HeightOutline>,
    image: Pixmap,
    route: Option<Path>,
    camera: Camera,
    palette: Palette,
    pub labels: Vec<Label>,
    stats: Arc<Counters>,
}
impl Frame {
    pub fn new(camera: Camera, size: [u32; 2], palette: Palette) -> Result<Self, String> {
        if !camera.valid() || size.iter().any(|&v| v == 0 || v > 2048) {
            return Err("Invalid map viewport".into());
        }
        let mut image = Pixmap::new(size[0], size[1]).ok_or("Map image allocation failed")?;
        image.fill(color(palette.water));
        let world = 256. * 2_f64.powf(camera.zoom);
        let [cx, cy] = camera.center.normalized();
        let tx = f64::from(size[0]) / 2. - cx * world;
        let ty = f64::from(size[1]) / 2. - cy * world;
        let min = (-tx / world).floor() as i32;
        let max = ((f64::from(size[0]) - tx) / world).floor() as i32;
        let fill = paint(palette.land);
        for wrap in min..=max {
            let trans = Transform::from_row(
                world as f32,
                0.,
                0.,
                world as f32,
                (tx + f64::from(wrap) * world) as f32,
                ty as f32,
            );
            for path in land()? {
                image.fill_path(path, &fill, FillRule::EvenOdd, trans, None);
            }
        }
        Ok(Self {
            route: None,
            image,
            camera,
            palette,
            labels: Vec::new(),
            vector: None,
            outlines: Vec::new(),
            stats: Counters::new(),
        })
    }
    pub fn surface(
        tile: Tile,
        detail: u8,
        quadrant: [u32; 2],
        data: &[u8],
        palette: Palette,
    ) -> Result<(Arc<[u32]>, Vec<Label>), String> {
        Self::themed_surface(
            tile,
            detail,
            quadrant,
            data,
            palette,
            SurfaceLayers::default(),
        )
        .map(|(pixels, labels, _)| (pixels, labels))
    }

    pub fn themed_surface(
        tile: Tile,
        detail: u8,
        quadrant: [u32; 2],
        data: &[u8],
        palette: Palette,
        layers: SurfaceLayers,
    ) -> Result<(Arc<[u32]>, Vec<Label>, Vec<HeightOutline>), String> {
        Self::ground(tile, detail, quadrant, data, palette, layers)
            .map(|g| (g.pixels, g.labels, g.outlines))
    }

    pub fn ground(
        tile: Tile,
        detail: u8,
        quadrant: [u32; 2],
        data: &[u8],
        palette: Palette,
        layers: SurfaceLayers,
    ) -> Result<crate::vector::Ground, String> {
        GroundCache::default().ground(tile, detail, quadrant, data, palette, layers)
    }

    fn from_ground(
        tile: Tile,
        detail: u8,
        quadrant: [u32; 2],
        source: &GroundSource,
        palette: Palette,
        layers: SurfaceLayers,
        density: u32,
    ) -> Result<crate::vector::Ground, String> {
        let size = (1u32 << tile.z) as f64;
        let at = |i: u32, q: u32| {
            (f64::from(i) + (f64::from(q) + 0.5) / f64::from(1u32 << detail)) / size
        };
        let camera = Camera {
            center: Coordinate::from_normalized(at(tile.x, quadrant[0]), at(tile.y, quadrant[1])),
            zoom: f64::from(tile.z + detail),
        };
        let mut image = Pixmap::new(256 * density, 256 * density).ok_or("Map allocation failed")?;
        image.fill(color(palette.land));
        let mut frame = Self {
            image,
            camera,
            palette,
            route: None,
            labels: Vec::new(),
            vector: None,
            outlines: Vec::new(),
            stats: Counters::new(),
        };
        if tile.z + detail >= 16 {
            frame.vector = Some(Default::default());
        }
        let stroke_scale = 2_f32.powi(i32::from(tile.z + detail) - 15).clamp(0.5, 8.);
        let visible = (detail > 0 && !layers.hide_buildings).then(|| {
            source
                .footprints
                .get_or_init(|| Footprints::index(&source.data))
                .query(detail, quadrant)
        });
        frame.paint_features(
            tile,
            &source.data,
            layers,
            stroke_scale,
            density,
            visible.as_deref(),
        )?;
        let pixels: Arc<[u32]> = frame
            .image
            .data()
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], 255]))
            .collect();
        Ok(crate::vector::Ground {
            mesh: frame
                .vector
                .take()
                .unwrap_or_default()
                .clipped()
                .detail(&pixels),
            pixels,
            labels: std::mem::take(&mut frame.labels),
            outlines: std::mem::take(&mut frame.outlines),
        })
    }

    pub fn route(&mut self, points: &[Coordinate]) {
        let size = [
            f64::from(self.image.width()),
            f64::from(self.image.height()),
        ];
        let world = 256. * 2_f64.powf(self.camera.zoom);
        let mut previous: Option<f64> = None;
        let mut path = PathBuilder::new();
        for pt in points {
            let [x, y] = self.camera.screen(*pt, size);
            if previous.is_none_or(|old| (x - old).abs() > world / 2.) {
                path.move_to(x as f32, y as f32);
            } else {
                path.line_to(x as f32, y as f32);
            }
            previous = Some(x);
        }
        self.route = path.finish();
    }
    pub fn statistics(&self) -> (crate::diagnostics::Snapshot, usize) {
        (self.stats.snapshot(), self.image.data().len())
    }
    pub fn png(&self) -> Result<Vec<u8>, String> {
        if let Some(path) = &self.route {
            let mut image = self.image.clone();
            image.stroke_path(
                path,
                &paint(self.palette.ink),
                &Stroke {
                    width: 4.,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
            image.stroke_path(
                path,
                &paint(self.palette.roads),
                &Stroke {
                    width: 2.,
                    ..Default::default()
                },
                Transform::identity(),
                None,
            );
            return image.encode_png().map_err(|e| e.to_string());
        }
        self.image.encode_png().map_err(|e| e.to_string())
    }
    pub fn tile(&mut self, tile: Tile, bytes: bytes::Bytes) -> Result<(), String> {
        self.draw_tile(tile, bytes, SurfaceLayers::default(), 1.)
    }
    fn draw_tile(
        &mut self,
        tile: Tile,
        bytes: bytes::Bytes,
        layers: SurfaceLayers,
        stroke_scale: f32,
    ) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let stats = self.stats.clone();
        let _work = Work::new(&stats.processors);
        self.stats
            .decoded_bytes
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        let tile_data = MvtTile::decode(bytes, false).map_err(|e| e.to_string())?;
        self.paint_features(tile, &tile_data, layers, stroke_scale, 1, None)
    }

    fn paint_features(
        &mut self,
        tile: Tile,
        tile_data: &MvtTile,
        layers: SurfaceLayers,
        stroke_scale: f32,
        density: u32,
        buildings: Option<&[u32]>,
    ) -> Result<(), String> {
        let transform = Transform::from_scale(density as f32, density as f32);
        let world = 256. * 2_f64.powf(self.camera.zoom);
        let width = world / f64::from(1_u32 << tile.z);
        let size = [self.image.width() / density, self.image.height() / density];
        let [cx, cy] = self.camera.center.normalized();
        let origin = [
            f64::from(size[0]) * 0.5 + f64::from(tile.x) * width - cx * world,
            f64::from(size[1]) * 0.5 + f64::from(tile.y) * width - cy * world,
        ];
        let min = ((-origin[0] - width) / world).ceil() as i32;
        let max = ((f64::from(size[0]) - origin[0]) / world).floor() as i32;
        for wrap in min..=max {
            let x = origin[0] + f64::from(wrap) * world;
            let y = origin[1];
            let Some(clip) = Rect::from_xywh(x as f32, y as f32, width as f32, width as f32) else {
                continue;
            };
            let mut mask = Mask::new(self.image.width(), self.image.height())
                .ok_or("Map tile clipping allocation failed")?;
            mask.fill_path(
                &PathBuilder::from_rect(clip),
                FillRule::Winding,
                false,
                transform,
            );
            let location = |p: galileo_mvt::Point| {
                let [px, py] = p.coords();
                [
                    (x + f64::from(px) * width) as f32,
                    (y + f64::from(py) * width) as f32,
                ]
            };
            let outside = |path: &tiny_skia::Path, margin: f32| {
                let bounds = path.bounds();
                bounds.right() + margin < 0.
                    || bounds.bottom() + margin < 0.
                    || bounds.left() > size[0] as f32 + margin
                    || bounds.top() > size[1] as f32 + margin
            };
            let palette = self.palette;
            let building = std::array::from_fn(|i| {
                ((u16::from(palette.land[i]) * 3 + u16::from(palette.ink[i])) / 4) as u8
            });
            let mix = |from: [u8; 4], to: [u8; 4], weight: f32| {
                std::array::from_fn(|i| {
                    (from[i] as f32 + (to[i] as f32 - from[i] as f32) * weight).round() as u8
                })
            };
            let street = |rank| match rank {
                1 => (1.68, mix(palette.roads, palette.ink, 0.29)),
                2 => (1.25, mix(palette.roads, palette.ink, 0.13)),
                4 => (0.63, mix(palette.roads, palette.land, 0.23)),
                5 => (0.38, mix(palette.roads, palette.land, 0.33)),
                _ => (1., palette.roads),
            };
            for (name, c, line) in [
                ("land", palette.nature, 0.),
                ("sites", palette.land, 0.),
                ("ocean", palette.water, 0.),
                ("water_polygons", palette.water, 0.),
                ("water_lines", palette.water, 1.5),
                ("buildings", layers.footprint.unwrap_or(building), 0.),
                ("street_polygons", palette.roads, 0.),
                ("streets", palette.roads, 2.),
                ("bridges", palette.roads, 3.),
                ("ferries", palette.roads, 1.),
                ("boundaries", mix(palette.ink, palette.land, 0.7), 0.5),
                ("place_labels", palette.ink, 0.),
                ("street_labels", palette.ink, 0.),
                ("pois", palette.ink, 0.),
            ] {
                if (layers.hide_buildings && name == "buildings")
                    || (layers.hide_places && name == "place_labels")
                    || (layers.hide_symbols && name == "pois")
                    || (layers.hide_streets && name == "street_labels")
                {
                    continue;
                }
                let Some(layer) = tile_data.layers.iter().find(|l| l.name == name) else {
                    continue;
                };
                let mut order = Vec::new();
                if matches!(name, "streets" | "bridges" | "street_labels") {
                    order.extend(0..layer.features.len());
                    order.sort_by_cached_key(|&i| {
                        let feature = &layer.features[i];
                        let r = street_rank(kind(feature));
                        let elevation = if flag(feature, "bridge") {
                            2
                        } else if flag(feature, "tunnel") {
                            0
                        } else {
                            1
                        };
                        if name == "street_labels" {
                            r
                        } else {
                            elevation * 6 + 6 - r
                        }
                    });
                }
                let selection = buildings.filter(|_| name == "buildings");
                for i in 0..selection.map_or(layer.features.len(), |v| v.len()) {
                    let index = selection
                        .map_or_else(|| order.get(i).copied().unwrap_or(i), |v| v[i] as usize);
                    let f = &layer.features[index];
                    let tag = if matches!(
                        name,
                        "land" | "sites" | "streets" | "bridges" | "street_labels"
                    ) {
                        kind(f)
                    } else {
                        ""
                    };
                    let rank = street_rank(tag);
                    let (weight, mut c) = match name {
                        "streets" | "bridges" => street(rank),
                        "land" => (
                            1.,
                            match tag {
                                "forest" | "wood" | "scrub" => {
                                    mix(palette.nature, palette.land, 0.18)
                                }
                                "grass" | "grassland" | "meadow" | "village_green" | "garden"
                                | "park" | "recreation_ground" | "playground" => palette.nature,
                                "farmland" | "orchard" | "vineyard" | "allotments" => {
                                    mix(palette.land, palette.nature, 0.55)
                                }
                                "commercial" | "retail" | "industrial" => {
                                    mix(palette.land, palette.roads, 0.17)
                                }
                                _ => mix(palette.land, palette.roads, 0.06),
                            },
                        ),
                        "sites" => (
                            1.,
                            match tag {
                                "sports_centre" | "pitch" | "cemetery" => {
                                    mix(palette.nature, palette.land, 0.24)
                                }
                                "parking" => mix(palette.land, palette.roads, 0.22),
                                _ => mix(palette.land, palette.roads, 0.11),
                            },
                        ),
                        _ => (1., c),
                    };
                    let street_line = matches!(name, "streets" | "bridges");
                    let bridge = name == "bridges" || street_line && flag(f, "bridge");
                    if street_line && flag(f, "tunnel") {
                        c = mix(c, palette.land, 0.45);
                    }
                    let fill = paint(c);
                    let mut path = PathBuilder::new();
                    match &f.geometry {
                        MvtGeometry::Point(points)
                            if matches!(name, "place_labels" | "pois")
                                && self.labels.len() < 128 =>
                        {
                            if let (Some(p), Some(value)) =
                                (points.first(), f.properties.get("name"))
                            {
                                let at = location(*p);
                                if at[0] >= 0.
                                    && at[1] >= 0.
                                    && at[0] < size[0] as f32
                                    && at[1] < size[1] as f32
                                    && self.labels.iter().all(|l| {
                                        (at[0] - l.at[0]).abs() > 70.
                                            || (at[1] - l.at[1]).abs() > 13.
                                    })
                                {
                                    self.labels.push(Label {
                                        name: value.to_string().chars().take(100).collect(),
                                        at,
                                        angle: 0.,
                                        road: Default::default(),
                                        symbol: name == "pois",
                                        rank: if name == "pois" { 6 } else { 0 },
                                    });
                                }
                            }
                        }
                        MvtGeometry::LineString(lines)
                            if name == "street_labels"
                                && self.labels.len() < 128
                                && (rank < 4 || self.camera.zoom >= 16.) =>
                        {
                            if let Some(value) = f.properties.get("name") {
                                for line in lines.contours() {
                                    let points = line.iter_points().map(location);
                                    let Some((at, angle, road)) =
                                        crate::vector::label_position(points, size)
                                    else {
                                        continue;
                                    };
                                    if at[0] >= 0.
                                        && at[1] >= 0.
                                        && at[0] < size[0] as f32
                                        && at[1] < size[1] as f32
                                        && self.labels.iter().all(|l| {
                                            (l.at[0] - at[0]).abs() > 75.
                                                || (l.at[1] - at[1]).abs() > 16.
                                        })
                                    {
                                        self.labels.push(Label {
                                            name: value.to_string().chars().take(80).collect(),
                                            at,
                                            angle,
                                            road,
                                            symbol: false,
                                            rank,
                                        });
                                        break;
                                    }
                                }
                            }
                        }
                        MvtGeometry::LineString(lines) if line > 0. => {
                            let stroke = if street_line {
                                let metres_per_px = crate::geometry::WORLD_METERS
                                    * self.camera.center.latitude.to_radians().cos()
                                    / world;
                                f.properties
                                    .get("width")
                                    .and_then(|v| v.to_string().parse::<f32>().ok())
                                    .filter(|m| (0.2..=100.).contains(m))
                                    .map_or_else(
                                        || {
                                            (line * weight * road_scale(f, rank) * stroke_scale)
                                                .max(0.68)
                                        },
                                        |m| m / metres_per_px as f32,
                                    )
                            } else {
                                if name == "water_lines" {
                                    line * stroke_scale.max(0.7)
                                } else {
                                    line
                                }
                            };
                            let casing = if bridge {
                                1.65 * stroke_scale.sqrt()
                            } else {
                                0.
                            };
                            let pad = stroke + casing + 1.;
                            let region = [size[0] as f32 + pad, size[1] as f32 + pad];
                            for contour in lines.contours() {
                                let mut points = contour.iter_points().map(location);
                                let Some(mut a) = points.next() else { continue };
                                let mut drawing = false;
                                for b in points {
                                    if a[0].max(b[0]) < -pad
                                        || a[1].max(b[1]) < -pad
                                        || a[0].min(b[0]) > region[0]
                                        || a[1].min(b[1]) > region[1]
                                    {
                                        drawing = false;
                                    } else {
                                        if !drawing {
                                            path.move_to(a[0], a[1]);
                                        }
                                        path.line_to(b[0], b[1]);
                                        drawing = true;
                                    }
                                    a = b;
                                }
                            }
                            if let Some(path) = path.finish() {
                                if outside(&path, stroke + casing) {
                                    continue;
                                }
                                let mut draw = |colour, brush: &Paint<'_>, width| {
                                    if let Some(mesh) = &mut self.vector
                                        && !mesh.path(&path, colour, width)
                                    {
                                        self.vector = None;
                                    }
                                    self.image.stroke_path(
                                        &path,
                                        brush,
                                        &Stroke {
                                            width,
                                            line_join: tiny_skia::LineJoin::Round,
                                            line_cap: tiny_skia::LineCap::Round,
                                            ..Default::default()
                                        },
                                        transform,
                                        Some(&mask),
                                    );
                                };
                                if bridge {
                                    let outline = mix(palette.land, palette.roads, 0.24);
                                    draw(outline, &paint(outline), stroke + casing);
                                }
                                draw(c, &fill, stroke);
                            }
                        }
                        MvtGeometry::Polygon(polygons) => {
                            for poly in polygons.polygons() {
                                for contour in poly.iter_contours() {
                                    if name == "buildings"
                                        && layers.tagged_heights
                                        && self.outlines.len() < 128
                                        && let Some(metres) = f
                                            .properties
                                            .get("height")
                                            .and_then(|h| h.to_string().parse::<f64>().ok())
                                            .filter(|h| (0.1..=1200.).contains(h))
                                    {
                                        let mut ring = Contour::iter_points(contour)
                                            .take(258)
                                            .map(location)
                                            .collect::<Vec<_>>();
                                        if (3..=257).contains(&ring.len()) {
                                            if ring.first() != ring.last() {
                                                ring.push(ring[0]);
                                            }
                                            let centre = ring
                                                .iter()
                                                .fold([0f32; 2], |[x, y], p| [x + p[0], y + p[1]])
                                                .map(|t| t / ring.len() as f32);
                                            if centre.iter().all(|v| (0.0..256.).contains(v)) {
                                                self.outlines
                                                    .push(HeightOutline { metres, path: ring });
                                            }
                                        }
                                    }
                                    if self.vector.is_some() {
                                        let mut sides = 15u8;
                                        for p in Contour::iter_points(contour) {
                                            let [x, y] = location(p);
                                            sides &= u8::from(x < -1.)
                                                | u8::from(y < -1.) << 1
                                                | u8::from(x > size[0] as f32 + 1.) << 2
                                                | u8::from(y > size[1] as f32 + 1.) << 3;
                                            if sides == 0 {
                                                break;
                                            }
                                        }
                                        if sides != 0 {
                                            continue;
                                        }
                                    }
                                    for (i, p) in Contour::iter_points(contour).enumerate() {
                                        let [px, py] = location(p);
                                        if i == 0 {
                                            path.move_to(px, py)
                                        } else {
                                            path.line_to(px, py)
                                        }
                                    }
                                    path.close();
                                }
                            }
                            if let Some(path) = path.finish() {
                                if outside(&path, 0.) {
                                    continue;
                                }
                                if let Some(mesh) = &mut self.vector
                                    && !mesh.path(&path, c, 0.)
                                {
                                    self.vector = None;
                                }
                                self.image.fill_path(
                                    &path,
                                    &fill,
                                    FillRule::EvenOdd,
                                    transform,
                                    Some(&mask),
                                );
                            }
                        }
                        _ => (),
                    }
                }
            }
        }
        Ok(())
    }
}

#[test]
fn stonehenge_starts_on_mapped_grassland_at_street_zoom() {
    let tile = Tile {
        z: 14,
        x: 8108,
        y: 5472,
    };
    let palette = Palette {
        water: [22, 65, 117, 255],
        land: [16, 20, 21, 255],
        roads: [90, 100, 120, 255],
        nature: [31, 60, 45, 255],
        ink: [242, 242, 255, 255],
    };
    let patch = Frame::ground(
        tile,
        4,
        [14, 0],
        crate::samples::earth("osm", tile).unwrap(),
        palette,
        SurfaceLayers::default(),
    )
    .unwrap();
    let grass = u32::from_le_bytes(palette.nature);
    let count = (133..154)
        .flat_map(|y| (41..62).map(move |x| y * 256 + x))
        .filter(|&i| patch.pixels[i] == grass)
        .count();
    assert!(count > 220);
}

#[test]
fn a_street_patch_uses_the_same_building_shapes_as_the_whole_tile() {
    let tile = Tile {
        z: 14,
        x: 5863,
        y: 9626,
    };
    let cache = GroundCache::default();
    let source = cache
        .parse(crate::samples::earth("osm", tile).unwrap())
        .unwrap();
    let palette = Palette {
        water: [22, 65, 117, 255],
        land: [16, 20, 21, 255],
        roads: [90, 100, 120, 255],
        nature: [31, 60, 45, 255],
        ink: [242, 242, 255, 255],
    };
    let layers = SurfaceLayers {
        tagged_heights: true,
        ..Default::default()
    };
    for near in [[0, 5], [10, 2]] {
        let close = Frame::from_ground(tile, 4, near, &source, palette, layers, 2).unwrap();
        assert!(
            !close.mesh.indices.is_empty(),
            "missing ground mesh for {near:?}"
        );
    }
    let q = [8, 9];
    let indexed = Frame::from_ground(tile, 4, q, &source, palette, layers, 1).unwrap();
    let n = source
        .data
        .layers
        .iter()
        .find(|layer| layer.name == "buildings")
        .unwrap()
        .features
        .len();
    let streets = &source
        .data
        .layers
        .iter()
        .find(|l| l.name == "streets")
        .unwrap()
        .features;
    let ramp = streets
        .iter()
        .find(|f| flag(f, "link") && kind(f) == "primary")
        .unwrap();
    let deck = streets
        .iter()
        .find(|f| flag(f, "bridge") && kind(f) == "primary")
        .unwrap();
    assert!(road_scale(ramp, 1) < road_scale(deck, 1) && road_scale(deck, 1) < 1.);
    let nearby = source.footprints.get().unwrap().query(4, q);
    assert!(!nearby.is_empty() && nearby.len() < n / 10);
    let all = GroundSource {
        data: source.data.clone(),
        footprints: OnceLock::from(Footprints {
            cells: vec![Vec::new(); 256],
            large: (0..n as u32).collect(),
        }),
    };
    let flat = Frame::from_ground(tile, 4, q, &all, palette, layers, 1).unwrap();
    assert!(indexed.pixels == flat.pixels);
    assert_eq!(indexed.outlines.len(), flat.outlines.len());
    assert_eq!(indexed.mesh.indices, flat.mesh.indices);
    assert!(indexed.mesh.vertices == flat.mesh.vertices);
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.stats.alive.store(false, Ordering::Relaxed);
    }
}
