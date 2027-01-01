# Earth sample tiles

The offline globe uses the July 2004 [Blue Marble Next Generation mosaic with topography and bathymetry](https://science.nasa.gov/earth/earth-observatory/blue-marble-next-generation/base-topography-bathymetry/) from NASA Earth Observatory. The JPEG is identical to the [browser prototype's asset](../../../../institute/facade/SOURCES.md).

These offline XYZ samples come from the existing [Park Facade collection](../../../../institute/facade/SOURCES.md). The WebP and gzip payloads have been extracted without re-encoding. Longitude and latitude use WGS 84. Data uses Web Mercator tiles.

| Prefix | Tileset | Content and attribution |
| --- | --- | --- |
| sat | satellite-raster | WebP imagery via [VersaTiles sources](https://versatiles.org/sources/). Includes Copernicus [Sentinel-2 Global Mosaic](https://s2gm.land.copernicus.eu/) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) and NASA imagery. The viewer blends and reprojects it for display. |
| dem | elevation-raster | WebP Terrarium digital elevation data via [© Mapterhorn and its contributors](https://mapterhorn.com/attribution/). |
| osm | osm-vector | Vector tile data © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright) under [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/). The native renderer uses the mapped footprints and names. |
