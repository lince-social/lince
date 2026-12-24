# Display output and scan-out

- [ ] Handle a newly connected display when every startup slot is occupied. Test adding, disconnecting and reconnecting outputs without restarting Park.
- [ ] Test Stage against a mock DRM host that flips on each display’s own clock and returns `EBUSY` on a second pending commit. Verify pacing and a full redraw after resume.
- [ ] Advertise the formats each overlay plane accepts through DMA-BUF feedback. Validate composition with an overlay active and check buffer release on fallback.
- [ ] Evaluate rendering quarter turns in Stage on displays whose hardware cannot rotate the picture. Check pointer alignment and automatic rollback.
- [ ] Evaluate end-to-end 10-bit HDR output, gamma controls and display leases for VR. Require a matching render path before offering an HDR mode.
