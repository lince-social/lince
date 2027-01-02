# Earth

A fresh interactive desktop starts on foot at the Stonehenge coordinates in Earth. Existing desktops keep their workspaces. To add Earth there, open **Alt + E → Sand store**, search for **Earth.sandbox**, and choose **Add Earth to my workspaces**. The eye opens a temporary preview. Leave edit mode to navigate.

## First walk

1. The top-right corner shows map credits for six seconds when Earth opens. Move the pointer back to that corner or focus **Earth settings** for coordinates, clearance, credits and license links. The starting point is at the Stonehenge coordinates. The bundled data does not contain a surveyed monument model.
2. Face the Square doorway and step sideways. You can see around the frame into the room. Walk through, press **F** or click the label. Turn around inside Square and walk back through the opening, or face Earth and press **F**. A new Square includes a bench, console and working wall clock. An imported Earth uses your existing Square if available and leaves its contents alone.
3. Reveal the bottom-left controls to switch between **Walk**, **Fly** and **Orbit** in 3D. Double-tap Space to switch between walking and flying. Space jumps on foot and climbs in flight. Q descends. Double-tap and hold forward for 3× speed until release. While moving, Shift increases speed by 20% and Ctrl decreases it by 20%. Both repeat every 300 ms, between 0.25× and 4× base speed. On a narrow screen the movement group wraps onto its own row.
4. Open **Earth settings → Layers** for **Adaptive**, **Terrain** or **City**, elevation, map features, fog and view distance. Go to **Porto Alegre**, **Stonehenge**, **Alps** or a latitude and longitude. Leave **Clearance m** empty for an orbit, enter 1.68 to walk or enter a greater distance to fly that many metres above the ground. To check the Porto Alegre streets from low flight enter `-30.03368`, `-51.15939` and `4`.
5. Choose **Street** to raise the display limit to z18. City detail above z14 comes from drawing smaller areas of the same vector tiles. Heights stop at z12. Terrain requests finer imagery up to z18 where the provider has coverage. It keeps the best available parent image as you zoom in. A Map source limit below z14 also caps imagery. **Enable visible downloads** sets the shared Map network preference. **Use local data only** turns it off. The panel lists cache limits and the tile hosts that can learn which region you are viewing. Offline coverage is limited to the [samples](../../../map/data/earth/README.md) and local data.
6. In **Layers**, choose **Streets** or **Photo** and click the ground to change a patch. **Raise** and **Dig** change height. **Tunnel** cuts a sloping passage under a solid roof. Set the heading before placing it. Its radius ranges from 12 to 48 m and each workspace supports 16 passages. **Undo last stroke** removes the last brush action. **Floor · Topology editor** opens the existing floor tools. Their origin is the workspace’s `floor_origin`, in latitude and longitude. One hundred floor units correspond to one metre.
7. In **Earth → Edit**, select **Room** and click the ground. Walk into the hinged door. Double-click the door or ball up close, or look at it and press **F**. Walls stay fixed. **Reset motion** resets the active simulation. **Add box**, **Add ball** and **Add counter** also use ground placement when the local grid is off.

## Network and local detail

Open **Earth settings → Layers** to choose which of **Roads**, **Photos** and **Heights** may download. These switches affect Earth requests. The Map Castle still manages the vector server, saved regions and archives. Use **Metered** to limit new requests to z12 for roads and z9 for imagery and relief. It is a manual setting. Saved, bundled and cached tiles can still show finer detail. **Use local data only** takes precedence.

View distance has Auto, 500 m, 5 km, 25 km and 100 km settings. Fog starts off. Enabling it changes the appearance without changing the download range. A high camera keeps enough coverage to reach the ground. The download controls apply to Earth views on this desktop. The selected style, map features, fog, view distance, alignment, speed, look sensitivity and preview preference follow the visitor. A change to ground elevation, a painted patch, an authored room or an entrance edits the workspace.

## Place a Sand

Open **Earth settings** to choose the alignment for new Sands. **Upright** faces a standing panel toward the viewer. **Ground** follows the contact normal and later height changes. **Free** preserves the authored rotation. The working plane supplies an additional height in workspace units. Aim at the ground before placing a Sand. A ray into the sky has no landing point.

The same placement is editable in both views. A vertical panel seen edge-on appears face up on the plan at its original size and heading. Its 3D rotation is preserved. **2D / 3D** switches to a plan around the ground in front of you. New Sands laid on the plan follow the surface by default. Switch back for the perspective view.

## Make a portal

Open **Earth settings → Portals → New here** while facing along the ground. Choose a workspace, or enter its ID and Organ. Leave Organ blank for a local destination. Set **Width · height · heading** in metres, metres and degrees. **Exit heading °** sets the direction you face when you walk straight through.

For a room on a flat floor, enter the centre of the threshold at floor level in **Arrival X Y Z**, in workspace units. Use an opening in the wall, with clear floor on the far side. At zero exit heading the room extends toward negative Y. The default door is 220 units wide and 300 high. An ordinary workspace opens in 3D even if you last used its plan view.

For a local globe enter latitude, longitude and clearance in metres. **This Earth** links two places on one globe. **Porto Alegre** fills a one-way shortcut into flight 24 metres above the city. Choose **Save** to apply the settings.

**Manual only** requires an explicit action. **Both sides** lets you approach either face of the entrance. **Return** adds a doorway at the destination. Turning off the return link makes the trip one-way.

**Reveal** sets the distance in metres at which a live view opens. **Radius** limits how far into the destination you can see, in canvas units for a flat workspace or metres for Earth. **Depth** accepts 0 for a closed view, 1 for the destination or 2 to include one more doorway. Move closer or sideways to change the view. In normal mode, visible components inside a local opening receive pointer input. Walking across preserves your position across the width of the doorway and rotates your direction of travel with the exit.

Hosted destinations use placement outlines. A remote preview requires **Allow nearby previews this session**. In Sync, the host can choose **Host-only previews** or **Let viewers preview doorways** and submit the policy. The optional `previewers` audience can further restrict the eligible viewers by actor or role. It grants no access by itself. Reopen the same door and choose **Stop nearby previews** to withdraw permission. Crossing a remote door asks before joining the hosted replica.

In a regular 3D workspace, use a Position Area's **Destination** field. Enter `workspace ULID X Y Z` to travel locally, or `organ HOST WORKSPACE X Y Z` for a hosted workspace. Use the same host and workspace IDs as Sync. A hosted area asks before connecting and shows the replica centered on X and Y. The replica is flat, so use zero for Z. **Return to workspace** closes the visit. Dragging an object into this area never sends it to another Organ.

## Show a delivery

In a Transfer with transport promises, choose a promise and enable **In dashboard**, **On Earth** or both. **Locate on Earth** goes to the selected stop, or the first available one. Selecting a numbered stop in the panel or double-clicking its ground marker updates the selection in both views. **Follow** requests a current precise fix for the selected promise’s record, falling back to its party or the transfer when a record ID is missing. Turn it off to end that subscription. Stop addresses stay separate. **Route via configured provider** shares the ordered coordinates with the configured router. The command requires one unambiguous precise point per stop. **Pin this journey** keeps it on Earth after you close the panel. The local desktop saves the source and up to 64 ordered record references. Reopening checks permission again and displays the stops that are still precise and available. Request a new road route explicitly. Live fixes and provider paths stay in memory. Choose **Layers → Remove pinned journey** to clear the pin.

## Tour and saved views

![Tour from the cosmic web to a ball](Preview.png)

The older [Universe](previews/universe.png) and [millimetre](previews/reopened.png) captures show the authored tour. Open **Earth settings → Destinations** to browse it. **Home** returns to Stonehenge. **Back** revisits a previous view and **Stop** interrupts a transition. The studio and table are illustrative. Use **Earth → Edit → Save destination** to bookmark the view. The [round trip](../../cases/scale-workspace.case) and [reopen](../../cases/scale-workspace-reopen.case) replays cover saving and reopening.

## Native checks

The [Square round trip](../../cases/scale-portal.case) enters the room, waits for the Earth controls to unload, turns around and returns with **F**. It also checks the two Porto Alegre styles. The [Earth link](../../cases/earth-portal.case) opens a view of Porto Alegre from Stonehenge and flies into it. The [orbit replay](../../cases/earth-orbit.case) follows the same Earth from the global view through South America, Brazil and Rio Grande do Sul to Porto Alegre. The [geographic replay](../../cases/earth-regions.case) visits four typed destinations including a 7.8 km descent and a low pass beyond the sample area. It then compares two ranges and fog settings in the Alps. The [surface replay](../../cases/earth-brush.case) paints a 1 km photo patch across Porto Alegre, raises the terrain and checks the undo controls for both changes. The [clock](../../cases/earth-placement.case), [edit and undo](../../cases/earth-edit.case) and [flight](../../cases/earth-taps.case) replays exercise the ordinary workspace tools. The [flat workspace](../../cases/earth-ordinary.case) and [narrow toolbar](../../cases/earth-controls.case) cases run the same controls away from Earth.

## Authoring

The authored scene lives in [Workspace.lingua](Workspace.lingua). Import copies that definition. Map samples ship with the application. Downloaded tiles stay in the map cache.

- Positions, full dimensions, offsets and camera distances are in metres. Angles are degrees in pitch, yaw, roll order. Positive pitch looks down. Every node is a reference frame. Parent, destination, selection and note references are zero-based indexes. Append children after their parents. Frame zero is the root.
- A surface position gives geodetic latitude, east longitude and height. Its axes point east, up and south. The ellipsoid’s local Y axis passes through its poles. Size values are diameters. A local offset is applied in the surface frame.
- Terrain and block fields store rows of height samples along local Z. Columns follow X. A value of 0 is the base elevation and 255 reaches the full Y dimension. Terrain connects neighbouring samples with triangles. A block field uses one solid column per nonzero sample.
- Add up to eight measured height grids in `globe.surveys`. Each grid declares `source`, `licence`, `acquired`, `centre` in latitude and longitude, `pitch_m` from 0.05 to 100 metres and `size` as width and height from 3 to 257. Supply `msl_m` in metres above mean sea level with one sample per point. Rows run north to south and columns west to east. The outer cell blends into the surrounding surface.
- Colours are decimal RGB integers. The ellipsoid uses the bundled [Blue Marble mosaic](../../../map/data/earth/README.md) as its global fallback. The model uses analytic solids and deterministic particle distributions. The tilt, colours, light, atmosphere and orbital phases are editable.
- The scene is a distance comparison. Stars, galaxy structure and the cosmic web are illustrative samples. Planet positions use representative orbital distances at invented phases, without ephemerides. The Sun, planets, Moon and local ellipsoid use approximate physical sizes.

## Credits and coverage

- Solar System dimensions and distances follow [NASA’s planet comparison](https://science.nasa.gov/solar-system/planet-sizes-and-locations-in-our-solar-system/) and [Moon facts](https://science.nasa.gov/moon/facts/). The outer extent is approximately 93 billion light years across.
- Earth uses WGS 84 radii. The land mask was sampled from Lince’s bundled [Natural Earth 1:110m land](https://github.com/nvkelso/natural-earth-vector/blob/master/geojson/ne_110m_land.geojson), public domain. It identifies the original tour body. The native overview displays the [NASA Blue Marble mosaic](../../../map/data/earth/README.md).
- The Porto Alegre sample uses an approximate anchor in [Parque Farroupilha](https://pt.wikipedia.org/wiki/Parque_Farroupilha), near 30.036° S, 51.2176° W. The original model of the park and studio is marked as a diorama. The Earth map excludes those illustrative buildings and hills. They are unsuitable for navigation or property identification.
- Scene and sampling date 2026-12-30. Models, colours, room contents and example notes were authored for this preset.
