# Park

## Already checked before login

[Linux `9455d40f3`](https://github.com/lince-social/lince/actions/runs/52121853946) passed 111 steps covering layout, typing, clicks, Geist replay, rule installation and undo. Two virtual displays and a moving Wayland client worked on Iris Xe. Repeat the [release check](../../packaging/linux/park.md#checks-and-current-limits) only for a new binary. Allow about 30 seconds.

## In Park · about 15 minutes unattended

Start only when the owner resumes from Park. Use timeouts, a private workspace and scratch HOME and XDG directories for clients. Keep the internal screen usable. Never lock, suspend, switch VT, reboot, log out or replace the host.

| Budget | Check | Why |
| --- | --- | --- |
| 2 min | Use `lince --park-status` to verify the active, unlocked DRM host, revision and PID. Save display and GPU settings. Check **Identify** and recovery controls. | Confirm a safe way back and measure 30 seconds of idle wakeups. |
| 4 min | Preview HDMI at 1280 × 720, 60 Hz if supported. Move and click. Verify rollback, then **Keep** and restore. | Check both the 15-second timeout and explicit confirmation against the visible picture and reported mode. |
| 3 min | Change scale, magnify and rotate HDMI 90°. Drag across screens, focus and type. Simulate touch and pen where available. Restore. | One mixed layout tests coordinates, hit targets and focus together. |
| 4 min | Play one generated 60 fps clip windowed, partly covered, fullscreen and windowed again. Check picture, input, presentations, releases, GPU time and errors. | Sample each state long enough to see stalls or changes in overlay and direct scan-out. |
| 2 min | Close test clients. Restore and compare settings. Check responsiveness and pending trials. Save evidence under `target/`. | Verify recovery and group failures for one fix batch. |

Finish early when clear. Compare status before and after each change on the same host and output. Stop display changes if the revision differs or recovery is uncertain. Continue independent checks. Report failures and unmeasured paths separately, then **stop for review**.

Retest only affected steps. Investigate frame 270 and hidden playback gaps on media changes or failures. Reserve the [full Geist benchmark](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) and its audit for performance studies.

## Physical checks with the owner

Wait for a separate request. Ask only for physical actions such as reconnecting a cable, positioning a sensor or logging back in with a new host. The agent handles monitor changes, input and verification.
