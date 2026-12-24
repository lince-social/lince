# Physical Park checks

- [ ] Wait for the owner to request Park, then follow the [Geist audit and display procedure](../final/Park.md) on one revision. Keep the motion, media, preview, memory and idle measurements separate from offscreen runs.
- [ ] With the owner, test mixed displays, Identify, disable and re-enable, magnification, quarter and half turns, Keep and automatic rollback after 15 seconds. Check cursor, touch and tablet alignment, hot-plug and return from a virtual terminal.
- [ ] Compare windowed overlay, full-screen direct scan-out and ordinary composition with video and a Vulkan client. Check overlay and direct frame counters, GPU time, missed flips, adaptive sync and tearing requests on capable hardware.
- [ ] Compare GPU priority settings on the same workload. Measure physical pointer-to-display latency and sustained idle wakeups separately from scripted input timings.
