# 3D views and effects

- [ ] Size the material effect texture to its projected area. Measure a moving material at several camera distances and check that the texture shrinks again.
- [ ] Make volume effects follow the active camera and scene depth. Check occlusion by nearby geometry and keep each rendering slice within its 2 ms budget.
- [ ] Calibrate shader tile costs on GPUs beyond the Iris Xe using the lowest clock. Check that expensive programs defer without delaying presentation.
- [ ] Check picking while an object is held, at a resize handle and on an edge-on slab. The object selected should be the visible one under the pointer.
- [ ] Keep flat splat previews visible under camera rotation, sort tilted clouds on refresh and handle overlapping clouds in depth order. Limit redraws to affected regions.
- [ ] Move flat splat image and ordering buffer allocation off the Stage thread. Measure model uploads and release unused 3D workspace buffers after the view goes idle.
