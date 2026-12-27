# Park

## Before login

Run the [release check](../../packaging/linux/park.md#checks-and-current-limits) once per published binary. Allow about 30 seconds for layout, typing, clicks, Geist replay, rule installation and undo, plus two virtual displays and a moving Wayland client. Reuse the results when the Park login package matches the tested revision in `target/park-check-*/build.json`.

## Next Park login · about five minutes unattended

Release #642 (`9455d40f3`) completed the first hardware pass. Resume with a binary containing the fixes below. Start only when the owner resumes from Park. Use timeouts, a private workspace and scratch HOME and XDG directories for clients. Keep the internal screen usable. Never lock, suspend, switch VT, reboot, log out or replace the host.

| Budget | Check | Why |
| --- | --- | --- |
| 1 min | Check `lince --park-status` for the active unlocked DRM host, revision and PID. Save display, GPU and accessibility settings. With a reader attached, use **Identify** and read another control after the labels disappear. | Both labels must appear once and the reader must stay responsive. |
| 1 min | Try HDMI at 1280 × 720, 60 Hz if offered. Let it expire. Try again, **Keep** the mode, then restore the original mode. | Compare the settings heading, actual picture and status at each change. Check for new stray flip events. |
| 2 min | Use **Preview arrangement** for HDMI scale 1.25, magnification 1.25 and 90° rotation. Drag from a test client across the boundary and release. Focus and type. Let the trial expire. | Verify magnification in status and on screen, continuous coordinates relative to the original window, and restoration of all three values. |
| 1 min | Discard drafts, restore the reader setting, close test clients and compare settings and counters. Save evidence under `target/`. | Verify the same host is responsive and has no pending trial. |

Finish early when clear. Compare status before and after each change on the same host and output. Stop display changes if the revision differs or recovery is uncertain. Continue independent checks. Report failures and unmeasured paths separately, then **stop for review**.

## Already covered on #642

Idle wakeups, keyboard focus, touch, pen and composed playback passed. Repeat only after relevant changes or failures. For playback, use one generated 60 fps clip windowed, partly covered, fullscreen and windowed again. Compare picture, pause and resume, presentations, releases, GPU time and errors. Record direct scan-out and overlays only if their counters advance. Neither path was exercised on #642.

Reserve the [full Geist benchmark](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) and its audit for performance studies.

## Physical checks with the owner

Wait for a separate request. Ask only for physical actions such as reconnecting a cable, positioning a sensor or logging back in with a new host. The agent handles monitor changes, input and verification.
