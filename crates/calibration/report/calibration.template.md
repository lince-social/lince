# P0 calibration: unit costs measured on the reference machine

Prototype step P0 of `04d-workloads-budgets-prototypes.md` §7. Every table below is printed from `calibration-raw.json` (this directory) by `crates/calibration/scripts/summarize.py`; the prose around the tables is written by hand from those tables.

| | |
| --- | --- |
| Date | 2026-11-23 / 24 |
| Machine | Intel Core i7-1165G7 (4 cores, 8 threads), Iris Xe Graphics (TGL GT2, 96 EU), 16 GB, on AC power |
| Kernel, driver | Linux 6.18.63, i915; Mesa 26.1.2 ANV as provided by the `interface` development shell; Vulkan loader 1.4.341 |
| CPU settings | `intel_pstate`, governor `powersave`, energy preference `balance_performance`, turbo on; package limits PL1 22 W, PL2 51 W (28 s window); platform profile `balanced` |
| Program | `crates/calibration` (standalone crate), Rust 1.100.0, release profile with LTO as the application's, compiled from the repository root (the build has AVX2 and AVX-512 enabled) |
| Targets | off-screen images; no window, no display server connection |

{{TODO-SUMMARY}}

## 1. How the numbers were taken

- **Quiet machine.** Every reported batch started only when no `cargo` or `rustc` process was running, the one-minute load average was below 1.0 and the package had cooled below 65 °C, and it ran under the shared lock `target/.measuring.lock` (at most about 20 minutes per batch). The environment record of each batch (load average, governor, AC, temperatures, GPU clock, GPU throttle flags, how idle the GPU was from other clients) is in the raw file and summarised in §5.
- **GPU time.** Two timestamp queries written at the end of the pipeline bracket the measured region (`timestampPeriod` 52.083 ns, 36 valid bits, wrap handled). Wall-clock is taken from just before `vkQueueSubmit` to the return of `vkWaitForFences`. Nothing is created or compiled inside a timed region: pipelines exist before, each data point is preceded by warm-up submissions (at least 8, and at least 150 ms of continuous work so the GPU clock has settled), and clears run in an untimed prologue.
- **Statistics.** 40 repetitions per data point after warm-up; median and p95. Each test is a sweep over three sizes (n, 2n, 3n layers, draws, tiles …) with n chosen so the smallest pass takes at least 2.5 ms of GPU time; the unit cost is the least-squares slope through the medians, so clears, pass set-up and submission cost fall into the intercept. The p95 column is the slope through the p95 of each size. Pixel counts are exact: they come from precise occlusion queries on the same draws.
- **Which clock is trusted.** {{TODO-CLOCKS}}
- **Power sharing.** The whole GPU set was run three times: alone, with one CPU-heavy thread and with four (threads doing floating-point work on a 24 KiB working set), started 30 to 45 s before measuring. A fourth, shorter set used one thread that also walks 16 MiB of memory, because this GPU shares the CPU's last-level cache. Package power could not be read (the RAPL counters need privileges), so the effect is reported as cost ratios and as the GPU clock read from i915 while each pass ran.
- **Validation.** `VK_LAYER_KHRONOS_validation` is not in the development shell. During development it was taken from the flake's own nixpkgs (1.4.341) and the complete GPU suite ran clean under it; it was off for every reported number, and the implicit layers of the desktop session were disabled (`VK_LOADER_LAYERS_DISABLE=~implicit~`).
- **Verification of what was drawn.** Each test's output was read back and inspected during development (cards, shadows, edges, the three text paths, splats, lit spheres with shadows). The curve-text image is compared pixel by pixel with a CPU reference of the same program in every run (§6.2).

## 2. U1–U13: assumed, measured, ratio

{{section:u_table}}

{{TODO-U-NOTES}}

## 3. The decision rules of `04d` §7 P0

{{TODO-DECISIONS}}

## 4. Design estimates that the measurements contradict by more than 1.5×

{{TODO-CONTRADICTIONS}}

{{section:estimates}}

## 5. Power sharing and the GPU clock

{{TODO-POWER}}

{{section:power}}

### The same pass back to back and at 60 Hz

{{TODO-PACING}}

{{section:pacing}}

## 6. The other measurements

### 6.1 Fill rate per fragment class, by target

{{TODO-FILL}}

{{section:fill}}

### 6.2 Text on the GPU: exact atlas, ladder atlas and curves over the same page

{{TODO-TEXT}}

{{section:text}}

### 6.3 Vertex side, multi-draw indirect, table copies

{{TODO-VERTEX}}

{{section:vertex}}

### 6.4 Blur

{{TODO-BLUR}}

{{section:blur}}

### 6.5 Splats and the world layer

{{TODO-WORLD}}

{{section:splats_world}}

### 6.6 User shaders at the bound

{{TODO-USER}}

{{section:user}}

Pipeline creation (CPU time on the calling thread):

{{section:compile}}

### 6.7 Text on the CPU

{{TODO-CPUTEXT}}

{{section:cpu_text}}

### 6.8 Rigid-body step

{{TODO-PHYSICS}}

{{section:physics}}

### 6.9 Submission and clock agreement

{{section:submit}}

## 7. Platform facts

Reported by the device; nothing here was exercised beyond what the tests above use (bindless sampled-image table with update-after-bind, dynamically indexed storage-buffer array, multi-draw indirect with first instance, images created with explicit DRM format modifiers, timestamp and occlusion queries).

{{section:platform}}

Against the first design's qualitative assumptions (02 §5):

- **A11** holds as far as the device reports: Vulkan 1.4, descriptor indexing with update-after-bind (the limit on sampled images is far above the 32,768 assumed), dynamically and non-uniformly indexed storage-buffer arrays, multi-draw indirect with first instance, draw parameters, dmabuf import and export with modifiers, SYNC_FD semaphores and fences, `VK_KHR_global_priority`. One caveat: the global priorities offered to an unprivileged process are LOW and MEDIUM. A compositor that wants HIGH or REALTIME needs the privilege that goes with them.
- **One graphics queue** (the assumption of `04c` C1): one queue family with one queue.
- **Modifiers.** 8-bit and half-float colour formats can be rendered to with LINEAR, X-tiled, Y-tiled and the two Gen12 compressed Y-tiled layouts. §6.1 shows what the choice costs: a LINEAR target is several times slower to fill.
- **A12** (per-plane views of imported multi-planar buffers) is not answered by these facts; NV12 is importable with LINEAR, X-tiled and Y-tiled layouts.
- **Host image copy** is present (the optional upload path of the first design).

## 8. How representative the test programs are

The clean-room reading list had `04c` but not the two files it cites for the fragment stage and the curve path (`02d` §8, `02c` §7). So the data layout and the vertex stage follow the design, and the arithmetic of each fragment class is this program's own construction to the description in `04b` §2 and `04c`. Sizes in the design's own cost measure (naga expressions) are in the raw file under `scene.ui`.

| Test | Taken from the design | Constructed here | Effect on the number |
| --- | --- | --- | --- |
| UI vertex stage | 32-byte `Prim`, 80-byte `RootGpu`, 40-byte `InnerGpu`, view uniform, instance index = (4 MiB arena block, prim), absolute slots, prim → inner → root, cell + offset origin, snapping rules, `SCREEN_SIZED`, `Edge` from two roots, per-glyph path selection (C5, C6.3) | contents of `Style`, `ClipGpu`, `SurfaceGpu`, `FontInstGpu`, `GlyphInfo`, `RasterEntry` (sizes as stated); where the style is loaded (vertex stage); flat views only, the projective branch is not exercised | small: the loads and the branch structure are the design's |
| Rect, border, clip | one ubershader with a `kind` switch; rounded box, border, two clip tests | signed-distance rounded box with per-corner radii; clip as a second rounded box | the class costs about what `04b` assumed in operations (45); the rate is bound by memory, not arithmetic |
| Shadow | analytic; fragments under the item's own box discarded (C5) | Gaussian of a rounded box: closed form along x, four weighted samples along y (354 expressions with callees; `04b` assumed about 90 operations) | a cheaper approximation exists; this is the dear end |
| Atlas text | exact path: hinted raster, four sub-pixel bins, quad of the raster's own size, one sample; ladder path: bucket raster, bilinear, quad = glyph box + 1 px | R8 pages of 2048², shelf packing | none |
| Curve text | band-accelerated analytic coverage from quadratic outlines; quad = glyph box + 1 px; curve and band data in storage buffers | the published Slug method as in the JCGT paper plus the weighting of the released reference shader: one ray per axis, root eligibility from the three control-point signs (`0x2E74`), curves per band sorted for early exit, up to 8 bands per axis, lines stored as quadratics; real outlines of Lato Regular (52 glyphs of the page, 26.6 curves per glyph on average, at most 72) | see §6.2. Not included: the band-split refinement of later Slug versions (roughly halves the loop iterations), dynamic dilation, 16-bit packed curve data in textures. A tuned implementation could plausibly be 1.3 to 2 times cheaper per fragment; none of that moves the ratio to atlas text near the threshold of 5 |
| Grid | procedural full-view triangle, opaque | two-level line grid with fade (100 expressions) | small |
| Surfaces | sampled through a bindless table, update-after-bind | 1080p RGBA8 source with noise and gradients, 1:1; a half-size source magnified | none |
| Blur | (the design's blur is defined in a file outside the reading list) | separable Gaussian, R + 1 bilinear fetches per pass for a reach of R texels; also the same at half resolution | the tap cost is general; the two full blurs are one plausible construction |
| Splats | instanced quads in a precomputed back-to-front order, half-size premultiplied RGBA8 target, depth comparison against the world layer per fragment (C9.2) | the common viewer shader: 3D covariance projected per vertex, eigen-decomposition, exp falloff, discard outside 2σ·√2; synthetic cloud of 400,000 anisotropic splats with log-normal screen size | the rates are general; the fragments per splat of a real capture are not known here (the sweep covers 21 to 178) |
| World | one opaque pipeline, object table of 72 bytes, material table, eight lights of 16 bytes, up to four per object, comparison-sampled shadow maps of 1024², reversed z | Lambert + GGX (Trowbridge-Reitz, Schlick-GGX visibility, Schlick Fresnel), one base-colour texture (trilinear), light colour unpacked from 32 bits | `04b` assumed about 100 operations for this tier; this shader is larger. A simpler material model would be cheaper |
| User shader | no loops; cost = number of naga expressions of `shade`, bound 4,096; run as scissored tiles of at most 256×256 into an RGBA8 effect image; the volume form as a 16-step engine loop | four generated operation mixes, each landing exactly on the expression count as naga counts it | the typical mix is a judgement; the other three bracket it from both sides |
| Physics | `rapier3d-f64`, dt 1/120, single-threaded, planar locking as in C10 | 280×112×16 boxes, no gravity, pull toward the origin of 6 s⁻² per unit of distance, damping 2.5, friction 0.4, `length_unit` 100, sleeping off | the cluster is the dense worst case the brief asks for: 3.4 to 4.5 contact pairs per body. A settled graph layout, where repulsion keeps cards apart, is closer to the no-contact floor that is also reported |

## 9. Trust in each number

{{TODO-TRUST}}

## 10. What could not be measured

- **Package power in watts.** The RAPL energy counters are readable by root only. Power sharing is therefore reported as cost ratios, the GPU clock and the i915 throttle flags.
- **Anything on a real display.** No flip, no scan-out, no plane: frame pacing under KMS (where the kernel boosts the GPU clock for a flip that waits on rendering), `IN_FENCE_FD`, damage clips and vblank timestamps are untouched. The 60 Hz pacing test (§5) approximates the duty cycle only.
- **dmabuf, sync-file and priority round trips.** The device reports the extensions and handle types (§7); nothing was imported, exported or re-prioritised. In particular the priorities offered to this unprivileged process are LOW and MEDIUM only.
- **Preemption** between GPU contexts (first design's A10) and the cost of a second client rendering at the same time. The desktop session's own compositor was running during every batch; its activity shows up as the difference between the median slope and the slope through the fastest repetitions (§6.9).
- **The projective and spatial vertex paths** and the face depth comparison of C5. The splat test contains the equivalent per-fragment depth fetch.
- **Curve text on rotated or projected quads**, fonts with denser outlines (CJK), and the hinted raster of fonts without TrueType instructions (those take the autohinter).
- **Video**: sampling of multi-planar imports and per-plane views (A12). Only the modifier list for NV12 is reported.
- **Thermal steady state beyond one batch** (a batch runs 4 to 15 minutes). The four-thread set ended with the package at the temperature shown in §5.
- **The fragment stage as the design specifies it.** `02d` §8 and `02c` §7 were outside the reading list (§8).

## 11. Files and how to reproduce

| | |
| --- | --- |
| Crate | `crates/calibration/` (standalone: own `[workspace]`, own `Cargo.lock`; dependencies pinned to the root lock where present) |
| Raw results | `calibration-raw.json` (this directory): every repetition of every data point, the environment record of every batch, the platform facts |
| This report | generated by `crates/calibration/scripts/summarize.py calibration-raw.json --template crates/calibration/report/calibration.template.md` |

```sh
# from the repository root
crates/calibration/scripts/build.sh physics          # release build inside `nix develop .#interface`, into target/calibration
crates/calibration/scripts/run.sh list               # test groups
crates/calibration/scripts/run.sh run --only fill/ --out /tmp/fill.json        # one group
crates/calibration/scripts/run.sh run --only text/curve/14ppem --load 0,1,4    # one test under three CPU loads
crates/calibration/scripts/measure-all.sh <dir>      # everything, in quiet batches under target/.measuring.lock, merged into <dir>/calibration-raw.json
```

`build.sh` runs the command the brief prescribes (`nix develop .#interface -c env CARGO_TARGET_DIR=…/target/calibration cargo build --release --manifest-path crates/calibration/Cargo.toml`) and then builds the physics binary in its three other compile-time configurations; the binaries are copied to `target/calibration/bins/`.
