# Lynx files to keep

The two editable projects take **47.62 MiB** together. White, Ice and Black share one mesh with 723 vertices and 1,362 triangles. Select a scene in Blender to switch styles. Material Preview or Rendered shows Ice's transparency. All three use the 74-bone rig and the 595-frame timeline from Silver.

| Project or input | Bytes | MiB | Purpose |
| --- | ---: | ---: | --- |
| [lynx_v4.blend](../lynx_v4.blend) | 46,237,515 | 44.10 | Latest winter model, groom, controls and animation |
| [lynx_facets.blend](../lynx_facets.blend) | 3,699,137 | 3.53 | All three low-poly styles with the same actions |
| [lynx.blend](../lynx.blend) | 16,562,730 | 15.80 | V1 rig and original actions used by the winter generator |
| [lynx_v3.blend](../lynx_v3.blend) | 31,993,879 | 30.51 | Packed reference images and starting scene for the winter generator |
| [lynx.bin](../lynx.bin) | 9,130,884 | 8.71 | Existing in-app Lynx asset |
| [lynx_v2.blend](../lynx_v2.blend) | 20,929,788 | 19.96 | Historical version, optional for rebuilding |

Keep the [winter](../winter) generator, [actor](../actor) sources, this viewer directory, the component's Rust and export files, the interface integration and the manual workflow. The dedicated Lynx files in Git total about **123.11 MiB**, including V2. Sizes refer to file contents on disk.

The local **trash/lynx.html** and **trash/lynx-view/** travel together. They take **115.76 MiB** outside Git, including the rendered gallery, reference images, silent clip and playback data. Keep the six original numbered PNGs and **eurasian_lynx_walking.mp4** in **trash/** to regenerate the gallery. These inputs total **23.34 MiB**. The Blender autosave and generated files under **target/** are separate from the tracked projects.

## Rebuilding the viewer

Use Blender 5.3.1, Python 3 and FFmpeg. The gallery takes the extracted **daylight** and **turns** artifacts from the [Lynx workflow](../../../../../.github/workflows/lynx.yml). Point the last two arguments at their extraction directories. The existing **trash/lynx-view/** directory also works for both arguments when reusing the gallery. Run from the repository root.

```sh
lynx=crates/components/src/lynx
out=target/lynx/viewer
mkdir -p "$out"
blender -b --factory-startup --python-exit-code 1 -P "$lynx/viewer/Facets.py" -- "$lynx/lynx_v4.blend" "$out"
blender -b "$lynx/lynx_v4.blend" --python-exit-code 1 -P "$lynx/winter/Bake.py" -- "$out/lynx.bin"
python3 "$lynx/viewer/Build.py" trash/lynx.html \
  --binary "$out/lynx.bin" --facets "$out/facets.json" --poses "$lynx/winter/Poses.py" \
  --references trash --day "$out/daylight" --turns "$out/turns"
```

The low-poly mesh and joint transforms load first. Selecting Silver loads the larger winter cache. Renders and Compare show the original winter project. The low-poly variants are available in Blender and the HTML viewer. The in-app asset stays unchanged.
