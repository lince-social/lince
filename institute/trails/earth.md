# Earth and the shared workspace

**Implementation plan · 1 January 2027** · [Current Rust baseline](#what-runs-in-rust) · [Workspace scenarios](workspace.md#scale-native) · [Browser reference](../facade/index.html)

Extend the existing Stage camera, Scene coordinates and placement tools for every workspace. Earth supplies a curved surface, local vertical, geographic conversions and map data. A fresh Earth opens in 3D at Stonehenge. Switching to 2D looks down at the same scene. A clock placed beside the road stays beside the road.

Keep movement at the right end of the normal bottom-left controls in every 3D workspace. Reveal the Earth component from the top-right corner for map configuration and readings. Draw the map itself, including its names and symbols, on the ground.

[Workspace](#shared-workspace) · [Controls](#controls-and-movement) · [Earth panel](#earth-component) · [Globe](#photographic-globe-and-streaming) · [City](#ground-level-city-map) · [Floor](#merge-the-floor-editor-into-earth) · [Transfers](#a-journey-with-two-views) · [Portals](#position-areas-across-workspaces-and-organs) · [Verification](#acceptance-runs) · [Design notes](#native-ownership-and-lifetime)

## Shared workspace

### One camera and coordinate system

- [ ] Record the current 2D and 3D behavior of a normal workspace before changing Stage.
- [ ] Use the existing [Stage view](../../crates/stage/src/stage/spatial/camera.rs) for camera, focus, input, picking, clipping and depth on each output.
- [ ] Extend the existing workspace surface query to return position, local up, gravity, ground height, contact normal and surface revision.
- [ ] Keep the standard plane and its existing units as the default surface for ordinary workspaces.
- [ ] Supply Earth through that query using the same scene transforms and local frames as any other surface.
- [ ] Convert geographic input to the shared frame at the boundary. Keep one authoritative pose per placement.
- [ ] Rebase near the camera without moving objects, changing velocities or disturbing joints.
- [ ] Route saved views, guided travel, selection and history through Stage.
- [ ] Remove the [viewport-sized item and private camera](../../crates/interface/src/workspace/space.rs), its separate input loop and its own camera persistence.
- [ ] Make right-drag, Edit and resize keep Earth as the workspace floor.
- [ ] Rename the seeded workspace, sandbox, store entry, guides and replay labels to **Earth**. Keep the astronomy tour as a destination.
- [ ] Start a fresh Earth on foot near 51.1789° N, 1.8262° W, with the Stonehenge site ahead and the Square doorway nearby.
- [ ] Restore the last view on ordinary reopen. Use the authored arrival for a portal visit.

### Place and edit ordinary Sands

- [ ] Cast the pointer ray through the active view and place the Sand at the hit on the visible surface.
- [ ] Show the placement preview at its actual size and angle. Report a missed hit without creating a screen pin.
- [ ] Support upright, surface-aligned and freely rotated placements with an explicit height offset.
- [ ] Reserve screen placement for explicit pins and workspace controls.
- [ ] Draw world items at physical size with perspective, shared depth, horizon culling and distance-based detail.
- [ ] Use the same transform for drawing, selection, clicking through to a Sand and dragging its edit handles.
- [ ] Restore normal move, resize, rotate, pin, unpin, delete, undo and redo operations on Earth.
- [ ] Trace the black rectangle beside the clock and remove any stray draw or hit target on move, hide and delete.
- [ ] Make 2D a top-down view about the current ground focus. Project each placement with its saved orientation and size.
- [ ] Keep the same item IDs, selection, edits and anchors through 3D → 2D → 3D, save, reopen and sync.
- [ ] Avoid running a full perspective scene behind the 2D view. Reuse the normal flat rendering path where possible.

## Controls and movement

### Bottom-left controls in every workspace

- [ ] Restore the original [toolbar](../../crates/workspace/src/toolbar.rs) order and remove the Earth-specific controls inserted ahead of it.
- [ ] Append **Walk** and **Fly** on the right in 3D. Keep **Orbit** and a compact speed control in that group.
- [ ] Measure the visible controls when sizing the strip, including optional indicators and notifications.
- [ ] Collapse secondary settings first on narrow screens. Keep the original controls reachable without scrolling past movement buttons.
- [ ] Make grouped and split controls show the active Stage mode and speed after keyboard, pointer or portal changes.
- [ ] Hide 3D movement in 2D and preserve the ordinary flat navigation shortcuts.

### Shared input

- [ ] Recognize two distinct **Space** presses as one Walk ↔ Fly toggle in the focused 3D view.
- [ ] Keep a single **Space** press responsive for jumping in Walk.
- [ ] Hold **Space** to climb along local up in Fly. Release to hover and retain a descent binding.
- [ ] Double-tap the bound forward action (**W** by default) in either mode to go fast while the second press is held.
- [ ] Return to the chosen speed on release. Keep Shift boost available without multiplying two boosts together.
- [ ] Detect presses and releases in [Stage input](../../crates/stage/src/input/camera3d.rs). Ignore key repeat and consume the toggle once.
- [ ] Clear tap history and movement on focus loss, mode changes, workspace switches and text entry. Leave typing in Sands alone.
- [ ] Keep the bindings remappable. Expose the same commands to pointer and accessibility controls.
- [ ] Preserve WASD, drag and arrow look, Q to descend, mouse capture and Escape to release it or cancel the current tool.
- [ ] Keep workspace switching, Edit, Help, zoom and focus accessible through their standard controls.

### Travel and zoom

- [ ] Use [the existing navigator](../../crates/stage/src/stage/spatial/navigate.rs) for walking, flying and orbiting on any surface.
- [ ] Walk along the local tangent with swept collision, wall sliding, slope limits and steps.
- [ ] Apply gravity toward Earth's centre when walking or falling. Keep ordinary workspace gravity unchanged.
- [ ] Fly relative to the gaze with a solid floor and continuous heading around the globe. Allow free flight away from a body.
- [ ] Keep position and heading when toggling modes. On leaving Fly, fall to safe support under gravity without snapping to ground.
- [ ] Handle missing terrain with the last safe support. Explain when walking has no usable surface.
- [ ] Normalize diagonals and use elapsed time, bounded acceleration, braking and capped physics substeps.
- [ ] Keep speed, sensitivity, reduced motion and optional mouse capture personal to the visitor.
- [ ] Orbit and zoom about the picked point. Keep the point under the cursor across changes of scale and detail.
- [ ] Remove automatic jumps to closer destinations during wheel zoom. Reserve travel to a destination for explicit actions.
- [ ] Keep double-click approaches interruptible. Offer an instant move for reduced motion. Preserve Back, Home, [view history](../../crates/world/src/scale/navigation.rs) and the round trip to the millimetre mark.

## Earth component

- [ ] Seed one Earth component below an invisible top-right triangle using the existing [corner reveal behavior](../../crates/workspace/src/lib.rs).
- [ ] Reveal it on hover or keyboard focus. Keep it open while the pointer or focus moves into the panel and close it on exit.
- [ ] Group map style, elevation, layers, paint, view distance, fog, detail, downloads and cache settings in the panel.
- [ ] Put geographic search, destinations, tour controls, grids, the scale ruler and links to the standard Floor and Position Area editors there.
- [ ] Move coordinates, height, ground clearance, coverage, source credits and license links inside the component.
- [ ] Remove the permanent position, coverage and credit boxes from the normal view. Check attribution requirements for every enabled source.
- [ ] Show the actual position and height reference. Keep orbit distance separate from altitude and clearance.
- [ ] Clear the Stonehenge label after leaving the site. Display coordinates when the current location has no known name.
- [ ] Keep changes to layers and settings independent of camera movement and selection.

## Photographic globe and streaming

### Continuous coverage

- [ ] Bundle a low-resolution, licensed photograph of the entire Earth and a useful offline Stonehenge region.
- [ ] Replace the illustrated land mask in normal Earth views, including high orbit and regions outside the samples.
- [ ] Keep the authored park and studio in the tour and out of real geography at every altitude.
- [ ] Cover poles, oceans, the date line and the transition from space to the atmosphere without blank patches.
- [ ] Refine the same globe from orbit to the street. Remove the abrupt change at the current regional altitude limit.
- [ ] Blend from photography into the themed City map as readable detail arrives. Use separate entry and exit thresholds to prevent flicker.
- [ ] Offer automatic transitions, photography only and City only. Keep smooth ground or real elevation independent of style.
- [ ] Retain the best available coverage through missing data, offline use and failed requests. Explain gaps inside the Earth component.
- [ ] Stitch adjacent geometry at different levels of detail and agree on edge heights, normals and texture samples.
- [ ] Eliminate blue sky cracks, dark seams, abrupt colour changes and shimmering at shallow viewing angles.
- [ ] Keep distance fog off by default. Let Auto or a 500 m to 100 km range control draw distance independently.
- [ ] Cull hidden patches and distant detail using the horizon, terrain, available depth and actual screen coverage.

### Fetch only what the view needs

- [ ] Recompute visible demand on movement at constant zoom, turning, zoom, field of view, resize, style changes and resume.
- [ ] Recheck the final stationary view after tile completions, retries and reconnects.
- [ ] Pick detail per visible patch using projected error, view angle, resolution and each source's actual limits.
- [ ] Prioritize ground underfoot and missing visible coverage, then detail near the gaze and along the direction of travel.
- [ ] Use a single map network preference. Automatically request missing visible tiles when access is enabled and respect local-only mode.
- [ ] Share requests and decoded data across views. Cancel obsolete requests and reject stale completions.
- [ ] Save permitted source tiles in the existing map cache under the active Lince data directory. Reuse them after restart.
- [ ] Expose permitted providers, metered access, saved regions, cache limits, source resolution and what location data leaves the device.
- [ ] Keep parent coverage visible until every replacement region is drawable. Avoid dropping textures after a fixed number of patches.
- [ ] Handle timeouts, rate limits and missing tiles separately. Retry temporary failures with backoff.
- [ ] Bound fetch, decode, upload, memory and disk use. Keep authored edits and anchors independent of cache eviction.

## Ground-level City map

- [ ] Reuse decoded OpenStreetMap vectors to draw roads and polygons at the current view resolution.
- [ ] Build continuous road joins and intersections across tile boundaries. Use mapped widths, paths and sidewalks where supplied.
- [ ] Drape streets, water, parks, land use, blocks and building footprints over the active ground.
- [ ] Lay street names along their road geometry with ground-relative rotation, perspective and depth testing.
- [ ] Place mapped names, symbols and signs on the ground. Remove the floating tooltip boxes and screen-facing labels.
- [ ] Suppress unreadable, duplicate, overlapping or occluded labels, including their hit targets. Check the whole label at grazing angles.
- [ ] Keep labels attached during motion, zoom, terrain edits, style changes and the transition into 2D.
- [ ] Expose separate controls for names, places, symbols, footprints and height data.
- [ ] Use only sourced geometry and documented heights. Leave missing heights flat and keep estimates distinguishable from measurements.
- [ ] Support registered local surveys or photogrammetry with explicit coverage, provenance and a single collision surface.
- [ ] Use Lince theme tokens for City geometry, names, routes and contrast. Keep photo colours intact.
- [ ] Let the user paint one source over another with feathered boundaries. Mask names and symbols with the underlying layer.

## Merge the Floor editor into Earth

- [ ] Apply existing Floor effects, topology formulas, sampled edits and dig or raise strokes in the same history.
- [ ] Store brush extent, orientation, falloff and height in the local frame. Recompute only affected patches and their borders.
- [ ] Publish one surface revision to rendering, picking, walking, collision, ground pins, map labels and routes.
- [ ] Keep a thin solid floor for normal edits. Allocate local volume only for caves or overhangs.
- [ ] Preserve edits across elevation changes, undo, cache clear, restart and shared sessions.
- [ ] Expose absolute height and ground following separately from fixed, hinged or free motion on ordinary placements.
- [ ] Extend the anchored room example to normal assemblies. Keep the house fixed, let its door swing and let a loose ball roll through.
- [ ] Preserve constraints, support and velocities across terrain refinement, local origin changes and sleep.

## A journey with two views

- [ ] Keep one authorized itinerary per Transfer selection and expose **In dashboard** and **On Earth** independently.
- [ ] Let a pinned Earth route survive a closed dashboard. Recheck access before restoring it.
- [ ] Resolve ordered stops from Protein records and leave gaps for missing, ambiguous or withheld locations.
- [ ] Request road routing only for permitted coordinates with explicit provider access.
- [ ] Draw selected legs and stops on the ground. Keep dashboard and Earth selections synchronized without stealing focus.
- [ ] Separate **Locate** and **Follow** from passive updates. Expire live fixes independently of the planned route.
- [ ] Release unused subscriptions and clear revoked geometry, labels and hit targets in every view.

## Position Areas across workspaces and organs

- [ ] Use the shared Position Area editor for Earth and ordinary workspaces, including local and hosted targets.
- [ ] Configure the influence volume, crossing direction, manual action, destination, arrival pose and optional reverse link.
- [ ] Seed a walk-through return in Square. Remap both ends for copied workspaces.
- [ ] Show the permitted destination and arrival on the entrance. Keep preview range and visible destination extent independent.
- [ ] Render through the visible aperture with destination depth, clipping and an authorized radius.
- [ ] Cap previews at two levels and stop cycles. Keep previews free of simulation, input, presence, calls and record actions.
- [ ] Authorize viewing, crossing, editing and record access separately at each hop. Clear previews on expiry or revocation.
- [ ] Sweep for fast crossings, suppress triggers during edits and rearm only after the traveller leaves the arrival area.
- [ ] Verify a safe landing and current permissions before handing off focus. Preserve the source view on failure.
- [ ] Suspend the old local view after a successful crossing. Preserve independent shared services and allow a safe return.

## Acceptance runs

Check off a task after its behavior is visible in the native desktop. Capture the same poses before and after the change. Use the [browser demo](../facade/index.html), [controls](../facade/README.md), [plan](../facade/PLAN.md) and [browser checks](../facade/smoke.cjs) as visual references. Choose native data structures and budgets from measurements.

### Shared behavior

- [ ] Place a clock at a doorway in a normal workspace and on Earth. Walk away, orbit, zoom out and look back. Verify distance, orientation, occlusion and the absence of black rectangles.
- [ ] Move and rotate that clock in 2D, select it in 3D, delete it, undo, save and reopen. Verify the same placement and hit area.
- [ ] Compare original and revised toolbar layouts on narrow, wide and high-density displays with notifications, voice and split controls enabled.
- [ ] Open the top-right Earth panel and dismiss it. Confirm that coordinates, height and credits appear only inside it and movement remains bottom-left.
- [ ] Test Space, double Space, held Space, double forward and release in both workspaces. Repeat with key repeat, remapping, typing, lost focus and a portal crossing.
- [ ] Replay at different frame rates. Compare stopping distance and drift with the demo's 1.68 m eye height, 3.45 m/s walk, 3× boost, 0.25–4× speed and 0.25–3× sensitivity.
- [ ] Run the [tour](../../crates/interface/cases/scale-workspace.case) and [restart](../../crates/interface/cases/scale-workspace-reopen.case) through the shared camera. Preserve the Redenção studio, 40 mm ball and 1 mm mark.

### Geography and motion

- [ ] Cold-start offline at Stonehenge, enter Square and return ten times. Confirm stable ground, one active controller and no stale input.
- [ ] Descend continuously from orbit to Porto Alegre at 30.04740° S, 51.17429° W. Track the same point under the cursor in both directions.
- [ ] Walk and fly at fixed zoom through 30.03760° S, 51.17380° W and 30.03368° S, 51.15939° W. Stop without scrolling and verify new blocks load.
- [ ] Reproduce the dark ground at 30.02088° S, 51.29152° W with 4 m clearance. Test with a cold cache, then revisit offline.
- [ ] Start 7.8 km above 29.9851° S, 51.1589° W. Check imagery, City, automatic transition and seams on descent.
- [ ] Repeat in an uncached city outside every sample. Interrupt a child download, turn away, return and verify the parent persists until replacement.
- [ ] Look along a street from walking height, across a slope and from above. Check names lie on the road and disappear behind the ridge.
- [ ] Paint across a tile edge, undo and switch between Light, Dark, Comfy Pink, Moss and a custom token. Verify unchanged geometry and no theme-triggered downloads.
- [ ] At 45.9765° N, 7.65825° E compare view distance and fog independently. Fog alone must leave demand unchanged.
- [ ] Change ground under a road. Walk across it, reopen, push the hinged door and roll the ball. Verify anchors and contact after a late elevation update.

### Connected features and resource use

- [ ] Exercise both Transfer views with two visitors, partial disclosure, a denied provider, a 64-stop route and an expired live fix.
- [ ] Test local and cross-organ entrances, denied and revoked access, blocked landings, two independent outputs and a stationary viewer.
- [ ] Test A → B → C → D and A → B → A. Verify no third preview request, hidden content, unintended joins or background simulation.
- [ ] Round-trip a private sandbox copy through Lingua. Check stable references, independent edits, an unfamiliar body and a tilted working plane.
- [ ] Run [map](../../crates/map/tests), [tile](../../crates/stage/tests/gated_gpu/tiles.rs), [globe](../../crates/stage/tests/gated_gpu/scale.rs), [sync](../../crates/engine/tests/workspace_sync.rs) and [transport](../../crates/transport/tests/workspace_live.rs) checks in Actions with deterministic provider and organ fixtures.
- [ ] Compare native captures with the demo at the same eye, heading, field of view and viewport. Include ground-level and oblique motion between samples.
- [ ] Measure the [performance contract](#performance-contract) on repeated trips in release builds. Check idle work and memory after the final stop.

## What runs in Rust

This baseline describes revision `5f0e9da73`. The shipped [sandbox](../../crates/interface/workspaces/Scale.sandbox/README.md) still uses its previous name. The [current host](../../crates/interface/src/workspace/space.rs) fills the viewport with a separate scene and saves its own camera. The [toolbar](../../crates/workspace/src/toolbar.rs) inserts navigation before the original controls while calculating its width from the original strip. The [component code](../../crates/interface/src/workspace/space/controls.rs) draws position, coverage and map names in screen coordinates.

| Path | Native implementation | Boundary to test or extend |
| --- | --- | --- |
| [Earth](../../crates/interface/src/workspace/space/earth.rs) | Camera-relative WGS 84 frames, a coarse global land mask, visible detail rings and ancestor fallback. Up to four requests per surface with 64 wanted keys and an 80-entry decoded cache. Samples work offline. New requests require enabling downloads. | The detailed surface covers Web Mercator latitudes up to about 85° and camera altitude up to 180 km. The patch budget can leave gaps outside sampled or cached areas. Source imagery and DEM stop at z12, OSM at z14. The City renderer rasterizes the vectors for display up to z18. |
| [City](../../crates/map/src/raster.rs) | Theme roles MapWater, MapGreen, MapRoad, MapBuilding, MapRoute and MapLive use existing token overrides. Independent names, places, footprints, optional walls from height tags, terrain and photo masks. | A height tag can be an estimate. Buildings without usable heights stay flat. Tagged walls have no inferred roofs. Street labels use sparse screen-space placement. There is no photogrammetry. The older authored park and studio are kept out of the geographic layer. |
| [Ground](../../crates/interface/src/workspace/space/objects.rs) | Floor effects evaluate in centimetres around a fixed geodetic origin. Surface strokes, camera clearance and ground anchors query the combined height. A room groups anchored walls, a revolute door and a dynamic sphere in an existing jointed rig. | Height fields allow digging without caves. A surface simulates one active group for up to 480 fixed steps per push. Moving bodies use local flat support. General Sands still use their original placement model. |
| [Journeys](../../crates/interface/src/workspace/space/journey.rs) | Transfer promises use the existing saved and live map feed. Choose the dashboard, Earth, or both. Explicitly request a road route from the configured provider. Ambiguous or approximate stops disable routing. Live fixes expire independently. | A panel owns its projection. One itinerary can be active per Earth view. A provider and disclosed records are needed for real road matching. Long route segments and narrow terrain occluders need more testing. |
| [Doors](../../crates/interface/src/workspace/space/portal.rs) | A swept segment detects crossing. A local link can land on the canvas or on another Earth. A flat return is a control at the arrival point. Remote preview is opt-in per session and checks the existing host policy. Joining uses the signed-in shared workspace replica after confirmation. | At most four openings draw previews. Flat destinations show up to 64 outlines. A local Earth destination projects cached ground and anchored objects through the opening with a second local level. It uses a lower detail mesh and never downloads tiles or starts physics for the preview. A remote preview has a 2.5 s lease, one level and no record payload. Remote entry displays the hosted replica. Full scene rendering across hosts, deeper scene interaction and a walk-through return on the flat canvas remain open. |
| Position Areas | A local area can target a workspace by ID and arrival XYZ. A hosted area offers the signed-in player a replica after confirmation. World-pinned placements are excluded from area pushes. | Hosted arrivals show a 2D neighborhood around X and Y. A remote crossing never transfers the contents of a Sand. |

## Native ownership and lifetime

| Owner | Reuse and proposed change |
| --- | --- |
| [Nucleus environment](../../crates/nucleus/src/canvas/declaration/environment.rs) and [Space](../../crates/nucleus/src/canvas/declaration/space.rs) | Extend the workspace declaration with a base, body definitions, named frames, entry pose, layer references and stable entrance IDs. Validate, merge and round-trip through Lingua and the sandbox importer. Keep nodes, destinations, notes, grids and lighting. |
| [Scene](../../crates/scene/src/model.rs) and [spatial operations](../../crates/scene/src/spatial.rs) | Keep the authored graph and undo history. Reference a frame in spatial placements and Areas. Add versioned operations for base changes, attachments, mask strokes and links. Persist IDs and edits, excluding streamed geometry. |
| [World](../../crates/world/src/scale/frame.rs) | Resolve reference frames, select terrain, evaluate surface queries and produce immutable draw and collision data. Use [existing tile workers](../../crates/world/src/tileset/pool.rs) under one budget. |
| [Stage](../../crates/stage/src/stage/spatial.rs) | Own the active view on each output. Draw sky, body, surface, routes and spatial items with shared depth. Composite portals at their aperture and the toolbar in screen space. Route picking through the same view. |
| [Map](../../crates/map/src/source.rs) and [Interface adapters](../../crates/interface/src/adapter/spaces/map/view.rs) | Reuse source settings, tile store, archives, routing and cancellation. Interface connects asynchronous map operations to World and to [Map Castle](../../crates/spaces/src/map/castle.rs). Stage receives bounded resources and handles. HTTP, SQL and image decoding stay off the render thread. |
| [Engine workspace sync](../../crates/engine/src/workspace_sync.rs), [transport](../../crates/transport/src/session/workspace.rs) and Protein | Authorize the visitor and each data projection. Deliver revisions and scoped updates. A reference to a workspace or record conveys no rights. |

**Persistence boundary.** Keep the authored entry pose and optional shared presentation choices in the document. Store current pose, mode, history, speed, visibility choices, network permission and budgets per visitor and view. A personal route overlay can outlive a hidden dashboard through a reference to the selection. Sharing an overlay shares its binding only. Keep decoded tiles, resolved locations, preview images and session credentials out of exports. Respect the [Space size limit](../../crates/nucleus/src/canvas/declaration/space.rs) by referencing bounded edit chunks and licensed offline packs with versioned manifests.

**Runtime boundary.** Maintain a read-only scene snapshot per authorized revision, one view state per consumer and a set of interested consumers per resource. All views borrow the same snapshot and simulation. On focus loss release held input, suspend that view's simulation and stop requesting detail for it. Other outputs and collaborators stay active. Running transfers and authorized background services have their own lifetimes.

### Data structures at the boundaries

| Proposed type | Representation and update rule |
| --- | --- |
| `WorkspaceBase` | Use the existing workspace frame graph. A plane is the default surface. Empty space and multiple bodies use the same placement and transform operations. A `BodySurface` refers to its shape, sources, height edits and mask layers. An empty frame has no implicit floor or down direction. |
| `SurfaceSnapshot` | Immutable, reference-counted patch table with generation numbers. Each patch contains bounds, error, support and draw handles. Publish a new table sharing unchanged pages. Keep contact data near actors independent of visual resolution. |
| `ViewDemand` | Camera, viewport, clipping volume, visible layers, cost ceiling and access scope. Diff per-view sets of resource keys. Maintain one shared job table keyed by resource and a priority queue with generation checks. |
| `JourneyBinding` | Stable Protein source, authorized selection and independent display flags. Resolve to an immutable array of ordered stops, leg ranges and shared polyline buffers. A separate record-to-stop index drives updates. |
| `AreaLink` | Source Area, typed target, arrival, crossing rule and preview limits. Index by stable endpoint ID. Resolve local runtime handles only for the lifetime of an admitted view. |

For each frame, take input and a consistent snapshot, move the observer, resolve crossings, select visible patches for each view, combine requests, then submit draw lists. The next safe frame boundary publishes completed changes. Input and rendering never wait on a network reply.

### Keep precision where it matters

- Use [the existing frames](../../crates/world/src/scale/frame.rs) for universe → solar system → Earth → site → room. Persist stable frame keys. Resolve them to dense indices at load. Compute transforms along the path to the common ancestor. Cache those paths until a parent changes. A millimetre part in the studio never makes a round trip through universe coordinates.
- Persist one Scene placement with its parent frame, local position, orientation and optional ground offset. Derive latitude, longitude, height and heading from that pose and the body frame. Convert geographic edits back through the same transform. Never synchronize a second geographic copy of a placement. Validate finite values, normalize longitude and record vertical datum and units at ingestion. Keep latitude and longitude valid at the poles even when a particular map source stops earlier.
- Preserve the [native preset's WGS 84 ellipsoid](../../crates/interface/workspaces/Scale.sandbox/README.md). Allow an explicit sphere with a declared radius. Both support smooth ground or relief. Consolidate [geodetic placement](../../crates/interface/src/workspace/space/navigation.rs) and [ellipsoid picking](../../crates/interface/src/globe_place.rs) in [World geodesy](../../crates/world/src/scale/geodesy.rs). Gravity points toward the body centre. Use the geodetic normal for geographic height and the contact normal for slope. Test their difference at mid-latitudes. Keep [place distance](../../crates/nucleus/src/place.rs) as an approximate proximity calculation. A provider's projection radius must never resize a body.
- Resolve body-relative positions in `f64`. Keep the existing site convention of X east, Y up and Z south. Convert axes and units explicitly when crossing into other frames. Retain [WorldPos](../../crates/scene/src/model.rs) cell and offset storage. Bridge [field units](../../crates/world/src/field.rs) at 100 units per metre where required. Subtract the eye or local origin before converting to GPU `f32`. Rebase the local physics frame with hysteresis and transform velocities and constraints together. No mass rewrite of anchored objects.

### Surface edits and support

Keep [FloorEditor and Topology](../../crates/interface/src/canvas_host/topology.rs), [presets and formulas](../../crates/nucleus/src/terrain.rs), `Spatial::Terrain` and their edit commands. A flat workspace evaluates the same effects against its existing plane. On Earth attach each effect to a geographic anchor with a local tangent basis. Translate brush radius, orientation, amplitude, extent and falloff once into that basis. Retain the formula's original local coordinates and validate it before publishing.

The current editor has [Raise and Lower on sampled nodes](../../crates/interface/src/workspace/space/controls.rs). Import a terrain grid as a local height source with its original transform, X columns, Z rows and Y range. Preserve the authored values. Route subsequent sample changes and new brushes through the same edit history. Keep authored block columns as explicit scene objects. Never add the old illustration on top of a real elevation model by default. Where bases overlap, require a registered replacement boundary or an explicit conversion to a delta relative to a known baseline.

For each patch, evaluate the chosen base height, apply indexed authored height effects and dig or raise strokes in stable order, then resolve any local replacement surface. A City paint stroke changes appearance only. Disabling elevation selects a zero-height base and keeps authored edits. Use [changed tile bounds and stitching](../../crates/world/src/terrain.rs) to invalidate the old and new footprint plus a border for normals. Index large effects at the smallest ancestor that contains them. Split seam-crossing bounds before indexing.

Publish a **surface revision** with height bounds, triangles, normals, support IDs and collision data. Picking, feet, pins, routes and rendering acquire the same revision for an update. Keep a small support region resident ahead of movement. Stage new terrain and contact data together. On a late refinement reconcile supported bodies to the new floor, sweep for clearance and keep the previous safe support if blocked. Keep approximation visible. Shared collision uses the host's agreed terrain version and edits even when a visitor lowers visual detail.

Use a thin height surface for ordinary digging. Allocate [sparse distance field bricks](../../crates/world/src/field.rs) only for local cuts that need multiple heights, such as a cave. Clip the replaced surface, stitch the boundary and keep a single collision owner. A world-pinned house can hold absolute elevation or follow ground. Its wall remains fixed, its hinged door moves relative to the frame and a free ball responds to contact. Preserve [world pin exclusions](../../crates/stage/src/stage/cards/area_navigation.rs) on Area moves.

## Draw Earth for the pixels in use

### A bounded working set

Extend the [six existing globe faces and patch codes](../../crates/world/src/scale/view.rs). Use one implicit quadtree per face. A surface patch has a body, face, level and two integer indices. Convert the last three to the [Morton TileId](../../crates/world/src/tileset/id.rs) at the worker boundary, with body and face in the layer identity. Do not reinterpret the packed bits. Allocate nodes only while needed. Reuse a grid and edge indices across patches and reconcile shared edges across face rotations.

Keep [map tiles](../../crates/map/src/geometry.rs) in their native projection. Cache a patch's source coverage and coordinate transform by patch, projection and source level. Sample height into the common grid on a worker. Bind imagery by texture page and project vectors once into local chunks. Adaptively subdivide where projected edges curve. Include interior extrema, split dateline crossings and clip provider coverage before requesting tiles. Use a coarse polar source beyond Mercator coverage. This adds a bounded conversion step but avoids retiling a planet, duplicating downloads and special polar physics.

1. **Select.** Begin at resident roots. Visit only patches intersecting the frustum and distance range. Cull the far side of the body conservatively using elevation bounds. Use [projected error and hysteresis](../../crates/world/src/tileset/select.rs) for geometry. Estimate error in pixels as geometric error in metres times focal length in pixels divided by nearest visible depth. Measure texture texels per pixel and street readability independently. A steep cliff may need geometry where photography is already sharp.
2. **Request.** Recompute the desired set on changes to pose, viewport, effective range, source, masks, quality, access, focus and tile readiness. Include the final stationary view. Diff with outstanding work instead of restarting it. Prioritize edits and collision support, then missing visible coverage, then improvement in visible pixels per estimated byte and decode time. Age queued jobs to prevent starvation. Hidden dashboards and portals lose their claims.
3. **Share.** Extend [TileStore](../../crates/map/src/source.rs) and [packs](../../crates/map/src/pack.rs) with typed imagery, elevation and vector decoders. Key source bytes by provider, data version, kind, projection, tile and access scope. One in-flight job can serve many consumers. Cancel when the last one releases it. A completion may install only against matching source, permission and dependency revisions. Keep the theme out of geometry and byte keys.
4. **Refine.** Draw the best available ancestor for each missing region. Keep adjacent mesh levels within one step, reuse shared grid and stitch indices and swap covered child regions without double drawing. Prefer coarser City data while City refines. Keep imagery underneath uncovered regions and report gaps in the Earth component. A coarse globe remains visible beyond the requested radius. Use tessellated or instanced batches per material and patch, with a small palette lookup per feature class. Avoid a scene item per building, street, glyph or route point.
5. **Sleep.** Retain the last result. Wake on input, visible changes, tile completions or the next deadline. Use the [residency model](../../crates/world/src/tileset/residency.rs) with byte accounting, pinned roots and contact data, bounded grace and eviction. Pool upload buffers, glyph atlases and portal targets. Share budgets across outputs. Reduce preview and distant detail first. A resting scene without live sources, pending work or animation should submit no new frames.

### Data composition and tokens

Separate three choices. Geometry determines support. Imagery and styled vectors determine the surface appearance. Authorized records and routes use the same ground projection as the map. A sphere with streets, a photographed relief map and a painted City patch on a mountain can all share these paths.

| Choice | Inputs and rules |
| --- | --- |
| Base and elevation | Choose smooth sphere or a versioned elevation model. Handle holes in source coverage explicitly. Keep data date, resolution, units, attribution and vertical reference available for inspection. |
| Terrain and City | Keep original photo colours. For City draw water, land use, blocks, road classes, paths and real footprints. Offer street names, buildings and mapped places independently. Never generate missing structures. |
| Local overrides | Index ordered geographic strokes by intersecting patches. Rasterize only affected mask pages with a border. Feather appearance across edges. Align local imagery or surveyed meshes using [registration controls](../../crates/world/src/registration.rs). Validate residual error on held-out points. Clip overlapping replacements and select one support owner for each surface. |
| Names and symbols | Use stable feature IDs. A screen grid can resolve collisions, but draw every map glyph in ground coordinates. Test depth across the whole label and line of sight for interaction. Hide occluded and distant targets even when fog is off. |

Share named roles between [Map Castle](../../crates/spaces/src/map/castle.rs) and Earth. Extend existing roles in the [token registry](../../crates/presentation-models/src/tokens.rs), expose them to the theme editor and resolve them through [the active theme](../../crates/controls/src/theme.rs). Default land and blocks from CanvasBackground and Surface, roads and label halos from Surface and Ink, water and parks from distinct Accent mixes, selected routes from Accent, interruptions from Warning. Give street casings, buildings, route outlines, stops and live positions explicit overrides. Use patterns and symbols as well as colour. Preserve high contrast and per-Sand overrides. A theme change updates the palette buffer without refetching or rebuilding the geometry.

## Transfer projection details

**Keep the Transfer Sand as the dashboard.** [Protein's Transfer row](../../crates/protein/src/transfers/rows/mod.rs) already carries disclosed promises, journey state and capacity. [Route map](../../crates/sync/src/transfer/journeys.rs) hands an [OpenMap target](../../crates/component-hosts/src/lib.rs) to another component. [Workspace::records](../../crates/presentation-models/src/transfers/workspace.rs) includes the transfer ID, sorts IDs and deduplicates them. That is a lookup set. Using it as an itinerary could route to the wrong street.

Move route ownership out of the widget. Keep the dashboard selection in the [Transfer presentation model](../../crates/presentation-models/src/transfers/workspace.rs). An Interface service keyed by viewer and binding holds one authorized projection. Map Castle, an embedded dashboard map and Earth each acquire a handle while visible.

| In dashboard | On Earth | Result |
| --- | --- | --- |
| Off | Off | Keep the journey list and details. Release unobserved map and live-location work. |
| On | Off | Show the embedded map with its own pan and zoom. The workspace can be flat. |
| Off | On | Keep a personal binding in the chosen Earth workspace. Closing the dashboard leaves the route there. Remove it from Layers or the Sand. |
| On | On | Share the itinerary, stop selection and updates. Each view independently chooses its camera, zoom and visible chunks. |

Use the current Earth when available. Otherwise offer accessible Earth workspaces or a private Earth copy. **On Earth** preserves focus. **Locate** opens the chosen view. If the target is asleep, keep only the binding and recheck permissions on resume. Offer **Pin this journey** to keep a particular selection when the dashboard changes rows. Losing the source or changing person or organ invalidates the binding until it can be resolved again.

### From a Protein selection to a road

1. **Select a promise.** At the authorized projection boundary build an ordered stop sequence from [transport terms](../../crates/nucleus/src/transfer/transport/route.rs), origin → via in declared order → destination. Preserve the transfer, promise, applicable occurrence or segment, revision and travel profile. Multiple promises stay separate. Keep the record set for batched lookups. For a partial disclosure preserve only authorized contiguous legs, or suppress the route when the disclosure cannot guarantee continuity.
2. **Resolve places.** Reuse [saved location pages and live observations](../../crates/interface/src/adapter/spaces/map/feed.rs) and the [record, place and live visibility decisions](../../crates/nucleus/src/visibility.rs). Join results back by record ID in itinerary order. Resolve locations for the selected route independently of the current viewport. A missing or ambiguous selection leaves a gap. A radius-only disclosure draws an area and cannot be snapped to an address. Reject stale pages and late replies from a different viewer.
3. **Route.** Use supplied itinerary geometry only while it is authorized for the current stops and viewer. Otherwise request an explicitly labelled estimate through [Router](../../crates/map/src/navigation.rs) for walking, cycling or driving. Terms allow 64 stops and the present provider accepts up to 32 points. Use overlapping batches of at most 32 with one shared boundary stop. Check continuity and preserve segment provenance. Keep disconnected results separate. When routing is unavailable, show permitted stops and missing legs. Cartographic linework alone cannot establish legal turns or road connectivity. Sending coordinates to a routing service needs its own configured permission.
4. **Publish one immutable projection.** Key it by authority, viewer and disclosure epoch, promise revision, ordered stop revisions, routing mode and provider version. Keep geometry, distance, duration, provenance and timestamp distinct from [journey events](../../crates/nucleus/src/transfer/transport/journey.rs). A planned route, an estimate and a live marker have different visual treatments. Map movement cannot advance a delivery or settle a transfer.
5. **Present.** The Transfer Sand embeds a compact map using the shared map renderer. Earth consumes the same projection as an overlay attached to its body. Use indexed polyline chunks, a simplification hierarchy that retains stops and junctions, and buffered line strips draped on the current surface. Preserve bridge or tunnel information where known. Avoid claiming lane or vertical precision if the provider supplies only a 2D route. Clicking a stop or leg selects the same authorized record in either view.

Keep live fixes in a separate expiring buffer with sequence, accuracy and observation time. One new fix moves one marker without rerouting. A changed stop invalidates affected legs. A terrain edit redrapes intersecting chunks. Switching theme changes colours. Closing the last view releases subscriptions. Revocation removes the affected geometry, cached preview pixels, labels and hit targets immediately.

Example acceptance case · A Porto Alegre delivery has pickup A, stop C and destination B. Open both views and confirm A → C → B even if the record IDs sort A → B → C. Hide C from a second visitor. Their view must never infer a shortcut A → B or retrieve the hidden coordinates. Test a 64-stop delivery, a route crossing the dateline, an expired live share and a denied routing service.

## Doorway implementation details

[AreaNavigation](../../crates/wire/src/cards.rs) already supports position, offset, a named Area, rotation and velocity effects. [Stage](../../crates/stage/src/stage/cards/area_navigation.rs) tests entry against transformed outlines and depth, then resolves names among loaded Areas. [Camera jumps](../../crates/stage/src/stage/spatial/camera.rs) use local workspace slots. Preserve this local path while moving destination resolution out of the render loop.

### Author a doorway

Extend the [existing Area editor](../../crates/workspace/src/areas/navigation.rs) with a destination picker, arrival editor and a collapsed **Show through doorway** section. The influence volume, visible opening and arrival pose are three separate properties. A lift pad can teleport on entry, a door can trigger only when its plane is crossed and a manual link can wait for interaction.

| Proposed field | Stored meaning |
| --- | --- |
| Target | This workspace, a stable local workspace ID or a hosted pair of organ UID and workspace UID. Resolve via the [workspace catalog](../../crates/engine/src/workspace_sync/catalog.rs). A template can be imported and then targeted as a new local instance. |
| Arrival | Stable entrance ID or explicit flat position and zoom, framed XYZ pose or geographic anchor. Include heading, allowed mode and velocity policy. Names are display text. Stage slots are transient. |
| Trigger | Shape, depth, eligible traveller, crossing direction, automatic or manual entry and rearm margin. Keep existing immune objects and pinned placements protected. |
| Preview | Off, marker or through-door. Suggested starting values are reveal at 12 m, hide past 15 m, show at most 40 m from the exit, and allow one nested view beyond the first. Authors can lower limits. Visitors can turn previews off. |

Index entrances per local frame with a bounding volume hierarchy. Test the swept path against candidate volumes, then the actual shape or aperture. Choose earliest time of impact, breaking ties by stable ID. Handle starting inside, rapid flight and overlapping Areas. After arrival suppress the paired entrance until the visitor leaves its margin. Back uses the previous safe pose and rechecks access.

A two-way link consists of two directed endpoints. Locally create both in one edit. Across organs, create a proposed reverse link for the other editor to accept. The outbound link can work independently. Walking changes the visitor's focus. Sending a Sand across organs would require a separate authorized transfer. Keep [record-changing Area actions](../../crates/engine/src/area_transition.rs) out of preview and travel.

Keep a host-controlled list of published arrivals. A destination can allow visitors to use one door while refusing arbitrary XYZ landings. Check preview, entry, link editing and record access independently against [workspace roles and revision](../../crates/engine/src/workspace_sync/document.rs). Allow an entry-only link to work with the preview disabled. A preview-only visitor can look through the aperture and stays on the source side.

### Show the other side without activating it

- Far away draw a low-cost door outline and permitted destination label. For a visible, unoccluded opening within reveal range, request a bounded preview from the destination authority. Nearness alone must never run an action, join a call or reveal a private workspace. Keep the existing preview operation separate from the [subscription that joins presence](../../crates/transport/src/session/workspace.rs).
- The host checks identity, organ, workspace policy, role ceiling, published entry and permitted data. Return a short-lived, filtered scene snapshot scoped to the exit and a maximum radius, or a flat preview for a 2D workspace. Bound the actual delivered data, including labels, textures and nested links. Clip or omit features crossing the authorized boundary. Exclude private windows, undisclosed routes, live fixes and executable surfaces by default.
- For a 3D exit transform the eye with `exit × half-turn about local up × inverse(entry) × eye` in compatible metric frames. Use the aperture corners for an off-axis projection, clip at the exit plane and limit range and lateral extent around the exit. Render to a pooled colour and depth target sized to the visible opening. Composite through a depth-tested stencil or mask. Only the opening changes as the viewer moves. A flat exit shows a bounded orthographic view centred on its destination.
- Build a tiny view tree each time visibility changes. The main view is depth 0. A → B is 1, B → C is 2. C's doors show markers only. Stop on a repeated workspace in the current path. Propagate the smaller of the remaining depth and each host's limits. Require fresh authorization for each hop under the actual viewer. Render children first. A preview never owns input, physics, audio or presence.
- Reuse unchanged previews keyed by principal, permission epoch, target revision, aperture, camera, style and remaining depth. Refresh only on meaningful projected movement or a visible change. Cancel hidden demand. Track each authorized snapshot's dependencies, including child previews. When an access change arrives, invalidate dependent parents before the next draw. Reject replies from older epochs and clear the render targets. On denial, disconnect or lease expiry show a closed doorway. Check expiry on a timer even when the camera is still.

### Cross safely

Prepare while approaching if permitted. On crossing, stop at the threshold until the destination validates entry and supplies a current landing region. Check clearance and ground support. Recheck the origin view, direction, link revision and destination grant before committing. A delayed reply after retreat or link deletion cannot switch focus.

At a frame boundary change camera, input, tools, audio focus and active workspace together. Complete presence handoff using an idempotent request ID, releasing any provisional join on failure. Pause the previous local view and drop its unneeded tiles. A denial, timeout or blocked landing keeps the visitor at the source with a reason and retry action. If a destination revokes access after arrival, discard its private state and return to an accessible safe view. Preserve independent calls only when explicitly configured.

## Performance contract

Use the [Stage governor](../../crates/stage/src/stage/spatial.rs) and existing worker admission limits. Charge the main view, thumbnails, embedded maps and previews together. Treat the following starting limits as hypotheses to measure.

| Resource | Initial policy and evidence |
| --- | --- |
| Frame time | Stage currently targets 60% of a refresh interval for spatial work. Include portals in the estimate. Record p50, p95 and p99 CPU and GPU time, missed frames and input-to-present latency against an identical camera trace without previews. |
| Streaming | Begin with at most four concurrent map fetches, reduced by provider limits. Reuse the pool's two default workers and 64 MiB decoded work limit. Stay within the tighter active upload cap. Measure unique bytes, reuse, cancellation, retries, queue age and time to first useful and settled detail. |
| Residency | Set explicit CPU, GPU and disk ceilings per device. Charge shared resources once, including visible parents while children build. Record high-water marks and check that repeated travel plateaus. Evict speculative and stale resources first. |
| Preview | Start with at most four rendered openings across the whole view tree, a combined pixel budget of one quarter of the main view and at most 15 refreshes per second per changing preview. Reuse flat snapshots on small openings. Drop depth 2, resolution and refresh rate before sacrificing the foreground. |
| Idle | Assert zero new fetches, decodes, uploads and draws after settling a static offline scene. A hidden workspace has no simulation ticks on behalf of that visitor. Count wakeups and their causes in the active case. |
