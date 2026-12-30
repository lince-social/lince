# Lynx viewers

The small player needs only Python 3 and the tracked [playback file](../facets.bin) to build. The resulting HTML is self-contained. Open it in a WebGL 2 browser. It starts playing unless the device requests reduced motion. Drag to turn, scroll to zoom and press Space to pause. Left and right arrows step through frames. Use **Light & detail** to compare the three mesh resolutions or leave selection on Automatic.

```sh
lynx=crates/components/src/lynx
mkdir -p trash
python3 "$lynx/viewer/Build.py" trash/lynx-low.html --compact
```

| Keep | Bytes | Purpose |
| --- | ---: | --- |
| [lynx_facets.blend](../lynx_facets.blend) | 2,387,741 | Editable White, Ice and Black scenes |
| [facets.bin](../facets.bin) | 405,996 | All three styles, three resolutions and ten animations |
| [facets](../facets) and [winter](../winter) | | Geometry, motion generation and export code |

The close mesh has 1,083 vertices and 2,082 triangles. Medium uses 1,162 triangles and Distant uses 682. The three styles share the mesh buffers. The walk contains ten independently timed strides, with a separate **Start & stop** clip that includes the first and last steps.

## Full gallery

The local **trash/lynx.html** uses its adjacent **lynx-view** folder and loads Silver from the [external archive](../README.md#building-the-taiga-scene) only when selected. The Renders and Compare tabs show the original winter version. Walk study pairs each section of the reference video with a stride at that camera angle. Silver keeps its own shorter timeline.

Keep the six numbered reference PNGs and **eurasian_lynx_walking.mp4** in **trash/** to rebuild. Use FFmpeg and the extracted daylight and turns artifacts from [Lynx studio](../../../../../.github/workflows/lynx.yml). The existing **trash/lynx-view** folder also works for the last two arguments. If the archived playback file is missing, bake it first with [the winter exporter](../README.md#v4-runtime-data).

```sh
archive="${LYNX_REALISTIC:-$HOME/git/lynx-realistic}"
lynx=crates/components/src/lynx
python3 "$lynx/viewer/Build.py" trash/lynx.html \
  --binary "$archive/playback/lynx.bin" --external-silver "$archive/playback/model.js" \
  --poses "$lynx/winter/Poses.py" --references trash \
  --day trash/lynx-view --turns trash/lynx-view
```

For a portable gallery, omit `--external-silver` and copy the HTML with its adjacent folder. Use `--single` to embed the entire gallery in one large file. Pass `--facets PATH` to preview an experimental playback file.
