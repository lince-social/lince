# Scale

Press **Alt + E**, open **Sand store** and search for **Scale.sandbox**. Next to **Scale**, choose the **eye** for a temporary visit. The **copy with a plus** icon adds a private copy to your workspace list and opens it. Leave edit mode to move around. To start from the directory, use **Review a workspace folder** and choose **Create private copy**.

![Nine views of the same scene from the cosmic web down to the ball](Preview.png)

This preview shows the geometry without the navigation controls or interactive panels.

For two desktop views, compare the [opening scene](previews/universe.png) with the [millimetre inlay after restarting Lince](previews/reopened.png). The [round trip](../../../crates/interface/cases/scale-workspace.case) saves **Ball return**, visits the Sun and returns to a camera distance of 2.600 mm. The [relaunch check](../../../crates/interface/cases/scale-workspace-reopen.case) finds that destination on the last page.

## Try a round trip

1. Choose **Destinations** or use **Next** to leave the cosmic web. Drag to orbit while moving. Scroll to change the distance, or use **Stop** anywhere. Click a destination label to fly to something too small to pick directly. Use **Grids** to hide labels.
2. Pick the Moon, then fly to Earth. Follow the same approach from South America to Porto Alegre. Use **Walk / fly** and the arrow keys to look around. With the scene focused, use **W A S D** to move and **Q E** for height in flight.
3. Walk through the open door. Count the inlays on the table’s ball using either counter. The table and wall share one local note. Click a shape to see its largest dimension, then **Focus** or press Enter.
4. Use **Edit → Save destination** at the middle inlay. Leave for the Sun, then choose the saved view on the last page. Try changing the dimensions of a table leg and undoing that edit. Workspace edit mode reveals a separate editable field notebook.
5. Select the tabletop, enable **Grids → Local metric**, then choose **Edit → Add box**. Click a grid intersection to place the new shape. Use **Apply** to change its dimensions or orientation. The grid follows the selected object.
6. Return to Porto Alegre and select a city block or a point on the surrounding ridges. Use **Edit → Raise** or **Lower** to change that height sample.

## Authoring

The complete source is [Workspace.lingua](Workspace.lingua). All required data travels inside the definition. Moving or deleting this folder after importing leaves the copy intact.

- Positions, full dimensions, offsets and camera distances are in metres. Angles are degrees in pitch, yaw, roll order. Positive pitch looks down. Every node is a reference frame. Parent, destination, selection and note references are zero-based indexes. Append children after their parents. Frame zero is the root.
- A surface position gives geodetic latitude, east longitude and height. Its axes point east, up and south. The ellipsoid’s local Y axis passes through its poles. Size values are diameters. A local offset is applied in the surface frame.
- Terrain and block fields store rows of height samples along local Z. Columns follow X. A value of 0 is the base elevation and 255 reaches the full Y dimension. Terrain connects neighbouring samples with triangles. A block field uses one solid column per nonzero sample.
- Colours are decimal RGB integers. The inline land texture stores scan lines from north to south, with pairs of longitude boundaries from 0 to 65535 spanning −180° to +180°. The model uses analytic solids and deterministic particle distributions. The tilt, colours, light, atmosphere and orbital phases are editable.
- The scene is a distance comparison. Stars, galaxy structure and the cosmic web are illustrative samples. Planet positions use representative orbital distances at invented phases, without ephemerides. The Sun, planets, Moon and local ellipsoid use approximate physical sizes.

## Credits and coverage

- Solar System dimensions and distances follow [NASA’s planet comparison](https://science.nasa.gov/solar-system/planet-sizes-and-locations-in-our-solar-system/) and [Moon facts](https://science.nasa.gov/moon/facts/). The outer extent is approximately 93 billion light years across.
- Earth uses WGS 84 radii. The land mask was sampled from Lince’s bundled [Natural Earth 1:110m land](https://github.com/nvkelso/natural-earth-vector/blob/master/geojson/ne_110m_land.geojson), public domain. It is for a global overview.
- The Porto Alegre sample uses an approximate anchor in [Parque Farroupilha](https://pt.wikipedia.org/wiki/Parque_Farroupilha), near 30.036° S, 51.2176° W. The local geography, vegetation, buildings, street and paths are an original model for exploring scale. They are unsuitable for navigation or property identification.
- Scene and sampling date 2026-12-30. Models, colours, room contents and example notes were authored for this preset.
