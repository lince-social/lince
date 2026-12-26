# Park

[Final](README.md) · [Geist acceptance checks](../../../.github/scripts/geist_acceptance.py) · [Display procedure](../../../.github/park-fixtures/geist/README.md#deferred-park-timing)

<a id="park"></a>

**[Offscreen report](#offscreen-report) · Awaiting activation from Park.** The software audit passed on `fabf95c1a`. Two Intel media cases passed only on retry. Keep both open for physical timing.

Park stays outside the regular rotation. Work in three sessions, using one pinned commit for the audit, verified display build and measurements. Report the tested commit even if `main` moves. Never install the instrumented build as the desktop.

1. **Autonomous, outside Park.** Complete the software audit, prepare the display build and run the offscreen checks below. Leave the active desktop, monitor settings and input alone. Report results and remaining work, then **stop**. Wait for the owner to resume from Park.
2. **Autonomous, in Park.** Run both the Geist suite and the independent desktop checks. Automate every recoverable action, including resolution changes and input. Finish independent checks even if one is blocked. Restore settings, report and **stop again** for review.
3. **Assisted, only on a further request.** Ask for the minimum physical action or session recovery still necessary. The agent performs all setup, measurements, retries and reporting.

At each stop, list the run IDs, artifact and evidence paths, results, unresolved failures and the exact next action. Keep simulated, offscreen, Park presentation and external physical measurements distinct. Never count a rehearsal, missing sample or unsupported feature as a pass.

## 1. Autonomous work outside Park

### Geist software audit

Start with the commit intended for the display tests. Check for a completed [Geist integration](../../../.github/workflows/geist.yml) run on that commit with acceptance enabled. If none qualifies, run the workflow on `main` with `acceptance=true`.

From the repository root at the chosen commit, set `run` to the successful integration run ID and use the [verified downloader](../../../.github/scripts/geist_download.py).

```sh
revision=$(git rev-parse HEAD)
python3 -IB .github/scripts/geist_download.py "${run:?Set run to the Geist integration run ID}" audit "$revision"
```

- [x] Retain all four receipts (acceptance, regular, optimized and desktop) and `audit.json` under `target/geist-audit/`. Verify the run ID, attempt, revision and hashes. All four must come from **one successful attempt**. Collect a fresh complete run if evidence is missing or mixed.
- [x] Confirm that the interface worker ran with enforced process limits. Check staging, cancellation, rail splitting, refusal and reopening the resulting bench through the engineering worker.
- [x] Confirm 27 passing contracts with none skipped, evidence for all 16 groups, complete software and native coverage, and no unresolved source or case gaps. All 64 trials must match the regular results in both the optimized and desktop comparisons.

If a check fails, retain the evidence and finish independent checks. Use the relevant commands from the [focused checks](../../../.github/scripts/geist_focus.sh) in a Nix shell with private HOME and XDG directories, or run the corresponding Actions job. Use the worker built for that lane and leave `LINCE_MCP_TEST_BIN` unset. Fix reproducible faults, add regression tests, push coherent changes and repeat the audit on the new commit. Only measure in Park after that commit passes. Repeat the build and affected checks on any replacement commit.

### Prepare the display tests

The [display workflow](../../../.github/workflows/geist-display.yml) can build and rehearse in parallel with the audit on the same commit. Review all ten software-rendered suites. Preserve the job summary digest and verify the archive before using it locally. Follow the [offscreen Intel procedure](../../../.github/park-fixtures/geist/README.md#check-the-iris-xe-while-remaining-in-niri) on the reference GPU with `--host intel --isolated --short --suite all`. Check all 64 cases with `reference=false` and `measured=false`. Keep the verified bundle for the next session. Skip the optional visible Niri window while the desktop is in use.

### Desktop checks without a physical session

Run the relevant compositor, output configuration, input mapping and DRM policy tests in isolation. Use virtual outputs and scripted input where possible. Inventory connected outputs and supported modes read-only. Record which paths still require Park or real devices. Do not switch sessions, take over the seat or change the active outputs. **Report and stop here.**

## 2. Autonomous work in Park

Resume only when the owner is in Park and has requested this session. Verify the running session and the pinned revision. Save the original display layout, modes, transforms, scaling and policy settings. Arrange automatic rollback before any change that could interrupt control. Use a test workspace and private data. Restore the baseline between experiments and at the end.

### Unattended overnight run

The owner will be asleep and unavailable. The 7–9 hours are an estimate for the Geist suite. Finish as soon as the required evidence is collected. Do not wait for answers, add filler work or repeat successful coverage.

- Keep control of the session. Never log out, lock, suspend, reboot, replace the live compositor or disable the last usable output. Defer any transition without a tested independent return path. Check the connection and restore settings after each change. Bound every process and wait, preserve its logs and terminate only test processes on timeout.
- Supervise the long run independently of individual terminal calls. Keep its process ID, progress log and final status in the run directory. During the Intel rehearsal the terminal call ended after ten minutes while the driver continued and wrote the complete summary. Check the process, display lock and latest case before restarting anything. Never treat a lost terminal as a failed trial.
- Review existing evidence first. Run the full matrix once, without a duplicate setup pair. Its 165 passive/enabled pairs cover nine playback studies and two live controllers at three scales with five repetitions. They account for 6 h 25 min, measuring variation and the worst repetition. The other 45 cases cover controls, workflow, resources, media and idle behavior. Keep timing isolated from builds, downloads and other trials.
- Collect per-case input, scene, flip, presentation, CPU, GPU, memory, resource and failure data where applicable. Monitor progress and remaining time. On interruption inspect the first failure, confirm a healthy session and [continue from the first outstanding case](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) in a new directory. Keep complete pairs together. Stop repeating a common failure and move to independent checks. Prioritize coverage before optional debugging.
- If a fix is useful, reproduce narrowly, add a regression test and push coherent changes to `main`. Use `nix develop .#interface -c cargo fast` locally or manual Actions builds. Verify downloaded artifacts before use. Use release builds for timing. Wait for CI tests started here. Keep new results separate by revision and retest the affected paths first.
- A new client or isolated nested build can run inside the current session. A rebuilt **Park host** needs a new session to take effect. Record the running host separately from each client. Leave a host replacement and its dependent measurements for a later login with the owner. Finish the report even if fixes or hardware checks remain open.

### Geist display measurements

Verify that the [Actions display build](../../../.github/workflows/geist-display.yml) matches the revision in `audit.json`. Check its SHA-256 using the [artifact procedure](../../../.github/park-fixtures/geist/README.md#prepare-the-artifact) before reserving the laptop. Use Park’s presentation timestamps for the changed scene. Keep these results separate from offscreen Niri rehearsals.

Reserve the plugged-in reference laptop (i7-1165G7, Iris Xe, 16 GiB, SSD) for **7–9 uninterrupted hours**. Select a 1920 × 1080 output at 60 Hz and scale 1. Confirm the laptop is otherwise idle before timing. Follow the [full display procedure](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) with `--host park --isolated --suite all`. Run one case at a time in private HOME and XDG directories. Start with the Protein filter, keyboard path and edit panel checks. Use scripted input and generated media throughout.

| What the user should see | How to verify it | When it passes |
|---|---|---|
| **Motion and controls stay responsive.** | Pair passive and enabled scenes at 1, 10 and 100 copies. Use five pairs per scale with 10 s warm-up and 60 s measured per run. Check live controllers as well as playback. Switch views cold, then repeat 100 times warm and 100 with background queries. | At least 99% of distinct targets land on time. Total median Stage CPU and the added median cost each stay within 1 ms per frame. Scripted press to flip stays within 33 ms at p95 for both the initial response and the changed scene. Report host presentation separately. Background queries raise elapsed time by at most 25%. |
| **A preview or accepted change appears promptly.** | Send 600 generated 1080p frames with stereo audio in each mode (single, multiple, stalled and hidden). Time cached previews at 10,000, 100,000 and 1 million placements. Alternate Keep result and Undo. Separate the cold operation from 100 warm samples. | In each unstalled visible run, at least 594 of 600 frames meet the deadline and capture to display is at most 50 ms at p95. All four modes deliver five ordered effects each without audio gaps. The hidden view uploads no picture. Cached previews appear within 100 ms at p95. Record press to visible adoption separately from storage acknowledgement. |
| **Closing a view frees resources and idle scenes sleep.** | Alternate Welcome and Train swing across ten opens and closes. Compare the last six with the first four, separating open and closed states. Compare a quiet minute with another while 1,000 greetings wait. | Application peak stays within 8,192 MiB. Check process RSS, active GPU memory and committed GPU memory separately. Each stays within 1.25× its warm peak. Closed views release camera targets and worker leases with no growth in live items, rows or file descriptors. Waiting adds no frontend wakes, frames or policy evaluations. All 1,000 greetings activate when due and none remain after cancellation. |

Keep the verified build manifest, machine description, `summary.json` and per-case traces under `target/`. After timing, use the [Park report reader](../../../.github/park-fixtures/geist/park_report.py) on all segments in order. Check that all 375 cases ran with `reference=true` and that all 165 pairs stayed together. Report the worst repetition at each scale. A skipped target still counts. Leave any failed, missed or unmeasured check open and retain the original evidence alongside the rerun.

### Desktop and hardware checks independent of Geist

Use the same revision. Keep these results separate from the 375 cases. Drive Park through its controls, scripted pointer movement, clicks, keyboard and virtual input devices. Verify the result after each action. Use available telemetry and record any capability or equipment gaps.

- [ ] On connected outputs, change **resolution**, refresh rate and scale, including mixed configurations. Use **Identify**, disable and re-enable a secondary display, test magnification, quarter turns and half turns. Verify **Keep** and a second preview's automatic reversion after 15 seconds.
- [ ] Check cursor, touch and tablet coordinates against known targets after rotation and output changes. Simulate disconnect and reconnect where possible. Exercise a virtual terminal round trip if a reliable independent return path exists. Repeat mapping checks after each transition.
- [ ] Compare ordinary composition, windowed overlay and full-screen direct scan-out with generated video and a Vulkan client. Record overlay and direct frame counts, GPU time and missed flips. Test adaptive sync and tearing requests where supported.
- [ ] Compare GPU priority settings on the same workload and measure sustained idle wakeups. Record scripted input timings separately. Automate physical pointer-to-display measurement if suitable instrumentation is already connected.
- [ ] Restore and verify the initial settings. Report the autonomous results and identify any outstanding physical steps and why simulation cannot cover them. **Stop for the owner's review before requesting assistance.**

## 3. Deferred assistance

<a id="physical-checks-with-the-owner"></a>

Only after the owner resumes again, request help for outstanding actions that cannot be simulated or recovered autonomously. Remove any step already covered by automation.

- Connect or physically unplug and reconnect equipment when a real hot-plug event is still needed. Operate an actual touch or pen device only for hardware alignment that synthetic events cannot establish.
- Supply or position external timing equipment if needed to measure physical input through light emission.
- Return to the session or log back in only if the required transition cannot be reversed independently.

The agent runs the checks around each action, records physical evidence separately and reports any remaining gaps.

## Offscreen report

26 December 2026

**Stop here until the owner resumes from Park.** The audit and display release use `fabf95c1abc84f669f91f3a2805c2c623d49621b`. Later changes on `main`, including frame clock changes, are outside these results. No live Park measurements, display changes or session transitions were made.

[Geist integration 51889419191](https://github.com/lince-social/lince/actions/runs/51889419191), attempt 1, passed. The four verified receipts are under `target/geist-audit/51889419191/`. Use `acceptance-5te6z4bw/audit.json` and `regular-review.log` in that directory.

- All 27 contracts passed with none skipped. All 16 groups had evidence. All 2,310 native operations had positive and refusal receipts, including 997 from the mounted desktop. No source or case gaps remained. Both worker comparisons matched all 64 regular trials.
- The interface ran 86/86 cases with the CPU, memory and process controllers enabled. The bench tests covered staging, cancellation, rail splitting, rejection of invalid edits, reopening and topology checks. The separate headless engineering records report `trusted (not held: processes)`. These records establish behavior only. Credit process controls to the interface run.
- Two virtual outputs exercised mode changes, scale 1.5, Keep, manual and timed rollback, and recovery after a refused revert. The virtual Identify command requested zero visible labels. Check actual labels in Park.

[Geist native display 51889419103](https://github.com/lince-social/lince/actions/runs/51889419103), attempt 1, passed all ten Mesa suites. The verified release is `target/geist-audit/51889419103/display-h4im4bm3/payload/isolated`. Its archive SHA-256 is `6ff9e472f5ce98b167fe5460fbc8055b315444e91e379f6c661443ff90c1ec4f`. Preserve `display-h4im4bm3/verified.json`, the producer digest in `160443421322.log`, `software-review.log`, `intel-review.log` and each case directory under `target/geist-audit/51889419103/`.

| Check | Observed result |
|---|---|
| Software Vulkan | 64/64 functional cases, 26 painted controls and three native UI cases. |
| Headless Iris Xe | `intel-all` passed 62/64 at reduced process priority. Only `single` and `hidden` were repeated at normal priority in `intel-single-2` and `intel-hidden-2`. Both passed on retry. All results have `reference=false` and `measured=false`. |
| Media to investigate in Park | Single preview lost the rule effect at frame 270 despite processing all 600 frames. Hidden preview lost five audio and video blocks with no picture uploaded. The CPU package throttle count rose by 2,148 during that case. Causation is unknown. The successful single and multiple previews met 578 and 591 distinct deadlines out of 600. Check both against 594 in Park. |
| Resources and idle | Ten opens and closes ended with zero active workers. Closed GPU memory, file descriptors, items and rows stayed at their warm peaks. Waiting for 1,000 greetings added no wakes, frames or policy evaluations in the short rehearsal. |

The earlier Intel rehearsal of display build [51872036178](https://github.com/lince-social/lince/actions/runs/51872036178) also lost single-preview effects at frames 270 and 390. Its focused retry passed. Keep those traces separate under `target/geist-audit/51872036178/`. [Integration 51872040262](https://github.com/lince-social/lince/actions/runs/51872040262) failed the service selection, desktop revision and source audit. The next [build 51885235836](https://github.com/lince-social/lince/actions/runs/51885235836) failed on a missing permission choice field. The superseded jobs were canceled. Earlier display builds [51867611497](https://github.com/lince-social/lince/actions/runs/51867611497) and [51868163899](https://github.com/lince-social/lince/actions/runs/51868163899) exposed stale instrumentation. The verified runs above include the fixes and regression checks.

### Independent desktop checks

Under `target/park-offscreen-nzuxIALu/`, `tests.log` records 619 passes on `66d88ce10`. Only the frame governor changed in the Stage, compositor and DRM host sources between that run and the pinned release. Its five focused tests passed in `governor-VkEVcLpD`. Another 54 input, cursor, overlay, media and buffer export checks passed in `input-hBhrAUsz` on `7712502a1`. In `measure-HcfgjF3H` on `0f4db3991`, three virtual frame and input tests and eleven Vulkan checks ran successfully, including the seven device cases skipped in the first group. Debug probe timings are excluded.

The read-only inventory in `drm.json` found HDMI-A-1 at 1920 × 1080, 60 Hz with 39 modes across 16 resolutions, plus eDP-1 at 1366 × 768, 60.059 Hz. Neither reported adaptive sync. The driver advertises asynchronous flips. The session had write access to `/dev/uinput`. No physical touch or tablet device was detected.

### Next activation

Verify the running compositor and the client separately. Both installed login entries pointed to host `9ba55d18c9b6` at inspection. Recheck before measuring and identify any version difference in the report. If these modes are still available, protect the return path and automate a reversible HDMI preview at 1280 × 720 and 60 Hz with the internal display active. Verify the 15-second rollback, restore 1080p60 at scale 1 and check session health before the timed matrix. Count the preview toward the desktop checklist. Complete the remaining independent tests, restore the original settings and stop for review.
