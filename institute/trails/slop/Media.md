# Media playback

- [ ] Size video decoding to the projected picture once the 3D camera settles. Account for clipping and occlusion across views and stop picture work when the last visible copy disappears.
- [ ] Test URL playback with a local fixture, including a stalled stream and a disconnected source. Check pause, resume and seeking against the sound device’s clock.
- [ ] Evaluate NV12 output for FFmpeg file playback. Test tagged BT.601 and BT.709 video in full and limited range against RGB output. Retain RGB when the tags are missing.
- [ ] Schedule a future frame directly for its target refresh and measure whether that removes the extra timer wake without showing frames early or late.
- [ ] Measure copying only changed GIF regions and sharing camera frames across viewers. Check disposal, resizing and recognition at different display sizes.
- [ ] Show a thumbnail when a stream is zoomed out to a summary.
- [ ] Measure the cost of decoding inaudible audio and check whether a hidden or muted source can keep time without decoding every sample.
