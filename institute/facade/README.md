# Park Facade

Open [index.html](index.html) in a recent desktop browser with WebGL 2. Opening the tab stands in for entering Park. The demo includes its renderer, textures and small map samples. It requires no account, server, installation or network access.

Start with **E** to take the Stonehenge portal to Square. Hold **W** on the grid until the white point enters the return platform. The [plan](PLAN.md) records which parts of this experience we are evaluating for Lince.

## Porto Alegre

Press **P** from either workspace or [open Porto Alegre directly](index.html#porto-alegre). This starts above 30.04740° S, 51.17429° W with north up. Drag to pan and zoom with the wheel toward the pointer. The map redraws vector geometry as you zoom. Coverage and the source geometry determine the available detail.

Press **L** to choose **Terrain** or **City**. Terrain combines imagery and elevation. City draws mapped streets, water, land use and building outlines on that same floor. Under **City detail**, independently switch street names, building footprints, and places and symbols on or off. Hiding footprints leaves the street blocks visible.

Use **Paint an area** to choose the radius and the local source. Click or drag on the map. Release to apply the stroke. Escape finishes. Ctrl Z or Cmd Z undoes one stroke. Local strokes take priority over the global view, with the last stroke on top. A City stroke needs vector coverage.

## Try it

- **Explore** — Drag to look. Move with WASD, hold Shift for speed, use Space to jump. Tap F for flight, Space to rise and Q to descend. M captures the mouse. Release with Escape. Roll out to orbit, drag the planet and roll in toward the pointer. Double-click a location to approach it. Home resets the current view.
- **Link** — In Edit (B), choose Place a portal. Enter target coordinates, adjust the radius and choose whether to add a return platform. Choose location, then click the ground. In ordinary use, walk onto a platform or click its label. Right-click the label to move it or change its arrival. Try placing a field note as a landmark.
- **Compare** — Open Destinations (G) for the overhead Salisbury view, the Matterhorn or Porto Alegre. Use Edit (B) to dig or raise the ground.
- **Explore elsewhere** — Under Earth layers (L) open Map access and enable Stream visible tiles. Use the globe or Go to coordinates in Destinations. The switch shares visible tile coordinates with VersaTiles. Reloading disables network access. See [data credits and limitations](SOURCES.md).
- **Start over** — Open the workspace name at bottom left and choose Reset demo. Positions, edits, settings, notes and links are stored in this browser where local storage is available. A different URL or browser can have different state.

## Scope

The earth and grid each fill the entire viewport. Only the focused workspace advances. The example includes Earth and nearby space up to 65,000 km above the ground. The rest of the astronomical tour, real Park authentication, collaboration and permissions are future work.

Stonehenge is a procedural landmark in an illustrated meadow. The imagery, elevation samples and street data are real, with limited resolution and coverage. Detailed tiles use Web Mercator and stop near 85° latitude. Outside the small sample areas, offline views use the global image, and some layer combinations have no local detail. Coarse boundaries can be visible. The browser uses a spherical surface and approximate placement on sloping terrain. City shows mapped footprints only. No heights, roofs or facade shapes are inferred. The camera collides with the floor and avoids standing stones while walking. Buildings, trees, detailed wall collisions, overhangs and photogrammetric meshes need further work.

## Iteration

Edit the source and reload. The common dock and panels live in `shell.js` and `park.css`. Focus, input and portal crossing live in `motion.js`. The example state and spatial math live in `world.js`. The renderer, local scene and map layers live in `globe.js`, `landmark.js` and `tiles.js`. Street styling, symbols and collision-aware label placement live in `city.js`.

For a single portable file, run `node pack.cjs /path/to/Park-Facade.html` here. Keep generated copies out of the source folder.

The smoke test uses Playwright Core and Chromium. It checks the initial floor, both portal directions, creation and reload, ground edits and undo, both views, drag masks, label switches, zoom detail and inactive state. Its online test intercepts browser requests and simulates successful responses and HTTP 429 locally.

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
