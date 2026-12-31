# Park Facade data and credits

The offline samples are deliberately small. The same decoder and georeferencing are used for local and requested tiles. The service can change its coverage. Dates, resolution and accuracy vary by source.

## Local assets

- The planet in `assets/maps.js` is a downsampled July 2004 [Blue Marble Next Generation mosaic with topography and bathymetry](https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/base-topography-bathymetry/), NASA Earth Observatory. [Original image](https://assets.science.nasa.gov/content/dam/science/esd/eo/images/bmng/bmng-topography-bathymetry/july/world.topo.bathy.200407.3x5400x2700.jpg).
- The sky, grass, lichen, moss and rock normals use resized and compressed [Farm Field PureSky](https://polyhaven.com/a/farm_field_puresky), [Grass Ground](https://polyhaven.com/a/grass_ground), [Lichen Rock](https://polyhaven.com/a/lichen_rock) and [Mossy Rock](https://polyhaven.com/a/mossy_rock) from Poly Haven under [CC0](https://polyhaven.com/license).
- The stone circle, vegetation and paths in the meadow are procedural illustrations. See [English Heritage on Stonehenge](https://www.english-heritage.org.uk/visit/places/stonehenge/history-and-stories/description/) for the landmark. The illustration is approximate and the surrounding landscape is fictional.

## Map tiles

[VersaTiles sources](https://versatiles.org/sources/) and [tileset specifications](https://docs.versatiles.org/basics/tilesets.html) identify the underlying providers. The small examples in `samples/` use the same XYZ tile coordinates as the hosted layers. For a file named `kind-z-x-y.js`, the original URL is `https://tiles.versatiles.org/tiles/{tileset}/{z}/{x}/{y}`. Each file contains the base64 payload in a script wrapper so it can load from a local tab.

| Prefix | Tileset | Content and attribution |
| --- | --- | --- |
| sat | satellite-raster | WebP imagery via [VersaTiles sources](https://versatiles.org/sources/). Includes Copernicus [Sentinel-2 Global Mosaic](https://s2gm.land.copernicus.eu/) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) and NASA imagery. The viewer blends and reprojects it for display. |
| dem | elevation-raster | WebP Terrarium digital elevation data via [© Mapterhorn and its contributors](https://mapterhorn.com/attribution/). |
| osm | osm-vector | Vector tile data © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright) under [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/). The wrapper uses gzip. City styles mapped geometry and labels locally. Building outlines are displayed flat on the active surface. |

The Porto Alegre example covers the [reference area](https://www.openstreetmap.org/#map=15/-30.04740/-51.17429) with eight local vector tiles at zoom 14, columns 5861 through 5864 and rows 9626 and 9627. The tiles contain 94,045 building features, 231 with positive height values. Counting each feature ID once across tile boundaries gives 88,786 IDs, of which 220 (0.25%) have a positive height. This measures height availability in the sample only. [VersaTiles](https://github.com/versatiles-org/planetiler-shortbread/blob/main/docs/extensions.md#3d_buildings) can derive height from a floor count at 3.66 m per level when an explicit height is missing.

OpenStreetMap records [outlines and additional 3D attributes](https://wiki.openstreetmap.org/wiki/Simple_3D_buildings) separately. City draws mapped footprints flat and redraws them at closer scales. It never invents missing buildings or heights. Symbols indicate selected mapped places such as hospitals. They do not represent a survey of physical street signs.

The browser requests missing visible tiles from VersaTiles automatically. Requests contain the source, zoom, column and row, which reveal the geographic area in view. The demo uses imagery and elevation up to zoom 12 and street vectors up to zoom 14. It redraws those vectors more finely as you descend. The map data and detail available at each zoom vary by location. The room in Edit is a user-placed physics experiment and is separate from all map data.

Turn off **Earth layers → Map access → Stream visible tiles** to remember a local-only preference in this browser. Add `?offline` before the URL fragment to start a tab without remote map requests. Observe the [hosted service terms](https://versatiles.org/terms/), including attribution, traffic limits, backing off on 429 and the notification request for app or server use. For offline regions or native distribution, evaluate [downloadable packages](https://download.versatiles.org/) or another approved provider. The hosted demo service has no uptime guarantee.

## Browser runtime

The [vendored licences](vendor/LICENCES.txt) cover Three.js 0.180.0, its embedded Earcut 3.0.1, @mapbox/vector-tile 2.0.4, @mapbox/point-geometry 1.1.0 and pbf 4.0.1. The entry file is [exports.mjs](vendor/exports.mjs). To reproduce the runtime, copy that file to an empty temporary directory and run the following there.

```sh
npm install --no-save --ignore-scripts three@0.180.0 @mapbox/vector-tile@2.0.4 @mapbox/point-geometry@1.1.0 pbf@4.0.1 esbuild@0.25.11
./node_modules/.bin/esbuild exports.mjs --bundle --minify --format=iife --global-name=THREE --legal-comments=none --outfile=engine.js
```

Compare with `vendor/engine.js` before replacing it. Keep the licence notices with the bundle.
