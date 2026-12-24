# Park

[Final](README.md) · [Geist software audit](Geist.md)

<a id="park"></a>

## Wait for the owner

- [ ] **On hold until the owner explicitly requests Park.** Do not schedule, build or run this batch during the rotation. These are the three [display checks in chapter 24](../design/24-Verification.lingua). Use Park’s presentation timestamps for the changed scene. Keep these results separate from the [offscreen Niri rehearsals](../../../crates/cell/GEIST-ACCEPTANCE.md#deferred-park-measurements).

Reserve the plugged-in reference laptop (i7-1165G7, Iris Xe, 16 GiB, SSD) for **7–9 uninterrupted hours**. Select a 1920 × 1080 output at 60 Hz and scale 1. Stop other work and downloads. Verify the revision and SHA-256 of the [Actions display build](../../../.github/workflows/geist-display.yml) before starting. Follow the [full display procedure](../../../.github/park-fixtures/geist/README.md#deferred-park-timing) with `--host park --isolated --suite all`. Run one case at a time in private HOME and XDG directories. Start with the Protein filter, keyboard path and edit panel checks. Use scripted input and generated media throughout.

| What the user should see | How to verify it | When it passes |
|---|---|---|
| **Motion and controls stay responsive.** | Pair passive and enabled scenes at 1, 10 and 100 copies. Use five pairs per scale with 10 s warm-up and 60 s measured per run. Check live controllers as well as playback. Switch views cold, then repeat 100 times warm and 100 with background queries. | At least 99% of distinct targets land on time. Total median Stage CPU and the added median cost each stay within 1 ms per frame. Scripted press to flip stays within 33 ms at p95 for both the initial response and the changed scene. Report host presentation separately. Background queries raise elapsed time by at most 25%. |
| **A preview or accepted change appears promptly.** | Send 600 generated 1080p frames with stereo audio in each mode (single, multiple, stalled and hidden). Time cached previews at 10,000, 100,000 and 1 million placements. Alternate Keep result and Undo. Separate the cold operation from 100 warm samples. | In each unstalled visible run, at least 594 of 600 frames meet the deadline and capture to display is at most 50 ms at p95. All four modes deliver five ordered effects each without audio gaps. The hidden view uploads no picture. Cached previews appear within 100 ms at p95. Record press to visible adoption separately from storage acknowledgement. |
| **Closing a view frees resources and idle scenes sleep.** | Alternate Welcome and Train swing across ten opens and closes. Compare the last six with the first four, separating open and closed states. Compare a quiet minute with another while 1,000 greetings wait. | Application peak stays within 8,192 MiB. Check process RSS, active GPU memory and committed GPU memory separately. Each stays within 1.25× its warm peak. Closed views release camera targets and worker leases with no growth in live items, rows or file descriptors. Waiting adds no frontend wakes, frames or policy evaluations. All 1,000 greetings activate when due and none remain after cancellation. |

Keep the verified build manifest, machine description, `summary.json` and per-case traces under `target/`. Check that all 375 cases ran with `reference=true`. Report the worst repetition at each scale. A skipped target still counts. Leave any failed, missed or unmeasured check open and retain the original evidence alongside the rerun.
