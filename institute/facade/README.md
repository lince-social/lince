# Park Facade

Open [index.html](index.html) in a recent desktop browser with WebGL 2. Opening the tab stands in for entering Park. Missing map tiles stream automatically from VersaTiles, which receives the coordinates of the tiles in view. For local samples only, [open offline](index.html?offline) or turn off **L → Map access → Stream visible tiles**. The switch is saved in this browser.

Start with **E** to take the Stonehenge portal to Square. Hold **W** on the grid until the white point enters the return platform. See the [interaction plan](PLAN.md) and [Rust checklist](../trails/workspace.md#scale-native).

## Porto Alegre

Press **P** from either workspace or [open Porto Alegre directly](index.html#porto-alegre). This starts above 30.04740° S, 51.17429° W with north up. Drag the map down to travel north past the local sample. The next streets load at the same zoom. Scroll out to see the wider city, then zoom toward a block. The camera angle, distance and viewport determine the level of detail. At close range the viewer redraws the most detailed available vectors.

Press **L** to choose **Terrain** or **City**. Terrain combines imagery and elevation. City draws mapped streets, water, land use and building outlines on that same floor. Under **City detail**, independently switch street names, building footprints, and places and symbols on or off. Hiding footprints leaves the street blocks visible.

Under **View distance**, choose **Auto** or a ground radius from **500 m** to **100 km**. Auto extends the range on high terrain and as you climb. The panel shows when a short range has to expand to cover an overhead view. Longer ranges can load more tiles. Beyond the range you see the coarse globe. **Distance fog** starts off and only affects the fade toward the horizon. Both settings persist across Walk, Fly and Orbit. Try the Matterhorn with fog off and switch between 5 km and 25 km.

Use **Paint an area** to choose the radius and the local source. Click or drag on the map. Release to apply the stroke. Escape finishes. Ctrl Z or Cmd Z undoes one stroke. Local strokes take priority over the global view, with the last stroke on top. A City stroke needs vector coverage.

## Try a world pin

At Stonehenge, turn toward the open meadow. Press **B → Pin a room** and click level ground clear of the stones and portals. Choose **Face the door**. Hold **W** to push the door inward. Look down as you walk through to roll the ball. The foundation stays at its original latitude, longitude, elevation and orientation. Find the room under **G** or reset its motion under **B**.

For a precise pin, use **B → Place a field note**, click the ground and expand **Position**. Enter decimal degrees. **Hold elevation** uses metres above the reference sphere. Leave it off to follow the floor when terrain changes.

## Try it

- **Explore** — Drag to look. Move with WASD, hold Shift for speed, use Space to jump. Tap F for flight, Space to rise and Q to descend. M captures the mouse. Release with Escape. Roll out to orbit, drag the planet and roll in toward the pointer. Double-click a location to approach it. Home resets the current view.
- **Link** — In Edit (B), choose Place a portal. Enter target coordinates, adjust the radius and choose whether to add a return platform. Choose location, then click the ground. In ordinary use, walk onto a platform or click its label. Right-click the label to move it or change its arrival. Try placing a field note as a landmark.
- **Compare** — Open Destinations (G) for the overhead Salisbury view, the Matterhorn or Porto Alegre. Use Edit (B) to dig or raise the ground.
- **Explore elsewhere** — Use the globe or **G → Go to coordinates**. Try latitude −29.9851, longitude −51.1589 and height 7800 m. Switch between City and Terrain without moving the camera. See [data credits and limitations](SOURCES.md).
- **Start over** — Open the workspace name at bottom left and choose Reset demo. Positions, edits, settings, notes and links are stored in this browser where local storage is available. A different URL or browser can have different state.

## Scope

The earth and grid each fill the entire viewport. Only the focused workspace advances. The example includes Earth and nearby space up to 65,000 km above the ground. The rest of the astronomical tour, real Park authentication, collaboration and permissions are future work.

Stonehenge is a procedural landmark in an illustrated meadow. The imagery, elevation samples and street data are real, with limited resolution and coverage. Detailed tiles use Web Mercator and stop near 85° latitude. Offline views fall back to the global image outside the samples. City shows mapped footprints only. No heights, roofs or facade shapes are inferred.

In Walk and Fly, distant labels disappear and nearby labels are checked against the floor, stones and placed rooms. The terrain test samples the line of sight and can miss very narrow obstructions. The room is a placement experiment with a spring hinge, walking collisions and a ball rolling on a bounded floor. The demo keeps the ball inside, simulates contact near the visitor and leaves flight unrestricted by walls. Full rigid-body dynamics and registered city geometry belong to the native work.

## Iteration

Edit the source and reload. The common dock and panels live in `shell.js` and `park.css`. Focus, input and portal crossing live in `motion.js`. The example state and spatial math live in `world.js`. The renderer, local scene and room live in `globe.js`, `landmark.js` and `room.js`. Map selection and rendering live in `tiles.js`. Requests, backoff and caching live in `sources.js`. Street styling, symbols and label placement live in `city.js`.

For a single portable file, run `node pack.cjs /path/to/Park-Facade.html` here. Keep generated copies out of the source folder.

The smoke test uses Playwright Core and Chromium. It covers the portal round trip, placement, persistence, room contacts, hidden markers, ground edits, local masks, labels and camera changes. It intercepts tile requests and tests cache reuse, a temporary failure, zoom refinement and rate limiting without hitting a public service.

From this folder with Node and Chromium on the path, run

```sh
scratch=$(mktemp -d)
export HOME="$scratch/home" XDG_CACHE_HOME="$scratch/cache" XDG_CONFIG_HOME="$scratch/config"
export XDG_STATE_HOME="$scratch/state" XDG_DATA_HOME="$scratch/data" XDG_RUNTIME_DIR="$scratch/runtime"
mkdir -p -m 700 "$HOME" "$XDG_RUNTIME_DIR"
npm install --prefix "$scratch" --no-save --ignore-scripts playwright-core@1.55.0
export CHROMIUM="$(command -v chromium)" NODE_PATH="$scratch/node_modules"
export OUTPUT="$PWD/../../target/facade"
mkdir -p "$OUTPUT"
node smoke.cjs
```

Pass the packed HTML path as the first argument to exercise a portable build. Captures go to `OUTPUT`. Omit that variable to skip them.
