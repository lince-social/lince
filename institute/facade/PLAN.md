# Scale and portals in Park

**Decision to test** — Scale owns the whole workspace. At ground level the terrain is the floor. From orbit the same ground is a point on the planet. A portal transfers focus to a different workspace, which can have an entirely different kind of floor.

[Run the browser candidate](index.html) · [Quick test and limits](README.md) · [Map sources](SOURCES.md) · [Rust requirements and acceptance runs](../trails/workspace.md#scale-native)

## First minute

1. Enter Park at eye height facing the stones at Stonehenge. The globe supplies the ground, orientation and scale. Dragging looks around. There is no outer canvas to uncover.
2. Look left. A luminous circle says **Enter Square** and shows the arrival coordinates in metres. Walk onto it, click its label or press E. Leave Scale suspended.
3. Arrive clear of a second circle on Square's grid. Move the white point forward. Return to the meadow with the same notes, portals and terrain strokes.
4. Use Edit to place another portal, set an arrival and choose whether to create a return. Change one end independently. Put a field note on the ground. Zoom out, rotate, descend and verify that both still mark the same place.
5. Pin a room in the meadow. Push through its door and nudge the ball. Leave the room pinned when the ball moves. Use a field note to compare holding elevation with following the ground.
6. Press P for Porto Alegre. Pan north past the packaged streets and wait for the new blocks without zooming. Switch between Terrain and City at the same location. Change names, building outlines and symbols independently. Zoom toward a street, drag a local exception across a tile edge and undo the stroke.

## Controls to review before native work

Keep one bottom-left workspace dock. Expose precise settings in drawers. The only persistent in-world controls are the objects themselves.

| Existing purpose | Scale | Square |
| --- | --- | --- |
| Workspace name | Pick a workspace or reset the example | Same |
| Movement | Walk, Fly, Orbit, speed and mouse sensitivity | Drag to pan |
| Minus, readout, plus | Height above the surface, click the value for Home | Zoom percentage and Home |
| Focus | Destinations, coordinates, nearby notes and portals | Origin, notes and portals |
| Layers | Terrain, City, local painting and map access | Hidden |
| Edit | Portal, note, surface brush | Portal and note |
| Help | Input guide | Same |

The proposed defaults keep **drag** for looking, **wheel** for climbing out and descending toward a location, **F** for Walk and Fly, **E** for the nearest portal and **Home** for a safe view. Mouse capture is optional. A portal activates on entry. The alternative worth testing is explicit confirmation for portals to shared or untrusted spaces.

Review three choices first. Should the zoom readout reset the camera on click? Should downward zoom land automatically? Should walking across a trusted portal always be enough to enter? These can change independently of the world data.

## What must survive the prototype

### Focus and entrances

- A workspace has an identity, a spatial frame, an arrival pose and content. A view has one active workspace, one camera and one input owner.
- A portal has a source anchor and trigger volume, a target workspace, an arrival pose in the target frame, and an optional reverse link. Normal mode names the destination and shows its coordinates. Editing controls footprint, arrival and pairing. A pair consists of two independent entrances.
- On crossing, resolve the destination, check access and choose an unoccupied landing. Save the old view, release held controls and move focus exactly once. If opening fails, keep the source view and explain why. Suppress the arrival trigger until the user leaves its boundary. Detect crossings between simulation samples at high speed.
- Pause local drawing, input, motion, pending map work and per-view timers in the previous space. Preserve its content. In shared workspaces other people's activity and explicitly authorized background services have separate lifetimes.
- Manual switching restores the last view. Walking through a portal uses its specified arrival. Existing edit permissions apply to the entrance. A link cannot grant access to another workspace.

### Space, weight and editing

- Scale must remain continuous from the existing astronomical tour to the local surface. Keep a nested reference frame for each astronomical body. Store Earth anchors as geographic positions with a vertical reference. Use a local origin for drawing and physics so millimetre changes survive a trip through orbit.
- The demo uses a mean-radius sphere of 6,371,008.8 m. Its Stonehenge origin is 51.1789° N, 1.8262° W. X points east, Z south and Y measures clearance. Square uses metres on its XZ plane. For native work evaluate a geographic ellipsoid for registration and retain a true sphere option. Coordinates in the arrival editor must name their reference.
- On Earth, down points toward the centre. Walk follows the ground with gravity and a jump. Fly can hover and turn relative to local up. Both stay above the active floor. Orbit pivots around the surface beneath the pointer. Preserve heading across zoom transitions, the antimeridian and the poles. Give movement a bounded acceleration and a predictable stop.
- Objects can follow the ground with an offset or hold an absolute height. Standing, picking, placement, collision and rendering must agree on which surface owns a location. A late tile must never drop a person through the ground. Blend new heights under a stationary visitor and recheck clearance.
- Store local changes separately from the source. A brush stroke records position, radius, signed height or source, falloff and order. Regenerate only the affected area, including its collision. The untouched planet is a shell. Digging lowers the shell. Actual caves or overhangs would need volume data confined to edited chunks.

### Layer selection and conflicts

| Source | Useful for | Rule at an overlap |
| --- | --- | --- |
| Global image | Instant coarse planet and offline fallback | Always available under imagery |
| Satellite or aerial mosaic | Real colour, fields and urban texture | Blend by footprint and opacity |
| Terrain height grid | Mountain relief, surface and collision | One height owner, feather compatible edges |
| Roads, rivers, parks and outlines | A customizable map on sphere or terrain | Drape on the active floor, respect masks |
| Mapped building outlines | Street-scale footprints | Leave unmapped lots empty. Draw no invented volumes. |
| Registered local mesh or photogrammetry | Detailed city, landmark or surveyed patch | Future option. Replace terrain and duplicate buildings inside its footprint, provide one collision surface |

A photograph supplies colour. Recovering facades, roof shape and geometry requires a separate 3D source. Use mapped outlines in City. Show 3D geometry only where the source documents the actual shape. Never fill gaps with procedural buildings or default heights. Evaluate a licensed, georeferenced 3D Tiles example separately. Require provider permission for caching, modification, combination and offline export.

Normalize horizontal coordinates, vertical datums, units, survey dates and resolution before blending. Allow a local translation or control points when two pictures disagree. Warn about a significant height mismatch. Let one dataset own the surface when a merge is unreliable. Keep ordered, reversible masks in the workspace. Flatten only the displayed result and retain attribution for every contributing source.

### Data budget

- Ship a coarse globe and a small starting area. The browser streams missing visible tiles from VersaTiles by default. Offer [local-only startup](index.html?offline) and a saved network preference. Explain which provider receives visible tile coordinates.
- Select detail from visible coverage, projected error and a user limit. Prioritize the focus point. Keep the coarser surface until replacements are drawable. Bound concurrent work, memory, bandwidth and disk independently. Cancel irrelevant requests and respect backoff.
- Native settings should include allowed providers, maximum resolution, cache size, metered-network policy and a way to inspect or clear saved regions. A private or shared workspace should carry references and edits only where redistribution is permitted. Each participant chooses network access locally.

## Implementation boundary

Treat the candidate like an interactive specification. Capture the starting scene, named actions and measurable outcomes. The durable examples are geographic anchors, focus transitions, camera poses, coverage and edit results. The demo's JavaScript objects, script-wrapped tiles, spherical projection, global state, quadtree and rendering library are disposable.

Before coding in Rust, write the acceptance scenarios below as input and observation pairs. Review how they fit the existing workspace, controls, simulation and asset systems. Benchmark native alternatives for precision, collision, tile selection and scheduling. Choose a native representation after measuring those constraints. Keep the scenario recordings and screenshots as references, with tolerances for positions, scale and motion. Avoid making the browser save format or frame timings a compatibility requirement.

## Proposed delivery gates

- [x] **Browser review** — full-screen Scale, spherical walking and flight, Square, seed pair, portal editor, placement, local persistence, real map samples, optional streaming, source masks and surface strokes.
- [ ] **Approve interaction** — walk both ways, author and revisit an entrance, test drag and wheel, settle the dock choices and confirm the sample views.
- [ ] **Native focus** — implement workspace ownership and the portal transaction first. Test a blocked destination, a removed pair, a high-speed crossing, shared permissions and repeated round trips with one active camera.
- [ ] **Native planet** — exercise surface, orbit and the outer tour with one anchored object. Verify no drift after a full orbit, no pitch flip at high latitude, no penetration on fast descent and no visible base grid on Scale.
- [ ] **Streaming and editing** — verify empty cache, partial coverage, slow connection, provider failure, changes in elevation during walking and edits across tile boundaries. Test undo and persistence independently of map cache eviction.
- [ ] **Detailed local geometry** — compare the same building in imagery, footprint, surveyed mesh and collision. Reject double roofs, buried entrances and invisible floors. Profile large scenes with network and GPU budgets before choosing defaults.

No native code or workspace migration is part of this review.
