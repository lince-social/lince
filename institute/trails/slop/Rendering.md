# Rendering

- [ ] Measure the cost of enabling shadows on packed summaries. Try batching shadow draws and check command counts and damage in `partial_redraw`, `null_host` and `images_null`.
- [ ] Validate `window-unmap` in a disposable nested compositor. Check hide, remap, resize and the first presented frame after the window returns.
- [ ] Validate `material-texture` on the software renderer and reference GPU. Check local texture import, replacement and removal before enabling it by default.
- [ ] Report opaque regions for native panels so backdrop blur covers only the intended area. Check a translucent canvas window between other items and compare partial redraws with full redraws.
- [ ] Refresh already visible summary titles when the CJK font arrives. Check that the correct glyphs and bounds appear without opening the item.
- [ ] Check text sharpness and selection rings in 3D and captured views. Compare a live view with its capture after zoom and resize.
