# Scale as a Lince workspace

**Native Scale · 31 December 2026**

[Open the native walkthrough](../../crates/interface/workspaces/Scale.sandbox/README.md) · [Desktop replay](../../crates/interface/cases/scale-workspace.case) · [Offline sources](../../crates/map/data/earth/README.md)

## What runs in Rust

Fresh desktop profiles seed Scale and a linked Square. Existing profiles can import Scale from Sand store. The [workspace host](../../crates/interface/src/workspace/space.rs) owns the view and persists the camera separately from authored changes. Stage fits a protected base to the workspace viewport. Ordinary 2D controls and items can still be drawn above it. A split toolbar has a fallback on the surface. See [navigation](../../crates/interface/src/workspace/space/ground.rs) and [Stage controls](../../crates/stage/src/stage/spatial/camera.rs).

| Path | Native implementation | Boundary to test or extend |
| --- | --- | --- |
| [Earth](../../crates/interface/src/workspace/space/earth.rs) | Camera-relative WGS 84 frames, a coarse global land mask, visible detail rings and ancestor fallback. Up to four requests per surface with 64 wanted keys and an 80-entry decoded cache. Samples work offline. New requests require enabling downloads. | The detailed surface covers Web Mercator latitudes up to about 85° and camera altitude up to 180 km. The patch budget can leave gaps outside sampled or cached areas. Source imagery and DEM stop at z12, OSM at z14. Rendering vectors through z18 reveals detail present in source data. |
| [City](../../crates/map/src/raster.rs) | Theme roles MapWater, MapGreen, MapRoad, MapBuilding, MapRoute and MapLive use existing token overrides. Independent names, places, footprints, optional walls from height tags, terrain and photo masks. | A height tag can be an estimate. Buildings without usable heights stay flat. Tagged walls have no inferred roofs. Street labels use sparse screen-space placement. There is no photogrammetry. The older authored park and studio are kept out of the geographic layer. |
| [Ground](../../crates/interface/src/workspace/space/objects.rs) | Floor effects evaluate in centimetres around a fixed geodetic origin. Surface strokes, camera clearance and ground anchors query the combined height. A room groups anchored walls, a revolute door and a dynamic sphere in an existing jointed rig. | Height fields allow digging without caves. A surface simulates one active group for up to 480 fixed steps per push. Moving bodies use local flat support. General Sands still use their original placement model. |
| [Journeys](../../crates/interface/src/workspace/space/journey.rs) | Transfer promises use the existing saved and live map feed. Choose the dashboard, Earth, or both. Explicitly request a road route from the configured provider. Ambiguous or approximate stops disable routing. Live fixes expire independently. | A panel owns its projection. One itinerary can be active per Scale view. A provider and disclosed records are needed for real road matching. Long route segments and narrow terrain occluders need more testing. |
| [Doors](../../crates/interface/src/workspace/space/portal.rs) | A swept segment detects crossing. A local link can land on the canvas or on another Earth. A flat return is a control at the arrival point. Remote preview is opt-in per session and checks the existing host policy. Joining uses the signed-in shared workspace replica after confirmation. | At most four openings draw previews. Flat destinations show up to 64 outlines. A local Earth destination projects cached ground and anchored objects through the opening with a second local level. It uses a lower detail mesh and never downloads tiles or starts physics for the preview. A remote preview has a 2.5 s lease, one level and no record payload. Remote entry displays the hosted replica. Full scene rendering across hosts, deeper scene interaction and a walk-through return on the flat canvas remain open. |
| Position Areas | A local area can target a workspace by ID and arrival XYZ. A hosted area offers the signed-in player a replica after confirmation. World-pinned placements are excluded from area pushes. | Hosted arrivals show a 2D neighborhood around X and Y. A remote crossing never transfers the contents of a Sand. |

The rest of this document is the design and acceptance plan. Performance targets require separate measurements. Retain the behavior under the checks below as the renderer and storage evolve.

[Ground](#coordinates-motion-and-ground) · [Maps](#draw-earth-for-the-pixels-in-use) · [Transfers](#a-journey-with-two-views) · [Portals](#position-areas-across-workspaces-and-organs) · [Budgets](#performance-contract) · [Milestones](#implementation-order-and-exit-tests) · [Demo comparison](#check-the-design-against-the-demo)

The first useful result is a walk from a hill to a door. Open Scale, look down at a road, raise part of its ground with the existing Floor editor and walk up the slope. Select a delivery in a Transfer Sand. See the same itinerary on the dashboard and on the roads underfoot. Approach a doorway, see a bounded view of a colleague's workspace on another organ and step through. Back returns you to the hill.

Three decisions make that possible.

1. **The workspace owns the world.** Scale supplies a hierarchy of reference frames. Earth supplies a surface in one of those frames. Every ordinary placement, tool and camera uses that surface.
2. **A map is a view of data.** An embedded map, Earth and a portal have independent cameras and share the work they are permitted to share. A journey has one ordered set of stops per transport promise.
3. **Looking and entering have separate lifetimes.** A portal can render an authorized view without joining the destination. Only crossing changes focus and presence.

## Workspace controls

| Where | Behavior |
| --- | --- |
| Workspace toolbar | In 3D show **Walk**, **Fly** and **Orbit** together, with the active mode pressed. Use the same commands for keys, pointer and accessibility. Keep them out of 2D. A compact speed control appears in Walk and Fly. |
| Floor | Opens the existing Topology tools on the current ground. Edits preview directly under the pointer. Undo returns both the drawing and the walkable surface to the preceding revision. |
| Layers on Earth | Two primary looks, **Terrain** for imagery and **City** for the themed technical map. Elevation, coverage, local painting and data costs live one level deeper. Both looks follow the same edits. |
| Transfer Sand → journey | **In dashboard** and **On Earth** are independent switches. **Locate** frames the selection on demand. Updates leave the camera alone. A separate **Follow** action tracks an authorized live position. |
| Areas → Position | Choose this workspace, another local workspace or an accessible workspace on another organ. Pick an arrival point or named entrance. A doorway can reveal the destination as you approach. Ordinary position effects remain available without a doorway. |

## Native ownership and lifetime

Today [the Space host](../../crates/interface/src/workspace/space.rs) declares a 1280 × 720 item, fills the output and hides it during editing. It also owns a camera. This explains why editing can reveal a different world behind Scale. Remove that item once the following path works end to end.

| Owner | Reuse and proposed change |
| --- | --- |
| [Nucleus environment](../../crates/nucleus/src/canvas/declaration/environment.rs) and [Space](../../crates/nucleus/src/canvas/declaration/space.rs) | Extend the workspace declaration with a base, body definitions, named frames, entry pose, layer references and stable entrance IDs. Validate, merge and round-trip through Lingua and the sandbox importer. Keep nodes, destinations, notes, grids and lighting. |
| [Scene](../../crates/scene/src/model.rs) and [spatial operations](../../crates/scene/src/spatial.rs) | Keep the authored graph and undo history. Reference a frame in spatial placements and Areas. Add versioned operations for base changes, attachments, mask strokes and links. Persist IDs and edits, excluding streamed geometry. |
| [World](../../crates/world/src/scale/frame.rs) | Resolve reference frames, select terrain, evaluate surface queries and produce immutable draw and collision data. Use [existing tile workers](../../crates/world/src/tileset/pool.rs) under one budget. |
| [Stage](../../crates/stage/src/stage/spatial.rs) | Own the active view on each output. Draw sky, body, surface, routes and spatial items with shared depth. Composite portals at their aperture and the toolbar in screen space. Route picking through the same view. |
| [Map](../../crates/map/src/source.rs) and [Interface adapters](../../crates/interface/src/adapter/spaces/map/view.rs) | Reuse source settings, tile store, archives, routing and cancellation. Interface connects asynchronous map operations to World and to [Map Castle](../../crates/spaces/src/map/castle.rs). Stage receives bounded resources and handles. HTTP, SQL and image decoding stay off the render thread. |
| [Engine workspace sync](../../crates/engine/src/workspace_sync.rs), [transport](../../crates/transport/src/session/workspace.rs) and Protein | Authorize the visitor and each data projection. Deliver revisions and scoped updates. A reference to a workspace or record conveys no rights. |

**Persistence boundary.** Keep the authored entry pose and optional shared presentation choices in the document. Store current pose, mode, history, speed, visibility choices, network permission and budgets per visitor and view. A personal route overlay can outlive a hidden dashboard through a reference to the selection. Sharing an overlay shares its binding only. Keep decoded tiles, resolved locations, preview images and session credentials out of exports. Respect the [Space size limit](../../crates/nucleus/src/canvas/declaration/space.rs) by referencing bounded edit chunks and licensed offline packs with versioned manifests.

**Runtime boundary.** Maintain a read-only scene snapshot per authorized revision, one view state per consumer and a set of interested consumers per resource. A new view borrows the snapshot. It does not create a second simulation. On focus loss release held input, suspend that view's simulation and stop requesting detail for it. Other outputs and collaborators stay active. Running transfers and authorized background services have their own lifetimes.

### Data structures at the boundaries

| Proposed type | Representation and update rule |
| --- | --- |
| `WorkspaceBase` | Tagged plane or frame graph. A frame graph can be empty or contain multiple bodies. A `BodySurface` refers to its shape, sources, height edits and mask layers. An empty frame has no implicit floor or down direction. |
| `SurfaceSnapshot` | Immutable, reference-counted patch table with generation numbers. Each patch contains bounds, error, support and draw handles. Publish a new table sharing unchanged pages. Keep contact data near actors independent of visual resolution. |
| `ViewDemand` | Camera, viewport, clipping volume, visible layers, cost ceiling and access scope. Diff per-view sets of resource keys. Maintain one shared job table keyed by resource and a priority queue with generation checks. |
| `JourneyBinding` | Stable Protein source, authorized selection and independent display flags. Resolve to an immutable array of ordered stops, leg ranges and shared polyline buffers. A separate record-to-stop index drives updates. |
| `AreaLink` | Source Area, typed target, arrival, crossing rule and preview limits. Index by stable endpoint ID. Resolve local runtime handles only for the lifetime of an admitted view. |

For each frame, take input and a consistent snapshot, move the observer, resolve crossings, select visible patches for each view, combine requests, then submit draw lists. The next safe frame boundary publishes completed changes. Input and rendering never wait on a network reply.

## Coordinates, motion and ground

### Keep precision where it matters

- Use [Scale frames](../../crates/world/src/scale/frame.rs) for universe → solar system → Earth → site → room. Persist stable frame keys. Resolve them to dense indices at load. Compute transforms along the path to the common ancestor. Cache those paths until a parent changes. A millimetre part in the studio never makes a round trip through universe coordinates.
- Persist a tagged location. Flat positions use workspace units. Spatial poses carry a frame, position in metres and orientation. Earth anchors carry body, latitude, longitude, vertical reference, height or offset and heading. Validate finite values, normalize longitude and record vertical datum and units at ingestion. Keep latitude and longitude valid at the poles even when a particular map source stops earlier.
- Preserve the [native preset's WGS 84 ellipsoid](../../crates/interface/workspaces/Scale.sandbox/README.md). Allow an explicit sphere with a declared radius. Both support smooth ground or relief. Extract [geodetic placement](../../crates/interface/src/workspace/space/navigation.rs) and [ellipsoid picking](../../crates/interface/src/globe_place.rs) into World. Gravity points toward the body centre. Use the geodetic normal for geographic height and the contact normal for slope. Test their difference at mid-latitudes. Keep [place distance](../../crates/nucleus/src/place.rs) as an approximate proximity calculation. A provider's projection radius must never resize a body.
- Resolve body-relative positions in `f64`. Keep Scale's site convention of X east, Y up and Z south. Convert axes and units explicitly when crossing into other frames. Retain [WorldPos](../../crates/scene/src/model.rs) cell and offset storage. Bridge [field units](../../crates/world/src/field.rs) at 100 units per metre where required. Subtract the eye or local origin before converting to GPU `f32`. Rebase the local physics frame with hysteresis and transform velocities and constraints together. No mass rewrite of anchored objects.

### One camera for each output

[Stage input](../../crates/stage/src/input/camera3d.rs), the [spatial camera](../../crates/stage/src/stage/spatial/camera.rs) and the [room navigator](../../crates/stage/src/stage/spatial/navigate.rs) already cover parts of this. Extract mode transitions and movement into the active Stage view. Replace the room-only support assumption with a surface query. Retire the separate [Space flight loop](../../crates/interface/src/workspace/space/navigation.rs) after migrating its destinations.

- Walk projects intent into the tangent plane. Use a swept capsule, slide along walls, enforce slope and step limits, and track the actual support below the feet. Jump and falling accelerate down. A steep slope changes support and leaves gravity radial.
- Fly uses camera-relative thrust and local up for climb. Releasing input holds altitude. The floor remains solid. Carry heading by rotating the previous tangent basis into the new one, including near a pole. Use bounded acceleration, elapsed time, capped substeps and reduced-motion controls.
- Orbit pivots about the picked point. Dolly keeps the point under the pointer. Scale speed with distance, easing from ground metres to planetary travel. Preserve pose across mode changes. If Walk has no support, keep the previous mode and explain why. Far from any body retain free flight and the astronomical tour. Back and Home use [view history](../../crates/world/src/scale/navigation.rs).

### Merge the Floor editor into Earth

Keep [FloorEditor and Topology](../../crates/interface/src/canvas_host/topology.rs), [presets and formulas](../../crates/nucleus/src/terrain.rs), `Spatial::Terrain` and their edit commands. A flat workspace evaluates the same effects against its existing plane. On Earth attach each effect to a geographic anchor with a local tangent basis. Translate brush radius, orientation, amplitude, extent and falloff once into that basis. Retain the formula's original local coordinates and validate it before publishing.

Scale also has [Raise and Lower on sampled nodes](../../crates/interface/src/workspace/space/controls.rs). Import a terrain grid as a local height source with its original transform, X columns, Z rows and Y range. Preserve the authored values. Route subsequent sample changes and new brushes through the same edit history. Keep authored block columns as explicit scene objects. Never add the old illustration on top of a real elevation model by default. Where bases overlap, require a registered replacement boundary or an explicit conversion to a delta relative to a known baseline.

For each patch, evaluate the chosen base height, apply indexed authored height effects and dig or raise strokes in stable order, then resolve any local replacement surface. A City paint stroke changes appearance only. Disabling elevation selects a zero-height base and keeps authored edits. Use [changed tile bounds and stitching](../../crates/world/src/terrain.rs) to invalidate the old and new footprint plus a border for normals. Index large effects at the smallest ancestor that contains them. Split seam-crossing bounds before indexing.

Publish a **surface revision** with height bounds, triangles, normals, support IDs and collision data. Picking, feet, pins, routes and rendering acquire the same revision for an update. Keep a small support region resident ahead of movement. Stage new terrain and contact data together. On a late refinement reconcile supported bodies to the new floor, sweep for clearance and keep the previous safe support if blocked. Keep approximation visible. Shared collision uses the host's agreed terrain version and edits even when a visitor lowers visual detail.

Use a thin height surface for ordinary digging. Allocate [sparse distance field bricks](../../crates/world/src/field.rs) only for local cuts that need multiple heights, such as a cave. Clip the replaced surface, stitch the boundary and keep a single collision owner. A world-pinned house can hold absolute elevation or follow ground. Its wall remains fixed, its hinged door moves relative to the frame and a free ball responds to contact. Preserve [world pin exclusions](../../crates/stage/src/stage/cards/area_navigation.rs) on Area moves.

## Draw Earth for the pixels in use

### A bounded working set

Extend the [six existing Scale faces and patch codes](../../crates/world/src/scale/view.rs). Use one implicit quadtree per face. A surface patch has a body, face, level and two integer indices. Convert the last three to the [Morton TileId](../../crates/world/src/tileset/id.rs) at the worker boundary, with body and face in the layer identity. Do not reinterpret the packed bits. Allocate nodes only while needed. Reuse a grid and edge indices across patches and reconcile shared edges across face rotations.

Keep [map tiles](../../crates/map/src/geometry.rs) in their native projection. Cache a patch's source coverage and coordinate transform by patch, projection and source level. Sample height into the common grid on a worker. Bind imagery by texture page and project vectors once into local chunks. Adaptively subdivide where projected edges curve. Include interior extrema, split dateline crossings and clip provider coverage before requesting tiles. Use a coarse polar source beyond Mercator coverage. This adds a bounded conversion step but avoids retiling a planet, duplicating downloads and special polar physics.

1. **Select.** Begin at resident roots. Visit only patches intersecting the frustum and distance range. Cull the far side of the body conservatively using elevation bounds. Use [projected error and hysteresis](../../crates/world/src/tileset/select.rs) for geometry. Estimate error in pixels as geometric error in metres times focal length in pixels divided by nearest visible depth. Measure texture texels per pixel and street readability independently. A steep cliff may need geometry where photography is already sharp.
2. **Request.** Recompute the desired set on changes to pose, viewport, effective range, source, masks, quality, access, focus and tile readiness. Include the final stationary view. Diff with outstanding work instead of restarting it. Prioritize edits and collision support, then missing visible coverage, then improvement in visible pixels per estimated byte and decode time. Age queued jobs to prevent starvation. Hidden dashboards and portals lose their claims.
3. **Share.** Extend [TileStore](../../crates/map/src/source.rs) and [packs](../../crates/map/src/pack.rs) with typed imagery, elevation and vector decoders. Key source bytes by provider, data version, kind, projection, tile and access scope. One in-flight job can serve many consumers. Cancel when the last one releases it. A completion may install only against matching source, permission and dependency revisions. Keep the theme out of geometry and byte keys.
4. **Refine.** Draw the best available ancestor for each missing region. Keep adjacent mesh levels within one step, reuse shared grid and stitch indices and swap covered child regions without double drawing. Keep City coverage within its selected source as detail arrives. Mark unavailable regions explicitly. A coarse globe remains visible beyond the requested radius. Use tessellated or instanced batches per material and patch, with a small palette lookup per feature class. Avoid a scene item per building, street, glyph or route point.
5. **Sleep.** Retain the last result. Wake on input, visible changes, tile completions or the next deadline. Use the [residency model](../../crates/world/src/tileset/residency.rs) with byte accounting, pinned roots and contact data, bounded grace and eviction. Pool upload buffers, glyph atlases and portal targets. Share budgets across outputs. Reduce preview and distant detail first. A resting scene without live sources, pending work or animation should submit no new frames.

### Data composition and tokens

Separate three choices. Geometry determines support. Imagery and styled vectors determine the surface appearance. Authorized records, text and routes are overlays. A sphere with streets, a photographed relief map and a painted City patch on a mountain can all share these paths.

| Choice | Inputs and rules |
| --- | --- |
| Base and elevation | Choose smooth sphere or a versioned elevation model. Handle holes in source coverage explicitly. Keep data date, resolution, units, attribution and vertical reference available for inspection. |
| Terrain and City | Keep original photo colours. For City draw water, land use, blocks, road classes, paths and real footprints. Offer street names, buildings and mapped places independently. Never generate missing structures. |
| Local overrides | Index ordered geographic strokes by intersecting patches. Rasterize only affected mask pages with a border. Feather appearance across edges. Align local imagery or surveyed meshes using [registration controls](../../crates/world/src/registration.rs). Validate residual error on held-out points. Clip overlapping replacements and select one support owner for each surface. |
| Names and symbols | Use stable feature IDs and a screen grid for label collisions. Prioritize selected stops and readable local streets. In perspective test depth across the label footprint and terrain line of sight for interaction. Hide occluded and distant targets even when fog is off. |

The [map currently reads three theme colours](../../crates/spaces/src/map/castle.rs). Define named map roles in the [token registry](../../crates/presentation-models/src/tokens.rs), expose them to the theme editor and resolve them through [the active theme](../../crates/controls/src/theme.rs). Default land and blocks from CanvasBackground and Surface, roads and label halos from Surface and Ink, water and parks from distinct Accent mixes, selected routes from Accent, interruptions from Warning. Give street casings, buildings, route outlines, stops and live positions explicit overrides. Use patterns and symbols as well as colour. Preserve high contrast and per-Sand overrides. A theme change updates the palette buffer and visible styled raster outputs with no refetch or geometry rebuild.

## A journey with two views

**Keep the Transfer Sand as the dashboard.** [Protein's Transfer row](../../crates/protein/src/transfers/rows/mod.rs) already carries disclosed promises, journey state and capacity. [Route map](../../crates/sync/src/transfer/journeys.rs) hands an [OpenMap target](../../crates/component-hosts/src/lib.rs) to another component. [Workspace::records](../../crates/presentation-models/src/transfers/workspace.rs) includes the transfer ID, sorts IDs and deduplicates them. That is a lookup set. Using it as an itinerary could route to the wrong street.

Move route ownership out of the widget. Keep the dashboard selection in the [Transfer presentation model](../../crates/presentation-models/src/transfers/workspace.rs). An Interface service keyed by viewer and binding holds one authorized projection. Map Castle, an embedded dashboard map and Earth each acquire a handle while visible.

| In dashboard | On Earth | Result |
| --- | --- | --- |
| Off | Off | Keep the journey list and details. Release unobserved map and live-location work. |
| On | Off | Show the embedded map with its own pan and zoom. The workspace can be flat. |
| Off | On | Keep a personal binding in the chosen Earth workspace. Closing the dashboard leaves the route there. Remove it from Layers or the Sand. |
| On | On | Share the itinerary, stop selection and updates. Each view independently chooses its camera, zoom and visible chunks. |

Use the current Earth when available. Otherwise offer accessible Earth workspaces or a private Scale copy. **On Earth** preserves focus. **Locate** opens the chosen view. If the target is asleep, keep only the binding and recheck permissions on resume. Offer **Pin this journey** to keep a particular selection when the dashboard changes rows. Losing the source or changing person or organ invalidates the binding until it can be resolved again.

### From a Protein selection to a road

1. **Select a promise.** At the authorized projection boundary build an ordered stop sequence from [transport terms](../../crates/nucleus/src/transfer/transport/route.rs), origin → via in declared order → destination. Preserve the transfer, promise, applicable occurrence or segment, revision and travel profile. Multiple promises stay separate. Keep the record set for batched lookups. For a partial disclosure preserve only authorized contiguous legs, or suppress the route when the disclosure cannot guarantee continuity.
2. **Resolve places.** Reuse [saved location pages and live observations](../../crates/interface/src/adapter/spaces/map/feed.rs) and the [record, place and live visibility decisions](../../crates/nucleus/src/visibility.rs). Join results back by record ID in itinerary order. Resolve locations for the selected route independently of the current viewport. A missing or ambiguous selection leaves a gap. A radius-only disclosure draws an area and cannot be snapped to an address. Reject stale pages and late replies from a different viewer.
3. **Route.** Use supplied itinerary geometry only while it is authorized for the current stops and viewer. Otherwise request an explicitly labelled estimate through [Router](../../crates/map/src/navigation.rs) for walking, cycling or driving. Terms allow 64 stops and the present provider accepts up to 32 points. Use overlapping batches of at most 32 with one shared boundary stop. Check continuity and preserve segment provenance. Keep disconnected results separate. When routing is unavailable, show permitted stops and missing legs. Cartographic linework alone cannot establish legal turns or road connectivity. Sending coordinates to a routing service needs its own configured permission.
4. **Publish one immutable projection.** Key it by authority, viewer and disclosure epoch, promise revision, ordered stop revisions, routing mode and provider version. Keep geometry, distance, duration, provenance and timestamp distinct from [journey events](../../crates/nucleus/src/transfer/transport/journey.rs). A planned route, an estimate and a live marker have different visual treatments. Map movement cannot advance a delivery or settle a transfer.
5. **Present.** The Transfer Sand embeds a compact map using the shared map renderer. Earth consumes the same projection as an overlay attached to its body. Use indexed polyline chunks, a simplification hierarchy that retains stops and junctions, and buffered line strips draped on the current surface. Preserve bridge or tunnel information where known. Avoid claiming lane or vertical precision if the provider supplies only a 2D route. Clicking a stop or leg selects the same authorized record in either view.

Keep live fixes in a separate expiring buffer with sequence, accuracy and observation time. One new fix moves one marker. It does not rerun the route. A changed stop invalidates affected legs. A terrain edit redrapes intersecting chunks. Switching theme changes colours. Closing the last view releases subscriptions. Revocation removes the affected geometry, cached preview pixels, labels and hit targets immediately.

Example acceptance case · A Porto Alegre delivery has pickup A, stop C and destination B. Open both views and confirm A → C → B even if the record IDs sort A → B → C. Hide C from a second visitor. Their view must never infer a shortcut A → B or retrieve the hidden coordinates. Test a 64-stop delivery, a route crossing the dateline, an expired live share and a denied routing service.

## Position Areas across workspaces and organs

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

- Far away draw a low-cost door outline and permitted destination label. For a visible, unoccluded opening within reveal range, request a bounded preview from the destination authority. Nearness alone must never run an action, join a call or reveal a private workspace. The [current subscription](../../crates/transport/src/session/workspace.rs) joins presence, so introduce a separate preview operation.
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

## Implementation order and exit tests

1. **Base and frames.** Round-trip the workspace declaration, migrate stable frame IDs and enter a real Stage workspace. Prove Edit, right-drag, selecting an item and reopening cannot detach the ground. Keep existing flat workspaces and the astronomical tour usable.
2. **Floor and movement.** Land Walk, Fly and Orbit in the shared toolbar with one support query. Test collision after a brush, undo, a late height update, a frame rebase and a portal landing. Verify a pinned house, hinged door and movable ball.
3. **Map data and styling.** Land local packs first, then visible streaming and layered masks. Test source holes, border stitching, poles, theme changes, cache pressure and cancellation. The map service can be built alongside step 2.
4. **Transfer projection.** Prove the ordered itinerary and visibility rules in the existing Sand. Add Earth drawing once the surface is ready. Verify both views share each routing batch, including pause, restart and revocation.
5. **Position Areas.** Ship stable local destinations and return links, then remote authorization and handoff. Test renamed or missing targets, two identities, denied access, blocked arrival, simultaneous movement and revocation during entry.
6. **Preview.** Start with one local opening. Add bounded remote snapshots, then two levels. Test A → B → C → D, A → B → A, overlapping doors, independent outputs and a stationary viewer. Verify no third-hop requests, hidden content, unintended joins or background simulation.

Use deterministic local fixtures for correctness, including a fake provider and two simulated organs. Extend [map tests](../../crates/map/tests), [GPU tile tests](../../crates/stage/tests/gated_gpu/tiles.rs), [Scale tests](../../crates/stage/tests/gated_gpu/scale.rs), [workspace sync](../../crates/engine/tests/workspace_sync.rs) and [transport sessions](../../crates/transport/tests/workspace_live.rs). Run native integration checks in Actions. Use release builds for performance traces before tuning budgets.

## Check the design against the demo

These are observable outcomes from the [browser candidate](../facade/index.html), [controls](../facade/README.md), [interaction plan](../facade/PLAN.md) and [browser checks](../facade/smoke.cjs). Keep the reproducible poses and actions in the [workspace acceptance runs](workspace.md#scale-native). Use native counters and tolerances when evaluating implementations.

| Experience to preserve | Native decision or additional work |
| --- | --- |
| Start on foot at Stonehenge near 51.1789° N, 1.8262° W, with a two-way link to flat Square. | Seed the pair as workspace data. Use a doorway for the new example. Give a temporary visit its own pair. Remap both endpoints on private copy. Restore saved views on later visits. Keep the Universe tour, the Redenção studio and its 40 mm ball available as authored destinations. |
| Approach or jump to a destination, stop midway, inspect a note, return to precisely the same point. | Keep one bottom-left toolbar. Expose the three mode buttons in 3D. Preserve the [input scenarios](workspace.md#scale-navigation) with rebindable commands. Test W/A/S/D, Shift boost, jump, fly up and down, drag, optional mouse capture, wheel, focus, Home, Escape and movement interrupted by typing in a Sand. |
| Change speed from 0.25× to 4× and look sensitivity from 0.25× to 3×. | Start comparison runs at 1.68 m eye height, 3.45 m/s walking speed and 3× boost. Measure stopping distance and camera drift at different frame rates. Keep Earth's gravity setting specific to its body. |
| Change layers without moving. Paint City across a tile edge and undo it. | Check both looks under Light, Dark, Comfy Pink and Moss and with a user token override. Keep the same road geometry, pin positions, brush boundaries and selection across changes. |
| Pan at fixed zoom in Porto Alegre. Pause on an unseen block. Zoom out to 7.8 km, then descend. | Check street names, mapped symbols and footprints. Force temporary errors, backoff, an interrupted download and local-only operation. Reuse the reverse trip. Bundle a coarse globe and a small starting region. Expose source, credits, coverage, metered access, maximum detail, cache and saved regions. |
| Look from a ridge. Change **View distance** between Auto and 500 m through 100 km. Toggle **Distance fog**. | Default fog off. Auto uses both terrain elevation and camera clearance. Keep enough coverage for the viewport and report the effective range. Test the same pose at 45.9765° N, 7.65825° E. Fog alone changes no requests. Distant labels remain culled. |
| Place a field note, pin a room, push the door, move the ball and return through an entrance. | Preserve absolute and ground-relative anchors. Use [jointed physics](../../crates/dynamics/src/jointed.rs) for the room and permit the ball to leave through an open doorway. Walk through, click or use the interaction key. Confirm unfamiliar shared destinations. Entering uses the authored arrival. Manual switching resumes the saved view. |

The browser provides local crossings, example contacts and a sphere of radius 6,371,008.8 m. Its illustrated landmark, storage format, two-workspace switch, timers, tile limits and camera constants carry no authority over the native design. Themed maps, Protein-backed journeys, remote admission and views through doors require their own native tests.

### First review

Use a private copy of [Scale.sandbox](../../crates/interface/workspaces/Scale.sandbox/README.md). Convert indexed node references to stable handles, preserving parent relationships, notes, saved camera and destinations. Keep the [inlay restart check](../../crates/interface/cases/scale-workspace-reopen.case). Start offline with a small Earth region, a normal Sand and a Floor edit. Change modes, walk over the edit, zoom out and return. Compare against a second copy and a second, unfamiliar body. Once this works, the map and portal changes have a stable place to attach.
