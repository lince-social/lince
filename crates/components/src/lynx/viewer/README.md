# Lynx viewers

Build the self-contained player with Python 3, Rust and the WebAssembly standard library. The HTML runs locally in a browser with WebGL 2 and WebAssembly. It uses the desktop controller and skeleton sampler. The [Lynx studio workflow](../../../../../.github/workflows/lynx.yml) also publishes a ready-to-open `lynx-viewer` artifact on a successful **facets** review.

Open the viewer in **Home range** or add `?behavior=directed&pose=lie` to start with a held pose. Choose **Behavior** to edit the timing, decision weights, radius, play objects and interaction methods for the session. Use **Map** to choose a destination. The arrows show where the lynx faces and the circle shows the home boundary. Choose **Actions** to look, swat, reach, jump or target a play object. The last command waits for the current movement to finish. See the [preset guide](../README.md#behavior).

Drag to turn and scroll to zoom. Space pauses or resumes. Across the animation studies, the arrow keys step through frames. The snow walk study loops. The remaining clips finish once. **Light & detail** lets you compare the three mesh resolutions or leave selection on Automatic.

```sh
rustup target add wasm32-unknown-unknown
lynx=crates/components/src/lynx
mkdir -p trash
python3 "$lynx/viewer/Build.py" trash/lynx-low.html --compact
node "$lynx/viewer/Checks.cjs" trash/lynx-low.html
```

| Keep | Bytes | Purpose |
| --- | ---: | --- |
| [lynx_facets.blend](../lynx_facets.blend) | 2,380,666 | Editable White, Ghost and Black scenes |
| [facets.bin](../facets.bin) | 407,297 | All three styles, three resolutions and ten animations |
| [facets](../facets) and [winter](../winter) | | Geometry, motion generation and export code |

The close mesh has 1,143 vertices and 2,178 triangles, including six tapered whiskers visible only at close range. Medium uses 1,162 triangles and Distant uses 682. The three styles share the mesh buffers. The walk contains ten independently timed strides, with a separate **Start & stop** clip that includes the first and last steps.

## Full gallery

The local **gallery/lynx.html** in the archive uses its adjacent **lynx-view** folder and loads Silver from the [external archive](../README.md#building-the-taiga-scene) only when selected. The Renders and Compare tabs show the original winter version. Walk study pairs each section of the reference video with a stride at that camera angle. Silver keeps its own shorter timeline.

Keep the six numbered reference PNGs and **eurasian_lynx_walking.mp4** in **references/** in the archive to rebuild. Use FFmpeg and the extracted daylight and turns artifacts from [Lynx studio](../../../../../.github/workflows/lynx.yml). The existing **gallery/lynx-view** folder also works for the last two arguments. If the archived playback file is missing, bake it first with [the winter exporter](../README.md#v4-runtime-data).

```sh
archive="${LYNX_REALISTIC:-$HOME/git/lynx-realistic}"
lynx=crates/components/src/lynx
python3 "$lynx/viewer/Build.py" "$archive/gallery/lynx.html" \
  --binary "$archive/playback/lynx.bin" --external-silver "$archive/playback/model.js" \
  --poses "$lynx/winter/Poses.py" --references "$archive/references" \
  --day "$archive/gallery/lynx-view" --turns "$archive/gallery/lynx-view"
```

For a portable gallery, omit `--external-silver` and copy the HTML with its adjacent folder. Use `--single` to embed the entire gallery in one large file. Pass `--facets PATH` to preview an experimental playback file.
