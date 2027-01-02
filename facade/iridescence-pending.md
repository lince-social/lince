# Iridescence changes awaiting Rust implementation

The [standalone generator](icon-iridescent-demo.html) and the [Xeno demo](xeno-demo.html) are the working versions. Keep this list current as the demo changes. Leave Rust unchanged until the user approves the design. The [native feature list](iridescence.md) describes the last implementation.

## Brushwork

- [ ] Keep all ten Brushwork controls. At zero, leave the underlying pattern untouched. Let strong settings preserve quiet areas, color gradients and the main highlight.
- [ ] Replace the repeating grid of short dabs with continuous strokes. Vary the direction, center and curvature with the seed. Follow bends and pigment flow so the same brush settings produce distinct compositions.
- [ ] Combine the local strengths of the shape controls using their root sum of squares. Let Paintiness set the intensity and negative Paintiness soften both the marks and the fine texture.
- [ ] Make Width and Length set the scale across and along each stroke. Use Slant, Splay and Taper to change its path, spread and ends. Bristles, Dry brush and Impasto control fine grooves, broken coverage and raised highlights.
- [ ] Carry color along the strokes. Marbling should leave strands of distinct pigments near blended regions, with smooth variation in separation. Avoid scattered speckling and abrupt changes at cell boundaries.
- [ ] Let Randomize explore the brush shape controls more widely while respecting locks and ranges. Match the demo’s distribution for these eight controls. Keep the other slider groups independent.

## Surface and shape

- [ ] Remove Bubbles from the slider list, help, randomization, live motion, presets, pixel inspection and both renderers. Keep Cells and Hammered. Keep the 88 original controls that remain after this removal, plus the nine controls below.
- [ ] Open each new editor session with Mosaic locked at zero. Do the same on Reset. If a starting range excludes zero, extend its nearest endpoint to zero in the draft. Opening the editor must leave the saved appearance untouched.
- [ ] Keep Mosaic out of randomization and live moves while locked. Allow deliberate edits and unlocking. Preserve explicit choices when loading a preset, undoing, redoing or switching views within a session.

## Seed variation and composition

- [ ] Add **Composition** and **Structure** at the top of the slider list. Include all 97 controls in search, help previews, ranges, locks, undo and redo, generations, local presets, profile pictures, Fiotes, live motion, the lynx and the canvas. Mark controls that affect the entire picture as direct values in the inspector.
- [ ] Start fresh recipes at **Diversity +65**, **Scale 0** and **Dominance 0**. Lock these three values against randomization and live movement by default. Allow deliberate edits, unlocking and saved choices. Start all six Structure controls at zero.
- [ ] Let Diversity vary the mathematical structure of the picture continuously. Positive values broaden the differences in geometry, surface noise, wave frequencies, weight distributions and future random palettes. Negative values reduce variation and keep random rolls closer to the chosen settings. With all nine controls at zero, reproduce the original renderer for an existing seed, palette, drift and weights.
- [ ] Apply Scale directly to global sampling coordinates. Show the multiplier next to the slider. Each 50 points doubles or halves feature size over the range 0.25× to 4×. Keep the scale independent of output resolution, the seed and the number of tiles. Preserve seams and overlap at every zoom.
- [ ] Let Dominance choose how concentrated the influence of the active weights will be. At −100 apply each weight at full strength before local variation. At zero allow the seed and Diversity to choose the distribution. Toward +100 let fewer characteristics lead. Keep zero weights inactive and retain the sign of signed weights.
- [ ] Build one field of four seeded centers. **Attraction** draws currents toward them or pushes them away. **Branching** changes the forks between neighbors. **Valleys** changes the depth of basins and ridges. **Faults** shifts adjacent currents along sharper breaks. Feed the displacement into pigment placement and waves, and combine the new contours with radial and folded shapes before calculating light.
- [ ] Vary the scale, orientation, frequency spacing, relative amplitude and ridge response of the noise octaves. **Stretch** elongates the field along opposing axes. **Roughness** shifts energy from broad currents toward fine detail. Keep all these effects continuous and independent of rendering order.
- [ ] Give Randomize a broader distribution across secondary weights, with variable emphasis per slider group. Honor user ranges, fixed values, locks, hidden groups and Keep seeds. Keep the same set of weights within each generated batch.
- [ ] Use a separate deterministic stream for random palettes, including Auto color count. Explore near-monochrome, saturated, muted, metallic, pastel, dark and high-contrast combinations. With the same color settings and theme, entering the same seed reproduces the suggested colors. Preserve fixed swatches on seed changes, keep Lince tokens within the theme and save the resolved swatches with the recipe.
- [ ] Share the seed calculations between CPU and GPU. Rebuild dependent waves for each Diversity and Dominance position in the held-slider cache. Verify cached results against independent renders for all nine controls, including live drift, non-square views and compositions stretched across export tiles.

## Slider cache

- [ ] Freeze the render order when a pointer or key starts a drag. Start at the pressed value or the current keyboard value. Alternate one step lower, one higher, two lower, two higher and so on, skipping positions outside the allowed range.
- [ ] Use one fixed queue per hold. Moving the thumb only selects the preview. Never reorder, cancel or restart the remaining work because the pointer moved. Keep completed values while a photo is temporarily out of view.
- [ ] Share identical photos. If a photo lacks the color being adjusted, count its unchanged image as ready for the entire range. Reuse the visible full-resolution frame, cached results and work already in flight. Render each distinct combination of seed, drift, palette, settings and resolution at most once per hold.
- [ ] Submit consecutive values together, even when editing a single photo. Keep several batches in flight within device limits. Share the seed and wave calculations across values, skip inactive waves and transfer completed pixels asynchronously for the square and lynx. Use the same queue with CPU workers.
- [ ] Mark a position ready when every participating photo has its full-resolution result. Show the nearest ready preview while waiting for the exact value. On release keep the selected result, including one already rendering, and free the temporary cache. Escape or pointer cancellation restores the original photo.
- [ ] Compare stationary and moving holds at equal resolution. Check identical submission order, render count, cache fill time, input responsiveness, release during a batch, repeated drags and cancellation in both the editor and gallery.

## Expand one seed on a canvas

- [ ] Add a Canvas view to the generator and an action on a selected generation. Carry its seed, fractional drift, colors, weights, locks and ranges into the view. Pause motion while composing and resume the previous playback state on return. Keep the existing square, avatar and lynx views independent of canvas dimensions.
- [ ] Start at 1024 × 1024 centered on the seed. Accept each dimension from 1 to 8192 pixels, offer common square, portrait, landscape, ultrawide and 4K sizes, and swap width and height. Center typed size changes on the current position.
- [ ] Drag any edge or corner to resize while holding the opposite edge or corner fixed. Drag the image to pan, edit integer X and Y center offsets from −8192 through 8192, and provide a recenter action. Arrow keys move one pixel. Shift and an arrow move by a full width or height. Escape cancels a drag. Record each gesture once in Xeno’s edit history.
- [ ] Keep a single continuous pattern with 1024 pixels per original square at Scale 0. Sample pixel centers in absolute coordinates. For each axis, subtract half the span rounded down from its center to find the first pixel. Keep all overlapping pixels identical as the canvas expands, shrinks or moves, including odd dimensions and negative offsets.
- [ ] Continue depth and lighting smoothly through the old square boundary. Use the same seed to vary the placement of light and pigment farther out so the pattern remains visible. Keep waves continuous across every region. Never stretch the original, repeat a square, or randomize each tile separately.
- [ ] Keep the seed, palette, randomization and slider controls available. Use rectangular previews and include the region and resolution in cache keys. Maintain the fixed slider queue. Fit previews to the available space, reduce work during a drag, then refine on release.
- [ ] Export a PNG at the exact requested dimensions. Freeze the recipe and bounds when export starts, render in tiles of up to 1024 × 1024, and show progress with cancellation. Keep the seed, dimensions and position in the file name.
- [ ] Check both CPU and GPU paths. Compare four adjoining PNGs and an overlapping crop against one full render pixel for pixel. Cover non-square regions, partial tiles, off-center positions, undo and redo, slider holds, cancellation and switching back to the square editor.

## Checks before marking these complete

- [ ] Compare the native CPU and GPU renderers against the approved demo with the same seeds, colors, weights and fractional drift. Check neutral, random and strong Brushwork on the square, circular avatar and lynx coat.
- [ ] Check the control order, preset round trips, slider previews, generation history and live playback with the revised set. Verify fresh and reopened editors for users, Fiotes and the lynx.
