# Park

**Start live tests only when the owner resumes from Park.** Work unattended while the owner sleeps. Finish as soon as the evidence is collected.

Keep the session accessible. Never lock, suspend, reboot, log out, replace the compositor or disable the last usable display. Use timeouts and a tested return path. Record blocked checks and continue independent work.

## Prepare Geist before Park

- [ ] Update the [display patch](../../../.github/park-fixtures/ws110/bridge.patch) to preserve the driver's new failure details. Review changed controls and types and update their [source audit](../../../.github/scripts/geist_inventory.py) records.
- [ ] Run [Geist integration](../../../.github/workflows/geist.yml) with full acceptance and [Geist native display](../../../.github/workflows/geist-display.yml) in parallel. Pin both to one commit with the release’s product code. Verify the audit and [display bundle](../../../.github/park-fixtures/geist/README.md#prepare-the-artifact) against that commit.
- [ ] Check the software rehearsals. Run the [64 headless Intel cases](../../../.github/park-fixtures/geist/README.md#check-the-iris-xe-while-remaining-in-niri) when the laptop is idle. Save the verified paths and run IDs for the live session.

## 1. Verify the session and rollback

- [ ] Check the running compositor’s `--build-info` against the owner’s [Linux release](https://github.com/lince-social/lince/actions/runs/52117818256) (`7bb58197e`). Record host and client revisions separately. Save the display layout, modes, scale, rotation and GPU settings. Use a private workspace and scratch HOME and XDG directories.
- [ ] Keep the internal screen active. Preview 1280 × 720 at 60 Hz on HDMI if supported. Verify rollback after 15 seconds. Repeat with **Keep**, then make HDMI the only 1920 × 1080 output, at 60 Hz and scale 1.

## 2. Measure Geist once

- [ ] If the host, audit or bundle is unverified, skip timing and continue with independent desktop checks. Otherwise run the instrumented release as a nested client using the [timing and report commands](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) with `--host park --isolated --suite all`. Reserve 7–9 hours on the plugged-in, idle laptop. Avoid concurrent builds, downloads and tests.
- [ ] Monitor the driver and progress log. After an interruption, confirm the driver stopped and the session is healthy. Resume at the first unfinished case with `--start-at NAME` in a fresh directory. Keep pairs together.
- [ ] Check all 375 reference cases and 165 complete pairs against the [timing and resource limits](../../../.github/park-fixtures/geist/verify.py). Report the worst repetition per scale.
- [ ] Check the single preview’s rule effect at frame 270 and the hidden preview’s audio and video continuity. Require five ordered effects per mode, no hidden picture uploads and at least 594 of 600 frames on time in each unstalled visible mode.

## 3. Test the desktop independently

Automate clicks, pointer movement, keyboard, touch and pen input. Verify each change and restore settings between experiments.

- [ ] Verify **Identify** labels, mixed resolutions, refresh rates and scales, magnification, 90° and 180° rotation, and disabling and re-enabling the secondary display.
- [ ] Check pointer, touch and pen alignment after each change and simulated reconnect. Switch virtual terminals only with a proven automatic return.
- [ ] Compare composition, windowed overlay and full-screen direct scan-out with generated video and a Vulkan client. Record frame counts, GPU time and missed flips where observable. The standard host lacks `--park-trace`. Report missing counters separately. Test adaptive sync and tearing where supported.
- [ ] Compare GPU priorities on the same workload and measure idle wakeups. Measure physical input-to-light latency separately if equipment is connected.

## 4. Restore, report and stop

- [ ] Restore and verify the original settings. Save traces under `target/`. Report revisions, evidence paths, failures, retries and unmeasured checks. Keep scripted input, Park presentation and physical measurements separate.
- [ ] **Stop for review.** List any actions that still require the owner and explain why.

## Physical checks with the owner

Wait for a separate request. Ask only for actions the agent cannot simulate or safely reverse, such as reconnecting hardware, positioning a sensor or logging back in after a host update. New clients can run in the current session. The agent handles all testing.
