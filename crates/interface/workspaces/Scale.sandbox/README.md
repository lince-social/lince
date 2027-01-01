# Scale

A fresh interactive desktop starts on foot at the Stonehenge coordinates in Scale. Existing desktops keep their workspaces. To add Scale there, open **Alt + E → Sand store**, search for **Scale.sandbox**, and choose **Add Scale to my workspaces**. The eye opens a temporary preview. Leave edit mode to navigate.

## First walk

1. Click the ground to focus. Drag to look, use **W A S D** to move, hold **Shift** to speed up and press **Space** to jump. The walking camera stays 1.68 m above the terrain. The position label shows the current coordinates. The Stonehenge stop is a geographic location. The map data does not include a 3D reconstruction of the monument.
2. Walk through the doorway, click its label or face the opening and press **F**. In Square, select **Return to Scale**. The return control sits at the arrival point. The initial link uses workspace IDs. A separately imported copy resolves the name Square on first entry and can create it if missing.
3. Reveal the bottom-left workspace controls. Choose **Fly**, then use **Q** and **E** for height. **Slower** and **Faster** change movement speed. Select **Orbit** or turn the wheel to zoom. Use **Layers** to adjust look sensitivity.
4. Open **Layers → Porto Alegre** for the area near 30.047° S, 51.17429° W. **City** shows mapped streets with optional names, places, footprints and heights. Only footprints with positive height tags can have walls. **Terrain** shows imagery. Toggle **Relief** independently for an ellipsoid or elevation. **Fog** starts off. **Auto** follows the horizon and **500 m** through **100 km** set distance budgets.
5. Choose **Street** to raise the display limit to z18. City detail above z14 comes from drawing smaller areas of the same vector tiles. Imagery and heights have a z12 ceiling. **Enable visible downloads** permits requests for this visit, subject to Map settings. Providers can infer the region being viewed. **Use local data only** stops new network requests. Offline coverage is limited to the [samples](../../../map/data/earth/README.md) and local data.
6. In **Layers**, choose **Streets** or **Photo** and click the ground to change a patch. **Raise** and **Dig** change height. **Undo last stroke** removes the last brush action. **Floor · Topology editor** opens the existing floor tools. Their origin is the workspace’s `floor_origin`, in latitude and longitude. One hundred floor units correspond to one metre.
7. In **Scale → Edit**, select **Room** and click the ground. Move into the hinged door or click the door or ball up close. Walls stay fixed. **Reset motion** resets the active simulation. **Add box**, **Add ball** and **Add counter** also use ground placement when the local grid is off.

## Make a portal

Open **Portals → New here** while looking at the ground. Choose a local workspace or enter the workspace ID and Organ. A blank Organ means local. For a flat destination enter X and Y in canvas units and leave Z at zero. For another local globe enter latitude, longitude and clearance in metres. Width and height are metres, heading is degrees. Enter three space-separated values on each row, then **Save**.

**Reveal** sets how close you need to be to see the preview. **Radius** bounds the part of the destination it can show. **Depth** accepts 0 for a frame, 1 for nearby placements, or 2 for an additional local level. Local Earth links show a perspective view of anchored objects and cached ground. Flat or hosted destinations show placement outlines. A remote preview requires **Allow nearby previews this session**. Reopen the same door and choose **Stop nearby previews** to withdraw permission. Crossing a remote door asks before joining the hosted replica.

In a regular 3D workspace, use a Position Area's **Destination** field. Enter `workspace ULID X Y Z` to travel locally, or `organ HOST WORKSPACE X Y Z` for a hosted workspace. Use the same host and workspace IDs as Sync. A hosted area asks before connecting and shows the replica centered on X and Y. The replica is flat, so use zero for Z. **Return to workspace** closes the visit. Dragging an object into this area never sends it to another Organ.

## Show a delivery

In a Transfer with transport promises, choose a promise and enable **In dashboard**, **On Earth** or both. **Locate on Earth** takes you to the first available stop. **Follow** requests a current precise fix for the selected promise’s record, falling back to its party or the transfer when a record ID is missing. Turn it off to end that subscription. Stop addresses stay separate. **Route via configured provider** shares the ordered coordinates with the configured router. The command requires one unambiguous precise point per stop. The projection belongs to the open panel.

## Tour and saved views

![Tour from the cosmic web to a ball](Preview.png)

The older [Universe](previews/universe.png) and [millimetre](previews/reopened.png) captures show the authored tour. Open **Scale → Destinations** to browse it, use **[** and **]** to step, or **Home** for the Universe. **Stop** interrupts a transition. The studio and table are illustrative. Click an object and press **Enter** to focus. Use **Scale → Edit → Save destination** to bookmark the view. The [round trip](../../cases/scale-workspace.case) and [reopen](../../cases/scale-workspace-reopen.case) replays cover saving and reopening.

## Authoring

The authored scene lives in [Workspace.lingua](Workspace.lingua). Import copies that definition. Map samples ship with the application. Downloaded tiles stay in the map cache.

- Positions, full dimensions, offsets and camera distances are in metres. Angles are degrees in pitch, yaw, roll order. Positive pitch looks down. Every node is a reference frame. Parent, destination, selection and note references are zero-based indexes. Append children after their parents. Frame zero is the root.
- A surface position gives geodetic latitude, east longitude and height. Its axes point east, up and south. The ellipsoid’s local Y axis passes through its poles. Size values are diameters. A local offset is applied in the surface frame.
- Terrain and block fields store rows of height samples along local Z. Columns follow X. A value of 0 is the base elevation and 255 reaches the full Y dimension. Terrain connects neighbouring samples with triangles. A block field uses one solid column per nonzero sample.
- Colours are decimal RGB integers. The inline land texture stores scan lines from north to south, with pairs of longitude boundaries from 0 to 65535 spanning −180° to +180°. The model uses analytic solids and deterministic particle distributions. The tilt, colours, light, atmosphere and orbital phases are editable.
- The scene is a distance comparison. Stars, galaxy structure and the cosmic web are illustrative samples. Planet positions use representative orbital distances at invented phases, without ephemerides. The Sun, planets, Moon and local ellipsoid use approximate physical sizes.

## Credits and coverage

- Solar System dimensions and distances follow [NASA’s planet comparison](https://science.nasa.gov/solar-system/planet-sizes-and-locations-in-our-solar-system/) and [Moon facts](https://science.nasa.gov/moon/facts/). The outer extent is approximately 93 billion light years across.
- Earth uses WGS 84 radii. The land mask was sampled from Lince’s bundled [Natural Earth 1:110m land](https://github.com/nvkelso/natural-earth-vector/blob/master/geojson/ne_110m_land.geojson), public domain. It is for a global overview.
- The Porto Alegre sample uses an approximate anchor in [Parque Farroupilha](https://pt.wikipedia.org/wiki/Parque_Farroupilha), near 30.036° S, 51.2176° W. The original model of the park and studio is marked as a diorama. The Earth map excludes those illustrative buildings and hills. They are unsuitable for navigation or property identification.
- Scene and sampling date 2026-12-30. Models, colours, room contents and example notes were authored for this preset.
