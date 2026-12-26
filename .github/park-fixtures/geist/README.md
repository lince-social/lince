# Geist display trials

Run the **Geist native display** workflow at the revision under review. It builds the instrumented release in an Actions checkout, then runs independent Mesa rehearsals on the downloaded executable. The setup refuses a local checkout. Its hooks observe the ordinary Laboratory, Square, Cell, Stage and Wayland paths. The resulting executable is a private test driver. Never install it as the desktop.

Actions rehearses the ten suites in parallel after the binary build. Each worker uses the Debian image pinned by `.github/test-desktop.sh` and requires Mesa 26.3 or newer for Lavapipe fence support. Each rehearsal runs without a network and receives only the verified bundle, fixture scripts, native case sources, suite name, revision and a fresh writable reports directory. These jobs establish functional results on a software Vulkan device.

For the short software rehearsal of **Furnished hillside**, first play one whole cycle without button input. This lets the software renderer draw both the room and the hillside before the clocked interval. The following 120 frames keep their original sample order and presses at offsets 15, 45, 75 and 105. The Intel and physical schedules are unchanged.

## Prepare the artifact

After the workflow succeeds, use its run number, the full commit hash under review and the display archive SHA256 from the producing job summary. The same downloader runs on the rehearsal machines and the laptop. It checks the workflow, revision, outer artifact digest, inner archive and release manifest. The runner verifies its own source and reader against the hashes baked into the release.

```bash
python3 -IB .github/scripts/geist_download.py "$run" display "$revision" --archive-sha256 "$digest"
```

Set `bundle` to `payload/isolated` inside the new `target/geist-audit/$run/display-…` directory printed by the downloader. Preserve `verified.json` with the results.

## Check the Iris Xe while remaining in Niri

Stop unrelated activity and downloads. Only one local trial runs at a time. Every case gets its own temporary HOME, XDG directories and empty runtime directory. The audio and video source is synthetic, with no playback device. No camera, microphone or live provider is used. All presses travel through Stage’s scripted pointer route. Keep every output directory under `target/` and use a fresh one for each invocation.

Use Python 3.11 or newer with Pillow. This command runs the complete short suite without opening a window or connecting to Wayland or X11. It works in the existing Niri session with either monitor configuration.

```bash
driver=.github/park-fixtures/geist/run.py
python3 -IB "$driver" --bundle "$bundle" --revision "$revision" \
  --host intel --isolated --short --suite all \
  --out "target/geist-audit/$run/intel-all"
```

The 64 cases start with Protein, then cover the edit panel, mounted inspectors, open and close behavior, generated media, sleeping rules, proxies, adoption, view changes and moving scenes. For a smaller first pass, select `--suite requirements` and use a separate output directory. The motion and media schedules alone take at least 144 seconds for the full short suite. Allow additional time for process startup, experiments, interactions and pixel checks.

The Intel path requires Stage to report the integrated GPU with PCI ID `8086:9a49` on the reference i7-1165G7. A CPU fallback fails. The driver permits only a headless rehearsal and rejects a socket or a request for full timing. Its virtual 1920 × 1080 framebuffer supports direct pixel checks of the generated scene, including private glyph crops. Every result must have `measured=false` and `reference=false`. The 50 ms media freshness rule still applies. Time spent in this offscreen path cannot establish physical refresh deadlines or visible latency.

On NixOS, the runner queries the active generation once before timing. It finds the release's required 64-bit libraries and keyboard data there, uses the system Intel Vulkan driver and font configuration and passes the system loader paths through to the bounded Laboratory process. `machine.json` records these system paths. No login environment or profile is forwarded.

The private case places a 1920 × 1080 Square or a 744 × 1000 Laboratory. The latter leaves room for the 720 × 384 camera and its controls. The reader checks the camera against its scroll ancestors and the output before and after motion. Both headless renderers compare live, board and proxy camera pixels with the starting scene. Only region sizes and change counts survive those comparisons.

## Optional nested window

Use this path only to investigate actual parent compositor behavior. It opens a temporary fullscreen window and requires exactly one matching 1920 × 1080 output at 60 Hz and scale 1. The runner checks the Wayland socket owner and compositor. The private window ignores external input. Nested runs skip all pixel capture.

For a short Niri rehearsal use the following command. The output directory must be new. An explicit `--socket` accepts a Wayland socket if the parent process did not inherit the session environment.

```bash
driver=.github/park-fixtures/geist/run.py
python3 -IB "$driver" --bundle "$bundle" --revision "$revision" \
  --host niri --isolated --short --suite live --study room \
  --out "target/niri-$run"
```

## Deferred Park timing

Wait until the reference machine is running Park and available for an uninterrupted session. Start with the full suite below. Use a single pair only for focused diagnosis, for example the first swing repetition at 10 roles.

```bash
python3 -IB "$driver" --bundle "$bundle" --revision "$revision" \
  --host park --isolated --suite live --study swing --scale 10 --repetition 1 \
  --out "target/park-$run-swing-10-1"
```

Omit both selectors to cover 1, 10 and 100 roles with five pairs at each scale. A pair takes 140 seconds plus setup and teardown. Each trial has a 10 second warm-up and 60 measured seconds. Keep all repetitions, including failures. Record worst runs. A short trial and a Niri result remain separate from Park evidence. The Stage receipt to flip interval excludes physical switch and device latency. The host presentation callback marks the parent compositor’s report of display. These are nested measurements.

For complete coverage, run the following command. The full matrix contains 375 cases. Its 165 moving pairs require 6 hours 25 minutes alone. Reserve about 7–9 hours including the other suites, interactions and launches.

```bash
driver=.github/park-fixtures/geist/run.py
python3 -IB "$driver" --bundle "$bundle" --revision "$revision" \
  --host park --isolated --suite all \
  --out "target/geist-audit/$run/park-all"
```

If the full display run stops, inspect the failing case and verify the same session, revision, display settings and bundle before continuing. Use the full command with a fresh output directory and `--start-at NAME` for the first unattempted case. Starting at the enabled half also runs its passive partner to preserve a contiguous comparison. Each continuation reports only its own cases. Preserve all segments, including failures and incomplete pairs. Reconcile the 375 unique planned names and full pairs across segments before claiming coverage.

After timing stops, set `audit` to the verified integration `audit.json` file and pass the Park output directories in chronological order. Use one directory for an uninterrupted run. The reader never launches a client.

```bash
python3 -IB .github/park-fixtures/geist/park_report.py --audit "$audit" --bundle "$bundle" \
  "target/geist-audit/$run/park-all" > "target/geist-audit/$run/park-report.json"
```

The reader checks the artifact, host and raw per-case results. It lists unattempted trials, incomplete pairs and earlier failures, then identifies the worst observed repetitions in each study at each scale. A nonzero exit leaves an issue or incomplete coverage to review. Never combine different host sessions. Retain the original `summary.json` and traces from every segment, including failed attempts.

## Suites and evidence

| Suite | What is measured |
| --- | --- |
| `requirements` | Protein Area filter and keyboard interaction first, then edit geometry, Laboratory and the selected Square’s Record properties. Both headless renderers start with the exact native edit suite at its original sizes. The 1080p variants exercise the 420 and 360 logical pixel widths, 40 px top inset and 8 px gap, including with the behavior editor expanded. |
| `memory` | Ten fresh Laboratory views in one process, alternating Welcome and Train swing. Each view runs a bounded experiment, submits its 3D preview and closes through Remove. Check worker, viewport, descriptor, Content and memory counters on every open and close. |
| `workflow` | Switch the same study between its two native views. Record a cold round trip, then 100 presses warm and 100 mixed at each scale. Includes the single-frame board comparison. Both headless renderers verify the actual Rerouted board and Original board pixels. |
| `live` | The Synchronize room and trained swing move while independent owners advance at 50 Hz. The controller and passive solver share input schedules. The production swing binding reads the artifact from the Laboratory result. The worker publishes completed pose pairs. The native driver interpolates them at 60 Hz and submits immutable images. |
| `motion` | Prepared playback with the ordinary Laboratory timeline and Next step control. Defaults to room. `--study` selects room, clock, wind, swing, chair, bridge, rain, hill or home. Each pair compares that study’s alternate and main view at the same camera. Some alternate views are cutaways, offsets or different time samples. Only the live pair isolates activation cost. |
| `studies` | All prepared timelines except room, each with its native name recorded. Copies share geometry. A single viewport’s capacity is determined using the largest frame in both variants. Above that cap the owner receives a real oversized request and the trial reports both the rejected count and the largest admitted whole-copy population. |
| `media` | Four 600-frame Square sessions with one preview, an additional synchronous consumer on the same grant, a stalled preview and a hidden display. The second consumer checks each numbered frame on a shared lease. A separate attempt to reserve another asynchronous preview must fail at admission. Each session requires 600 private stereo blocks, ordered processing, five saved Karma applications, expiry of the score projection and zero remaining frame slots after release. Visible, unstalled runs additionally check confirmed 50 ms presentation deadlines. The software rehearsal uses a separate 500 ms freshness setting and a synthetic pixel check. |
| `proxy` | The first authorized 64 placements at each population of 10k, 100k and 1M. One cold appearance precedes 100 cached submissions. Every submission must replace a different, actually submitted study frame. |
| `adoption` | One cold and 100 warm Keep result operations separated by real Undo operations. Each press must reach a presented frame covering the changed status transaction. Storage acknowledgement and durability use the separate owner probe. |
| `idle` | Matched untouched and armed intervals on a mounted frontend. The kernel holds 1,000 greetings for a minute. After sampling frontend wakes, advance the clock to the boundary, check all 1,000 activations, cancel and check release. |
| `all` | All suites in series. The full matrix takes several hours. |

Review `ui-protein-filter/suite.json` and each `glyphs/manifest.json` with its numbered PNGs inside the `geist-rehearsal-requirements` artifact or the local Intel results. The headless renderer reads only the generated desktop. Each retained image is a successful native paint check’s crop, including both choices, the closed and selected condition, typed value, result title and the binding inspector’s Protein controls. Inspect the glyphs directly as well as their contrast counts. The nested run never captures pixels. Its evidence covers native presses, focus, selections, layout and host presentations.

Use `--suite memory` for the full mixed session. The first four opens warm both studies twice. The following six must stay within 1.25 times the corresponding warm high water marks for resident process memory, active GPU allocations and sampled committed GPU bytes. Compare opened and closed states separately. Closed views must release every camera target and worker lease. Record any growth past the warm maxima for live content rows, declared items and file descriptors. The same ten trials run in CI. These studies are generated in memory and have no decoded file payload.

To diagnose a failure, rerun either study independently with `--suite memory --study room` or `--suite memory --study swing`. Single cases in other suites accept their recorded name, for example `--suite media --only stalled`, `--suite proxy --only proxy-100000` or `--suite requirements --only ui-selection`. An isolated UI rerun still starts with the mandatory Protein case. Preserve the original mixed run alongside any retries.

Use `--suite workflow --study board --scale 10` to repeat one comparison. Warm and Mixed start on the same view after a 250 ms pause. The foreground clicks the same buttons, in the same order, and waits for the exact selected geometry to reach Stage after each click. Compare the time from receipt of the first press to the last confirmed host presentation. Apply the 1.25× elapsed-time limit independently of memory. Count distinct on-time target frames only for the changed views. Report CPU, press-to-flip and press-to-visible separately.

The comparison holds 100,000 generated placements and a single grant from before Cold. During Warm the query thread blocks. In Mixed it requests fresh authorized pages of the same 64 placements every 50 ms. Every request carries a new task identity. The evidence includes request deadlines, start and completion times, traversal counts, page sizes, skips and cache hits. Reject any overlap with Warm and require a real completed traversal inside Mixed. The shorter CI path checks four presses per measured phase without applying hardware targets.

Read `summary.json` together with each trial’s `plan.json`, `usage.json`, `metrics.json` and raw `result.json`. The runner returns a failure for missing evidence, a wrong owner outcome or a budget miss. A discarded frame and a second attempt at the same target cannot erase a skipped target. `machine.json` identifies the build, host and CPU. Process RSS is the measured process peak. Viewport allocation data covers Stage’s scale geometry and targets. Neither figure establishes a total device memory peak. The driver stores no media samples in JSON.

Check the planned case count and elapsed time in the summary. Review `failures`, `misses` and `unattempted` before treating a run as complete. An interrupted pair stays in the evidence. For each Next step press, `scene_flips` records its input sequence, Content turn, Stage serial, nanoseconds to the changed scene’s flip and nanoseconds to the host’s presentation. A button acknowledgement alone earns no credit. Measured runs apply the 33 ms p95 limit to both the initial flip and the changed scene. The 1 ms median Stage CPU limit also covers attempts between the first and last visible media submissions, including dropped pictures.

While a Next step press is queued, scripted playback holds its position until the selected scene reaches the display. Live controllers keep their 50 Hz cadence. The input schedule and frame deadlines continue throughout. `held_for_input` counts deferred playback updates separately from driver skips. A missed refresh still counts against the on-time ratio. A missing activation or a scene first presented after the next press or the end of the trial fails the run.

The `memory` result gives application baseline, peak, final and growth in KiB. The kernel measures the application and the largest reaped child separately. Laboratory also reports its reservation and any cgroup high water mark available from the host. These counters overlap. GPU active bytes are concurrent live Stage ledger allocations, excluding free portions of shared blocks. Samples of committed bytes include shared-block slack. DRM residency covers driver allocations when the kernel exposes those counters. No device-wide peak is inferred by summing owner peaks.

For generated media, `pool.peak_slots` records video input, video output, audio input and audio output. The synchronous processor holds one destination of each kind in addition to the leases present just before publication. `pool.peak_bytes` charges these simultaneous payloads once. The driver records the full reservation, static photo, row size, logical texture payload and high-water mark for Stage upload buffers separately. The Vulkan ledger records allocation counts and padded bytes per owner. Each peak can occur at a different time. Compare single and multiple runs with identical settings.

For each generated Square, `pulse_audit` joins the five audio edges at indices 30, 150, 270, 390 and 510 to five ordered, committed binding receipts. Each must produce one effect, one applied Karma rule and one increment of each counter. Queue age is measured at entry to delivery. Cell also checks expiry before dispatch. The 50 ms source lifetime on Intel does not set an additional deadline for persisting a receipt after acceptance. Software rehearsals use the separately reported 500 ms lifetime. The fixture keeps the join keys in memory and exports only bounded status labels, counters, sample and sequence numbers, and timings.
