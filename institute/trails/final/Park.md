# Park

**Start only when the owner resumes from Park.** Work unattended while the owner sleeps. Finish as soon as the evidence is collected.

Keep the session accessible. Never lock, suspend, reboot, log out, replace the compositor or disable the last usable display. Use timeouts and a tested return path. Record blocked checks and continue independent work.

## 1. Verify the session and rollback

- [ ] Confirm Park is running. Record the host and client revisions. Save the display layout, modes, scale, rotation and GPU settings. Use a private workspace and scratch HOME and XDG directories.
- [ ] Keep the internal screen active. Preview 1280 × 720 at 60 Hz on HDMI if supported. Verify rollback after 15 seconds. Repeat with **Keep**, then set 1920 × 1080 at 60 Hz and scale 1 for timing.

## 2. Measure Geist once

Reuse the [audited release](https://github.com/lince-social/lince/blob/3ae16d97da618759405e44070b0d6754563801db/institute/trails/final/Park.md#offscreen-report) with the [timing and report commands](../../../.github/park-fixtures/geist/README.md#deferred-park-timing).

```sh
revision=fabf95c1abc84f669f91f3a2805c2c623d49621b
run=51889419103
audit=target/geist-audit/51889419191/acceptance-5te6z4bw/audit.json
bundle=target/geist-audit/$run/display-h4im4bm3/payload/isolated
```

- [ ] Verify the bundle against the audit. Run `--host park --isolated --suite all` on the plugged-in, idle laptop. Allow 7–9 hours. Avoid concurrent builds, downloads and tests.
- [ ] Monitor the driver and progress log. After an interruption, confirm the driver stopped and the session is healthy. Resume at the first unfinished case with `--start-at NAME` in a fresh directory. Keep pairs together.
- [ ] Check all 375 reference cases and 165 complete pairs against the [timing and resource limits](../../../.github/park-fixtures/geist/verify.py). Report the worst repetition per scale.
- [ ] Check the single preview’s rule effect at frame 270 and the hidden preview’s audio and video continuity. Require five ordered effects per mode, no hidden picture uploads and at least 594 of 600 frames on time in each unstalled visible mode.

## 3. Test the desktop independently

Automate clicks, pointer movement, keyboard, touch and pen input. Verify each change and restore settings between experiments.

- [ ] Verify **Identify** labels, mixed resolutions, refresh rates and scales, magnification, 90° and 180° rotation, and disabling and re-enabling the secondary display.
- [ ] Check pointer, touch and pen alignment after each change and simulated reconnect. Switch virtual terminals only with a proven automatic return.
- [ ] Compare composition, windowed overlay and full-screen direct scan-out with generated video and a Vulkan client. Record frame counts, GPU time and missed flips. Test adaptive sync and tearing where supported.
- [ ] Compare GPU priorities on the same workload and measure idle wakeups. Measure physical input-to-light latency separately if equipment is connected.

## 4. Restore, report and stop

- [ ] Restore and verify the original settings. Save traces under `target/`. Report revisions, evidence paths, failures, retries and unmeasured checks. Keep scripted input, Park presentation and physical measurements separate.
- [ ] **Stop for review.** List any actions that still require the owner and explain why.

## Physical checks with the owner

Wait for a separate request. Ask only for actions the agent cannot simulate or safely reverse, such as reconnecting hardware, positioning a sensor or logging back in after a host update. New clients can run in the current session. The agent handles all testing.
