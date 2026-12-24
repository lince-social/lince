# Park

[Final](README.md) · [Geist acceptance checks](../../../.github/scripts/geist_acceptance.py) · [Display procedure](../../../.github/park-fixtures/geist/README.md#deferred-park-timing)

<a id="park"></a>

**On hold until the owner explicitly requests Park.** Keep both the Geist audit and the display tests out of the regular rotation. Do not schedule, build or run either phase while Park is on hold.

## 1. Verify Geist on the Park revision

Start with the commit intended for the display tests. Check for a completed [Geist integration](../../../.github/workflows/geist.yml) run on that commit with acceptance enabled. If none qualifies, run the workflow on `main` with `acceptance=true`.

From the repository root at the chosen commit, set `run` to the successful integration run ID and use the [verified downloader](../../../.github/scripts/geist_download.py).

```sh
revision=$(git rev-parse HEAD)
python3 -IB .github/scripts/geist_download.py "${run:?Set run to the Geist integration run ID}" audit "$revision"
```

- [ ] Retain all four receipts (acceptance, regular, optimized and desktop) and `audit.json` under `target/geist-audit/`. Verify the run ID, attempt, revision and hashes. All four must come from **one successful attempt**. Collect a fresh complete run if evidence is missing or mixed.
- [ ] Confirm that the interface worker ran with enforced process limits. Check staging, cancellation, rail splitting, refusal and reopening the resulting bench through the engineering worker.
- [ ] Confirm 27 passing contracts with none skipped, evidence for all 16 groups, complete software and native coverage, and no unresolved source or case gaps. All 64 trials must match the regular results in both the optimized and desktop comparisons.

If a check fails, retain the evidence and finish independent checks. Reproduce failures with the [focused checks](../../../.github/scripts/geist_focus.sh) in the Nix shell using a scratch HOME and XDG directories. Set `LINCE_GEIST_TEST_WORKER` to the actual `lince-interface` executable and leave `LINCE_MCP_TEST_BIN` unset. Agree on fixes with the owner, add regression tests, push the fixes together and repeat the audit on the new commit. Begin display testing only after that commit passes.

[Run 51628823680](https://github.com/lince-social/lince/actions/runs/51628823680), attempt 1, passed the software audit on `eabb9ef1b3ea85c385101b7ff2ee728320c5e705`. Its receipts apply only to that revision. Physical timing remains unmeasured.

## 2. Measure the same revision on Park

Verify that the [Actions display build](../../../.github/workflows/geist-display.yml) matches the revision in `audit.json`. Check its SHA-256 using the [artifact procedure](../../../.github/park-fixtures/geist/README.md#prepare-the-artifact) before reserving the laptop. Use Park’s presentation timestamps for the changed scene. Keep these results separate from offscreen Niri rehearsals.

### Scripted display suite

Reserve the plugged-in reference laptop (i7-1165G7, Iris Xe, 16 GiB, SSD) for **7–9 uninterrupted hours**. Select a 1920 × 1080 output at 60 Hz and scale 1. Stop other work and downloads. Follow the [full display procedure](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) with `--host park --isolated --suite all`. Run one case at a time in private HOME and XDG directories. Start with the Protein filter, keyboard path and edit panel checks. Use scripted input and generated media throughout.

| What the user should see | How to verify it | When it passes |
|---|---|---|
| **Motion and controls stay responsive.** | Pair passive and enabled scenes at 1, 10 and 100 copies. Use five pairs per scale with 10 s warm-up and 60 s measured per run. Check live controllers as well as playback. Switch views cold, then repeat 100 times warm and 100 with background queries. | At least 99% of distinct targets land on time. Total median Stage CPU and the added median cost each stay within 1 ms per frame. Scripted press to flip stays within 33 ms at p95 for both the initial response and the changed scene. Report host presentation separately. Background queries raise elapsed time by at most 25%. |
| **A preview or accepted change appears promptly.** | Send 600 generated 1080p frames with stereo audio in each mode (single, multiple, stalled and hidden). Time cached previews at 10,000, 100,000 and 1 million placements. Alternate Keep result and Undo. Separate the cold operation from 100 warm samples. | In each unstalled visible run, at least 594 of 600 frames meet the deadline and capture to display is at most 50 ms at p95. All four modes deliver five ordered effects each without audio gaps. The hidden view uploads no picture. Cached previews appear within 100 ms at p95. Record press to visible adoption separately from storage acknowledgement. |
| **Closing a view frees resources and idle scenes sleep.** | Alternate Welcome and Train swing across ten opens and closes. Compare the last six with the first four, separating open and closed states. Compare a quiet minute with another while 1,000 greetings wait. | Application peak stays within 8,192 MiB. Check process RSS, active GPU memory and committed GPU memory separately. Each stays within 1.25× its warm peak. Closed views release camera targets and worker leases with no growth in live items, rows or file descriptors. Waiting adds no frontend wakes, frames or policy evaluations. All 1,000 greetings activate when due and none remain after cancellation. |

Keep the verified build manifest, machine description, `summary.json` and per-case traces under `target/`. Check that all 375 cases ran with `reference=true`. Report the worst repetition at each scale. A skipped target still counts. Leave any failed, missed or unmeasured check open and retain the original evidence alongside the rerun.

### Physical checks with the owner

Use the same revision and record these results separately from the 375 scripted cases.

- [ ] Connect displays with different resolutions or scales. Use **Identify**, disable and re-enable a display, then test magnification, quarter turns and half turns. Try **Keep** and let a second preview revert automatically after 15 seconds.
- [ ] Check that the cursor, touch and tablet input line up with the picture after rotation, hot-plugging a display and switching away to a virtual terminal and back.
- [ ] Compare ordinary composition, windowed overlay and full-screen direct scan-out with video and a Vulkan client. Record overlay and direct frame counts, GPU time and missed flips. Test adaptive sync and tearing requests where supported.
- [ ] Compare GPU priority settings on the same workload. Measure physical pointer-to-display latency and sustained idle wakeups separately from scripted input timings.
