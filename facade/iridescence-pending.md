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

- [ ] Remove Bubbles from the slider list, help, randomization, live motion, presets, pixel inspection and both renderers. Keep Cells and Hammered. There are 88 controls in the demo.
- [ ] Open each new editor session with Mosaic locked at zero. Do the same on Reset. If a starting range excludes zero, extend its nearest endpoint to zero in the draft. Opening the editor must leave the saved appearance untouched.
- [ ] Keep Mosaic out of randomization and live moves while locked. Allow deliberate edits and unlocking. Preserve explicit choices when loading a preset, undoing, redoing or switching views within a session.

## Checks before marking these complete

- [ ] Compare the native CPU and GPU renderers against the approved demo with the same seeds, colors, weights and fractional drift. Check neutral, random and strong Brushwork on the square, circular avatar and lynx coat.
- [ ] Check the control order, preset round trips, slider previews, generation history and live playback with the revised set. Verify fresh and reopened editors for users, Fiotes and the lynx.
